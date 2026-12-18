//! Keyboard-and-mouse sharing between Macs: this Mac's receiver-owned desk
//! grants (ADR 0017). Each Mac decides who may come in, one Mac at a time;
//! no roster scope grants a desk right, and the grants never replicate.
//!
//! This module holds what authorization needs about this Mac ([`target`]),
//! the local owner's `DeskRequest` operations, and the `desk.v1` service
//! over PeerLink (ADR 0017): [`service`] runs the streams, [`engine`] the
//! desk, [`policy`] the gate and the admission facts, [`diagnostics`] the
//! per-link measurements, [`clip`] clipboard sharing over the same links
//! (ADR 0017), [`capture`] the pure half of this Mac's own capture (which
//! Macs its pointer may enter, holds, the events waiting for an `Admit`).
//! [`binding`] decides which carrier each pair's links use, PeerLink or a
//! desk lane bound to one interface (ADR 0017).
//! [`adapter`] holds the input adapter (ADR 0017): on a macOS desktop the
//! daemon runs the service with the macOS input adapter ([`mac`]), fed by
//! the session signals ([`session`]) and keeping the crash record
//! ([`held`]), and with the bundle's pasteboard helper
//! (`clip::panel::PanelLauncher`); tests run it with the [`fake`] adapter
//! and, for the clipboard, a board in memory. It also reports the input
//! permissions, holds unattended updates while this Mac shares
//! ([`Desk::sharing_with`]) and keeps sharing off while Flowbar's Universal
//! Control is connected ([`flowbar`]). The Mac being driven shows no banner
//! of its own (archived ADR 0429 §3).

pub(crate) mod adapter;
pub(crate) mod binding;
pub(crate) mod capture;
pub(crate) mod clip;
pub(crate) mod diagnostics;
pub(crate) mod engine;
pub(crate) mod fake;
pub(crate) mod flowbar;
pub(crate) mod held;
#[cfg(target_os = "macos")]
pub(crate) mod mac;
pub(crate) mod policy;
pub(crate) mod service;
pub(crate) mod session;
pub(crate) mod store;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use muster_core::policy::{DeskGrant, DeskPolicy, DesktopPairing, LocalPolicy, TargetState};
use muster_core::{DeviceId, DeviceKind};
use muster_desk::shim::{Access, InputPermissions, PermissionRequest};
use muster_proto::v1::{self, desk_request::Op};
use muster_rpc::EventSink;

use crate::blackout::Blackout;
use crate::locked_use::Owner;
use crate::{Daemon, Error};
use store::DeskStore;

/// The desk lease generation and the desk's write lock.
#[derive(Default)]
pub(crate) struct Desk {
    /// Every desk policy write bumps it, so a lease resolved before the
    /// write no longer matches, as the remote desktop's grant generation
    /// does.
    generation: AtomicU64,
    /// Held across a whole desk write: the policy entry and the kv records
    /// that go with it.
    edits: Mutex<()>,
    /// The run register's `active` as the desk engine holds it; false while
    /// no desk service runs.
    run_active: AtomicBool,
    /// The running `desk.v1` service, if any.
    service: Mutex<Option<Arc<service::DeskService>>>,
    /// Held while a service starts or stops, so a new engine never runs
    /// beside the one it replaces.
    lifecycle: tokio::sync::Mutex<()>,
    /// This Mac's session signals, which the signals thread writes and the
    /// macOS adapter's service reads (ADR 0017). Off macOS nothing reads it.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    feed: Arc<session::Feed>,
    /// The Mac this Mac shares keyboard and mouse with now, as the desk
    /// engine publishes it for the update deferral (ADR 0017).
    sharing: Mutex<Option<DeviceId>>,
    /// What the Flowbar guard lists processes with (ADR 0017).
    processes: Mutex<Processes>,
    /// Flowbar's Universal Control ran at the last look while this Mac's
    /// owner never chose to share: sharing reads off until it ends, with
    /// nothing written (ADR 0017, [`flowbar::hold`]).
    held: AtomicBool,
    /// Every `--interface` write bumps it, even of the same value; the desk
    /// engine then forgets the bindings it learned (ADR 0017).
    interface_writes: AtomicU64,
}

/// The Flowbar guard's process lister; none by default.
struct Processes(Arc<dyn flowbar::ProcessLister>);

impl Default for Processes {
    fn default() -> Processes {
        Processes(Arc::new(flowbar::NoProcesses))
    }
}

/// One desk write in progress. The kv writers in [`store`] take it, so
/// their read-modify-writes never interleave with another write's.
pub(crate) struct Edit<'a>(#[allow(dead_code)] MutexGuard<'a, ()>);

impl Desk {
    /// The desk with the session feed the signals thread writes.
    pub(crate) fn with_feed(feed: Arc<session::Feed>) -> Desk {
        Desk {
            feed,
            ..Desk::default()
        }
    }

    /// Waits for any other desk write to finish. The lock guards no data,
    /// so a write that panicked leaves nothing to distrust.
    pub(crate) fn edit(&self) -> Edit<'_> {
        Edit(self.edits.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Bumps the generation and returns the new one.
    fn changed(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::AcqRel) + 1
    }

    #[cfg(test)]
    pub(crate) fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    /// This Mac's run register. While no desk service runs this Mac never
    /// takes part, so keyboard, pointer placement and clipboard are refused.
    fn run_active(&self) -> bool {
        self.run_active.load(Ordering::Acquire)
    }

    pub(crate) fn set_run_active(&self, active: bool) {
        self.run_active.store(active, Ordering::Release);
    }

    pub(crate) fn service(&self) -> Option<Arc<service::DeskService>> {
        self.service
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn replace_service(
        &self,
        next: Option<Arc<service::DeskService>>,
    ) -> Option<Arc<service::DeskService>> {
        std::mem::replace(
            &mut *self.service.lock().unwrap_or_else(PoisonError::into_inner),
            next,
        )
    }

    /// Whether `DeviceInfo.services` lists `desk.v1`: while the service runs
    /// with the macOS input adapter (ADR 0017), or with a ready fake adapter
    /// under test.
    pub(crate) fn advertises(&self) -> bool {
        self.service().is_some_and(|s| s.advertises())
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn feed(&self) -> Arc<session::Feed> {
        self.feed.clone()
    }

    /// The Mac this Mac shares keyboard and mouse with now (ADR 0017): the
    /// Mac its own input is on, or the visitor here whose input was seen
    /// in the last five minutes. While there is one, unattended updates
    /// wait (extending archived ADR 0417's deferral set).
    pub(crate) fn sharing_with(&self) -> Option<DeviceId> {
        *self.sharing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn set_sharing(&self, peer: Option<DeviceId>) {
        *self.sharing.lock().unwrap_or_else(PoisonError::into_inner) = peer;
    }

    pub(crate) fn processes(&self) -> Arc<dyn flowbar::ProcessLister> {
        self.processes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .0
            .clone()
    }

    pub(crate) fn set_processes(&self, lister: Arc<dyn flowbar::ProcessLister>) {
        self.processes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .0 = lister;
    }

    /// Whether Flowbar's Universal Control holds a default the owner never
    /// chose off (ADR 0017).
    pub(crate) fn held(&self) -> bool {
        self.held.load(Ordering::Acquire)
    }

    /// Sets the hold; whether it changed.
    fn set_held(&self, held: bool) -> bool {
        self.held.swap(held, Ordering::AcqRel) != held
    }

    /// How many `--interface` writes this run of musterd has seen (ADR
    /// 0017).
    pub(crate) fn interface_writes(&self) -> u64 {
        self.interface_writes.load(Ordering::Acquire)
    }

    /// The input permissions as the running adapter last read them for
    /// musterd itself (R102); `None` without a desk service.
    pub(crate) fn permissions(&self) -> Option<InputPermissions> {
        self.service()?.reach().permissions()
    }
}

/// A permission as `DeviceState` shows it: "granted" or "missing" on macOS
/// once the adapter read it, "" otherwise (ADR 0017).
pub(crate) fn device_permission(
    daemon: &Daemon,
    access: fn(&InputPermissions) -> Access,
) -> String {
    if !cfg!(target_os = "macos") {
        return String::new();
    }
    match daemon.desk.permissions().map(|p| access(&p)) {
        None => String::new(),
        Some(Access::Granted) => "granted".into(),
        Some(Access::Denied | Access::NotDetermined) => "missing".into(),
    }
}

/// The name a Mac has in this network, for display text.
pub(crate) fn member_name(daemon: &Daemon, peer: &DeviceId) -> String {
    daemon
        .roster()
        .read()
        .unwrap()
        .state()
        .active(peer)
        .map(|member| member.record.name.clone())
        .unwrap_or_else(|| peer.short())
}

/// The will-sleep hook (ADR 0017): everything injected on this Mac is
/// released before the sleep is acknowledged. Runs on the hook thread.
#[cfg(target_os = "macos")]
pub(crate) fn will_sleep(daemon: &Daemon) {
    if let Some(service) = daemon.desk.service() {
        service.reach().will_sleep();
    }
}

/// Starts the `desk.v1` service with the adapter `spec` names, replacing a
/// running one. The running one stops first: its engine's last writes (the
/// document, the inventories, the run register's flag) land, and its engine
/// thread destroys its handle, before the new engine reads the store, and
/// never after it starts.
pub(crate) async fn start_service(
    daemon: &Arc<Daemon>,
    spec: adapter::Spec,
    launcher: Option<Arc<dyn clip::Launcher>>,
) -> service::DeskHandle {
    let _lifecycle = daemon.desk.lifecycle.lock().await;
    if let Some(previous) = daemon.desk.replace_service(None) {
        previous.stop();
        previous.stopped().await;
    }
    let service = service::DeskService::start(daemon, spec, launcher).await;
    daemon.desk.replace_service(Some(service.clone()));
    service::DeskHandle::new(service)
}

/// Stops the `desk.v1` service; its links close and this Mac stops
/// advertising it.
pub(crate) async fn stop_service(daemon: &Daemon) {
    let _lifecycle = daemon.desk.lifecycle.lock().await;
    if let Some(service) = daemon.desk.replace_service(None) {
        service.stop();
        service.stopped().await;
    }
    daemon.desk.set_run_active(false);
    daemon.desk.set_sharing(None);
    // No guard watches a Flowbar hold without the service; the next one
    // looks again at once (ADR 0017).
    daemon.desk.set_held(false);
}

/// Whether the privacy cover, Locked Use or the blackout is up. Any of them
/// keeps the desk out of this Mac.
pub(crate) fn covered(daemon: &Daemon) -> bool {
    covered_by(
        daemon.covered(),
        &daemon.locked_use,
        daemon.blackout.as_ref(),
    )
}

/// [`covered`] from its parts: the privacy cover, Locked Use (open, or
/// being changed) and the blackout the owner asked for.
pub(crate) fn covered_by(cover: bool, locked_use: &Owner, blackout: Option<&Blackout>) -> bool {
    cover || locked_use.active() || blackout.is_some_and(Blackout::enabled)
}

/// This Mac as authorization sees it, with the screen `locked` as the caller
/// judges it. Every `authorize` call in musterd builds its target here, so a
/// desk right never sees a stale `covered` or a missing host.
pub(crate) fn target(daemon: &Daemon, locked: bool) -> TargetState {
    TargetState {
        locked,
        covered: covered(daemon),
        host: Some(daemon.device_id()),
        run_active: daemon.desk.run_active(),
        held: daemon.desk.held(),
    }
}

/// Whether this Mac shares keyboard and mouse now: the owner's switch, a
/// stop, and Flowbar's hold of a default never chosen (ADR 0017). No
/// reader in musterd looks at the stored switch alone: it asks here,
/// through [`target`], or with [`Desk::held`] under its own policy lock.
pub(crate) fn shares(daemon: &Daemon) -> bool {
    daemon
        .policy()
        .read()
        .unwrap()
        .desk
        .shares(daemon.desk.held())
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// The desk policy as the wire shows it: no pairing binding. `enabled` is
/// whether this Mac shares now; while Flowbar's Universal Control holds a
/// default (`held`), it reads off with `stopped_reason` "flowbar" for as
/// long as the hold lasts (ADR 0017).
pub(crate) fn view(desk: &DeskPolicy, held: bool) -> v1::DeskPolicy {
    let held = held && desk.sharing.is_none() && desk.enabled();
    let stopped_reason = if held {
        flowbar::STOPPED_REASON.to_string()
    } else {
        desk.stopped_reason.clone().unwrap_or_default()
    };
    v1::DeskPolicy {
        enabled: desk.shares(held),
        enabled_by_default: desk.sharing.is_none(),
        lock_source: desk.lock_source.map(|id| id.to_hex()).unwrap_or_default(),
        follow_desk_locks: desk.follow_desk_locks,
        allow_relay: desk.allow_relay,
        grants: desk
            .grants
            .iter()
            .map(|(peer, grant)| v1::DeskGrant {
                device_id: peer.to_hex(),
                share: grant.share,
            })
            .collect(),
        stopped_reason,
        interface: desk.interface_choice().to_string(),
        clipboard_notice: desk.clipboard_notice,
    }
}

/// Reads what earlier builds stored, once at daemon start, and stores
/// `policy` in the new form so the next start reads it as written.
///
/// - Builds before archived ADR 0450 stored the switch as `enabled`, which started
///   off and was written on every save. [`DeskPolicy`] reads it when the
///   policy loads; this logs what that reading gave.
/// - Builds before archived ADR 0455 stored `send_clipboard` and three rights per
///   entry. [`DeskPolicy`] reads each entry's share from its
///   keyboard-and-mouse right and drops `send_clipboard`, and sets
///   `clipboard_notice` when that starts the clipboard going to or from a
///   shared Mac; this logs one line for it.
pub(crate) fn note_stored_policy(
    store: &muster_store::Store,
    policy: &LocalPolicy,
) -> Result<(), Error> {
    let Some(bytes) = store.meta("policy")? else {
        return Ok(());
    };
    let stored = serde_json::from_slice::<serde_json::Value>(&bytes).ok();
    let Some(stored) = stored
        .as_ref()
        .and_then(|stored| stored.get("desk"))
        .and_then(serde_json::Value::as_object)
    else {
        return Ok(());
    };
    let old_switch = stored.contains_key("enabled") && !stored.contains_key("sharing");
    let old_rights = stored.contains_key("send_clipboard")
        || stored
            .get("grants")
            .and_then(serde_json::Value::as_object)
            .is_some_and(|grants| grants.values().any(split_rights));
    if !old_switch && !old_rights {
        return Ok(());
    }
    let desk = &policy.desk;
    if old_switch {
        if let Some(reason) = &desk.stopped_reason {
            log::info!(
                "desk: keyboard and mouse sharing stays stopped ({reason}) until it is turned on (ADR 0017)"
            );
        } else if desk.sharing == Some(false) {
            log::info!(
                "desk: keyboard and mouse sharing stays off: it was off with Macs added; `muster desk sharing on` turns it on (ADR 0017)"
            );
        } else {
            log::info!(
                "desk: keyboard and mouse sharing is on by default now; `muster desk sharing off` keeps it off (ADR 0017)"
            );
        }
    }
    if old_rights {
        let shared = desk.grants.values().filter(|grant| grant.share).count();
        log::info!(
            "desk: one right per Mac now, and the clipboard follows sharing (ADR 0017): {shared} of {} Macs shared{}; `muster desk sharing off` stops all of it",
            desk.grants.len(),
            if desk.clipboard_notice {
                ", the clipboard newly among them"
            } else {
                ""
            },
        );
    }
    store.set_policy(policy)?;
    Ok(())
}

/// A stored entry from before archived ADR 0455 whose clipboard or displays right
/// differed from its keyboard-and-mouse right.
fn split_rights(grant: &serde_json::Value) -> bool {
    let right = |key: &str| grant.get(key).and_then(serde_json::Value::as_bool) == Some(true);
    right("clipboard") != right("input") || right("displays") != right("input")
}

/// The status from the policy and the kv records alone: what holds whether
/// or not the desk service runs ([`full_status`] adds the engine's half).
pub(crate) fn status(daemon: &Daemon) -> Result<v1::DeskStatus, Error> {
    let kv = DeskStore::new(daemon.store());
    let mut invites: Vec<_> = kv.invites(now_ms())?.into_iter().collect();
    invites.sort_by_key(|(peer, invite)| (invite.received_unix_ms, *peer));
    Ok(v1::DeskStatus {
        policy: Some(view(
            &daemon.policy().read().unwrap().desk,
            daemon.desk.held(),
        )),
        invites: invites
            .into_iter()
            .map(|(peer, invite)| v1::DeskInvite {
                device_id: peer.to_hex(),
                received_unix_ms: invite.received_unix_ms,
                expires_unix_ms: invite.expires_unix_ms(),
            })
            .collect(),
        color_slots: kv
            .color_slots()?
            .into_iter()
            .map(|(peer, slot)| (peer.to_hex(), slot))
            .collect(),
        ..v1::DeskStatus::default()
    })
}

/// `DeskStatus` with the running engine's mode, reasons, peers,
/// document and crossings (ADR 0017), and its diagnostics when asked
/// (one-shot answers only). With no desk service the mode is `OFF`.
pub(crate) async fn full_status(
    daemon: &Daemon,
    diagnostics: bool,
) -> Result<v1::DeskStatus, Error> {
    let mut status = status(daemon)?;
    if let Some(service) = daemon.desk.service() {
        let engine = service
            .ask(|reply| service::Command::Status { diagnostics, reply })
            .await;
        if let Some(engine) = engine {
            status.mode = engine.mode as i32;
            status.reasons = engine.reasons;
            status.peers = engine.peers;
            status.doc = engine.doc;
            status.permissions = engine.permissions;
            status.diagnostics = engine.diagnostics;
            status.interfaces = engine.interfaces;
            status.sending_to = engine.sending_to;
            status.visitor = engine.visitor;
            status.end = engine.end;
        }
    }
    Ok(status)
}

/// Streams the status on every change until the caller cancels.
pub(crate) async fn watch(daemon: &Daemon, events: &EventSink) -> Result<(), Error> {
    let mut changes = daemon.subscribe_changes();
    let mut last = None;
    loop {
        let status = full_status(daemon, false).await?;
        // An invite expiring changes the status without any write.
        let expiry = status
            .invites
            .iter()
            .map(|invite| invite.expires_unix_ms)
            .min()
            .map(|at| Duration::from_millis(at.saturating_sub(now_ms()).max(1)));
        if last.as_ref() != Some(&status) {
            events.send(v1::event::Ev::Desk(status.clone())).await?;
            last = Some(status);
        }
        tokio::select! {
            _ = events.cancelled().cancelled() => break,
            _ = tokio::time::sleep(expiry.unwrap_or_default()), if expiry.is_some() => {}
            r = changes.recv() => {
                if matches!(r, Err(tokio::sync::broadcast::error::RecvError::Closed)) {
                    break;
                }
            }
        }
    }
    Ok(())
}

/// One of the local owner's requests other than `Watch`: the writes go
/// through [`apply`]; Take Back, Resume, Apply, Place and the diagnostics
/// reset are the running engine's, and a permission request the adapter's. An
/// `AddMember` also sends the Mac an `Invite` (§6.5). A `false` release,
/// resume or reset asks nothing. Turning sharing on and Resume are refused
/// while Flowbar's Universal Control is connected ([`flowbar`]).
pub(crate) async fn request(daemon: &Daemon, op: Op) -> Result<(), Error> {
    match op {
        Op::Release(false) | Op::Resume(false) | Op::ResetDiagnostics(false) => {}
        Op::Release(true) => {
            running(daemon)?
                .ask(service::Command::Release)
                .await
                .ok_or_else(stopped)?;
        }
        Op::SetEnabled(true) => {
            flowbar::refuse_if_live(daemon).await?;
            apply(daemon, Op::SetEnabled(true))?;
        }
        Op::RequestPermission(which) => {
            request_permission(daemon, permission_request(which)?).await?;
        }
        Op::Resume(true) => {
            flowbar::refuse_if_live(daemon).await?;
            running(daemon)?
                .ask(service::Command::Resume)
                .await
                .ok_or_else(stopped)??;
        }
        Op::ResetDiagnostics(true) => {
            running(daemon)?
                .ask(service::Command::ResetDiagnostics)
                .await
                .ok_or_else(stopped)?;
        }
        Op::ApplyLayout(layout) => {
            let tiles = layout
                .tiles
                .iter()
                .map(tile)
                .collect::<Result<Vec<_>, Error>>()?;
            let base = layout
                .base
                .as_ref()
                .map(|base| {
                    Ok::<_, Error>(muster_desk::Stamp {
                        lamport: base.lamport,
                        author: device(&base.author)?,
                    })
                })
                .transpose()?;
            let force = layout.force;
            running(daemon)?
                .ask(|reply| service::Command::ApplyLayout {
                    tiles,
                    base,
                    force,
                    reply,
                })
                .await
                .ok_or_else(stopped)??;
        }
        Op::Place(place) => {
            let moved = device(&place.device_id)?;
            let of = device(&place.of)?;
            let side = side(place.side)?;
            running(daemon)?
                .ask(|reply| service::Command::Place {
                    device: moved,
                    side,
                    of,
                    reply,
                })
                .await
                .ok_or_else(stopped)??;
        }
        Op::AddMember(grant) => {
            let peer = device(&grant.device_id)?;
            apply(daemon, Op::AddMember(grant))?;
            if let Some(service) = daemon.desk.service() {
                service
                    .ask(|reply| service::Command::Invite { peer, reply })
                    .await;
            }
        }
        op => apply(daemon, op)?,
    }
    Ok(())
}

fn running(daemon: &Daemon) -> Result<Arc<service::DeskService>, Error> {
    daemon.desk.service().ok_or_else(stopped)
}

/// The input-spec `mi_request` value of `DeskRequest.request_permission`.
fn permission_request(which: u32) -> Result<PermissionRequest, Error> {
    Ok(match which {
        0 => PermissionRequest::Accessibility,
        1 => PermissionRequest::InputMonitoring,
        2 => PermissionRequest::ListenEvent,
        3 => PermissionRequest::PostEvent,
        _ => {
            return Err(Error::Invalid(muster_agent::display!(
                daemon_errors::NO_INPUT_PERMISSION_NUMBERED,
                which = which
            )));
        }
    })
}

/// One prompt for one grant, asked by musterd for itself on the owner's
/// explicit action (R79, R105), then the values re-read. The running
/// adapter asks: on macOS its engine thread.
pub(crate) async fn request_permission(
    daemon: &Daemon,
    which: PermissionRequest,
) -> Result<InputPermissions, Error> {
    let service = running(daemon)?;
    let after = tokio::task::spawn_blocking(move || service.reach().request(which))
        .await
        .map_err(|error| Error::Unavailable(error.to_string().into()))??;
    log::info!("desk: {which:?} requested");
    let _ = daemon.changed.send(());
    Ok(after)
}

fn stopped() -> Error {
    Error::Unavailable(muster_agent::display!(
        daemon_errors::DESK_SERVICE_NOT_RUNNING_MAC
    ))
}

/// The side of `DeskRequest.place` (ADR 0017).
fn side(value: i32) -> Result<muster_desk::arrange::Side, Error> {
    use muster_desk::arrange::Side;
    match v1::DeskSide::try_from(value) {
        Ok(v1::DeskSide::Right) => Ok(Side::Right),
        Ok(v1::DeskSide::Left) => Ok(Side::Left),
        Ok(v1::DeskSide::Above) => Ok(Side::Above),
        Ok(v1::DeskSide::Below) => Ok(Side::Below),
        Ok(v1::DeskSide::Unknown) | Err(_) => Err(Error::Invalid(muster_agent::display!(
            daemon_errors::NO_PLACEMENT_SIDE_NUMBERED,
            value = value
        ))),
    }
}

/// A tile of an Apply, in desk coordinates.
fn tile(tile: &v1::DeskTile) -> Result<muster_desk::Tile, Error> {
    let frame = tile
        .frame
        .as_ref()
        .ok_or_else(|| Error::Invalid(muster_agent::display!(daemon_errors::TILE_HAS_NO_FRAME)))?;
    Ok(muster_desk::Tile {
        device: device(&tile.device_id)?,
        uuid: tile.uuid.clone(),
        frame: muster_desk::Rect::new(frame.x, frame.y, frame.width, frame.height),
    })
}

/// One of the local owner's writes. `Watch` is the caller's. The whole
/// operation holds the desk's write lock, so the checks it makes still hold
/// when it writes.
pub(crate) fn apply(daemon: &Daemon, op: Op) -> Result<(), Error> {
    let edit = daemon.desk.edit();
    let kv = DeskStore::new(daemon.store());
    let edited = match op {
        Op::Watch(_) => {
            return Err(Error::Invalid(muster_agent::display!(
                daemon_errors::WATCH_NOT_WRITE
            )));
        }
        Op::Release(_)
        | Op::Resume(_)
        | Op::ApplyLayout(_)
        | Op::Place(_)
        | Op::ResetDiagnostics(_)
        | Op::RequestPermission(_) => {
            return Err(Error::Invalid(muster_agent::display!(
                daemon_errors::DESK_ENGINE_ANSWERS_REQUEST
            )));
        }
        // The owner's choice (ADR 0017): an off on a Mac sharing by default
        // is written, and either choice clears a stop that came by itself
        // (§5.9).
        Op::SetEnabled(on) => write(daemon, |desk| Ok(desk.choose(on)))?,
        Op::SetOptions(options) => {
            // Checked before anything is written (ADR 0017).
            let interface = options
                .interface
                .as_deref()
                .map(parse_interface)
                .transpose()?;
            let edited = write(daemon, |desk| {
                let mut edited = false;
                if let Some(value) = &options.lock_source {
                    let source = if value.is_empty() {
                        None
                    } else {
                        let id = device(value)?;
                        if id != daemon.device_id() && !desk.shared_with(&id) {
                            return Err(Error::Invalid(muster_agent::display!(
                                daemon_errors::DEVICE_HAS_NOT_ADDED
                            )));
                        }
                        Some(id)
                    };
                    edited |=
                        desk.lock_source != source || desk.follow_desk_locks != source.is_some();
                    desk.lock_source = source;
                    desk.follow_desk_locks = source.is_some();
                } else if let Some(on) = options.follow_desk_locks {
                    edited |= desk.follow_desk_locks != on;
                    desk.follow_desk_locks = on;
                }
                if let Some(on) = options.allow_relay {
                    edited |= desk.allow_relay != on;
                    desk.allow_relay = on;
                }
                // There is no `send_clipboard` any more: the clipboard
                // follows sharing (ADR 0017), and an older CLI's field is
                // dropped as unknown when the request is decoded.
                if let Some(interface) = &interface {
                    edited |= desk.set_interface(interface);
                }
                Ok(edited)
            })?;
            // Any `--interface` write, even of the same value, forgets what
            // this Mac learned; the desk engine then offers a new run token,
            // which tells every peer to forget too (ADR 0017).
            if interface.is_some() {
                daemon.desk.interface_writes.fetch_add(1, Ordering::AcqRel);
                log::info!(
                    "desk: interface set to {}; learned bindings forgotten",
                    daemon.policy().read().unwrap().desk.interface_choice()
                );
            }
            edited || interface.is_some()
        }
        Op::AddMember(grant) => {
            let peer = device(&grant.device_id)?;
            let pairing = candidate(daemon, peer)?;
            let granted = write(daemon, |desk| {
                Ok(upsert(desk, peer, rights(&grant, pairing)))
            })?;
            let (_, coloured) = kv.assign_color_slot(&edit, peer)?;
            // Adding the Mac answers its invite, if it sent one.
            let answered = kv.take_invite(&edit, peer, now_ms())?;
            granted || coloured || answered
        }
        Op::AcceptInvite(grant) => {
            let peer = device(&grant.device_id)?;
            let pairing = candidate(daemon, peer)?;
            if !kv.invites(now_ms())?.contains_key(&peer) {
                return Err(Error::NotFound(muster_agent::display!(
                    daemon_errors::NO_PENDING_INVITE_FROM_DEVICE
                )));
            }
            // Only the inviting Mac: the other Macs it shares with stay out
            // until this Mac's owner adds them one by one.
            write(daemon, |desk| {
                Ok(upsert(desk, peer, rights(&grant, pairing)))
            })?;
            kv.assign_color_slot(&edit, peer)?;
            kv.take_invite(&edit, peer, now_ms())?;
            // The invite is gone, whatever the entry was.
            true
        }
        Op::SetRights(grant) => {
            let peer = device(&grant.device_id)?;
            write(daemon, |desk| {
                let entry = desk.grants.get_mut(&peer).ok_or_else(|| {
                    Error::NotFound(muster_agent::display!(daemon_errors::DEVICE_HAS_NOT_ADDED))
                })?;
                // The pairing stays the one the entry was added under.
                let next = rights(&grant, entry.pairing);
                let edited = *entry != next;
                *entry = next;
                if !next.share && desk.lock_source == Some(peer) {
                    desk.lock_source = None;
                    desk.follow_desk_locks = false;
                }
                Ok(edited)
            })?
        }
        Op::RemoveMember(id) => {
            let peer = device(&id)?;
            let removed = write(daemon, |desk| {
                if desk.lock_source == Some(peer) {
                    desk.lock_source = None;
                    desk.follow_desk_locks = false;
                }
                Ok(desk.grants.remove(&peer).is_some())
            })?;
            let released = kv.release_color_slot(&edit, peer)?;
            removed || released
        }
        Op::DeclineInvite(id) => kv.take_invite(&edit, device(&id)?, now_ms())?,
        // The owner saw the one-time notice (ADR 0017); `false` asks nothing.
        Op::DismissClipboardNotice(dismissed) => {
            dismissed
                && write(daemon, |desk| {
                    Ok(std::mem::take(&mut desk.clipboard_notice))
                })?
        }
    };
    drop(edit);
    if edited {
        let _ = daemon.changed.send(());
    }
    Ok(())
}

/// Stores `next` as `peer`'s entry, answering whether that changed it. An
/// identical entry, the same rights under the same pairing, is no write.
fn upsert(desk: &mut DeskPolicy, peer: DeviceId, next: DeskGrant) -> bool {
    if desk.lock_source == Some(peer)
        && (!next.share
            || desk
                .grants
                .get(&peer)
                .is_none_or(|old| old.pairing != next.pairing))
    {
        desk.lock_source = None;
        desk.follow_desk_locks = false;
    }
    desk.grants.insert(peer, next) != Some(next)
}

fn device(hex: &str) -> Result<DeviceId, Error> {
    DeviceId::from_hex(hex).map_err(|e| Error::Invalid(e.to_string().into()))
}

/// `DeskOptions.interface` in the form the policy stores (ADR 0017):
/// `vnet` is `peerlink`, and a BSD name stays as typed.
fn parse_interface(text: &str) -> Result<String, Error> {
    muster_net::lane::LaneBinding::parse(text)
        .map(|binding| binding.to_string())
        .ok_or_else(|| {
            Error::Invalid(muster_agent::display!(
                daemon_errors::NO_INTERFACE,
                text = format!("{text:?}")
            ))
        })
}

/// The entry a request stores (ADR 0017). `share` is field 2, an older
/// client's `input`, so its `--no-input` is never widened, and its
/// separate clipboard and displays rights are dropped as unknown.
fn rights(grant: &v1::DeskGrant, pairing: DesktopPairing) -> DeskGrant {
    DeskGrant {
        share: grant.share,
        pairing,
    }
}

/// The pairing an entry for `peer` is bound to. Only another active desktop
/// of this network can be a desk member: never a phone, a controlled-only
/// device or this Mac itself.
fn candidate(daemon: &Daemon, peer: DeviceId) -> Result<DesktopPairing, Error> {
    let roster = daemon.roster().read().unwrap();
    let state = roster.state();
    let member = state
        .active(&peer)
        .ok_or_else(|| Error::NotFound(muster_agent::display!(daemon_errors::NOT_ACTIVE_MEMBER)))?;
    if member.record.kind != DeviceKind::Desktop {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::ONLY_PAIRED_DESKTOP_CAN_SHARE_KEYBOARD
        )));
    }
    DesktopPairing::current(state, daemon.device_id(), peer).ok_or_else(|| {
        Error::Invalid(muster_agent::display!(
            daemon_errors::DEVICE_CANNOT_ADD_ITSELF
        ))
    })
}

/// Applies `edit` to the desk policy and, when it changed something,
/// persists the whole policy and bumps the lease generation. The caller
/// holds the desk's write lock and tells watchers once its other records
/// are written too.
fn write(
    daemon: &Daemon,
    edit: impl FnOnce(&mut DeskPolicy) -> Result<bool, Error>,
) -> Result<bool, Error> {
    let mut current = daemon.policy().write().unwrap();
    let mut next = current.clone();
    if !edit(&mut next.desk)? {
        return Ok(false);
    }
    daemon.store().set_policy(&next)?;
    *current = next;
    drop(current);
    let generation = daemon.desk.changed();
    log::info!("desk grants changed; lease generation {generation}");
    Ok(true)
}

#[cfg(test)]
mod tests;
