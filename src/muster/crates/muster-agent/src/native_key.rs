//! Which route one application-directed key takes to a desktop app
//! (ADR 0006, amending archived ADR 0414 D8 and D9).
//!
//! Muster sends single keys only after its caller has proved the exact
//! focused element: Space on Claude's question Submit (ADR 0006), Backspace
//! on a proved Codex selection (ADR 0006), arrows and Return on a focused
//! menu item or slider (ADR 0007), Tab in a composer, Return in an Orca
//! terminal (ADR 0011). The platform adapter says whether it may post
//! events and posts the key. The route is decided here, once, before
//! anything is posted, so a key that may have arrived is never sent again by another
//! route (ADR 0006).

use std::sync::atomic::{AtomicU8, Ordering};

/// The keys Muster sends to a desktop app. Up, Down and Escape are sent
/// only by the AX agent (ADR 0024).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Tab,
    Space,
    Left,
    Right,
    Up,
    Down,
    Return,
    Escape,
    Backspace,
}

impl Key {
    pub const ALL: [Key; 9] = [
        Key::Tab,
        Key::Space,
        Key::Left,
        Key::Right,
        Key::Up,
        Key::Down,
        Key::Return,
        Key::Escape,
        Key::Backspace,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Tab => "Tab",
            Self::Space => "Space",
            Self::Left => "Left",
            Self::Right => "Right",
            Self::Up => "Up",
            Self::Down => "Down",
            Self::Return => "Return",
            Self::Escape => "Escape",
            Self::Backspace => "Backspace",
        }
    }

    /// The key a lower-case name like `return` stands for.
    pub fn parse(name: &str) -> Option<Key> {
        Self::ALL
            .into_iter()
            .find(|key| key.name().eq_ignore_ascii_case(name.trim()))
    }
}

/// How the key reaches the app. Neither route activates the app, raises a
/// window or moves the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// The deprecated Accessibility keyboard call to the application
    /// element. Measured on macOS 27.3 (ADR 0006): a Chromium app, which
    /// every app Muster keys is, takes it wherever it takes `Process`, and
    /// macOS does not count it as user activity. A background AppKit window
    /// did not take it.
    Accessibility,
    /// A key pair posted to the app's process, outside the HID stream: it
    /// moves none of the input counters local-input detection reads, and a
    /// background AppKit window takes it. But the posting process declares
    /// user activity to macOS (at most once every 5 s), which restarts the
    /// screen saver, display-sleep and auto-lock timers (ADR 0006).
    Process,
}

impl Route {
    pub fn name(self) -> &'static str {
        match self {
            Self::Accessibility => "accessibility",
            Self::Process => "process",
        }
    }
}

/// The local owner's switch: `muster debug key-route`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Setting {
    /// This build's choice, `Accessibility`: for the Chromium apps Muster
    /// keys, `Process` reaches no window the Accessibility call misses, and
    /// it counts as user activity (ADR 0006). A later build may choose
    /// `Process`, for example when a macOS beta stops delivering the
    /// Accessibility call (archived ADR 0414 D9).
    #[default]
    Auto,
    /// Always the deprecated Accessibility call.
    Accessibility,
    /// `Process` whenever the OS lets Muster post events.
    Process,
}

impl Setting {
    /// Every setting, the default first: the process-wide switch starts at
    /// code 0.
    const ALL: [Self; 3] = [Self::Auto, Self::Accessibility, Self::Process];

    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Accessibility => "accessibility",
            Self::Process => "process",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == text.trim())
    }

    fn code(self) -> u8 {
        self as u8
    }

    fn from_code(code: u8) -> Self {
        Self::ALL.get(code as usize).copied().unwrap_or_default()
    }
}

static SETTING: AtomicU8 = AtomicU8::new(0);

/// Kept for this process; the daemon stores it and applies it at start.
pub fn set_setting(setting: Setting) {
    SETTING.store(setting.code(), Ordering::Relaxed);
}

pub fn setting() -> Setting {
    Setting::from_code(SETTING.load(Ordering::Relaxed))
}

/// The route for one key. `post_access` is whether the OS lets this process
/// post events (on macOS, the Accessibility permission's Post Event
/// access); without it only the Accessibility call is possible, whatever
/// the setting.
pub fn route(setting: Setting, post_access: bool) -> Route {
    match setting {
        Setting::Process if post_access => Route::Process,
        Setting::Auto | Setting::Accessibility | Setting::Process => Route::Accessibility,
    }
}

/// `muster debug key-route status`.
pub fn describe(setting: Setting, post_access: Option<bool>) -> String {
    // i18n: command-line diagnostic
    let meaning = match setting {
        Setting::Auto => {
            "keys use the Accessibility call, this build's choice (ADR 0006); `process` posts them to the app's process instead"
        }
        Setting::Accessibility => "keys use the Accessibility call",
        Setting::Process => {
            "keys are posted to the app's process when Post Event access allows it; macOS counts each as user activity, which delays the screen saver and auto-lock (ADR 0006)"
        }
    };
    // i18n: command-line diagnostic
    let access = match post_access {
        Some(true) => "Post Event access: granted",
        Some(false) => "Post Event access: not granted, so keys use the Accessibility call",
        None => "Post Event access: not reported on this platform",
    };
    format!("{}: {meaning}. {access}", setting.name())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_keeps_the_accessibility_call() {
        for access in [false, true] {
            assert_eq!(route(Setting::Auto, access), Route::Accessibility);
            assert_eq!(route(Setting::Accessibility, access), Route::Accessibility);
        }
    }

    #[test]
    fn only_the_owner_turns_on_the_process_route_and_only_with_post_access() {
        assert_eq!(route(Setting::Process, true), Route::Process);
        assert_eq!(route(Setting::Process, false), Route::Accessibility);
    }

    #[test]
    fn settings_parse_by_name_and_survive_the_process_switch() {
        for setting in Setting::ALL {
            assert_eq!(Setting::parse(setting.name()), Some(setting));
            assert_eq!(Setting::from_code(setting.code()), setting);
        }
        assert_eq!(Setting::parse(" process "), Some(Setting::Process));
        assert_eq!(Setting::parse("key-window"), None);
        assert_eq!(Setting::parse("sometimes"), None);
        assert_eq!(Setting::from_code(200), Setting::Auto);
        // The switch starts at 0 before the daemon applies the stored one.
        assert_eq!(Setting::from_code(0), Setting::default());
    }

    #[test]
    fn the_process_switch_keeps_what_was_set() {
        // The only test in this crate that touches the switch.
        let before = setting();
        for chosen in Setting::ALL {
            set_setting(chosen);
            assert_eq!(setting(), chosen);
        }
        set_setting(before);
    }

    #[test]
    fn the_status_names_the_setting_and_the_access() {
        let denied = describe(Setting::Auto, Some(false));
        assert!(denied.starts_with("auto: "), "{denied}");
        assert!(denied.contains("ADR 0006"), "{denied}");
        assert!(
            denied.contains("Post Event access: not granted"),
            "{denied}"
        );
        let granted = describe(Setting::Process, Some(true));
        assert!(granted.starts_with("process: "), "{granted}");
        assert!(granted.contains("user activity"), "{granted}");
        assert!(granted.ends_with("Post Event access: granted"), "{granted}");
        let other = describe(Setting::Accessibility, None);
        assert!(other.starts_with("accessibility: "), "{other}");
        assert!(other.ends_with("not reported on this platform"), "{other}");
    }
}
