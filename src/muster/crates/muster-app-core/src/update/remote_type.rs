//! Typing into the open Remote session from a phone's keyboard, as it is
//! typed. A typed character or a named key becomes the key transitions a
//! desktop viewer sends (Windows virtual-key codes with the GameStream
//! modifier mask), so the host's own input method composes it exactly as it
//! does for the Windows and macOS viewers (ADR 0016). Text composed on
//! the phone, such as pinyin candidates or dictation, and clipboard text go
//! as text. Each intent is queued whole or not at all: an input queue that
//! overflows ends the session.

use super::*;
use muster_i18n::t;
use muster_proto::app::remote_type::Input as Typed;
use muster_proto::v1::desktop_keyboard::{Input, Stroke};
use muster_proto::v1::desktop_session_request::Action;

/// The most bytes one text input may carry (musterd's native viewer limit).
const TEXT_LIMIT: usize = 512;
/// The inputs one intent may queue at once. musterd's native viewer keeps
/// 24 per peer and refuses, ending the session, when they are not drained in
/// time; a single burst never exceeds that.
const BURST_LIMIT: usize = 24;
/// Shown instead of typing when one intent does not fit the input queue.
fn too_long() -> String {
    t!(remote_type::TOO_LONG)
}

const VK_TAB: u32 = 0x09;
const VK_RETURN: u32 = 0x0D;

// The GameStream modifier mask: 1 Shift, 2 Control, 4 Alt, 8 Meta (Command).
const SHIFT: u32 = 1;
const CONTROL: u32 = 2;
const ALT: u32 = 4;
const META: u32 = 8;
/// Each modifier's bit and the left-hand key that holds it: pressed in this
/// order, released in reverse.
const MODIFIERS: [(u32, u32); 4] = [(CONTROL, 0xA2), (ALT, 0xA4), (SHIFT, 0xA0), (META, 0x5B)];
/// The prefixes of a key name, and the modifier each holds.
const PREFIXES: [(&str, u32); 4] = [
    ("ctrl-", CONTROL),
    ("alt-", ALT),
    ("shift-", SHIFT),
    ("meta-", META),
];

/// The host's shortcut convention: Command on a Mac, Control elsewhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Host {
    Mac,
    Other,
}

pub(super) fn intent(state: &mut State, request: app::RemoteType) {
    // The same eligibility as a desktop viewer's keyboard input.
    let Some(session) = state.desktop_session.as_ref().filter(|s| {
        s.device == request.device
            && s.keyboard
            && s.id == request.session
            && state.screen == Screen::Remote
    }) else {
        return;
    };
    let Some(queue) = session.pointer.clone() else {
        return;
    };
    let id = session.id;
    let host = match crate::render::host_services(state, &session.device) {
        Some(("macos", _)) => Host::Mac,
        _ => Host::Other,
    };
    let Some(inputs) = request.input.as_ref().and_then(|i| inputs(i, host)) else {
        return;
    };
    if inputs.len() > queue.capacity().min(BURST_LIMIT) {
        state.toast(too_long(), true);
        return;
    }
    for input in inputs {
        let action = Action::Keyboard(v1::DesktopKeyboard {
            session: id,
            input: Some(input),
        });
        // Room was checked and only this reducer queues: this fails only
        // when the session has already ended.
        if queue.try_send(action).is_err() {
            state.desktop_session = None;
            log::warn!("Desktop viewer input queue could not accept typed keys");
            state.toast(t!(desktop_session::QUEUE_FULL), true);
            return;
        }
    }
}

/// What one intent types, in order; `None` when it names no key.
fn inputs(input: &Typed, host: Host) -> Option<Vec<Input>> {
    let mut out = Vec::new();
    match input {
        Typed::Text(text) => typed(text, &mut out),
        Typed::Key(name) => key(name, host, &mut out)?,
        Typed::Paste(text) => literal(text, &mut out),
    }
    Some(out)
}

/// One character is a key typed on the keyboard; anything longer was
/// composed on the phone and goes as it reads.
fn typed(text: &str, out: &mut Vec<Input>) {
    let mut chars = text.chars();
    if let (Some(c), None) = (chars.next(), chars.next())
        && let Some((code, shift)) = us_key(c)
    {
        press(code, if shift { SHIFT } else { 0 }, out);
        return;
    }
    literal(text, out);
}

/// Text the host types verbatim, in runs of at most `TEXT_LIMIT` bytes;
/// line breaks and tabs are their keys, other control characters dropped.
fn literal(text: &str, out: &mut Vec<Input>) {
    let mut run = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let code = match c {
            '\r' => {
                chars.next_if_eq(&'\n');
                VK_RETURN
            }
            '\n' => VK_RETURN,
            '\t' => VK_TAB,
            c if c.is_control() => continue,
            c => {
                if run.len() + c.len_utf8() > TEXT_LIMIT {
                    out.push(Input::Text(std::mem::take(&mut run)));
                }
                run.push(c);
                continue;
            }
        };
        if !run.is_empty() {
            out.push(Input::Text(std::mem::take(&mut run)));
        }
        press(code, 0, out);
    }
    if !run.is_empty() {
        out.push(Input::Text(run));
    }
}

/// A named key with optional `ctrl-`, `alt-`, `shift-` and `meta-` prefixes
/// in any order, or a host command such as `copy`.
fn key(name: &str, host: Host, out: &mut Vec<Input>) -> Option<()> {
    let mut rest = command(name, host).unwrap_or(name);
    let mut held = 0;
    'prefixes: loop {
        for (prefix, bit) in PREFIXES {
            if let Some(after) = rest.strip_prefix(prefix).filter(|r| !r.is_empty()) {
                held |= bit;
                rest = after;
                continue 'prefixes;
            }
        }
        break;
    }
    let (code, shift) = match named(rest) {
        Some(code) => (code, false),
        None => {
            let mut chars = rest.chars();
            let c = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            us_key(c)?
        }
    };
    press(code, held | if shift { SHIFT } else { 0 }, out);
    Some(())
}

/// The chord a host command takes on the host's platform.
fn command(name: &str, host: Host) -> Option<&'static str> {
    let mac = host == Host::Mac;
    Some(match name {
        "copy" if mac => "meta-c",
        "copy" => "ctrl-c",
        "cut" if mac => "meta-x",
        "cut" => "ctrl-x",
        "paste-host" if mac => "meta-v",
        "paste-host" => "ctrl-v",
        "select-all" if mac => "meta-a",
        "select-all" => "ctrl-a",
        "undo" if mac => "meta-z",
        "undo" => "ctrl-z",
        "redo" if mac => "meta-shift-z",
        "redo" => "ctrl-y",
        _ => return None,
    })
}

/// The virtual key of a named key.
fn named(name: &str) -> Option<u32> {
    Some(match name {
        "escape" => 0x1B,
        "tab" => VK_TAB,
        "enter" | "return" => VK_RETURN,
        "backspace" => 0x08,
        "delete" => 0x2E,
        "insert" => 0x2D,
        "space" => 0x20,
        "pageup" => 0x21,
        "pagedown" => 0x22,
        "end" => 0x23,
        "home" => 0x24,
        "left" => 0x25,
        "up" => 0x26,
        "right" => 0x27,
        "down" => 0x28,
        _ => {
            let digits = name.strip_prefix('f')?;
            if digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let n: u32 = digits.parse().ok()?;
            if !(1..=24).contains(&n) {
                return None;
            }
            0x6F + n
        }
    })
}

/// The US-layout key that types an ASCII character, and whether it takes
/// Shift: the physical position a desktop viewer would send.
fn us_key(c: char) -> Option<(u32, bool)> {
    const SHIFTED_DIGITS: &str = ")!@#$%^&*(";
    const PUNCTUATION: [(char, char, u32); 11] = [
        ('`', '~', 0xC0),
        ('-', '_', 0xBD),
        ('=', '+', 0xBB),
        ('[', '{', 0xDB),
        (']', '}', 0xDD),
        ('\\', '|', 0xDC),
        (';', ':', 0xBA),
        ('\'', '"', 0xDE),
        (',', '<', 0xBC),
        ('.', '>', 0xBE),
        ('/', '?', 0xBF),
    ];
    Some(match c {
        'a'..='z' => (c.to_ascii_uppercase() as u32, false),
        'A'..='Z' | '0'..='9' => (c as u32, c.is_ascii_uppercase()),
        ' ' => (0x20, false),
        _ => {
            if let Some(digit) = SHIFTED_DIGITS.find(c) {
                return Some((0x30 + digit as u32, true));
            }
            let (plain, _, code) = PUNCTUATION
                .iter()
                .find(|(plain, shifted, _)| *plain == c || *shifted == c)?;
            (*code, *plain != c)
        }
    })
}

/// One key pressed and released with `held` modifiers around it. Each
/// stroke carries the modifiers held after it, as a viewer reports them.
fn press(code: u32, held: u32, out: &mut Vec<Input>) {
    let stroke = |code, down, modifiers| {
        Input::Stroke(Stroke {
            code,
            down,
            modifiers,
        })
    };
    let modifiers = MODIFIERS.iter().filter(|(bit, _)| held & bit != 0);
    let mut mask = 0;
    for &(bit, key) in modifiers.clone() {
        mask |= bit;
        out.push(stroke(key, true, mask));
    }
    out.push(stroke(code, true, mask));
    out.push(stroke(code, false, mask));
    for &(bit, key) in modifiers.rev() {
        mask &= !bit;
        out.push(stroke(key, false, mask));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::DesktopSession;

    fn s(code: u32, down: bool, modifiers: u32) -> Input {
        Input::Stroke(Stroke {
            code,
            down,
            modifiers,
        })
    }
    fn t(text: &str) -> Input {
        Input::Text(text.into())
    }
    fn text(value: &str) -> Vec<Input> {
        inputs(&Typed::Text(value.into()), Host::Other).unwrap()
    }
    fn key(name: &str, host: Host) -> Option<Vec<Input>> {
        inputs(&Typed::Key(name.into()), host)
    }

    #[test]
    fn a_typed_character_is_its_us_key_with_shift_when_it_needs_it() {
        assert_eq!(text("a"), [s(0x41, true, 0), s(0x41, false, 0)]);
        assert_eq!(text("7"), [s(0x37, true, 0), s(0x37, false, 0)]);
        assert_eq!(text(" "), [s(0x20, true, 0), s(0x20, false, 0)]);
        let shifted = |code| {
            vec![
                s(0xA0, true, 1),
                s(code, true, 1),
                s(code, false, 1),
                s(0xA0, false, 0),
            ]
        };
        assert_eq!(text("A"), shifted(0x41));
        assert_eq!(text("?"), shifted(0xBF));
        assert_eq!(text("!"), shifted(0x31));
        assert_eq!(text(")"), shifted(0x30));
        assert_eq!(text(":"), shifted(0xBA));
        assert_eq!(text("\""), shifted(0xDE));
        assert_eq!(text("~"), shifted(0xC0));
        assert_eq!(text("/"), [s(0xBF, true, 0), s(0xBF, false, 0)]);
        assert_eq!(text("'"), [s(0xDE, true, 0), s(0xDE, false, 0)]);
    }

    #[test]
    fn every_printable_ascii_character_has_a_key() {
        for c in ' '..='~' {
            assert!(us_key(c).is_some(), "{c:?}");
        }
    }

    #[test]
    fn line_breaks_and_tabs_are_their_keys() {
        let enter = [s(0x0D, true, 0), s(0x0D, false, 0)];
        assert_eq!(text("\n"), enter);
        assert_eq!(text("\r"), enter);
        assert_eq!(text("\t"), [s(0x09, true, 0), s(0x09, false, 0)]);
        assert_eq!(
            inputs(&Typed::Paste("ab\r\ncd\n\tx".into()), Host::Other).unwrap(),
            [
                t("ab"),
                s(0x0D, true, 0),
                s(0x0D, false, 0),
                t("cd"),
                s(0x0D, true, 0),
                s(0x0D, false, 0),
                s(0x09, true, 0),
                s(0x09, false, 0),
                t("x"),
            ]
        );
    }

    #[test]
    fn text_composed_on_the_phone_goes_as_text() {
        assert_eq!(text("你好"), [t("你好")]);
        assert_eq!(text("好"), [t("好")]);
        assert_eq!(text("，"), [t("，")]);
        assert_eq!(text("👍🏽"), [t("👍🏽")]);
        // Letters committed from the pinyin composer or dictation are not
        // composed a second time by the host's input method.
        assert_eq!(text("nihao"), [t("nihao")]);
        assert_eq!(text("Hi 你"), [t("Hi 你")]);
        // Control characters never reach the host as text.
        assert_eq!(text("a\u{7}b\u{7f}"), [t("ab")]);
        assert!(text("\u{1b}").is_empty());
        assert!(text("").is_empty());
    }

    #[test]
    fn long_text_is_split_on_character_boundaries() {
        let long = "é".repeat(300) + &"x".repeat(100);
        let out = inputs(&Typed::Paste(long.clone()), Host::Other).unwrap();
        let runs: Vec<&str> = out
            .iter()
            .map(|i| match i {
                Input::Text(t) => t.as_str(),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(runs.len(), 2);
        assert!(runs.iter().all(|r| !r.is_empty() && r.len() <= TEXT_LIMIT));
        assert_eq!(runs.concat(), long);
    }

    #[test]
    fn named_keys_and_chords_hold_their_modifiers_around_the_key() {
        let host = Host::Other;
        assert_eq!(
            key("enter", host).unwrap(),
            [s(0x0D, true, 0), s(0x0D, false, 0)]
        );
        assert_eq!(
            key("f5", host).unwrap(),
            [s(0x74, true, 0), s(0x74, false, 0)]
        );
        assert_eq!(key("f24", host).unwrap()[0], s(0x87, true, 0));
        assert_eq!(key("pagedown", host).unwrap()[0], s(0x22, true, 0));
        assert_eq!(
            key("ctrl-c", host).unwrap(),
            [
                s(0xA2, true, 2),
                s(0x43, true, 2),
                s(0x43, false, 2),
                s(0xA2, false, 0),
            ]
        );
        // Any order; pressed in one fixed order, released in reverse.
        let chord = [
            s(0xA2, true, 2),
            s(0xA4, true, 6),
            s(0xA0, true, 7),
            s(0x5B, true, 15),
            s(0x25, true, 15),
            s(0x25, false, 15),
            s(0x5B, false, 7),
            s(0xA0, false, 6),
            s(0xA4, false, 2),
            s(0xA2, false, 0),
        ];
        assert_eq!(key("meta-shift-alt-ctrl-left", host).unwrap(), chord);
        assert_eq!(key("ctrl-alt-shift-meta-left", host).unwrap(), chord);
        // A shifted character implies Shift; the prefix may also name it.
        let shift_tab = [
            s(0xA0, true, 1),
            s(0x09, true, 1),
            s(0x09, false, 1),
            s(0xA0, false, 0),
        ];
        assert_eq!(key("shift-tab", host).unwrap(), shift_tab);
        assert_eq!(key("meta-?", host), key("meta-shift-/", host));
        assert_eq!(key("ctrl--", host).unwrap()[1], s(0xBD, true, 2));
        assert_eq!(key("a", host).unwrap(), text("a"));
    }

    #[test]
    fn unknown_key_names_type_nothing() {
        for name in [
            "", "ctrl-", "shift-", "hyper-a", "ab", "f0", "f25", "f05", "f+1", "Enter", "你",
            "ctrl-é",
        ] {
            assert_eq!(key(name, Host::Other), None, "{name}");
        }
    }

    #[test]
    fn host_commands_follow_the_hosts_shortcut_convention() {
        for (name, other, mac) in [
            ("copy", "ctrl-c", "meta-c"),
            ("cut", "ctrl-x", "meta-x"),
            ("paste-host", "ctrl-v", "meta-v"),
            ("select-all", "ctrl-a", "meta-a"),
            ("undo", "ctrl-z", "meta-z"),
            ("redo", "ctrl-y", "meta-shift-z"),
        ] {
            assert_eq!(key(name, Host::Other), key(other, Host::Other), "{name}");
            assert_eq!(key(name, Host::Mac), key(mac, Host::Mac), "{name}");
        }
        assert_eq!(key("meta-c", Host::Mac).unwrap()[0], s(0x5B, true, 8));
    }

    fn typing_state(capacity: usize) -> (State, mpsc::Receiver<Action>) {
        let mut state = State::new(false, None);
        let (watch, _) = state.new_watch();
        let (queue, rx) = mpsc::channel(capacity);
        state.desktop_session = Some(DesktopSession {
            pointer: Some(queue),
            held: Default::default(),
            keyboard: true,
            mouse: true,
            jpeg: Vec::new(),
            opened_from: Screen::Remote,
            device: "host".into(),
            id: 7,
            status: String::new(),
            takeover: None,
            _watch: watch,
        });
        state.go(Screen::Remote);
        (state, rx)
    }

    fn request(input: Typed) -> app::RemoteType {
        app::RemoteType {
            device: "host".into(),
            session: 7,
            input: Some(input),
        }
    }

    fn queued(rx: &mut mpsc::Receiver<Action>) -> Vec<Input> {
        std::iter::from_fn(|| rx.try_recv().ok())
            .map(|action| match action {
                Action::Keyboard(k) => {
                    assert_eq!(k.session, 7);
                    k.input.unwrap()
                }
                other => panic!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn typing_queues_strokes_for_the_open_keyboard_session_only() {
        let (mut state, mut rx) = typing_state(32);
        intent(&mut state, request(Typed::Text("A".into())));
        assert_eq!(queued(&mut rx), text("A"));
        // Another session, device or screen, or no keyboard: nothing.
        let mut stale = request(Typed::Text("a".into()));
        stale.session = 6;
        intent(&mut state, stale);
        let mut other = request(Typed::Text("a".into()));
        other.device = "other".into();
        intent(&mut state, other);
        state.go(Screen::Terminals);
        intent(&mut state, request(Typed::Text("a".into())));
        state.go(Screen::Remote);
        state.desktop_session.as_mut().unwrap().keyboard = false;
        intent(&mut state, request(Typed::Text("a".into())));
        assert!(queued(&mut rx).is_empty());
        assert!(state.toasts.is_empty());
    }

    #[test]
    fn copy_follows_the_platform_the_host_reported() {
        let (mut state, mut rx) = typing_state(32);
        intent(&mut state, request(Typed::Key("copy".into())));
        assert_eq!(queued(&mut rx), key("ctrl-c", Host::Other).unwrap());
        state.known_hosts.insert(
            "host".into(),
            crate::state::KnownHost {
                platform: "macos".into(),
                services: Vec::new(),
            },
        );
        intent(&mut state, request(Typed::Key("copy".into())));
        assert_eq!(queued(&mut rx), key("meta-c", Host::Mac).unwrap());
    }

    #[test]
    fn input_that_does_not_fit_the_queue_is_refused_whole_and_keeps_the_session() {
        let (mut state, mut rx) = typing_state(32);
        // 8 lines: 8 text runs and 7 Returns of two strokes each.
        let lines = ["line"; 8].join("\n");
        intent(&mut state, request(Typed::Paste(lines)));
        assert_eq!(queued(&mut rx).len(), 22);
        // 9 lines need 25 inputs: more than one burst may queue.
        let lines = ["line"; 9].join("\n");
        intent(&mut state, request(Typed::Paste(lines)));
        assert!(queued(&mut rx).is_empty());
        assert_eq!(state.toasts.last().unwrap().text, too_long());
        assert!(state.desktop_session.is_some());
        // A queue that is still draining has less room.
        let (mut state, mut rx) = typing_state(3);
        intent(&mut state, request(Typed::Text("A".into())));
        assert!(queued(&mut rx).is_empty());
        assert_eq!(state.toasts.last().unwrap().text, too_long());
        intent(&mut state, request(Typed::Text("a".into())));
        assert_eq!(queued(&mut rx), text("a"));
        assert!(state.desktop_session.is_some());
    }

    #[test]
    fn unknown_keys_and_empty_text_queue_nothing() {
        let (mut state, mut rx) = typing_state(32);
        intent(&mut state, request(Typed::Key("hyper-a".into())));
        intent(&mut state, request(Typed::Text(String::new())));
        let mut empty = request(Typed::Text("a".into()));
        empty.input = None;
        intent(&mut state, empty);
        assert!(queued(&mut rx).is_empty());
        assert!(state.toasts.is_empty());
    }
}
