//! The user's own input, counted: HID event counters that AX writes do not
//! advance, so a change between snapshot and write means a person touched
//! the machine and the write must not go ahead.
//!
//! Native writes to one app count only input that could reach it (ADR 0006):
//! this adapter reads which app has keyboard focus and whose window is under
//! the pointer, and `muster_agent::local_input` decides. Locked Use keeps the
//! Mac-wide counters.

use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use core_foundation::array::CFArray;
use core_foundation::base::{CFType, TCFType};
use core_foundation_sys::base::{CFRelease, CFTypeRef};
use core_foundation_sys::dictionary::{CFDictionaryGetValue, CFDictionaryRef};
use core_foundation_sys::number::{CFNumberGetValue, CFNumberRef};
use core_foundation_sys::string::CFStringRef;
use muster_agent::local_input::{self, Owner, Sample};

use super::ax::Element;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CGPoint {
    x: f64,
    y: f64,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CGRect {
    origin: CGPoint,
    size: CGPoint,
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceSecondsSinceLastEventType(state_id: i32, event_type: u32) -> f64;
    fn CGEventSourceCounterForEventType(state_id: i32, event_type: u32) -> u32;
    fn CGEventSourceFlagsState(state_id: i32) -> u64;
    fn CGEventCreate(source: CFTypeRef) -> CFTypeRef;
    fn CGEventGetLocation(event: CFTypeRef) -> CGPoint;
    fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> CFTypeRef;
    fn CGRectMakeWithDictionaryRepresentation(dict: CFDictionaryRef, rect: *mut CGRect) -> bool;
    static kCGWindowOwnerPID: CFStringRef;
    static kCGWindowBounds: CFStringRef;
    static kCGWindowAlpha: CFStringRef;
    static kCGWindowLayer: CFStringRef;
    static kCGWindowIsOnscreen: CFStringRef;
}

const COMBINED_SESSION_STATE: i32 = 0;
const HID_SYSTEM_STATE: i32 = 1;
/// Mouse movement, drags, buttons, keys, modifiers and scroll, including
/// release events. AX calls do not advance these HID-source counters.
const TYPES: [u32; 13] = [1, 2, 3, 4, 5, 6, 7, 10, 11, 12, 22, 25, 26];
/// Key down/up and modifier changes: they reach the app with keyboard focus.
const KEY_TYPES: [u32; 3] = [10, 11, 12];
/// Pointer movement, buttons, drags and scroll: they reach the window under
/// the pointer.
const POINTER_TYPES: [u32; 11] = [1, 2, 3, 4, 5, 6, 7, 22, 25, 26, 27];
/// Shift, Control, Option, Command and Fn.
const MODIFIERS: u64 = 0x0002_0000 | 0x0004_0000 | 0x0008_0000 | 0x0010_0000 | 0x0080_0000;
/// `kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements`.
const ON_SCREEN_WINDOWS: u32 = 1 | 16;
/// `kCGWindowListOptionAll | kCGWindowListExcludeDesktopElements`.
const ALL_WINDOWS: u32 = 16;
/// Smaller windows are helpers, not windows a person could look at.
const MIN_WINDOW_SIDE: f64 = 100.0;
/// `kAXErrorNoValue`: no application has keyboard focus.
const NO_VALUE: i32 = -25212;

fn count(types: &[u32]) -> u64 {
    types
        .iter()
        // SAFETY: plain C call with constant arguments.
        .map(|t| unsafe { CGEventSourceCounterForEventType(HID_SYSTEM_STATE, *t) } as u64)
        .sum()
}

/// The longest idle time [`user_input_idle`] reports; a longer one reads as
/// this. A consumer that compares it with a clock must read this value as
/// "at least this long", not as a time (ADR 0017).
pub const USER_INPUT_IDLE_CAP: Duration = Duration::from_secs(86_400);

fn idle_of(types: &[u32]) -> Duration {
    let seconds = types
        .iter()
        .map(|t| {
            // SAFETY: CoreGraphics scalar query with constant HID state/event types.
            unsafe { CGEventSourceSecondsSinceLastEventType(HID_SYSTEM_STATE, *t) }
        })
        .fold(f64::MAX, f64::min);
    if seconds.is_finite() && seconds >= 0.0 {
        Duration::from_secs_f64(seconds.min(USER_INPUT_IDLE_CAP.as_secs_f64()))
    } else {
        Duration::ZERO
    }
}

/// Separate unbuttoned motion (kCGEventMouseMoved) from deliberate input.
/// Keep the normal generation, Locked Use and creation counters unchanged.
pub(super) fn focus_input() -> muster_agent::control_guard::FocusInput {
    const MOVED: u32 = 5;
    muster_agent::control_guard::FocusInput {
        movement: count(&[MOVED]),
        actions: count(&KEY_TYPES)
            + POINTER_TYPES
                .iter()
                .filter(|&&t| t != MOVED)
                .map(|t| count(std::slice::from_ref(t)))
                .sum::<u64>(),
    }
}

/// Every local input on this Mac, whatever it reaches.
pub fn user_input_generation() -> u64 {
    count(&TYPES)
}

/// Native observation only; admission duration is chosen by Shared Rust.
pub fn user_input_idle() -> Duration {
    idle_of(&TYPES)
}

/// The application with keyboard focus.
fn focus() -> Owner {
    match Element::system_wide().element_result("AXFocusedApplication") {
        Ok(app) => app.pid().map_or(Owner::Unknown, Owner::Process),
        Err(NO_VALUE) => Owner::Nobody,
        Err(_) => Owner::Unknown,
    }
}

fn pointer_position() -> Option<CGPoint> {
    // SAFETY: a NULL source is allowed; the +1 event is released below.
    let event = unsafe { CGEventCreate(std::ptr::null()) };
    if event.is_null() {
        return None;
    }
    // SAFETY: a valid event, released once after reading its location.
    let point = unsafe { CGEventGetLocation(event) };
    unsafe { CFRelease(event) };
    Some(point)
}

/// The owner of the frontmost visible window under the pointer. Window
/// owners and bounds need no Screen Recording permission.
fn under_pointer() -> Owner {
    let Some(point) = pointer_position() else {
        return Owner::Unknown;
    };
    // SAFETY: returns a +1 array (front to back) or NULL.
    let raw = unsafe { CGWindowListCopyWindowInfo(ON_SCREEN_WINDOWS, 0) };
    if raw.is_null() {
        return Owner::Unknown;
    }
    // SAFETY: a valid +1 CFArray, released when dropped.
    let windows: CFArray<CFType> = unsafe { CFArray::wrap_under_create_rule(raw as _) };
    for window in windows.iter() {
        let info = window.as_CFTypeRef() as CFDictionaryRef;
        // SAFETY: CoreGraphics' constant keys; values are owned by `info`.
        let (bounds, alpha, owner) = unsafe {
            (
                CFDictionaryGetValue(info, kCGWindowBounds as _),
                CFDictionaryGetValue(info, kCGWindowAlpha as _),
                CFDictionaryGetValue(info, kCGWindowOwnerPID as _),
            )
        };
        let mut rect = CGRect::default();
        // SAFETY: `bounds` is the window's bounds dictionary, checked non-null.
        if bounds.is_null()
            || !unsafe { CGRectMakeWithDictionaryRepresentation(bounds as _, &mut rect) }
        {
            continue;
        }
        let inside = point.x >= rect.origin.x
            && point.y >= rect.origin.y
            && point.x < rect.origin.x + rect.size.x
            && point.y < rect.origin.y + rect.size.y;
        let mut opacity = 1.0f64;
        if !alpha.is_null() {
            // SAFETY: kCFNumberFloat64Type into an f64.
            unsafe { CFNumberGetValue(alpha as CFNumberRef, 6, (&mut opacity as *mut f64).cast()) };
        }
        if !inside || opacity <= 0.0 {
            continue;
        }
        let mut pid = 0i32;
        // SAFETY: kCFNumberSInt32Type into an i32.
        let read = !owner.is_null()
            && unsafe { CFNumberGetValue(owner as CFNumberRef, 3, (&mut pid as *mut i32).cast()) };
        return if read && pid > 0 {
            Owner::Process(pid as u32)
        } else {
            Owner::Unknown
        };
    }
    Owner::Nobody
}

/// How many ordinary (layer 0), visible-sized windows of `pid` the window
/// server shows on screen now, and how many it holds off screen: on
/// another Space, in full screen elsewhere, minimized or ordered out.
/// Counts only; reading owners, layers and bounds needs no Screen
/// Recording permission and no title is read (ADR 0006). `None` when the
/// window server gave no list.
pub(super) fn window_server_windows(pid: u32) -> Option<(usize, usize)> {
    // SAFETY: returns a +1 array or NULL.
    let raw = unsafe { CGWindowListCopyWindowInfo(ALL_WINDOWS, 0) };
    if raw.is_null() {
        return None;
    }
    // SAFETY: a valid +1 CFArray, released when dropped.
    let windows: CFArray<CFType> = unsafe { CFArray::wrap_under_create_rule(raw as _) };
    let number = |value: CFTypeRef, kind: u32, out: *mut std::ffi::c_void| {
        // SAFETY: a CFNumber from the window's dictionary, read into a
        // buffer of the requested type.
        !value.is_null() && unsafe { CFNumberGetValue(value as CFNumberRef, kind, out) }
    };
    let (mut on, mut off) = (0, 0);
    for window in windows.iter() {
        let info = window.as_CFTypeRef() as CFDictionaryRef;
        // SAFETY: CoreGraphics' constant keys; values are owned by `info`.
        let (owner, layer, bounds, alpha, onscreen) = unsafe {
            (
                CFDictionaryGetValue(info, kCGWindowOwnerPID as _),
                CFDictionaryGetValue(info, kCGWindowLayer as _),
                CFDictionaryGetValue(info, kCGWindowBounds as _),
                CFDictionaryGetValue(info, kCGWindowAlpha as _),
                CFDictionaryGetValue(info, kCGWindowIsOnscreen as _),
            )
        };
        let (mut owner_pid, mut window_layer) = (0i32, -1i32);
        if !number(owner, 3, (&mut owner_pid as *mut i32).cast())
            || owner_pid as u32 != pid
            || !number(layer, 3, (&mut window_layer as *mut i32).cast())
            || window_layer != 0
        {
            continue;
        }
        let mut opacity = 1.0f64;
        number(alpha, 6, (&mut opacity as *mut f64).cast());
        let mut rect = CGRect::default();
        // SAFETY: `bounds` is the window's bounds dictionary, checked non-null.
        let sized = !bounds.is_null()
            && unsafe { CGRectMakeWithDictionaryRepresentation(bounds as _, &mut rect) }
            && rect.size.x >= MIN_WINDOW_SIDE
            && rect.size.y >= MIN_WINDOW_SIDE;
        if !sized || opacity <= 0.0 {
            continue;
        }
        // The key is left out for a window that is not on screen.
        let shown = !onscreen.is_null()
            && onscreen == core_foundation::boolean::CFBoolean::true_value().as_CFTypeRef();
        if shown {
            on += 1;
        } else {
            off += 1;
        }
    }
    Some((on, off))
}

fn sample() -> Sample {
    Sample {
        at: Instant::now(),
        keys: count(&KEY_TYPES),
        pointer: count(&POINTER_TYPES),
        focus: focus(),
        under_pointer: under_pointer(),
    }
}

/// Samples reach Shared Rust in the order they were taken.
static SAMPLING: Mutex<()> = Mutex::new(());
static SAMPLER: OnceLock<Option<std::thread::Thread>> = OnceLock::new();

fn take_sample(record: impl FnOnce(Sample) -> u64) -> u64 {
    let _order = SAMPLING.lock().unwrap_or_else(PoisonError::into_inner);
    record(sample())
}

/// Between queries, a person could switch to the app, type and switch back.
/// While any app is watched, sample often enough that the gap rule never
/// has to stand in for a sample.
fn wake_sampler() {
    let sampler = SAMPLER.get_or_init(|| {
        std::thread::Builder::new()
            .name("muster-input".into())
            .spawn(|| {
                loop {
                    if local_input::watching(Instant::now()) {
                        take_sample(|sample| {
                            local_input::record(sample);
                            0
                        });
                        std::thread::sleep(local_input::SAMPLE_EVERY);
                    } else {
                        std::thread::park_timeout(Duration::from_secs(60));
                    }
                }
            })
            .inspect_err(|error| log::warn!("local input sampler not started: {error}"))
            .ok()
            .map(|handle| handle.thread().clone())
    });
    if let Some(sampler) = sampler {
        sampler.unpark();
    }
}

/// A generation of the input that could reach the app `pid`; it changes only
/// when such input happened. Compare it like [`user_input_generation`].
pub fn target_input_generation(pid: u32) -> u64 {
    let generation = take_sample(|sample| local_input::generation(pid, sample));
    wake_sampler();
    generation
}

/// Keep sampling for `pid` until `until`, so a generation of it read now
/// still compares input by input that long after (ADR 0024): past
/// [`local_input::WATCH`] the gap rule would count input anywhere.
pub fn keep_target_watched(pid: u32, until: Instant) {
    local_input::keep_until(pid, until);
    wake_sampler();
}

/// [`target_input_generation`] for the app that owns `element`; every local
/// input counts when its owner is unknown.
pub fn element_input_generation(element: &Element) -> u64 {
    element
        .pid()
        .map_or_else(user_input_generation, target_input_generation)
}

/// How long input that could reach any of `pids` has been quiet.
pub fn target_input_idle(pids: &[u32]) -> Duration {
    local_input::idle(
        pids,
        focus(),
        under_pointer(),
        idle_of(&KEY_TYPES),
        idle_of(&POINTER_TYPES),
    )
}

pub(super) fn focused_window(covered_project: Option<u32>) -> Option<Element> {
    match Element::system_wide().element_result("AXFocusedApplication") {
        Ok(app) => app.element("AXFocusedWindow"),
        // kAXErrorCannotComplete or kAXErrorNoValue under the display cover.
        Err(-25204 | -25212) => {
            let pid = covered_project?;
            let app = Element::application(pid);
            let windows = Element::elements_of(&app.attribute("AXWindows")?);
            let focused = app.element("AXFocusedWindow")?;
            muster_agent::native_runtime::covered_project_window(
                pid,
                super::events::foreground_owner(),
                app.bool("AXFrontmost") == Some(true),
                &windows,
                app.element("AXMainWindow").as_ref(),
                Some(&focused),
            )
            .then_some(focused)
        }
        Err(_) => None,
    }
}

fn window_sample(window: &Element) -> local_input::WindowSample {
    let hit = pointer_position().and_then(|p| Element::system_wide().element_at(p.x, p.y));
    let hit_window = hit.and_then(|e| {
        if e.role() == "AXWindow" {
            Some(e)
        } else {
            e.element("AXWindow")
        }
    });
    local_input::WindowSample {
        at: Instant::now(),
        keys: count(&KEY_TYPES),
        pointer: count(&POINTER_TYPES),
        pointer_elsewhere: hit_window.is_some_and(|w| &w != window),
    }
}

/// Bound to the actual focus window across observations and AX writes.
pub struct QuietWindow {
    covered_project: Option<u32>,
    window: Element,
    clock: Mutex<local_input::WindowQuiet>,
}

impl QuietWindow {
    fn observe(&self) -> Result<bool, muster_agent::Error> {
        if focused_window(self.covered_project).as_ref() != Some(&self.window) {
            return Err(muster_agent::Error::Conflict(
                "The foreground window changed".into(),
            ));
        }
        Ok(self
            .clock
            .lock()
            .unwrap()
            .observe(window_sample(&self.window)))
    }

    pub fn check(&self) -> Result<(), muster_agent::Error> {
        if self.observe()? {
            Ok(())
        } else {
            Err(muster_agent::Error::Conflict(
                "Physical input reached the foreground window".into(),
            ))
        }
    }

    pub fn window(&self) -> &Element {
        &self.window
    }
}

pub async fn quiet_foreground(expected_pid: u32) -> Result<QuietWindow, muster_agent::Error> {
    quiet_window(expected_pid, None).await
}

pub(super) async fn quiet_covered_project(pid: u32) -> Result<QuietWindow, muster_agent::Error> {
    quiet_window(pid, Some(pid)).await
}

/// Reprove a quiet automatic handoff without waiting inside a provider queue.
pub(super) fn quiet_foreground_now(pid: u32) -> Result<QuietWindow, muster_agent::Error> {
    let watch = window_watch(pid, None)?;
    watch.check()?;
    Ok(watch)
}

fn window_watch(
    expected_pid: u32,
    covered_project: Option<u32>,
) -> Result<QuietWindow, muster_agent::Error> {
    let window = focused_window(covered_project)
        .filter(|w| w.pid() == Some(expected_pid))
        .ok_or_else(|| {
            muster_agent::Error::Conflict("The foreground window is unavailable".into())
        })?;
    let first = window_sample(&window);
    let idle = idle_of(&KEY_TYPES).min(idle_of(&POINTER_TYPES));
    let watch = QuietWindow {
        covered_project,
        window,
        clock: Mutex::new(local_input::WindowQuiet::new(first, idle)),
    };
    Ok(watch)
}
async fn quiet_window(
    expected_pid: u32,
    covered_project: Option<u32>,
) -> Result<QuietWindow, muster_agent::Error> {
    let watch = window_watch(expected_pid, covered_project)?;
    let deadline =
        muster_agent::control_guard::execution_started() + muster_agent::idle_compact::QUIET_WAIT;
    loop {
        muster_agent::control_guard::check()?;
        if watch.observe()? {
            return Ok(watch);
        }
        if Instant::now() >= deadline {
            return Err(muster_agent::Error::Conflict(
                "Waiting for a quiet foreground window".into(),
            ));
        }
        tokio::time::sleep(local_input::SAMPLE_EVERY).await;
    }
}

/// Whether a modifier key is held now, by a person or by software. An
/// application-directed key posted meanwhile could pick it up.
pub fn modifiers_held() -> bool {
    // SAFETY: CoreGraphics scalar query with a constant state.
    unsafe { CGEventSourceFlagsState(COMBINED_SESSION_STATE) & MODIFIERS != 0 }
}
