//! The fake input adapter (ADR 0428): a [`Shim`] with no OS behind it, which
//! the desk engine drives as it drives the macOS adapter (ADR 0429).
//!
//! It builds on every target. It records what the target engine posts, so
//! tests can see a visitor's input arrive, and reports the displays it was
//! given, which a test can change as a hotplug would. A *ready* adapter
//! (tests only) lets the desk run; a *down* one answers
//! `Status{UNAVAILABLE, [ADAPTER_DOWN]}` and every `Enter` is refused. Only
//! a macOS daemon started with the input adapter, or a test with a ready
//! fake adapter, advertises `desk.v1`. On macOS, tests can also run the
//! fake adapter on an engine thread of the macOS adapter's kind
//! ([`super::mac`]), so the wiring is tested without a tap, an injected
//! event or a permission. There its "tap" delivers what a test pushes as
//! this Mac's own keyboard and mouse ([`FakeHardware`]), so this Mac's
//! capture runs through its engine thread too (S9 part 3).
//!
//! [`FakePasteboard`] stands in for the pasteboard helper the same way
//! (ADR 0431): a board in memory, watched by the real watcher.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use muster_desk::clipboard::{self, Board, Clip, Item, Watcher};
use muster_desk::doc::InventoryPanel;
use muster_desk::event::{Button, Delta, LocalPoint};
use muster_desk::geometry::Rect;
use muster_desk::policy::{AdapterFailure, InputCapabilities, ReadinessState};
use muster_desk::shim::{
    Access, ConsoleSample, HeldState, InjectedState, InputPermissions, PermissionRequest, Posted,
    RepairKind, ScrollPost, Shim, ShimDisplay, ShimResult, ShimStatusReport, TapLocation, TapMode,
    TapOption,
};
use muster_desk::validate::{Disposition, Origin, RecordKind, ShimRecord};
use tokio::sync::mpsc;

use super::clip::{Launcher, Notice, Pasteboard, Started};

/// The pointer event types (mouse moved and dragged): a tap whose mask
/// lacks them cannot send this Mac's pointer (R44, R105).
const POINTER_TYPES: u64 = 1 << 5 | 1 << 6 | 1 << 7;

/// One event of this Mac's own hardware for [`FakeHardware`].
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hardware {
    Motion { x: f64, y: f64, dx: f64, dy: f64 },
    Button { x: f64, y: f64, down: bool },
}

/// This Mac's own keyboard and mouse as the fake adapter's tap sees them,
/// for tests on an engine thread. What a test pushes is drained while the
/// tap runs, as hardware events numbered and stamped as the shim would
/// (R50, R54), passed or suppressed as the published mode says. Clones,
/// and the adapter's siblings, share it.
#[derive(Clone, Debug, Default)]
pub struct FakeHardware(Arc<Mutex<VecDeque<Hardware>>>);

impl FakeHardware {
    /// The pointer moved by (`dx`, `dy`) to (`x`, `y`) in this Mac's local
    /// coordinates.
    pub fn motion(&self, x: f64, y: f64, dx: f64, dy: f64) {
        self.push(Hardware::Motion { x, y, dx, dy });
    }

    /// The left button went down or up at (`x`, `y`).
    pub fn button(&self, x: f64, y: f64, down: bool) {
        self.push(Hardware::Button { x, y, down });
    }

    fn push(&self, event: Hardware) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(event);
    }

    fn pop(&self) -> Option<Hardware> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_front()
    }
}

/// When a drained hardware event was captured: the engine thread's clock.
fn capture_time() -> u64 {
    #[cfg(target_os = "macos")]
    {
        muster_platform::macos::desk_input::uptime_ns()
    }
    #[cfg(not(target_os = "macos"))]
    {
        0
    }
}

/// One display the fake adapter reports, in this Mac's local coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct FakeDisplay {
    pub uuid: String,
    pub name: String,
    pub bounds: Rect,
    pub built_in: bool,
}

impl FakeDisplay {
    pub fn new(uuid: &str, width: f64, height: f64) -> FakeDisplay {
        FakeDisplay {
            uuid: uuid.into(),
            name: String::new(),
            bounds: Rect::new(0.0, 0.0, width, height),
            built_in: false,
        }
    }
}

/// What the target engine asked the adapter to post, in local coordinates.
#[derive(Clone, Debug, PartialEq)]
pub enum Injected {
    Motion {
        x: f64,
        y: f64,
    },
    Button {
        number: u8,
        down: bool,
    },
    Scroll {
        x: f64,
        y: f64,
    },
    Key {
        vk: u16,
        down: bool,
    },
    /// `release_all`: everything injected went up.
    ReleaseAll,
    /// Locked Use's inhibit was set or cleared (R64, R94).
    Inhibit(bool),
    /// A pointer-only visitor placed the cursor.
    Warp {
        x: f64,
        y: f64,
    },
    RepairUp {
        code: u16,
    },
    CapsLock(bool),
}

/// The fake adapter. Clones share the record of injections.
pub struct FakeAdapter {
    ready: bool,
    /// It measures a filtering tap that captures the pointer: this Mac can
    /// send, not only receive (R103, R105).
    send: bool,
    /// Shared with the desk engine, which changes them as a hotplug would
    /// while the adapter runs on an engine thread.
    displays: Arc<Mutex<Vec<FakeDisplay>>>,
    log: Arc<Mutex<Vec<Injected>>>,
    keys: u128,
    /// Keys the system reports down though nobody presses them: what a
    /// crashed daemon left (R144).
    stuck: u128,
    /// Locked Use's inhibit (R64): every post and warp is refused.
    inhibited: bool,
    /// A failure the next engine-thread check reports once (R143); shared
    /// with siblings.
    fault: Arc<Mutex<Option<AdapterFailure>>>,
    /// `tap_start` (true) and `tap_stop` (false) calls, shared with
    /// siblings; the tap retry's tests read them (R87).
    taps: Arc<Mutex<Vec<bool>>>,
    /// `tap_start` fails, as a tap macOS keeps disabled does.
    refuse_taps: bool,
    /// `permissions` cannot be read: readiness never comes (R143).
    refuse_permissions: bool,
    /// What `permissions` reads instead of every grant (or every denial).
    permissions: Option<InputPermissions>,
    /// This Mac's own keyboard and mouse, shared with siblings.
    hardware: FakeHardware,
    /// The tap runs: between a `tap_start` that succeeded and `tap_stop`.
    tap: bool,
    /// The last record number handed out (R54).
    seq: u64,
    /// The tap's heartbeat tick, which advances at every status read while
    /// the tap runs (R81).
    tick: u64,
    cursor: LocalPoint,
    buttons: u32,
    caps: bool,
    mode: TapMode,
    mode_generation: u64,
}

impl FakeAdapter {
    /// A ready adapter, for tests: the desk runs and accepts visitors.
    pub fn ready(displays: Vec<FakeDisplay>) -> FakeAdapter {
        FakeAdapter::new(true, displays)
    }

    /// An adapter that is down: unavailable, every `Enter` refused.
    pub fn down(displays: Vec<FakeDisplay>) -> FakeAdapter {
        FakeAdapter::new(false, displays)
    }

    fn new(ready: bool, displays: Vec<FakeDisplay>) -> FakeAdapter {
        FakeAdapter {
            ready,
            send: true,
            displays: Arc::new(Mutex::new(displays)),
            log: Arc::default(),
            keys: 0,
            stuck: 0,
            inhibited: false,
            fault: Arc::default(),
            taps: Arc::default(),
            refuse_taps: false,
            refuse_permissions: false,
            permissions: None,
            hardware: FakeHardware::default(),
            tap: false,
            seq: 0,
            tick: 0,
            cursor: LocalPoint::default(),
            buttons: 0,
            caps: false,
            mode: TapMode::Pass,
            mode_generation: 0,
        }
    }

    /// A ready adapter whose tap cannot capture the pointer: this Mac
    /// receives but its own capture never arms (R105). On an engine thread
    /// its tap's mask lacks the pointer types, as a measured tap would.
    pub fn receive_only(mut self) -> FakeAdapter {
        self.send = false;
        self
    }

    /// The input permissions macOS reports to this process (R102); without
    /// this, a ready adapter reads every grant and a down one none.
    pub fn with_permissions(mut self, permissions: InputPermissions) -> FakeAdapter {
        self.permissions = Some(permissions);
        self
    }

    /// This Mac's own keyboard and mouse, which a test drives.
    pub fn hardware(&self) -> FakeHardware {
        self.hardware.clone()
    }

    /// Virtual keys the system still reports down, not physically pressed,
    /// as a crash with an injected modifier down leaves them (R144).
    pub fn with_stuck_keys(mut self, vks: &[u16]) -> FakeAdapter {
        for vk in vks {
            self.stuck |= 1u128.checked_shl(u32::from(*vk)).unwrap_or(0);
        }
        self
    }

    /// The adapter fails with `failure` at the engine thread's first check
    /// (R143); a restarted sibling runs.
    pub fn failing(self, failure: AdapterFailure) -> FakeAdapter {
        *self.fault.lock().unwrap_or_else(PoisonError::into_inner) = Some(failure);
        self
    }

    /// A fresh adapter as a restart creates one: nothing held, the same
    /// record of injections, displays and pending failure.
    #[cfg(target_os = "macos")]
    pub(crate) fn sibling(&self) -> FakeAdapter {
        FakeAdapter {
            displays: self.displays.clone(),
            log: self.log.clone(),
            fault: self.fault.clone(),
            taps: self.taps.clone(),
            refuse_taps: self.refuse_taps,
            refuse_permissions: self.refuse_permissions,
            permissions: self.permissions,
            hardware: self.hardware.clone(),
            send: self.send,
            ..FakeAdapter::new(self.ready, Vec::new())
        }
    }

    #[cfg(all(test, target_os = "macos"))]
    pub(crate) fn refusing_taps(mut self) -> FakeAdapter {
        self.refuse_taps = true;
        self
    }

    #[cfg(all(test, target_os = "macos"))]
    pub(crate) fn refusing_permissions(mut self) -> FakeAdapter {
        self.refuse_permissions = true;
        self
    }

    /// `tap_start` (true) and `tap_stop` (false) calls, in order, shared
    /// with siblings.
    #[cfg(target_os = "macos")]
    pub fn taps(&self) -> Arc<Mutex<Vec<bool>>> {
        self.taps.clone()
    }

    /// Whether this Mac may advertise `desk.v1`: a ready fake adapter under
    /// test.
    pub(crate) fn advertises(&self) -> bool {
        self.ready
    }

    pub(crate) fn readiness(&self) -> ReadinessState {
        if self.ready {
            ReadinessState::Ready(InputCapabilities {
                capture_keyboard: self.send,
                capture_pointer: self.send,
                suppress: self.send,
                inject: true,
                restart_required: false,
            })
        } else {
            ReadinessState::Failed(AdapterFailure::Internal)
        }
    }

    /// This Mac's own displays for its `Inventory`.
    pub(crate) fn inventory_panels(&self) -> Vec<InventoryPanel> {
        self.current()
            .iter()
            .map(|d| InventoryPanel {
                uuid: d.uuid.clone(),
                name: d.name.clone(),
                local: d.bounds,
                built_in: d.built_in,
            })
            .collect()
    }

    /// A display was plugged in or unplugged, or changed size.
    pub(crate) fn set_displays(&self, displays: Vec<FakeDisplay>) {
        *self.displays.lock().unwrap_or_else(PoisonError::into_inner) = displays;
    }

    /// The displays, shared with clones of this handle.
    #[cfg(target_os = "macos")]
    pub(crate) fn displays_handle(&self) -> Arc<Mutex<Vec<FakeDisplay>>> {
        self.displays.clone()
    }

    fn current(&self) -> Vec<FakeDisplay> {
        self.displays
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn log(&self) -> Arc<Mutex<Vec<Injected>>> {
        self.log.clone()
    }

    /// R64: while inhibit is set every post and warp is refused.
    fn allowed(&self) -> ShimResult<()> {
        if self.inhibited {
            Err(muster_desk::ShimError::Inhibited)
        } else {
            Ok(())
        }
    }

    fn record(&self, injected: Injected) {
        self.log
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(injected);
    }
}

impl Shim for FakeAdapter {
    fn set_mode(&mut self, mode: TapMode, generation: u64) -> ShimResult<()> {
        if generation < self.mode_generation {
            return Err(muster_desk::ShimError::Stale);
        }
        self.mode = mode;
        self.mode_generation = generation;
        Ok(())
    }
    fn ack_restore(&mut self, _: u64) -> ShimResult<()> {
        Ok(())
    }
    fn tap_start(&mut self, _: TapLocation, _: TapOption, mask: u64) -> ShimResult<u64> {
        self.taps
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(true);
        if self.refuse_taps {
            return Err(muster_desk::ShimError::Tap);
        }
        self.tap = true;
        Ok(if self.send {
            mask
        } else {
            mask & !POINTER_TYPES
        })
    }
    fn tap_stop(&mut self) -> ShimResult<()> {
        self.taps
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(false);
        self.tap = false;
        Ok(())
    }
    fn drain(&mut self, out: &mut [ShimRecord]) -> ShimResult<usize> {
        let mut count = 0;
        while self.tap && count < out.len() {
            let Some(event) = self.hardware.pop() else {
                break;
            };
            self.seq += 1;
            let disposition = match self.mode {
                TapMode::Pass => Disposition::Passed,
                TapMode::Suppress => Disposition::Suppressed,
            };
            let mut record = ShimRecord {
                seq: self.seq,
                t_capture_ns: capture_time(),
                mode_gen: self.mode_generation,
                kind: RecordKind::Event as u32,
                origin: Origin::Hardware as u8,
                disposition: disposition as u8,
                ..ShimRecord::default()
            };
            match event {
                Hardware::Motion { x, y, dx, dy } => {
                    record.cg_type = 5;
                    (record.x, record.y, record.dx, record.dy) = (x, y, dx, dy);
                }
                Hardware::Button { x, y, down } => {
                    record.cg_type = if down { 1 } else { 2 };
                    (record.x, record.y) = (x, y);
                }
            }
            if disposition == Disposition::Passed {
                self.cursor = LocalPoint {
                    x: record.x,
                    y: record.y,
                };
            }
            out[count] = record;
            count += 1;
        }
        Ok(count)
    }
    fn wait(&mut self, _: u32) -> ShimResult<bool> {
        Ok(false)
    }
    fn heartbeat(&mut self) -> ShimResult<()> {
        Ok(())
    }
    fn status(&mut self) -> ShimResult<ShimStatusReport> {
        if self.tap {
            self.tick += 1;
        }
        Ok(ShimStatusReport {
            tap_enabled: self.tap,
            t1_tick: self.tick,
            ..ShimStatusReport::default()
        })
    }
    fn post_motion(
        &mut self,
        at: LocalPoint,
        _: Delta,
        _: Option<Button>,
        _: u8,
        _: u64,
    ) -> ShimResult<Posted> {
        self.allowed()?;
        self.record(Injected::Motion { x: at.x, y: at.y });
        Ok(Posted::Done)
    }
    fn post_button(
        &mut self,
        button: Button,
        down: bool,
        _: LocalPoint,
        _: u8,
        _: u64,
    ) -> ShimResult<Posted> {
        self.allowed()?;
        let bit = 1u32.checked_shl(u32::from(button.number())).unwrap_or(0);
        let held = self.buttons & bit != 0;
        if !down && !held {
            return Ok(Posted::Noop);
        }
        if down {
            self.buttons |= bit;
        } else {
            self.buttons &= !bit;
        }
        self.record(Injected::Button {
            number: button.number(),
            down,
        });
        Ok(Posted::Done)
    }
    fn post_scroll(&mut self, at: LocalPoint, _: &ScrollPost, _: u64) -> ShimResult<Posted> {
        self.allowed()?;
        self.record(Injected::Scroll { x: at.x, y: at.y });
        Ok(Posted::Done)
    }
    fn post_key(&mut self, vk: u16, down: bool, _: bool, _: u64, _: u8) -> ShimResult<Posted> {
        self.allowed()?;
        let bit = 1u128.checked_shl(u32::from(vk)).unwrap_or(0);
        if !down && self.keys & bit == 0 {
            return Ok(Posted::Noop);
        }
        if down {
            self.keys |= bit;
        } else {
            self.keys &= !bit;
        }
        self.record(Injected::Key { vk, down });
        Ok(Posted::Done)
    }
    fn release_all(&mut self, _: Option<LocalPoint>) -> ShimResult<u32> {
        let released = self.keys.count_ones() + self.buttons.count_ones();
        self.keys = 0;
        self.buttons = 0;
        self.record(Injected::ReleaseAll);
        Ok(released)
    }
    fn set_inhibit(&mut self, on: bool) -> ShimResult<()> {
        self.inhibited = on;
        self.record(Injected::Inhibit(on));
        Ok(())
    }
    fn injected_state(&mut self) -> ShimResult<InjectedState> {
        Ok(InjectedState {
            keys: self.keys,
            buttons: self.buttons,
        })
    }
    fn post_repair_up(
        &mut self,
        kind: RepairKind,
        code: u16,
        _: Option<LocalPoint>,
        _: u64,
    ) -> ShimResult<Posted> {
        if kind == RepairKind::Key {
            self.stuck &= !1u128.checked_shl(u32::from(code)).unwrap_or(0);
        }
        self.record(Injected::RepairUp { code });
        Ok(Posted::Done)
    }
    fn warp(&mut self, at: LocalPoint, _: bool) -> ShimResult<()> {
        self.allowed()?;
        self.record(Injected::Warp { x: at.x, y: at.y });
        self.cursor = at;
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
        Ok(self
            .current()
            .iter()
            .enumerate()
            .map(|(i, d)| ShimDisplay {
                id: i as u32 + 1,
                uuid: d.uuid.clone(),
                is_main: i == 0,
                is_builtin: d.built_in,
                is_mirror_secondary: false,
                bounds: d.bounds,
            })
            .collect())
    }
    fn console(&mut self) -> ShimResult<ConsoleSample> {
        Ok(ConsoleSample::UNLOCKED)
    }
    fn secure_input(&mut self) -> ShimResult<bool> {
        Ok(false)
    }
    fn caps_lock(&mut self) -> ShimResult<bool> {
        Ok(self.caps)
    }
    fn set_caps_lock(&mut self, on: bool) -> ShimResult<()> {
        self.caps = on;
        self.record(Injected::CapsLock(on));
        Ok(())
    }
    fn double_click_interval_ms(&mut self) -> ShimResult<u32> {
        Ok(500)
    }
    fn keyboard_layout_class(&mut self, _: u8) -> ShimResult<u32> {
        Ok(muster_desk::keymap::macos::LAYOUT_ANSI)
    }
    fn key_state(&mut self, vk: u16) -> ShimResult<HeldState> {
        let bit = 1u128.checked_shl(u32::from(vk)).unwrap_or(0);
        Ok(HeldState {
            down: (self.keys | self.stuck) & bit != 0,
            physically_down: false,
        })
    }
    fn button_state(&mut self, button: Button) -> ShimResult<HeldState> {
        let bit = 1u32.checked_shl(u32::from(button.number())).unwrap_or(0);
        Ok(HeldState {
            down: self.buttons & bit != 0,
            physically_down: false,
        })
    }
    fn idle_seconds(&mut self) -> ShimResult<f64> {
        Ok(0.0)
    }
    fn permissions(&mut self) -> ShimResult<InputPermissions> {
        if self.refuse_permissions {
            return Err(muster_desk::ShimError::Denied);
        }
        if let Some(permissions) = self.permissions {
            return Ok(permissions);
        }
        let access = if self.ready {
            Access::Granted
        } else {
            Access::Denied
        };
        Ok(InputPermissions {
            accessibility: access,
            input_monitoring: access,
            listen_event: access,
            post_event: access,
            hid_post: access,
        })
    }
    fn request(&mut self, _: PermissionRequest) -> ShimResult<InputPermissions> {
        self.permissions()
    }
}

/// The fake adapter on an engine thread of the macOS adapter's kind (tests
/// of the wiring, ADR 0429): its tap runs from a `tap_start` to a
/// `tap_stop`, and it reports a failure only when a test asked for one
/// ([`FakeAdapter::failing`]).
#[cfg(target_os = "macos")]
impl muster_platform::macos::desk_input::EngineShim for FakeAdapter {
    fn tap_running(&self) -> bool {
        self.tap
    }

    fn fault(&self) -> Option<AdapterFailure> {
        self.fault
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }
}

// ---------------------------------------------------------------------------
// The fake pasteboard
// ---------------------------------------------------------------------------

/// How often the stand-in helper polls its board.
const BOARD_POLL: Duration = Duration::from_millis(25);

/// A pasteboard in memory behind a stand-in for `muster-panel
/// --desk-pasteboard` (ADR 0431). The stand-in runs the real watcher of
/// `muster_desk::clipboard`, so a copy is reported once, concealed and
/// remote copies never, a clip from another Mac is written with the
/// remote marker, and the board is read only while musterd lets the
/// helper read; like the real client, it starts not reading. Clones share
/// the board.
#[derive(Clone, Default)]
pub struct FakePasteboard {
    shared: Arc<Mutex<FakeBoard>>,
}

#[derive(Default)]
struct FakeBoard {
    contents: Contents,
    /// The running stand-in's session and its watcher.
    helper: Option<(u64, Watcher)>,
    launches: u64,
    copied: u64,
    applied: u64,
}

#[derive(Default)]
struct Contents {
    change: i64,
    items: Vec<Item>,
    /// Times a watcher read the board's contents.
    reads: u64,
}

impl Board for Contents {
    fn change_count(&mut self) -> i64 {
        self.change
    }

    fn types(&mut self) -> Vec<String> {
        let mut types: Vec<String> = Vec::new();
        for item in &self.items {
            for representation in &item.representations {
                if !types.contains(&representation.uti) {
                    types.push(representation.uti.clone());
                }
            }
        }
        types
    }

    fn item_count(&mut self) -> usize {
        // Every read of the contents starts here.
        self.reads += 1;
        self.items.len()
    }

    fn item_types(&mut self, item: usize) -> Vec<String> {
        self.items.get(item).map_or_else(Vec::new, |item| {
            item.representations
                .iter()
                .map(|representation| representation.uti.clone())
                .collect()
        })
    }

    fn data(&mut self, item: usize, uti: &str) -> Option<Vec<u8>> {
        self.items.get(item)?.get(uti).map(<[u8]>::to_vec)
    }

    fn write(&mut self, items: &[Item]) -> bool {
        self.items = items.to_vec();
        self.change += 1;
        true
    }
}

impl FakePasteboard {
    pub fn new() -> FakePasteboard {
        FakePasteboard::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, FakeBoard> {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The person copies `items` on this Mac.
    pub fn copy_items(&self, items: Vec<Item>) {
        let mut board = self.lock();
        board.contents.items = items;
        board.contents.change += 1;
    }

    /// The person copies `text` on this Mac.
    pub fn copy_text(&self, text: &str) {
        self.copy_items(Clip::text(text).items);
    }

    /// The text on the board.
    pub fn text(&self) -> Option<String> {
        let board = self.lock();
        let data = board.contents.items.first()?.get(clipboard::STRING)?;
        String::from_utf8(data.to_vec()).ok()
    }

    /// The board holds a clip another Mac sent.
    pub fn remote(&self) -> bool {
        self.lock()
            .contents
            .items
            .iter()
            .any(|item| item.get(clipboard::REMOTE_MARKER).is_some())
    }

    /// The stand-in helper runs.
    pub fn running(&self) -> bool {
        self.lock().helper.is_some()
    }

    /// The stand-in helper reports the next copy: musterd turned reading
    /// on, and the board was polled since.
    pub fn reading(&self) -> bool {
        self.lock()
            .helper
            .as_ref()
            .is_some_and(|(_, watcher)| watcher.reading())
    }

    /// Times the board's contents were read.
    pub fn reads(&self) -> u64 {
        self.lock().contents.reads
    }

    /// Times the helper was started.
    pub fn launches(&self) -> u64 {
        self.lock().launches
    }

    /// Copies the helper reported, and clips from other Macs it wrote.
    pub fn copied(&self) -> u64 {
        self.lock().copied
    }

    pub fn applied(&self) -> u64 {
        self.lock().applied
    }

    pub(crate) fn launcher(&self) -> Arc<dyn Launcher> {
        Arc::new(self.clone())
    }
}

#[async_trait]
impl Launcher for FakePasteboard {
    async fn launch(&self) -> Result<Started, String> {
        let session = {
            let mut board = self.lock();
            board.launches += 1;
            let session = board.launches;
            let change = board.contents.change;
            let mut watcher = Watcher::new(change);
            watcher.set_reading(false);
            board.helper = Some((session, watcher));
            session
        };
        let (notices, receiver) = mpsc::channel(8);
        let shared = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(BOARD_POLL).await;
                let copied = {
                    let mut board = shared.lock();
                    let FakeBoard {
                        contents,
                        helper,
                        copied,
                        ..
                    } = &mut *board;
                    let Some((_, watcher)) = helper.as_mut().filter(|(s, _)| *s == session) else {
                        break;
                    };
                    let clip = watcher.poll(contents);
                    if clip.is_some() {
                        *copied += 1;
                    }
                    clip
                };
                if let Some(clip) = copied {
                    if notices.send(Notice::Copied(clip)).await.is_err() {
                        break;
                    }
                }
            }
            let _ = notices.send(Notice::Exited).await;
        });
        let helper = FakeHelper {
            board: self.clone(),
            session,
        };
        Ok((Arc::new(helper), receiver))
    }
}

/// One session of the stand-in helper.
struct FakeHelper {
    board: FakePasteboard,
    session: u64,
}

#[async_trait]
impl Pasteboard for FakeHelper {
    fn set_reading(&self, reading: bool) {
        let mut board = self.board.lock();
        if let Some((_, watcher)) = board.helper.as_mut().filter(|(s, _)| *s == self.session) {
            watcher.set_reading(reading);
        }
    }

    async fn apply(&self, clip: &Clip) -> Result<bool, String> {
        let mut board = self.board.lock();
        let FakeBoard {
            contents,
            helper,
            applied,
            ..
        } = &mut *board;
        match helper.as_mut().filter(|(s, _)| *s == self.session) {
            Some((_, watcher)) => {
                let ok = watcher.apply(contents, clip);
                if ok {
                    *applied += 1;
                }
                Ok(ok)
            }
            None => Err("the pasteboard helper is gone".into()),
        }
    }

    async fn stop(&self) {
        let mut board = self.board.lock();
        if board
            .helper
            .as_ref()
            .is_some_and(|(s, _)| *s == self.session)
        {
            board.helper = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use muster_core::DeviceId;
    use muster_desk::admission::{
        Answer, Availability, Conditions, Enter, Facts, Granted, Path, Reason, Seat,
    };
    use muster_desk::doc::Stamp;
    use muster_desk::event::{DeskPoint, Epoch};
    use muster_desk::geometry::{Panel, Topology};

    use super::*;

    const MAC_A: DeviceId = DeviceId([1; 32]);
    const MAC_B: DeviceId = DeviceId([2; 32]);

    fn conditions(adapter: &FakeAdapter) -> Conditions {
        Conditions {
            adapter: adapter.readiness(),
            enabled: true,
            run_active: true,
            ..Conditions::default()
        }
    }

    /// Outside tests the fake adapter is down: this Mac is unavailable for
    /// the adapter alone, and an `Enter` that passes every earlier check is
    /// refused with `ADAPTER_DOWN`.
    #[test]
    fn down_adapter_is_unavailable_and_refuses_every_enter() {
        let display = FakeDisplay::new("A-display", 1000.0, 700.0);
        let down = FakeAdapter::down(vec![display.clone()]);
        assert!(!down.advertises());
        let unavailable = conditions(&down);
        assert_eq!(unavailable.reasons(), vec![Reason::AdapterDown]);
        assert_eq!(unavailable.availability(), Availability::Unavailable);

        let topology = Topology::new(vec![Panel {
            id: Panel::id_for(&MAC_A, &display.uuid),
            device: MAC_A,
            name: String::new(),
            local: display.bounds,
            frame: display.bounds,
        }]);
        let mut seat = Seat::new(MAC_A);
        let facts = Facts {
            peer: MAC_B,
            link: 7,
            link_current: true,
            candidate: true,
            entry: true,
            path: Path::Direct,
            allow_relay: false,
            lane_required: false,
            on_lane: false,
            run_epoch: Epoch([0; 16]),
            layout: Stamp::ZERO,
            topology: &topology,
            granted: Granted {
                input: true,
                pointer_placement: false,
            },
            conditions: &unavailable,
            local: None,
            now_ns: 1,
        };
        let enter = Enter {
            request: 1,
            epoch: Epoch([0; 16]),
            layout: Stamp::ZERO,
            at: DeskPoint { x: 10.0, y: 10.0 },
            pointer_only: false,
        };
        let refused = seat.enter(&facts, &enter).answer;
        assert!(matches!(
            refused,
            Answer::Refuse {
                reason: Reason::AdapterDown,
                ..
            }
        ));
        // The same Enter is admitted once the adapter is ready.
        let ready = conditions(&FakeAdapter::ready(vec![display]));
        let admitted = seat
            .enter(
                &Facts {
                    conditions: &ready,
                    ..facts
                },
                &enter,
            )
            .answer;
        assert!(matches!(admitted, Answer::Admit { .. }));
    }

    #[test]
    fn records_injections_and_releases_what_it_holds() {
        let mut adapter = FakeAdapter::ready(vec![]);
        let log = adapter.log();
        let at = LocalPoint { x: 3.0, y: 4.0 };
        adapter.post_key(0, true, false, 0, 0).unwrap();
        assert_eq!(adapter.post_key(1, false, false, 0, 0), Ok(Posted::Noop));
        assert!(adapter.key_state(0).unwrap().down);
        assert_eq!(adapter.release_all(Some(at)), Ok(1));
        assert!(!adapter.key_state(0).unwrap().down);
        assert_eq!(
            *log.lock().unwrap(),
            vec![Injected::Key { vk: 0, down: true }, Injected::ReleaseAll]
        );
    }
}
