//! The engine's only view of the macOS shim (docs/DESK_INPUT_SPEC.md
//! section 4, R33–R82).
//!
//! The shim performs OS calls only (R9); every decision about where input
//! goes is made by the engine in this crate (R8). The engine drives the shim
//! exclusively through the [`Shim`] trait, with typed values in place of the
//! C ABI's integers and fixed-width structs. `muster-platform` implements the
//! trait over the `muster_input_*` C functions (R33, R34); tests and the
//! `sim` feature implement it in Rust. Shim records reach the engine as
//! [`ShimRecord`] values and are validated by
//! [`RecordValidator`](crate::validate::RecordValidator) before any field is
//! used (R11).
//!
//! No method posts Unicode strings: physical keys are forwarded and
//! characters are composed on the target (R123).

use muster_core::DeviceId;

use crate::event::{Button, Delta, LocalPoint, MomentumPhase, ScrollPhase};
use crate::geometry::{Panel, Rect};
use crate::keymap::macos::{flags, vk};
use crate::validate::ShimRecord;

/// The ABI version `muster_input_abi_version()` must return; the adapter
/// refuses to run on a mismatch (R34).
pub const ABI_VERSION: u32 = 1;

/// The failure codes of `mi_status` (R35).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShimError {
    /// `MI_E_ARG`: an argument failed the shim's validation (R11).
    Arg,
    /// `MI_E_STATE`: wrong lifecycle or mode state (R67, R68).
    State,
    /// `MI_E_TAP`: `CGEventTapCreate` returned NULL.
    Tap,
    /// `MI_E_DENIED`: a preflight refused.
    Denied,
    /// `MI_E_LOCKED`: console locked or not on console; nothing posted (R63).
    Locked,
    /// `MI_E_INHIBITED`: the Rust inhibit is set; nothing posted (R64).
    Inhibited,
    /// `MI_E_LATCHED`: the local-restore latch is set (R85).
    Latched,
    /// `MI_E_STALE`: a generation or restore id older than the current one
    /// (R46).
    Stale,
    /// `MI_E_CG`: a CoreGraphics call failed, with its `CGError` where the
    /// call reports one (0 otherwise).
    Cg(i32),
    /// `MI_E_FULL`: a held set or table is at capacity.
    Full,
    /// `MI_E_THREAD`: a shim thread failed (R41).
    Thread,
    /// `MI_E_INTERNAL`, including a caught Objective-C exception (R38).
    Internal,
    /// A status outside R35; treated like `Internal`.
    Unknown(i32),
}

/// The success codes of `mi_status` (R35).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Posted {
    /// `MI_OK`.
    Done,
    /// `MI_NOOP`: accepted, nothing to do (for example an up for a key that
    /// was not injected, R58, R61).
    Noop,
}

pub type ShimResult<T> = Result<T, ShimError>;

impl ShimError {
    /// Decodes an `mi_status` (R35). `cg_error` is the out parameter of the
    /// calls that report a `CGError`, 0 otherwise.
    pub fn from_status(status: i32, cg_error: i32) -> ShimResult<Posted> {
        match status {
            0 => Ok(Posted::Done),
            1 => Ok(Posted::Noop),
            -1 => Err(ShimError::Arg),
            -2 => Err(ShimError::State),
            -3 => Err(ShimError::Tap),
            -4 => Err(ShimError::Denied),
            -5 => Err(ShimError::Locked),
            -6 => Err(ShimError::Inhibited),
            -7 => Err(ShimError::Latched),
            -8 => Err(ShimError::Stale),
            -9 => Err(ShimError::Cg(cg_error)),
            -10 => Err(ShimError::Full),
            -11 => Err(ShimError::Thread),
            -12 => Err(ShimError::Internal),
            other => Err(ShimError::Unknown(other)),
        }
    }

    /// The `mi_status` value of this error.
    pub fn status(self) -> i32 {
        match self {
            ShimError::Arg => -1,
            ShimError::State => -2,
            ShimError::Tap => -3,
            ShimError::Denied => -4,
            ShimError::Locked => -5,
            ShimError::Inhibited => -6,
            ShimError::Latched => -7,
            ShimError::Stale => -8,
            ShimError::Cg(_) => -9,
            ShimError::Full => -10,
            ShimError::Thread => -11,
            ShimError::Internal => -12,
            ShimError::Unknown(code) => code,
        }
    }

    /// Whether this error is an adapter failure in the sense of R143
    /// (`MI_E_INTERNAL`, `MI_E_THREAD`, or a status the engine does not
    /// know).
    pub fn is_adapter_failure(self) -> bool {
        matches!(
            self,
            ShimError::Internal | ShimError::Thread | ShimError::Unknown(_)
        )
    }
}

/// `mi_mode`: the shim's per-event decision mode, published with a
/// generation (R46).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TapMode {
    /// `MI_MODE_PASS`: hardware input reaches local applications.
    Pass,
    /// `MI_MODE_SUPPRESS`: hardware input is recorded and suppressed.
    Suppress,
}

/// `mi_tap_location` (R42). `kCGHIDEventTap` is not offered: only root may
/// tap there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TapLocation {
    /// `kCGSessionEventTap`, the default.
    Session,
    /// `kCGAnnotatedSessionEventTap`, diagnostics only.
    AnnotatedSession,
}

/// `mi_tap_option` (R42, R43).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TapOption {
    Filter,
    /// Pointer motion only (bit 5), for a locked source (R43, R93).
    ListenOnly,
}

/// The `CGEventType` values a filtering tap may request (R43), without
/// type 40, which is added only on macOS 26 or later ([`capture_mask`]).
pub const CAPTURE_TYPES: [u32; 23] = [
    1, 2, 3, 4, 5, 6, 7, 10, 11, 12, 22, 25, 26, 27, 23, 24, 18, 29, 30, 31, 32, 33, 34,
];
/// `NSEventTypeMouseCancelled`, macOS 26 and later (R43).
pub const MOUSE_CANCELLED: u32 = 40;
/// The only bit a listen-only tap may request: mouse moved (R43, R93).
pub const LISTEN_ONLY_MASK: u64 = 1 << 5;

/// The event mask the engine requests for a filtering capture tap on a
/// macOS major version (R43): every allowed type, and mouse-cancelled only
/// on macOS 26 or later. Types 19 and 20 are never requested.
pub fn capture_mask(macos_major: u32) -> u64 {
    let mut mask = CAPTURE_TYPES.iter().fold(0u64, |m, t| m | 1 << t);
    if macos_major >= 26 {
        mask |= 1 << MOUSE_CANCELLED;
    }
    mask
}

/// What `post_repair_up` releases (R65).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RepairKind {
    /// A key up; `code` is a virtual key below 128.
    Key,
    /// A button up; `code` is a button number up to 31.
    Button,
}

/// `mi_console` (R74). The shim fails closed: an unreadable session
/// dictionary reads as not on console and locked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ConsoleSample {
    pub on_console: bool,
    pub login_done: bool,
    pub screen_locked: bool,
    pub uid_matches: bool,
}

impl ConsoleSample {
    /// A console a person can use: on console, logged in, unlocked, this
    /// user's session.
    pub const UNLOCKED: ConsoleSample = ConsoleSample {
        on_console: true,
        login_done: true,
        screen_locked: false,
        uid_matches: true,
    };

    /// Whether input may be posted (R63, R91).
    pub fn usable(&self) -> bool {
        self.on_console && self.login_done && !self.screen_locked && self.uid_matches
    }
}

/// The answer of `key_state` / `button_state` (R122).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct HeldState {
    /// Down in the injection source's state table.
    pub down: bool,
    /// Down in the shim's physical-held bitmaps (the hardware holds it).
    pub physically_down: bool,
}

/// The shim's injected-held bitmaps (`injected_state`, R65).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct InjectedState {
    /// Bit `n` for virtual key `n` (0..128).
    pub keys: u128,
    /// Bit `n` for CoreGraphics button `n`.
    pub buttons: u32,
}

/// One display from `muster_input_displays` (R72).
#[derive(Clone, Debug, PartialEq)]
pub struct ShimDisplay {
    /// `CGDirectDisplayID`, session-local; never used as an identity.
    pub id: u32,
    /// The stable display UUID; empty when the display has none.
    pub uuid: String,
    pub is_main: bool,
    pub is_builtin: bool,
    pub is_mirror_secondary: bool,
    /// `CGDisplayBounds`, local coordinates in points.
    pub bounds: Rect,
}

/// The panels a Mac contributes to the desk (R72): its non-mirror displays
/// that have a UUID, with panel id `<device id>:<display UUID>`. A panel's
/// desk frame starts equal to its local bounds; the arrangement moves it.
/// An empty result means the Mac has no usable display and is unavailable,
/// not in error.
pub fn usable_panels(device: &DeviceId, displays: &[ShimDisplay]) -> Vec<Panel> {
    displays
        .iter()
        .filter(|d| !d.is_mirror_secondary && !d.uuid.is_empty())
        .map(|d| Panel {
            id: Panel::id_for(device, &d.uuid),
            device: *device,
            name: String::new(),
            local: d.bounds,
            frame: d.bounds,
        })
        .collect()
}

/// `mi_access` (R104 `Access`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Access {
    Granted,
    Denied,
    NotDetermined,
}

/// `mi_permissions` (R79, R104).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct InputPermissions {
    pub accessibility: Access,
    pub input_monitoring: Access,
    pub listen_event: Access,
    pub post_event: Access,
    pub hid_post: Access,
}

/// `mi_request` (R79): which grant one explicit owner action asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PermissionRequest {
    Accessibility,
    InputMonitoring,
    ListenEvent,
    PostEvent,
}

/// `mi_status_report` (R82): counters only, never key codes or characters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ShimStatusReport {
    pub tap_enabled: bool,
    pub effective_mask: u64,
    pub queue_depth: u32,
    pub queue_capacity: u32,
    pub recorded: u64,
    pub dropped_pass: u64,
    pub lost_motion: u64,
    pub suppressed: u64,
    pub passed_preheld: u64,
    pub other_synthetic: u64,
    pub ours_seen: u64,
    pub marker_pid_mismatch: u64,
    pub postheld_suppressed: u64,
    pub t1_stall_restores: u64,
    pub tap_disabled_timeout: u64,
    pub tap_disabled_user: u64,
    pub tap_reenabled: u64,
    pub watchdog_trips: u64,
    pub overflow_escapes: u64,
    pub chord_hits: u64,
    pub last_heartbeat_age_ms: u64,
    pub t1_tick: u64,
    pub callback_p50_us: u32,
    pub callback_p99_us: u32,
    pub callback_max_us: u32,
    pub latched: bool,
    pub restore_id: u64,
    pub hidden_by_shim: bool,
    pub dissociated_by_shim: bool,
    pub inhibit: bool,
}

/// The fields of one injected scroll event (R59); the location and flags
/// are separate arguments of [`Shim::post_scroll`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollPost {
    /// Pixel units (field 88) rather than lines.
    pub continuous: bool,
    /// Fixed-point line deltas (fields 93/94).
    pub lines: Delta,
    /// Point deltas (fields 96/97).
    pub pixels: Delta,
    pub phase: ScrollPhase,
    pub momentum: MomentumPhase,
}

/// One emergency chord (`mi_chord`, R88, R89): a key and the exact set of
/// Shift, Control, Option and Command that must be held.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Chord {
    pub keycode: u16,
    /// A subset of [`flags::CHORD_MODIFIERS`].
    pub required_flags: u64,
}

/// At most four chords are configured (R10, section 4.2).
pub const MAX_CHORDS: usize = 4;

/// The engine's part of `mi_config` (section 4.2): what Rust passes to
/// `muster_input_create`. `muster-platform` adds the notify callback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShimConfig {
    /// Records, a power of two in 256..=4096.
    pub queue_capacity: u32,
    /// 500..=5000 ms (R83).
    pub heartbeat_timeout_ms: u32,
    /// 20..=500 ms and at most a quarter of the heartbeat timeout (R83).
    pub watchdog_period_ms: u32,
    /// Nonzero; high 32 bits `'MUST'`, low 32 bits random per create (R48).
    pub marker: u64,
    /// `CGEventSourceStateID` for injection; 1 is HIDSystemState (R60,
    /// OPEN-2).
    pub inject_state_id: i32,
    /// One to four chords (R89).
    pub chords: Vec<Chord>,
}

/// The high 32 bits of every marker: ASCII `MUST` (R48).
pub const MARKER_TAG: u64 = 0x4D55_5354;
/// `kCGEventSourceStateHIDSystemState` (R60).
pub const HID_SYSTEM_STATE: i32 = 1;

impl ShimConfig {
    /// The default configuration (section 4.2): 1024 records, 1000 ms
    /// heartbeat timeout, 100 ms watchdog period, HIDSystemState injection,
    /// and exactly one chord, Control+Option+Shift+X (R89; owner decision
    /// 11). `marker_low` must be random per create.
    pub fn new(marker_low: u32) -> ShimConfig {
        ShimConfig {
            queue_capacity: 1024,
            heartbeat_timeout_ms: 1000,
            watchdog_period_ms: 100,
            marker: MARKER_TAG << 32 | u64::from(marker_low),
            inject_state_id: HID_SYSTEM_STATE,
            chords: vec![Chord {
                keycode: vk::ANSI_X,
                required_flags: flags::CONTROL | flags::ALTERNATE | flags::SHIFT,
            }],
        }
    }

    /// Whether every field is within the ranges of section 4.2.
    pub fn is_valid(&self) -> bool {
        self.queue_capacity.is_power_of_two()
            && (256..=4096).contains(&self.queue_capacity)
            && (500..=5000).contains(&self.heartbeat_timeout_ms)
            && (20..=500).contains(&self.watchdog_period_ms)
            && self.watchdog_period_ms <= self.heartbeat_timeout_ms / 4
            && self.marker >> 32 == MARKER_TAG
            && !self.chords.is_empty()
            && self.chords.len() <= MAX_CHORDS
            && self
                .chords
                .iter()
                .all(|c| c.required_flags & !flags::CHORD_MODIFIERS == 0 && c.keycode < 128)
    }
}

/// The shim as the engine sees it (section 4). Every method maps to one
/// `muster_input_*` function; arguments and results are typed values.
/// Methods take `&mut self` because the handle is used from one thread at a
/// time (R37); the handle-less queries are on the trait too so that one
/// fake can stand in for all of them.
pub trait Shim {
    /// `set_mode` (R46). `MI_E_STALE` for a generation below the current
    /// one, `MI_E_LATCHED` for Suppress while the restore latch is set.
    fn set_mode(&mut self, mode: TapMode, generation: u64) -> ShimResult<()>;
    /// `ack_restore` (R85): clears the latch after the engine processed the
    /// restore.
    fn ack_restore(&mut self, restore_id: u64) -> ShimResult<()>;
    /// `tap_start` (R42–R44); returns the measured effective mask.
    fn tap_start(
        &mut self,
        location: TapLocation,
        option: TapOption,
        requested_mask: u64,
    ) -> ShimResult<u64>;
    /// `tap_stop` (R45).
    fn tap_stop(&mut self) -> ShimResult<()>;
    /// `drain` (R51): copies up to `out.len()` records in order without
    /// blocking; sticky notices come first (R54).
    fn drain(&mut self, out: &mut [ShimRecord]) -> ShimResult<usize>;
    /// `wait` (R51): true when records are ready, false on timeout.
    fn wait(&mut self, timeout_ms: u32) -> ShimResult<bool>;
    /// `heartbeat` (R80, R83).
    fn heartbeat(&mut self) -> ShimResult<()>;
    /// `status` (R82).
    fn status(&mut self) -> ShimResult<ShimStatusReport>;

    /// `post_motion` (R57): a mouse-moved event, or a drag of `drag` (the
    /// lowest-numbered button held on this target).
    fn post_motion(
        &mut self,
        at: LocalPoint,
        delta: Delta,
        drag: Option<Button>,
        click_state: u8,
        flags: u64,
    ) -> ShimResult<Posted>;
    /// `post_button` (R58).
    fn post_button(
        &mut self,
        button: Button,
        down: bool,
        at: LocalPoint,
        click_state: u8,
        flags: u64,
    ) -> ShimResult<Posted>;
    /// `post_scroll` (R59).
    fn post_scroll(
        &mut self,
        at: LocalPoint,
        scroll: &ScrollPost,
        flags: u64,
    ) -> ShimResult<Posted>;
    /// `post_key` (R61): `vk` is a macOS virtual key below 128.
    fn post_key(
        &mut self,
        vk: u16,
        down: bool,
        autorepeat: bool,
        flags: u64,
        keyboard_type: u8,
    ) -> ShimResult<Posted>;
    /// `release_all` (R62): releases everything injected, at `at` or at the
    /// current cursor location; returns the number of events posted.
    fn release_all(&mut self, at: Option<LocalPoint>) -> ShimResult<u32>;
    /// `set_inhibit` (R64).
    fn set_inhibit(&mut self, inhibit: bool) -> ShimResult<()>;
    /// `injected_state` (R65).
    fn injected_state(&mut self) -> ShimResult<InjectedState>;
    /// `post_repair_up` (R65): exactly one up, bitmaps unchanged.
    fn post_repair_up(
        &mut self,
        kind: RepairKind,
        code: u16,
        at: Option<LocalPoint>,
        flags: u64,
    ) -> ShimResult<Posted>;

    /// `warp` (R66).
    fn warp(&mut self, at: LocalPoint, reassociate: bool) -> ShimResult<()>;
    /// `associate` (R67).
    fn associate(&mut self, connected: bool) -> ShimResult<()>;
    /// `cursor_hide` (R68, R69). Success means a hide was requested, not
    /// that the cursor is hidden.
    fn cursor_hide(&mut self) -> ShimResult<()>;
    /// `cursor_show` (R68).
    fn cursor_show(&mut self) -> ShimResult<()>;
    /// `cursor_location` (R71).
    fn cursor_location(&mut self) -> ShimResult<LocalPoint>;

    /// `displays` (R72).
    fn displays(&mut self) -> ShimResult<Vec<ShimDisplay>>;
    /// `console` (R74).
    fn console(&mut self) -> ShimResult<ConsoleSample>;
    /// `secure_input` (R75).
    fn secure_input(&mut self) -> ShimResult<bool>;
    /// `caps_lock` (R76).
    fn caps_lock(&mut self) -> ShimResult<bool>;
    /// `set_caps_lock` (R76); `MI_E_CG` marks Caps Lock sync unsupported.
    fn set_caps_lock(&mut self, on: bool) -> ShimResult<()>;
    /// `double_click_interval_ms` (R77).
    fn double_click_interval_ms(&mut self) -> ShimResult<u32>;
    /// `keyboard_layout_class` (R78): the `KBGetLayoutType` OSType.
    fn keyboard_layout_class(&mut self, keyboard_type: u8) -> ShimResult<u32>;
    /// `key_state` (R122).
    fn key_state(&mut self, vk: u16) -> ShimResult<HeldState>;
    /// `button_state` (R122).
    fn button_state(&mut self, button: Button) -> ShimResult<HeldState>;
    /// `idle_seconds` (R147).
    fn idle_seconds(&mut self) -> ShimResult<f64>;
    /// `permissions` (R79): never prompts.
    fn permissions(&mut self) -> ShimResult<InputPermissions>;
    /// `request` (R79): one prompt for one grant, then the values re-read.
    fn request(&mut self, which: PermissionRequest) -> ShimResult<InputPermissions>;
}

#[cfg(test)]
pub(crate) mod fake {
    //! A recording stand-in for the shim, for the engine's tests. It keeps
    //! the shim's injected-held bookkeeping (R58, R61, R62) so that ups of
    //! keys that were never injected are `Noop`, as on a Mac, and applies
    //! the post gates of R63 and the cursor gates of R66–R68.

    use super::*;
    use crate::held::{InjectedHeld, ReleaseStep};

    /// One recorded call. Queries that change nothing are not recorded,
    /// except the R122 state checks.
    #[derive(Clone, Debug, PartialEq)]
    pub enum Call {
        SetMode(TapMode, u64),
        AckRestore(u64),
        Warp(LocalPoint, bool),
        Associate(bool),
        CursorHide,
        CursorShow,
        Motion {
            at: LocalPoint,
            delta: Delta,
            drag: Option<Button>,
            click: u8,
            flags: u64,
        },
        Button {
            button: Button,
            down: bool,
            at: LocalPoint,
            click: u8,
            flags: u64,
        },
        Scroll {
            at: LocalPoint,
            scroll: ScrollPost,
            flags: u64,
        },
        Key {
            vk: u16,
            down: bool,
            repeat: bool,
            flags: u64,
            kbd: u8,
        },
        /// `release_all`, with what the shim released in R62 order.
        ReleaseAll(Option<LocalPoint>, Vec<ReleaseStep>),
        SetInhibit(bool),
        RepairUp(RepairKind, u16),
        SetCapsLock(bool),
        KeyState(u16),
        ButtonState(u8),
    }

    pub struct FakeShim {
        pub calls: Vec<Call>,
        pub injected: InjectedHeld,
        pub mode: TapMode,
        pub generation: u64,
        pub latched: bool,
        pub caps: bool,
        pub caps_fails: bool,
        pub console: ConsoleSample,
        pub double_click_ms: u32,
        pub layout: u32,
        pub cursor: LocalPoint,
        /// Keys (bit per virtual key) and buttons that `key_state` and
        /// `button_state` still report down after a release.
        pub stuck_keys: u128,
        pub stuck_buttons: u32,
        pub physical_keys: u128,
        pub associate_fails: bool,
        pub hide_error: Option<ShimError>,
    }

    impl Default for FakeShim {
        fn default() -> FakeShim {
            FakeShim {
                calls: Vec::new(),
                injected: InjectedHeld::default(),
                mode: TapMode::Pass,
                generation: 0,
                latched: false,
                caps: false,
                caps_fails: false,
                console: ConsoleSample::UNLOCKED,
                double_click_ms: 500,
                layout: crate::keymap::macos::LAYOUT_ANSI,
                cursor: LocalPoint::default(),
                stuck_keys: 0,
                stuck_buttons: 0,
                physical_keys: 0,
                associate_fails: false,
                hide_error: None,
            }
        }
    }

    impl FakeShim {
        pub fn take(&mut self) -> Vec<Call> {
            std::mem::take(&mut self.calls)
        }

        /// R63 for every post other than a release.
        fn gate(&self) -> ShimResult<()> {
            if !self.console.usable() {
                return Err(ShimError::Locked);
            }
            if self.latched {
                return Err(ShimError::Latched);
            }
            Ok(())
        }
    }

    impl Shim for FakeShim {
        fn set_mode(&mut self, mode: TapMode, generation: u64) -> ShimResult<()> {
            if generation < self.generation {
                return Err(ShimError::Stale);
            }
            if mode == TapMode::Suppress && self.latched {
                return Err(ShimError::Latched);
            }
            self.calls.push(Call::SetMode(mode, generation));
            self.mode = mode;
            self.generation = generation;
            Ok(())
        }
        fn ack_restore(&mut self, restore_id: u64) -> ShimResult<()> {
            self.calls.push(Call::AckRestore(restore_id));
            self.latched = false;
            Ok(())
        }
        fn tap_start(&mut self, _: TapLocation, _: TapOption, mask: u64) -> ShimResult<u64> {
            Ok(mask)
        }
        fn tap_stop(&mut self) -> ShimResult<()> {
            Ok(())
        }
        fn drain(&mut self, _: &mut [ShimRecord]) -> ShimResult<usize> {
            Ok(0)
        }
        fn wait(&mut self, _: u32) -> ShimResult<bool> {
            Ok(false)
        }
        fn heartbeat(&mut self) -> ShimResult<()> {
            Ok(())
        }
        fn status(&mut self) -> ShimResult<ShimStatusReport> {
            Ok(ShimStatusReport::default())
        }
        fn post_motion(
            &mut self,
            at: LocalPoint,
            delta: Delta,
            drag: Option<Button>,
            click: u8,
            flags: u64,
        ) -> ShimResult<Posted> {
            self.gate()?;
            self.calls.push(Call::Motion {
                at,
                delta,
                drag,
                click,
                flags,
            });
            self.cursor = at;
            Ok(Posted::Done)
        }
        fn post_button(
            &mut self,
            button: Button,
            down: bool,
            at: LocalPoint,
            click: u8,
            flags: u64,
        ) -> ShimResult<Posted> {
            if down {
                self.gate()?;
            }
            if !self.injected.button(button, down) {
                return Ok(Posted::Noop);
            }
            self.calls.push(Call::Button {
                button,
                down,
                at,
                click,
                flags,
            });
            Ok(Posted::Done)
        }
        fn post_scroll(
            &mut self,
            at: LocalPoint,
            scroll: &ScrollPost,
            flags: u64,
        ) -> ShimResult<Posted> {
            self.gate()?;
            self.injected.scroll(scroll.phase, scroll.momentum);
            self.calls.push(Call::Scroll {
                at,
                scroll: *scroll,
                flags,
            });
            Ok(Posted::Done)
        }
        fn post_key(
            &mut self,
            vk: u16,
            down: bool,
            repeat: bool,
            flags: u64,
            kbd: u8,
        ) -> ShimResult<Posted> {
            if vk >= 128 {
                return Err(ShimError::Arg);
            }
            if down {
                self.gate()?;
            }
            if !self.injected.key(vk, down, repeat) {
                return Ok(Posted::Noop);
            }
            self.calls.push(Call::Key {
                vk,
                down,
                repeat,
                flags,
                kbd,
            });
            Ok(Posted::Done)
        }
        fn release_all(&mut self, at: Option<LocalPoint>) -> ShimResult<u32> {
            let plan: Vec<ReleaseStep> = self
                .injected
                .release_plan(self.caps)
                .into_iter()
                .map(|(step, _)| step)
                .collect();
            let count = u32::try_from(plan.len()).unwrap_or(u32::MAX);
            self.injected = InjectedHeld::default();
            self.calls.push(Call::ReleaseAll(at, plan));
            Ok(count)
        }
        fn set_inhibit(&mut self, inhibit: bool) -> ShimResult<()> {
            self.calls.push(Call::SetInhibit(inhibit));
            Ok(())
        }
        fn injected_state(&mut self) -> ShimResult<InjectedState> {
            Ok(InjectedState {
                keys: self.injected.keys(),
                buttons: self.injected.buttons(),
            })
        }
        fn post_repair_up(
            &mut self,
            kind: RepairKind,
            code: u16,
            _: Option<LocalPoint>,
            _: u64,
        ) -> ShimResult<Posted> {
            self.calls.push(Call::RepairUp(kind, code));
            match kind {
                RepairKind::Key => self.stuck_keys &= !(1u128 << (code & 127)),
                RepairKind::Button => self.stuck_buttons &= !(1u32 << (code & 31)),
            }
            Ok(Posted::Done)
        }
        fn warp(&mut self, at: LocalPoint, reassociate: bool) -> ShimResult<()> {
            if !self.console.on_console || !self.console.login_done {
                return Err(ShimError::Locked);
            }
            self.calls.push(Call::Warp(at, reassociate));
            self.cursor = at;
            Ok(())
        }
        fn associate(&mut self, connected: bool) -> ShimResult<()> {
            if !connected && self.associate_fails {
                return Err(ShimError::Cg(1001));
            }
            if !connected && self.mode != TapMode::Suppress {
                return Err(ShimError::State);
            }
            self.calls.push(Call::Associate(connected));
            Ok(())
        }
        fn cursor_hide(&mut self) -> ShimResult<()> {
            if let Some(error) = self.hide_error {
                return Err(error);
            }
            self.calls.push(Call::CursorHide);
            Ok(())
        }
        fn cursor_show(&mut self) -> ShimResult<()> {
            self.calls.push(Call::CursorShow);
            Ok(())
        }
        fn cursor_location(&mut self) -> ShimResult<LocalPoint> {
            Ok(self.cursor)
        }
        fn displays(&mut self) -> ShimResult<Vec<ShimDisplay>> {
            Ok(Vec::new())
        }
        fn console(&mut self) -> ShimResult<ConsoleSample> {
            Ok(self.console)
        }
        fn secure_input(&mut self) -> ShimResult<bool> {
            Ok(false)
        }
        fn caps_lock(&mut self) -> ShimResult<bool> {
            if self.caps_fails {
                return Err(ShimError::Cg(0));
            }
            Ok(self.caps)
        }
        fn set_caps_lock(&mut self, on: bool) -> ShimResult<()> {
            if self.caps_fails {
                return Err(ShimError::Cg(0));
            }
            self.calls.push(Call::SetCapsLock(on));
            self.caps = on;
            Ok(())
        }
        fn double_click_interval_ms(&mut self) -> ShimResult<u32> {
            Ok(self.double_click_ms)
        }
        fn keyboard_layout_class(&mut self, _: u8) -> ShimResult<u32> {
            Ok(self.layout)
        }
        fn key_state(&mut self, vk: u16) -> ShimResult<HeldState> {
            self.calls.push(Call::KeyState(vk));
            let bit = 1u128 << (vk & 127);
            Ok(HeldState {
                down: self.stuck_keys & bit != 0,
                physically_down: self.physical_keys & bit != 0,
            })
        }
        fn button_state(&mut self, button: Button) -> ShimResult<HeldState> {
            self.calls.push(Call::ButtonState(button.number()));
            Ok(HeldState {
                down: self.stuck_buttons & 1 << button.number() != 0,
                physically_down: false,
            })
        }
        fn idle_seconds(&mut self) -> ShimResult<f64> {
            Ok(0.0)
        }
        fn permissions(&mut self) -> ShimResult<InputPermissions> {
            Ok(InputPermissions {
                accessibility: Access::Granted,
                input_monitoring: Access::Granted,
                listen_event: Access::Granted,
                post_event: Access::Granted,
                hid_post: Access::Granted,
            })
        }
        fn request(&mut self, _: PermissionRequest) -> ShimResult<InputPermissions> {
            self.permissions()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_codes_round_trip() {
        assert_eq!(ShimError::from_status(0, 0), Ok(Posted::Done));
        assert_eq!(ShimError::from_status(1, 0), Ok(Posted::Noop));
        for code in -12..=-1 {
            let error = ShimError::from_status(code, 7).unwrap_err();
            assert_eq!(error.status(), code);
        }
        assert_eq!(ShimError::from_status(-9, 1004), Err(ShimError::Cg(1004)));
        assert_eq!(ShimError::from_status(-99, 0), Err(ShimError::Unknown(-99)));
        assert!(ShimError::Internal.is_adapter_failure());
        assert!(ShimError::Thread.is_adapter_failure());
        assert!(!ShimError::Latched.is_adapter_failure());
    }

    /// R43: every allowed type, 19 and 20 never, 40 only on macOS 26+.
    #[test]
    fn capture_masks() {
        let old = capture_mask(15);
        let new = capture_mask(26);
        for t in CAPTURE_TYPES {
            assert_ne!(old & 1 << t, 0);
        }
        assert_eq!(old & 1 << MOUSE_CANCELLED, 0);
        assert_ne!(new & 1 << MOUSE_CANCELLED, 0);
        for never in [0, 8, 9, 13, 14, 19, 20, 21] {
            assert_eq!(new & 1 << never, 0, "type {never}");
        }
        assert_eq!(LISTEN_ONLY_MASK, 1 << 5);
    }

    /// R89, R139 item 9: the default configuration has exactly one chord,
    /// Control+Option+Shift+X; Control+Option+Command+Escape is not one.
    #[test]
    fn default_config_has_one_release_chord() {
        let config = ShimConfig::new(0x1234_5678);
        assert!(config.is_valid());
        assert_eq!(config.chords.len(), 1);
        let chord = config.chords[0];
        assert_eq!(chord.keycode, vk::ANSI_X);
        assert_eq!(
            chord.required_flags,
            flags::CONTROL | flags::ALTERNATE | flags::SHIFT
        );
        let force_quit = flags::CONTROL | flags::ALTERNATE | flags::COMMAND;
        assert!(
            !config
                .chords
                .iter()
                .any(|c| c.keycode == vk::ESCAPE && c.required_flags == force_quit)
        );
        assert_eq!(config.marker >> 32, MARKER_TAG);
        assert_eq!(config.marker & 0xFFFF_FFFF, 0x1234_5678);
        let mut bad = config.clone();
        bad.watchdog_period_ms = 400;
        assert!(!bad.is_valid());
        let mut bad = config.clone();
        bad.chords.clear();
        assert!(!bad.is_valid());
    }

    /// R72: mirrors and displays without a UUID never become panels.
    #[test]
    fn panels_come_from_usable_displays() {
        let device = DeviceId([1; 32]);
        let display = |id: u32, uuid: &str, mirror: bool, x: f64| ShimDisplay {
            id,
            uuid: uuid.into(),
            is_main: id == 1,
            is_builtin: id == 1,
            is_mirror_secondary: mirror,
            bounds: Rect::new(x, 0.0, 100.0, 100.0),
        };
        let panels = usable_panels(
            &device,
            &[
                display(1, "UUID-1", false, 0.0),
                display(2, "UUID-2", true, 0.0),
                display(3, "", false, 100.0),
                display(4, "UUID-4", false, 100.0),
            ],
        );
        assert_eq!(panels.len(), 2);
        assert!(panels[0].id.ends_with(":UUID-1"));
        assert_eq!(panels[1].local, Rect::new(100.0, 0.0, 100.0, 100.0));
        assert!(usable_panels(&device, &[]).is_empty());
    }
}
