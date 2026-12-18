//! Sharing this Mac's keyboard and mouse, and the clipboard, with the other
//! Macs (ADR 0017): the desk watch on this Mac's daemon, the panel
//! and Settings view (`DeskView`), its attention rows, and what the menu bar
//! icon and Quit show.
//!
//! musterd sends codes; every line a person reads is decided here. One
//! switch shares keyboard and mouse and the clipboard with every shared Mac,
//! and each added Mac has one share right that, when off, stops both
//! directions (ADR 0017). Grants stay receiver-owned: app-core writes only
//! this Mac's entries, and an invite only asks.

mod access;
mod arrangement;
mod permissions;
#[cfg(test)]
mod tests;

pub(super) use arrangement::applied;

use std::collections::HashSet;

use super::menu_bar::{AttentionItem, DISMISS, RESTART_SERVICE};
use super::*;
use crate::state::Watch;
use muster_proto::app::{
    AccessState, ActionRole, AttentionKind, MenuBarMode, PermissionState, Presence, Presentation,
    SettingsSection, Tone,
};
use muster_proto::v1::{DeskMode, DeskReason, desk_request::Op};

/// The row key of `DeskView`'s own actions.
pub(crate) const KEY: &str = "desk";
const PREFIX: &str = "desk.";
const MEMBER: &str = "desk.member.";
const CANDIDATE: &str = "desk.candidate.";
const TILE: &str = "desk.tile.";
const PERMISSION: &str = "desk.permission.";
const INVITE: &str = "desk.invite.";
const INTERRUPTED_ROW: &str = "desk.interrupted";
const ENDED: &str = "desk.ended.";
/// A stop another Mac's release chord delivered, keyed by the stopped run.
const ENDED_CHORD: &str = "desk.ended.chord.";
const RELAY: &str = "desk.relay.";
const UPDATE: &str = "desk.update.";
const CLIPBOARD_NOTICE_ROW: &str = "desk.clipboard_notice";

// Action ids a shell sends back in `MenuAction` (protocol literals, ADR 0017
// §2.6). A shell never reads them. `dismiss` and `restart_service` are the
// menu bar's.
pub(crate) const ALLOW: &str = "allow";
pub(crate) const DECLINE: &str = "decline";
pub(crate) const ADD: &str = "add";
pub(crate) const REMOVE: &str = "remove";
pub(crate) const STOP_SHARING: &str = "stop_sharing";
/// The member switch turned on: asks first, then writes the share right.
pub(crate) const SHARE_ON: &str = "share_on";
/// The member switch turned off: written at once.
pub(crate) const SHARE_OFF: &str = "share_off";
pub(crate) const PAUSE_SHARING: &str = "pause_sharing";
pub(crate) const RESUME_SHARING: &str = "resume_sharing";
pub(crate) const TAKE_BACK: &str = "take_back";
pub(crate) const RESUME_DESK: &str = "resume_desk";
pub(crate) const TURN_ON: &str = "turn_on";
pub(crate) const REQUEST: &str = "request";
pub(crate) const OPEN_SETTINGS: &str = "open_settings";
pub(crate) const COPY_PATH: &str = "copy_path";
pub(crate) const FIX: &str = "fix";
pub(crate) const OPEN_MUSTER_SETTINGS: &str = "open_muster_settings";
pub(crate) const MANAGE: &str = "manage";
pub(crate) const ADD_A_MAC: &str = "add_a_mac";
pub(crate) const ADD_DEVICE: &str = "add_device";
/// Opens the arrangement draft (archived ADR 0436 §10).
pub(crate) const ARRANGE: &str = "arrange";

/// The only release chord (ADR 0017), as the person presses it.
pub(crate) const RELEASE_CHORD: &str = "⌃⌥⇧X";
/// Members the panel lists; Settings lists all.
pub(crate) const PANEL_MEMBERS: usize = 4;
/// How long an ended crossing stays in the panel.
const ENDED_FOR_MS: u64 = 10 * 60 * 1000;
/// `DeskPolicy.stopped_reason` while Flowbar's Universal Control holds
/// sharing off, and after sharing stopped by itself.
const FLOWBAR: &str = "flowbar";
/// The longest wait before the watch is opened again.
const REOPEN_CAP: Duration = Duration::from_secs(30);

/// Sharing as this core last heard it, and the watch that keeps it fresh.
#[derive(Default)]
pub(crate) struct Desk {
    /// musterd's last status without its diagnostics; `None` until the
    /// watch answers and again after it ends.
    pub status: Option<v1::DeskStatus>,
    watch: Option<DeskWatch>,
    /// Numbers the watches; an ended or replaced one's messages are dropped.
    epoch: u64,
    /// Numbers the pending reopen; a timer for an older one is dropped.
    retry: u64,
    /// Watches in a row that ended before a status arrived.
    failures: u32,
    /// The wait before the pending reopen, while one is pending.
    pub reopen_in: Option<Duration>,
    /// The last refused write, until the next one succeeds.
    notice: String,
    /// The last Pause Sharing and Quit id whose write answered OK.
    paused_for_quit: u64,
    /// A stop another Mac's release chord delivered (its run, as
    /// [`peer_chord`] names it), and when this core first saw it: the time
    /// of its ended row; 0 for a stop already there when this core first
    /// heard musterd, which shows no row.
    chord: Option<(String, u64)>,
    /// Whether musterd has answered since this core started.
    heard: bool,
    /// The arrangement sheet's draft (archived ADR 0436 §10). It outlives Background
    /// and a closed window; `cancel_all` drops it.
    draft: Option<arrangement::Draft>,
    /// Numbers the drafts.
    drafts: u64,
    /// Every request written, for the tests.
    #[cfg(test)]
    pub sent: Vec<Op>,
}

struct DeskWatch {
    epoch: u64,
    _watch: Watch,
}

impl Desk {
    /// Ends the watch, any pending reopen and the arrangement draft
    /// (`State::cancel_all`).
    pub fn stop(&mut self) {
        self.watch = None;
        self.retry += 1;
        self.reopen_in = None;
        self.draft = None;
    }

    /// The epoch of the open watch.
    pub fn watching(&self) -> Option<u64> {
        self.watch.as_ref().map(|watch| watch.epoch)
    }
}

/// Whether a `MenuAction` belongs here.
pub(super) fn owns(row_key: &str) -> bool {
    row_key == KEY || row_key.starts_with(PREFIX)
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or_default()
}

// ------------------------------------------------------------- the watch

/// Opens the desk watch on this Mac's daemon unless one is held. Only a
/// macOS desktop core watches; it keeps the watch in the background, so the
/// icon follows sharing with every window closed.
pub(super) fn open_watch(state: &mut State, ctx: &Ctx) {
    if !state.menu.supported || state.desk.watch.is_some() {
        return;
    }
    state.desk.epoch += 1;
    state.desk.retry += 1;
    state.desk.reopen_in = None;
    let epoch = state.desk.epoch;
    let (watch, token) = state.new_watch();
    state.desk.watch = Some(DeskWatch {
        epoch,
        _watch: watch,
    });
    let tx = ctx.tx.clone();
    let local = ctx.backend.local();
    tokio::spawn(async move {
        watch_status(&local, &token, epoch, &tx).await;
        // Every way out says so: update reopens a watch that ended by itself
        // and ignores one it replaced or cancelled.
        let _ = tx.send(loop_message(Msg::DeskWatchEnded { epoch }));
    });
}

async fn watch_status(
    local: &Client,
    token: &CancellationToken,
    epoch: u64,
    tx: &mpsc::UnboundedSender<Loop>,
) {
    let request = Req::Desk(v1::DeskRequest {
        op: Some(Op::Watch(true)),
    });
    let mut call = tokio::select! {
        _ = token.cancelled() => return,
        call = local.start(request) => match call {
            Ok(call) => call,
            Err(error) => {
                log::debug!("desk watch: {error}");
                return;
            }
        },
    };
    loop {
        tokio::select! {
            _ = token.cancelled() => {
                call.cancel().await;
                return;
            }
            event = call.events.recv() => match event {
                Some(v1::event::Ev::Desk(status)) => {
                    let msg = Msg::Desk { epoch, status: Box::new(status) };
                    let _ = tx.send(loop_message(msg));
                }
                Some(_) => {}
                None => break,
            }
        }
    }
    tokio::select! {
        _ = token.cancelled() => {}
        answer = call.finish() => match answer {
            Ok(_) => log::debug!("desk watch: ended"),
            Err(error) => log::debug!("desk watch: {error}"),
        },
    }
}

/// A status from the watch.
pub(super) fn msg_status(state: &mut State, epoch: u64, status: v1::DeskStatus) {
    if state.desk.watching() != Some(epoch) {
        return;
    }
    state.desk.failures = 0;
    set_status(state, status);
}

/// The watch ended. Unless it was replaced or cancelled, the view waits
/// for musterd again and the watch reopens after 2 s, 4 s, then doubling
/// up to 30 s.
pub(super) fn watch_ended(state: &mut State, ctx: &Ctx, epoch: u64) {
    if state.desk.watching() != Some(epoch) {
        return;
    }
    state.desk.watch = None;
    state.desk.status = None;
    if !state.menu.supported {
        return;
    }
    let delay = backoff(state.desk.failures);
    state.desk.failures = state.desk.failures.saturating_add(1);
    state.desk.retry += 1;
    state.desk.reopen_in = Some(delay);
    let retry = state.desk.retry;
    let tx = ctx.tx.clone();
    tokio::spawn(async move {
        tokio::time::sleep(delay).await;
        let _ = tx.send(loop_message(Msg::DeskWatchRetry { retry }));
    });
}

/// The reopen timer fired.
pub(super) fn retry(state: &mut State, ctx: &Ctx, retry: u64) {
    if retry == state.desk.retry {
        open_watch(state, ctx);
    }
}

/// musterd answered DeviceInfo: a missing watch opens now, not at its timer.
pub(super) fn daemon_answered(state: &mut State, ctx: &Ctx) {
    open_watch(state, ctx);
}

pub(super) fn backoff(failures: u32) -> Duration {
    Duration::from_secs(2u64 << failures.min(4)).min(REOPEN_CAP)
}

/// A write's answer: a refusal shows until the next success, never only as
/// a toast, and the status is kept as [`answer_status`] allows.
pub(super) fn msg_answer(
    state: &mut State,
    op: &'static str,
    quit: u64,
    result: Result<Box<v1::DeskStatus>, Error>,
) {
    match result {
        Ok(status) => {
            state.desk.notice.clear();
            if quit != 0 {
                state.desk.paused_for_quit = quit;
            }
            answer_status(state, *status);
        }
        Err(error) => {
            log::debug!("desk {op}: {error}");
            state.desk.notice = t!(desk::WRITE_FAILED, error = error.shown());
        }
    }
}

/// The status a write's answer carries. While the watch is open and has
/// delivered a status, the watch is the only source: `DeskStatus` has no
/// revision, and musterd answers a write from the request's task while the
/// watch sends from its own, so the answer can arrive after a newer watch
/// event and would bring an older state back (archived ADR 0436 §4). A change a
/// write makes wakes the watch, which then carries it. Without a watch, or
/// before its first status, the answer is the newest status there is.
fn answer_status(state: &mut State, status: v1::DeskStatus) {
    if state.desk.watching().is_none() || state.desk.status.is_none() {
        set_status(state, status);
    }
}

fn set_status(state: &mut State, mut status: v1::DeskStatus) {
    // Diagnostics are never projected.
    status.diagnostics = None;
    let now = now_ms();
    let heard = std::mem::replace(&mut state.desk.heard, true);
    let seen = state.desk.chord.take();
    state.desk.chord = peer_chord(&status).map(|run| match seen {
        Some((key, at)) if key == run => (key, at),
        // Already stopped when this core first heard musterd, as after a
        // relaunch: old news. The status line says it; no row reappears.
        _ if !heard => (run, 0),
        _ => (run, now),
    });
    state.desk.status = Some(status);
    arrangement::follow(state);
    // A dismissal lasts until its condition is known to have ended: the
    // next interruption, relay path or update shows again. A row that does
    // not show now only because its facts are not known yet (a Mac's
    // services arrive with its DeviceInfo, after the first status; a path
    // once it links), or because sharing with that Mac is off for now,
    // keeps its dismissal.
    let live: HashSet<String> = rows(state, now).into_iter().map(|r| r.row.key).collect();
    let held = undecided(state);
    state
        .menu
        .dismissed
        .retain(|key| !key.starts_with(PREFIX) || live.contains(key) || held.contains(key));
}

/// The relay and update rows of added Macs whose condition may still hold
/// although the row does not show: their dismissals stay.
fn undecided(state: &State) -> HashSet<String> {
    let Some(status) = &state.desk.status else {
        return HashSet::new();
    };
    let policy = policy(status);
    let mut keys = HashSet::new();
    for grant in &policy.grants {
        let id = grant.device_id.as_str();
        let peer = status.peers.iter().find(|p| p.device_id == id);
        let incompatible = peer.is_some_and(|p| p.incompatible);
        if incompatible || speaks_desk(state, id) != Some(true) {
            keys.insert(format!("{UPDATE}{id}"));
        }
        let relay_over = peer.is_some_and(|p| {
            let linked = p.linked_out || p.linked_in;
            let relay_allowed =
                policy.allow_relay && p.rights_for_you.as_ref().is_some_and(|r| r.relay);
            linked
                && match p.path() {
                    v1::DeskPath::Direct => true,
                    v1::DeskPath::Relay => relay_allowed,
                    v1::DeskPath::Unknown => false,
                }
        });
        if !relay_over {
            keys.insert(format!("{RELAY}{id}"));
        }
    }
    keys
}

/// The stopped run, if another Mac's release chord stopped it: its stamp
/// and epoch name it.
fn peer_chord(status: &v1::DeskStatus) -> Option<String> {
    let run = status.doc.as_ref()?.run.as_ref()?;
    let chord = !run.active && run.reason() == DeskReason::Chord && !run.delivered_by.is_empty();
    chord.then(|| {
        let stamp = run.stamp.clone().unwrap_or_default();
        format!("{}/{}/{}", stamp.lamport, stamp.author, run.epoch)
    })
}

// ------------------------------------------------------------- writes

fn write(state: &mut State, ctx: &Ctx, op: Op, quit: u64) {
    let what = match &op {
        Op::SetEnabled(_) => "set_enabled",
        Op::AddMember(_) => "add_member",
        Op::SetRights(_) => "set_rights",
        Op::RemoveMember(_) => "remove_member",
        Op::AcceptInvite(_) => "accept_invite",
        Op::DeclineInvite(_) => "decline_invite",
        Op::Release(_) => "release",
        Op::Resume(_) => "resume",
        Op::SetOptions(_) => "set_options",
        Op::Place(_) => "place",
        Op::RequestPermission(_) => "request_permission",
        Op::DismissClipboardNotice(_) => "dismiss_clipboard_notice",
        Op::Watch(_) | Op::ApplyLayout(_) | Op::ResetDiagnostics(_) => "request",
    };
    #[cfg(test)]
    state.desk.sent.push(op.clone());
    #[cfg(not(test))]
    let _ = &state;
    let client = ctx.backend.local();
    spawn(ctx, async move {
        let request = Req::Desk(v1::DeskRequest { op: Some(op) });
        let result = match unary(&client, request).await {
            Ok(Resp::Desk(status)) => Ok(Box::new(status)),
            Ok(_) => Err(unexpected()),
            Err(error) => Err(error),
        };
        Msg::DeskAnswer {
            op: what,
            quit,
            result,
        }
    });
}

fn grant(device_id: &str, share: bool) -> v1::DeskGrant {
    v1::DeskGrant {
        device_id: device_id.into(),
        share,
    }
}

/// A control that carries a value (archived ADR 0436 §2.5).
pub(super) fn intent(state: &mut State, ctx: &Ctx, intent: app::DeskIntent) {
    use app::desk_intent::Op as I;
    if !state.menu.supported {
        return;
    }
    let op = match intent.op {
        Some(I::SetEnabled(on)) => Op::SetEnabled(on),
        // Off only. A share is turned on through the member's
        // `share_action` and its Confirm, so no surface grants in one
        // click (R12, archived ADR 0436 §5).
        Some(I::SetShare(share)) if !share.on => Op::SetRights(grant(&share.device_id, false)),
        Some(I::SetShare(_)) => {
            log::warn!("desk: set_share on is refused; Share asks first through share_action");
            return;
        }
        Some(I::SetLockSource(source)) => Op::SetOptions(v1::DeskOptions {
            lock_source: Some(source),
            ..Default::default()
        }),
        Some(I::SetAllowRelay(allow)) => Op::SetOptions(v1::DeskOptions {
            allow_relay: Some(allow),
            ..Default::default()
        }),
        Some(I::SetInterface(value)) if changes_interface(state, &value) => {
            Op::SetOptions(v1::DeskOptions {
                interface: Some(value),
                ..Default::default()
            })
        }
        // Placement never competes with a modified draft (archived ADR 0436 §10).
        Some(I::Place(place)) if arrangement::may_place(state) => Op::Place(place),
        Some(I::Place(_)) => {
            log::debug!("desk: place waits for the draft to be applied or reverted");
            return;
        }
        Some(I::PauseForQuit(id)) => {
            write(state, ctx, Op::SetEnabled(false), id);
            return;
        }
        // The arrangement draft is app-core's alone (archived ADR 0436 §10).
        Some(I::DragTile(drag)) => {
            arrangement::drag(state, drag);
            return;
        }
        Some(I::SelectTile(key)) => {
            arrangement::select(state, key);
            return;
        }
        Some(I::MoveTile(to)) => {
            arrangement::move_tile(state, to);
            return;
        }
        Some(I::SetInterface(value)) => {
            log::debug!("desk: interface {value:?} is already selected or not known yet");
            return;
        }
        None => return,
    };
    write(state, ctx, op, 0);
}

/// Whether a "Connect over" choice changes the selected interface. musterd
/// treats every interface write, even of the same value, as a reset that
/// makes this Mac and its peers forget the lanes they learned (ADR 0017),
/// so re-choosing the selected value writes nothing, and nothing is written
/// before musterd has said what is selected (archived ADR 0436 §5).
fn changes_interface(state: &State, value: &str) -> bool {
    state
        .desk
        .status
        .as_ref()
        .is_some_and(|status| !value.is_empty() && value != selected_interface(status))
}

/// The selected "Connect over" value; a stored "" is `auto`.
fn selected_interface(status: &v1::DeskStatus) -> &str {
    match status.policy.as_ref().map_or("", |p| p.interface.as_str()) {
        "" => "auto",
        value => value,
    }
}

/// A `PanelAction` on a `desk…` row key. `MenuAction.dont_ask` is never
/// read here: Allow, Add and Share are deliberate every time (R12).
pub(super) fn action(state: &mut State, ctx: &Ctx, row_key: &str, id: &str) {
    if row_key == KEY {
        let op = match id {
            PAUSE_SHARING => Op::SetEnabled(false),
            RESUME_SHARING => Op::SetEnabled(true),
            TAKE_BACK => Op::Release(true),
            RESUME_DESK => Op::Resume(true),
            FIX => {
                fix(state, ctx);
                return;
            }
            MANAGE | ADD_A_MAC => {
                show_settings(state, ctx);
                return;
            }
            ADD_DEVICE => {
                super::network::intent_show_invite(state, ctx, app::ShowInvite { ttl_secs: 0 });
                return;
            }
            other => {
                log::debug!("desk: no action {other:?}");
                return;
            }
        };
        write(state, ctx, op, 0);
        return;
    }
    if let Some(device) = row_key.strip_prefix(MEMBER) {
        match id {
            REMOVE => write(state, ctx, Op::RemoveMember(device.into()), 0),
            STOP_SHARING => write(state, ctx, Op::SetRights(grant(device, false)), 0),
            // The member switch: only the way it offers now. Turning a share
            // on is confirmed by the shell first (R12).
            SHARE_ON | SHARE_OFF if switch_offers(state, device, id) => {
                write(state, ctx, Op::SetRights(grant(device, id == SHARE_ON)), 0)
            }
            other => log::debug!("desk member: no action {other:?}"),
        }
    } else if row_key == arrangement::DRAFT {
        arrangement::action(state, ctx, id);
    } else if row_key == arrangement::LAYOUT {
        match id {
            ARRANGE => arrangement::arrange(state, ctx),
            other => log::debug!("desk layout: no action {other:?}"),
        }
    } else if let Some(tile) = row_key.strip_prefix(TILE) {
        let device = tile.split('/').next().unwrap_or_default();
        match id {
            // Only while the map still offers it: a confirmation kept open
            // in the panel or an alert in Settings can outlive the tile.
            STOP_SHARING if !device.is_empty() && tile_offers(state, row_key, id) => {
                write(state, ctx, Op::SetRights(grant(device, false)), 0)
            }
            ARRANGE => arrangement::arrange(state, ctx),
            other => log::debug!("desk tile: no action {other:?}"),
        }
    } else if let Some(device) = row_key.strip_prefix(CANDIDATE) {
        let addable = view(state).is_some_and(|view| {
            view.candidates
                .iter()
                .any(|c| c.key == row_key && c.add.as_ref().is_some_and(|a| a.enabled))
        });
        match id {
            ADD if addable => write(state, ctx, Op::AddMember(grant(device, true)), 0),
            other => log::debug!("desk candidate: no action {other:?}"),
        }
    } else if let Some(device) = row_key.strip_prefix(INVITE) {
        match id {
            ALLOW => write(state, ctx, Op::AcceptInvite(grant(device, true)), 0),
            DECLINE => write(state, ctx, Op::DeclineInvite(device.into()), 0),
            DISMISS => dismiss(state, ctx, row_key),
            other => log::debug!("desk invite: no action {other:?}"),
        }
    } else if row_key.starts_with(PERMISSION) {
        permission_fix(state, ctx, row_key, id);
    } else {
        match id {
            TURN_ON => write(state, ctx, Op::SetEnabled(true), 0),
            RESUME_DESK => write(state, ctx, Op::Resume(true), 0),
            OPEN_MUSTER_SETTINGS => show_settings(state, ctx),
            DISMISS => dismiss(state, ctx, row_key),
            other => log::debug!("desk row {row_key}: no action {other:?}"),
        }
    }
}

/// Whether a member's switch offers `id` now: Share while its right is
/// off, the plain off while on, and nothing for a Mac with no entry.
fn switch_offers(state: &State, device: &str, id: &str) -> bool {
    state.desk.status.as_ref().is_some_and(|status| {
        policy(status)
            .grants
            .iter()
            .find(|g| g.device_id == device)
            .is_some_and(|g| (id == SHARE_OFF) == shares_with(g))
    })
}

/// Whether the mini map's tile `row_key` offers the enabled action `id`
/// now. This Mac's own tiles and the tiles of a Mac whose entry went offer
/// no Stop Sharing.
fn tile_offers(state: &State, row_key: &str, id: &str) -> bool {
    view(state)
        .and_then(|view| view.layout)
        .is_some_and(|layout| {
            layout.tiles.iter().any(|tile| {
                tile.key == row_key && tile.actions.iter().any(|a| a.id == id && a.enabled)
            })
        })
}

/// Settings › Shared Macs (archived ADR 0436 §9): the one-shot `settings_section`
/// and the Settings screen; the shell raises the main window
/// (`RAISE_MAIN_WINDOW`).
fn show_settings(state: &mut State, ctx: &Ctx) {
    super::open_settings(
        state,
        ctx,
        app::OpenSettings {
            section: SettingsSection::SharedMacs as i32,
        },
    );
}

/// "Fix…" beside the status line: the first fix of the first missing
/// permission sharing needs.
fn fix(state: &mut State, ctx: &Ctx) {
    let Some(status) = &state.desk.status else {
        return;
    };
    let first = permissions::rows(state, status)
        .into_iter()
        .find(|row| row.required && row.state() == PermissionState::Missing)
        .and_then(|row| Some((row.key.clone(), row.fixes.first()?.id.clone())));
    if let Some((key, id)) = first {
        permission_fix(state, ctx, &key, &id);
    }
}

fn permission_fix(state: &mut State, ctx: &Ctx, row_key: &str, id: &str) {
    let Some(status) = &state.desk.status else {
        return;
    };
    // Only a fix the row offers: Request Access once macOS has answered is
    // never sent.
    let Some(row) = permissions::rows(state, status)
        .into_iter()
        .find(|row| row.key == row_key && row.fixes.iter().any(|fix| fix.id == id))
    else {
        log::debug!("desk permission {row_key}: no fix {id:?}");
        return;
    };
    match id {
        REQUEST => {
            if let Some(code) = permissions::request_code(status, row.kind()) {
                write(state, ctx, Op::RequestPermission(code), 0);
            }
        }
        OPEN_SETTINGS => {
            effect(
                state,
                ctx,
                EffectKind::Other,
                app::effect::Ef::OpenUrl(app::OpenUrl {
                    url: permissions::settings_url(row.kind()).into(),
                }),
            );
        }
        // `can_restart_desktop()` and the finish-before-restart text apply.
        RESTART_SERVICE => super::network::intent_desktop_setup_action(
            state,
            ctx,
            app::DesktopSetupAction {
                action: app::desktop_setup_action::Action::Restart as i32,
            },
        ),
        COPY_PATH if !row.holder_path.is_empty() => {
            effect(
                state,
                ctx,
                EffectKind::Other,
                app::effect::Ef::CopyText(app::CopyText {
                    text: row.holder_path,
                }),
            );
        }
        other => log::debug!("desk permission: no action {other:?}"),
    }
}

/// Hides a row until its condition ends; the clipboard notice instead
/// asks musterd to clear its flag.
fn dismiss(state: &mut State, ctx: &Ctx, row_key: &str) {
    if row_key == CLIPBOARD_NOTICE_ROW {
        write(state, ctx, Op::DismissClipboardNotice(true), 0);
        return;
    }
    let now = now_ms();
    if rows(state, now).iter().any(|r| r.row.key == row_key) {
        state.menu.dismissed.set(row_key, now);
    }
}

// ------------------------------------------------------------- reading

/// Sharing is on: the switch is on and at least one Mac is shared (ADR
/// 0017). It decides Quit's caption, the required permissions,
/// the PROBLEM badge and the empty states.
pub(crate) fn sharing_on(status: &v1::DeskStatus) -> bool {
    status
        .policy
        .as_ref()
        .is_some_and(|policy| policy.enabled && policy.grants.iter().any(shares_with))
}

/// This Mac's one right for a Mac: the only reader of `DeskGrant.share`.
pub(crate) fn shares_with(grant: &v1::DeskGrant) -> bool {
    grant.share
}

fn policy(status: &v1::DeskStatus) -> v1::DeskPolicy {
    status.policy.clone().unwrap_or_default()
}

/// Flowbar's Universal Control holds sharing off: the owner never chose,
/// so the switch waits for Flowbar.
fn flowbar_hold(policy: &v1::DeskPolicy) -> bool {
    policy.enabled_by_default && policy.stopped_reason == FLOWBAR
}

fn has_reason(status: &v1::DeskStatus, reason: DeskReason) -> bool {
    status.reasons().any(|r| r == reason)
}

/// This Mac's reasons that say it cannot be used. Secure Input only keeps
/// typing here; it is shown as a detail.
fn seat_reasons(status: &v1::DeskStatus) -> impl Iterator<Item = DeskReason> + '_ {
    status
        .reasons()
        .filter(|r| !matches!(r, DeskReason::None | DeskReason::SecureInput))
}

/// A member's name from the roster; its id while the roster does not list
/// it.
pub(super) fn name(state: &State, device: &str) -> String {
    if device.is_empty() {
        return String::new();
    }
    state
        .network
        .iter()
        .flat_map(|n| &n.members)
        .find(|m| m.device_id == device && !m.name.is_empty())
        .map_or_else(|| device.to_owned(), |m| m.name.clone())
}

fn presence(state: &State, device: &str) -> Presence {
    state
        .network
        .iter()
        .flat_map(|n| &n.members)
        .find(|m| m.device_id == device)
        .map_or(Presence::Unknown, super::menu_bar::member_presence)
}

/// The presence dot in words, as the device rows say it; nothing while the
/// roster has not said.
fn presence_text(presence: Presence) -> String {
    match presence {
        Presence::Online => t!(render::DEVICE_ONLINE),
        Presence::Reconnecting => t!(render::DEVICE_RECONNECTING),
        Presence::Offline => t!(render::DEVICE_OFFLINE),
        Presence::Unknown => String::new(),
    }
}

/// Whether the Mac reports `desk.v1`; `None` while it has never said what
/// it offers.
fn speaks_desk(state: &State, device: &str) -> Option<bool> {
    crate::render::host_services(state, device)
        .map(|(_, services)| services.iter().any(|s| s == muster_proto::DESK))
}

/// The mode a person reads: musterd's, except NEEDS_PERMISSION, which
/// app-core reads itself while a permission sharing needs is missing.
fn mode(status: &v1::DeskStatus, permissions: &[app::PermissionRow]) -> DeskMode {
    let missing = permissions
        .iter()
        .any(|row| row.required && row.state() == PermissionState::Missing);
    let added = status
        .policy
        .as_ref()
        .is_some_and(|policy| !policy.grants.is_empty());
    match status.mode() {
        DeskMode::Unavailable if missing && has_reason(status, DeskReason::AdapterDown) => {
            DeskMode::NeedsPermission
        }
        DeskMode::Off if missing && added => DeskMode::NeedsPermission,
        mode => mode,
    }
}

/// What the menu bar icon shows of sharing: where input goes, and the
/// status line while it goes anywhere.
pub(crate) fn menu(state: &State) -> (MenuBarMode, String) {
    let Some(view) = view(state).filter(|view| !view.loading) else {
        return (MenuBarMode::Idle, String::new());
    };
    let mode = match view.mode() {
        DeskMode::Receiving | DeskMode::ReceivingPointer => MenuBarMode::Receiving,
        DeskMode::Sending | DeskMode::Pointing => MenuBarMode::Sending,
        _ => MenuBarMode::Idle,
    };
    (mode, view.status)
}

/// Sharing is on, as Quit reads it; off while musterd has not answered.
pub(crate) fn quit_keeps_sharing(state: &State) -> bool {
    state.menu.supported && state.desk.status.as_ref().is_some_and(sharing_on)
}

// ------------------------------------------------------------- the view

fn panel_action(id: &str, label: String, role: ActionRole) -> app::PanelAction {
    app::PanelAction {
        id: id.into(),
        label,
        role: role as i32,
        enabled: true,
        ..Default::default()
    }
}

fn raising(mut action: app::PanelAction) -> app::PanelAction {
    action.presentation = Presentation::RaiseMainWindow as i32;
    action
}

/// A confirmation; never one that offers "don't ask again" (R12).
fn confirm(title: String, message: String, confirm_label: String) -> Option<app::Confirm> {
    Some(app::Confirm {
        title,
        message,
        confirm_label,
        cancel_label: t!(menu::CANCEL),
        offer_dont_ask: false,
    })
}

/// Whether the core shows the sharing view: a macOS desktop core. `view` is
/// `Some` exactly when this holds; Settings navigation asks this instead of
/// building the view.
pub(crate) fn shown(state: &State) -> bool {
    state.menu.supported
}

pub(crate) fn view(state: &State) -> Option<app::DeskView> {
    if !shown(state) {
        return None;
    }
    let mut view = app::DeskView {
        supported: true,
        key: KEY.into(),
        switch_label: t!(desk::SWITCH_LABEL),
        concealed_note: t!(desk::CONCEALED_NOTE),
        ..Default::default()
    };
    // Manage… only opens Settings › Shared Macs, which shows while
    // musterd restarts, so the Members tile keeps it (archived ADR 0436 §2.4).
    view.manage = Some(raising(panel_action(
        MANAGE,
        t!(desk::MANAGE),
        ActionRole::Secondary,
    )));
    let Some(status) = &state.desk.status else {
        // Until musterd answers, nothing is claimed and nothing is editable;
        // the shells say so beside the switch.
        view.loading = true;
        view.loading_text = t!(desk::LOADING);
        return Some(view);
    };
    let policy = policy(status);
    let on = sharing_on(status);
    let held = flowbar_hold(&policy);
    let permissions = permissions::rows(state, status);
    let mode = mode(status, &permissions);
    let line = status_line(state, status, mode, &permissions);
    let sending = matches!(mode, DeskMode::Sending | DeskMode::Pointing);
    let receiving = matches!(mode, DeskMode::Receiving | DeskMode::ReceivingPointer);
    let stopped = mode == DeskMode::Stopped;

    view.mode = mode as i32;
    view.tone = line.tone as i32;
    view.status_fix = (mode == DeskMode::NeedsPermission)
        .then(|| panel_action(FIX, t!(desk::FIX), ActionRole::Primary));
    view.stopped_by = if stopped {
        line.text.clone()
    } else {
        String::new()
    };
    view.status = line.text;
    view.detail = line.detail;
    view.enabled = policy.enabled;
    view.switch_caption = t!(desk::SWITCH_CAPTION);
    view.switch_editable = !held;
    view.switch_disabled_reason = if held {
        t!(desk::DISCONNECT_FLOWBAR)
    } else {
        String::new()
    };
    view.switch_action = Some(if policy.enabled {
        panel_action(
            PAUSE_SHARING,
            t!(desk::PAUSE_SHARING),
            ActionRole::Secondary,
        )
    } else {
        let mut resume = panel_action(
            RESUME_SHARING,
            t!(desk::RESUME_SHARING),
            ActionRole::Secondary,
        );
        resume.enabled = !held;
        resume.disabled_reason = view.switch_disabled_reason.clone();
        resume
    });
    view.sending_to = name(state, &status.sending_to);
    view.visitor = name(state, &status.visitor);
    view.release_chord = RELEASE_CHORD.into();
    // Settings › Release, whatever the mode; the panel's hint is only for
    // while this Mac's input is on another Mac.
    view.release_line = t!(desk::RELEASE_LINE, chord = RELEASE_CHORD);
    if sending {
        view.release_hint = t!(desk::RELEASE_HINT, chord = RELEASE_CHORD);
    }
    view.take_back =
        receiving.then(|| panel_action(TAKE_BACK, t!(desk::TAKE_BACK), ActionRole::Primary));
    view.resume = (stopped && policy.enabled)
        .then(|| panel_action(RESUME_DESK, t!(desk::RESUME_SHARING), ActionRole::Primary));

    let members = members(state, status);
    view.panel_members = members.len().min(PANEL_MEMBERS) as u32;
    // The panel's "N more" row sends `manage`, which is always present: the
    // rest are listed in Settings › Shared Macs, not on the Agents screen
    // S15's "N more" rows open (archived ADR 0436 §2.7).
    view.members_more = super::menu_bar::more(members.len(), PANEL_MEMBERS);
    view.members_tile = t!(desk::MEMBERS_TILE, count = members.len());
    view.candidates = candidates(state, status);
    let (empty_text, empty_action) = empty_state(&policy, on, &members, &view.candidates);
    view.empty_text = empty_text;
    view.empty_action = empty_action;
    view.members = members;
    view.permissions = permissions;
    view.lock_label = t!(desk::LOCK_SYNC);
    let choice = |value: &str, label| app::DeskChoice {
        value: value.into(),
        label,
        ..Default::default()
    };
    view.lock_sources.push(choice("", t!(desk::LOCK_OFF)));
    if !state.self_id.is_empty() {
        view.lock_sources
            .push(choice(&state.self_id, t!(desk::LOCK_PUBLISH)));
    }
    for member in view.members.iter().filter(|m| m.share) {
        view.lock_sources.push(choice(
            &member.device_id,
            t!(desk::LOCK_FOLLOW, mac = member.name),
        ));
    }
    if policy.follow_desk_locks
        && view
            .lock_sources
            .iter()
            .any(|c| c.value == policy.lock_source)
    {
        view.lock_source = policy.lock_source.clone();
    }
    view.allow_relay = policy.allow_relay;
    view.interface = selected_interface(status).into();
    view.interface_options = interface_options(&view.interface);
    if !state.desk.notice.is_empty() {
        view.notice = state.desk.notice.clone();
        view.notice_tone = Tone::Failed as i32;
    }
    view.paused_for_quit = state.desk.paused_for_quit;
    view.layout = arrangement::layout(state, status);
    view.draft = arrangement::draft_view(state, status);
    Some(view)
}

struct Line {
    tone: Tone,
    text: String,
    detail: String,
}

fn status_line(
    state: &State,
    status: &v1::DeskStatus,
    mode: DeskMode,
    permissions: &[app::PermissionRow],
) -> Line {
    let policy = policy(status);
    let interface_down = has_reason(status, DeskReason::InterfaceDown);
    let (tone, text) = match mode {
        DeskMode::Off => (Tone::Attention, t!(desk::STATUS_NOT_RUNNING)),
        DeskMode::Ready => {
            let count = policy.grants.iter().filter(|g| shares_with(g)).count();
            let text = if count == 1 {
                t!(desk::STATUS_READY_ONE, count = count)
            } else {
                t!(desk::STATUS_READY_MANY, count = count)
            };
            (Tone::Plain, text)
        }
        DeskMode::Sending => (
            Tone::Progress,
            t!(desk::STATUS_SENDING, mac = name(state, &status.sending_to)),
        ),
        DeskMode::Pointing => (
            Tone::Progress,
            t!(desk::STATUS_POINTING, mac = name(state, &status.sending_to)),
        ),
        DeskMode::Receiving => (
            Tone::Progress,
            t!(desk::STATUS_RECEIVING, mac = name(state, &status.visitor)),
        ),
        DeskMode::ReceivingPointer => (
            Tone::Progress,
            t!(
                desk::STATUS_RECEIVING_POINTER,
                mac = name(state, &status.visitor)
            ),
        ),
        DeskMode::Paused if flowbar_hold(&policy) => (Tone::Plain, t!(desk::STATUS_HELD_FLOWBAR)),
        DeskMode::Paused => (Tone::Plain, t!(desk::STATUS_PAUSED)),
        DeskMode::Interrupted => (Tone::Failed, t!(desk::STATUS_INTERRUPTED)),
        DeskMode::NeedsPermission => {
            let missing = permissions
                .iter()
                .filter(|row| row.state() == PermissionState::Missing)
                .min_by_key(|row| !row.required)
                .map_or_else(|| t!(desk::PERM_ACCESSIBILITY), |row| row.title.clone());
            (
                Tone::Failed,
                t!(desk::STATUS_WAITING_PERMISSION, permission = missing),
            )
        }
        DeskMode::Unavailable if has_reason(status, DeskReason::Interrupted) => {
            (Tone::Progress, t!(desk::STATUS_RESUMING))
        }
        DeskMode::Unavailable if interface_down => (
            Tone::Attention,
            t!(
                desk::STATUS_UNAVAILABLE,
                reason = access::reason_text(DeskReason::InterfaceDown)
            ),
        ),
        DeskMode::Unavailable => {
            let reason = seat_reasons(status)
                .next()
                .unwrap_or(DeskReason::AdapterDown);
            let tone = if sharing_on(status) {
                Tone::Attention
            } else {
                Tone::Plain
            };
            (
                tone,
                t!(
                    desk::STATUS_UNAVAILABLE,
                    reason = access::reason_text(reason)
                ),
            )
        }
        DeskMode::Stopped => (Tone::Attention, stopped_text(state, status)),
    };
    let mut details = Vec::new();
    if mode == DeskMode::Unavailable && interface_down {
        details.push(t!(
            desk::NOT_CONNECTED_OVER,
            interface = bound_interface(status, None)
        ));
    }
    if has_reason(status, DeskReason::SecureInput) {
        details.push(t!(desk::DETAIL_SECURE_INPUT));
    }
    Line {
        tone,
        text,
        detail: details.join(" · "),
    }
}

/// Who stopped the desk: the Mac that delivered another Mac's chord, with
/// "via" when that is not the chord's author, or this Mac's own chord.
fn stopped_text(state: &State, status: &v1::DeskStatus) -> String {
    let run = status.doc.as_ref().and_then(|doc| doc.run.as_ref());
    match run.filter(|run| !run.delivered_by.is_empty()) {
        Some(run) => stopped_by(state, run),
        None => t!(desk::STATUS_STOPPED_HERE, chord = RELEASE_CHORD),
    }
}

fn stopped_by(state: &State, run: &v1::DeskRun) -> String {
    let mac = name(state, &run.delivered_by);
    let author = run.stamp.as_ref().map_or("", |stamp| stamp.author.as_str());
    if author.is_empty() || author == run.delivered_by {
        t!(desk::STATUS_STOPPED_BY, mac = mac)
    } else {
        t!(
            desk::STATUS_STOPPED_VIA,
            author = name(state, author),
            mac = mac
        )
    }
}

/// The interface a lane is about, as a person names it.
fn lane_interface(lane: &v1::DeskLane) -> String {
    use v1::DeskInterfaceKind as Kind;
    match lane.kind() {
        Kind::Thunderbolt => t!(desk::INTERFACE_THUNDERBOLT),
        Kind::Wifi => t!(desk::INTERFACE_WIFI),
        Kind::Ethernet => t!(desk::INTERFACE_ETHERNET),
        Kind::Unknown | Kind::Other if !lane.interface.is_empty() => lane.interface.clone(),
        Kind::Unknown | Kind::Other => interface_label(&lane.binding),
    }
}

/// A "Connect over" value as a person names it; a BSD name set from the
/// CLI as it is.
fn interface_label(value: &str) -> String {
    match value {
        "" | "auto" => t!(desk::INTERFACE_AUTO),
        "thunderbolt" => t!(desk::INTERFACE_THUNDERBOLT),
        "wifi" => t!(desk::INTERFACE_WIFI),
        "ethernet" => t!(desk::INTERFACE_ETHERNET),
        "peerlink" => t!(desk::INTERFACE_PEERLINK),
        other => other.to_owned(),
    }
}

/// The interface whose lane is down: the peer's lane when known, else the
/// first lane that reports it, else this Mac's binding.
fn bound_interface(status: &v1::DeskStatus, peer: Option<&v1::DeskPeerStatus>) -> String {
    let down = |p: &&v1::DeskPeerStatus| p.reasons().any(|r| r == DeskReason::InterfaceDown);
    let lane = peer
        .and_then(|p| p.lane.as_ref())
        .or_else(|| status.peers.iter().find(down).and_then(|p| p.lane.as_ref()));
    match lane {
        Some(lane) => lane_interface(lane),
        None => match policy(status).interface.as_str() {
            // Automatic prefers Thunderbolt.
            "" | "auto" => t!(desk::INTERFACE_THUNDERBOLT),
            value => interface_label(value),
        },
    }
}

fn interface_options(current: &str) -> Vec<app::DeskChoice> {
    let choice = |value: &str, label: String, detail: String| app::DeskChoice {
        value: value.into(),
        label,
        detail,
    };
    let mut options = vec![
        choice(
            "auto",
            t!(desk::INTERFACE_AUTO),
            t!(desk::INTERFACE_AUTO_DETAIL),
        ),
        choice(
            "thunderbolt",
            t!(desk::INTERFACE_THUNDERBOLT),
            String::new(),
        ),
        choice("wifi", t!(desk::INTERFACE_WIFI), String::new()),
        choice("ethernet", t!(desk::INTERFACE_ETHERNET), String::new()),
        choice("peerlink", t!(desk::INTERFACE_PEERLINK), String::new()),
    ];
    if !options.iter().any(|o| o.value == current) {
        options.push(choice(current, current.to_owned(), String::new()));
    }
    options
}

fn members(state: &State, status: &v1::DeskStatus) -> Vec<app::DeskMemberRow> {
    let policy = policy(status);
    let mut rows: Vec<_> = policy
        .grants
        .iter()
        .map(|grant| member(state, status, &policy, grant))
        .collect();
    rows.sort_by(|a, b| {
        let key = |row: &app::DeskMemberRow| {
            (
                row.presence() != Presence::Online,
                row.name.to_lowercase(),
                row.device_id.clone(),
            )
        };
        key(a).cmp(&key(b))
    });
    rows
}

fn member(
    state: &State,
    status: &v1::DeskStatus,
    policy: &v1::DeskPolicy,
    grant: &v1::DeskGrant,
) -> app::DeskMemberRow {
    let id = grant.device_id.as_str();
    let mac = name(state, id);
    let presence = presence(state, id);
    let peer = status.peers.iter().find(|p| p.device_id == id);
    let share = shares_with(grant);
    let facts = facts(state, status, policy, grant, &mac);
    let inbound = access::inbound(&facts);
    let outbound = access::outbound(&facts);
    let summary = access::summary(&inbound, &outbound);
    let remove = app::PanelAction {
        confirm: confirm(
            t!(desk::REMOVE_TITLE, mac = mac),
            t!(desk::REMOVE_MESSAGE, mac = mac),
            t!(desk::REMOVE_CONFIRM),
        ),
        ..panel_action(REMOVE, t!(desk::REMOVE), ActionRole::Destructive)
    };
    app::DeskMemberRow {
        key: format!("{MEMBER}{id}"),
        device_id: id.into(),
        presence: presence as i32,
        presence_text: presence_text(presence),
        color_slot: status.color_slots.get(id).copied().unwrap_or_default(),
        share,
        share_label: t!(desk::SHARE_WITH, mac = mac),
        share_action: Some(share_switch(&mac, share)),
        inbound: Some(inbound),
        outbound: Some(outbound),
        summary: Some(summary),
        path_label: access::path_label(peer),
        actions: vec![remove],
        menu_actions: if share {
            vec![stop_sharing(&mac)]
        } else {
            Vec::new()
        },
        name: mac,
    }
}

/// What a member's access lines are read from (§5).
fn facts<'a>(
    state: &State,
    status: &'a v1::DeskStatus,
    policy: &v1::DeskPolicy,
    grant: &v1::DeskGrant,
    mac: &'a str,
) -> access::Facts<'a> {
    let id = grant.device_id.as_str();
    let peer = status.peers.iter().find(|p| p.device_id == id);
    access::Facts {
        mac,
        share: shares_with(grant),
        enabled: policy.enabled,
        running: status.mode() != DeskMode::Off,
        stopped: status.mode() == DeskMode::Stopped,
        allow_relay: policy.allow_relay,
        visitor: status.visitor == id,
        sending_to: status.sending_to == id,
        locked: has_reason(status, DeskReason::Locked),
        first_reason: seat_reasons(status).next(),
        offline: presence(state, id) == Presence::Offline,
        speaks_desk: speaks_desk(state, id),
        peer,
        interface: bound_interface(status, peer),
    }
}

/// The outbound line (§5) of the Mac `device`, this Mac using it; `None`
/// for a Mac with no entry here. The mini map draws its tiles from it.
fn outbound_state(state: &State, status: &v1::DeskStatus, device: &str) -> Option<AccessState> {
    let policy = policy(status);
    let grant = policy.grants.iter().find(|g| g.device_id == device)?;
    let mac = name(state, device);
    Some(access::outbound(&facts(state, status, &policy, grant, &mac)).state())
}

/// What flipping "Share with {mac}" sends, in the panel and in Settings.
/// Turning a share on asks first, with what is shared, the locked-Mac rule
/// and the concealed note, and never offers "don't ask again" (R12);
/// turning it off only takes access away and is sent at once.
fn share_switch(mac: &str, share: bool) -> app::PanelAction {
    let label = t!(desk::SHARE_WITH, mac = mac);
    if share {
        return panel_action(SHARE_OFF, label, ActionRole::Secondary);
    }
    app::PanelAction {
        confirm: confirm(
            t!(desk::SHARE_TITLE, mac = mac),
            t!(
                desk::SHARE_MESSAGE,
                mac = mac,
                note = t!(desk::CONCEALED_NOTE)
            ),
            t!(desk::SHARE_CONFIRM),
        ),
        ..panel_action(SHARE_ON, label, ActionRole::Primary)
    }
}

/// "Stop Sharing with {mac}…": it stops both directions and the clipboard,
/// so it asks first.
pub(crate) fn stop_sharing(mac: &str) -> app::PanelAction {
    app::PanelAction {
        confirm: confirm(
            t!(desk::STOP_SHARING_TITLE, mac = mac),
            t!(desk::STOP_SHARING_MESSAGE, mac = mac),
            t!(desk::STOP_SHARING_CONFIRM),
        ),
        ..panel_action(
            STOP_SHARING,
            t!(desk::STOP_SHARING, mac = mac),
            ActionRole::Secondary,
        )
    }
}

/// Paired Macs with no entry here, in roster order.
fn candidates(state: &State, status: &v1::DeskStatus) -> Vec<app::DeskCandidateRow> {
    let policy = policy(status);
    let added: HashSet<&str> = policy.grants.iter().map(|g| g.device_id.as_str()).collect();
    let invited: HashSet<&str> = status
        .invites
        .iter()
        .map(|i| i.device_id.as_str())
        .collect();
    state
        .network
        .iter()
        .flat_map(|n| &n.members)
        .filter(|m| !m.is_self && !state.is_self(&m.device_id) && m.kind == "desktop")
        .filter(|m| !added.contains(m.device_id.as_str()))
        .filter(|m| {
            crate::render::host_services(state, &m.device_id)
                .is_some_and(|(platform, _)| platform == "macos")
        })
        .map(|m| {
            let id = m.device_id.as_str();
            let mac = name(state, id);
            let speaks = speaks_desk(state, id) == Some(true);
            let invited_me = invited.contains(id);
            let detail = if invited_me {
                t!(desk::INVITED_ME, mac = mac)
            } else if !speaks {
                t!(desk::NEEDS_DESK)
            } else {
                String::new()
            };
            let mut add = app::PanelAction {
                confirm: confirm(
                    t!(desk::ADD_TITLE, mac = mac),
                    t!(
                        desk::ADD_MESSAGE,
                        mac = mac,
                        note = t!(desk::CONCEALED_NOTE)
                    ),
                    t!(desk::ADD_CONFIRM),
                ),
                ..panel_action(ADD, t!(desk::ADD), ActionRole::Secondary)
            };
            if !speaks {
                add.enabled = false;
                add.disabled_reason = t!(desk::NEEDS_DESK);
            }
            app::DeskCandidateRow {
                key: format!("{CANDIDATE}{id}"),
                device_id: id.into(),
                name: mac,
                detail,
                invited_me,
                add: Some(add),
            }
        })
        .collect()
}

fn empty_state(
    policy: &v1::DeskPolicy,
    on: bool,
    members: &[app::DeskMemberRow],
    candidates: &[app::DeskCandidateRow],
) -> (String, Option<app::PanelAction>) {
    if !policy.enabled {
        return (t!(desk::EMPTY_OFF), None);
    }
    if on {
        return (String::new(), None);
    }
    let addable = candidates
        .iter()
        .any(|c| c.add.as_ref().is_some_and(|add| add.enabled));
    if !members.is_empty() || addable {
        let add = raising(panel_action(
            ADD_A_MAC,
            t!(desk::ADD_A_MAC),
            ActionRole::Primary,
        ));
        return (t!(desk::EMPTY_NO_MACS), Some(add));
    }
    if !candidates.is_empty() {
        return (t!(desk::EMPTY_NEEDS_UPDATE), None);
    }
    let add = raising(panel_action(
        ADD_DEVICE,
        t!(desk::ADD_DEVICE),
        ActionRole::Primary,
    ));
    (t!(desk::EMPTY_NONE_PAIRED), Some(add))
}

// ------------------------------------------------------------- attention

/// The rows sharing adds to the panel, without those the viewer dismissed.
/// The menu bar orders and caps them with its own.
pub(crate) fn attention_rows(state: &State, now: u64) -> Vec<AttentionItem> {
    rows(state, now)
        .into_iter()
        .filter(|item| state.menu.dismissed.get(&item.row.key).is_none())
        .collect()
}

fn attention(
    key: String,
    kind: AttentionKind,
    tone: Tone,
    title: String,
    detail: String,
    scope_label: String,
    actions: Vec<app::PanelAction>,
) -> app::MenuAttentionRow {
    app::MenuAttentionRow {
        key,
        kind: kind as i32,
        tone: tone as i32,
        title,
        detail,
        scope_label,
        actions,
    }
}

fn dismiss_action() -> app::PanelAction {
    panel_action(DISMISS, t!(menu::DISMISS), ActionRole::Secondary)
}

fn rows(state: &State, now: u64) -> Vec<AttentionItem> {
    let Some(status) = state.desk.status.as_ref().filter(|_| state.menu.supported) else {
        return Vec::new();
    };
    let policy = policy(status);
    let this_mac = t!(menu::SCOPE_THIS_MAC);
    let mut rows = Vec::new();
    let mut push = |at: u64, row: app::MenuAttentionRow| rows.push(AttentionItem { at, row });

    for row in permissions::rows(state, status) {
        if row.required && row.state() == PermissionState::Missing {
            push(
                0,
                attention(
                    row.key,
                    AttentionKind::AttentionPermission,
                    Tone::Failed,
                    t!(desk::PERM_ROW_TITLE, permission = row.title),
                    row.needed_for,
                    this_mac.clone(),
                    row.fixes,
                ),
            );
        }
    }
    if status.mode() == DeskMode::Interrupted {
        push(
            0,
            attention(
                INTERRUPTED_ROW.into(),
                AttentionKind::AttentionDeskInterrupted,
                Tone::Failed,
                t!(desk::STATUS_INTERRUPTED),
                String::new(),
                this_mac.clone(),
                vec![
                    panel_action(TURN_ON, t!(desk::TURN_ON_AGAIN), ActionRole::Primary),
                    dismiss_action(),
                ],
            ),
        );
    }
    if let Some(end) = &status.end
        && now < end.at_unix_ms.saturating_add(ENDED_FOR_MS)
        && let Some(row) = ended(state, status, end)
    {
        push(end.at_unix_ms, row);
    }
    if let Some((chord, at)) = &state.desk.chord
        && now < at.saturating_add(ENDED_FOR_MS)
        && let Some(run) = status.doc.as_ref().and_then(|doc| doc.run.as_ref())
    {
        let mac = name(state, &run.delivered_by);
        let resume = panel_action(RESUME_DESK, t!(desk::RESUME_SHARING), ActionRole::Primary);
        let mut actions = vec![dismiss_action()];
        if policy.enabled {
            actions.insert(0, resume);
        }
        push(
            *at,
            attention(
                format!("{ENDED_CHORD}{chord}"),
                AttentionKind::AttentionDeskEnded,
                Tone::Attention,
                stopped_by(state, run),
                String::new(),
                mac,
                actions,
            ),
        );
    }
    if policy.enabled {
        for grant in policy.grants.iter().filter(|g| shares_with(g)) {
            let id = grant.device_id.as_str();
            let mac = name(state, id);
            let peer = status.peers.iter().find(|p| p.device_id == id);
            if let Some(peer) = peer.filter(|p| p.path() == v1::DeskPath::Relay) {
                let inbound = !policy.allow_relay;
                let outbound = !peer.rights_for_you.as_ref().is_some_and(|r| r.relay);
                let row = if inbound {
                    let allow = raising(panel_action(
                        OPEN_MUSTER_SETTINGS,
                        t!(desk::ALLOW_OVER_RELAY),
                        ActionRole::Primary,
                    ));
                    Some((
                        t!(desk::RELAY_IN_TITLE, mac = mac),
                        t!(desk::RELAY_OFF),
                        vec![allow, dismiss_action()],
                    ))
                } else if outbound {
                    Some((
                        t!(desk::OUT_RELAY, mac = mac),
                        String::new(),
                        vec![dismiss_action()],
                    ))
                } else {
                    None
                };
                if let Some((title, detail, actions)) = row {
                    push(
                        0,
                        attention(
                            format!("{RELAY}{id}"),
                            AttentionKind::AttentionRelayBlocked,
                            Tone::Attention,
                            title,
                            detail,
                            mac.clone(),
                            actions,
                        ),
                    );
                }
            }
            let incompatible = peer.is_some_and(|p| p.incompatible);
            if incompatible || speaks_desk(state, id) == Some(false) {
                push(
                    0,
                    attention(
                        format!("{UPDATE}{id}"),
                        AttentionKind::AttentionNeedsUpdate,
                        Tone::Attention,
                        t!(desk::UPDATE_TITLE, mac = mac),
                        String::new(),
                        mac.clone(),
                        vec![dismiss_action()],
                    ),
                );
            }
        }
    }
    for invite in &status.invites {
        let mac = name(state, &invite.device_id);
        let allow = app::PanelAction {
            confirm: confirm(
                t!(desk::ALLOW_TITLE, mac = mac),
                t!(
                    desk::ALLOW_MESSAGE,
                    mac = mac,
                    note = t!(desk::CONCEALED_NOTE)
                ),
                t!(desk::ALLOW_CONFIRM),
            ),
            ..panel_action(ALLOW, t!(desk::ALLOW), ActionRole::Primary)
        };
        push(
            invite.received_unix_ms,
            attention(
                format!("{INVITE}{}", invite.device_id),
                AttentionKind::AttentionDeskInvite,
                Tone::Attention,
                t!(desk::INVITE_TITLE, mac = mac),
                t!(
                    desk::INVITE_DETAIL,
                    mac = mac,
                    note = t!(desk::CONCEALED_NOTE)
                ),
                mac.clone(),
                vec![
                    allow,
                    panel_action(DECLINE, t!(desk::DECLINE), ActionRole::Secondary),
                ],
            ),
        );
    }
    if policy.clipboard_notice {
        push(
            0,
            attention(
                CLIPBOARD_NOTICE_ROW.into(),
                AttentionKind::AttentionClipboardNotice,
                Tone::Attention,
                t!(desk::CLIPBOARD_NOTICE),
                t!(desk::CONCEALED_NOTE),
                this_mac,
                vec![dismiss_action()],
            ),
        );
    }
    rows
}

/// The row for why this Mac's input came home from another Mac.
fn ended(
    state: &State,
    status: &v1::DeskStatus,
    end: &v1::DeskEnd,
) -> Option<app::MenuAttentionRow> {
    let mac = name(state, &end.device_id);
    let title = match end.reason() {
        DeskReason::Silence => t!(desk::ENDED_SILENCE, mac = mac),
        DeskReason::GrantRevoked => t!(desk::ENDED_REVOKED, mac = mac),
        DeskReason::Released => t!(desk::ENDED_RELEASED, mac = mac),
        DeskReason::LocalInput => t!(desk::ENDED_LOCAL_INPUT, mac = mac),
        DeskReason::RemoteControlled => t!(desk::ENDED_REMOTE, mac = mac),
        DeskReason::AdapterDown => t!(desk::ENDED_ADAPTER_DOWN, mac = mac),
        DeskReason::Interrupted => t!(desk::ENDED_INTERRUPTED, mac = mac),
        DeskReason::InterfaceDown => {
            let peer = status.peers.iter().find(|p| p.device_id == end.device_id);
            t!(
                desk::ENDED_INTERFACE_DOWN,
                mac = mac,
                interface = bound_interface(status, peer)
            )
        }
        _ => return None,
    };
    let tone = if end.reason() == DeskReason::AdapterDown {
        Tone::Failed
    } else {
        Tone::Attention
    };
    let mut actions = vec![dismiss_action()];
    if end.reason() == DeskReason::GrantRevoked {
        let settings = raising(panel_action(
            OPEN_MUSTER_SETTINGS,
            t!(menu::OPEN_SETTINGS),
            ActionRole::Secondary,
        ));
        actions.insert(0, settings);
    }
    Some(attention(
        format!("{ENDED}{}", end.at_unix_ms),
        AttentionKind::AttentionDeskEnded,
        tone,
        title,
        String::new(),
        mac,
        actions,
    ))
}
