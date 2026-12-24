//! This Mac's displays (archived ADR 0436 §6): the monitors
//! watch on this Mac's daemon, the Displays view (`MonitorsView`) the panel
//! and Settings draw, its two attention rows, and the controls that carry a
//! value (`MonitorsIntent`).
//!
//! musterd sends codes and levels; every line a person reads is decided
//! here, with `muster-monitors` deciding the apply mode and the detail line
//! so app-core never restates them. Only this Mac's displays are shown until
//! a later monitors slice (ADR 0017): no remote group, no Dim all and no Restore. Brightness, the
//! DDC/CI switch and Disconnect are the owner's own controls; the sharing
//! switch never gates them.

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap, HashSet};

use super::desk::OPEN_MUSTER_SETTINGS;
use super::menu_bar::{AttentionItem, DISMISS};
use super::*;
use crate::state::Watch;
use muster_monitors::control::{self, Method, PREVIEW_INTERVAL};
use muster_monitors::inventory::{self, DetailPart, DisplayRecord, Size};
use muster_proto::app::{
    ActionRole, ApplyMode, AttentionKind, DisplayBlock, Presence, Presentation, SettingsSection,
    Tone,
};
use muster_proto::v1::{
    MonitorBlock, MonitorDisconnect, MonitorMethod, MonitorWrite, monitors_request::Op,
};

const PREFIX: &str = "monitors.";
const GROUP: &str = "monitors.group.";
const DISCONNECTED: &str = "monitors.disconnected.";
const FAILED: &str = "monitors.failed.";
const RECONNECT_ROW: &str = "monitors.reconnect.";

// Action ids a shell sends back in `MenuAction` (protocol literals, ADR 0017
// §2.6). A shell never reads them. `dismiss` is the menu bar's and
// `open_muster_settings` the desk module's.
pub(crate) const DISCONNECT: &str = "disconnect";
pub(crate) const RECONNECT: &str = "reconnect";
pub(crate) const FORGET: &str = "forget";
pub(crate) const REFRESH: &str = "refresh";
pub(crate) const RETRY: &str = "retry";

// What a request was, for its answer.
const LIST: &str = "list";
const PREVIEW: &str = "preview";
const SET_LEVEL: &str = "set_level";
const SET_DDC: &str = "set_ddc";
const SET_ASK_BEFORE_DIM: &str = "set_ask_before_dim";
const CONNECT: &str = "connect";

/// What joins the parts of a display's detail line.
const SEPARATOR: &str = " · ";

/// This Mac's displays as this core last heard them, and the watch that
/// keeps them fresh.
#[derive(Default)]
pub(crate) struct Monitors {
    /// musterd's last status; `None` until the watch answers and again after
    /// it ends.
    pub status: Option<v1::MonitorsStatus>,
    watch: Option<MonitorsWatch>,
    /// Numbers the watches; an ended or replaced one's messages are dropped.
    epoch: u64,
    /// Numbers the pending reopen; a timer for an older one is dropped.
    retry: u64,
    /// Watches in a row that ended before a status arrived.
    failures: u32,
    /// The wait before the pending reopen, while one is pending.
    pub reopen_in: Option<Duration>,
    /// musterd answered that it controls no display brightness: the view is
    /// absent until a later watch answers.
    unavailable: bool,
    /// The last refused request, until the next one succeeds.
    notice: String,
    /// The last level app-core committed per display, for Try Again.
    committed: HashMap<String, f32>,
    /// Displays whose reconnect did not bring them back: when, and the
    /// error when the request itself failed.
    reconnect_failed: BTreeMap<String, (u64, String)>,
    /// Displays whose write failed while the panel was closed, and when.
    failed_unseen: BTreeMap<String, u64>,
    /// Displays dimmed in software because DDC/CI stopped answering, and
    /// since when this core saw it.
    fallback_since: BTreeMap<String, u64>,
    /// musterd has sent a status since this core started. Never reset: a
    /// watch that reopens keeps the times above.
    heard: bool,
    /// Every request written, for the tests.
    #[cfg(test)]
    pub sent: Vec<Op>,
}

struct MonitorsWatch {
    epoch: u64,
    _watch: Watch,
}

impl Monitors {
    /// Ends the watch and any pending reopen (`State::cancel_all`).
    pub fn stop(&mut self) {
        self.watch = None;
        self.retry += 1;
        self.reopen_in = None;
    }

    /// The epoch of the open watch.
    pub fn watching(&self) -> Option<u64> {
        self.watch.as_ref().map(|watch| watch.epoch)
    }
}

/// Whether a `MenuAction` belongs here.
pub(super) fn owns(row_key: &str) -> bool {
    row_key.starts_with(PREFIX)
}

/// Whether the core shows the Displays view: a macOS desktop core whose
/// daemon has not said it controls no display.
pub(crate) fn shown(state: &State) -> bool {
    state.menu.supported && !state.monitors.unavailable
}

// ------------------------------------------------------------- the watch

/// Opens the monitors watch on this Mac's daemon unless one is held. Like
/// the desk watch it outlives Background, so the panel's displays are
/// current whenever it opens.
pub(super) fn open_watch(state: &mut State, ctx: &Ctx) {
    if !state.menu.supported || state.monitors.watch.is_some() {
        return;
    }
    state.monitors.epoch += 1;
    state.monitors.retry += 1;
    state.monitors.reopen_in = None;
    let epoch = state.monitors.epoch;
    let (watch, token) = state.new_watch();
    state.monitors.watch = Some(MonitorsWatch {
        epoch,
        _watch: watch,
    });
    let tx = ctx.tx.clone();
    let local = ctx.backend.local();
    tokio::spawn(async move {
        let unavailable = watch_status(&local, &token, epoch, &tx).await;
        // Every way out says so: update reopens a watch that ended by itself
        // and ignores one it replaced or cancelled.
        let msg = Msg::MonitorsWatchEnded { epoch, unavailable };
        let _ = tx.send(loop_message(msg));
    });
}

/// Streams the status until the watch ends; true when musterd answered
/// that it controls no display brightness.
async fn watch_status(
    local: &Client,
    token: &CancellationToken,
    epoch: u64,
    tx: &mpsc::UnboundedSender<Loop>,
) -> bool {
    let request = Req::Monitors(v1::MonitorsRequest {
        op: Some(Op::Watch(true)),
    });
    let mut call = tokio::select! {
        _ = token.cancelled() => return false,
        call = local.start(request) => match call {
            Ok(call) => call,
            Err(error) => {
                log::debug!("monitors watch: {error}");
                return false;
            }
        },
    };
    loop {
        tokio::select! {
            _ = token.cancelled() => {
                call.cancel().await;
                return false;
            }
            event = call.events.recv() => match event {
                Some(v1::event::Ev::Monitors(status)) => {
                    let msg = Msg::Monitors { epoch, status: Box::new(status) };
                    let _ = tx.send(loop_message(msg));
                }
                Some(_) => {}
                None => break,
            }
        }
    }
    tokio::select! {
        _ = token.cancelled() => false,
        answer = call.finish() => match answer {
            Ok(_) => {
                log::debug!("monitors watch: ended");
                false
            }
            Err(error) => {
                log::debug!("monitors watch: {error}");
                no_displays(&error)
            }
        },
    }
}

/// musterd's answer when it has no monitors helper on this Mac.
fn no_displays(error: &muster_rpc::Error) -> bool {
    let wanted = muster_i18n::k::daemon_errors::DEVICE_DOES_NOT_CONTROL_DISPLAY_BRIGHTNESS.name();
    matches!(
        error,
        muster_rpc::Error::Remote {
            code: v1::error::Code::Unavailable,
            text: Some(text),
            ..
        } if text.key == wanted
    )
}

/// A status from the watch.
pub(super) fn msg_status(state: &mut State, epoch: u64, status: v1::MonitorsStatus) {
    if state.monitors.watching() != Some(epoch) {
        return;
    }
    state.monitors.failures = 0;
    state.monitors.unavailable = false;
    set_status(state, status);
}

/// The watch ended. Unless it was replaced or cancelled, the view waits for
/// musterd again (or goes, when musterd controls no display) and the watch
/// reopens after 2 s, 4 s, then doubling up to 30 s.
pub(super) fn watch_ended(state: &mut State, ctx: &Ctx, epoch: u64, unavailable: bool) {
    if state.monitors.watching() != Some(epoch) {
        return;
    }
    state.monitors.watch = None;
    state.monitors.status = None;
    state.monitors.unavailable = unavailable;
    if !state.menu.supported {
        return;
    }
    let delay = super::desk::backoff(state.monitors.failures);
    state.monitors.failures = state.monitors.failures.saturating_add(1);
    state.monitors.retry += 1;
    state.monitors.reopen_in = Some(delay);
    let retry = state.monitors.retry;
    let tx = ctx.tx.clone();
    tokio::spawn(async move {
        tokio::time::sleep(delay).await;
        let _ = tx.send(loop_message(Msg::MonitorsWatchRetry { retry }));
    });
}

/// The reopen timer fired.
pub(super) fn retry(state: &mut State, ctx: &Ctx, retry: u64) {
    if retry == state.monitors.retry {
        open_watch(state, ctx);
    }
}

/// musterd answered DeviceInfo: a missing watch opens now, not at its timer.
pub(super) fn daemon_answered(state: &mut State, ctx: &Ctx) {
    open_watch(state, ctx);
}

/// The panel opened: re-read the display list and the DisplayServices
/// levels, never DDC (which `refresh` would read).
pub(super) fn list_on_open(state: &mut State, ctx: &Ctx) {
    if shown(state) {
        write(state, ctx, Op::List(true));
    }
}

/// A request's answer: the status replaces the stored one unless the watch
/// already brought a newer one, and a refused request shows until the next
/// success.
pub(super) fn msg_answer(
    state: &mut State,
    op: &'static str,
    uuid: String,
    result: Result<Box<v1::MonitorsStatus>, Error>,
) {
    let now = super::desk::now_ms();
    match result {
        Ok(status) => {
            state.monitors.unavailable = false;
            if op != LIST && op != PREVIEW {
                state.monitors.notice.clear();
            }
            if op == CONNECT {
                // A reconnect answers after the next list: a display still
                // listed as disconnected did not come back.
                if status.disconnected.iter().any(|d| d.uuid == uuid) {
                    state
                        .monitors
                        .reconnect_failed
                        .insert(uuid, (now, String::new()));
                } else {
                    state.monitors.reconnect_failed.remove(&uuid);
                }
            }
            let newer = state
                .monitors
                .status
                .as_ref()
                .is_none_or(|stored| status.rev >= stored.rev);
            if newer {
                set_status(state, *status);
            } else if let Some(stored) = &state.monitors.status {
                // The watch already said more: a display it shows back
                // is not a failed reconnect.
                let disconnected = &stored.disconnected;
                state
                    .monitors
                    .reconnect_failed
                    .retain(|uuid, _| disconnected.iter().any(|d| &d.uuid == uuid));
            }
        }
        Err(error) => {
            log::debug!("monitors {op}: {error}");
            if op == CONNECT {
                state
                    .monitors
                    .reconnect_failed
                    .insert(uuid, (now, error.shown()));
            }
            // A preview is superseded by the next one, and the panel's own
            // re-read is no person's request.
            if op != LIST && op != PREVIEW {
                state.monitors.notice = t!(monitors::REQUEST_FAILED, error = error.shown());
            }
        }
    }
}

fn set_status(state: &mut State, status: v1::MonitorsStatus) {
    let now = super::desk::now_ms();
    let open = state.menu.panel_open;
    let dismissed = &state.menu.dismissed;
    let monitors = &mut state.monitors;
    // When a condition began, as far as this core can tell. musterd outlives
    // Muster.app, so a condition in the first status after a launch may be
    // one an earlier launch saw and the person dismissed: it begins no later
    // than that stored dismissal, which keeps it hidden (§7). Any later
    // status starts a condition when it is first seen, so a failure after a
    // dismissed fallback still shows.
    let first = !std::mem::replace(&mut monitors.heard, true);
    let began = |uuid: &str| {
        let stored = first.then(|| dismissed.get(&format!("{FAILED}{uuid}")));
        stored.flatten().map_or(now, |at| at.min(now))
    };
    let failed_before: HashSet<&str> = monitors
        .status
        .iter()
        .flat_map(|s| &s.panels)
        .filter(|p| p.write() == MonitorWrite::Failed)
        .map(|p| p.uuid.as_str())
        .collect();
    let mut unseen = BTreeMap::new();
    let mut fallback = BTreeMap::new();
    for panel in &status.panels {
        let uuid = &panel.uuid;
        if panel.write() == MonitorWrite::Failed {
            // A failure the open panel showed on its row needs no row of its
            // own; one that happened while it was closed does, until the
            // next write.
            let since = monitors.failed_unseen.get(uuid).copied();
            match since {
                Some(at) => {
                    unseen.insert(uuid.clone(), at);
                }
                None if !open && !failed_before.contains(uuid.as_str()) => {
                    unseen.insert(uuid.clone(), began(uuid));
                }
                None => {}
            }
        }
        if software_fallback(panel) {
            let at = monitors
                .fallback_since
                .get(uuid)
                .copied()
                .unwrap_or_else(|| began(uuid));
            fallback.insert(uuid.clone(), at);
        }
    }
    monitors.failed_unseen = unseen;
    monitors.fallback_since = fallback;
    // A reconnect failure lasts while the display is still disconnected:
    // Forget, or its return, ends it.
    monitors
        .reconnect_failed
        .retain(|uuid, _| status.disconnected.iter().any(|d| &d.uuid == uuid));
    monitors.status = Some(status);
    // A dismissal lasts while its row would show.
    let live: HashSet<String> = rows(state).into_iter().map(|r| r.row.key).collect();
    state
        .menu
        .dismissed
        .retain(|key| !key.starts_with(PREFIX) || live.contains(key));
}

// ------------------------------------------------------------- requests

fn write(state: &mut State, ctx: &Ctx, op: Op) {
    let (what, uuid) = match &op {
        Op::List(_) => (LIST, String::new()),
        Op::SetLevel(level) if level.commit => (SET_LEVEL, level.uuid.clone()),
        Op::SetLevel(level) => (PREVIEW, level.uuid.clone()),
        Op::SetDdc(ddc) => (SET_DDC, ddc.uuid.clone()),
        Op::Disconnect(uuid) => (DISCONNECT, uuid.clone()),
        Op::Connect(uuid) => (CONNECT, uuid.clone()),
        Op::Forget(uuid) => (FORGET, uuid.clone()),
        Op::Refresh(uuid) => (REFRESH, uuid.clone()),
        Op::SetAskBeforeDim(_) => (SET_ASK_BEFORE_DIM, String::new()),
        Op::Watch(_) => ("request", String::new()),
    };
    #[cfg(test)]
    state.monitors.sent.push(op.clone());
    #[cfg(not(test))]
    let _ = &state;
    let client = ctx.backend.local();
    spawn(ctx, async move {
        let request = Req::Monitors(v1::MonitorsRequest { op: Some(op) });
        let result = match unary(&client, request).await {
            Ok(Resp::Monitors(status)) => Ok(Box::new(status)),
            Ok(_) => Err(unexpected()),
            Err(error) => Err(error),
        };
        Msg::MonitorsAnswer {
            op: what,
            uuid,
            result,
        }
    });
}

/// The display a `monitors.<uuid>` key names, while musterd lists it.
fn panel<'a>(state: &'a State, key: &str) -> Option<&'a v1::MonitorPanel> {
    let uuid = key.strip_prefix(PREFIX)?;
    state
        .monitors
        .status
        .as_ref()?
        .panels
        .iter()
        .find(|p| p.uuid == uuid)
}

/// A control that carries a value (archived ADR 0436 §2.5).
pub(super) fn intent(state: &mut State, ctx: &Ctx, intent: app::MonitorsIntent) {
    use app::monitors_intent::Op as I;
    if !shown(state) {
        return;
    }
    match intent.op {
        Some(I::SetLevel(set)) => {
            let Some(panel) = panel(state, &set.key) else {
                log::debug!("monitors: no display {:?}", set.key);
                return;
            };
            // A preview is only for a slider that applies while dragging:
            // musterd refuses one for DDC, which is written on release.
            if !set.commit && apply_mode(panel.method()).0 != ApplyMode::Continuous {
                return;
            }
            let uuid = panel.uuid.clone();
            let level = set.percent.min(100) as f32 / 100.0;
            if set.commit {
                state.monitors.committed.insert(uuid.clone(), level);
            }
            write(
                state,
                ctx,
                Op::SetLevel(v1::MonitorSetLevel {
                    uuid,
                    level,
                    commit: set.commit,
                }),
            );
        }
        Some(I::SetDdc(set)) => {
            let Some(panel) = panel(state, &set.key) else {
                log::debug!("monitors: no display {:?}", set.key);
                return;
            };
            let uuid = panel.uuid.clone();
            write(
                state,
                ctx,
                Op::SetDdc(v1::MonitorDdc {
                    uuid,
                    enabled: set.enabled,
                }),
            );
        }
        // musterd's stored setting; nothing dims here until archived ADR 0433.
        Some(I::SetAskBeforeDim(ask)) => write(state, ctx, Op::SetAskBeforeDim(ask)),
        None => {}
    }
}

/// A `PanelAction` on a `monitors…` row key. Only an action the row offers
/// now is sent: a Disconnect that would leave no display is never asked.
pub(super) fn action(state: &mut State, ctx: &Ctx, row_key: &str, id: &str) {
    if !shown(state) {
        return;
    }
    if !offers(state, row_key, id) {
        log::debug!("monitors {row_key}: no action {id:?}");
        return;
    }
    let uuid = [DISCONNECTED, RECONNECT_ROW, FAILED]
        .iter()
        .find_map(|prefix| row_key.strip_prefix(prefix))
        .or_else(|| row_key.strip_prefix(PREFIX))
        .unwrap_or_default()
        .to_owned();
    match id {
        DISCONNECT => write(state, ctx, Op::Disconnect(uuid)),
        RECONNECT => write(state, ctx, Op::Connect(uuid)),
        FORGET => write(state, ctx, Op::Forget(uuid)),
        REFRESH => write(state, ctx, Op::Refresh(uuid)),
        RETRY => retry_write(state, ctx, uuid),
        OPEN_MUSTER_SETTINGS => super::open_settings(
            state,
            ctx,
            app::OpenSettings {
                section: SettingsSection::Displays as i32,
            },
        ),
        DISMISS => state.menu.dismissed.set(row_key, super::desk::now_ms()),
        other => log::debug!("monitors {row_key}: no action {other:?}"),
    }
}

/// Whether the row `row_key` offers the enabled action `id` now.
fn offers(state: &State, row_key: &str, id: &str) -> bool {
    let offered = |actions: &[app::PanelAction]| actions.iter().any(|a| a.id == id && a.enabled);
    if row_key.starts_with(RECONNECT_ROW) || row_key.starts_with(FAILED) {
        return rows(state)
            .iter()
            .any(|item| item.row.key == row_key && offered(&item.row.actions));
    }
    let Some(view) = view(state) else {
        return false;
    };
    if row_key.starts_with(DISCONNECTED) {
        return view
            .disconnected
            .iter()
            .any(|d| d.key == row_key && offered(&d.actions));
    }
    view.groups
        .iter()
        .flat_map(|g| &g.rows)
        .any(|r| r.key == row_key && offered(&r.actions))
}

/// Try Again: the last level app-core committed for the display, or a
/// fresh read when it committed none.
fn retry_write(state: &mut State, ctx: &Ctx, uuid: String) {
    let op = match state.monitors.committed.get(&uuid) {
        Some(level) => Op::SetLevel(v1::MonitorSetLevel {
            uuid,
            level: *level,
            commit: true,
        }),
        None => Op::Refresh(uuid),
    };
    write(state, ctx, op);
}

// ------------------------------------------------------------- reading

/// The notice above the display rows while Flowbar runs with its
/// brightness sync on: musterd then writes only what a person asks for.
pub(crate) fn notice(status: &v1::MonitorsStatus) -> Option<String> {
    status
        .flowbar_brightness_sync
        .then(|| t!(monitors::FLOWBAR_BRIGHTNESS_SYNC))
}

/// DDC/CI is on for the display, but it stopped answering, so musterd sets
/// it in software (`control::Method` would pick DDC otherwise).
fn software_fallback(panel: &v1::MonitorPanel) -> bool {
    panel.method() == MonitorMethod::Software && panel.ddc_available && panel.ddc_enabled
}

fn control_method(method: MonitorMethod) -> Option<Method> {
    match method {
        MonitorMethod::DisplayServices => Some(Method::DisplayServices),
        MonitorMethod::Ddc => Some(Method::Ddc),
        MonitorMethod::Software => Some(Method::Gamma),
        MonitorMethod::None => None,
    }
}

/// When the slider applies, and how often it previews while dragging.
fn apply_mode(method: MonitorMethod) -> (ApplyMode, u32) {
    match control_method(method).map(Method::apply_mode) {
        Some(control::ApplyMode::Continuous) => {
            (ApplyMode::Continuous, PREVIEW_INTERVAL.as_millis() as u32)
        }
        Some(control::ApplyMode::OnRelease) | None => (ApplyMode::OnRelease, 0),
    }
}

fn percent(level: f32) -> u32 {
    if level.is_finite() {
        (level.clamp(0.0, 1.0) * 100.0).round() as u32
    } else {
        0
    }
}

/// The words of the detail line and of an unnamed display.
struct Words;

impl inventory::Words for Words {
    fn part(&self, part: DetailPart) -> String {
        match part {
            DetailPart::Kind { built_in: true } => t!(monitors::DETAIL_BUILT_IN),
            DetailPart::Kind { built_in: false } => t!(monitors::DETAIL_EXTERNAL),
            DetailPart::Diagonal { inches } => t!(monitors::DETAIL_DIAGONAL, inches = inches),
            DetailPart::Main => t!(monitors::DETAIL_MAIN),
            DetailPart::Resolution(size) => t!(
                monitors::DETAIL_RESOLUTION,
                width = size.width,
                height = size.height
            ),
            DetailPart::Refresh { hz } => t!(monitors::DETAIL_REFRESH, hz = hz),
        }
    }

    fn separator(&self) -> &str {
        SEPARATOR
    }

    fn unnamed(&self, built_in: bool, number: u32) -> String {
        if built_in {
            t!(monitors::UNNAMED_BUILT_IN)
        } else {
            t!(monitors::UNNAMED_EXTERNAL, number = number)
        }
    }
}

/// A display as `muster-monitors` describes it. `MonitorPanel` carries no
/// display ID, so `number` stands in for it: an unnamed external display is
/// numbered by its place among this Mac's external displays.
fn record(panel: &v1::MonitorPanel, number: u32) -> DisplayRecord {
    DisplayRecord {
        uuid: panel.uuid.clone(),
        id: number,
        name: Some(panel.name.clone()).filter(|name| !name.is_empty()),
        built_in: panel.built_in,
        main: panel.main,
        active: true,
        asleep: panel.block() == MonitorBlock::Asleep,
        points: Size {
            width: panel.points_w,
            height: panel.points_h,
        },
        pixels: Size {
            width: panel.pixels_w,
            height: panel.pixels_h,
        },
        refresh_hz: panel.refresh_hz,
        physical_mm: Size {
            width: panel.width_mm,
            height: panel.height_mm,
        },
    }
}

/// Every display's title: the system's name, or a fallback that is never
/// empty. Online displays are numbered first, then disconnected ones.
fn titles(status: &v1::MonitorsStatus) -> HashMap<String, String> {
    let mut external = 0;
    status
        .panels
        .iter()
        .chain(&status.disconnected)
        .map(|panel| {
            if !panel.built_in {
                external += 1;
            }
            let title = inventory::display_name(&record(panel, external), &Words);
            (panel.uuid.clone(), title)
        })
        .collect()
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

pub(crate) fn view(state: &State) -> Option<app::MonitorsView> {
    if !shown(state) {
        return None;
    }
    let mut view = app::MonitorsView {
        supported: true,
        scope_label: t!(menu::SCOPE_THIS_MAC),
        ..Default::default()
    };
    let Some(status) = state.monitors.status.as_ref().filter(|s| s.listed) else {
        // Until the helper has listed the displays, no display is claimed
        // and "no display" is never said.
        view.loading = true;
        view.loading_text = t!(monitors::LOADING);
        return Some(view);
    };
    view.ask_before_dim = status.ask_before_dim;
    view.ask_before_dim_label = t!(monitors::ASK_BEFORE_DIM);
    let now = super::desk::now_ms();
    let titles = titles(status);
    let title = |uuid: &str| titles.get(uuid).cloned().unwrap_or_default();
    let rows: Vec<_> = status
        .panels
        .iter()
        .map(|panel| row(panel, title(&panel.uuid), now))
        .collect();
    if !rows.is_empty() {
        let summary = if rows.len() == 1 {
            t!(monitors::GROUP_DISPLAY, count = rows.len())
        } else {
            t!(monitors::GROUP_DISPLAYS, count = rows.len())
        };
        view.groups.push(app::MonitorGroup {
            key: format!("{GROUP}{}", state.self_id),
            device_id: state.self_id.clone(),
            title: t!(menu::SCOPE_THIS_MAC),
            this_mac: true,
            expanded: true,
            presence: Presence::Online as i32,
            summary,
            rows,
        });
    }
    view.disconnected = status
        .disconnected
        .iter()
        .map(|display| app::DisconnectedMonitor {
            key: format!("{DISCONNECTED}{}", display.uuid),
            uuid: display.uuid.clone(),
            title: title(&display.uuid),
            actions: vec![
                panel_action(RECONNECT, t!(monitors::RECONNECT), ActionRole::Primary),
                panel_action(FORGET, t!(monitors::FORGET), ActionRole::Secondary),
            ],
        })
        .collect();
    if status
        .panels
        .iter()
        .all(|p| p.method() == MonitorMethod::None)
    {
        view.empty_text = t!(monitors::EMPTY);
    }
    if !state.monitors.notice.is_empty() {
        view.notice = state.monitors.notice.clone();
        view.notice_tone = Tone::Failed as i32;
    } else if let Some(text) = notice(status) {
        view.notice = text;
        view.notice_tone = Tone::Attention as i32;
    }
    Some(view)
}

fn row(panel: &v1::MonitorPanel, title: String, now: u64) -> app::MonitorRow {
    let method = panel.method();
    let write = panel.write();
    let (apply, preview_interval_ms) = apply_mode(method);
    let block = match panel.block() {
        MonitorBlock::None => DisplayBlock::None,
        MonitorBlock::Locked => DisplayBlock::Locked,
        MonitorBlock::Covered => DisplayBlock::Covered,
        MonitorBlock::Asleep => DisplayBlock::Asleep,
        MonitorBlock::NoControl => DisplayBlock::NoControl,
    };
    // A block says why nothing is written now; it outranks the write state.
    let (tone, state_text) = match block {
        DisplayBlock::Locked => (Tone::Plain, t!(monitors::BLOCK_LOCKED)),
        DisplayBlock::Covered => (Tone::Plain, t!(monitors::BLOCK_COVERED)),
        DisplayBlock::Asleep => (Tone::Plain, t!(monitors::BLOCK_ASLEEP)),
        DisplayBlock::NoControl => (Tone::Plain, t!(monitors::BLOCK_NO_CONTROL)),
        DisplayBlock::None => match write {
            MonitorWrite::Deferred => (Tone::Progress, t!(monitors::WRITE_DEFERRED)),
            MonitorWrite::Failed => (Tone::Failed, t!(monitors::WRITE_FAILED)),
            MonitorWrite::Pending => (Tone::Progress, String::new()),
            MonitorWrite::Idle | MonitorWrite::Stale => (Tone::Plain, String::new()),
        },
    };
    let mut actions = Vec::new();
    match panel.disconnect() {
        MonitorDisconnect::Allowed => actions.push(disconnect(&title)),
        MonitorDisconnect::LastDisplay => {
            let mut action = disconnect(&title);
            action.enabled = false;
            action.disabled_reason = t!(monitors::KEEP_ONE_DISPLAY);
            actions.push(action);
        }
        MonitorDisconnect::Unavailable => {}
    }
    if method == MonitorMethod::Ddc {
        actions.push(panel_action(
            REFRESH,
            t!(monitors::REFRESH),
            ActionRole::Secondary,
        ));
    }
    if write == MonitorWrite::Failed && block == DisplayBlock::None {
        actions.push(panel_action(RETRY, t!(common::RETRY), ActionRole::Primary));
    }
    // A failed write clears the target: the slider returns to the level
    // last verified.
    let has_target = panel.has_target && write != MonitorWrite::Failed;
    app::MonitorRow {
        key: format!("{PREFIX}{}", panel.uuid),
        uuid: panel.uuid.clone(),
        detail: inventory::detail_line(&record(panel, 0), &Words),
        built_in: panel.built_in,
        method: method as i32,
        method_text: method_text(panel, now),
        apply: apply as i32,
        preview_interval_ms,
        has_level: panel.has_level,
        applied_percent: if panel.has_level {
            percent(panel.level)
        } else {
            0
        },
        has_target,
        target_percent: if has_target { percent(panel.target) } else { 0 },
        write: write as i32,
        block: block as i32,
        tone: tone as i32,
        state_text,
        ddc_available: panel.ddc_available,
        ddc_enabled: panel.ddc_enabled,
        actions,
        a11y_label: t!(monitors::A11Y_BRIGHTNESS, display = title),
        title,
    }
}

/// The Control line: how brightness is changed, and how old a DDC reading
/// is once it went stale.
fn method_text(panel: &v1::MonitorPanel, now: u64) -> String {
    let method = match panel.method() {
        MonitorMethod::DisplayServices => t!(monitors::METHOD_DISPLAY_SERVICES),
        MonitorMethod::Ddc => t!(monitors::METHOD_DDC),
        MonitorMethod::Software if software_fallback(panel) => {
            t!(monitors::METHOD_SOFTWARE_FALLBACK)
        }
        MonitorMethod::Software => t!(monitors::METHOD_SOFTWARE),
        MonitorMethod::None => t!(monitors::METHOD_NONE),
    };
    if panel.write() != MonitorWrite::Stale || panel.read_unix_ms == 0 {
        return method;
    }
    let minutes = (now.saturating_sub(panel.read_unix_ms) / 60_000).max(1);
    t!(monitors::METHOD_STALE, method = method, minutes = minutes)
}

/// "Disconnect…": it turns the display off until reconnected here, so it
/// asks first.
fn disconnect(title: &str) -> app::PanelAction {
    app::PanelAction {
        confirm: Some(app::Confirm {
            title: t!(monitors::DISCONNECT_TITLE, display = title),
            message: t!(monitors::DISCONNECT_MESSAGE),
            confirm_label: t!(monitors::DISCONNECT_CONFIRM),
            cancel_label: t!(menu::CANCEL),
            offer_dont_ask: false,
        }),
        ..panel_action(
            DISCONNECT,
            t!(monitors::DISCONNECT),
            ActionRole::Destructive,
        )
    }
}

// ------------------------------------------------------------- attention

/// The rows displays add to the panel, without those the viewer dismissed
/// after they began. The menu bar orders and caps them with its own.
pub(crate) fn attention_rows(state: &State) -> Vec<AttentionItem> {
    rows(state)
        .into_iter()
        .filter(|item| {
            state
                .menu
                .dismissed
                .get(&item.row.key)
                .is_none_or(|dismissed| dismissed < item.at)
        })
        .collect()
}

fn attention(
    key: String,
    kind: AttentionKind,
    tone: Tone,
    title: String,
    detail: String,
    actions: Vec<app::PanelAction>,
) -> app::MenuAttentionRow {
    app::MenuAttentionRow {
        key,
        kind: kind as i32,
        tone: tone as i32,
        title,
        detail,
        scope_label: t!(menu::SCOPE_THIS_MAC),
        actions,
    }
}

fn rows(state: &State) -> Vec<AttentionItem> {
    let Some(status) = state.monitors.status.as_ref().filter(|_| shown(state)) else {
        return Vec::new();
    };
    let titles = titles(status);
    let title = |uuid: &str| titles.get(uuid).cloned().unwrap_or_default();
    let dismiss = || panel_action(DISMISS, t!(menu::DISMISS), ActionRole::Secondary);
    let mut rows = Vec::new();
    for (uuid, (at, error)) in &state.monitors.reconnect_failed {
        rows.push(AttentionItem {
            at: *at,
            row: attention(
                format!("{RECONNECT_ROW}{uuid}"),
                AttentionKind::AttentionReconnectFailed,
                Tone::Failed,
                t!(monitors::RECONNECT_FAILED, display = title(uuid)),
                error.clone(),
                vec![
                    panel_action(RECONNECT, t!(common::RETRY), ActionRole::Primary),
                    panel_action(FORGET, t!(monitors::FORGET), ActionRole::Secondary),
                ],
            ),
        });
    }
    for panel in &status.panels {
        let uuid = panel.uuid.as_str();
        let key = format!("{FAILED}{uuid}");
        if let Some(at) = state.monitors.failed_unseen.get(uuid) {
            rows.push(AttentionItem {
                at: *at,
                row: attention(
                    key,
                    AttentionKind::AttentionDisplayFailed,
                    Tone::Failed,
                    t!(monitors::DISPLAY_FAILED, display = title(uuid)),
                    String::new(),
                    vec![
                        panel_action(RETRY, t!(common::RETRY), ActionRole::Primary),
                        dismiss(),
                    ],
                ),
            });
        } else if let Some(at) = state.monitors.fallback_since.get(uuid) {
            let settings = app::PanelAction {
                presentation: Presentation::RaiseMainWindow as i32,
                ..panel_action(
                    OPEN_MUSTER_SETTINGS,
                    t!(menu::OPEN_SETTINGS),
                    ActionRole::Secondary,
                )
            };
            rows.push(AttentionItem {
                at: *at,
                row: attention(
                    key,
                    AttentionKind::AttentionDisplayFailed,
                    Tone::Attention,
                    t!(monitors::SOFTWARE_FALLBACK, display = title(uuid)),
                    t!(monitors::METHOD_SOFTWARE_FALLBACK),
                    vec![settings, dismiss()],
                ),
            });
        }
    }
    rows
}
