//! The menu bar summary and its ambient session feed (ADR 0017).
//!
//! On a macOS desktop the status item's panel answers "does anything need
//! me?" without the main window. Shared Rust projects all of it: the icon's
//! mode and badge, the header line, the ordered and capped rows, and the
//! "N more" counts. The shell draws them and only keeps the order of the
//! sections as fixed presentation.
//!
//! The panel reads sessions from its own feed: one catalog watch per
//! reachable service device, the same watch and page bound as the main
//! list's, but neither following that list's device filter nor stopping in
//! the background. Its messages (`Msg::MenuCatalog`) and its store
//! (`State::menu_sessions`) are separate from the main list's, whose reloads
//! re-stamp their epoch and prune their sessions by the filter. The feed is
//! kept only while the shell reports the status item shown.

use crate::daemon_text::Shown;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::*;
use crate::state::Watch;
use muster_i18n::k;
use muster_proto::app::{
    ActionRole, AttentionKind, MenuBarBadge, MenuBarMode, MenuFocus, MenuSessionKind, Presence,
    Presentation, ServiceState, Tone,
};

mod subscriptions;

/// The rows each list shows; the rest are counted in its "more" row.
pub(crate) const ATTENTION_CAP: usize = 3;
pub(crate) const SESSION_CAP: usize = 4;
pub(crate) const DEVICE_CAP: usize = 6;
/// Sessions whose acknowledged failure the viewer remembers.
pub(crate) const SEEN_CAP: usize = 500;
const SEEN_FILE: &str = "menu-seen.json";
/// Attention rows the viewer dismissed (archived ADR 0436 §7), in the same store.
const DISMISSED_FILE: &str = "menu-dismissed.json";

// Action ids a shell sends back in `MenuAction` (protocol literals). A shell
// never reads them; it acts on `PanelAction.presentation`.
/// A session row: open its conversation in the main window.
pub(crate) const OPEN: &str = "open";
/// An unseen failed turn: the viewer has seen it.
pub(crate) const DISMISS: &str = "dismiss";
/// The service card: the shell raises the main window, which hosts setup.
pub(crate) const OPEN_MUSTER: &str = "open_muster";
/// The service card: restart through the gated desktop restart.
pub(crate) const RESTART_SERVICE: &str = "restart_service";
const SERVICE_ROW: &str = "service";

/// An attention row and when its event happened, for the panel's order.
pub(crate) struct AttentionItem {
    pub at: u64,
    pub row: app::MenuAttentionRow,
}

/// What the shell reported about the menu bar, and the viewer's own
/// acknowledgements.
#[derive(Debug, Default)]
pub(crate) struct Menu {
    pub windows: Vec<app::SubscriptionWindow>,
    /// A macOS desktop core: the only place the menu bar exists. A field,
    /// like `DesktopUpdateView.supported`, so tests on any host can turn
    /// the projection on.
    pub supported: bool,
    /// The status item is shown (`MenuPanel.status_item_shown`).
    pub status_item_shown: bool,
    pub panel_open: bool,
    /// Bumped each time the panel opens: where focus goes is applied once.
    pub focus_id: u64,
    /// This Mac's daemon did not answer: the last DeviceInfo call failed,
    /// or the connection the feed's watches use has closed.
    pub service_error: Option<String>,
    pub seen: Seen,
    /// Sharing and display rows the viewer dismissed; each is kept while
    /// its row would show.
    pub dismissed: Seen,
}

impl Menu {
    pub fn new(embedded: bool) -> Self {
        Self {
            supported: !embedded && cfg!(target_os = "macos"),
            ..Default::default()
        }
    }
}

/// The viewer's acknowledgement watermark: per session, the time of the last
/// failed turn it dismissed or opened; and, in its own file, the attention
/// rows it dismissed. Kept in the app's own state directory (per viewer, so
/// another Mac's panel is unaffected) and bounded: past `SEEN_CAP` entries
/// the least recently set goes first.
#[derive(Debug, Default)]
pub(crate) struct Seen {
    dir: Option<PathBuf>,
    file: &'static str,
    /// Session key → (last seen failure, when it was set in `next` order).
    entries: HashMap<String, (u64, u64)>,
    next: u64,
}

impl Seen {
    pub fn load(dir: &Path) -> Self {
        Self::load_file(dir, SEEN_FILE)
    }

    /// The dismissed attention rows: row key → when it was dismissed.
    pub fn load_dismissed(dir: &Path) -> Self {
        Self::load_file(dir, DISMISSED_FILE)
    }

    fn load_file(dir: &Path, file: &'static str) -> Self {
        let mut seen = Self {
            dir: Some(dir.into()),
            file,
            ..Default::default()
        };
        let stored: Vec<(String, u64)> = std::fs::read(dir.join(file))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .and_then(|value| {
                value["seen"].as_array().map(|entries| {
                    entries
                        .iter()
                        .filter_map(|e| Some((e[0].as_str()?.to_owned(), e[1].as_u64()?)))
                        .collect()
                })
            })
            .unwrap_or_default();
        // Stored oldest first; the newest SEEN_CAP survive a larger file.
        let skip = stored.len().saturating_sub(SEEN_CAP);
        for (key, unix) in stored.into_iter().skip(skip) {
            seen.insert(key, unix);
        }
        seen
    }

    pub fn get(&self, key: &str) -> Option<u64> {
        self.entries.get(key).map(|(unix, _)| *unix)
    }

    /// Records that the failure at `unix` was seen; never moves an entry
    /// back in time. Saved at once.
    pub fn set(&mut self, key: &str, unix: u64) {
        let unix = self.get(key).map_or(unix, |seen| seen.max(unix));
        self.insert(key.to_owned(), unix);
        self.persist();
    }

    /// Keeps only the entries `keep` accepts; saved if any went.
    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        let before = self.entries.len();
        self.entries.retain(|key, _| keep(key));
        if self.entries.len() != before {
            self.persist();
        }
    }

    fn insert(&mut self, key: String, unix: u64) {
        self.next += 1;
        self.entries.insert(key, (unix, self.next));
        while self.entries.len() > SEEN_CAP {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, (_, order))| *order)
                .map(|(key, _)| key.clone());
            match oldest {
                Some(key) => self.entries.remove(&key),
                None => break,
            };
        }
    }

    fn ordered(&self) -> Vec<(&str, u64)> {
        let mut entries: Vec<_> = self
            .entries
            .iter()
            .map(|(key, (unix, order))| (*order, key.as_str(), *unix))
            .collect();
        entries.sort_unstable();
        entries
            .into_iter()
            .map(|(_, key, unix)| (key, unix))
            .collect()
    }

    fn persist(&self) {
        let Some(dir) = &self.dir else { return };
        let save = || -> std::io::Result<()> {
            use std::io::Write as _;
            std::fs::create_dir_all(dir)?;
            let mut temp = tempfile::NamedTempFile::new_in(dir)?;
            temp.write_all(
                serde_json::json!({ "seen": self.ordered() })
                    .to_string()
                    .as_bytes(),
            )?;
            temp.persist(dir.join(self.file))?;
            Ok(())
        };
        if let Err(error) = save() {
            log::warn!("menu bar: could not save {}: {error}", self.file);
        }
    }
}

/// One feed watch. Its messages carry `epoch`; once the watch is replaced
/// or dropped they are ignored.
pub(crate) struct FeedWatch {
    pub epoch: u64,
    pub _watch: Watch,
    /// The watch on this Mac's own daemon: a page from it shows the daemon
    /// answers.
    pub local: bool,
    /// The host refused this viewer. The watch has ended (`FEED`); opening
    /// the panel or a network change asks again.
    pub refused: bool,
}

/// The feed runs while every window is closed, so it asks less often than
/// the main list: an older host without catalog streaming is polled once a
/// minute, and a host that refuses is not asked again until the panel opens
/// or the network changes.
const FEED: super::agents::Pace = super::agents::Pace {
    snapshot_secs: 60,
    stop_on_refusal: true,
};

fn active(state: &State) -> bool {
    state.menu.supported && state.menu.status_item_shown
}

/// The session's identity as rows and the watermark name it: device,
/// provider and session ID, as `catalog::row_key` writes it.
fn session_key(device: &str, session: &v1::AgentSession) -> String {
    serde_json::to_string(&(device, &session.provider, &session.id)).unwrap()
}

// ------------------------------------------------------------- the feed

/// Brings the feed in line with reachability: a watch for every reachable
/// service device that has none, none for a device that is not reachable.
/// An offline host keeps its last report (counted in its notice); a device
/// that left the network is forgotten. Never touches a running watch, so a
/// network status that changes nothing costs nothing.
pub(super) fn sync(state: &mut State, ctx: &Ctx) {
    if !active(state) {
        state.menu_watches.clear();
        state.menu_sessions.clear();
        return;
    }
    let members: Vec<String> = state
        .service_devices()
        .into_iter()
        .map(|m| m.device_id)
        .collect();
    state.menu_sessions.retain(|id, _| members.contains(id));
    let reachable = state.reachable_service_devices();
    state
        .menu_watches
        .retain(|id, _| reachable.iter().any(|m| &m.device_id == id));
    for member in reachable {
        if !state.menu_watches.contains_key(&member.device_id) {
            open_watch(state, ctx, member);
        }
    }
}

/// New connections for every feed watch (after a network change), refused
/// ones included. The rows already known stay until the hosts answer.
pub(super) fn restart(state: &mut State, ctx: &Ctx) {
    state.menu_watches.clear();
    sync(state, ctx);
}

fn open_watch(state: &mut State, ctx: &Ctx, member: v1::MemberView) {
    state.menu_epoch += 1;
    let epoch = state.menu_epoch;
    let (watch, token) = state.new_watch();
    // As the main list does: an explicitly local member goes through the
    // local socket even before this device's ID is loaded.
    let self_id = if member.is_self {
        member.device_id.clone()
    } else {
        state.self_id.clone()
    };
    state.menu_watches.insert(
        member.device_id.clone(),
        FeedWatch {
            epoch,
            _watch: watch,
            local: member.device_id == self_id,
            refused: false,
        },
    );
    let device = member.device_id.clone();
    super::agents::spawn_catalog_watch(
        ctx,
        member.device_id,
        member.name,
        self_id,
        Vec::new(),
        None,
        token,
        FEED,
        move |update| Msg::MenuCatalog {
            device: device.clone(),
            menu_epoch: epoch,
            update,
        },
    );
}

pub(super) fn msg_catalog(
    state: &mut State,
    ctx: &Ctx,
    device: String,
    epoch: u64,
    update: CatalogUpdate,
) {
    let Some(local) = state
        .menu_watches
        .get(&device)
        .filter(|watch| watch.epoch == epoch)
        .map(|watch| watch.local)
    else {
        return;
    };
    match update {
        CatalogUpdate::Page(Ok(page)) => {
            if local {
                daemon_answered(state);
            }
            let sessions = super::agents::visible_agents(page.sessions);
            state.menu_sessions.insert(device, sessions);
        }
        // A definitive refusal: this viewer may no longer read the host's
        // sessions, so they neither show nor count. Its watch has ended.
        CatalogUpdate::Page(Err(Error::Unauthorized(reason))) => {
            log::debug!("menu bar feed for {device}: refused: {reason}");
            if let Some(watch) = state.menu_watches.get_mut(&device) {
                watch.refused = true;
            }
            state.menu_sessions.remove(&device);
        }
        CatalogUpdate::Page(Err(error)) => {
            log::debug!("menu bar feed for {device}: {error}");
            // On a desktop every feed watch goes through this Mac's daemon,
            // over one connection the core never reopens. Once it has
            // closed, the daemon is gone, whether or not a DeviceInfo call
            // has run since.
            if ctx.backend.local().is_closed() {
                state.menu.service_error = Some(error.shown());
            }
            // Otherwise the rows keep their last report while the watch
            // reconnects.
        }
        CatalogUpdate::Unavailable(removed) => {
            if let Some(rows) = state.menu_sessions.get_mut(&device) {
                rows.retain(|s| !removed.contains(&s.id));
            }
        }
    }
}

/// Whether this Mac's daemon answered the last DeviceInfo call.
pub(super) fn observe_info(state: &mut State, result: &Result<v1::DeviceInfo, Error>) {
    state.menu.service_error = result.as_ref().err().map(|e| e.shown());
}

/// The daemon spoke on its device watch or answered the feed's watch on
/// this Mac: it is reachable again, even before the next DeviceInfo call.
pub(super) fn daemon_answered(state: &mut State) {
    state.menu.service_error = None;
}

// ------------------------------------------------------------- intents

pub(super) fn panel(state: &mut State, ctx: &Ctx, panel: app::MenuPanel) {
    if !state.menu.supported {
        return;
    }
    if panel.open && !state.menu.panel_open {
        state.menu.focus_id += 1;
        state.menu.windows.clear();
        subscriptions::refresh(ctx, state.menu.focus_id);
        // The person is looking: a host that refused is asked again.
        state.menu_watches.retain(|_, watch| !watch.refused);
        // And this Mac's displays are read again (archived ADR 0436 §4).
        super::monitors::list_on_open(state, ctx);
    }
    state.menu.panel_open = panel.open;
    state.menu.status_item_shown = panel.status_item_shown;
    sync(state, ctx);
}

pub(super) fn action(state: &mut State, ctx: &Ctx, action: app::MenuAction) {
    if !state.menu.supported {
        return;
    }
    // Sharing's and displays' rows and buttons are their modules' (ADR 0017
    // §2.5).
    if super::desk::owns(&action.row_key) {
        super::desk::action(state, ctx, &action.row_key, &action.action_id);
        return;
    }
    if super::monitors::owns(&action.row_key) {
        super::monitors::action(state, ctx, &action.row_key, &action.action_id);
        return;
    }
    match action.action_id.as_str() {
        OPEN => open(state, ctx, &action.row_key),
        DISMISS => {
            if let Some((_, session)) = find(state, &action.row_key)
                && session.last_turn_outcome == "failed"
            {
                state.menu.seen.set(&action.row_key, session.last_turn_unix);
            }
        }
        // `can_restart_desktop()` and the finish-before-restart text apply.
        RESTART_SERVICE => super::network::intent_desktop_setup_action(
            state,
            ctx,
            app::DesktopSetupAction {
                action: app::desktop_setup_action::Action::Restart as i32,
            },
        ),
        // The shell raises the main window (RAISE_MAIN_WINDOW); the core
        // keeps its screen.
        OPEN_MUSTER => {}
        other => log::debug!("menu bar: no action {other:?}"),
    }
}

fn find(state: &State, key: &str) -> Option<(String, v1::AgentSession)> {
    state.menu_sessions.iter().find_map(|(device, rows)| {
        rows.iter()
            .find(|s| session_key(device, s) == key)
            .map(|s| (device.clone(), s.clone()))
    })
}

/// Opens a feed row's conversation directly. The main list's
/// `Intent.open_agent` would look the session up again among its own
/// filtered rows, where a session only the feed knows is missing.
fn open(state: &mut State, ctx: &Ctx, key: &str) {
    let Some((device, session)) = find(state, key) else {
        state.toast(t!(agents::SESSION_NOT_LISTED), true);
        return;
    };
    state.selected = device.clone();
    super::agents::show_chat(state, ctx, device, session);
}

/// A conversation was opened, from the panel or the main list: its failed
/// turn is no longer unseen.
pub(super) fn opened(state: &mut State, device: &str, session: &v1::AgentSession) {
    if !state.menu.supported {
        return;
    }
    let fed = state.menu_sessions.get(device).and_then(|rows| {
        rows.iter()
            .find(|s| s.id == session.id && s.provider == session.provider)
    });
    let failed = [Some(session), fed]
        .into_iter()
        .flatten()
        .filter(|s| s.last_turn_outcome == "failed")
        .map(|s| s.last_turn_unix)
        .max();
    if let Some(unix) = failed {
        let key = session_key(device, session);
        state.menu.seen.set(&key, unix);
    }
}

// ------------------------------------------------------------- projection

pub(crate) fn view(state: &State) -> Option<app::MenuBarView> {
    if !state.menu.supported {
        return None;
    }
    let service = service_state(state);
    let attention = attention_rows(state, service, super::desk::now_ms());
    let feed = sessions(state);
    let badge = badge(
        attention
            .iter()
            .map(attention_badge)
            .chain(feed.rows.iter().map(|row| session_badge(row.kind()))),
    );
    let summary = summary(service, &feed);
    let (mode, sharing) = super::desk::menu(state);
    let icon_label = if mode == MenuBarMode::Idle {
        t!(menu::ICON_LABEL, summary = summary)
    } else {
        t!(
            menu::ICON_LABEL_SHARING,
            summary = summary,
            sharing = sharing
        )
    };
    // musterd keeps sharing after the app quits (menu-bar-ui §4.12).
    let keeps_sharing = super::desk::quit_keeps_sharing(state);
    let (devices, devices_more) = device_rows(state);
    let focus = if attention.is_empty() {
        MenuFocus::None
    } else {
        MenuFocus::FirstAttention
    };
    let attention_more = more(attention.len(), ATTENTION_CAP);
    let sessions_more = more(feed.rows.len(), SESSION_CAP);
    let mut rows = feed.rows;
    rows.truncate(SESSION_CAP);
    Some(app::MenuBarView {
        supported: true,
        service: service as i32,
        mode: mode as i32,
        badge: badge as i32,
        icon_label,
        summary,
        attention: attention.into_iter().take(ATTENTION_CAP).collect(),
        attention_more,
        sessions_empty: if rows.is_empty() {
            t!(menu::SESSIONS_EMPTY)
        } else {
            String::new()
        },
        sessions: rows,
        sessions_more,
        offline_hosts: feed.offline,
        devices,
        devices_more,
        quit_keeps_sharing: keeps_sharing,
        quit_caption: if keeps_sharing {
            t!(desk::QUIT_CAPTION)
        } else {
            String::new()
        },
        pause_and_quit_label: if keeps_sharing {
            t!(desk::PAUSE_AND_QUIT)
        } else {
            String::new()
        },
        focus: focus as i32,
        focus_id: state.menu.focus_id,
        panel_open: state.menu.panel_open,
        subscription_windows: state
            .menu
            .windows
            .iter()
            .filter(|w| w.reset_unix > super::desk::now_ms() / 1000)
            .cloned()
            .collect(),
        ..Default::default()
    })
}

/// The icon's one badge: the highest of its sources, by the priority
/// PROBLEM › NEEDS_YOU › WORKING › NONE.
pub(crate) fn badge(sources: impl IntoIterator<Item = MenuBarBadge>) -> MenuBarBadge {
    let rank = |badge: &MenuBarBadge| match badge {
        MenuBarBadge::None => 0,
        MenuBarBadge::Working => 1,
        MenuBarBadge::NeedsYou => 2,
        MenuBarBadge::Problem => 3,
    };
    sources
        .into_iter()
        .max_by_key(rank)
        .unwrap_or(MenuBarBadge::None)
}

fn attention_badge(row: &app::MenuAttentionRow) -> MenuBarBadge {
    match (row.tone(), row.kind()) {
        (Tone::Failed, _) => MenuBarBadge::Problem,
        (_, AttentionKind::AttentionDeskInvite) => MenuBarBadge::NeedsYou,
        _ => MenuBarBadge::None,
    }
}

fn session_badge(kind: MenuSessionKind) -> MenuBarBadge {
    match kind {
        MenuSessionKind::MenuSessionNeedsApproval
        | MenuSessionKind::MenuSessionSubagentNeedsYou
        | MenuSessionKind::MenuSessionFailedUnseen => MenuBarBadge::NeedsYou,
        MenuSessionKind::MenuSessionWorking => MenuBarBadge::Working,
        MenuSessionKind::MenuSessionUnspecified => MenuBarBadge::None,
    }
}

pub(super) fn more(total: usize, cap: usize) -> Option<app::More> {
    let count = total.saturating_sub(cap);
    (count > 0).then(|| app::More {
        count: count as u32,
        label: t!(menu::MORE_IN_MUSTER, count = count),
    })
}

fn service_state(state: &State) -> ServiceState {
    if state.menu.service_error.is_some() {
        return ServiceState::ServiceUnreachable;
    }
    let Some(info) = &state.self_info else {
        return ServiceState::ServiceStarting;
    };
    // The card stands for the main window's setup page while that page is
    // open for a missing Accessibility grant (ADR 0018), so Open Muster
    // always lands on it. A page the owner closed is closed here too, and
    // the panel keeps its sessions. A grant that landed and waits for its
    // restart is the page's business; it does not hide the panel's body.
    let missing = info
        .state
        .as_ref()
        .is_some_and(|device| device.accessibility == "missing");
    if missing && crate::render::desktop_setup_visible(state) {
        return ServiceState::ServiceNeedsSetup;
    }
    ServiceState::ServiceReady
}

/// Rows that need the person (archived ADR 0436 §7). While the service is not
/// ready only its card shows. Otherwise FAILED rows come first, then the
/// kinds in the ADR's order, then the newest, then by key.
fn attention_rows(state: &State, service: ServiceState, now: u64) -> Vec<app::MenuAttentionRow> {
    if let Some(card) = service_row(state, service) {
        return vec![card];
    }
    if service != ServiceState::ServiceReady {
        return Vec::new();
    }
    let mut rows = super::desk::attention_rows(state, now);
    // ADR 0017. A migration notice must not take focus or displace an
    // actionable row. Keep the underlying sharing policy untouched.
    rows.retain(|item| item.row.kind() != AttentionKind::AttentionClipboardNotice);
    rows.extend(super::monitors::attention_rows(state));
    rows.sort_by(|a, b| {
        let order = |item: &AttentionItem| {
            (
                item.row.tone() != Tone::Failed,
                attention_rank(item.row.kind()),
                std::cmp::Reverse(item.at),
                item.row.key.clone(),
            )
        };
        order(a).cmp(&order(b))
    });
    rows.into_iter().map(|item| item.row).collect()
}

/// The attention kinds in the order archived ADR 0436 §7 lists them.
fn attention_rank(kind: AttentionKind) -> u8 {
    match kind {
        AttentionKind::AttentionService => 0,
        AttentionKind::AttentionPermission => 1,
        AttentionKind::AttentionDeskInterrupted => 2,
        AttentionKind::AttentionReconnectFailed => 3,
        AttentionKind::AttentionDisplayFailed => 4,
        AttentionKind::AttentionDeskEnded => 5,
        AttentionKind::AttentionRelayBlocked => 6,
        AttentionKind::AttentionDeskInvite => 7,
        AttentionKind::AttentionNeedsUpdate => 8,
        AttentionKind::AttentionClipboardNotice => 9,
        AttentionKind::AttentionDimResult | AttentionKind::AttentionUnspecified => 10,
    }
}

/// The service card: shown instead of the panel's body, so setup stays in
/// the main window.
fn service_row(state: &State, service: ServiceState) -> Option<app::MenuAttentionRow> {
    let open_muster = app::PanelAction {
        id: OPEN_MUSTER.into(),
        label: t!(menu::OPEN_MUSTER),
        role: ActionRole::Primary as i32,
        enabled: true,
        presentation: Presentation::RaiseMainWindow as i32,
        ..Default::default()
    };
    let (title, detail, actions) = match service {
        ServiceState::ServiceNeedsSetup => (
            t!(menu::SERVICE_NEEDS_SETUP),
            t!(menu::SERVICE_NEEDS_SETUP_DETAIL),
            vec![open_muster],
        ),
        ServiceState::ServiceUnreachable => {
            let can_restart = state.can_restart_desktop();
            let error = state.menu.service_error.clone().unwrap_or_default();
            (
                t!(menu::SERVICE_UNREACHABLE),
                t!(menu::SERVICE_UNREACHABLE_DETAIL, error = error),
                vec![
                    open_muster,
                    app::PanelAction {
                        id: RESTART_SERVICE.into(),
                        label: t!(menu::RESTART_SERVICE),
                        role: ActionRole::Secondary as i32,
                        enabled: can_restart,
                        disabled_reason: if can_restart {
                            String::new()
                        } else {
                            t!(network::FINISH_BEFORE_RESTART)
                        },
                        ..Default::default()
                    },
                ],
            )
        }
        ServiceState::ServiceReady | ServiceState::ServiceStarting => return None,
    };
    Some(app::MenuAttentionRow {
        key: SERVICE_ROW.into(),
        kind: AttentionKind::AttentionService as i32,
        tone: Tone::Failed as i32,
        title,
        detail,
        scope_label: t!(menu::SCOPE_THIS_MAC),
        actions,
    })
}

/// The panel's sessions: every row in Rust order, before the cap.
struct Feed {
    rows: Vec<app::MenuSessionRow>,
    offline: Vec<app::MenuHostNotice>,
    needs: usize,
    working: usize,
}

/// What a session shows in the panel, if anything. Waiting is never working
/// (ADR 0010): only the host's `running` makes a row WORKING, and process
/// liveness alone makes none. `child_row_waits` says that a waiting
/// descendant is a row of its own, so this session does not repeat it.
fn session_kind(
    session: &v1::AgentSession,
    seen: Option<u64>,
    child_row_waits: bool,
) -> Option<MenuSessionKind> {
    Some(if session.state == "waiting_approval" {
        MenuSessionKind::MenuSessionNeedsApproval
    } else if session.descendant_activity == "waiting_approval" && !child_row_waits {
        MenuSessionKind::MenuSessionSubagentNeedsYou
    } else if session.state == "running" {
        MenuSessionKind::MenuSessionWorking
    } else if session.last_turn_outcome == "failed"
        && seen.is_none_or(|seen| session.last_turn_unix > seen)
    {
        MenuSessionKind::MenuSessionFailedUnseen
    } else {
        return None;
    })
}

/// The sessions of one host whose waiting descendant is itself listed: a
/// Claude subsession is a catalog row, and its host also raises the wait
/// on every ancestor's `descendant_activity`. The child's NEEDS_APPROVAL
/// says it once; its ancestors do not say it again. The walk is the
/// host's (muster-agent `descendant_activity`): up through subagent and
/// subsession links, within one provider, stopping at a cycle. A wait the
/// host raised from a descendant that is not listed (a Codex subagent)
/// still shows on the ancestor, unless a listed descendant waits too: the
/// host reports one value, so the two cannot be told apart.
fn ancestors_of_waiting_rows(sessions: &[v1::AgentSession]) -> HashSet<(&str, &str)> {
    let by_id: HashMap<(&str, &str), &v1::AgentSession> = sessions
        .iter()
        .map(|s| ((s.provider.as_str(), s.id.as_str()), s))
        .collect();
    let nested =
        |s: &v1::AgentSession| matches!(s.relationship.as_str(), "subagent" | "subsession");
    let mut covered = HashSet::new();
    for child in sessions.iter().filter(|s| s.state == "waiting_approval") {
        let mut at = child;
        while nested(at) {
            let Some(parent) = by_id.get(&(at.provider.as_str(), at.parent_session_id.as_str()))
            else {
                break;
            };
            if !covered.insert((parent.provider.as_str(), parent.id.as_str())) {
                break;
            }
            at = parent;
        }
    }
    covered
}

fn kind_rank(kind: MenuSessionKind) -> u8 {
    match kind {
        MenuSessionKind::MenuSessionNeedsApproval => 0,
        MenuSessionKind::MenuSessionSubagentNeedsYou => 1,
        MenuSessionKind::MenuSessionFailedUnseen => 2,
        MenuSessionKind::MenuSessionWorking => 3,
        MenuSessionKind::MenuSessionUnspecified => 4,
    }
}

fn host_name(state: &State, device: &str, sessions: &[v1::AgentSession]) -> String {
    state
        .network
        .iter()
        .flat_map(|n| &n.members)
        .find(|m| m.device_id == device && !m.name.is_empty())
        .map(|m| m.name.clone())
        .or_else(|| {
            sessions
                .iter()
                .map(|s| s.device_name.clone())
                .find(|name| !name.is_empty())
        })
        .unwrap_or_else(|| device.to_owned())
}

fn sessions(state: &State) -> Feed {
    let mut rows = Vec::new();
    let mut offline = Vec::new();
    for (device, sessions) in &state.menu_sessions {
        let host = host_name(state, device, sessions);
        // ADR 0009: an offline host's activity cannot be confirmed. Its
        // sessions are counted in one notice, never shown as working.
        let host_offline = state.offline(device);
        let covered = ancestors_of_waiting_rows(sessions);
        let mut unconfirmed = 0;
        for session in sessions {
            let key = session_key(device, session);
            let child_row_waits =
                covered.contains(&(session.provider.as_str(), session.id.as_str()));
            let Some(kind) = session_kind(session, state.menu.seen.get(&key), child_row_waits)
            else {
                continue;
            };
            if host_offline {
                unconfirmed += 1;
                continue;
            }
            let row = session_row(state, device, &host, session, kind, key);
            rows.push((kind_rank(kind), session.updated_unix, row));
        }
        if unconfirmed > 0 {
            offline.push(app::MenuHostNotice {
                device_id: device.clone(),
                text: if unconfirmed == 1 {
                    t!(menu::HOST_OFFLINE_SESSION, host = host, count = unconfirmed)
                } else {
                    t!(
                        menu::HOST_OFFLINE_SESSIONS,
                        host = host,
                        count = unconfirmed
                    )
                },
            });
        }
    }
    // Needs-you kinds first, then working; newest first within a kind.
    rows.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.key.cmp(&b.2.key))
    });
    let rows: Vec<_> = rows.into_iter().map(|(_, _, row)| row).collect();
    let working = rows
        .iter()
        .filter(|r| r.kind() == MenuSessionKind::MenuSessionWorking)
        .count();
    Feed {
        needs: rows.len() - working,
        working,
        rows,
        offline,
    }
}

fn session_row(
    state: &State,
    device: &str,
    host: &str,
    session: &v1::AgentSession,
    kind: MenuSessionKind,
    key: String,
) -> app::MenuSessionRow {
    let client = crate::catalog::client_label(session);
    let origin_label = if client.is_empty() {
        host.to_owned()
    } else {
        format!("{client} · {host}")
    };
    let hint = match kind {
        MenuSessionKind::MenuSessionSubagentNeedsYou => t!(menu::HINT_SUBAGENT_WAITING),
        _ => crate::catalog::list_activity(
            session,
            false,
            crate::render::host_resumes_exited(state, device),
        )
        .1
        .to_owned(),
    };
    let actions = if kind == MenuSessionKind::MenuSessionFailedUnseen {
        vec![app::PanelAction {
            id: DISMISS.into(),
            label: t!(menu::DISMISS),
            role: ActionRole::Secondary as i32,
            enabled: true,
            ..Default::default()
        }]
    } else {
        Vec::new()
    };
    app::MenuSessionRow {
        key,
        kind: kind as i32,
        title: if session.title.trim().is_empty() {
            t!(menu::UNTITLED_SESSION)
        } else {
            session.title.clone()
        },
        origin_label,
        hint,
        progress: (kind == MenuSessionKind::MenuSessionWorking)
            .then(|| progress(session))
            .flatten(),
        actions,
    }
}

/// A running turn's clock and tokens as the host reported them (ADR 0010).
/// Nothing unknown is shown: no clock without a start, no count before a
/// response reports usage.
fn progress(session: &v1::AgentSession) -> Option<app::ChatTurnProgress> {
    let host = session.turn_progress.as_ref()?;
    let tokens_label = if host.tokens_known && host.output_tokens > 0 {
        crate::timeline::tokens_label(host.output_tokens)
    } else {
        String::new()
    };
    (host.started_unix > 0 || !tokens_label.is_empty()).then_some(app::ChatTurnProgress {
        started_unix: host.started_unix,
        tokens_label,
    })
}

fn summary(service: ServiceState, feed: &Feed) -> String {
    let mut parts = Vec::new();
    match service {
        ServiceState::ServiceStarting => parts.push(t!(menu::SERVICE_STARTING)),
        ServiceState::ServiceNeedsSetup => parts.push(t!(menu::SERVICE_NEEDS_SETUP)),
        ServiceState::ServiceUnreachable => parts.push(t!(menu::SERVICE_UNREACHABLE)),
        ServiceState::ServiceReady => {}
    }
    match feed.needs {
        0 => {}
        1 => parts.push(t!(menu::SESSION_NEEDS_YOU, count = 1)),
        n => parts.push(t!(menu::SESSIONS_NEED_YOU, count = n)),
    }
    match feed.working {
        0 => {}
        1 => parts.push(t!(menu::SESSION_WORKING, count = 1)),
        n => parts.push(t!(menu::SESSIONS_WORKING, count = n)),
    }
    if parts.is_empty() {
        t!(menu::NOTHING_NEEDS_YOU)
    } else {
        parts.join(" · ")
    }
}

/// Every member of the network in ADR 0020's order: this device, then the
/// online ones, then the offline ones, by name.
fn device_rows(state: &State) -> (Vec<app::MenuDeviceRow>, Option<app::More>) {
    let mut rows: Vec<_> = state
        .network
        .iter()
        .flat_map(|n| &n.members)
        .map(|m| device_row(state, m))
        .collect();
    rows.sort_by(|a, b| {
        let key = |r: &app::MenuDeviceRow| {
            (
                !r.this_device,
                r.presence() == Presence::Offline,
                r.name.to_lowercase(),
                r.device_id.clone(),
            )
        };
        key(a).cmp(&key(b))
    });
    let count = rows.len().saturating_sub(DEVICE_CAP);
    rows.truncate(DEVICE_CAP);
    let more = (count > 0).then(|| app::More {
        count: count as u32,
        label: t!(menu::ALL_DEVICES),
    });
    (rows, more)
}

/// A member's presence as the panel shows it; this device is online.
pub(super) fn member_presence(member: &v1::MemberView) -> Presence {
    if member.is_self {
        return Presence::Online;
    }
    match member.presence.as_str() {
        "online" => Presence::Online,
        "reconnecting" => Presence::Reconnecting,
        "offline" | "unreachable" => Presence::Offline,
        // An older daemon reports no presence, only the connection.
        "" if member.connected => Presence::Online,
        _ => Presence::Unknown,
    }
}

fn device_row(state: &State, member: &v1::MemberView) -> app::MenuDeviceRow {
    let presence = member_presence(member);
    let presence_text = muster_i18n::text(if member.is_self {
        k::render::DEVICE_THIS
    } else {
        match presence {
            Presence::Online => k::render::DEVICE_ONLINE,
            Presence::Reconnecting => k::render::DEVICE_RECONNECTING,
            Presence::Offline => k::render::DEVICE_OFFLINE,
            Presence::Unknown => k::render::DEVICE_CONNECTING,
        }
    });
    let kind = match member.kind.as_str() {
        "phone" => app::DeviceKindCode::DeviceKindPhone,
        "tablet" => app::DeviceKindCode::DeviceKindTablet,
        _ => match crate::render::host_services(state, &member.device_id).map(|(p, _)| p) {
            Some("macos") => app::DeviceKindCode::DeviceKindMac,
            Some("windows") => app::DeviceKindCode::DeviceKindWindows,
            Some("linux") => app::DeviceKindCode::DeviceKindLinux,
            _ => app::DeviceKindCode::DeviceKindOther,
        },
    };
    app::MenuDeviceRow {
        device_id: member.device_id.clone(),
        name: member.name.clone(),
        kind: kind as i32,
        presence: presence as i32,
        presence_text: presence_text.into(),
        this_device: member.is_self,
    }
}

#[cfg(test)]
pub(in crate::update) mod tests;
