//! One key to a desktop app, by the route Shared Rust picks
//! (`muster_agent::native_key`, ADR 0528).
//!
//! The caller has already proved the exact focused element and window (ADR
//! 0017, 0098, 0181, 0502). This adds what every key shares: no modifier
//! held (ADR 0115), and one route decided before anything is posted, with
//! no second route after an error.
//!
//! The Accessibility route is the default. The process route, which the
//! owner can turn on, posts a key pair to the app's pid with a private
//! event source and no flags, as the Locked Use console does for
//! loginwindow. Such events cross only the annotated-session tap and move
//! none of the counters `input` reads, but CoreGraphics declares user
//! activity for the posting process, so macOS restarts its screen saver,
//! display-sleep and auto-lock timers (ADR 0528).

use std::ffi::c_void;
use std::fmt;
use std::time::Duration;

use core_foundation_sys::base::{CFRelease, CFTypeRef};
use muster_agent::Error;
use muster_agent::native_key::{self, Key, Route};

use super::ax::{AXError, Element};

type EventRef = *mut c_void;
type SourceRef = *mut c_void;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightPostEventAccess() -> bool;
    fn CGEventSourceCreate(state: i32) -> SourceRef;
    fn CGEventSourceSetLocalEventsFilterDuringSuppressionState(
        source: SourceRef,
        filter: u32,
        state: u32,
    );
    fn CGEventCreateKeyboardEvent(source: SourceRef, key: u16, down: bool) -> EventRef;
    fn CGEventSetFlags(event: EventRef, flags: u64);
    fn CGEventPostToPid(pid: i32, event: EventRef);
}

/// `kCGEventSourceStatePrivate`: flags start empty, never the HID state's.
const PRIVATE_STATE: i32 = -1;
/// Local mouse, keyboard and system-defined events stay permitted while the
/// posted events' suppression interval runs, so a person's own input is
/// never held back by Muster's key.
const PERMIT_LOCAL_EVENTS: u32 = 1 | 2 | 4;
/// `kCGEventSuppressionStateSuppressionInterval`.
const SUPPRESSION_INTERVAL: u32 = 0;
/// Between key down and key up, as measured.
const KEY_HOLD: Duration = Duration::from_millis(15);

/// Why a key was not sent, or what the Accessibility call returned.
#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// A modifier was held, so nothing was posted (ADR 0115).
    ModifierHeld,
    /// The deprecated Accessibility call returned this error. The key may
    /// still have arrived: an error on key up means key down was posted.
    Accessibility(AXError),
    /// The key events could not be created; nothing was posted.
    Event,
}

impl Failure {
    /// Whether nothing at all was posted, so the caller may report the key
    /// as not sent.
    pub fn nothing_sent(&self) -> bool {
        !matches!(self, Self::Accessibility(_))
    }

    /// The caller's error, worded by the caller: a conflict when nothing
    /// was posted, like the caller's own refusals just before the key, else
    /// unavailable. Neither is retried by another route (ADR 0017).
    pub fn error(&self, message: String) -> Error {
        if self.nothing_sent() {
            Error::Conflict(message.into())
        } else {
            Error::Unavailable(message.into())
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // i18n: diagnostic detail inside an operation error
        match self {
            Self::ModifierHeld => f.write_str("a modifier key is held; no key was sent"),
            Self::Accessibility(code) => write!(
                f,
                "the Accessibility key call returned error {code}; the key may have arrived"
            ),
            Self::Event => f.write_str("the key event could not be created; no key was sent"),
        }
    }
}

/// Whether this process may post events (the Accessibility permission's
/// Post Event access).
pub fn post_access() -> bool {
    // SAFETY: a parameterless TCC preflight; it shows no prompt.
    unsafe { CGPreflightPostEventAccess() }
}

/// Sends one `key` to the application `app`, whose focused window and
/// element the caller has proved. Returns the route the key took.
pub fn send(app: &Element, key: Key) -> Result<Route, Failure> {
    if super::input::modifiers_held() {
        return Err(Failure::ModifierHeld);
    }
    let code = virtual_key(key);
    let setting = native_key::setting();
    let Some(pid) = app.pid() else {
        // No process to post to: only the element route is possible.
        log::info!(
            "App key: key={} route=accessibility setting={} pid=none",
            key.name(),
            setting.name()
        );
        app.ax_key_pair(code).map_err(Failure::Accessibility)?;
        return Ok(Route::Accessibility);
    };
    let route = native_key::route(setting, post_access());
    log::info!(
        "App key: key={} route={} setting={} pid={pid}",
        key.name(),
        route.name(),
        setting.name()
    );
    match route {
        Route::Accessibility => app.ax_key_pair(code).map_err(Failure::Accessibility)?,
        Route::Process => post_pair(pid, code)?,
    }
    Ok(route)
}

fn virtual_key(key: Key) -> u16 {
    match key {
        Key::Tab => 48,
        Key::Space => 49,
        Key::Left => 123,
        Key::Right => 124,
        Key::Up => 126,
        Key::Down => 125,
        Key::Return => 36,
        Key::Escape => 53,
        Key::Backspace => 51,
    }
}

/// One key down and up, posted to `pid` with a private source and no flags.
fn post_pair(pid: u32, code: u16) -> Result<(), Failure> {
    // SAFETY: CoreGraphics constructors; every non-null result is released
    // below, and the events are posted only to the proved process.
    unsafe {
        let source = CGEventSourceCreate(PRIVATE_STATE);
        if source.is_null() {
            return Err(Failure::Event);
        }
        CGEventSourceSetLocalEventsFilterDuringSuppressionState(
            source,
            PERMIT_LOCAL_EVENTS,
            SUPPRESSION_INTERVAL,
        );
        let down = CGEventCreateKeyboardEvent(source, code, true);
        let up = CGEventCreateKeyboardEvent(source, code, false);
        let ready = !down.is_null() && !up.is_null();
        if ready {
            CGEventSetFlags(down, 0);
            CGEventSetFlags(up, 0);
            CGEventPostToPid(pid as i32, down);
            std::thread::sleep(KEY_HOLD);
            CGEventPostToPid(pid as i32, up);
        }
        for object in [down, up, source] {
            if !object.is_null() {
                CFRelease(object as CFTypeRef);
            }
        }
        if ready { Ok(()) } else { Err(Failure::Event) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_map_to_their_virtual_key_codes() {
        let codes = [
            (Key::Tab, 48),
            (Key::Space, 49),
            (Key::Left, 123),
            (Key::Right, 124),
            (Key::Up, 126),
            (Key::Down, 125),
            (Key::Return, 36),
            (Key::Escape, 53),
            (Key::Backspace, 51),
        ];
        for (key, code) in codes {
            assert_eq!(virtual_key(key), code, "{}", key.name());
        }
    }

    #[test]
    fn every_failure_says_whether_a_key_was_sent() {
        for failure in [Failure::ModifierHeld, Failure::Event] {
            assert!(failure.nothing_sent(), "{failure}");
            assert!(failure.to_string().contains("no key was sent"), "{failure}");
        }
        let ax = Failure::Accessibility(-25204);
        assert!(!ax.nothing_sent());
        let text = ax.to_string();
        assert!(text.contains("-25204"), "{text}");
        assert!(text.contains("may have arrived"), "{text}");
        assert!(!text.contains("no key was sent"), "{text}");
    }

    #[test]
    fn a_key_that_was_never_posted_is_a_conflict_not_an_unknown() {
        assert!(matches!(
            Failure::ModifierHeld.error("Native Tab failed".into()),
            Error::Conflict(_)
        ));
        assert!(matches!(
            Failure::Event.error("Native Tab failed".into()),
            Error::Conflict(_)
        ));
        assert!(matches!(
            Failure::Accessibility(-25204).error("Native Tab failed".into()),
            Error::Unavailable(_)
        ));
    }
}
