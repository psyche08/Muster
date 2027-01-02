//! Synchronous ownership boundary with AVFoundation and Speech. Workers only.
use super::{app, t};
use std::{
    ffi::{CStr, CString, c_char, c_void},
    io::Cursor,
    sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError},
    time::Duration,
};

#[repr(C)]
#[derive(Default)]
struct Facts {
    authorization: i32,
    recognizer: bool,
    supports: bool,
    available: bool,
    local: bool,
    recognized: bool,
    timeout: bool,
    code: i64,
    domain: *mut c_char,
    text: *mut c_char,
}

unsafe extern "C" {
    fn mg_permission(speech: bool) -> i32;
    fn mg_recognize(
        samples: *const i16,
        count: u32,
        locale: *const c_char,
        fallback: bool,
        timeout: u32,
        facts: *mut Facts,
    );
    fn mg_free(s: *mut c_char);
    fn mg_speak(
        languages: *const *const c_char,
        texts: *const *const c_char,
        count: usize,
    ) -> *mut c_void;
    fn mg_speaking(handle: *mut c_void) -> bool;
    fn mg_stop(handle: *mut c_void);
}

pub(super) fn permission(speech: bool) -> Result<(), &'static str> {
    // SAFETY: no pointers. AVFoundation invokes permission handlers on other queues.
    match unsafe { mg_permission(speech) } {
        0 => Ok(()),
        -1 => Err(t(
            "Open the macOS app bundle to enable dictation.",
            "请从 macOS 应用包打开，才能使用语音输入。",
        )),
        1 => Err(t(
            "Allow Microphone in Privacy & Security.",
            "请在隐私与安全性中允许使用麦克风。",
        )),
        _ => Err(t(
            "Allow Speech Recognition in Privacy & Security.",
            "请在隐私与安全性中允许语音识别。",
        )),
    }
}

pub(super) fn recognize(request: app::TranscribeSpeech) -> Option<app::SpeechFacts> {
    if request.audio.len() > muster_agent::voice::MAX_AUDIO || request.file_extension != "wav" {
        return None;
    }
    let locale = CString::new(request.locale).ok()?;
    let mut wav = hound::WavReader::new(Cursor::new(request.audio)).ok()?;
    let spec = wav.spec();
    if spec.channels != 1
        || spec.sample_rate != 16000
        || spec.bits_per_sample != 16
        || wav.duration() == 0
        || wav.duration() > 16000 * muster_agent::voice::MAX_SECONDS
    {
        return None;
    }
    let data = wav.samples::<i16>().collect::<Result<Vec<_>, _>>().ok()?;
    let mut f = Facts::default();
    // SAFETY: the adapter copies the samples and locale before starting and
    // writes to f only synchronously. The size is bounded by MAX_AUDIO.
    unsafe {
        mg_recognize(
            data.as_ptr(),
            data.len() as u32,
            locale.as_ptr(),
            request.server_fallback,
            request.timeout_ms,
            &mut f,
        )
    }
    let take = |s: *mut c_char| {
        if s.is_null() {
            return String::new();
        }
        // SAFETY: each non-null result is a separate strdup owned by us.
        unsafe {
            let value = CStr::from_ptr(s).to_string_lossy().into_owned();
            mg_free(s);
            value
        }
    };
    Some(app::SpeechFacts {
        authorization: f.authorization,
        recognizer: f.recognizer,
        supports_on_device: f.supports,
        available: f.available,
        on_device: f.local,
        recognized: f.recognized,
        timed_out: f.timeout,
        error_code: f.code,
        error_domain: take(f.domain),
        text: take(f.text),
        ..Default::default()
    })
}

pub(super) fn speak(
    request: app::DeviceSpeech,
    stop: Receiver<()>,
    events: &async_channel::Sender<bool>,
) -> Result<(), ()> {
    if request.runs.is_empty() {
        return Err(());
    }
    let mut languages = Vec::new();
    let mut texts = Vec::new();
    for run in request.runs {
        languages.push(CString::new(run.locale).map_err(|_| ())?);
        texts.push(CString::new(run.text).map_err(|_| ())?);
    }
    let pointers = |strings: &[CString]| strings.iter().map(|s| s.as_ptr()).collect::<Vec<_>>();
    let l = pointers(&languages);
    let s = pointers(&texts);
    if stop.try_recv() != Err(TryRecvError::Empty) {
        return Ok(());
    }
    // SAFETY: both lists contain exactly l.len() valid pointers. mg_speak
    // copies all inputs into utterances before returning a retained handle.
    let synth = unsafe { mg_speak(l.as_ptr(), s.as_ptr(), l.len()) };
    if synth.is_null() {
        return Err(());
    }
    if events.send_blocking(true).is_ok() {
        while stop.recv_timeout(Duration::from_millis(50)) == Err(RecvTimeoutError::Timeout) {
            // SAFETY: this worker exclusively owns the retained handle.
            if !unsafe { mg_speaking(synth) } {
                break;
            }
        }
    }
    // SAFETY: exactly one release of our retained handle on the main queue.
    unsafe { mg_stop(synth) }
    Ok(())
}

#[test]
fn reject_bad_audio_before_recognition() {
    assert!(
        recognize(app::TranscribeSpeech {
            audio: vec![1, 2],
            file_extension: "wav".into(),
            ..Default::default()
        })
        .is_none()
    );
}
