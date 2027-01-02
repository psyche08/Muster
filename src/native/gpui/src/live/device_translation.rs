//! Native Apple translation adapter. Jobs belong to the window's connection,
//! never to individual recycled rows. The Rust core owns the prose boundaries,
//! language choice, validation, cancellation policy and undoing substitutions.
use super::*;
use async_channel::Sender;
use muster_proto::Message;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{collections::HashMap, ffi::c_void, ptr::NonNull};

type ResultBytes = Option<Vec<String>>;
type Reply = unsafe extern "C" fn(*const c_void, *const u8, usize);

unsafe extern "C" {
    fn muster_gpui_translation_available() -> bool;
    fn muster_gpui_translation_start(
        view: *mut c_void,
        to_english: bool,
        data: *const u8,
        len: usize,
        context: *const c_void,
        reply: Reply,
    ) -> *mut c_void;
    fn muster_gpui_translation_free(job: *mut c_void);
}

pub(super) fn available() -> bool {
    // SAFETY: No inputs. Only checks the OS version.
    unsafe { muster_gpui_translation_available() }
}

// Swift owns the bytes for the duration of the callback only.
unsafe extern "C" fn reply(context: *const c_void, bytes: *const u8, len: usize) {
    let result = if bytes.is_null() || len == 0 {
        None
    } else {
        // SAFETY: The adapter provides a valid buffer until we return.
        serde_json::from_slice(unsafe { std::slice::from_raw_parts(bytes, len) }).ok()
    };
    // SAFETY: The callback runs on the main actor. Job::drop synchronously
    // revokes it there before releasing the boxed sender.
    let _ = unsafe { &*context.cast::<Sender<ResultBytes>>() }.try_send(result);
}

struct Job {
    handle: NonNull<c_void>,
    _sender: Box<Sender<ResultBytes>>,
    generation: Rc<()>,
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: This non-Send handle is retained once at start, released
        // once on the window thread and never shared across connections.
        unsafe { muster_gpui_translation_free(self.handle.as_ptr()) }
    }
}

#[derive(Default)]
pub(super) struct Jobs(HashMap<u64, Job>);

impl Jobs {
    pub(super) fn cancel(&mut self, id: u64) {
        self.0.remove(&id);
    }
}

fn result(to_english: bool, expected: usize, answer: ResultBytes) -> app::EffectResult {
    let Some(segments) = answer.filter(|v| v.len() == expected && !v.is_empty()) else {
        return app::EffectResult::default();
    };
    app::EffectResult {
        ok: true,
        data: app::DeviceTranslation {
            to_english,
            segments,
        }
        .encode_to_vec(),
        ..Default::default()
    }
}

impl Desktop {
    pub(super) fn translate_on_device(
        &mut self,
        id: u64,
        request: app::DeviceTranslation,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.connection.as_ref() else {
            return;
        };
        if self.translations.0.contains_key(&id) {
            return;
        }
        let to_english = request.to_english;
        let expected = request.segments.len();
        let (tx, rx) = async_channel::bounded(1);
        let sender = Box::new(tx);
        let start = || {
            if self.fault.is_some() || client.closed() || !available() || expected == 0 {
                return None;
            }
            let RawWindowHandle::AppKit(view) = HasWindowHandle::window_handle(w).ok()?.as_raw()
            else {
                return None;
            };
            let input = serde_json::to_vec(&request.segments).ok()?;
            // SAFETY: The main window is live for this call. Swift copies the
            // segment array synchronously. The sender outlives the callback.
            NonNull::new(unsafe {
                muster_gpui_translation_start(
                    view.ns_view.as_ptr(),
                    to_english,
                    input.as_ptr(),
                    input.len(),
                    std::ptr::from_ref(sender.as_ref()).cast(),
                    reply,
                )
            })
        };
        let Some(handle) = start() else {
            client
                .core()
                .effect_result(id, app::EffectResult::default());
            return;
        };
        let generation = Rc::new(());
        self.translations.0.insert(
            id,
            Job {
                handle,
                _sender: sender,
                generation: generation.clone(),
            },
        );
        cx.spawn(async move |weak, cx| {
            let Ok(answer) = rx.recv().await else { return };
            let _ = weak.update(cx, |d, _| {
                // Effect IDs can be reused on reconnect. A callback already
                // queued before cancellation cannot finish a new job.
                if d.translations
                    .0
                    .get(&id)
                    .is_some_and(|j| Rc::ptr_eq(&generation, &j.generation))
                {
                    d.translations.cancel(id);
                    if let Some(c) = &d.connection
                        && !c.closed()
                        && d.fault.is_none()
                    {
                        c.core()
                            .effect_result(id, result(to_english, expected, answer));
                    }
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{ResultBytes, app, reply, result};
    use muster_proto::Message;

    #[test]
    fn ordered_segments_keep_both_directions_and_fail_closed_on_invalid_data() {
        let (tx, rx) = async_channel::bounded::<ResultBytes>(1);
        let context = std::ptr::from_ref(&tx).cast();
        for to_english in [true, false] {
            let words = vec!["first\nline".to_owned(), "中文🙂".to_owned()];
            let buffer = serde_json::to_vec(&words).unwrap();
            unsafe { reply(context, buffer.as_ptr(), buffer.len()) }
            let done = result(to_english, 2, rx.try_recv().unwrap());
            assert!(done.ok);
            assert_eq!(
                app::DeviceTranslation::decode(done.data.as_slice()).unwrap(),
                app::DeviceTranslation {
                    to_english,
                    segments: words
                }
            );
        }
        let invalid = br#"["one",null]"#;
        unsafe { reply(context, invalid.as_ptr(), invalid.len()) }
        assert!(!result(false, 2, rx.try_recv().unwrap()).ok);
        unsafe { reply(context, std::ptr::null(), 0) }
        assert!(!result(true, 1, rx.try_recv().unwrap()).ok);
        assert!(!result(true, 2, Some(vec!["one".into()])).ok);
    }
}
