//! The state of a target app's window frame (ADR 0343 D5).
//!
//! "No usable desktop session window" used to cover five different facts:
//! a locked screen, a failed read of the window list, an app with no
//! window, an app whose windows are all minimized, and an app showing only
//! dialogs. They differ in whether waiting helps and in what the user can
//! do, so the frame names which one it is.
use crate::ax_engine::failure::{AxFailure, Kind};

/// The AX statuses that mean "this attribute has nothing to report", as
/// opposed to a failed read.
const NO_VALUE: [i32; 2] = [-25205, -25212];

/// What one read of the app's window list showed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Windows {
    /// The AX status of a failed read of the window list.
    pub read_error: Option<i32>,
    /// Windows the app listed, of any kind.
    pub listed: usize,
    /// Of those, standard windows that can show a session: not a dialog,
    /// not a floating panel.
    pub eligible: usize,
    /// Of the eligible ones, those that are minimized.
    pub minimized: usize,
}

/// Why no window of the app can be used, or that one can.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameState {
    /// The screen is locked: Electron apps expose no windows then.
    ScreenLocked,
    /// The window list could not be read. Not the same as an empty list.
    WindowsUnreadable(i32),
    NoWindows,
    /// Only dialogs or floating panels are open.
    NoSessionWindow,
    /// Every window that could show a session is minimized.
    OnlyMinimized,
    Ready,
}

impl FrameState {
    /// The state of an app whose window list read as `windows`.
    /// `minimized_usable` is whether the caller can read a minimized window
    /// in place, as an inspection of an exact session can.
    pub fn of(screen_locked: bool, windows: &Windows, minimized_usable: bool) -> Self {
        if screen_locked {
            return Self::ScreenLocked;
        }
        if let Some(code) = windows.read_error
            && !NO_VALUE.contains(&code)
        {
            return Self::WindowsUnreadable(code);
        }
        if windows.listed == 0 {
            Self::NoWindows
        } else if windows.eligible == 0 {
            Self::NoSessionWindow
        } else if windows.minimized >= windows.eligible && !minimized_usable {
            Self::OnlyMinimized
        } else {
            Self::Ready
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::ScreenLocked => "screen_locked",
            Self::WindowsUnreadable(_) => "windows_unreadable",
            Self::NoWindows => "no_windows",
            Self::NoSessionWindow => "no_session_window",
            Self::OnlyMinimized => "only_minimized",
            Self::Ready => "ready",
        }
    }

    /// The failure of an operation that found no usable window in this
    /// state. A failed read may pass, so the step that saw it may repeat
    /// it; the other states do not change by reading again.
    pub fn failure(self) -> AxFailure {
        let stage = "frame";
        match self {
            Self::ScreenLocked => AxFailure::new(Kind::ScreenLocked, stage),
            Self::WindowsUnreadable(code) => AxFailure::new(Kind::NodeRead, stage).with_code(code),
            // `Ready` with no window chosen: the list changed under the
            // choice. Reading again can settle it.
            Self::Ready => AxFailure::new(Kind::Stale, stage),
            Self::NoWindows | Self::NoSessionWindow | Self::OnlyMinimized => {
                AxFailure::new(Kind::NoWindows, stage)
            }
        }
    }

    /// What to tell the client. It starts with the sentence clients have
    /// always been shown and adds which case it is.
    pub fn message(self) -> String {
        let reason = match self {
            Self::ScreenLocked => "the screen is locked".to_owned(),
            Self::WindowsUnreadable(code) => {
                format!("the app did not answer for its windows, status {code}")
            }
            Self::NoWindows => "the app has no open window".to_owned(),
            Self::NoSessionWindow => "the app shows only a dialog or panel".to_owned(),
            Self::OnlyMinimized => "every window of the app is minimized".to_owned(),
            Self::Ready => "its windows changed while they were read".to_owned(),
        };
        format!("No usable desktop session window ({reason})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;
    use crate::ax_engine::failure::Class;

    fn windows(listed: usize, eligible: usize, minimized: usize) -> Windows {
        Windows {
            read_error: None,
            listed,
            eligible,
            minimized,
        }
    }

    #[test]
    fn each_cause_of_no_usable_window_is_its_own_state() {
        let of = |w: Windows| FrameState::of(false, &w, false);
        assert_eq!(of(windows(0, 0, 0)), FrameState::NoWindows);
        assert_eq!(of(windows(2, 0, 0)), FrameState::NoSessionWindow);
        assert_eq!(of(windows(2, 2, 2)), FrameState::OnlyMinimized);
        assert_eq!(of(windows(3, 2, 1)), FrameState::Ready);
        // A locked screen explains whatever the list says.
        assert_eq!(
            FrameState::of(true, &windows(3, 2, 0), false),
            FrameState::ScreenLocked
        );
        // An inspection reads a minimized window in place.
        assert_eq!(
            FrameState::of(false, &windows(2, 2, 2), true),
            FrameState::Ready
        );
    }

    #[test]
    fn a_failed_read_of_the_window_list_is_not_an_empty_list() {
        let failed = |code| Windows {
            read_error: Some(code),
            ..Default::default()
        };
        let state = FrameState::of(false, &failed(-25204), false);
        assert_eq!(state, FrameState::WindowsUnreadable(-25204));
        let failure = state.failure();
        assert_eq!(
            (failure.class, failure.kind, failure.code),
            (Class::Transient, Kind::NodeRead, Some(-25204))
        );
        // "No value" and "unsupported" are the app saying it has none.
        for code in NO_VALUE {
            assert_eq!(
                FrameState::of(false, &failed(code), false),
                FrameState::NoWindows
            );
        }
    }

    #[test]
    fn every_state_keeps_the_sentence_and_the_error_variant_clients_know() {
        for state in [
            FrameState::ScreenLocked,
            FrameState::WindowsUnreadable(-25204),
            FrameState::NoWindows,
            FrameState::NoSessionWindow,
            FrameState::OnlyMinimized,
            FrameState::Ready,
        ] {
            let message = state.message();
            assert!(
                message.starts_with("No usable desktop session window ("),
                "{message}"
            );
            assert!(
                matches!(state.failure().into_error(message), Error::Unavailable(_)),
                "{state:?}"
            );
        }
        assert_eq!(FrameState::NoWindows.failure().class, Class::Definite);
        assert_eq!(FrameState::ScreenLocked.failure().kind, Kind::ScreenLocked);
    }
}
