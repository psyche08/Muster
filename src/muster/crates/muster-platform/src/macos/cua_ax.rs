//! The AX agent's Cua backend (ADR 0024 §4): reads and writes through Cua
//! Driver's Accessibility core, in this process (`muster-cua-ax`). It keeps
//! every limit of the native backend: background only, one Accessibility
//! call per write, no retry, no secure text. Apps, signatures, trust, local
//! input and keys are the native backend's own, so what may be driven and
//! when does not depend on the backend.
//!
//! A capture Cua cannot make is made natively instead, and its elements stay
//! native ones. Nothing after a capture falls back: a read decides whether a
//! write may happen, and a write that may have reached the app is never
//! repeated by other means.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use muster_agent::ax_agent::{Act, Acted, Backend, Capture, Handle, Node, Os, RunningApp};
use muster_cua_ax::{Attributes, CaptureError, Delivered, Element, NotSent, Window};

use super::ax::DELIVERY_TIMEOUT;
use super::ax_agent::{MacAxAgent, VALUE_ROLES, acted};

/// The least time a native capture gets after Cua's failed.
const FALLBACK_TIME: Duration = Duration::from_secs(1);

/// `kAXErrorAttributeUnsupported` and `kAXErrorActionUnsupported`.
const UNSUPPORTED: [i32; 2] = [-25205, -25206];

/// How many captures fell back in this process, and why the last one did.
static FALLBACKS: Mutex<(u64, String)> = Mutex::new((0, String::new()));

pub struct CuaAxBackend;

impl Os for CuaAxBackend {
    fn backend(&self) -> Backend {
        Backend::Cua
    }

    fn backend_note(&self) -> Option<String> {
        let last = FALLBACKS.lock().unwrap_or_else(PoisonError::into_inner);
        // i18n: command-line diagnostic
        (last.0 > 0).then(|| {
            format!(
                "{} snapshot(s) fell back to native; last: {}",
                last.0, last.1
            )
        })
    }

    fn apps(&self) -> Vec<RunningApp> {
        MacAxAgent.apps()
    }

    fn signed(&self, pid: u32, requirement: &str) -> bool {
        MacAxAgent.signed(pid, requirement)
    }

    fn trusted(&self) -> bool {
        MacAxAgent.trusted()
    }

    fn capture(&self, pid: u32, max_nodes: usize, budget: Duration) -> Result<Capture, String> {
        capture_or_native(
            budget,
            || muster_cua_ax::capture(pid, max_nodes, budget, &VALUE_ROLES),
            |left| MacAxAgent.capture(pid, max_nodes, left),
        )
    }

    fn read(&self, element: &Handle) -> Result<Node, String> {
        match element.downcast_ref::<Element>() {
            Some(element) => element
                .read(&VALUE_ROLES)
                .map(|attributes| node(0, attributes))
                .map_err(|code| {
                    // i18n: diagnostic detail inside an operation error
                    format!("the element could not be read (Accessibility error {code})")
                }),
            None => MacAxAgent.read(element),
        }
    }

    fn focused(&self, pid: u32, element: &Handle) -> bool {
        match element.downcast_ref::<Element>() {
            Some(element) => element.is_focused(),
            None => MacAxAgent.focused(pid, element),
        }
    }

    fn act(&self, pid: u32, handle: &Handle, act: &Act) -> Acted {
        let Some(element) = handle.downcast_ref::<Element>() else {
            return MacAxAgent.act(pid, handle, act);
        };
        match act {
            Act::Press => pressed(element.press(DELIVERY_TIMEOUT)),
            Act::Focus => done(element.focus(DELIVERY_TIMEOUT)),
            Act::SetValue(text) => match element.set_value(text, DELIVERY_TIMEOUT) {
                Err(why) => Acted::NotDone(not_sent(why).into()),
                Ok(delivered) => match done(delivered) {
                    Acted::Applied { .. } => Acted::Applied {
                        value: element.settled_value(text),
                    },
                    other => other,
                },
            },
            Act::Key(key) => MacAxAgent.key(pid, *key),
        }
    }

    fn input_generation(&self, pid: u32) -> u64 {
        MacAxAgent.input_generation(pid)
    }

    fn watch_input(&self, pid: u32, period: Duration) {
        MacAxAgent.watch_input(pid, period);
    }

    fn input_idle(&self, pid: u32) -> Duration {
        MacAxAgent.input_idle(pid)
    }

    fn frontmost(&self) -> Option<u32> {
        MacAxAgent.frontmost()
    }
}

fn not_sent(why: NotSent) -> &'static str {
    // i18n: diagnostic detail inside an operation error
    match why {
        NotSent::Secure => "it holds secure text",
        NotSent::NeedsNumber => "this control takes a number",
        NotSent::Unread => "what it holds could not be read",
    }
}

/// Cua's capture, or the native one when Cua cannot read the window at all.
/// An app without a window or that stopped answering gives no better answer
/// to a second backend, and a partial capture is an answer.
fn capture_or_native(
    budget: Duration,
    cua: impl FnOnce() -> Result<Window, CaptureError>,
    native: impl FnOnce(Duration) -> Result<Capture, String>,
) -> Result<Capture, String> {
    let started = Instant::now();
    let why = match catch_unwind(AssertUnwindSafe(cua)) {
        Ok(Ok(window)) => return Ok(captured(window)),
        Ok(Err(CaptureError::NoWindow)) => {
            // i18n: diagnostic detail inside an operation error
            return Err("the app shows no window Accessibility can read".into());
        }
        Ok(Err(CaptureError::Unresponsive)) => {
            // i18n: diagnostic detail inside an operation error
            return Err("the app is not answering Accessibility requests".into());
        }
        Ok(Err(CaptureError::Unreadable)) => "the window could not be read",
        Err(_) => "the Cua code failed",
    };
    log::warn!("AX agent: the Cua backend gave no snapshot ({why}); reading natively");
    {
        let mut last = FALLBACKS.lock().unwrap_or_else(PoisonError::into_inner);
        last.0 += 1;
        last.1 = why.to_owned();
    }
    native(budget.saturating_sub(started.elapsed()).max(FALLBACK_TIME))
}

fn captured(window: Window) -> Capture {
    let mut nodes = Vec::with_capacity(window.nodes.len());
    let mut handles: Vec<Handle> = Vec::with_capacity(window.nodes.len());
    for (depth, attributes, element) in window.nodes {
        nodes.push(node(depth, attributes));
        handles.push(Arc::new(element));
    }
    Capture {
        window: window.title,
        nodes,
        handles,
        complete: window.complete,
    }
}

fn node(depth: u32, read: Attributes) -> Node {
    Node {
        depth,
        role: read.role,
        subrole: read.subrole,
        title: read.title,
        description: read.description,
        value: read.value,
        identifier: read.identifier,
        placeholder: read.placeholder,
        enabled: read.enabled,
        focused: read.focused,
        selected: read.selected,
        actions: read.actions,
        value_settable: read.value_settable,
    }
}

fn done(delivered: Delivered) -> Acted {
    acted(delivered.status, delivered.elapsed)
}

/// A press an AppKit app performed can still answer "unsupported" (Cua's
/// `press_error_may_have_acted`). musterd presses only an element that
/// listed AXPress a moment ago, so that answer does not say nothing happened.
fn pressed(delivered: Delivered) -> Acted {
    match done(delivered) {
        Acted::NotDone(why) if UNSUPPORTED.contains(&delivered.status) => Acted::Unknown(why),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn native(left: Duration) -> Result<Capture, String> {
        assert!(left >= FALLBACK_TIME);
        Ok(Capture {
            window: "native".into(),
            nodes: vec![Node::default()],
            handles: vec![Arc::new(())],
            complete: true,
        })
    }

    /// Only a window Cua could not read, or its code failing, is read again;
    /// what each says about the app stays the answer otherwise.
    #[test]
    fn only_a_failed_capture_is_made_natively() {
        let second = Duration::from_secs(1);
        let unused = |_| -> Result<Capture, String> { panic!("no fallback") };
        let partial = capture_or_native(
            second,
            || {
                Ok(Window {
                    title: "cua".into(),
                    nodes: Vec::new(),
                    complete: false,
                })
            },
            unused,
        )
        .unwrap();
        assert_eq!((partial.window.as_str(), partial.complete), ("cua", false));
        for error in [CaptureError::NoWindow, CaptureError::Unresponsive] {
            assert!(capture_or_native(second, || Err(error), unused).is_err());
        }
        let before = FALLBACKS.lock().unwrap().0;
        for cua in [
            (|| Err(CaptureError::Unreadable)) as fn() -> Result<Window, CaptureError>,
            || panic!("a bug in the Cua code"),
        ] {
            let capture = capture_or_native(Duration::ZERO, cua, native).unwrap();
            assert_eq!(capture.window, "native");
        }
        assert_eq!(FALLBACKS.lock().unwrap().0, before + 2);
        let note = CuaAxBackend.backend_note().unwrap();
        assert!(note.contains("the Cua code failed"), "{note}");
    }

    /// One call, one classification: only a refusal that proves nothing
    /// happened is "not done", and for a press that is fewer errors.
    #[test]
    fn an_error_after_delivery_is_never_not_done() {
        let quick = |status| Delivered {
            status,
            elapsed: Duration::from_millis(2),
        };
        assert_eq!(pressed(quick(0)), Acted::Applied { value: None });
        for status in [-25202, -25211] {
            assert!(matches!(pressed(quick(status)), Acted::NotDone(_)));
            assert!(matches!(done(quick(status)), Acted::NotDone(_)));
        }
        for status in UNSUPPORTED {
            assert!(matches!(pressed(quick(status)), Acted::Unknown(_)));
            assert!(matches!(done(quick(status)), Acted::NotDone(_)));
        }
        for status in [-25200, -25201, -25204, -25208, -25212, -1] {
            assert!(matches!(pressed(quick(status)), Acted::Unknown(_)));
            assert!(matches!(done(quick(status)), Acted::Unknown(_)));
        }
    }

    /// The fallback on a real window: the harness's AppKit fixture, whose
    /// pid is in `AX_FIXTURE_PID` (`tests/harness/ax_backend/fallback.py`).
    /// Its elements are native ones and work through this backend.
    #[test]
    #[ignore = "needs Accessibility and the fixture app"]
    fn a_failed_capture_of_a_real_window_still_reads_and_writes() {
        let pid = std::env::var("AX_FIXTURE_PID").unwrap().parse().unwrap();
        for cua in [
            (|| Err(CaptureError::Unreadable)) as fn() -> Result<Window, CaptureError>,
            || panic!("a bug in the Cua code"),
        ] {
            let native = |left| MacAxAgent.capture(pid, 2_000, left);
            let capture = capture_or_native(Duration::from_secs(5), cua, native).unwrap();
            let at = |role: &str, id: &str| {
                let is = |n: &Node| n.role == role && (n.identifier == id || n.title == id);
                capture.handles[capture.nodes.iter().position(is).unwrap()].clone()
            };
            let button = at("AXButton", "Increment");
            assert!(button.downcast_ref::<Element>().is_none());
            assert_eq!(CuaAxBackend.read(&button).unwrap().title, "Increment");
            assert_eq!(
                CuaAxBackend.act(pid, &button, &Act::Press),
                Acted::Applied { value: None }
            );
            let field = at("AXTextField", "name");
            assert_eq!(
                CuaAxBackend.act(pid, &field, &Act::Focus),
                Acted::Applied { value: None }
            );
            assert!(CuaAxBackend.focused(pid, &field));
            assert_eq!(
                CuaAxBackend.act(pid, &field, &Act::SetValue("fallback".into())),
                Acted::Applied {
                    value: Some("fallback".into())
                }
            );
        }
    }

    /// A handle neither backend made acts on nothing.
    #[test]
    fn a_foreign_handle_is_refused() {
        let handle: Handle = Arc::new("not an element");
        assert!(CuaAxBackend.read(&handle).is_err());
        assert!(!CuaAxBackend.focused(1, &handle));
        let key = Act::Key(muster_agent::native_key::Key::Tab);
        for act in [Act::Press, Act::Focus, Act::SetValue("x".into()), key] {
            assert!(matches!(
                CuaAxBackend.act(1, &handle, &act),
                Acted::NotDone(_)
            ));
        }
    }
}
