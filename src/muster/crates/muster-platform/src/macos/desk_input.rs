//! The macOS desk input adapter (ADR 0424): the binding between the desk
//! input engine of `muster-desk` and the Objective-C shim
//! `MusterMacShim/Sources/Input/DeskInput.m` (docs/DESK_INPUT_SPEC.md R7).
//!
//! - The `repr(C)` mirrors of the shim's structs, with const assertions on
//!   the sizes and offsets the header asserts (R34), and the `ffi_layout`
//!   test, which has clang check every size, alignment, offset and constant
//!   against `DeskInput.h` (R139 item 25).
//! - The only declarations of the shim's `extern "C"` functions (R7, R33).
//! - [`DeskInput`], the safe wrapper of one shim handle. It checks the ABI
//!   version before it creates a handle (R34), implements
//!   [`muster_desk::Shim`] over the C ABI (R35–R82), is neither `Send` nor
//!   `Sync` (R37), latches the first adapter failure any call answers with
//!   (R143), and destroys the handle when dropped (R41, R144).
//! - [`record_from_c`]: shim records and notices in `muster-desk`'s
//!   numbering. The engine validates every record with `RecordValidator`
//!   before it uses a field (R11, R50, R54).
//! - [`Engine`] and [`EngineThread`]: the engine thread, the single consumer
//!   of the shim's queue. The shim's notify callback unparks it (R51, R55);
//!   each turn drains with `muster_desk::policy::pump`, which heartbeats at
//!   least every 200 ms (R83), and runs the periodic reads of Secure Input,
//!   status and displays (R73, R82, R133) and the liveness checks (R81,
//!   R143). A change of this Mac's usable displays releases its streams on
//!   that thread before anything else runs (R73). Jobs from other threads
//!   wait in a bounded queue (spec section 5.6) and run a bounded number
//!   per pass (R83). Every exit, orderly or after an adapter failure, ends
//!   with `muster_input_destroy` (R41, R143, R144).
//! - This Mac's own capture (ADR 0429, S9 part 3): the engine thread arms
//!   the source engine over the desk layer's view, arbitrates and crosses
//!   at once, re-injects what routes home (R107), coalesces what goes to
//!   another Mac (R30), and seats each visitor in its arbitration so this
//!   Mac's own input takes it back (R8 item 1, R149). The desk layer turns
//!   what leaves into the desk protocol.
//!
//! Written clean-room from the specification and its allowed sources only
//! (R1–R3). The shim performs OS calls only (R9); every decision here is
//! `muster-desk`'s.

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::marker::{PhantomData, PhantomPinned};
use std::mem::offset_of;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TryRecvError, TrySendError};
use std::sync::{Arc, OnceLock};
use std::thread::{self, JoinHandle, Thread};
use std::time::Duration;

use muster_core::DeviceId;
use muster_desk::event::{Button, Delta, DeskEvent, DeskPoint, Epoch, LocalPoint, SourceTime};
use muster_desk::geometry::{Panel, Rect, Topology};
use muster_desk::held::ReleaseTrigger;
use muster_desk::policy::{
    self, AdapterFailure, Cadence, Clock, DRAIN_BATCH, DisplayWatch, HEARTBEAT_INTERVAL_NS,
    InputCapabilities, Liveness, Member, SecureInputWatch,
};
use muster_desk::rate::Coalescer;
use muster_desk::shim::{
    ABI_VERSION, Access, ConsoleSample, HeldState, InjectedState, InputPermissions,
    PermissionRequest, Posted, RepairKind, ScrollPost, Shim, ShimConfig, ShimDisplay, ShimError,
    ShimResult, ShimStatusReport, TapLocation, TapMode, TapOption, capture_mask,
};
use muster_desk::source::{Mode, Outgoing, SourceEngine, Streams};
use muster_desk::target::{TargetConfig, TargetEngine};
use muster_desk::validate::{Disposition, Gates, Notice, Origin, RecordKind, ShimRecord};

// ---------------------------------------------------------------------------
// The C ABI (R33–R35): constants and repr(C) mirrors of DeskInput.h
// ---------------------------------------------------------------------------

// `mi_tap_location`, `mi_tap_option`, `mi_mode` (R42, R46).
const MI_TAP_SESSION: i32 = 1;
const MI_TAP_ANNOTATED_SESSION: i32 = 2;
const MI_TAP_FILTER: i32 = 0;
const MI_TAP_LISTEN_ONLY: i32 = 1;
const MI_MODE_PASS: i32 = 0;
const MI_MODE_SUPPRESS: i32 = 1;
// Record kinds, origins and dispositions (R48, R50). The header numbers
// them from 1, `muster-desk` from 0; [`record_from_c`] translates.
const MI_REC_EVENT: u32 = 1;
const MI_REC_NOTICE: u32 = 2;
const MI_ORIGIN_HARDWARE: u8 = 1;
const MI_ORIGIN_OURS: u8 = 2;
const MI_ORIGIN_OTHER: u8 = 3;
const MI_DISP_PASSED: u8 = 1;
const MI_DISP_SUPPRESSED: u8 = 2;
const MI_DISP_PASSED_PREHELD: u8 = 3;
// `mi_repair_kind` (R65), `mi_access` and `mi_request` (R79).
const MI_REPAIR_KEY: i32 = 0;
const MI_REPAIR_BUTTON: i32 = 1;
const MI_ACCESS_GRANTED: i32 = 0;
const MI_ACCESS_DENIED: i32 = 1;
const MI_ACCESS_UNKNOWN: i32 = 2;
const MI_REQ_ACCESSIBILITY: i32 = 0;
const MI_REQ_INPUT_MONITORING: i32 = 1;
const MI_REQ_LISTEN_EVENT: i32 = 2;
const MI_REQ_POST_EVENT: i32 = 3;
/// `MI_MAX_DISPLAYS`: the most displays one `displays` call lists (R72).
const MI_MAX_DISPLAYS: usize = 32;

/// `mi_handle`: opaque, allocated by `muster_input_create` and freed only by
/// `muster_input_destroy` (R36).
#[repr(C)]
pub struct MiHandle {
    _opaque: [u8; 0],
    _marker: PhantomData<(*mut u8, PhantomPinned)>,
}

/// `mi_notify_fn` (R55).
pub type MiNotifyFn = unsafe extern "C" fn(ctx: *mut c_void);

/// `mi_chord` (R88, R89).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MiChord {
    pub keycode: u16,
    pub reserved: [u16; 3],
    pub required_flags: u64,
}

/// `mi_config` (section 4.2, R39).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct MiConfig {
    pub abi_version: u32,
    pub queue_capacity: u32,
    pub heartbeat_timeout_ms: u32,
    pub watchdog_period_ms: u32,
    pub marker: u64,
    pub inject_state_id: i32,
    pub chord_count: u32,
    pub chords: [MiChord; 4],
    pub notify: Option<MiNotifyFn>,
    pub notify_ctx: *mut c_void,
}

impl Default for MiConfig {
    fn default() -> MiConfig {
        MiConfig {
            abi_version: 0,
            queue_capacity: 0,
            heartbeat_timeout_ms: 0,
            watchdog_period_ms: 0,
            marker: 0,
            inject_state_id: 0,
            chord_count: 0,
            chords: [MiChord::default(); 4],
            notify: None,
            notify_ctx: ptr::null_mut(),
        }
    }
}

/// `mi_event`: one record of the shim's ring or one notice (R50–R54).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MiEvent {
    pub seq: u64,
    pub t_capture_ns: u64,
    pub t_cg: u64,
    pub flags: u64,
    pub mode_gen: u64,
    pub x: f64,
    pub y: f64,
    pub dx: f64,
    pub dy: f64,
    pub udx: f64,
    pub udy: f64,
    pub line_dy: f64,
    pub line_dx: f64,
    pub px_dy: f64,
    pub px_dx: f64,
    pub kind: u32,
    pub cg_type: u32,
    pub keyboard_type: u32,
    pub notice_arg: u32,
    pub wheel_dy: i32,
    pub wheel_dx: i32,
    pub lost_motion: u32,
    pub keycode: u16,
    pub notice: u16,
    pub button: u8,
    pub origin: u8,
    pub autorepeat: u8,
    pub click_state: u8,
    pub continuous: u8,
    pub scroll_phase: u8,
    pub momentum_phase: u8,
    pub disposition: u8,
}

/// `mi_display` (R72).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MiDisplay {
    pub id: u32,
    pub uuid: [u8; 37],
    pub is_main: u8,
    pub is_builtin: u8,
    pub is_mirror_secondary: u8,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl MiDisplay {
    pub const ZERO: MiDisplay = MiDisplay {
        id: 0,
        uuid: [0; 37],
        is_main: 0,
        is_builtin: 0,
        is_mirror_secondary: 0,
        x: 0.0,
        y: 0.0,
        width: 0.0,
        height: 0.0,
    };
}

/// `mi_console` (R74). The C `bool`s are read as bytes so that no value
/// the shim writes can be an invalid Rust `bool` (R11).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MiConsole {
    pub on_console: u8,
    pub login_done: u8,
    pub screen_locked: u8,
    pub uid_matches: u8,
}

/// `mi_permissions` (R79).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MiPermissions {
    pub accessibility: i32,
    pub input_monitoring: i32,
    pub hid_post: i32,
    pub listen_event: i32,
    pub post_event: i32,
}

/// `mi_status_report` (R82); C `bool`s read as bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MiStatusReport {
    pub tap_enabled: u8,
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
    pub latched: u8,
    pub restore_id: u64,
    pub hidden_by_shim: u8,
    pub dissociated_by_shim: u8,
    pub inhibit: u8,
}

// R34: the Rust half of the header's `_Static_assert`s. The mirrors assume
// the 64-bit pointers of every Mac target; `ffi_layout` checks every field.
const _: () = {
    assert!(size_of::<MiChord>() == 16);
    assert!(size_of::<MiConfig>() == 112);
    assert!(offset_of!(MiConfig, chords) == 32);
    assert!(offset_of!(MiConfig, notify) == 96);
    assert!(size_of::<MiEvent>() == 160);
    assert!(offset_of!(MiEvent, kind) == 120);
    assert!(offset_of!(MiEvent, keycode) == 148);
    assert!(offset_of!(MiEvent, disposition) == 159);
    assert!(size_of::<MiDisplay>() == 80);
    assert!(offset_of!(MiDisplay, x) == 48);
    assert!(size_of::<MiConsole>() == 4);
    assert!(size_of::<MiPermissions>() == 20);
    assert!(size_of::<MiStatusReport>() == 200);
    assert!(offset_of!(MiStatusReport, callback_p50_us) == 168);
    assert!(offset_of!(MiStatusReport, restore_id) == 184);
};

// R7: the only declarations of the shim's functions in Rust. build.rs
// compiles the shim into `libmuster_console.a`. C `bool` arguments are Rust
// `bool`s (same ABI); C `bool *` out parameters are byte pointers, read as
// `!= 0`.
unsafe extern "C" {
    fn muster_input_abi_version() -> u32;
    fn muster_input_create(cfg: *const MiConfig, out: *mut *mut MiHandle) -> i32;
    fn muster_input_destroy(h: *mut MiHandle) -> i32;
    fn muster_input_tap_start(
        h: *mut MiHandle,
        loc: i32,
        opt: i32,
        requested_mask: u64,
        effective_mask: *mut u64,
    ) -> i32;
    fn muster_input_tap_stop(h: *mut MiHandle) -> i32;
    fn muster_input_set_mode(h: *mut MiHandle, mode: i32, generation: u64) -> i32;
    fn muster_input_ack_restore(h: *mut MiHandle, restore_id: u64) -> i32;
    fn muster_input_drain(h: *mut MiHandle, buf: *mut MiEvent, cap: u32, count: *mut u32) -> i32;
    fn muster_input_wait(h: *mut MiHandle, timeout_ms: u32) -> i32;
    fn muster_input_post_motion(
        h: *mut MiHandle,
        x: f64,
        y: f64,
        dx: f64,
        dy: f64,
        drag_button: i32,
        click_state: u8,
        flags: u64,
    ) -> i32;
    fn muster_input_post_button(
        h: *mut MiHandle,
        button: u8,
        down: bool,
        x: f64,
        y: f64,
        click_state: u8,
        flags: u64,
    ) -> i32;
    fn muster_input_post_scroll(
        h: *mut MiHandle,
        x: f64,
        y: f64,
        continuous: bool,
        line_dy: f64,
        line_dx: f64,
        px_dy: f64,
        px_dx: f64,
        phase: u8,
        momentum: u8,
        flags: u64,
    ) -> i32;
    fn muster_input_post_key(
        h: *mut MiHandle,
        keycode: u16,
        down: bool,
        autorepeat: bool,
        flags: u64,
        keyboard_type: u8,
    ) -> i32;
    fn muster_input_release_all(h: *mut MiHandle, x: f64, y: f64, released: *mut u32) -> i32;
    fn muster_input_set_inhibit(h: *mut MiHandle, inhibit: bool) -> i32;
    fn muster_input_injected_state(
        h: *mut MiHandle,
        keys_bitmap: *mut u8,
        buttons: *mut u32,
    ) -> i32;
    fn muster_input_post_repair_up(
        h: *mut MiHandle,
        kind: i32,
        code: u16,
        x: f64,
        y: f64,
        flags: u64,
    ) -> i32;
    fn muster_input_warp(
        h: *mut MiHandle,
        x: f64,
        y: f64,
        reassociate: bool,
        cg_error: *mut i32,
    ) -> i32;
    fn muster_input_associate(h: *mut MiHandle, connected: bool, cg_error: *mut i32) -> i32;
    fn muster_input_cursor_hide(h: *mut MiHandle, cg_error: *mut i32) -> i32;
    fn muster_input_cursor_show(h: *mut MiHandle, cg_error: *mut i32) -> i32;
    fn muster_input_cursor_location(x: *mut f64, y: *mut f64) -> i32;
    fn muster_input_displays(buf: *mut MiDisplay, cap: u32, count: *mut u32) -> i32;
    fn muster_input_console(out: *mut MiConsole) -> i32;
    fn muster_input_secure_input(enabled: *mut u8) -> i32;
    fn muster_input_caps_lock(h: *mut MiHandle, on: *mut u8) -> i32;
    fn muster_input_set_caps_lock(h: *mut MiHandle, on: bool) -> i32;
    fn muster_input_double_click_interval_ms(ms: *mut u32) -> i32;
    fn muster_input_keyboard_layout_class(keyboard_type: u32, ostype: *mut u32) -> i32;
    fn muster_input_key_state(
        h: *mut MiHandle,
        keycode: u16,
        down: *mut u8,
        physically_down: *mut u8,
    ) -> i32;
    fn muster_input_button_state(
        h: *mut MiHandle,
        button: u8,
        down: *mut u8,
        physically_down: *mut u8,
    ) -> i32;
    fn muster_input_idle_seconds(seconds: *mut f64) -> i32;
    fn muster_input_permissions(out: *mut MiPermissions) -> i32;
    fn muster_input_request(which: i32, after: *mut MiPermissions) -> i32;
    fn muster_input_heartbeat(h: *mut MiHandle) -> i32;
    fn muster_input_status(h: *mut MiHandle, out: *mut MiStatusReport) -> i32;
}

/// The shim's ABI version, read once per process (R34).
pub fn shim_abi_version() -> u32 {
    static VERSION: OnceLock<u32> = OnceLock::new();
    // SAFETY: a C function without arguments or state.
    *VERSION.get_or_init(|| unsafe { muster_input_abi_version() })
}

/// R34: the adapter refuses to run unless the shim speaks the ABI version
/// `muster-desk` was written for.
pub fn check_abi() -> Result<(), CreateError> {
    let shim = shim_abi_version();
    if shim == ABI_VERSION {
        Ok(())
    } else {
        Err(CreateError::Abi {
            shim,
            engine: ABI_VERSION,
        })
    }
}

// ---------------------------------------------------------------------------
// Records and notices (R11, R50–R54)
// ---------------------------------------------------------------------------

/// A kind that `RecordValidator` refuses (it knows 0 and 1 only).
const INVALID_KIND: u32 = u32::MAX;
/// An origin and a disposition that `RecordValidator` refuses.
const INVALID_BYTE: u8 = u8::MAX;

/// One `mi_event` as a [`ShimRecord`] (R11, R50, R54).
///
/// The header numbers record kinds, origins and dispositions from 1;
/// `muster-desk` numbers them from 0. Notice codes are the same on both
/// sides (`ffi_layout` checks every value). A value outside the header's
/// enums becomes one that `RecordValidator` refuses, so the source engine
/// counts the record as invalid and never uses it. A record of unknown kind
/// does not even consume its sequence number, so the next ring record
/// reports it as lost and the liveness check decides (R143). Notice records
/// carry no origin or disposition; validation ignores those fields there.
///
/// `RESTORED` carries the full restore id in `mode_gen` and its low 32 bits
/// in `notice_arg`, which is the id the engine acknowledges (R85). A notice
/// whose two copies differ (an id beyond 32 bits, or a shim fault) is
/// refused: the latch then stays set and local input keeps passing, which
/// fails safe.
pub fn record_from_c(raw: &MiEvent) -> ShimRecord {
    let mut kind = match raw.kind {
        MI_REC_EVENT => RecordKind::Event as u32,
        MI_REC_NOTICE => RecordKind::Notice as u32,
        _ => INVALID_KIND,
    };
    if raw.kind == MI_REC_NOTICE
        && raw.notice == Notice::Restored as u16
        && raw.mode_gen != u64::from(raw.notice_arg)
    {
        kind = INVALID_KIND;
    }
    let origin = match raw.origin {
        MI_ORIGIN_HARDWARE => Origin::Hardware as u8,
        MI_ORIGIN_OURS => Origin::Ours as u8,
        MI_ORIGIN_OTHER => Origin::OtherSynthetic as u8,
        _ => INVALID_BYTE,
    };
    let disposition = match raw.disposition {
        MI_DISP_PASSED => Disposition::Passed as u8,
        MI_DISP_SUPPRESSED => Disposition::Suppressed as u8,
        MI_DISP_PASSED_PREHELD => Disposition::PassedPreheld as u8,
        _ => INVALID_BYTE,
    };
    ShimRecord {
        seq: raw.seq,
        t_capture_ns: raw.t_capture_ns,
        t_cg: raw.t_cg,
        flags: raw.flags,
        mode_gen: raw.mode_gen,
        x: raw.x,
        y: raw.y,
        dx: raw.dx,
        dy: raw.dy,
        udx: raw.udx,
        udy: raw.udy,
        line_dy: raw.line_dy,
        line_dx: raw.line_dx,
        px_dy: raw.px_dy,
        px_dx: raw.px_dx,
        kind,
        cg_type: raw.cg_type,
        keyboard_type: raw.keyboard_type,
        notice_arg: raw.notice_arg,
        wheel_dy: raw.wheel_dy,
        wheel_dx: raw.wheel_dx,
        lost_motion: raw.lost_motion,
        keycode: raw.keycode,
        notice: raw.notice,
        button: raw.button,
        origin,
        autorepeat: raw.autorepeat,
        click_state: raw.click_state,
        continuous: raw.continuous,
        scroll_phase: raw.scroll_phase,
        momentum_phase: raw.momentum_phase,
        disposition,
    }
}

fn status_from_c(r: &MiStatusReport) -> ShimStatusReport {
    ShimStatusReport {
        tap_enabled: r.tap_enabled != 0,
        effective_mask: r.effective_mask,
        queue_depth: r.queue_depth,
        queue_capacity: r.queue_capacity,
        recorded: r.recorded,
        dropped_pass: r.dropped_pass,
        lost_motion: r.lost_motion,
        suppressed: r.suppressed,
        passed_preheld: r.passed_preheld,
        other_synthetic: r.other_synthetic,
        ours_seen: r.ours_seen,
        marker_pid_mismatch: r.marker_pid_mismatch,
        postheld_suppressed: r.postheld_suppressed,
        t1_stall_restores: r.t1_stall_restores,
        tap_disabled_timeout: r.tap_disabled_timeout,
        tap_disabled_user: r.tap_disabled_user,
        tap_reenabled: r.tap_reenabled,
        watchdog_trips: r.watchdog_trips,
        overflow_escapes: r.overflow_escapes,
        chord_hits: r.chord_hits,
        last_heartbeat_age_ms: r.last_heartbeat_age_ms,
        t1_tick: r.t1_tick,
        callback_p50_us: r.callback_p50_us,
        callback_p99_us: r.callback_p99_us,
        callback_max_us: r.callback_max_us,
        latched: r.latched != 0,
        restore_id: r.restore_id,
        hidden_by_shim: r.hidden_by_shim != 0,
        dissociated_by_shim: r.dissociated_by_shim != 0,
        inhibit: r.inhibit != 0,
    }
}

/// R72: the UUID text before the NUL, or "" when the bytes are not a
/// terminated printable ASCII string. A display without a UUID never
/// becomes a panel (`usable_panels`).
fn uuid_text(bytes: &[u8; 37]) -> String {
    let Some(end) = bytes.iter().position(|b| *b == 0) else {
        return String::new();
    };
    let text = &bytes[..end];
    if text.iter().all(u8::is_ascii_graphic) {
        String::from_utf8_lossy(text).into_owned()
    } else {
        String::new()
    }
}

fn display_from_c(d: &MiDisplay) -> ShimDisplay {
    ShimDisplay {
        id: d.id,
        uuid: uuid_text(&d.uuid),
        is_main: d.is_main != 0,
        is_builtin: d.is_builtin != 0,
        is_mirror_secondary: d.is_mirror_secondary != 0,
        bounds: Rect::new(d.x, d.y, d.width, d.height),
    }
}

/// R11: an `mi_access` outside the header's values is a broken contract,
/// treated like `MI_E_INTERNAL` (an adapter failure, R143).
fn access_from_c(raw: i32) -> ShimResult<Access> {
    match raw {
        MI_ACCESS_GRANTED => Ok(Access::Granted),
        MI_ACCESS_DENIED => Ok(Access::Denied),
        MI_ACCESS_UNKNOWN => Ok(Access::NotDetermined),
        _ => Err(ShimError::Internal),
    }
}

fn permissions_from_c(p: &MiPermissions) -> ShimResult<InputPermissions> {
    Ok(InputPermissions {
        accessibility: access_from_c(p.accessibility)?,
        input_monitoring: access_from_c(p.input_monitoring)?,
        listen_event: access_from_c(p.listen_event)?,
        post_event: access_from_c(p.post_event)?,
        hid_post: access_from_c(p.hid_post)?,
    })
}

fn done(rc: i32) -> ShimResult<Posted> {
    ShimError::from_status(rc, 0)
}

fn unit(rc: i32) -> ShimResult<()> {
    done(rc).map(|_| ())
}

/// A status whose `MI_E_CG` carries the `CGError` out parameter (R35).
fn with_cg(rc: i32, cg_error: i32) -> ShimResult<()> {
    ShimError::from_status(rc, cg_error).map(|_| ())
}

/// R143: keeps the first adapter failure among shim answers. A shim call
/// that returns `MI_E_INTERNAL` or `MI_E_THREAD`, a status the header does
/// not define, or an answer outside the contract (R11) is an adapter
/// failure whichever call it was, including calls whose errors the engines
/// only count (posts, mode changes, cursor calls). The result passes
/// through unchanged.
pub fn latch_fault<T>(fault: &mut Option<AdapterFailure>, result: ShimResult<T>) -> ShimResult<T> {
    if let Err(error) = &result {
        if let Some(failure) = AdapterFailure::from_error(*error) {
            fault.get_or_insert(failure);
        }
    }
    result
}

/// R62, R65: NaN asks the shim for the current cursor location.
fn xy(at: Option<LocalPoint>) -> (f64, f64) {
    at.map_or((f64::NAN, f64::NAN), |p| (p.x, p.y))
}

// ---------------------------------------------------------------------------
// The safe wrapper (R33–R82)
// ---------------------------------------------------------------------------

/// Why no handle was created.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreateError {
    /// The shim speaks another ABI version (R34); the adapter does not run.
    Abi { shim: u32, engine: u32 },
    /// The configuration is outside the ranges of section 4.2.
    Config,
    /// `muster_input_create` refused (R35, R39).
    Shim(ShimError),
}

/// The `notify_ctx` of R55: the engine thread to unpark, and how often the
/// shim called.
struct Wake {
    thread: Thread,
    wakes: AtomicU64,
}

/// `mi_notify_fn` (R55), called on T1 or T2. It must not block, allocate,
/// take a lock, panic or call the shim, and must return within 10 µs: an
/// atomic add and `Thread::unpark`, the implementation R55 recommends.
extern "C" fn wake_engine(ctx: *mut c_void) {
    if ctx.is_null() {
        return;
    }
    // SAFETY: ctx is the `Wake` of the `DeskInput` that created the handle,
    // which keeps it alive until `muster_input_destroy` has returned, and
    // forever when destroy failed (R36, R41).
    let wake = unsafe { &*ctx.cast::<Wake>() };
    wake.wakes.fetch_add(1, Ordering::Relaxed);
    wake.thread.unpark();
}

/// Records copied per `drain` call at most: a full ring of the largest
/// capacity plus every sticky notice (R51, R54).
const DRAIN_CAP: usize = 4096 + 16;

/// One shim handle (R36–R41). Every function that takes the handle is
/// called from one thread at a time (R37); the wrapper is neither `Send`
/// nor `Sync`, stricter than R37 asks, so [`EngineThread`] creates it on the
/// engine thread and it never leaves. Dropping it destroys the handle: a
/// full local restore that releases everything injected and associates and
/// shows the cursor (R41, R144).
pub struct DeskInput {
    handle: Option<NonNull<MiHandle>>,
    wake: Option<Box<Wake>>,
    scratch: Vec<MiEvent>,
    tap_running: bool,
    fault: Option<AdapterFailure>,
    _single_thread: PhantomData<*mut ()>,
}

impl DeskInput {
    /// Checks the ABI version (R34) and the configuration, then creates a
    /// handle (R39). With `wake`, the shim's notify callback unparks that
    /// thread whenever records or notices become ready (R55); without it,
    /// the caller uses `wait`.
    pub fn create(config: &ShimConfig, wake: Option<Thread>) -> Result<DeskInput, CreateError> {
        check_abi()?;
        if !config.is_valid() {
            return Err(CreateError::Config);
        }
        let wake = wake.map(|thread| {
            Box::new(Wake {
                thread,
                wakes: AtomicU64::new(0),
            })
        });
        let mut chords = [MiChord::default(); 4];
        for (slot, chord) in chords.iter_mut().zip(&config.chords) {
            *slot = MiChord {
                keycode: chord.keycode,
                reserved: [0; 3],
                required_flags: chord.required_flags,
            };
        }
        let notify_ctx = wake.as_deref().map_or(ptr::null_mut(), |w| {
            ptr::from_ref::<Wake>(w).cast_mut().cast::<c_void>()
        });
        let c_config = MiConfig {
            abi_version: ABI_VERSION,
            queue_capacity: config.queue_capacity,
            heartbeat_timeout_ms: config.heartbeat_timeout_ms,
            watchdog_period_ms: config.watchdog_period_ms,
            marker: config.marker,
            inject_state_id: config.inject_state_id,
            chord_count: u32::try_from(config.chords.len()).unwrap_or(u32::MAX),
            chords,
            notify: wake.as_ref().map(|_| wake_engine as MiNotifyFn),
            notify_ctx,
        };
        let mut handle = ptr::null_mut();
        // SAFETY: c_config is a valid configuration for the call's duration;
        // its notify_ctx points into `wake`, which the returned DeskInput
        // owns until destroy returns (R36).
        let rc = unsafe { muster_input_create(&c_config, &mut handle) };
        done(rc).map_err(CreateError::Shim)?;
        let handle = NonNull::new(handle).ok_or(CreateError::Shim(ShimError::Internal))?;
        Ok(DeskInput {
            handle: Some(handle),
            wake,
            scratch: Vec::with_capacity(DRAIN_BATCH),
            tap_running: false,
            fault: None,
            _single_thread: PhantomData,
        })
    }

    /// Destroys the handle (R41) and returns the shim's answer; `MI_E_THREAD`
    /// means the restore happened but the tap thread did not exit in time
    /// (the process is then expected to exit).
    pub fn destroy(mut self) -> ShimResult<()> {
        self.destroy_handle()
    }

    /// How often the shim's notify callback ran (R55).
    pub fn wakes(&self) -> u64 {
        self.wake
            .as_ref()
            .map_or(0, |w| w.wakes.load(Ordering::Relaxed))
    }

    /// A tap was started and not stopped (R42, R45).
    pub fn tap_running(&self) -> bool {
        self.tap_running
    }

    /// The first adapter failure any shim call of this handle answered
    /// with (R143, [`latch_fault`]); it stays until the handle is gone.
    pub fn fault(&self) -> Option<AdapterFailure> {
        self.fault
    }

    fn raw(&self) -> *mut MiHandle {
        self.handle.map_or(ptr::null_mut(), NonNull::as_ptr)
    }

    // Every status of a call with or without the handle goes through one of
    // these, so that [`DeskInput::fault`] sees it (R143).

    fn latch<T>(&mut self, result: ShimResult<T>) -> ShimResult<T> {
        latch_fault(&mut self.fault, result)
    }

    fn done(&mut self, rc: i32) -> ShimResult<Posted> {
        self.latch(done(rc))
    }

    fn unit(&mut self, rc: i32) -> ShimResult<()> {
        self.latch(unit(rc))
    }

    fn with_cg(&mut self, rc: i32, cg_error: i32) -> ShimResult<()> {
        self.latch(with_cg(rc, cg_error))
    }

    fn destroy_handle(&mut self) -> ShimResult<()> {
        let Some(handle) = self.handle.take() else {
            return Ok(());
        };
        self.tap_running = false;
        // SAFETY: the handle came from muster_input_create and is destroyed
        // exactly once (R36).
        let result = unit(unsafe { muster_input_destroy(handle.as_ptr()) });
        if result.is_err() {
            // R41: the shim keeps a handle whose tap thread did not exit, and
            // that thread may still call notify, so its context must outlive
            // this wrapper.
            if let Some(wake) = self.wake.take() {
                std::mem::forget(wake);
            }
        }
        result
    }
}

impl Drop for DeskInput {
    fn drop(&mut self) {
        let _ = self.destroy_handle();
    }
}

// Every `unsafe` block below calls one shim function with `self.raw()`,
// this wrapper's live handle or null after destroy (which every function
// refuses with MI_E_ARG), and with out parameters that point to locals that
// outlive the call (R35, R36).
impl Shim for DeskInput {
    fn set_mode(&mut self, mode: TapMode, generation: u64) -> ShimResult<()> {
        let mode = match mode {
            TapMode::Pass => MI_MODE_PASS,
            TapMode::Suppress => MI_MODE_SUPPRESS,
        };
        // SAFETY: see the comment above this impl.
        self.unit(unsafe { muster_input_set_mode(self.raw(), mode, generation) })
    }

    fn ack_restore(&mut self, restore_id: u64) -> ShimResult<()> {
        // SAFETY: see the comment above this impl.
        self.unit(unsafe { muster_input_ack_restore(self.raw(), restore_id) })
    }

    fn tap_start(
        &mut self,
        location: TapLocation,
        option: TapOption,
        requested_mask: u64,
    ) -> ShimResult<u64> {
        let location = match location {
            TapLocation::Session => MI_TAP_SESSION,
            TapLocation::AnnotatedSession => MI_TAP_ANNOTATED_SESSION,
        };
        let option = match option {
            TapOption::Filter => MI_TAP_FILTER,
            TapOption::ListenOnly => MI_TAP_LISTEN_ONLY,
        };
        let mut effective = 0u64;
        // SAFETY: see the comment above this impl.
        let rc = unsafe {
            muster_input_tap_start(self.raw(), location, option, requested_mask, &mut effective)
        };
        self.done(rc)?;
        self.tap_running = true;
        Ok(effective)
    }

    fn tap_stop(&mut self) -> ShimResult<()> {
        // SAFETY: see the comment above this impl.
        let result = self.unit(unsafe { muster_input_tap_stop(self.raw()) });
        // A tap thread that did not exit in time still counts as running,
        // so the liveness check of R81 keeps watching it.
        if matches!(result, Ok(()) | Err(ShimError::State)) {
            self.tap_running = false;
        }
        result
    }

    fn drain(&mut self, out: &mut [ShimRecord]) -> ShimResult<usize> {
        let cap = out.len().min(DRAIN_CAP);
        if cap == 0 {
            return Ok(0);
        }
        if self.scratch.len() < cap {
            self.scratch.resize(cap, MiEvent::default());
        }
        let mut count = 0u32;
        // SAFETY: see the comment above this impl; scratch holds at least
        // `cap` records.
        let rc = unsafe {
            muster_input_drain(
                self.raw(),
                self.scratch.as_mut_ptr(),
                u32::try_from(cap).unwrap_or(u32::MAX),
                &mut count,
            )
        };
        self.done(rc)?;
        let count = usize::try_from(count).unwrap_or(usize::MAX);
        // R11: never trust a count beyond the buffer.
        if count > cap {
            return self.latch(Err(ShimError::Internal));
        }
        for (slot, raw) in out.iter_mut().zip(&self.scratch[..count]) {
            *slot = record_from_c(raw);
        }
        Ok(count)
    }

    fn wait(&mut self, timeout_ms: u32) -> ShimResult<bool> {
        // SAFETY: see the comment above this impl.
        let rc = unsafe { muster_input_wait(self.raw(), timeout_ms) };
        Ok(self.done(rc)? == Posted::Done)
    }

    fn heartbeat(&mut self) -> ShimResult<()> {
        // SAFETY: see the comment above this impl.
        self.unit(unsafe { muster_input_heartbeat(self.raw()) })
    }

    fn status(&mut self) -> ShimResult<ShimStatusReport> {
        let mut report = MiStatusReport::default();
        // SAFETY: see the comment above this impl.
        self.unit(unsafe { muster_input_status(self.raw(), &mut report) })?;
        Ok(status_from_c(&report))
    }

    fn post_motion(
        &mut self,
        at: LocalPoint,
        delta: Delta,
        drag: Option<Button>,
        click_state: u8,
        flags: u64,
    ) -> ShimResult<Posted> {
        let drag = drag.map_or(-1, |b| i32::from(b.number()));
        // SAFETY: see the comment above this impl.
        self.done(unsafe {
            muster_input_post_motion(
                self.raw(),
                at.x,
                at.y,
                delta.dx,
                delta.dy,
                drag,
                click_state,
                flags,
            )
        })
    }

    fn post_button(
        &mut self,
        button: Button,
        down: bool,
        at: LocalPoint,
        click_state: u8,
        flags: u64,
    ) -> ShimResult<Posted> {
        // SAFETY: see the comment above this impl.
        self.done(unsafe {
            muster_input_post_button(
                self.raw(),
                button.number(),
                down,
                at.x,
                at.y,
                click_state,
                flags,
            )
        })
    }

    fn post_scroll(
        &mut self,
        at: LocalPoint,
        scroll: &ScrollPost,
        flags: u64,
    ) -> ShimResult<Posted> {
        // SAFETY: see the comment above this impl.
        self.done(unsafe {
            muster_input_post_scroll(
                self.raw(),
                at.x,
                at.y,
                scroll.continuous,
                scroll.lines.dy,
                scroll.lines.dx,
                scroll.pixels.dy,
                scroll.pixels.dx,
                scroll.phase.raw(),
                scroll.momentum.raw(),
                flags,
            )
        })
    }

    fn post_key(
        &mut self,
        vk: u16,
        down: bool,
        autorepeat: bool,
        flags: u64,
        keyboard_type: u8,
    ) -> ShimResult<Posted> {
        // SAFETY: see the comment above this impl.
        self.done(unsafe {
            muster_input_post_key(self.raw(), vk, down, autorepeat, flags, keyboard_type)
        })
    }

    fn release_all(&mut self, at: Option<LocalPoint>) -> ShimResult<u32> {
        let (x, y) = xy(at);
        let mut released = 0u32;
        // SAFETY: see the comment above this impl.
        self.done(unsafe { muster_input_release_all(self.raw(), x, y, &mut released) })?;
        Ok(released)
    }

    fn set_inhibit(&mut self, inhibit: bool) -> ShimResult<()> {
        // SAFETY: see the comment above this impl.
        self.unit(unsafe { muster_input_set_inhibit(self.raw(), inhibit) })
    }

    fn injected_state(&mut self) -> ShimResult<InjectedState> {
        let mut keys = [0u8; 16];
        let mut buttons = 0u32;
        // SAFETY: see the comment above this impl; keys has the 16 bytes
        // of the header's `keys_bitmap[16]`.
        self.unit(unsafe {
            muster_input_injected_state(self.raw(), keys.as_mut_ptr(), &mut buttons)
        })?;
        // Byte i holds virtual keys 8i..8i+7, least significant bit first.
        Ok(InjectedState {
            keys: u128::from_le_bytes(keys),
            buttons,
        })
    }

    fn post_repair_up(
        &mut self,
        kind: RepairKind,
        code: u16,
        at: Option<LocalPoint>,
        flags: u64,
    ) -> ShimResult<Posted> {
        let kind = match kind {
            RepairKind::Key => MI_REPAIR_KEY,
            RepairKind::Button => MI_REPAIR_BUTTON,
        };
        let (x, y) = xy(at);
        // SAFETY: see the comment above this impl.
        self.done(unsafe { muster_input_post_repair_up(self.raw(), kind, code, x, y, flags) })
    }

    fn warp(&mut self, at: LocalPoint, reassociate: bool) -> ShimResult<()> {
        let mut cg_error = 0i32;
        // SAFETY: see the comment above this impl.
        let rc = unsafe { muster_input_warp(self.raw(), at.x, at.y, reassociate, &mut cg_error) };
        self.with_cg(rc, cg_error)
    }

    fn associate(&mut self, connected: bool) -> ShimResult<()> {
        let mut cg_error = 0i32;
        // SAFETY: see the comment above this impl.
        let rc = unsafe { muster_input_associate(self.raw(), connected, &mut cg_error) };
        self.with_cg(rc, cg_error)
    }

    fn cursor_hide(&mut self) -> ShimResult<()> {
        let mut cg_error = 0i32;
        // SAFETY: see the comment above this impl.
        let rc = unsafe { muster_input_cursor_hide(self.raw(), &mut cg_error) };
        self.with_cg(rc, cg_error)
    }

    fn cursor_show(&mut self) -> ShimResult<()> {
        let mut cg_error = 0i32;
        // SAFETY: see the comment above this impl.
        let rc = unsafe { muster_input_cursor_show(self.raw(), &mut cg_error) };
        self.with_cg(rc, cg_error)
    }

    fn cursor_location(&mut self) -> ShimResult<LocalPoint> {
        let (mut x, mut y) = (0.0f64, 0.0f64);
        // SAFETY: see the comment above this impl.
        self.unit(unsafe { muster_input_cursor_location(&mut x, &mut y) })?;
        if !x.is_finite() || !y.is_finite() {
            return Err(ShimError::Cg(0));
        }
        Ok(LocalPoint { x, y })
    }

    fn displays(&mut self) -> ShimResult<Vec<ShimDisplay>> {
        let mut buf = [MiDisplay::ZERO; MI_MAX_DISPLAYS];
        let mut count = 0u32;
        // SAFETY: see the comment above this impl; buf holds MI_MAX_DISPLAYS
        // entries.
        self.unit(unsafe {
            muster_input_displays(buf.as_mut_ptr(), MI_MAX_DISPLAYS as u32, &mut count)
        })?;
        let count = usize::try_from(count).unwrap_or(usize::MAX);
        if count > MI_MAX_DISPLAYS {
            return self.latch(Err(ShimError::Internal));
        }
        Ok(buf[..count].iter().map(display_from_c).collect())
    }

    fn console(&mut self) -> ShimResult<ConsoleSample> {
        let mut c = MiConsole::default();
        // SAFETY: see the comment above this impl.
        self.unit(unsafe { muster_input_console(&mut c) })?;
        Ok(ConsoleSample {
            on_console: c.on_console != 0,
            login_done: c.login_done != 0,
            screen_locked: c.screen_locked != 0,
            uid_matches: c.uid_matches != 0,
        })
    }

    fn secure_input(&mut self) -> ShimResult<bool> {
        let mut on = 0u8;
        // SAFETY: see the comment above this impl.
        self.unit(unsafe { muster_input_secure_input(&mut on) })?;
        Ok(on != 0)
    }

    fn caps_lock(&mut self) -> ShimResult<bool> {
        let mut on = 0u8;
        // SAFETY: see the comment above this impl.
        self.unit(unsafe { muster_input_caps_lock(self.raw(), &mut on) })?;
        Ok(on != 0)
    }

    fn set_caps_lock(&mut self, on: bool) -> ShimResult<()> {
        // SAFETY: see the comment above this impl.
        self.unit(unsafe { muster_input_set_caps_lock(self.raw(), on) })
    }

    fn double_click_interval_ms(&mut self) -> ShimResult<u32> {
        let mut ms = 0u32;
        // SAFETY: see the comment above this impl.
        self.unit(unsafe { muster_input_double_click_interval_ms(&mut ms) })?;
        // R77: outside 100..5000 ms the interval is 500 ms.
        Ok(if (100..=5000).contains(&ms) { ms } else { 500 })
    }

    fn keyboard_layout_class(&mut self, keyboard_type: u8) -> ShimResult<u32> {
        let mut ostype = 0u32;
        // SAFETY: see the comment above this impl.
        self.unit(unsafe {
            muster_input_keyboard_layout_class(u32::from(keyboard_type), &mut ostype)
        })?;
        Ok(ostype)
    }

    fn key_state(&mut self, vk: u16) -> ShimResult<HeldState> {
        let (mut down, mut physically_down) = (0u8, 0u8);
        // SAFETY: see the comment above this impl.
        self.unit(unsafe {
            muster_input_key_state(self.raw(), vk, &mut down, &mut physically_down)
        })?;
        Ok(HeldState {
            down: down != 0,
            physically_down: physically_down != 0,
        })
    }

    fn button_state(&mut self, button: Button) -> ShimResult<HeldState> {
        let (mut down, mut physically_down) = (0u8, 0u8);
        // SAFETY: see the comment above this impl.
        self.unit(unsafe {
            muster_input_button_state(self.raw(), button.number(), &mut down, &mut physically_down)
        })?;
        Ok(HeldState {
            down: down != 0,
            physically_down: physically_down != 0,
        })
    }

    fn idle_seconds(&mut self) -> ShimResult<f64> {
        let mut seconds = 0.0f64;
        // SAFETY: see the comment above this impl.
        self.unit(unsafe { muster_input_idle_seconds(&mut seconds) })?;
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(ShimError::Cg(0));
        }
        Ok(seconds)
    }

    fn permissions(&mut self) -> ShimResult<InputPermissions> {
        let mut p = MiPermissions::default();
        // SAFETY: see the comment above this impl.
        self.unit(unsafe { muster_input_permissions(&mut p) })?;
        let permissions = permissions_from_c(&p);
        self.latch(permissions)
    }

    fn request(&mut self, which: PermissionRequest) -> ShimResult<InputPermissions> {
        let which = match which {
            PermissionRequest::Accessibility => MI_REQ_ACCESSIBILITY,
            PermissionRequest::InputMonitoring => MI_REQ_INPUT_MONITORING,
            PermissionRequest::ListenEvent => MI_REQ_LISTEN_EVENT,
            PermissionRequest::PostEvent => MI_REQ_POST_EVENT,
        };
        let mut p = MiPermissions::default();
        // SAFETY: see the comment above this impl.
        self.unit(unsafe { muster_input_request(which, &mut p) })?;
        let permissions = permissions_from_c(&p);
        self.latch(permissions)
    }
}

// ---------------------------------------------------------------------------
// The engine thread (R51–R55, R73, R81–R83, R133, R143, R144)
// ---------------------------------------------------------------------------

/// What the engine thread needs of a shim beyond [`Shim`].
pub trait EngineShim: Shim {
    /// A tap runs, so the reverse liveness check of R81 applies.
    fn tap_running(&self) -> bool;

    /// The first adapter failure any call answered with (R143,
    /// [`latch_fault`]). The engine checks it after every turn and job, so
    /// a failure in a call whose error an engine only counts still stops
    /// the adapter.
    fn fault(&self) -> Option<AdapterFailure>;
}

impl EngineShim for DeskInput {
    fn tap_running(&self) -> bool {
        self.tap_running
    }

    fn fault(&self) -> Option<AdapterFailure> {
        self.fault
    }
}

/// `CLOCK_UPTIME_RAW` in nanoseconds: the clock the shim stamps every record
/// with, so engine times and record times compare (R13, R132).
#[derive(Clone, Copy, Debug, Default)]
pub struct UptimeClock;

impl Clock for UptimeClock {
    fn now_ns(&mut self) -> u64 {
        uptime_ns()
    }
}

/// `CLOCK_UPTIME_RAW` in nanoseconds (R13).
pub fn uptime_ns() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: ts is a valid out pointer for the call.
    if unsafe { libc::clock_gettime(libc::CLOCK_UPTIME_RAW, &mut ts) } != 0 {
        return 0;
    }
    let seconds = u64::try_from(ts.tv_sec).unwrap_or(0);
    let nanos = u64::try_from(ts.tv_nsec).unwrap_or(0);
    seconds.saturating_mul(1_000_000_000).saturating_add(nanos)
}

/// The running macOS major version (`kern.osproductversion`), 0 when it
/// cannot be read. Mouse-cancelled events (type 40) are requested only on
/// macOS 26 or later (R43, `capture_mask`).
pub fn macos_major() -> u32 {
    let mut buf = [0u8; 32];
    let mut len = buf.len();
    // SAFETY: the name is NUL-terminated; buf and len describe a writable
    // buffer; no new value is set.
    let rc = unsafe {
        libc::sysctlbyname(
            c"kern.osproductversion".as_ptr(),
            buf.as_mut_ptr().cast(),
            &mut len,
            ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return 0;
    }
    let text = &buf[..len.min(buf.len())];
    let text = text.split(|b| *b == 0).next().unwrap_or_default();
    std::str::from_utf8(text)
        .ok()
        .and_then(|version| version.split('.').next())
        .and_then(|major| major.parse().ok())
        .unwrap_or(0)
}

/// What the engine thread tells the desk layer. The sink runs on the engine
/// thread inside the drain loop, so it must return quickly (hand the event
/// to another thread); a slow sink delays the heartbeat (R83).
#[derive(Clone, Debug, PartialEq)]
pub enum EngineEvent {
    /// What the engines asked the desk layer to do: stream events, releases
    /// on the control path, cursor placements, ended streams and escapes
    /// (R87, R96). `DisplaysChanged` never appears here: the engine thread
    /// re-reads the displays itself and reports [`Self::Panels`].
    Output(Outgoing),
    /// Secure Event Input at this Mac changed (R133).
    SecureInput(bool),
    /// This Mac's usable panels, on the first read and on every change
    /// (R72, R73). Empty means no usable display. A change is reported
    /// after the engine thread released every stream that touches this Mac
    /// and disarmed its source engine; the desk layer re-arms it.
    Panels(Vec<Panel>),
    /// A shim status snapshot, about once per second, for diagnostics
    /// (R82): counters only, never key codes.
    Status(ShimStatusReport),
    /// The engine thread ended and destroyed the handle (R41, R144);
    /// `failure` is the adapter failure that ended it, if any (R143). The
    /// desk layer then treats this Mac as failed (`Readiness::fail`).
    Stopped {
        failure: Option<AdapterFailure>,
        destroyed: ShimResult<()>,
    },
    /// What [`Engine::capture_arm`] or [`Engine::capture_disarm`] did (ADR
    /// 0429, S9 part 3), after the outputs the job produced.
    Capture(CaptureAck),
    /// [`Engine::local_use`]: how long ago this Mac's own input last routed
    /// to its own displays, while its stream is there, and whether it holds
    /// a key or button now (R8 item 1, R151). `age_ns` is on the engine
    /// clock.
    LocalUse { age_ns: Option<u64>, holds: bool },
}

/// What arming or disarming this Mac's capture did on the engine thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureAck {
    /// The source engine is armed for this run epoch.
    Armed { epoch: Epoch },
    /// Not armed: this Mac cannot send its pointer (R103, R105). The
    /// capabilities measured, or `None` when the permissions could not be
    /// read.
    NotArmed { caps: Option<InputCapabilities> },
    /// The source engine is disarmed.
    Disarmed,
}

/// Where the engine thread delivers [`EngineEvent`]s.
pub type Sink = Box<dyn FnMut(EngineEvent) + Send>;

/// What one [`Engine::turn`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    /// The queue is empty: wait for the next wakeup or the heartbeat.
    Idle,
    /// The queue stayed saturated: turn again at once.
    Busy,
    /// An adapter failure (R143): the thread stops and destroys the handle.
    Failed(AdapterFailure),
}

/// The engine thread waits at most this long between turns, so it
/// heartbeats well within the 200 ms of R83 while nothing happens.
const IDLE_WAIT: Duration = Duration::from_nanos(HEARTBEAT_INTERVAL_NS / 2);

/// At most this many jobs wait for the engine thread; [`EngineThread::run`]
/// refuses more with [`CallError::Full`], so a stalled engine thread cannot
/// make its queue grow without bound (spec section 5.6, bounded memory).
pub const JOB_CAPACITY: usize = 256;

/// At most this many jobs run between two turns, so a burst of jobs cannot
/// hold off the drain and the heartbeat that follows it (R83).
pub const JOBS_PER_PASS: usize = 16;

/// Everything the engine thread owns: the shim handle and this Mac's
/// engines. Jobs sent with [`EngineThread::run`] and [`EngineThread::call`]
/// get `&mut Engine` on the engine thread, the only thread that uses the
/// handle (R37); what they leave in [`Engine::out`] is delivered after each
/// job. The desk layer drives readiness and the tap (R87, R143), arming,
/// opening and closing streams, inhibit (R94) and crash recovery (R144)
/// through jobs.
///
/// Inbound stream events must not travel one job per event: the job queue
/// is bounded by count ([`JOB_CAPACITY`]) and refuses when full, while R32
/// bounds the buffer between PeerLink delivery and the engine thread at 256
/// events per stream, merging or dropping motion first and always admitting
/// a release. The desk layer keeps that buffer, one
/// `muster_desk::rate::InboundQueue` per stream, and moves a stream's events
/// to the engine thread with one job when its buffer goes from empty to
/// non-empty; the job hands them to `TargetEngine::deliver` and
/// `TargetEngine::process`, after [`Engine::sync_dissociated`]. At most one
/// such job per stream is pending; a refused one leaves the events buffered
/// for the next try.
pub struct Engine<S = DeskInput, C = UptimeClock> {
    pub shim: S,
    pub source: SourceEngine,
    pub target: TargetEngine,
    /// The desk's arbitration as this Mac knows it (R8 item 3).
    pub streams: Streams,
    pub cadence: Cadence,
    pub liveness: Liveness,
    pub secure: SecureInputWatch,
    pub displays: DisplayWatch,
    /// This Mac serves an active desk: Secure Input and displays are polled
    /// (R73, R133).
    pub active: bool,
    /// What the engines produced and the loop has not delivered yet.
    pub out: Vec<Outgoing>,
    /// R30: this Mac's stream to each target it sent to, coalesced.
    coalescers: BTreeMap<DeviceId, Coalescing>,
    /// The last `tap_start` of this handle while the tap runs: what it
    /// captures is measured from its mask (R44).
    tap: Option<ShimResult<u64>>,
    /// Visitors whose stream is open here, with the desk point they entered
    /// at. While the source engine is armed each is seated in its
    /// arbitration (R149), so this Mac's own input takes it back (R8 item
    /// 1); one opened while it is disarmed is seated when it arms.
    seats: BTreeMap<DeviceId, DeskPoint>,
    device: DeviceId,
    clock: C,
    buf: Vec<ShimRecord>,
    sink: Sink,
    failure: Option<AdapterFailure>,
}

/// One target's coalescer (R30) and the stamps of the latest event pushed
/// into it, which every event it lets out carries; the desk layer restamps
/// them for the admission anyway.
#[derive(Clone, Copy, Debug)]
struct Coalescing {
    coalescer: Coalescer,
    epoch: Epoch,
    generation: u64,
    sequence: u64,
}

impl Coalescing {
    fn event(&self, (t_source, body): (SourceTime, muster_desk::event::DeskBody)) -> DeskEvent {
        DeskEvent {
            epoch: self.epoch,
            generation: self.generation,
            sequence: self.sequence,
            t_source,
            body,
        }
    }
}

impl<S: EngineShim, C: Clock> Engine<S, C> {
    pub fn new(device: DeviceId, target: TargetConfig, shim: S, clock: C, sink: Sink) -> Self {
        Engine {
            shim,
            source: SourceEngine::new(device),
            target: TargetEngine::new(device, target),
            streams: Streams::default(),
            cadence: Cadence::new(),
            liveness: Liveness::default(),
            secure: SecureInputWatch::default(),
            displays: DisplayWatch::default(),
            active: false,
            out: Vec::new(),
            coalescers: BTreeMap::new(),
            tap: None,
            seats: BTreeMap::new(),
            device,
            clock,
            buf: vec![ShimRecord::default(); DRAIN_BATCH],
            sink,
            failure: None,
        }
    }

    pub fn device(&self) -> &DeviceId {
        &self.device
    }

    /// The engine clock (`CLOCK_UPTIME_RAW` on a Mac).
    pub fn now_ns(&mut self) -> u64 {
        self.clock.now_ns()
    }

    /// Records an adapter failure (R143); the loop stops after the current
    /// turn or job and the handle is destroyed.
    pub fn fail(&mut self, failure: AdapterFailure) {
        self.failure.get_or_insert(failure);
    }

    pub fn failure(&self) -> Option<AdapterFailure> {
        self.failure
    }

    /// R143: records the adapter failure `result` is, if it is one.
    fn failing<T>(&mut self, result: ShimResult<T>) -> ShimResult<T> {
        if let Err(error) = &result {
            if let Some(failure) = AdapterFailure::from_error(*error) {
                self.fail(failure);
            }
        }
        result
    }

    /// R143: an adapter failure the shim answered any call with, including
    /// calls whose errors the engines only count.
    fn collect_fault(&mut self) {
        if let Some(failure) = self.shim.fault() {
            self.fail(failure);
        }
    }

    /// Before the first turn: the first display read, which reports this
    /// Mac's panels (R72), and the Secure Input state a new source engine
    /// must know before anything arms it (R133).
    pub fn start(&mut self) {
        self.read_displays();
        let now = self.clock.now_ns();
        self.poll_secure_input(now);
        self.deliver();
        self.collect_fault();
    }

    /// Readiness (R103, R104, R143): reads the permissions `musterd` holds
    /// (R102) and, when this Mac may send, starts the filtering session tap
    /// with every type this macOS allows (R43); the capabilities come from
    /// the measured mask (R44). Once per adapter start.
    ///
    /// R42 lets `tap_start` block for up to 2 s, longer than the 1 s
    /// heartbeat timeout of R83, so the engine heartbeats right before it:
    /// the watchdog then has its whole timeout. A start that takes longer
    /// still raises `WATCHDOG_EXPIRED` (ADR 0424).
    pub fn prepare(&mut self, capture: bool) -> ShimResult<InputCapabilities> {
        let permissions = self.shim.permissions();
        let permissions = self.failing(permissions)?;
        let tap = capture.then(|| self.start_tap());
        self.collect_fault();
        Ok(InputCapabilities::measure(&permissions, tap.as_ref()))
    }

    /// Starts the filtering session tap with every type this macOS allows
    /// (R42, R43), right after a heartbeat (see [`Engine::prepare`]). The
    /// result is kept: what the tap captures is measured from its mask
    /// (R44). The desk layer's tap retry starts it again this way (R87).
    pub fn start_tap(&mut self) -> ShimResult<u64> {
        let now = self.clock.now_ns();
        let _ = self.cadence.heartbeat(&mut self.shim, now);
        let tap = self.shim.tap_start(
            TapLocation::Session,
            TapOption::Filter,
            capture_mask(macos_major()),
        );
        if let Err(error) = tap {
            if let Some(failure) = AdapterFailure::from_error(error) {
                self.fail(failure);
            }
        }
        self.tap = Some(tap);
        tap
    }

    /// Stops the tap, if one runs: a disarm that ends sharing, an arm that
    /// cannot send. (`tap_stop` without a tap is a state error, R140 item
    /// 12.)
    pub fn stop_tap(&mut self) {
        self.tap = None;
        if self.shim.tap_running() {
            let stopped = self.shim.tap_stop();
            let _ = self.failing(stopped);
        }
    }

    // -- this Mac's capture (ADR 0429, S9 part 3) ---------------------------

    /// Arms this Mac's capture for the run `epoch` over `topology` and
    /// `members`, the desk layer's view (walls' panels removed). The
    /// filtering tap starts unless it runs, and what it captures is
    /// measured (R44, R103). Only when this Mac can send its pointer (R105)
    /// does the source engine route over the view (R91–R93) and arm (R8
    /// item 1); otherwise a tap this arm started is stopped again. `fresh`
    /// when the owner started sharing: interruptions count afresh (R87).
    /// Answers with [`EngineEvent::Capture`].
    pub fn capture_arm(
        &mut self,
        epoch: Epoch,
        topology: Topology,
        members: &[Member],
        fresh: bool,
    ) {
        let permissions = self.shim.permissions();
        let caps = self.failing(permissions).ok().map(|permissions| {
            if !self.shim.tap_running() {
                // A failed start is measured: nothing is captured.
                let _ = self.start_tap();
            }
            InputCapabilities::measure(&permissions, self.tap.as_ref())
        });
        let ack = match caps {
            Some(caps) if caps.can_send() => {
                if fresh {
                    self.source.clear_interruptions();
                }
                self.coalescers.clear();
                self.streams.set_topology(topology);
                policy::apply_members(&mut self.streams, members);
                self.source.arm(&mut self.shim, epoch, &self.streams);
                self.seat_open_streams();
                CaptureAck::Armed { epoch }
            }
            caps => {
                self.stop_tap();
                CaptureAck::NotArmed { caps }
            }
        };
        self.deliver();
        (self.sink)(EngineEvent::Capture(ack));
    }

    /// Disarms this Mac's capture (R96): its stream is released on its
    /// target with `trigger` and the cursor comes home; whatever waited to
    /// be coalesced is dropped. `stop_tap` when sharing is no longer
    /// wanted. Answers with [`EngineEvent::Capture`] after the release.
    pub fn capture_disarm(&mut self, trigger: ReleaseTrigger, stop_tap: bool) {
        let now = self.clock.now_ns();
        self.source.disarm(
            &mut self.shim,
            &mut self.streams,
            trigger,
            now,
            &mut self.out,
        );
        self.coalescers.clear();
        if stop_tap {
            self.stop_tap();
        }
        self.deliver();
        (self.sink)(EngineEvent::Capture(CaptureAck::Disarmed));
    }

    /// The source engine routes over a new view from now on: the layout
    /// without the walls' panels, and the members that make destinations,
    /// offline Macs, pointer sources and cursor targets (R91–R93). A
    /// stream on a Mac that left the view ends (R96).
    pub fn set_view(&mut self, topology: Topology, members: &[Member]) {
        self.streams.set_topology(topology);
        policy::apply_members(&mut self.streams, members);
        let now = self.clock.now_ns();
        self.source
            .sync(&mut self.shim, &mut self.streams, now, &mut self.out);
    }

    /// Brings this Mac's stream home from `from` with `trigger` (R96), but
    /// only while it is still there: a recall never undoes a later
    /// crossing.
    pub fn recall(&mut self, from: &DeviceId, trigger: ReleaseTrigger) {
        if self.source.target() != Some(*from) {
            return;
        }
        let now = self.clock.now_ns();
        self.source.recall(
            &mut self.shim,
            &mut self.streams,
            trigger,
            now,
            &mut self.out,
        );
    }

    /// The desk layer admitted `visitor`, which entered at desk point `at`,
    /// and opened its stream here: it is seated in this Mac's arbitration
    /// (R149), so this Mac's own input takes it back (R8 item 1) and is
    /// kept from claiming this Mac while it is there (R145). A stream of
    /// this Mac's own that the seat ends (it was idle) is released, and the
    /// source engine follows. False when arbitration refuses the seat
    /// (R149 (a)–(d)): this Mac's own input is on its displays and not
    /// idle, or holds a key or button. While the source engine is
    /// disarmed nothing is refused: the seat waits for the next arm.
    pub fn seat(&mut self, visitor: &DeviceId, at: DeskPoint) -> bool {
        self.seats.insert(*visitor, at);
        if self.source.mode() == Mode::Disarmed {
            return true;
        }
        let now = self.clock.now_ns();
        let Some(ended) = self.streams.seat(visitor, &self.device, at, now) else {
            self.seats.remove(visitor);
            return false;
        };
        self.release_ended(&ended);
        self.source
            .sync(&mut self.shim, &mut self.streams, now, &mut self.out);
        true
    }

    /// `visitor`'s stream here closed or was released: it leaves this
    /// Mac's arbitration.
    pub fn unseat(&mut self, visitor: &DeviceId) {
        if self.seats.remove(visitor).is_some() && *visitor != self.device {
            self.streams.end(visitor);
        }
    }

    /// Every visitor leaves this Mac's arbitration.
    pub fn unseat_all(&mut self) {
        let seated: Vec<DeviceId> = self.seats.keys().copied().collect();
        for visitor in seated {
            self.unseat(&visitor);
        }
    }

    /// Reports this Mac's own use of its input at home
    /// ([`EngineEvent::LocalUse`]): the age of its stream's last routed
    /// input while that stream is on this Mac (R151), and whether a key or
    /// button is physically down.
    pub fn local_use(&mut self) {
        let me = self.device;
        let now = self.clock.now_ns();
        let age_ns = (self.streams.target(&me) == Some(me))
            .then(|| self.streams.last_input(&me))
            .flatten()
            .map(|at| now.saturating_sub(at));
        let holds = !self.source.physical().held().is_empty();
        (self.sink)(EngineEvent::LocalUse { age_ns, holds });
    }

    /// How long the engine loop may wait for a wakeup: at most
    /// [`IDLE_WAIT`], and no longer than until the first coalesced event is
    /// due (R30).
    pub fn idle_wait(&mut self) -> Duration {
        let Some(due) = self
            .coalescers
            .values()
            .filter_map(|c| c.coalescer.deadline())
            .min()
        else {
            return IDLE_WAIT;
        };
        let now = self.clock.now_ns();
        Duration::from_nanos(due.0.saturating_sub(now)).min(IDLE_WAIT)
    }

    /// Before a visitor's events are processed: the target engine learns
    /// whether this Mac's own cursor is dissociated from its pointer, as
    /// the source engine left it.
    pub fn sync_dissociated(&mut self) {
        self.target.set_dissociated(self.source.dissociated());
    }

    /// Seats the visitors whose stream opened while the source engine was
    /// disarmed.
    fn seat_open_streams(&mut self) {
        let now = self.clock.now_ns();
        let seats: Vec<(DeviceId, DeskPoint)> =
            self.seats.iter().map(|(v, at)| (*v, *at)).collect();
        for (visitor, at) in seats {
            if self.streams.target(&visitor) == Some(self.device) {
                continue;
            }
            if let Some(ended) = self.streams.seat(&visitor, &self.device, at, now) {
                self.release_ended(&ended);
            }
        }
    }

    /// Releases on this Mac the streams a seat ended here.
    fn release_ended(&mut self, ended: &[(DeviceId, DeviceId)]) {
        for (source, device) in ended {
            if *device == self.device {
                self.target
                    .release_stream(&mut self.shim, source, ReleaseTrigger::TakenBack);
            }
        }
    }

    /// One turn of the engine loop: drain and route this Mac's records with
    /// a heartbeat after every batch (R51, R83), the periodic reads that are
    /// due, keepalives and target timers, reconciliation with arbitration,
    /// then delivery of everything produced. A failure that any shim call
    /// answered with ends the turn as [`Turn::Failed`] (R143).
    pub fn turn(&mut self) -> Turn {
        let pump = policy::pump(
            &mut self.shim,
            &mut self.source,
            &mut self.streams,
            &mut self.cadence,
            &mut self.clock,
            &mut self.buf,
            &mut self.out,
        );
        self.liveness.lost(pump.lost);
        if let Some(failure) = pump.error.and_then(AdapterFailure::from_error) {
            self.fail(failure);
        }
        self.collect_fault();
        if self.failure.is_none() {
            let now = self.clock.now_ns();
            let due = self.cadence.due(now, self.active);
            if due.secure_input {
                self.poll_secure_input(now);
            }
            if due.status {
                self.read_status(now);
            }
            if due.displays {
                self.read_displays();
            }
            self.source.tick(now, &mut self.out);
            self.target.tick(&mut self.shim, now);
            self.source
                .sync(&mut self.shim, &mut self.streams, now, &mut self.out);
        }
        self.deliver();
        let now = self.clock.now_ns();
        self.poll_coalescers(now);
        self.collect_fault();
        match self.failure {
            Some(failure) => Turn::Failed(failure),
            None if pump.saturated => Turn::Busy,
            None => Turn::Idle,
        }
    }

    /// Before the handle is destroyed: this Mac's stream is released on its
    /// target (R96, the adapter stops) and the cursor returns home.
    pub fn shutdown(&mut self) {
        let now = self.clock.now_ns();
        self.source.disarm(
            &mut self.shim,
            &mut self.streams,
            ReleaseTrigger::AdapterStopped,
            now,
            &mut self.out,
        );
        self.deliver();
    }

    fn poll_secure_input(&mut self, now: u64) {
        let was = self.secure.is_on();
        let on = self.secure.poll(
            &mut self.shim,
            &mut self.source,
            &mut self.streams,
            now,
            &mut self.out,
        );
        if on != was {
            (self.sink)(EngineEvent::SecureInput(on));
        }
    }

    /// R82 diagnostics and the liveness checks of R81 and R143.
    fn read_status(&mut self, now: u64) {
        match self.shim.status() {
            Ok(status) => {
                (self.sink)(EngineEvent::Status(status));
                let tap = self.shim.tap_running();
                if let Some(failure) = self.liveness.observe(&status, tap, now) {
                    self.fail(failure);
                }
            }
            Err(error) => {
                if let Some(failure) = AdapterFailure::from_error(error) {
                    self.fail(failure);
                }
            }
        }
    }

    /// R72, R73: re-reads the displays. When the usable set changed, this
    /// thread pauses this Mac's part of the desk before any geometry is
    /// used again: the source engine is disarmed, which releases this Mac's
    /// stream on its target and returns a sending cursor home, and every
    /// stream on this Mac is released. Only then are the new panels
    /// reported; the desk layer pauses the desk preserving intent
    /// (`Sharing::displays_changed`) and re-arms it with a layout for them.
    /// At the first read nothing is armed and no stream is open, so the
    /// release does nothing.
    fn read_displays(&mut self) {
        let displays = match self.shim.displays() {
            Ok(displays) => displays,
            Err(error) => {
                if let Some(failure) = AdapterFailure::from_error(error) {
                    self.fail(failure);
                }
                return;
            }
        };
        let Some(panels) = self
            .displays
            .observe(&self.device, &displays)
            .map(<[Panel]>::to_vec)
        else {
            return;
        };
        let now = self.clock.now_ns();
        self.source.disarm(
            &mut self.shim,
            &mut self.streams,
            ReleaseTrigger::DisplaysChanged,
            now,
            &mut self.out,
        );
        self.target
            .release_all_streams(&mut self.shim, ReleaseTrigger::DisplaysChanged);
        // The releases reach the desk layer before the new panels.
        self.deliver();
        (self.sink)(EngineEvent::Panels(panels));
    }

    /// Hands what the engines produced to the sink, in order. A
    /// `DisplaysChanged` re-reads the displays after the rest, so whatever
    /// was routed before the change goes out before the releases the change
    /// causes (R73).
    ///
    /// The engine thread arbitrates and crosses at once; the desk layer
    /// turns what leaves here into the desk protocol (ADR 0429, S9 part
    /// 3):
    ///
    /// - What routes home to this Mac is re-injected here (R107), as
    ///   [`TargetEngine`] input on this Mac's own stream, never sent.
    /// - Events for another Mac are coalesced per target (R30), keyed by
    ///   their capture time; a `ReleaseAll` first lets out what its
    ///   target's coalescer holds.
    /// - A placement for a locked target keeps only its latest per target
    ///   (R92); a run of them goes out before the next other output.
    /// - A stream this Mac's own input ended here (R8 item 1) is closed at
    ///   once, released with `TAKEN_BACK`, so nothing more of the visitor
    ///   is injected before the desk layer revokes it.
    fn deliver(&mut self) {
        if self.out.is_empty() {
            return;
        }
        let mut out = std::mem::take(&mut self.out);
        let mut displays_changed = false;
        let mut places: Vec<(DeviceId, DeskPoint)> = Vec::new();
        let me = self.device;
        for outgoing in out.drain(..) {
            if !matches!(outgoing, Outgoing::Place { .. }) {
                self.sink_places(&mut places);
            }
            match outgoing {
                Outgoing::DisplaysChanged => displays_changed = true,
                Outgoing::Escape(escape) => {
                    // R143: TAP_THREAD_EXITED is an adapter failure; the
                    // escape itself still reaches the desk layer.
                    if let Some(failure) = AdapterFailure::from_escape(escape.kind) {
                        self.fail(failure);
                    }
                    (self.sink)(EngineEvent::Output(Outgoing::Escape(escape)));
                }
                Outgoing::Input { target, event } if target == me => {
                    self.deliver_home(&event, false);
                }
                Outgoing::Release { target, event } if target == me => {
                    self.deliver_home(&event, true);
                }
                Outgoing::Input { target, event } => self.coalesce(target, &event),
                Outgoing::Release { target, event } => {
                    self.flush_coalescer(&target);
                    (self.sink)(EngineEvent::Output(Outgoing::Release { target, event }));
                }
                // This Mac is never its own cursor target.
                Outgoing::Place { target, .. } if target == me => {}
                Outgoing::Place { target, at } => {
                    match places.iter_mut().find(|(on, _)| *on == target) {
                        Some(place) => place.1 = at,
                        None => places.push((target, at)),
                    }
                }
                Outgoing::Ended { source, device } => {
                    if device == me && source != me {
                        self.target.close_stream(
                            &mut self.shim,
                            &source,
                            ReleaseTrigger::TakenBack,
                        );
                        self.seats.remove(&source);
                    } else if device == me {
                        self.target.release_stream(
                            &mut self.shim,
                            &source,
                            ReleaseTrigger::TakenBack,
                        );
                    }
                    (self.sink)(EngineEvent::Output(Outgoing::Ended { source, device }));
                }
            }
        }
        self.sink_places(&mut places);
        if self.out.is_empty() {
            self.out = out;
        }
        if displays_changed {
            self.read_displays();
        }
    }

    /// R107: an event this Mac's stream routed home is injected here
    /// through the target engine, as the stream of any source would be:
    /// the stream opens (or moves to the event's generation) unless the
    /// event is a release or older than the stream, and validation runs
    /// with every gate open, since it is this Mac's own hardware (a locked
    /// console disables the tap, R135). The panels are this Mac's own on
    /// the desk.
    fn deliver_home(&mut self, event: &DeskEvent, release: bool) {
        let me = self.device;
        let now = self.clock.now_ns();
        self.sync_dissociated();
        let stale = self.target.stream(&me).is_some_and(|stream| {
            stream.epoch() == event.epoch && event.generation < stream.generation()
        });
        if !release && !stale {
            let _ =
                self.target
                    .open_stream(&mut self.shim, &me, event.epoch, event.generation, now);
        }
        let panels: Vec<Panel> = self
            .streams
            .topology()
            .panels
            .iter()
            .filter(|p| p.device == me)
            .cloned()
            .collect();
        let _ = self
            .target
            .receive(&mut self.shim, &Gates::OPEN, &panels, &me, event, 0, now);
    }

    /// R30: one event for `target` into its coalescer; what may leave now
    /// goes to the sink. A target this Mac's stream left first lets out
    /// what its coalescer held.
    fn coalesce(&mut self, target: DeviceId, event: &DeskEvent) {
        let others: Vec<DeviceId> = self
            .coalescers
            .keys()
            .copied()
            .filter(|on| *on != target)
            .collect();
        for other in others {
            self.flush_coalescer(&other);
        }
        let coalescing = self.coalescers.entry(target).or_insert(Coalescing {
            coalescer: Coalescer::new(),
            epoch: event.epoch,
            generation: event.generation,
            sequence: event.sequence,
        });
        let mut left = Vec::new();
        coalescing
            .coalescer
            .push(event.t_source, event.body, &mut left);
        // What leaves before this event (a pending motion a key flushes)
        // keeps the stamps it was pushed with.
        let earlier = *coalescing;
        coalescing.epoch = event.epoch;
        coalescing.generation = event.generation;
        coalescing.sequence = event.sequence;
        let latest = *coalescing;
        let count = left.len();
        for (index, item) in left.into_iter().enumerate() {
            let stamps = if index + 1 == count && item.0 == event.t_source {
                latest
            } else {
                earlier
            };
            (self.sink)(EngineEvent::Output(Outgoing::Input {
                target,
                event: stamps.event(item),
            }));
        }
    }

    /// Lets out what `target`'s coalescer holds and forgets it.
    fn flush_coalescer(&mut self, target: &DeviceId) {
        let Some(mut coalescing) = self.coalescers.remove(target) else {
            return;
        };
        let mut left = Vec::new();
        coalescing.coalescer.flush(&mut left);
        for item in left {
            (self.sink)(EngineEvent::Output(Outgoing::Input {
                target: *target,
                event: coalescing.event(item),
            }));
        }
    }

    /// R30: lets out every coalesced event whose window has passed.
    fn poll_coalescers(&mut self, now: u64) {
        let mut left = Vec::new();
        for (target, coalescing) in &mut self.coalescers {
            coalescing.coalescer.poll(SourceTime(now), &mut left);
            for item in left.drain(..) {
                (self.sink)(EngineEvent::Output(Outgoing::Input {
                    target: *target,
                    event: coalescing.event(item),
                }));
            }
        }
    }

    fn sink_places(&mut self, places: &mut Vec<(DeviceId, DeskPoint)>) {
        for (target, at) in places.drain(..) {
            (self.sink)(EngineEvent::Output(Outgoing::Place { target, at }));
        }
    }

    /// One pass over the job queue before a turn: at most
    /// [`JOBS_PER_PASS`] jobs, and no further job once a heartbeat is due,
    /// so the turn that drains and then heartbeats comes in time (R83).
    /// Jobs come before the turn so that a stop or a Locked Use inhibit
    /// does not wait for a busy ring (R94). After each job its output is
    /// delivered and a shim fault is collected (R143).
    pub fn run_jobs(&mut self, jobs: &Receiver<Job<S, C>>, stop: &AtomicBool) -> Jobs {
        for ran in 0..JOBS_PER_PASS {
            if stop.load(Ordering::Acquire) {
                return Jobs::Stop;
            }
            if ran > 0 {
                let now = self.clock.now_ns();
                if self.cadence.heartbeat_due(now) {
                    return Jobs::More;
                }
            }
            match jobs.try_recv() {
                Ok(job) => {
                    job(self);
                    self.collect_fault();
                    self.deliver();
                    if self.failure.is_some() {
                        return Jobs::Stop;
                    }
                }
                Err(TryRecvError::Empty) => return Jobs::Empty,
                Err(TryRecvError::Disconnected) => return Jobs::Stop,
            }
        }
        Jobs::More
    }

    /// The engine loop: a pass over the jobs, one turn, then a wait for the
    /// shim's notify, a job, or the next heartbeat (R55, R83), unless jobs
    /// may still be queued. Returns the adapter failure that ended it, or
    /// `None` for a stop.
    pub fn serve(
        &mut self,
        jobs: &Receiver<Job<S, C>>,
        stop: &AtomicBool,
    ) -> Option<AdapterFailure> {
        loop {
            let pass = self.run_jobs(jobs, stop);
            if pass == Jobs::Stop || self.failure.is_some() {
                return self.failure;
            }
            match self.turn() {
                Turn::Failed(failure) => return Some(failure),
                Turn::Idle if pass == Jobs::Empty => thread::park_timeout(self.idle_wait()),
                Turn::Idle | Turn::Busy => {}
            }
        }
    }
}

/// A job for the engine thread.
pub type Job<S = DeskInput, C = UptimeClock> = Box<dyn FnOnce(&mut Engine<S, C>) + Send>;

/// How a pass over the job queue ended ([`Engine::run_jobs`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Jobs {
    /// The queue is empty: the loop may wait after the turn.
    Empty,
    /// The pass stopped at its bound or because a heartbeat is due: turn,
    /// then come back without waiting.
    More,
    /// A stop was asked for, the sender is gone, or an adapter failure
    /// ended the loop.
    Stop,
}

/// What [`EngineThread::spawn`] needs.
#[derive(Clone, Debug)]
pub struct EngineConfig {
    pub device: DeviceId,
    pub shim: ShimConfig,
    pub target: TargetConfig,
}

impl EngineConfig {
    /// The default shim configuration with a marker whose low 32 bits are
    /// random for this create (R48, section 4.2).
    pub fn new(device: DeviceId) -> EngineConfig {
        EngineConfig {
            device,
            shim: ShimConfig::new(rand::random()),
            target: TargetConfig::default(),
        }
    }
}

/// Why the engine thread did not start (R143: no readiness).
#[derive(Debug)]
pub enum StartError {
    Create(CreateError),
    Spawn(std::io::Error),
    /// The thread ended before it reported.
    Thread,
}

/// Why a job did not run or return.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallError {
    /// The engine thread has stopped.
    Stopped,
    /// [`JOB_CAPACITY`] jobs are already waiting: the engine thread is
    /// behind. The job was not queued (R94: Locked Use fails closed).
    Full,
    /// No answer within the timeout (R94: Locked Use fails closed).
    TimedOut,
}

/// The engine thread (R6: never the daemon's main thread). It creates the
/// handle with a notify callback that unparks it (R55), runs the engine
/// loop, and on a stop or an adapter failure destroys the handle (R41,
/// R143, R144); a panic drops the handle, which destroys it too. Dropping
/// the value stops the thread and waits for it, so an orderly `musterd`
/// exit that drops it restores local input first (R144).
pub struct EngineThread {
    jobs: SyncSender<Job>,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl EngineThread {
    /// Starts the engine thread and returns once the handle exists (ABI
    /// checked, R34; handle created, R143) or creation failed.
    pub fn spawn(
        config: EngineConfig,
        sink: impl FnMut(EngineEvent) + Send + 'static,
    ) -> Result<EngineThread, StartError> {
        let (jobs, receiver) = mpsc::sync_channel(JOB_CAPACITY);
        let stop = Arc::new(AtomicBool::new(false));
        let (started, started_rx) = mpsc::sync_channel(1);
        let sink: Sink = Box::new(sink);
        let stopping = Arc::clone(&stop);
        let join = thread::Builder::new()
            .name("muster-desk-input".into())
            .spawn(move || engine_main(config, sink, receiver, stopping, started))
            .map_err(StartError::Spawn)?;
        match started_rx.recv() {
            Ok(Ok(())) => Ok(EngineThread {
                jobs,
                stop,
                join: Some(join),
            }),
            Ok(Err(error)) => {
                let _ = join.join();
                Err(error)
            }
            Err(_) => {
                let _ = join.join();
                Err(StartError::Thread)
            }
        }
    }

    /// Queues `job` to run on the engine thread before its next turn; never
    /// blocks. [`CallError::Full`] when [`JOB_CAPACITY`] jobs are waiting.
    pub fn run(&self, job: impl FnOnce(&mut Engine) + Send + 'static) -> Result<(), CallError> {
        self.jobs
            .try_send(Box::new(job))
            .map_err(|error| match error {
                TrySendError::Full(_) => CallError::Full,
                TrySendError::Disconnected(_) => CallError::Stopped,
            })?;
        self.unpark();
        Ok(())
    }

    /// Runs `job` on the engine thread and waits up to `timeout` for its
    /// result, as the Locked Use inhibit handshake needs (R94).
    pub fn call<R: Send + 'static>(
        &self,
        job: impl FnOnce(&mut Engine) -> R + Send + 'static,
        timeout: Duration,
    ) -> Result<R, CallError> {
        let (answer, answer_rx) = mpsc::sync_channel(1);
        self.run(move |engine| {
            let _ = answer.send(job(engine));
        })?;
        answer_rx
            .recv_timeout(timeout)
            .map_err(|error| match error {
                RecvTimeoutError::Timeout => CallError::TimedOut,
                RecvTimeoutError::Disconnected => CallError::Stopped,
            })
    }

    /// Stops the engine thread and waits until it destroyed the handle
    /// (R144). Err when the thread panicked (the handle was destroyed while
    /// unwinding). Jobs still queued do not run.
    pub fn stop(mut self) -> thread::Result<()> {
        self.stop_and_join()
    }

    fn unpark(&self) {
        if let Some(join) = &self.join {
            join.thread().unpark();
        }
    }

    /// The stop is a flag, not a job, so it is never refused by a full
    /// queue and never waits behind other jobs.
    fn stop_and_join(&mut self) -> thread::Result<()> {
        let Some(join) = self.join.take() else {
            return Ok(());
        };
        self.stop.store(true, Ordering::Release);
        join.thread().unpark();
        join.join()
    }
}

impl Drop for EngineThread {
    fn drop(&mut self) {
        let _ = self.stop_and_join();
    }
}

/// The engine thread's body.
fn engine_main(
    config: EngineConfig,
    sink: Sink,
    jobs: Receiver<Job>,
    stop: Arc<AtomicBool>,
    started: SyncSender<Result<(), StartError>>,
) {
    // The drain loop keeps the watchdog fed (R83); like T1 and T2 (R40) it
    // runs at the user-interactive class so a busy Mac does not starve it.
    // SAFETY: sets the calling thread's own QoS class.
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0);
    }
    let shim = match DeskInput::create(&config.shim, Some(thread::current())) {
        Ok(shim) => shim,
        Err(error) => {
            let _ = started.send(Err(StartError::Create(error)));
            return;
        }
    };
    let mut engine = Engine::new(config.device, config.target, shim, UptimeClock, sink);
    engine.start();
    let _ = started.send(Ok(()));
    let failure = engine.serve(&jobs, &stop);
    engine.shutdown();
    let Engine { shim, mut sink, .. } = engine;
    let destroyed = shim.destroy();
    sink(EngineEvent::Stopped { failure, destroyed });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::io::Write;
    use std::path::PathBuf;
    use std::process::{Command as Process, Stdio};
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    use muster_desk::event::{
        DeskBody, Epoch, KeyCode, KeyboardType, LayoutClass, Locks, Modifiers,
    };
    use muster_desk::geometry::Topology;
    use muster_desk::keymap::PAGE_KEYBOARD;
    use muster_desk::policy::MacState;
    use muster_desk::source::{EscapeKind, Mode};
    use muster_desk::validate::{Checked, RecordValidator};

    // -- R139 item 25: Rust and C agree --------------------------------------

    /// Appends C11 assertions that the C struct `$c` has the Rust mirror's
    /// size and alignment, and each listed field its offset and size.
    macro_rules! c_layout {
        ($out:ident, $ty:ty, $c:literal, $value:expr, [$($field:ident),+ $(,)?]) => {{
            let value: $ty = $value;
            $out.push_str(&format!(
                "_Static_assert(sizeof({c}) == {} && _Alignof({c}) == {}, \"{c}\");\n",
                size_of::<$ty>(),
                align_of::<$ty>(),
                c = $c,
            ));
            $(
                $out.push_str(&format!(
                    "_Static_assert(offsetof({c}, {f}) == {} && \
                     sizeof((({c} *)0)->{f}) == {}, \"{c}.{f}\");\n",
                    offset_of!($ty, $field),
                    size_of_val(&value.$field),
                    c = $c,
                    f = stringify!($field),
                ));
            )+
        }};
    }

    fn layout_assertions() -> String {
        let mut c = String::from("#include <stddef.h>\n#include \"DeskInput.h\"\n");
        c_layout!(
            c,
            MiChord,
            "mi_chord",
            MiChord::default(),
            [keycode, reserved, required_flags]
        );
        c_layout!(
            c,
            MiConfig,
            "mi_config",
            MiConfig::default(),
            [
                abi_version,
                queue_capacity,
                heartbeat_timeout_ms,
                watchdog_period_ms,
                marker,
                inject_state_id,
                chord_count,
                chords,
                notify,
                notify_ctx,
            ]
        );
        c_layout!(
            c,
            MiEvent,
            "mi_event",
            MiEvent::default(),
            [
                seq,
                t_capture_ns,
                t_cg,
                flags,
                mode_gen,
                x,
                y,
                dx,
                dy,
                udx,
                udy,
                line_dy,
                line_dx,
                px_dy,
                px_dx,
                kind,
                cg_type,
                keyboard_type,
                notice_arg,
                wheel_dy,
                wheel_dx,
                lost_motion,
                keycode,
                notice,
                button,
                origin,
                autorepeat,
                click_state,
                continuous,
                scroll_phase,
                momentum_phase,
                disposition,
            ]
        );
        c_layout!(
            c,
            MiDisplay,
            "mi_display",
            MiDisplay::ZERO,
            [
                id,
                uuid,
                is_main,
                is_builtin,
                is_mirror_secondary,
                x,
                y,
                width,
                height,
            ]
        );
        c_layout!(
            c,
            MiConsole,
            "mi_console",
            MiConsole::default(),
            [on_console, login_done, screen_locked, uid_matches,]
        );
        c_layout!(
            c,
            MiPermissions,
            "mi_permissions",
            MiPermissions::default(),
            [
                accessibility,
                input_monitoring,
                hid_post,
                listen_event,
                post_event,
            ]
        );
        c_layout!(
            c,
            MiStatusReport,
            "mi_status_report",
            MiStatusReport::default(),
            [
                tap_enabled,
                effective_mask,
                queue_depth,
                queue_capacity,
                recorded,
                dropped_pass,
                lost_motion,
                suppressed,
                passed_preheld,
                other_synthetic,
                ours_seen,
                marker_pid_mismatch,
                postheld_suppressed,
                t1_stall_restores,
                tap_disabled_timeout,
                tap_disabled_user,
                tap_reenabled,
                watchdog_trips,
                overflow_escapes,
                chord_hits,
                last_heartbeat_age_ms,
                t1_tick,
                callback_p50_us,
                callback_p99_us,
                callback_max_us,
                latched,
                restore_id,
                hidden_by_shim,
                dissociated_by_shim,
                inhibit,
            ]
        );
        let mut constants: Vec<(&str, i64)> = vec![
            ("MI_ABI_VERSION", i64::from(ABI_VERSION)),
            ("MI_MAX_DISPLAYS", MI_MAX_DISPLAYS as i64),
            ("MI_OK", 0),
            ("MI_NOOP", 1),
            ("MI_TAP_SESSION", i64::from(MI_TAP_SESSION)),
            (
                "MI_TAP_ANNOTATED_SESSION",
                i64::from(MI_TAP_ANNOTATED_SESSION),
            ),
            ("MI_TAP_FILTER", i64::from(MI_TAP_FILTER)),
            ("MI_TAP_LISTEN_ONLY", i64::from(MI_TAP_LISTEN_ONLY)),
            ("MI_MODE_PASS", i64::from(MI_MODE_PASS)),
            ("MI_MODE_SUPPRESS", i64::from(MI_MODE_SUPPRESS)),
            ("MI_REC_EVENT", i64::from(MI_REC_EVENT)),
            ("MI_REC_NOTICE", i64::from(MI_REC_NOTICE)),
            ("MI_ORIGIN_HARDWARE", i64::from(MI_ORIGIN_HARDWARE)),
            ("MI_ORIGIN_OURS", i64::from(MI_ORIGIN_OURS)),
            ("MI_ORIGIN_OTHER", i64::from(MI_ORIGIN_OTHER)),
            ("MI_DISP_PASSED", i64::from(MI_DISP_PASSED)),
            ("MI_DISP_SUPPRESSED", i64::from(MI_DISP_SUPPRESSED)),
            ("MI_DISP_PASSED_PREHELD", i64::from(MI_DISP_PASSED_PREHELD)),
            ("MI_REPAIR_KEY", i64::from(MI_REPAIR_KEY)),
            ("MI_REPAIR_BUTTON", i64::from(MI_REPAIR_BUTTON)),
            ("MI_ACCESS_GRANTED", i64::from(MI_ACCESS_GRANTED)),
            ("MI_ACCESS_DENIED", i64::from(MI_ACCESS_DENIED)),
            ("MI_ACCESS_UNKNOWN", i64::from(MI_ACCESS_UNKNOWN)),
            ("MI_REQ_ACCESSIBILITY", i64::from(MI_REQ_ACCESSIBILITY)),
            (
                "MI_REQ_INPUT_MONITORING",
                i64::from(MI_REQ_INPUT_MONITORING),
            ),
            ("MI_REQ_LISTEN_EVENT", i64::from(MI_REQ_LISTEN_EVENT)),
            ("MI_REQ_POST_EVENT", i64::from(MI_REQ_POST_EVENT)),
        ];
        // R35: the error statuses `muster-desk` decodes.
        for (name, error) in [
            ("MI_E_ARG", ShimError::Arg),
            ("MI_E_STATE", ShimError::State),
            ("MI_E_TAP", ShimError::Tap),
            ("MI_E_DENIED", ShimError::Denied),
            ("MI_E_LOCKED", ShimError::Locked),
            ("MI_E_INHIBITED", ShimError::Inhibited),
            ("MI_E_LATCHED", ShimError::Latched),
            ("MI_E_STALE", ShimError::Stale),
            ("MI_E_CG", ShimError::Cg(0)),
            ("MI_E_FULL", ShimError::Full),
            ("MI_E_THREAD", ShimError::Thread),
            ("MI_E_INTERNAL", ShimError::Internal),
        ] {
            constants.push((name, i64::from(error.status())));
        }
        // R54: notice codes pass through unchanged.
        for (name, notice) in [
            ("MI_NOTICE_TAP_DISABLED_TIMEOUT", Notice::TapDisabledTimeout),
            ("MI_NOTICE_TAP_DISABLED_USER", Notice::TapDisabledUser),
            ("MI_NOTICE_TAP_REENABLE_FAILED", Notice::TapReenableFailed),
            ("MI_NOTICE_TAP_THREAD_EXITED", Notice::TapThreadExited),
            ("MI_NOTICE_CHORD", Notice::Chord),
            ("MI_NOTICE_WATCHDOG_EXPIRED", Notice::WatchdogExpired),
            ("MI_NOTICE_OVERFLOW", Notice::Overflow),
            ("MI_NOTICE_DISPLAYS_CHANGED", Notice::DisplaysChanged),
            ("MI_NOTICE_RESTORED", Notice::Restored),
        ] {
            constants.push((name, i64::from(notice as u16)));
        }
        for (name, value) in constants {
            c.push_str(&format!(
                "_Static_assert({name} == {value}, \"{name} is {value}\");\n"
            ));
        }
        c
    }

    /// R139 item 25 (`ffi_layout`), R34: every mirrored struct has the C
    /// size and alignment, every field the C offset and size, and every
    /// constant the header's value. Rust computes the numbers; clang checks
    /// them against `DeskInput.h`.
    #[test]
    fn ffi_layout() {
        assert_eq!(size_of::<MiEvent>(), 160);
        assert_eq!(size_of::<MiConfig>(), 112);
        assert_eq!(size_of::<MiChord>(), 16);
        assert_eq!(size_of::<MiDisplay>(), 80);
        assert_eq!(size_of::<MiConsole>(), 4);
        assert_eq!(size_of::<MiPermissions>(), 20);
        assert_eq!(size_of::<MiStatusReport>(), 200);
        assert_eq!(align_of::<MiEvent>(), 8);
        let include = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../native/apple/MusterMacShim/Sources/Input");
        assert!(include.join("DeskInput.h").is_file(), "{include:?}");
        let source = layout_assertions();
        let mut clang = Process::new("xcrun")
            .args(["clang", "-fsyntax-only", "-std=c11", "-x", "c", "-I"])
            .arg(&include)
            .arg("-")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run xcrun clang (build.rs needs it too)");
        clang
            .stdin
            .take()
            .expect("clang stdin")
            .write_all(source.as_bytes())
            .expect("write the layout check");
        let output = clang.wait_with_output().expect("clang output");
        assert!(
            output.status.success(),
            "the C header disagrees:\n{}\n{source}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    /// R34: the shim linked into this binary speaks the engine's ABI.
    #[test]
    fn abi_version_matches_the_engine() {
        assert_eq!(shim_abi_version(), ABI_VERSION);
        assert_eq!(check_abi(), Ok(()));
    }

    // -- R11: records and notices --------------------------------------------

    fn c_event(seq: u64, cg_type: u32) -> MiEvent {
        MiEvent {
            seq,
            t_capture_ns: 1_000 + seq,
            kind: MI_REC_EVENT,
            cg_type,
            origin: MI_ORIGIN_HARDWARE,
            disposition: MI_DISP_SUPPRESSED,
            ..MiEvent::default()
        }
    }

    fn c_notice(notice: Notice, arg: u32) -> MiEvent {
        MiEvent {
            kind: MI_REC_NOTICE,
            notice: notice as u16,
            notice_arg: arg,
            mode_gen: if notice == Notice::Restored {
                u64::from(arg)
            } else {
                0
            },
            ..MiEvent::default()
        }
    }

    /// R11, R50: the header's numbering becomes `muster-desk`'s, every field
    /// is carried over, and the engine's validator accepts the result.
    #[test]
    fn records_convert_from_the_c_numbering() {
        let raw = MiEvent {
            t_cg: 77,
            flags: 0x0010_0008,
            mode_gen: 3,
            x: 10.5,
            y: -20.25,
            dx: 1.5,
            dy: -2.5,
            udx: 3.0,
            udy: -4.0,
            line_dy: 1.0,
            line_dx: -1.0,
            px_dy: 12.0,
            px_dx: -6.0,
            keyboard_type: 40,
            wheel_dy: 2,
            wheel_dx: -1,
            lost_motion: 5,
            keycode: 0x37,
            button: 4,
            autorepeat: 1,
            click_state: 2,
            continuous: 1,
            scroll_phase: 2,
            momentum_phase: 0,
            disposition: MI_DISP_PASSED_PREHELD,
            ..c_event(7, 22)
        };
        let record = record_from_c(&raw);
        assert_eq!(record.kind, RecordKind::Event as u32);
        assert_eq!(record.origin, Origin::Hardware as u8);
        assert_eq!(record.disposition, Disposition::PassedPreheld as u8);
        assert_eq!(
            (record.seq, record.t_capture_ns, record.t_cg, record.flags),
            (7, 1_007, 77, 0x0010_0008)
        );
        assert_eq!(
            (
                record.x, record.y, record.dx, record.dy, record.udx, record.udy
            ),
            (10.5, -20.25, 1.5, -2.5, 3.0, -4.0)
        );
        assert_eq!(
            (record.line_dy, record.line_dx, record.px_dy, record.px_dx),
            (1.0, -1.0, 12.0, -6.0)
        );
        assert_eq!(
            (
                record.cg_type,
                record.keyboard_type,
                record.wheel_dy,
                record.wheel_dx
            ),
            (22, 40, 2, -1)
        );
        assert_eq!(
            (
                record.lost_motion,
                record.keycode,
                record.button,
                record.mode_gen
            ),
            (5, 0x37, 4, 3)
        );
        assert_eq!(
            (
                record.autorepeat,
                record.click_state,
                record.continuous,
                record.scroll_phase,
                record.momentum_phase
            ),
            (1, 2, 1, 2, 0)
        );
        let mut validator = RecordValidator::new();
        validator.set_published_generation(3);
        let check = validator.check(&record).expect("a valid record");
        assert!(matches!(
            check.record,
            Checked::Event {
                disposition: Disposition::PassedPreheld,
                ..
            }
        ));
        for (c, desk) in [
            (MI_DISP_PASSED, Disposition::Passed),
            (MI_DISP_SUPPRESSED, Disposition::Suppressed),
        ] {
            let record = record_from_c(&MiEvent {
                disposition: c,
                ..c_event(1, 5)
            });
            assert_eq!(record.disposition, desk as u8);
        }
        for (c, desk) in [
            (MI_ORIGIN_OURS, Origin::Ours),
            (MI_ORIGIN_OTHER, Origin::OtherSynthetic),
        ] {
            let record = record_from_c(&MiEvent {
                origin: c,
                ..c_event(1, 5)
            });
            assert_eq!(record.origin, desk as u8);
        }
    }

    /// R11: values outside the header's enums never reach the engine as
    /// valid records; a record of unknown kind shows as a sequence gap.
    #[test]
    fn invalid_c_values_are_refused() {
        for broken in [
            MiEvent {
                kind: 0,
                ..c_event(2, 5)
            },
            MiEvent {
                kind: 3,
                ..c_event(2, 5)
            },
            MiEvent {
                origin: 0,
                ..c_event(2, 5)
            },
            MiEvent {
                origin: MI_ORIGIN_OURS,
                ..c_event(2, 5)
            },
            MiEvent {
                origin: 9,
                ..c_event(2, 5)
            },
            MiEvent {
                disposition: 0,
                ..c_event(2, 5)
            },
            MiEvent {
                disposition: 4,
                ..c_event(2, 5)
            },
        ] {
            let mut validator = RecordValidator::new();
            assert!(validator.check(&record_from_c(&c_event(1, 5))).is_ok());
            assert!(
                validator.check(&record_from_c(&broken)).is_err(),
                "{broken:?}"
            );
        }
        let mut validator = RecordValidator::new();
        assert!(validator.check(&record_from_c(&c_event(1, 5))).is_ok());
        let unknown_kind = MiEvent {
            kind: 9,
            ..c_event(2, 5)
        };
        assert!(validator.check(&record_from_c(&unknown_kind)).is_err());
        let next = validator
            .check(&record_from_c(&c_event(3, 5)))
            .expect("the next valid record");
        assert_eq!(next.lost, 1, "the refused record 2 shows as lost");
    }

    /// R54, R85: notices keep their codes and arguments; `RESTORED`
    /// carries the restore id the engine acknowledges, and a restore id the
    /// 32-bit argument cannot hold is refused.
    #[test]
    fn notices_carry_their_codes_and_restore_ids() {
        let mut validator = RecordValidator::new();
        let chord = record_from_c(&c_notice(Notice::Chord, 0));
        assert_eq!(chord.kind, RecordKind::Notice as u32);
        assert_eq!(
            validator.check(&chord).unwrap().record,
            Checked::Notice {
                notice: Notice::Chord,
                arg: 0
            }
        );
        let restored = record_from_c(&c_notice(Notice::Restored, 42));
        assert_eq!(
            validator.check(&restored).unwrap().record,
            Checked::Notice {
                notice: Notice::Restored,
                arg: 42
            }
        );
        let too_big = MiEvent {
            mode_gen: (1 << 32) | 42,
            ..c_notice(Notice::Restored, 42)
        };
        assert!(validator.check(&record_from_c(&too_big)).is_err());
        let unknown = MiEvent {
            notice: 15,
            ..c_notice(Notice::Overflow, 0)
        };
        assert!(validator.check(&record_from_c(&unknown)).is_err());
    }

    /// R11, R72: display UUIDs and permission values from the shim are
    /// checked before use.
    #[test]
    fn display_uuids_and_access_values_are_checked() {
        let mut d = MiDisplay::ZERO;
        d.uuid[..4].copy_from_slice(b"AB-1");
        assert_eq!(display_from_c(&d).uuid, "AB-1");
        let mut unterminated = MiDisplay::ZERO;
        unterminated.uuid = [b'A'; 37];
        assert_eq!(display_from_c(&unterminated).uuid, "");
        let mut binary = MiDisplay::ZERO;
        binary.uuid[..2].copy_from_slice(&[0xC3, 0xA9]);
        assert_eq!(display_from_c(&binary).uuid, "");
        assert_eq!(access_from_c(MI_ACCESS_UNKNOWN), Ok(Access::NotDetermined));
        assert_eq!(access_from_c(7), Err(ShimError::Internal));
    }

    // -- the real shim, without a tap ----------------------------------------
    //
    // These tests create real handles but never start a tap, post an event,
    // warp, hide the cursor or set Caps Lock: they need no TCC grant and
    // leave the session alone. Without a window server the shim cannot
    // create its event source (MI_E_CG); the tests then say so and stop.

    fn real_shim(config: &ShimConfig) -> Option<DeskInput> {
        match DeskInput::create(config, Some(thread::current())) {
            Ok(shim) => Some(shim),
            Err(CreateError::Shim(ShimError::Cg(_))) => {
                eprintln!("skipped: no window server for CGEventSourceCreate");
                None
            }
            Err(error) => panic!("create: {error:?}"),
        }
    }

    /// R51, R54, R55, R84 over the real C ABI: an expired heartbeat with
    /// nothing to restore raises WATCHDOG_EXPIRED once; the notify callback
    /// runs, `wait` reports it and `drain` returns it as a sticky notice
    /// that the engine's validator accepts.
    #[test]
    fn real_shim_delivers_a_watchdog_notice() {
        let mut config = ShimConfig::new(0x5EED_0424);
        config.heartbeat_timeout_ms = 500;
        config.watchdog_period_ms = 20;
        let Some(mut shim) = real_shim(&config) else {
            return;
        };
        let status = shim.status().unwrap();
        assert_eq!(status.queue_capacity, 1024);
        assert!(!status.tap_enabled && !status.latched && !status.inhibit);
        assert!(!shim.wait(0).unwrap(), "nothing is ready yet");
        // R46: Suppress needs a running filter tap.
        assert_eq!(shim.set_mode(TapMode::Suppress, 1), Err(ShimError::State));
        // R67, R68: refused in mode Pass before any OS call.
        assert_eq!(shim.associate(false), Err(ShimError::State));
        assert_eq!(shim.cursor_hide(), Err(ShimError::State));
        assert_eq!(shim.injected_state(), Ok(InjectedState::default()));
        assert_eq!(shim.ack_restore(1), Err(ShimError::Arg));
        assert_eq!(shim.tap_stop(), Err(ShimError::State));
        shim.heartbeat().unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !shim.wait(50).unwrap() {
            assert!(Instant::now() < deadline, "no watchdog notice");
        }
        let mut records = [ShimRecord::default(); 8];
        let count = shim.drain(&mut records).unwrap();
        assert_eq!(count, 1);
        let mut validator = RecordValidator::new();
        let check = validator.check(&records[0]).unwrap();
        assert_eq!(
            check.record,
            Checked::Notice {
                notice: Notice::WatchdogExpired,
                arg: 0
            }
        );
        // R55: the notify runs on the watchdog thread right after the
        // notice is visible, so `wait` can return before it has counted.
        let deadline = Instant::now() + Duration::from_secs(2);
        while shim.wakes() == 0 {
            assert!(Instant::now() < deadline, "notify ran (R55)");
            thread::sleep(Duration::from_millis(1));
        }
        let status = shim.status().unwrap();
        assert_eq!(status.watchdog_trips, 1);
        assert!(!status.latched, "nothing was restored");
        assert_eq!(shim.destroy(), Ok(()));
    }

    /// R143, R144: the engine thread creates the handle, runs jobs on
    /// itself, heartbeats while idle, and destroys the handle on stop.
    #[test]
    fn engine_thread_runs_jobs_and_destroys_the_handle() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&events);
        let config = EngineConfig::new(DeviceId([0xA1; 32]));
        let engine = match EngineThread::spawn(config, move |event| {
            seen.lock().unwrap().push(event);
        }) {
            Ok(engine) => engine,
            Err(StartError::Create(CreateError::Shim(ShimError::Cg(_)))) => {
                eprintln!("skipped: no window server for CGEventSourceCreate");
                return;
            }
            Err(error) => panic!("spawn: {error:?}"),
        };
        let name = engine
            .call(
                |_| thread::current().name().map(str::to_owned),
                Duration::from_secs(2),
            )
            .unwrap();
        assert_eq!(name.as_deref(), Some("muster-desk-input"));
        // R83: idle, the loop keeps feeding the shim's 1 s watchdog; sample
        // for longer than that.
        let started = Instant::now();
        let mut oldest = 0;
        while started.elapsed() < Duration::from_millis(1_300) {
            thread::sleep(Duration::from_millis(100));
            let status = engine
                .call(|e| e.shim.status(), Duration::from_secs(2))
                .unwrap()
                .unwrap();
            assert_eq!(status.queue_capacity, 1024);
            assert_eq!(status.watchdog_trips, 0, "the loop heartbeats (R83)");
            oldest = oldest.max(status.last_heartbeat_age_ms);
        }
        assert!(oldest < 500, "a heartbeat was {oldest} ms old");
        // Spec section 5.6: the job queue is bounded; a full queue refuses
        // at once.
        let (hold, held) = mpsc::sync_channel::<()>(0);
        let (entered, entered_rx) = mpsc::sync_channel(1);
        engine
            .run(move |_| {
                let _ = entered.send(());
                let _ = held.recv_timeout(Duration::from_secs(2));
            })
            .unwrap();
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let mut queued = 0;
        let refused = loop {
            match engine.run(|_| {}) {
                Ok(()) => queued += 1,
                Err(error) => break error,
            }
            assert!(queued <= JOB_CAPACITY);
        };
        drop(hold);
        assert_eq!(refused, CallError::Full);
        assert_eq!(queued, JOB_CAPACITY);
        // The queued jobs drain in bounded passes, then a call answers.
        let deadline = Instant::now() + Duration::from_secs(2);
        let answer = loop {
            match engine.call(|_| 7, Duration::from_secs(2)) {
                Err(CallError::Full) if Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(5));
                }
                other => break other,
            }
        };
        assert_eq!(answer, Ok(7));
        assert!(engine.stop().is_ok());
        let events = events.lock().unwrap();
        assert!(
            events.iter().any(|e| matches!(e, EngineEvent::Panels(_))),
            "the first display read is reported"
        );
        assert_eq!(
            events.last(),
            Some(&EngineEvent::Stopped {
                failure: None,
                destroyed: Ok(())
            })
        );
    }

    // -- the engine loop over a fake shim ------------------------------------

    /// A shim that records what the loop asks of it.
    #[derive(Default)]
    struct Fake {
        records: VecDeque<ShimRecord>,
        drain_error: Option<ShimError>,
        heartbeats: u32,
        status: ShimStatusReport,
        status_reads: u32,
        displays: Vec<ShimDisplay>,
        display_reads: u32,
        tap: bool,
        /// What `set_mode` and the posts answer (R143 tests).
        call_error: Option<ShimError>,
        permissions_error: Option<ShimError>,
        /// The last `set_mode`.
        mode: Option<(TapMode, u64)>,
        cursor: LocalPoint,
        /// The last event `seq` handed out, as the shim numbers (R54).
        seq: u64,
        /// Latched like [`DeskInput`] does ([`latch_fault`]).
        fault: Option<AdapterFailure>,
        /// The order of heartbeats and tap starts.
        log: Vec<&'static str>,
        /// Event types a started tap does not get (its mask lacks them).
        tap_missing: u64,
        /// What was posted, in order.
        posted: Vec<&'static str>,
    }

    impl Fake {
        /// A passed hardware motion to local (x, 50), numbered and stamped
        /// with the mode generation as the shim does (R50, R54).
        fn motion(&mut self, x: f64, dx: f64, now: u64) {
            self.seq += 1;
            self.cursor = LocalPoint { x, y: 50.0 };
            self.records.push_back(ShimRecord {
                seq: self.seq,
                t_capture_ns: now,
                mode_gen: self.mode.map_or(0, |(_, generation)| generation),
                kind: RecordKind::Event as u32,
                cg_type: 5,
                x,
                y: 50.0,
                dx,
                origin: Origin::Hardware as u8,
                disposition: Disposition::Passed as u8,
                ..ShimRecord::default()
            });
        }

        /// A passed hardware press or release of the left button at local
        /// (x, 50).
        fn button(&mut self, x: f64, down: bool, now: u64) {
            self.seq += 1;
            self.records.push_back(ShimRecord {
                seq: self.seq,
                t_capture_ns: now,
                mode_gen: self.mode.map_or(0, |(_, generation)| generation),
                kind: RecordKind::Event as u32,
                cg_type: if down { 1 } else { 2 },
                x,
                y: 50.0,
                origin: Origin::Hardware as u8,
                disposition: Disposition::Passed as u8,
                ..ShimRecord::default()
            });
        }

        /// A notice with the next sequence number.
        fn notice(&mut self, notice: Notice) {
            self.seq += 1;
            self.records
                .push_back(super::tests::notice(self.seq, notice));
        }

        fn answer<T>(&mut self, value: T) -> ShimResult<T> {
            let result = match self.call_error {
                Some(error) => Err(error),
                None => Ok(value),
            };
            latch_fault(&mut self.fault, result)
        }
    }

    fn granted() -> InputPermissions {
        InputPermissions {
            accessibility: Access::Granted,
            input_monitoring: Access::Granted,
            listen_event: Access::Granted,
            post_event: Access::Granted,
            hid_post: Access::Granted,
        }
    }

    impl Shim for Fake {
        fn set_mode(&mut self, mode: TapMode, generation: u64) -> ShimResult<()> {
            self.mode = Some((mode, generation));
            self.answer(())
        }
        fn ack_restore(&mut self, _: u64) -> ShimResult<()> {
            Ok(())
        }
        fn tap_start(&mut self, _: TapLocation, _: TapOption, mask: u64) -> ShimResult<u64> {
            self.log.push("tap_start");
            self.tap = true;
            Ok(mask & !self.tap_missing)
        }
        fn tap_stop(&mut self) -> ShimResult<()> {
            self.log.push("tap_stop");
            self.tap = false;
            Ok(())
        }
        fn drain(&mut self, out: &mut [ShimRecord]) -> ShimResult<usize> {
            if let Some(error) = self.drain_error {
                return Err(error);
            }
            let mut count = 0;
            while count < out.len() {
                let Some(record) = self.records.pop_front() else {
                    break;
                };
                out[count] = record;
                count += 1;
            }
            Ok(count)
        }
        fn wait(&mut self, _: u32) -> ShimResult<bool> {
            Ok(!self.records.is_empty())
        }
        fn heartbeat(&mut self) -> ShimResult<()> {
            self.log.push("heartbeat");
            self.heartbeats += 1;
            Ok(())
        }
        fn status(&mut self) -> ShimResult<ShimStatusReport> {
            self.status_reads += 1;
            Ok(self.status)
        }
        fn post_motion(
            &mut self,
            _: LocalPoint,
            _: Delta,
            _: Option<Button>,
            _: u8,
            _: u64,
        ) -> ShimResult<Posted> {
            self.posted.push("motion");
            self.answer(Posted::Done)
        }
        fn post_button(
            &mut self,
            _: Button,
            _: bool,
            _: LocalPoint,
            _: u8,
            _: u64,
        ) -> ShimResult<Posted> {
            self.posted.push("button");
            self.answer(Posted::Done)
        }
        fn post_scroll(&mut self, _: LocalPoint, _: &ScrollPost, _: u64) -> ShimResult<Posted> {
            self.posted.push("scroll");
            self.answer(Posted::Done)
        }
        fn post_key(&mut self, _: u16, down: bool, _: bool, _: u64, _: u8) -> ShimResult<Posted> {
            self.posted.push(if down { "key down" } else { "key up" });
            self.answer(Posted::Done)
        }
        fn release_all(&mut self, _: Option<LocalPoint>) -> ShimResult<u32> {
            self.posted.push("release all");
            Ok(0)
        }
        fn set_inhibit(&mut self, _: bool) -> ShimResult<()> {
            Ok(())
        }
        fn injected_state(&mut self) -> ShimResult<InjectedState> {
            Ok(InjectedState::default())
        }
        fn post_repair_up(
            &mut self,
            _: RepairKind,
            _: u16,
            _: Option<LocalPoint>,
            _: u64,
        ) -> ShimResult<Posted> {
            Ok(Posted::Done)
        }
        fn warp(&mut self, _: LocalPoint, _: bool) -> ShimResult<()> {
            Ok(())
        }
        fn associate(&mut self, _: bool) -> ShimResult<()> {
            Ok(())
        }
        fn cursor_hide(&mut self) -> ShimResult<()> {
            Ok(())
        }
        fn cursor_show(&mut self) -> ShimResult<()> {
            Ok(())
        }
        fn cursor_location(&mut self) -> ShimResult<LocalPoint> {
            Ok(self.cursor)
        }
        fn displays(&mut self) -> ShimResult<Vec<ShimDisplay>> {
            self.display_reads += 1;
            Ok(self.displays.clone())
        }
        fn console(&mut self) -> ShimResult<ConsoleSample> {
            Ok(ConsoleSample::UNLOCKED)
        }
        fn secure_input(&mut self) -> ShimResult<bool> {
            Ok(false)
        }
        fn caps_lock(&mut self) -> ShimResult<bool> {
            Ok(false)
        }
        fn set_caps_lock(&mut self, _: bool) -> ShimResult<()> {
            Ok(())
        }
        fn double_click_interval_ms(&mut self) -> ShimResult<u32> {
            Ok(500)
        }
        fn keyboard_layout_class(&mut self, _: u8) -> ShimResult<u32> {
            Ok(0)
        }
        fn key_state(&mut self, _: u16) -> ShimResult<HeldState> {
            Ok(HeldState::default())
        }
        fn button_state(&mut self, _: Button) -> ShimResult<HeldState> {
            Ok(HeldState::default())
        }
        fn idle_seconds(&mut self) -> ShimResult<f64> {
            Ok(0.0)
        }
        fn permissions(&mut self) -> ShimResult<InputPermissions> {
            match self.permissions_error {
                Some(error) => latch_fault(&mut self.fault, Err(error)),
                None => Ok(granted()),
            }
        }
        fn request(&mut self, _: PermissionRequest) -> ShimResult<InputPermissions> {
            Ok(granted())
        }
    }

    impl EngineShim for Fake {
        fn tap_running(&self) -> bool {
            self.tap
        }
        fn fault(&self) -> Option<AdapterFailure> {
            self.fault
        }
    }

    /// A clock the test advances; clones share the time.
    #[derive(Clone, Default)]
    struct TestClock(Arc<AtomicU64>);

    impl TestClock {
        fn advance(&self, ns: u64) {
            self.0.fetch_add(ns, Ordering::Relaxed);
        }
    }

    impl Clock for TestClock {
        fn now_ns(&mut self) -> u64 {
            self.0.load(Ordering::Relaxed)
        }
    }

    const MS: u64 = 1_000_000;

    type Events = Arc<Mutex<Vec<EngineEvent>>>;

    fn harness(shim: Fake) -> (Engine<Fake, TestClock>, Events, TestClock) {
        let events: Events = Arc::default();
        let seen = Arc::clone(&events);
        let clock = TestClock::default();
        clock.advance(1_000 * MS);
        let engine = Engine::new(
            DeviceId([0xA1; 32]),
            TargetConfig::default(),
            shim,
            clock.clone(),
            Box::new(move |event| seen.lock().unwrap().push(event)),
        );
        (engine, events, clock)
    }

    fn display(uuid: &str, width: f64) -> ShimDisplay {
        ShimDisplay {
            id: 1,
            uuid: uuid.into(),
            is_main: true,
            is_builtin: true,
            is_mirror_secondary: false,
            bounds: Rect::new(0.0, 0.0, width, 900.0),
        }
    }

    fn notice(seq: u64, notice: Notice) -> ShimRecord {
        ShimRecord {
            seq,
            kind: RecordKind::Notice as u32,
            notice: notice as u16,
            ..ShimRecord::default()
        }
    }

    fn panels(events: &Events) -> Vec<Vec<Panel>> {
        events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                EngineEvent::Panels(p) => Some(p.clone()),
                _ => None,
            })
            .collect()
    }

    /// R83, R82: every turn heartbeats after draining; status is read and
    /// reported once a second, not on every turn.
    #[test]
    fn engine_turn_heartbeats_and_reads_status() {
        let (mut engine, events, clock) = harness(Fake::default());
        engine.start();
        assert_eq!(engine.turn(), Turn::Idle);
        assert_eq!(engine.shim.heartbeats, 1);
        assert_eq!(engine.shim.status_reads, 1);
        clock.advance(100 * MS);
        assert_eq!(engine.turn(), Turn::Idle);
        assert_eq!(engine.shim.heartbeats, 2);
        assert_eq!(engine.shim.status_reads, 1);
        clock.advance(1_000 * MS);
        assert_eq!(engine.turn(), Turn::Idle);
        assert_eq!(engine.shim.status_reads, 2);
        let statuses = events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| matches!(e, EngineEvent::Status(_)))
            .count();
        assert_eq!(statuses, 2);
    }

    /// R143: `MI_E_INTERNAL`, `MI_E_THREAD` and unknown statuses stop the
    /// adapter; other errors do not.
    #[test]
    fn engine_turn_stops_on_adapter_failures_only() {
        for (error, turn) in [
            (ShimError::Internal, Turn::Failed(AdapterFailure::Internal)),
            (ShimError::Thread, Turn::Failed(AdapterFailure::Thread)),
            (
                ShimError::Unknown(-99),
                Turn::Failed(AdapterFailure::Internal),
            ),
            (ShimError::Locked, Turn::Idle),
        ] {
            let (mut engine, _, _) = harness(Fake {
                drain_error: Some(error),
                ..Fake::default()
            });
            assert_eq!(engine.turn(), turn, "{error:?}");
        }
    }

    /// R81: while a tap runs, a `t1_tick` that stays the same for 1 s is
    /// `TAP_THREAD_EXITED`, an adapter failure (R143).
    #[test]
    fn engine_detects_a_stalled_tap_thread() {
        let stalled = ShimStatusReport {
            t1_tick: 5,
            ..ShimStatusReport::default()
        };
        let (mut engine, _, clock) = harness(Fake {
            tap: true,
            status: stalled,
            ..Fake::default()
        });
        assert_eq!(engine.turn(), Turn::Idle);
        clock.advance(1_100 * MS);
        assert_eq!(engine.turn(), Turn::Failed(AdapterFailure::TapThreadExited));
        // Without a tap the tick is not watched.
        let (mut engine, _, clock) = harness(Fake {
            status: stalled,
            ..Fake::default()
        });
        assert_eq!(engine.turn(), Turn::Idle);
        clock.advance(1_100 * MS);
        assert_eq!(engine.turn(), Turn::Idle);
    }

    /// R143, F12: a sequence gap beyond what the shim counts in
    /// `dropped_pass` is an adapter failure; one it accounts for is not.
    /// The records are numbered as the shim numbers them: an overflow that
    /// ends suppression consumes the number of the event it could not
    /// record, counts it in `dropped_pass`, and raises `OVERFLOW` as a
    /// notice with `seq` 0.
    #[test]
    fn record_gaps_the_shim_cannot_explain_stop_the_adapter() {
        for (dropped_pass, turn) in [
            (0, Turn::Failed(AdapterFailure::RecordGap)),
            (1, Turn::Idle),
        ] {
            let mut shim = Fake::default();
            shim.status.dropped_pass = dropped_pass;
            shim.status.overflow_escapes = 1;
            for raw in [
                c_event(1, 10),
                c_notice(Notice::Overflow, 0),
                c_event(3, 11),
            ] {
                shim.records.push_back(record_from_c(&raw));
            }
            let (mut engine, _, _) = harness(shim);
            assert_eq!(engine.turn(), turn, "dropped_pass {dropped_pass}");
        }
    }

    fn desk_panel(device: DeviceId, x: f64) -> Panel {
        Panel {
            id: Panel::id_for(&device, &format!("DISPLAY-{x}")),
            device,
            name: String::new(),
            local: Rect::new(0.0, 0.0, 100.0, 100.0),
            frame: Rect::new(x, 0.0, 100.0, 100.0),
        }
    }

    /// R73, R96: a display change while Mac-A sends releases its stream on
    /// Mac-B, returns the cursor home and releases the stream that injects
    /// on Mac-A, all on the engine thread and before the new panels are
    /// reported; nothing routes afterwards until the desk re-arms.
    #[test]
    fn a_display_change_pauses_before_the_panels_are_reported() {
        let mac_a = DeviceId([0xA1; 32]);
        let mac_b = DeviceId([0xB2; 32]);
        let (mut engine, events, clock) = harness(Fake {
            displays: vec![display("DISPLAY-1", 100.0)],
            ..Fake::default()
        });
        engine.start();
        engine.streams = Streams::new(Topology::new(vec![
            desk_panel(mac_a, 0.0),
            desk_panel(mac_b, 100.0),
        ]));
        let epoch = Epoch([9; 16]);
        engine.source.arm(&mut engine.shim, epoch, &engine.streams);
        let now = engine.now_ns();
        engine
            .target
            .open_stream(&mut engine.shim, &mac_b, epoch, 1, now)
            .unwrap();
        // Mac-A's own motion claims, then crosses its right edge.
        for x in [50.0, 99.0] {
            clock.advance(MS);
            let now = engine.now_ns();
            engine.shim.motion(x, 2.0, now);
            assert_eq!(engine.turn(), Turn::Idle);
        }
        assert_eq!(engine.source.target(), Some(mac_b), "Mac-A sends to Mac-B");
        assert_eq!(engine.shim.mode.map(|(m, _)| m), Some(TapMode::Suppress));
        events.lock().unwrap().clear();

        clock.advance(MS);
        engine.shim.displays = vec![display("DISPLAY-1", 1920.0)];
        engine
            .shim
            .records
            .push_back(notice(0, Notice::DisplaysChanged));
        assert_eq!(engine.turn(), Turn::Idle);
        let seen = std::mem::take(&mut *events.lock().unwrap());
        let release = seen
            .iter()
            .position(|e| {
                matches!(e, EngineEvent::Output(Outgoing::Release { target, event })
                    if *target == mac_b && event.body == DeskBody::ReleaseAll)
            })
            .expect("Mac-B is told to release");
        let reported = seen
            .iter()
            .position(|e| matches!(e, EngineEvent::Panels(_)))
            .expect("the new panels are reported");
        assert!(release < reported, "{seen:?}");
        assert_eq!(engine.source.mode(), Mode::Disarmed);
        assert_eq!(
            engine.shim.mode.map(|(m, _)| m),
            Some(TapMode::Pass),
            "the cursor is home and input passes"
        );
        assert_eq!(
            engine.target.counters().releases[ReleaseTrigger::DisplaysChanged.index()],
            1
        );

        // Nothing routes on the old geometry.
        clock.advance(MS);
        let now = engine.now_ns();
        engine.shim.motion(99.0, 2.0, now);
        assert_eq!(engine.turn(), Turn::Idle);
        assert!(
            !events
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, EngineEvent::Output(Outgoing::Input { .. })))
        );
    }

    /// R143: a shim call that answers `MI_E_INTERNAL`, `MI_E_THREAD` or an
    /// unknown status stops the adapter even when the engine that made it
    /// only counts the error: in a job and in a turn.
    #[test]
    fn faults_in_calls_the_engines_only_count_stop_the_adapter() {
        for (error, failure) in [
            (ShimError::Internal, Some(AdapterFailure::Internal)),
            (ShimError::Thread, Some(AdapterFailure::Thread)),
            (ShimError::Unknown(-7), Some(AdapterFailure::Internal)),
            (ShimError::Locked, None),
        ] {
            // A job: arming publishes the mode, whose error the source
            // engine counts.
            let (mut engine, _, _) = harness(Fake {
                call_error: Some(error),
                ..Fake::default()
            });
            assert_eq!(engine.turn(), Turn::Idle);
            let (jobs, queue) = mpsc::sync_channel::<Job<Fake, TestClock>>(1);
            jobs.send(Box::new(|e| {
                e.source.arm(&mut e.shim, Epoch([9; 16]), &e.streams);
            }))
            .unwrap();
            let pass = engine.run_jobs(&queue, &AtomicBool::new(false));
            assert_eq!(engine.failure(), failure, "{error:?}");
            let expected = if failure.is_some() {
                Jobs::Stop
            } else {
                Jobs::Empty
            };
            assert_eq!(pass, expected, "{error:?}");

            // A turn: the crossing's mode change fails.
            let mac_a = DeviceId([0xA1; 32]);
            let (mut engine, _, clock) = harness(Fake::default());
            engine.streams = Streams::new(Topology::new(vec![
                desk_panel(mac_a, 0.0),
                desk_panel(DeviceId([0xB2; 32]), 100.0),
            ]));
            engine
                .source
                .arm(&mut engine.shim, Epoch([9; 16]), &engine.streams);
            let now = engine.now_ns();
            engine.shim.motion(50.0, 2.0, now);
            assert_eq!(engine.turn(), Turn::Idle);
            engine.shim.call_error = Some(error);
            clock.advance(MS);
            let now = engine.now_ns();
            engine.shim.motion(99.0, 2.0, now);
            let turn = failure.map_or(Turn::Idle, Turn::Failed);
            assert_eq!(engine.turn(), turn, "{error:?}");
        }
    }

    /// R102, R143: a permissions read that fails with an adapter failure
    /// fails readiness and starts no tap.
    #[test]
    fn prepare_fails_on_an_adapter_failure() {
        let (mut engine, _, _) = harness(Fake {
            permissions_error: Some(ShimError::Thread),
            ..Fake::default()
        });
        assert_eq!(engine.prepare(true).err(), Some(ShimError::Thread));
        assert_eq!(engine.failure(), Some(AdapterFailure::Thread));
        assert!(!engine.shim.tap);
    }

    /// R83: a pass runs at most `JOBS_PER_PASS` jobs and stops early
    /// once a heartbeat is due; a stop is seen before the next job.
    #[test]
    fn job_passes_are_bounded() {
        let (mut engine, _, clock) = harness(Fake::default());
        assert_eq!(engine.turn(), Turn::Idle);
        let ran = Arc::new(AtomicU64::new(0));
        let (jobs, queue) = mpsc::sync_channel::<Job<Fake, TestClock>>(JOB_CAPACITY);
        for _ in 0..JOBS_PER_PASS + 3 {
            let ran = Arc::clone(&ran);
            jobs.send(Box::new(move |_| {
                ran.fetch_add(1, Ordering::Relaxed);
            }))
            .unwrap();
        }
        let stop = AtomicBool::new(false);
        assert_eq!(engine.run_jobs(&queue, &stop), Jobs::More);
        assert_eq!(ran.load(Ordering::Relaxed), JOBS_PER_PASS as u64);
        assert_eq!(engine.run_jobs(&queue, &stop), Jobs::Empty);
        assert_eq!(ran.load(Ordering::Relaxed), JOBS_PER_PASS as u64 + 3);

        // A job that takes a heartbeat interval ends the pass.
        for _ in 0..2 {
            let clock = clock.clone();
            jobs.send(Box::new(move |_| clock.advance(HEARTBEAT_INTERVAL_NS)))
                .unwrap();
        }
        for _ in 0..2 {
            assert_eq!(engine.run_jobs(&queue, &stop), Jobs::More);
            assert_eq!(engine.turn(), Turn::Idle);
        }
        assert_eq!(engine.run_jobs(&queue, &stop), Jobs::Empty);

        // A stop runs no further job.
        let late = Arc::clone(&ran);
        jobs.send(Box::new(move |_| {
            late.fetch_add(1, Ordering::Relaxed);
        }))
        .unwrap();
        stop.store(true, Ordering::Release);
        assert_eq!(engine.run_jobs(&queue, &stop), Jobs::Stop);
        assert_eq!(ran.load(Ordering::Relaxed), JOBS_PER_PASS as u64 + 3);
    }

    /// R42, R83: the engine heartbeats right before the tap start, which
    /// may block for up to 2 s.
    #[test]
    fn prepare_heartbeats_before_starting_the_tap() {
        let (mut engine, _, _) = harness(Fake::default());
        engine.prepare(true).unwrap();
        assert_eq!(engine.shim.log, ["heartbeat", "tap_start"]);
    }

    /// R72, R73: the first read reports the panels; `DISPLAYS_CHANGED`
    /// re-reads at once and reports only a change.
    #[test]
    fn displays_changed_rereads_the_displays() {
        let (mut engine, events, _) = harness(Fake {
            displays: vec![display("DISPLAY-1", 1440.0)],
            ..Fake::default()
        });
        engine.start();
        assert_eq!(panels(&events).len(), 1);
        assert_eq!(panels(&events)[0].len(), 1);
        engine
            .shim
            .records
            .push_back(notice(0, Notice::DisplaysChanged));
        assert_eq!(engine.turn(), Turn::Idle);
        assert_eq!(engine.shim.display_reads, 2);
        assert_eq!(panels(&events).len(), 1, "an unchanged set is not news");
        engine.shim.displays = vec![display("DISPLAY-1", 1920.0)];
        engine
            .shim
            .records
            .push_back(notice(0, Notice::DisplaysChanged));
        assert_eq!(engine.turn(), Turn::Idle);
        let reported = panels(&events);
        assert_eq!(reported.len(), 2);
        assert_eq!(reported[1][0].local.width, 1920.0);
        assert!(
            !events
                .lock()
                .unwrap()
                .contains(&EngineEvent::Output(Outgoing::DisplaysChanged))
        );
    }

    /// R143: `TAP_THREAD_EXITED` reaches the desk as an escape and stops the
    /// adapter.
    #[test]
    fn tap_thread_exited_stops_the_adapter() {
        let mut shim = Fake::default();
        shim.records.push_back(notice(0, Notice::TapThreadExited));
        let (mut engine, events, _) = harness(shim);
        assert_eq!(engine.turn(), Turn::Failed(AdapterFailure::TapThreadExited));
        assert!(events.lock().unwrap().iter().any(|e| matches!(
            e,
            EngineEvent::Output(Outgoing::Escape(escape))
                if escape.kind == EscapeKind::TapThreadExited
        )));
    }

    /// R103, R104, R143: readiness measures capabilities from the started
    /// tap's mask; a Mac that only receives starts no tap.
    #[test]
    fn prepare_measures_capabilities_from_the_tap() {
        let (mut engine, _, _) = harness(Fake::default());
        let capabilities = engine.prepare(true).unwrap();
        assert!(engine.shim.tap);
        assert!(capabilities.capture_keyboard && capabilities.capture_pointer);
        assert!(capabilities.suppress && capabilities.inject);
        assert!(!capabilities.restart_required);
        let (mut engine, _, _) = harness(Fake::default());
        let capabilities = engine.prepare(false).unwrap();
        assert!(!engine.shim.tap);
        assert!(!capabilities.suppress && capabilities.inject);
    }

    // -- this Mac's capture (ADR 0429, S9 part 3) -----------------------------

    const MAC_A: DeviceId = DeviceId([0xA1; 32]);
    const MAC_B: DeviceId = DeviceId([0xB2; 32]);
    const MAC_C: DeviceId = DeviceId([0xC3; 32]);
    const RUN: Epoch = Epoch([9; 16]);
    const POINTER_TYPES: u64 = 1 << 5 | 1 << 6 | 1 << 7;

    /// `devices` side by side, each with one 100-point display.
    fn row(devices: &[DeviceId]) -> Topology {
        Topology::new(
            devices
                .iter()
                .enumerate()
                .map(|(i, device)| desk_panel(*device, i as f64 * 100.0))
                .collect(),
        )
    }

    fn available(devices: &[DeviceId]) -> Vec<Member> {
        devices
            .iter()
            .map(|device| Member {
                device: *device,
                state: MacState::Available,
                ready: true,
                connected: true,
                placement: false,
            })
            .collect()
    }

    /// Mac-A's engine thread, its capture armed over `devices` in a row,
    /// Mac-A first.
    fn armed(devices: &[DeviceId]) -> (Engine<Fake, TestClock>, Events, TestClock) {
        let (mut engine, events, clock) = harness(Fake {
            displays: vec![display("DISPLAY-0", 100.0)],
            ..Fake::default()
        });
        engine.start();
        engine.capture_arm(RUN, row(devices), &available(devices), true);
        assert_eq!(acks(&events), [CaptureAck::Armed { epoch: RUN }]);
        events.lock().unwrap().clear();
        (engine, events, clock)
    }

    /// Mac-A's own motion claims its stream, then crosses its right edge
    /// onto Mac-B.
    fn cross(engine: &mut Engine<Fake, TestClock>, clock: &TestClock) {
        for x in [50.0, 99.0] {
            clock.advance(MS);
            let now = engine.now_ns();
            engine.shim.motion(x, 2.0, now);
            assert_eq!(engine.turn(), Turn::Idle);
        }
        assert_eq!(engine.source.target(), Some(MAC_B), "Mac-A sends to Mac-B");
    }

    fn outputs(events: &Events) -> Vec<Outgoing> {
        events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                EngineEvent::Output(output) => Some(output.clone()),
                _ => None,
            })
            .collect()
    }

    fn acks(events: &Events) -> Vec<CaptureAck> {
        events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                EngineEvent::Capture(ack) => Some(*ack),
                _ => None,
            })
            .collect()
    }

    fn released(output: &Outgoing, device: DeviceId) -> bool {
        matches!(output, Outgoing::Release { target, event }
            if *target == device && event.body == DeskBody::ReleaseAll)
    }

    fn event(sequence: u64, t_ms: u64, body: DeskBody) -> DeskEvent {
        DeskEvent {
            epoch: RUN,
            generation: 1,
            sequence,
            t_source: SourceTime(t_ms * MS),
            body,
        }
    }

    fn input(target: DeviceId, event: DeskEvent) -> Outgoing {
        Outgoing::Input { target, event }
    }

    fn moved(x: f64, dx: f64) -> DeskBody {
        DeskBody::Motion {
            at: DeskPoint { x, y: 50.0 },
            delta: Delta { dx, dy: 0.0 },
        }
    }

    fn key(down: bool) -> DeskBody {
        DeskBody::Key {
            code: KeyCode::new(PAGE_KEYBOARD, 0x04),
            down,
            repeat: false,
            mods: Modifiers::EMPTY,
            locks: Locks::default(),
            kbd: KeyboardType {
                raw: 40,
                class: LayoutClass::Ansi,
            },
        }
    }

    /// R107: what Mac-A's stream routes home is injected on Mac-A through
    /// the target engine, on Mac-A's own stream, and never sent. The
    /// release on the control path releases what the stream holds.
    #[test]
    fn deliver_own_device_events_locally_r107() {
        let (mut engine, events, _) = armed(&[MAC_A, MAC_B]);
        let t0 = engine.now_ns() / MS;
        engine.out.extend([
            input(MAC_A, event(1, t0, moved(50.0, 1.0))),
            input(MAC_A, event(2, t0 + 1, key(true))),
        ]);
        engine.deliver();
        assert!(outputs(&events).is_empty(), "nothing is sent");
        assert!(engine.target.stream(&MAC_A).is_some());
        assert_eq!(engine.shim.posted, ["motion", "key down"]);

        engine.out.push(Outgoing::Release {
            target: MAC_A,
            event: event(3, t0 + 2, DeskBody::ReleaseAll),
        });
        engine.deliver();
        assert!(outputs(&events).is_empty(), "nothing is sent");
        assert_eq!(engine.shim.posted, ["motion", "key down", "release all"]);
    }

    /// R8 item 1, R96: Mac-A's own input takes Mac-A back from a seated
    /// visitor. The visitor's stream is closed at once, released with
    /// `TAKEN_BACK`, so nothing more of it is injected, and the desk layer
    /// hears `Ended`.
    #[test]
    fn deliver_ended_releases_visitor_taken_back() {
        let (mut engine, events, clock) = armed(&[MAC_A, MAC_B]);
        let now = engine.now_ns();
        engine
            .target
            .open_stream(&mut engine.shim, &MAC_B, RUN, 1, now)
            .unwrap();
        assert!(engine.seat(&MAC_B, DeskPoint { x: 50.0, y: 50.0 }));
        assert_eq!(engine.streams.target(&MAC_B), Some(MAC_A));

        clock.advance(MS);
        let now = engine.now_ns();
        engine.shim.motion(50.0, 2.0, now);
        assert_eq!(engine.turn(), Turn::Idle);
        assert!(outputs(&events).contains(&Outgoing::Ended {
            source: MAC_B,
            device: MAC_A
        }));
        assert!(engine.target.stream(&MAC_B).is_none(), "closed");
        assert_eq!(
            engine.target.counters().releases[ReleaseTrigger::TakenBack.index()],
            1
        );
        assert_eq!(engine.streams.target(&MAC_B), None);
        assert_eq!(engine.streams.target(&MAC_A), Some(MAC_A));
    }

    /// R30: motion for another Mac leaves at most once per 4 ms: the first
    /// at once, the next ones within the window merged (deltas summed, the
    /// latest position, time and stamps kept) once the window has passed.
    #[test]
    fn coalesces_motion_per_target_within_4ms_r30() {
        let (mut engine, events, clock) = armed(&[MAC_A, MAC_B]);
        let t0 = engine.now_ns() / MS;
        engine.out.extend([
            input(MAC_B, event(1, t0, moved(110.0, 1.0))),
            input(MAC_B, event(2, t0 + 1, moved(112.0, 2.0))),
            input(MAC_B, event(3, t0 + 2, moved(115.0, 3.0))),
        ]);
        engine.deliver();
        assert_eq!(
            outputs(&events),
            [input(MAC_B, event(1, t0, moved(110.0, 1.0)))]
        );
        events.lock().unwrap().clear();

        clock.advance(3 * MS);
        assert_eq!(engine.turn(), Turn::Idle);
        assert!(outputs(&events).is_empty(), "not within 4 ms");
        clock.advance(MS);
        assert_eq!(engine.turn(), Turn::Idle);
        assert_eq!(
            outputs(&events),
            [input(MAC_B, event(3, t0 + 2, moved(115.0, 5.0)))]
        );
    }

    /// R30: a `ReleaseAll` lets out what its target's coalescer holds
    /// first, and so does a stream that moves on to another Mac.
    #[test]
    fn flushes_coalesced_before_release_and_retarget() {
        let (mut engine, events, _) = armed(&[MAC_A, MAC_B, MAC_C]);
        let t0 = engine.now_ns() / MS;
        let release = event(3, t0 + 2, DeskBody::ReleaseAll);
        engine.out.extend([
            input(MAC_B, event(1, t0, moved(110.0, 1.0))),
            input(MAC_B, event(2, t0 + 1, moved(112.0, 2.0))),
            Outgoing::Release {
                target: MAC_B,
                event: release,
            },
        ]);
        engine.deliver();
        assert_eq!(
            outputs(&events),
            [
                input(MAC_B, event(1, t0, moved(110.0, 1.0))),
                input(MAC_B, event(2, t0 + 1, moved(112.0, 2.0))),
                Outgoing::Release {
                    target: MAC_B,
                    event: release
                },
            ]
        );
        events.lock().unwrap().clear();

        engine.out.extend([
            input(MAC_B, event(4, t0 + 3, moved(150.0, 1.0))),
            input(MAC_B, event(5, t0 + 4, moved(160.0, 1.0))),
            input(MAC_C, event(6, t0 + 5, moved(210.0, 1.0))),
        ]);
        engine.deliver();
        assert_eq!(
            outputs(&events),
            [
                input(MAC_B, event(4, t0 + 3, moved(150.0, 1.0))),
                input(MAC_B, event(5, t0 + 4, moved(160.0, 1.0))),
                input(MAC_C, event(6, t0 + 5, moved(210.0, 1.0))),
            ]
        );
    }

    /// R30, R83: the loop waits no longer than until the first coalesced
    /// event is due, and never longer than its idle wait.
    #[test]
    fn serve_parks_until_coalescer_deadline() {
        let (mut engine, events, clock) = armed(&[MAC_A, MAC_B]);
        assert_eq!(engine.idle_wait(), IDLE_WAIT);
        let t0 = engine.now_ns() / MS;
        engine.out.extend([
            input(MAC_B, event(1, t0, moved(110.0, 1.0))),
            input(MAC_B, event(2, t0 + 1, moved(112.0, 2.0))),
        ]);
        engine.deliver();
        assert_eq!(engine.idle_wait(), Duration::from_millis(4));
        clock.advance(3 * MS);
        assert_eq!(engine.idle_wait(), Duration::from_millis(1));
        clock.advance(2 * MS);
        assert_eq!(engine.idle_wait(), Duration::ZERO);
        events.lock().unwrap().clear();
        assert_eq!(engine.turn(), Turn::Idle);
        assert_eq!(outputs(&events).len(), 1, "the merged motion left");
        assert_eq!(engine.idle_wait(), IDLE_WAIT, "nothing waits");
    }

    /// R91–R93, R96: the source engine routes over the desk layer's view.
    /// The members make the offline Macs, pointer sources and cursor
    /// targets; a Mac that became a wall leaves the layout, which ends
    /// Mac-A's stream on it: Mac-B is told to release and the cursor comes
    /// home.
    #[test]
    fn set_view_applies_members_and_walls() {
        let (mut engine, events, clock) = armed(&[MAC_A, MAC_B, MAC_C]);
        cross(&mut engine, &clock);
        events.lock().unwrap().clear();

        let mut members = available(&[MAC_A, MAC_C]);
        members[1].state = MacState::PointerOnly;
        members[1].placement = true;
        let walled = Topology::new(vec![desk_panel(MAC_A, 0.0), desk_panel(MAC_C, 200.0)]);
        engine.set_view(walled.clone(), &members);
        engine.deliver();
        assert_eq!(engine.streams.topology(), &walled);
        assert_eq!(engine.streams.offline, [MAC_C].into());
        assert_eq!(engine.streams.pointer_sources, [MAC_C].into());
        assert_eq!(engine.streams.cursor_targets, [MAC_C].into());
        assert!(
            outputs(&events).iter().any(|o| released(o, MAC_B)),
            "{:?}",
            outputs(&events)
        );
        assert_eq!(engine.source.target(), None);
        assert_eq!(engine.shim.mode.map(|(m, _)| m), Some(TapMode::Pass));
    }

    /// A recall brings Mac-A's stream home only from the Mac it is still
    /// on: a recall never undoes a later crossing.
    #[test]
    fn recall_only_if_still_on_that_target() {
        let (mut engine, events, clock) = armed(&[MAC_A, MAC_B, MAC_C]);
        cross(&mut engine, &clock);
        events.lock().unwrap().clear();
        engine.recall(&MAC_C, ReleaseTrigger::PeerLost);
        engine.deliver();
        assert_eq!(engine.source.target(), Some(MAC_B));
        assert!(outputs(&events).is_empty());

        engine.recall(&MAC_B, ReleaseTrigger::PeerLost);
        engine.deliver();
        assert_ne!(engine.source.target(), Some(MAC_B));
        assert!(outputs(&events).iter().any(|o| released(o, MAC_B)));
        assert_eq!(engine.shim.mode.map(|(m, _)| m), Some(TapMode::Pass));
    }

    /// R149: a visitor whose stream opens here is seated in Mac-A's
    /// arbitration, at once while armed and at the next arm otherwise, and
    /// leaves it when its stream closes. Mac-A's own input on Mac-A refuses
    /// the seat until it has been idle 1.5 s with nothing held; then the
    /// seat ends Mac-A's own stream there.
    #[test]
    fn open_stream_seats_visitor_and_close_unseats() {
        let at = DeskPoint { x: 50.0, y: 50.0 };
        let (mut engine, _, clock) = harness(Fake {
            displays: vec![display("DISPLAY-0", 100.0)],
            ..Fake::default()
        });
        engine.start();
        assert!(engine.seat(&MAC_B, at), "nothing is refused while disarmed");
        assert_eq!(engine.streams.target(&MAC_B), None);
        let devices = [MAC_A, MAC_B, MAC_C];
        engine.capture_arm(RUN, row(&devices), &available(&devices), true);
        assert_eq!(engine.streams.target(&MAC_B), Some(MAC_A), "seated");
        engine.unseat(&MAC_B);
        assert_eq!(engine.streams.target(&MAC_B), None);

        clock.advance(MS);
        let now = engine.now_ns();
        engine.shim.motion(50.0, 2.0, now);
        assert_eq!(engine.turn(), Turn::Idle);
        assert_eq!(engine.streams.target(&MAC_A), Some(MAC_A));
        assert!(!engine.seat(&MAC_C, at), "Mac-A's own input is here");
        assert_eq!(engine.streams.target(&MAC_C), None);

        clock.advance(1_600 * MS);
        assert!(engine.seat(&MAC_C, at));
        assert_eq!(engine.streams.target(&MAC_C), Some(MAC_A));
        assert_eq!(engine.streams.target(&MAC_A), None);
        engine.unseat_all();
        assert_eq!(engine.streams.target(&MAC_C), None);
    }

    /// R103, R105, R87: capture arms only when the tap captures the
    /// pointer; a tap that cannot is stopped again, and unreadable
    /// permissions measure nothing. Three interruptions within 60 s stop
    /// sharing unless the owner started it again in between (`fresh`).
    #[test]
    fn capture_arm_only_when_can_send_and_clears_interruptions_when_fresh() {
        let devices = [MAC_A, MAC_B];
        let (mut engine, events, _) = harness(Fake {
            tap_missing: POINTER_TYPES,
            ..Fake::default()
        });
        engine.capture_arm(RUN, row(&devices), &available(&devices), true);
        let acks_seen = acks(&events);
        assert!(
            matches!(acks_seen[..], [CaptureAck::NotArmed { caps: Some(caps) }]
                if !caps.can_send() && caps.capture_keyboard),
            "{acks_seen:?}"
        );
        assert!(!engine.shim.tap, "the tap is stopped again");
        assert_eq!(engine.shim.log, ["heartbeat", "tap_start", "tap_stop"]);
        assert_eq!(engine.source.mode(), Mode::Disarmed);

        let (mut engine, events, _) = harness(Fake {
            permissions_error: Some(ShimError::Denied),
            ..Fake::default()
        });
        engine.capture_arm(RUN, row(&devices), &available(&devices), true);
        assert_eq!(acks(&events), [CaptureAck::NotArmed { caps: None }]);
        assert!(!engine.shim.tap);

        for fresh in [false, true] {
            let (mut engine, events, clock) = armed(&devices);
            let mut resumes = Vec::new();
            for n in 0..3 {
                if n > 0 {
                    engine.capture_arm(RUN, row(&devices), &available(&devices), fresh && n == 2);
                }
                clock.advance(MS);
                engine.shim.notice(Notice::WatchdogExpired);
                assert_eq!(engine.turn(), Turn::Idle);
                assert_eq!(engine.source.mode(), Mode::Disarmed);
                resumes.extend(outputs(&events).iter().filter_map(|o| match o {
                    Outgoing::Escape(escape) => Some(escape.resumes),
                    _ => None,
                }));
                events.lock().unwrap().clear();
            }
            assert_eq!(resumes, [true, true, fresh], "fresh {fresh}");
        }
    }

    /// The disarm releases Mac-A's stream on its target before it answers;
    /// the tap keeps running while sharing is still wanted, so the next arm
    /// does not start it again, and stops when asked.
    #[test]
    fn capture_disarm_stops_tap_when_asked() {
        let devices = [MAC_A, MAC_B];
        let (mut engine, events, clock) = armed(&devices);
        assert!(engine.shim.tap);
        cross(&mut engine, &clock);
        events.lock().unwrap().clear();

        engine.capture_disarm(ReleaseTrigger::DisplaysChanged, false);
        let seen = events.lock().unwrap().clone();
        let release = seen
            .iter()
            .position(|e| matches!(e, EngineEvent::Output(o) if released(o, MAC_B)))
            .expect("Mac-B is told to release");
        let ack = seen
            .iter()
            .position(|e| *e == EngineEvent::Capture(CaptureAck::Disarmed))
            .expect("the disarm is answered");
        assert!(release < ack, "{seen:?}");
        assert!(engine.shim.tap, "the tap keeps running");
        assert_eq!(engine.source.mode(), Mode::Disarmed);

        engine.capture_arm(RUN, row(&devices), &available(&devices), false);
        let starts = engine
            .shim
            .log
            .iter()
            .filter(|l| **l == "tap_start")
            .count();
        assert_eq!(starts, 1, "not started twice");
        engine.capture_disarm(ReleaseTrigger::DeskStopped, true);
        assert!(!engine.shim.tap);
        assert_eq!(engine.shim.log.last(), Some(&"tap_stop"));
        assert_eq!(acks(&events).last(), Some(&CaptureAck::Disarmed));
    }

    /// R8 item 1, R151: Mac-A's own use at home is the age of its stream's
    /// last routed input while that stream is on Mac-A, and whether a key or
    /// button is physically down; nothing while its stream is elsewhere.
    #[test]
    fn local_use_from_last_input_and_physical_held() {
        let (mut engine, events, clock) = armed(&[MAC_A, MAC_B]);
        let sampled = |engine: &mut Engine<Fake, TestClock>| {
            engine.local_use();
            events
                .lock()
                .unwrap()
                .iter()
                .rev()
                .find_map(|e| match e {
                    EngineEvent::LocalUse { age_ns, holds } => Some((*age_ns, *holds)),
                    _ => None,
                })
                .expect("a sample")
        };
        assert_eq!(sampled(&mut engine), (None, false));

        clock.advance(MS);
        let now = engine.now_ns();
        engine.shim.motion(50.0, 2.0, now);
        assert_eq!(engine.turn(), Turn::Idle);
        clock.advance(300 * MS);
        assert_eq!(sampled(&mut engine), (Some(300 * MS), false));

        let now = engine.now_ns();
        engine.shim.button(50.0, true, now);
        assert_eq!(engine.turn(), Turn::Idle);
        assert_eq!(sampled(&mut engine), (Some(0), true));
        let now = engine.now_ns();
        engine.shim.button(50.0, false, now);
        assert_eq!(engine.turn(), Turn::Idle);
        assert_eq!(sampled(&mut engine), (Some(0), false));

        cross(&mut engine, &clock);
        assert_eq!(sampled(&mut engine), (None, false), "Mac-A sends");
    }

    /// R13: the engine clock is the shim's clock and moves forward.
    #[test]
    fn uptime_clock_moves_forward() {
        let a = uptime_ns();
        let b = UptimeClock.now_ns();
        assert!(a > 0 && b >= a);
        assert!(macos_major() >= 14, "the shim's minimum is macOS 14");
    }
}
