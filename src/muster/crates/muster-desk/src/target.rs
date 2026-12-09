//! The target engine: desk events from other Macs' streams (and this Mac's
//! own re-injected ones, R107), validated and injected through the shim
//! (docs/DESK_INPUT_SPEC.md R28, R96–R100, R118–R132, R137, R145).
//!
//! Each stream on this Mac has its own validation state (R28), rate limiter
//! (R31), inbound queue (R32), click counter (R118) and injected-held set
//! (R97). Event flags, click counts, drag-versus-move and timestamps of
//! injected events are computed here, never copied from the source (R16,
//! R22, R132).

use std::collections::BTreeMap;

use muster_core::DeviceId;

use crate::click::{ClickCounter, DoubleClickInterval};
use crate::event::{Button, DeskBody, DeskEvent, DeskPoint, Epoch, LocalPoint, Modifiers};
use crate::geometry::Panel;
use crate::held::{InjectedHeld, KEEPALIVE_TIMEOUT_NS, ReleaseTrigger};
use crate::keymap::macos;
use crate::rate::{Enqueued, InboundQueue, TargetLimiter};
use crate::scroll;
use crate::shim::{Posted, RepairKind, ScrollPost, Shim, ShimError};
use crate::validate::{DropReason, Gates, MAX_MESSAGE_BYTES, StreamState};

/// At most this many streams are tracked on one target (R100).
pub const MAX_STREAMS: usize = 64;

/// Target behaviour that device acceptance decides.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TargetConfig {
    /// While this Mac's own mouse is dissociated because it sends (R145),
    /// injected motion is followed by `warp(point, reassociate=false)` in
    /// case posted motion does not move a dissociated cursor (OPEN-11).
    pub follow_motion_when_dissociated: bool,
    /// Invert scroll deltas because macOS applies this Mac's natural
    /// scrolling setting to posted events again (R128, OPEN-8).
    pub invert_scroll: bool,
}

impl Default for TargetConfig {
    fn default() -> TargetConfig {
        TargetConfig {
            follow_motion_when_dissociated: true,
            invert_scroll: false,
        }
    }
}

/// Why an inbound event was not injected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The source has no stream open on this Mac.
    NoStream,
    /// [`MAX_STREAMS`] streams are already open.
    TooManyStreams,
    /// The message was larger than [`MAX_MESSAGE_BYTES`].
    TooLarge,
    /// Validation or the rate limit dropped it (R28, R31).
    Dropped(DropReason),
    /// The shim refused to post it; the stream was released (R97).
    Shim(ShimError),
}

/// Target engine counters (R82, R100: fixed size, codes never logged).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TargetCounters {
    /// Releases per trigger (R96).
    pub releases: [u64; ReleaseTrigger::COUNT],
    /// `ReleaseAll` events received from sources.
    pub remote_releases: u64,
    /// Repair ups posted after a release left a key or button down (R122).
    pub repairs: u64,
    /// Posts the shim refused.
    pub shim_errors: u64,
    /// Posts that changed nothing (`MI_NOOP`).
    pub noops: u64,
    /// Caps Lock could not be set (R137): sync is unsupported here.
    pub caps_unsupported: u64,
    /// Warps that follow injected motion while dissociated (R145).
    pub follow_warps: u64,
    /// Inbound queue resets (R32).
    pub inbound_resets: u64,
    /// Placements of a locked Mac's cursor (R92).
    pub placements: u64,
}

/// One stream on this Mac.
#[derive(Clone, Debug, PartialEq)]
struct TargetStream {
    state: StreamState,
    limiter: TargetLimiter,
    inbound: InboundQueue,
    clicks: ClickCounter,
    injected: InjectedHeld,
    last_local: Option<LocalPoint>,
    last_heard_ns: u64,
    reset_pending: bool,
}

impl TargetStream {
    fn new(epoch: Epoch, generation: u64, now_ns: u64) -> TargetStream {
        TargetStream {
            state: StreamState::new(epoch, generation),
            limiter: TargetLimiter::new(),
            inbound: InboundQueue::new(),
            clicks: ClickCounter::default(),
            injected: InjectedHeld::default(),
            last_local: None,
            last_heard_ns: now_ns,
            reset_pending: false,
        }
    }

    fn holds_anything(&self) -> bool {
        self.state.holds_anything() || !self.injected.is_empty()
    }
}

/// This Mac as a target of desk streams. One per Mac; it shares the shim
/// with the source engine, so every method takes the shim as an argument.
#[derive(Clone, Debug)]
pub struct TargetEngine {
    me: DeviceId,
    config: TargetConfig,
    streams: BTreeMap<DeviceId, TargetStream>,
    caps_unsupported: bool,
    double_click: DoubleClickInterval,
    dissociated: bool,
    counters: TargetCounters,
}

impl TargetEngine {
    pub fn new(me: DeviceId, config: TargetConfig) -> TargetEngine {
        TargetEngine {
            me,
            config,
            streams: BTreeMap::new(),
            caps_unsupported: false,
            double_click: DoubleClickInterval::default(),
            dissociated: false,
            counters: TargetCounters::default(),
        }
    }

    pub fn device(&self) -> &DeviceId {
        &self.me
    }

    pub fn config(&self) -> TargetConfig {
        self.config
    }

    pub fn counters(&self) -> &TargetCounters {
        &self.counters
    }

    /// The validation state of `source`'s stream on this Mac.
    pub fn stream(&self, source: &DeviceId) -> Option<&StreamState> {
        self.streams.get(source).map(|s| &s.state)
    }

    /// What `source`'s stream injected and has not released.
    pub fn injected(&self, source: &DeviceId) -> Option<&InjectedHeld> {
        self.streams.get(source).map(|s| &s.injected)
    }

    /// The modifiers and buttons injected down on this Mac and not released,
    /// over every stream: what the crash-recovery file records (R144).
    pub fn injected_modifiers_and_buttons(&self) -> (Modifiers, u32) {
        self.streams
            .values()
            .fold((Modifiers::EMPTY, 0), |(mods, buttons), stream| {
                let held = stream.injected.modifiers();
                (
                    Modifiers::from_bits(mods.bits() | held.bits()).unwrap_or(mods),
                    buttons | stream.injected.buttons(),
                )
            })
    }

    /// Caps Lock sync was refused by this Mac (R137).
    pub fn caps_unsupported(&self) -> bool {
        self.caps_unsupported
    }

    /// This Mac's own mouse is dissociated because it sends (R145).
    pub fn set_dissociated(&mut self, dissociated: bool) {
        self.dissociated = dissociated;
    }

    /// Opens `source`'s stream at `epoch` and `generation`, or moves an
    /// open one there: a new epoch or generation first releases what the
    /// old one held (R96 "the stream's generation changed", "the desk was
    /// re-armed").
    pub fn open_stream<S: Shim + ?Sized>(
        &mut self,
        shim: &mut S,
        source: &DeviceId,
        epoch: Epoch,
        generation: u64,
        now_ns: u64,
    ) -> Result<(), Refusal> {
        let Some(stream) = self.streams.get(source) else {
            if self.streams.len() >= MAX_STREAMS {
                return Err(Refusal::TooManyStreams);
            }
            self.streams
                .insert(*source, TargetStream::new(epoch, generation, now_ns));
            return Ok(());
        };
        if stream.state.epoch() != epoch {
            self.release_stream(shim, source, ReleaseTrigger::DeskStopped);
            if let Some(stream) = self.streams.get_mut(source) {
                stream.state.rearm(epoch, generation);
                stream.inbound = InboundQueue::new();
                stream.last_heard_ns = now_ns;
            }
        } else if stream.state.generation() != generation {
            self.release_stream(shim, source, ReleaseTrigger::GenerationChanged);
            if let Some(stream) = self.streams.get_mut(source) {
                stream.state.set_generation(generation);
                stream.last_heard_ns = now_ns;
            }
        }
        Ok(())
    }

    /// Releases everything `source`'s stream holds on this Mac (R96, R97):
    /// `release_all` at the stream's last point, then the verification of
    /// R122. Destinations are exclusive (R8 item 3), so at most one stream
    /// injects on this Mac at a time and the shim's `release_all`, which
    /// releases everything injected, releases exactly that stream's input;
    /// a stream that holds nothing by either of its layers (validation and
    /// injected) therefore does not call it, so a late release of a stream
    /// that already left cannot release the next stream's input.
    /// Idempotent (R98).
    pub fn release_stream<S: Shim + ?Sized>(
        &mut self,
        shim: &mut S,
        source: &DeviceId,
        trigger: ReleaseTrigger,
    ) {
        let Some(stream) = self.streams.get_mut(source) else {
            return;
        };
        if let Some(slot) = self.counters.releases.get_mut(trigger.index()) {
            *slot = slot.saturating_add(1);
        }
        let holds = stream.holds_anything();
        let at = stream.last_local;
        let keys = stream.injected.keys()
            | stream
                .state
                .held_keys()
                .as_slice()
                .iter()
                .filter_map(|code| macos::reverse(*code))
                .filter(|vk| *vk < 128)
                .fold(0u128, |bits, vk| bits | 1u128 << vk);
        let buttons = stream.injected.buttons() | stream.state.held_buttons();
        stream.state.clear_held();
        stream.injected.clear();
        stream.clicks.reset();
        if !holds {
            return;
        }
        if shim.release_all(at).is_err() {
            bump(&mut self.counters.shim_errors);
        }
        self.verify_released(shim, keys, buttons, at);
    }

    /// R122: after a release, a key or button macOS still reports down but
    /// not physically down gets exactly one repair up.
    fn verify_released<S: Shim + ?Sized>(
        &mut self,
        shim: &mut S,
        keys: u128,
        buttons: u32,
        at: Option<LocalPoint>,
    ) {
        let caps = shim.caps_lock().unwrap_or(false);
        let flags = macos::injected_flags(Modifiers::EMPTY, caps, None);
        for vk in (0..128u16).filter(|vk| keys & 1u128 << vk != 0) {
            if let Ok(state) = shim.key_state(vk) {
                if state.down && !state.physically_down {
                    match shim.post_repair_up(RepairKind::Key, vk, at, flags) {
                        Ok(_) => bump(&mut self.counters.repairs),
                        Err(_) => bump(&mut self.counters.shim_errors),
                    }
                }
            }
        }
        for number in 0..=Button::MAX_NUMBER {
            if buttons & 1u32 << number == 0 {
                continue;
            }
            let Some(button) = Button::from_number(number) else {
                continue;
            };
            if let Ok(state) = shim.button_state(button) {
                if state.down && !state.physically_down {
                    let code = u16::from(number);
                    match shim.post_repair_up(RepairKind::Button, code, at, flags) {
                        Ok(_) => bump(&mut self.counters.repairs),
                        Err(_) => bump(&mut self.counters.shim_errors),
                    }
                }
            }
        }
    }

    /// Releases and forgets `source`'s stream.
    pub fn close_stream<S: Shim + ?Sized>(
        &mut self,
        shim: &mut S,
        source: &DeviceId,
        trigger: ReleaseTrigger,
    ) {
        self.release_stream(shim, source, trigger);
        self.streams.remove(source);
    }

    /// Releases every stream (this Mac locked, slept, its adapter stopped,
    /// its displays changed: R96, R73).
    pub fn release_all_streams<S: Shim + ?Sized>(&mut self, shim: &mut S, trigger: ReleaseTrigger) {
        let sources: Vec<DeviceId> = self.streams.keys().copied().collect();
        for source in sources {
            self.release_stream(shim, &source, trigger);
        }
    }

    /// Validates and injects one event of `source`'s stream (R28, R31,
    /// then the injection rules of R16–R27, R118–R132, R137, R145).
    /// `panels` are this Mac's panels; `now_ns` is this Mac's monotonic
    /// arrival time.
    #[allow(clippy::too_many_arguments)]
    pub fn receive<S: Shim + ?Sized>(
        &mut self,
        shim: &mut S,
        gates: &Gates,
        panels: &[Panel],
        source: &DeviceId,
        event: &DeskEvent,
        encoded_len: usize,
        now_ns: u64,
    ) -> Result<Posted, Refusal> {
        let interval = self.double_click.get(shim, now_ns);
        let config = self.config;
        let dissociated = self.dissociated;
        let stream = self.streams.get_mut(source).ok_or(Refusal::NoStream)?;
        let admission = stream
            .state
            .admit(
                gates,
                panels,
                event,
                encoded_len,
                &mut stream.limiter,
                now_ns,
            )
            .map_err(Refusal::Dropped)?;
        stream.last_heard_ns = now_ns;
        let caps = shim.caps_lock().unwrap_or(false);
        let mods = stream.state.modifiers();
        let posted = match event.body {
            DeskBody::Motion { delta, .. } => {
                let local = admission.local.unwrap_or_default();
                let held = stream.state.held_buttons();
                // R57: a drag of the lowest-numbered held button.
                let drag = (held != 0)
                    .then(|| Button::from_number(held.trailing_zeros() as u8))
                    .flatten();
                let click = drag.map_or(0, |b| stream.clicks.count(b));
                let flags = macos::injected_flags(mods, caps, None);
                let posted = shim.post_motion(local, delta, drag, click, flags);
                stream.last_local = Some(local);
                if posted.is_ok() && dissociated && config.follow_motion_when_dissociated {
                    // R145, OPEN-11.
                    match shim.warp(local, false) {
                        Ok(()) => bump(&mut self.counters.follow_warps),
                        Err(_) => bump(&mut self.counters.shim_errors),
                    }
                }
                posted
            }
            DeskBody::Button { button, down, .. } => {
                let local = admission.local.unwrap_or_default();
                let click = if down {
                    stream
                        .clicks
                        .down(button, admission.t_source, local, interval)
                } else {
                    stream.clicks.count(button)
                };
                let flags = macos::injected_flags(mods, caps, None);
                let posted = shim.post_button(button, down, local, click, flags);
                if posted == Ok(Posted::Done) {
                    stream.injected.button(button, down);
                }
                stream.last_local = Some(local);
                posted
            }
            DeskBody::Scroll {
                continuous,
                lines,
                pixels,
                phase,
                momentum,
                ..
            } => {
                let local = admission.local.unwrap_or_default();
                let mut post = ScrollPost {
                    continuous,
                    lines,
                    pixels,
                    phase,
                    momentum,
                };
                scroll::compensate(&mut post, config.invert_scroll);
                let flags = macos::injected_flags(mods, caps, None);
                let posted = shim.post_scroll(local, &post, flags);
                if posted == Ok(Posted::Done) {
                    stream.injected.scroll(phase, momentum);
                }
                stream.last_local = Some(local);
                posted
            }
            DeskBody::Key {
                code,
                down,
                repeat,
                kbd,
                ..
            } => match macos::reverse(code) {
                // R19, R22: the target's own modifier state and Caps Lock,
                // plus the key's intrinsic bits; field 10 from the source
                // (R27). Repeats come only from the source (R119).
                Some(vk) => {
                    let mods = admission.mods.unwrap_or(mods);
                    let flags = macos::injected_flags(mods, caps, Some(vk));
                    let posted = shim.post_key(vk, down, repeat, flags, kbd.raw);
                    if posted == Ok(Posted::Done) {
                        stream.injected.key(vk, down, repeat);
                    }
                    posted
                }
                None => Ok(Posted::Noop),
            },
            DeskBody::Lock { locks } => {
                // R137: set only when it differs; MI_E_CG means unsupported.
                if self.caps_unsupported || caps == locks.caps {
                    Ok(Posted::Noop)
                } else {
                    match shim.set_caps_lock(locks.caps) {
                        Ok(()) => Ok(Posted::Done),
                        Err(ShimError::Cg(_)) => {
                            self.caps_unsupported = true;
                            bump(&mut self.counters.caps_unsupported);
                            Ok(Posted::Noop)
                        }
                        Err(error) => Err(error),
                    }
                }
            }
            DeskBody::Held => Ok(Posted::Noop),
            DeskBody::ReleaseAll => {
                // Validation already cleared the stream's held sets.
                bump(&mut self.counters.remote_releases);
                let at = stream.last_local;
                let keys = stream.injected.keys();
                let buttons = stream.injected.buttons();
                let holds = !stream.injected.is_empty();
                stream.injected.clear();
                stream.clicks.reset();
                if holds {
                    let released = shim.release_all(at).map(|_| Posted::Done);
                    self.verify_released(shim, keys, buttons, at);
                    released
                } else {
                    Ok(Posted::Noop)
                }
            }
        };
        match posted {
            Ok(Posted::Noop) => {
                bump(&mut self.counters.noops);
                Ok(Posted::Noop)
            }
            Ok(Posted::Done) => Ok(Posted::Done),
            Err(error) => {
                // A refusal after validation committed is a local exit
                // trigger (R97): nothing may stay half held.
                bump(&mut self.counters.shim_errors);
                self.release_stream(shim, source, ReleaseTrigger::StreamReset);
                Err(Refusal::Shim(error))
            }
        }
    }

    /// Queues one event of `source`'s stream between delivery and the
    /// engine thread (R32). A queue reset releases the stream at the next
    /// [`TargetEngine::process`].
    pub fn deliver(
        &mut self,
        source: &DeviceId,
        event: DeskEvent,
        encoded_len: usize,
    ) -> Result<Enqueued, Refusal> {
        if encoded_len > MAX_MESSAGE_BYTES {
            return Err(Refusal::TooLarge);
        }
        let stream = self.streams.get_mut(source).ok_or(Refusal::NoStream)?;
        let enqueued = stream.inbound.push(event);
        if enqueued == Enqueued::Reset {
            stream.reset_pending = true;
        }
        Ok(enqueued)
    }

    /// Drains every inbound queue into [`TargetEngine::receive`], after
    /// performing pending queue resets.
    pub fn process<S: Shim + ?Sized>(
        &mut self,
        shim: &mut S,
        gates: &Gates,
        panels: &[Panel],
        now_ns: u64,
    ) {
        let sources: Vec<DeviceId> = self.streams.keys().copied().collect();
        for source in sources {
            let reset = self
                .streams
                .get_mut(&source)
                .is_some_and(|s| std::mem::take(&mut s.reset_pending));
            if reset {
                bump(&mut self.counters.inbound_resets);
                self.release_stream(shim, &source, ReleaseTrigger::StreamReset);
            }
            while let Some(event) = self.streams.get_mut(&source).and_then(|s| s.inbound.pop()) {
                // Sizes were checked on delivery.
                let _ = self.receive(shim, gates, panels, &source, &event, 0, now_ns);
            }
        }
    }

    /// The keepalive (R120): a stream that holds something and was not
    /// heard from for 1 s is released.
    pub fn tick<S: Shim + ?Sized>(&mut self, shim: &mut S, now_ns: u64) {
        let expired: Vec<DeviceId> = self
            .streams
            .iter()
            .filter(|(_, s)| {
                s.holds_anything() && now_ns.saturating_sub(s.last_heard_ns) >= KEEPALIVE_TIMEOUT_NS
            })
            .map(|(source, _)| *source)
            .collect();
        for source in expired {
            self.release_stream(shim, &source, ReleaseTrigger::KeepaliveExpired);
        }
    }

    /// Places this locked Mac's cursor for a pointing source (R92): only
    /// when placement is `allowed` and `at` is inside one of this Mac's
    /// displays; nothing else is injected.
    pub fn place<S: Shim + ?Sized>(
        &mut self,
        shim: &mut S,
        panels: &[Panel],
        at: DeskPoint,
        allowed: bool,
    ) -> bool {
        if !allowed {
            return false;
        }
        let local = panels.iter().find_map(|panel| {
            if !panel.frame.contains(at.x, at.y) {
                return None;
            }
            let local = panel.local_point(at);
            panel.local.contains(local.x, local.y).then_some(local)
        });
        let Some(local) = local else {
            return false;
        };
        match shim.warp(local, false) {
            Ok(()) => {
                bump(&mut self.counters.placements);
                true
            }
            Err(_) => {
                bump(&mut self.counters.shim_errors);
                false
            }
        }
    }
}

fn bump(counter: &mut u64) {
    *counter = counter.saturating_add(1);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{Delta, KeyboardType, Locks, MomentumPhase, ScrollPhase, SourceTime};
    use crate::geometry::Rect;
    use crate::held::ReleaseStep;
    use crate::rate::INBOUND_CAPACITY;
    use crate::shim::fake::{Call, FakeShim};

    const A: DeviceId = DeviceId([0xA; 32]);
    const B: DeviceId = DeviceId([0xB; 32]);
    const EPOCH: Epoch = Epoch([3; 16]);
    const MS: u64 = 1_000_000;

    /// Mac-B's one display, right of Mac-A's on the desk.
    fn panels() -> Vec<Panel> {
        vec![Panel {
            id: "mac-b:1".into(),
            device: B,
            name: "Mac-B".into(),
            local: Rect::new(0.0, 0.0, 100.0, 100.0),
            frame: Rect::new(100.0, 0.0, 100.0, 100.0),
        }]
    }

    fn at(x: f64, y: f64) -> DeskPoint {
        DeskPoint { x, y }
    }

    fn lp(x: f64, y: f64) -> LocalPoint {
        LocalPoint { x, y }
    }

    fn key(vk: u16, down: bool, repeat: bool, mods: Modifiers) -> DeskBody {
        DeskBody::Key {
            code: macos::forward(vk).unwrap(),
            down,
            repeat,
            mods,
            locks: Locks::default(),
            kbd: KeyboardType::default(),
        }
    }

    fn button(down: bool, x: f64, y: f64) -> DeskBody {
        DeskBody::Button {
            button: Button::Left,
            down,
            at: at(x, y),
        }
    }

    fn motion(x: f64) -> DeskBody {
        DeskBody::Motion {
            at: at(x, 50.0),
            delta: Delta { dx: 1.0, dy: 0.0 },
        }
    }

    struct Harness {
        engine: TargetEngine,
        shim: FakeShim,
        sequence: u64,
        generation: u64,
    }

    impl Harness {
        fn new(config: TargetConfig) -> Harness {
            let mut engine = TargetEngine::new(B, config);
            let mut shim = FakeShim::default();
            engine.open_stream(&mut shim, &A, EPOCH, 1, 0).unwrap();
            Harness {
                engine,
                shim,
                sequence: 0,
                generation: 1,
            }
        }

        fn event(&mut self, t_ms: u64, body: DeskBody) -> DeskEvent {
            self.sequence += 1;
            DeskEvent {
                epoch: EPOCH,
                generation: self.generation,
                sequence: self.sequence,
                t_source: SourceTime(t_ms * MS),
                body,
            }
        }

        fn receive(&mut self, event: &DeskEvent, now: u64) -> Result<Posted, Refusal> {
            self.engine
                .receive(&mut self.shim, &Gates::OPEN, &panels(), &A, event, 64, now)
        }

        /// Sends the next event with source time `t_ms`, arriving at `now`.
        fn send(&mut self, t_ms: u64, body: DeskBody, now: u64) -> Result<Posted, Refusal> {
            let event = self.event(t_ms, body);
            self.receive(&event, now)
        }

        fn clicks(&mut self) -> Vec<(bool, u8)> {
            self.shim
                .take()
                .iter()
                .filter_map(|c| match c {
                    Call::Button { down, click, .. } => Some((*down, *click)),
                    Call::Motion {
                        drag: Some(_),
                        click,
                        ..
                    } => Some((true, *click + 100)),
                    _ => None,
                })
                .collect()
        }
    }

    /// R139 item 12 through the engine: source times decide, arrival
    /// jitter does not; drags and ups carry the count; `ReleaseAll` and a
    /// new generation reset it.
    #[test]
    fn click_count_through_the_engine() {
        let mut h = Harness::new(TargetConfig::default());
        h.send(0, button(true, 150.0, 50.0), 0).unwrap();
        h.send(50, button(false, 150.0, 50.0), 900 * MS).unwrap();
        h.send(200, button(true, 152.0, 53.0), 901 * MS).unwrap();
        h.send(250, motion(153.0), 902 * MS).unwrap();
        h.send(260, button(false, 153.0, 50.0), 903 * MS).unwrap();
        h.send(400, button(true, 153.0, 50.0), 904 * MS).unwrap();
        // Drags are reported as 100 + their count.
        assert_eq!(
            h.clicks(),
            vec![
                (true, 1),
                (false, 1),
                (true, 2),
                (true, 102),
                (false, 2),
                (true, 3)
            ]
        );
        h.send(410, DeskBody::ReleaseAll, 905 * MS).unwrap();
        h.send(420, button(true, 153.0, 50.0), 906 * MS).unwrap();
        assert_eq!(h.clicks(), vec![(true, 1)]);
        h.generation = 2;
        h.engine
            .open_stream(&mut h.shim, &A, EPOCH, 2, 907 * MS)
            .unwrap();
        h.send(430, button(true, 153.0, 50.0), 908 * MS).unwrap();
        assert_eq!(h.clicks(), vec![(true, 1)]);
    }

    /// R139 item 27 through the engine.
    #[test]
    fn release_all_sequence_fences_in_flight_downs() {
        let mut h = Harness::new(TargetConfig::default());
        h.send(1, key(0x00, true, false, Modifiers::EMPTY), MS)
            .unwrap();
        let in_flight = h.event(2, key(0x01, true, false, Modifiers::EMPTY));
        h.send(3, DeskBody::ReleaseAll, 2 * MS).unwrap();
        assert_eq!(
            h.receive(&in_flight, 3 * MS),
            Err(Refusal::Dropped(DropReason::StaleSequence))
        );
        // An out-of-order release of a held key is still applied.
        h.send(4, key(0x02, true, false, Modifiers::EMPTY), 4 * MS)
            .unwrap();
        let late_up = h.event(5, key(0x02, false, false, Modifiers::EMPTY));
        h.send(6, motion(150.0), 5 * MS).unwrap();
        assert_eq!(h.receive(&late_up, 6 * MS), Ok(Posted::Done));
        let keys: Vec<(u16, bool)> = h
            .shim
            .take()
            .iter()
            .filter_map(|c| match c {
                Call::Key { vk, down, .. } => Some((*vk, *down)),
                _ => None,
            })
            .collect();
        assert_eq!(keys, vec![(0x00, true), (0x02, true), (0x02, false)]);
    }

    /// R139 item 34 through the engine (R32).
    #[test]
    fn inbound_queue_bounds() {
        let mut h = Harness::new(TargetConfig::default());
        h.send(1, key(0x00, true, false, Modifiers::EMPTY), MS)
            .unwrap();
        let first = h.event(2, motion(150.0));
        assert_eq!(h.engine.deliver(&A, first, 64), Ok(Enqueued::Queued));
        for i in 1..INBOUND_CAPACITY as u64 {
            let lock = h.event(
                2 + i,
                DeskBody::Lock {
                    locks: Locks { caps: i % 2 == 0 },
                },
            );
            assert_eq!(h.engine.deliver(&A, lock, 64), Ok(Enqueued::Queued));
        }
        // Full: motion goes first, a release takes a motion's place, a
        // down resets the stream.
        let more = h.event(400, motion(151.0));
        assert_eq!(h.engine.deliver(&A, more, 64), Ok(Enqueued::Dropped));
        let up = h.event(401, key(0x00, false, false, Modifiers::EMPTY));
        assert_eq!(h.engine.deliver(&A, up, 64), Ok(Enqueued::Replaced));
        let down = h.event(402, key(0x01, true, false, Modifiers::EMPTY));
        assert_eq!(h.engine.deliver(&A, down, 64), Ok(Enqueued::Reset));
        let big = h.event(403, motion(152.0));
        assert_eq!(h.engine.deliver(&A, big, 513), Err(Refusal::TooLarge));
        h.shim.take();
        h.engine
            .process(&mut h.shim, &Gates::OPEN, &panels(), 10 * MS);
        assert_eq!(h.engine.counters().inbound_resets, 1);
        assert!(matches!(
            h.shim.take().first(),
            Some(Call::ReleaseAll(_, steps)) if steps == &vec![ReleaseStep::Key(0x00)]
        ));
        assert!(!h.engine.stream(&A).unwrap().holds_anything());
    }

    /// R139 item 14, target half (R119): a repeat passes only for a held
    /// key, and the target never makes repeats of its own.
    #[test]
    fn repeats_come_only_from_the_source() {
        let mut h = Harness::new(TargetConfig::default());
        assert_eq!(
            h.send(1, key(0x00, true, true, Modifiers::EMPTY), MS),
            Err(Refusal::Dropped(DropReason::RepeatNotHeld))
        );
        h.send(2, key(0x00, true, false, Modifiers::EMPTY), 2 * MS)
            .unwrap();
        h.engine.tick(&mut h.shim, 500 * MS);
        h.send(3, key(0x00, true, true, Modifiers::EMPTY), 600 * MS)
            .unwrap();
        let repeats: Vec<bool> = h
            .shim
            .take()
            .iter()
            .filter_map(|c| match c {
                Call::Key { repeat, .. } => Some(*repeat),
                _ => None,
            })
            .collect();
        assert_eq!(repeats, vec![false, true]);
    }

    /// R139 item 20, target half (R120).
    #[test]
    fn keepalive_expiry_releases_only_a_holding_stream() {
        let mut h = Harness::new(TargetConfig::default());
        h.send(1, motion(150.0), 0).unwrap();
        h.engine.tick(&mut h.shim, 5_000 * MS);
        h.shim.take();
        h.send(2, button(true, 150.0, 50.0), 5_000 * MS).unwrap();
        h.send(3, DeskBody::Held, 5_900 * MS).unwrap();
        h.engine.tick(&mut h.shim, 6_899 * MS);
        assert!(
            !h.shim
                .take()
                .iter()
                .any(|c| matches!(c, Call::ReleaseAll(..)))
        );
        h.engine.tick(&mut h.shim, 6_900 * MS);
        assert!(matches!(
            h.shim.take().first(),
            Some(Call::ReleaseAll(Some(p), steps))
                if *p == lp(50.0, 50.0) && steps == &vec![ReleaseStep::Button(Button::Left)]
        ));
        let expired = ReleaseTrigger::KeepaliveExpired.index();
        assert_eq!(h.engine.counters().releases[expired], 1);
    }

    /// R122: a key or button still down after the release and not
    /// physically pressed gets exactly one repair up.
    #[test]
    fn release_is_verified_and_repaired() {
        let mut h = Harness::new(TargetConfig::default());
        h.send(1, key(0x00, true, false, Modifiers::EMPTY), MS)
            .unwrap();
        h.send(2, key(0x01, true, false, Modifiers::EMPTY), MS)
            .unwrap();
        h.send(3, button(true, 150.0, 50.0), MS).unwrap();
        h.shim.stuck_keys = 0b11;
        h.shim.physical_keys = 0b10;
        h.shim.stuck_buttons = 0b1;
        h.shim.take();
        h.engine
            .release_stream(&mut h.shim, &A, ReleaseTrigger::PeerLost);
        let repairs: Vec<Call> = h
            .shim
            .take()
            .into_iter()
            .filter(|c| matches!(c, Call::RepairUp(..)))
            .collect();
        assert_eq!(
            repairs,
            vec![
                Call::RepairUp(RepairKind::Key, 0x00),
                Call::RepairUp(RepairKind::Button, 0),
            ]
        );
        assert_eq!(h.engine.counters().repairs, 2);
        // Idempotent: nothing held, nothing posted.
        h.engine
            .release_stream(&mut h.shim, &A, ReleaseTrigger::PeerLost);
        assert!(h.shim.take().is_empty());
    }

    /// R22, R28 item 7: the target's own modifier state sets the flags,
    /// whatever the source claimed.
    #[test]
    fn flags_come_from_the_target_state() {
        let mut h = Harness::new(TargetConfig::default());
        let claimed = Modifiers::EMPTY.with(crate::event::Modifier::LeftShift);
        h.send(1, key(0x00, true, false, claimed), MS).unwrap();
        assert!(matches!(
            h.shim.take().as_slice(),
            [Call::Key { flags: 0, .. }]
        ));
        assert_eq!(h.engine.stream(&A).unwrap().counters().mods_mismatch, 1);
    }

    /// R137 on the target.
    #[test]
    fn caps_lock_is_set_only_when_it_differs() {
        let mut h = Harness::new(TargetConfig::default());
        let on = DeskBody::Lock {
            locks: Locks { caps: true },
        };
        assert_eq!(h.send(1, on, MS), Ok(Posted::Done));
        assert_eq!(h.send(2, on, 300 * MS), Ok(Posted::Noop));
        assert_eq!(h.shim.take(), vec![Call::SetCapsLock(true)]);
        h.shim.caps_fails = true;
        let off = DeskBody::Lock {
            locks: Locks { caps: false },
        };
        h.shim.caps = true;
        h.send(3, off, 600 * MS).unwrap();
        h.send(4, on, 900 * MS).unwrap();
        assert!(h.engine.caps_unsupported());
        assert_eq!(h.engine.counters().caps_unsupported, 1);
    }

    /// R92, R139 item 31: placement only when allowed and inside a
    /// display.
    #[test]
    fn placement_only_when_allowed_and_inside() {
        let mut h = Harness::new(TargetConfig::default());
        assert!(
            !h.engine
                .place(&mut h.shim, &panels(), at(150.0, 50.0), false)
        );
        assert!(
            !h.engine
                .place(&mut h.shim, &panels(), at(250.0, 50.0), true)
        );
        assert!(
            h.engine
                .place(&mut h.shim, &panels(), at(150.0, 50.0), true)
        );
        assert_eq!(h.shim.take(), vec![Call::Warp(lp(50.0, 50.0), false)]);
    }

    /// R145 (OPEN-11) and R128 (OPEN-8).
    #[test]
    fn follow_warp_and_scroll_direction() {
        let mut h = Harness::new(TargetConfig::default());
        h.engine.set_dissociated(true);
        h.send(1, motion(150.0), MS).unwrap();
        assert_eq!(
            h.shim.take()[1..].to_vec(),
            vec![Call::Warp(lp(50.0, 50.0), false)]
        );
        let mut h = Harness::new(TargetConfig {
            follow_motion_when_dissociated: false,
            invert_scroll: true,
        });
        h.engine.set_dissociated(true);
        h.send(1, motion(150.0), MS).unwrap();
        let scroll = DeskBody::Scroll {
            at: at(150.0, 50.0),
            continuous: true,
            lines: Delta { dx: 0.0, dy: -1.0 },
            pixels: Delta { dx: 0.0, dy: -4.0 },
            phase: ScrollPhase::Began,
            momentum: MomentumPhase::None,
        };
        h.send(2, scroll, 2 * MS).unwrap();
        let calls = h.shim.take();
        assert!(matches!(calls[0], Call::Motion { .. }));
        assert!(matches!(
            calls[1],
            Call::Scroll { scroll, .. } if scroll.pixels == Delta { dx: 0.0, dy: 4.0 }
        ));
        assert_eq!(calls.len(), 2);
    }

    /// R97: a post the shim refuses after validation committed releases
    /// the stream.
    #[test]
    fn refused_post_releases_the_stream() {
        let mut h = Harness::new(TargetConfig::default());
        h.send(1, key(0x00, true, false, Modifiers::EMPTY), MS)
            .unwrap();
        h.shim.latched = true;
        assert_eq!(
            h.send(2, key(0x01, true, false, Modifiers::EMPTY), 2 * MS),
            Err(Refusal::Shim(ShimError::Latched))
        );
        assert!(!h.engine.stream(&A).unwrap().holds_anything());
        assert!(h.engine.injected(&A).unwrap().is_empty());
        let reset = ReleaseTrigger::StreamReset.index();
        assert_eq!(h.engine.counters().releases[reset], 1);
    }

    /// Streams open, move to a new generation or epoch (releasing), and
    /// are bounded (R96, R100).
    #[test]
    fn stream_lifecycle() {
        let mut h = Harness::new(TargetConfig::default());
        h.send(1, key(0x00, true, false, Modifiers::EMPTY), MS)
            .unwrap();
        h.shim.take();
        h.engine
            .open_stream(&mut h.shim, &A, EPOCH, 2, 2 * MS)
            .unwrap();
        assert!(matches!(h.shim.take().first(), Some(Call::ReleaseAll(..))));
        assert_eq!(h.engine.stream(&A).unwrap().generation(), 2);
        h.engine
            .open_stream(&mut h.shim, &A, Epoch([4; 16]), 2, 3 * MS)
            .unwrap();
        let counters = h.engine.counters().releases;
        assert_eq!(counters[ReleaseTrigger::GenerationChanged.index()], 1);
        assert_eq!(counters[ReleaseTrigger::DeskStopped.index()], 1);
        let unknown = DeviceId([0xC; 32]);
        let event = h.event(5, motion(150.0));
        assert_eq!(
            h.engine.receive(
                &mut h.shim,
                &Gates::OPEN,
                &panels(),
                &unknown,
                &event,
                64,
                0
            ),
            Err(Refusal::NoStream)
        );
        for i in 1..MAX_STREAMS as u8 {
            let mut id = [0x77; 32];
            id[0] = i;
            h.engine
                .open_stream(&mut h.shim, &DeviceId(id), EPOCH, 1, 0)
                .unwrap();
        }
        assert_eq!(
            h.engine
                .open_stream(&mut h.shim, &DeviceId([0xEE; 32]), EPOCH, 1, 0),
            Err(Refusal::TooManyStreams)
        );
        h.engine
            .close_stream(&mut h.shim, &A, ReleaseTrigger::DeskStopped);
        assert!(h.engine.stream(&A).is_none());
    }
}
