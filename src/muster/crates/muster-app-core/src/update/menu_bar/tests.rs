//! The menu bar summary and its ambient feed (ADR 0017), against a quiet
//! shell. Devices are Mac-A (this Mac), Mac-B and Mac-C.

use super::*;
use std::collections::BTreeMap;
use std::sync::Arc;

struct QuietShell;
impl crate::Shell for QuietShell {
    fn on_view(&self, _: &[u8]) {}
    fn on_effect(&self, _: u64, _: &[u8]) {}
    fn hw_public_key(&self) -> Option<Vec<u8>> {
        None
    }
    fn hw_sign(&self, _: &[u8]) -> Option<Vec<u8>> {
        None
    }
}

/// A reducer context. Nothing reads its messages, and the tests never
/// yield, so the watches it starts do not run.
pub(in crate::update) async fn context(dir: &Path) -> Ctx {
    context_and_loop(dir).await.0
}

/// A reducer context and the loop its tasks send to, for a test that lets
/// the watches run.
pub(in crate::update) async fn context_and_loop(
    dir: &Path,
) -> (Ctx, tokio::sync::mpsc::UnboundedReceiver<crate::Loop>) {
    let shell = Arc::new(QuietShell);
    let config = crate::AppConfig {
        dir: dir.into(),
        mode: crate::Mode::Embedded {
            relay: None,
            name: "test".into(),
            kind: "phone".into(),
            bind: "127.0.0.1:0".parse().unwrap(),
            version: String::new(),
        },
        allow_loopback: true,
    };
    let backend = Arc::new(
        crate::backend::Backend::connect(&config, shell.clone())
            .await
            .unwrap(),
    );
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let ctx = Ctx {
        backend,
        shell,
        tx,
        cache: Arc::new(crate::cache::Cache::new(dir.join("cache"))),
    };
    (ctx, rx)
}

pub(in crate::update) fn member(
    id: &str,
    name: &str,
    presence: &str,
    is_self: bool,
) -> v1::MemberView {
    v1::MemberView {
        device_id: id.into(),
        name: name.into(),
        kind: "desktop".into(),
        presence: presence.into(),
        connected: presence == "online",
        is_self,
        ..Default::default()
    }
}

/// Mac-A's core on a macOS desktop, on any test host, with Mac-B and Mac-C
/// online.
pub(in crate::update) fn desktop() -> State {
    let mut state = State::new(false, Some("mac-a".into()));
    state.menu.supported = true;
    state.self_info = Some(v1::DeviceInfo {
        device_id: "mac-a".into(),
        name: "Mac-A".into(),
        kind: "desktop".into(),
        platform: "macos".into(),
        state: Some(v1::DeviceState {
            accessibility: "granted".into(),
            ..Default::default()
        }),
        ..Default::default()
    });
    state.network = Some(v1::NetworkStatus {
        has_network: true,
        self_id: "mac-a".into(),
        members: vec![
            member("mac-a", "Mac-A", "", true),
            member("mac-b", "Mac-B", "online", false),
            member("mac-c", "Mac-C", "online", false),
        ],
        ..Default::default()
    });
    state
}

fn session(id: &str, activity: &str, updated: u64) -> v1::AgentSession {
    v1::AgentSession {
        id: id.into(),
        provider: "codex".into(),
        title: format!("Task {id}"),
        state: activity.into(),
        updated_unix: updated,
        launch: "cli".into(),
        mode: "code".into(),
        ..Default::default()
    }
}

fn failed(id: &str, at: u64) -> v1::AgentSession {
    v1::AgentSession {
        last_turn_outcome: "failed".into(),
        last_turn_unix: at,
        ..session(id, "idle", at)
    }
}

/// What the feed would have stored for `device`, as its watch stamps it.
fn feed(state: &mut State, device: &str, name: &str, sessions: Vec<v1::AgentSession>) {
    let sessions = sessions
        .into_iter()
        .map(|s| v1::AgentSession {
            device_id: device.into(),
            device_name: name.into(),
            ..s
        })
        .collect();
    state.menu_sessions.insert(device.into(), sessions);
}

pub(in crate::update) fn menu(state: &State) -> app::MenuBarView {
    view(state).expect("a macOS desktop has a menu bar")
}

fn kinds(view: &app::MenuBarView) -> Vec<(String, MenuSessionKind)> {
    view.sessions
        .iter()
        .map(|r| (r.title.clone(), r.kind()))
        .collect()
}

fn key(device: &str, id: &str) -> String {
    session_key(
        device,
        &v1::AgentSession {
            id: id.into(),
            provider: "codex".into(),
            ..Default::default()
        },
    )
}

fn page(sessions: Vec<v1::AgentSession>) -> CatalogUpdate {
    CatalogUpdate::Page(Ok(v1::AgentSessionPage {
        sessions,
        ..Default::default()
    }))
}

fn epoch(state: &State, device: &str) -> u64 {
    state.menu_watches[device].epoch
}

fn epochs(state: &State) -> BTreeMap<String, u64> {
    state
        .menu_watches
        .iter()
        .map(|(device, watch)| (device.clone(), watch.epoch))
        .collect()
}

/// The feed's message from `device`'s current watch.
fn deliver(state: &mut State, ctx: &Ctx, device: &str, update: CatalogUpdate) {
    let menu_epoch = epoch(state, device);
    crate::update::msg(
        state,
        ctx,
        Msg::MenuCatalog {
            device: device.into(),
            menu_epoch,
            update,
        },
    );
}

/// A page as `device`'s watch stamps it.
fn stamped(device: &str, name: &str, sessions: Vec<v1::AgentSession>) -> CatalogUpdate {
    page(
        sessions
            .into_iter()
            .map(|s| v1::AgentSession {
                device_id: device.into(),
                device_name: name.into(),
                ..s
            })
            .collect(),
    )
}

fn setup_action(state: &mut State, ctx: &Ctx, action: app::desktop_setup_action::Action) {
    crate::update::intent(
        state,
        ctx,
        app::Intent {
            it: Some(It::DesktopSetupAction(app::DesktopSetupAction {
                action: action as i32,
            })),
        },
    );
}

fn open_panel(state: &mut State, ctx: &Ctx, open: bool) {
    panel(
        state,
        ctx,
        app::MenuPanel {
            open,
            status_item_shown: true,
        },
    );
}

fn show_item(state: &mut State, ctx: &Ctx, shown: bool) {
    panel(
        state,
        ctx,
        app::MenuPanel {
            open: false,
            status_item_shown: shown,
        },
    );
}

pub(in crate::update) fn act(state: &mut State, ctx: &Ctx, row_key: &str, action_id: &str) {
    crate::update::intent(
        state,
        ctx,
        app::Intent {
            it: Some(It::MenuAction(app::MenuAction {
                row_key: row_key.into(),
                action_id: action_id.into(),
                ..Default::default()
            })),
        },
    );
}

// ------------------------------------------------------------- projection

/// Flowbar MenuRenderTests 5 reserved height for unbounded sections; here
/// Rust caps each list and counts the rest in its "more" row.
#[test]
fn caps_rows_and_counts_more() {
    let mut state = desktop();
    feed(
        &mut state,
        "mac-b",
        "Mac-B",
        (0..6)
            .map(|i| session(&format!("b{i}"), "waiting_approval", 100 + i))
            .collect(),
    );
    feed(
        &mut state,
        "mac-c",
        "Mac-C",
        (0..3)
            .map(|i| session(&format!("c{i}"), "running", 200 + i))
            .collect(),
    );
    let network = state.network.as_mut().unwrap();
    for i in 0..5 {
        network.members.push(v1::MemberView {
            kind: "phone".into(),
            ..member(
                &format!("phone-{i}"),
                &format!("Phone {i}"),
                "online",
                false,
            )
        });
    }

    let view = menu(&state);
    assert_eq!(view.sessions.len(), SESSION_CAP);
    let sessions_more = view.sessions_more.as_ref().expect("sessions past the cap");
    assert_eq!(sessions_more.count, 5);
    assert_eq!(sessions_more.label, t!(menu::MORE_IN_MUSTER, count = 5));
    // The summary counts every row, not only those shown.
    assert_eq!(
        view.summary,
        format!(
            "{} · {}",
            t!(menu::SESSIONS_NEED_YOU, count = 6),
            t!(menu::SESSIONS_WORKING, count = 3)
        )
    );
    assert_eq!(
        view.icon_label,
        t!(menu::ICON_LABEL, summary = view.summary)
    );
    assert!(view.sessions_empty.is_empty());

    assert_eq!(view.devices.len(), DEVICE_CAP);
    let devices = view.devices_more.as_ref().expect("devices past the cap");
    assert_eq!(devices.count, 2);
    assert_eq!(devices.label, t!(menu::ALL_DEVICES));

    assert!(view.attention.len() <= ATTENTION_CAP && view.attention_more.is_none());
    let attention = more(5, ATTENTION_CAP).unwrap();
    assert_eq!(attention.count, 2);
    assert!(more(ATTENTION_CAP, ATTENTION_CAP).is_none());

    // Under every cap there is no "more" row.
    let mut state = desktop();
    feed(
        &mut state,
        "mac-b",
        "Mac-B",
        vec![session("b", "running", 1)],
    );
    let view = menu(&state);
    assert_eq!(view.sessions.len(), 1);
    assert!(view.sessions_more.is_none() && view.devices_more.is_none());
    assert_eq!(view.summary, t!(menu::SESSION_WORKING, count = 1));
}

/// The order of the panel's sections is Swift presentation (its snapshot
/// test lands with the panel, ADR 0017). The order of the rows inside the
/// Sessions section is Rust's: needs-you kinds first, then working, newest
/// first within a kind.
#[test]
fn session_rows_put_needs_you_first_then_working() {
    let mut state = desktop();
    feed(
        &mut state,
        "mac-b",
        "Mac-B",
        vec![
            session("run-new", "running", 900),
            failed("fail", 300),
            session("wait-old", "waiting_approval", 100),
            v1::AgentSession {
                descendant_activity: "waiting_approval".into(),
                ..session("child-waits", "running", 800)
            },
        ],
    );
    feed(
        &mut state,
        "mac-c",
        "Mac-C",
        vec![
            session("run-old", "running", 50),
            session("wait-new", "waiting_approval", 700),
            session("idle", "idle", 1000),
        ],
    );
    let view = menu(&state);
    use MenuSessionKind::*;
    assert_eq!(
        kinds(&view),
        [
            ("Task wait-new".into(), MenuSessionNeedsApproval),
            ("Task wait-old".into(), MenuSessionNeedsApproval),
            ("Task child-waits".into(), MenuSessionSubagentNeedsYou),
            ("Task fail".into(), MenuSessionFailedUnseen),
        ]
    );
    assert_eq!(view.sessions_more.as_ref().unwrap().count, 2);
    // The origin names the client, then the device (ADR 0009); the hint says
    // why the row is here.
    let first = &view.sessions[0];
    assert_eq!(first.origin_label, "Codex CLI · Mac-C");
    assert_eq!(first.hint, t!(sessions::HINT_WAITING));
    assert_eq!(view.sessions[2].hint, t!(menu::HINT_SUBAGENT_WAITING));
    assert_eq!(view.sessions[3].hint, t!(sessions::HINT_FAILED));
    assert_eq!(first.key, key("mac-c", "wait-new"));
    // Only an unseen failure can be dismissed; a row opens by its key.
    assert!(view.sessions[..3].iter().all(|r| r.actions.is_empty()));
    let dismiss = &view.sessions[3].actions;
    assert_eq!(dismiss.len(), 1);
    assert_eq!(dismiss[0].id, DISMISS);
    assert_eq!(dismiss[0].role(), ActionRole::Secondary);
}

/// A Claude subsession is a listed row, and its host also raises its wait
/// on every ancestor. One approval is one row and counts once; a wait the
/// host raised from a descendant that is not listed still shows on the
/// parent.
#[test]
fn waiting_subsession_counts_once() {
    let claude = |id: &str, activity: &str, parent: &str, descendants: &str| v1::AgentSession {
        provider: "claude".into(),
        parent_session_id: parent.into(),
        relationship: if parent.is_empty() { "" } else { "subsession" }.into(),
        descendant_activity: descendants.into(),
        ..session(id, activity, 1)
    };
    let mut state = desktop();
    feed(
        &mut state,
        "mac-b",
        "Mac-B",
        vec![
            // root ← middle ← leaf, and the leaf waits.
            claude("root", "idle", "", "waiting_approval"),
            claude("middle", "running", "root", "waiting_approval"),
            claude("leaf", "waiting_approval", "middle", ""),
            // A Codex parent whose waiting subagent is not listed.
            v1::AgentSession {
                descendant_activity: "waiting_approval".into(),
                ..session("codex-parent", "idle", 2)
            },
        ],
    );
    let view = menu(&state);
    use MenuSessionKind::*;
    assert_eq!(
        kinds(&view),
        [
            ("Task leaf".into(), MenuSessionNeedsApproval),
            ("Task codex-parent".into(), MenuSessionSubagentNeedsYou),
            ("Task middle".into(), MenuSessionWorking),
        ]
    );
    assert_eq!(
        view.summary,
        format!(
            "{} · {}",
            t!(menu::SESSIONS_NEED_YOU, count = 2),
            t!(menu::SESSION_WORKING, count = 1)
        )
    );

    // Only the subsession's approval: one row, counted once.
    feed(
        &mut state,
        "mac-b",
        "Mac-B",
        vec![
            claude("parent", "idle", "", "waiting_approval"),
            claude("child", "waiting_approval", "parent", ""),
        ],
    );
    let view = menu(&state);
    assert_eq!(
        kinds(&view),
        [("Task child".into(), MenuSessionNeedsApproval)]
    );
    assert_eq!(view.summary, t!(menu::SESSION_NEEDS_YOU, count = 1));
    assert_eq!(view.badge(), MenuBarBadge::NeedsYou);
}

/// PROBLEM › NEEDS_YOU › WORKING › NONE, whichever source each comes from.
#[test]
fn badge_priority_over_every_combination() {
    use MenuBarBadge::*;
    let all = [None, Working, NeedsYou, Problem];
    let rank = |b: MenuBarBadge| all.iter().position(|x| *x == b).unwrap();
    for a in all {
        for b in all {
            let expected = if rank(a) >= rank(b) { a } else { b };
            assert_eq!(badge([a, b]), expected, "{a:?} with {b:?}");
            assert_eq!(badge([b, a]), expected, "{b:?} with {a:?}");
        }
    }
    assert_eq!(badge([]), None);

    // End to end: the sessions (nothing, working, needing the person, both)
    // against the service (ready, starting, needs setup, unreachable).
    let sessions: [(&str, Vec<v1::AgentSession>); 4] = [
        ("none", vec![session("idle", "idle", 1)]),
        ("working", vec![session("run", "running", 1)]),
        ("needs", vec![session("wait", "waiting_approval", 1)]),
        (
            "both",
            vec![session("run", "running", 1), failed("fail", 2)],
        ),
    ];
    let services = [
        ServiceState::ServiceReady,
        ServiceState::ServiceStarting,
        ServiceState::ServiceNeedsSetup,
        ServiceState::ServiceUnreachable,
    ];
    for (label, rows) in &sessions {
        for service in services {
            let mut state = desktop();
            match service {
                ServiceState::ServiceReady => {}
                ServiceState::ServiceStarting => state.self_info = Option::None,
                ServiceState::ServiceNeedsSetup => {
                    let info = state.self_info.as_mut().unwrap();
                    info.state.as_mut().unwrap().accessibility = "missing".into();
                }
                ServiceState::ServiceUnreachable => {
                    state.menu.service_error = Some("connection refused".into())
                }
            }
            feed(&mut state, "mac-b", "Mac-B", rows.clone());
            let view = menu(&state);
            assert_eq!(view.service(), service, "{label}");
            let expected = match (service, *label) {
                (ServiceState::ServiceNeedsSetup | ServiceState::ServiceUnreachable, _) => Problem,
                (_, "needs" | "both") => NeedsYou,
                (_, "working") => Working,
                _ => None,
            };
            assert_eq!(view.badge(), expected, "{label} with {service:?}");
        }
    }
}

/// ADR 0010: waiting is not working. A host reports progress while a turn
/// waits for approval too; the row shows it only while the turn runs.
#[test]
fn waiting_has_no_progress_and_running_does() {
    let progress = Some(v1::TurnProgress {
        started_unix: 1_000,
        output_tokens: 3_400,
        tokens_known: true,
    });
    let mut state = desktop();
    feed(
        &mut state,
        "mac-b",
        "Mac-B",
        vec![
            v1::AgentSession {
                turn_progress: progress,
                ..session("wait", "waiting_approval", 2)
            },
            v1::AgentSession {
                turn_progress: progress,
                ..session("run", "running", 1)
            },
            session("run-unknown", "running", 0),
        ],
    );
    let view = menu(&state);
    let row = |title: &str| view.sessions.iter().find(|r| r.title == title).unwrap();
    let waiting = row("Task wait");
    assert_eq!(waiting.kind(), MenuSessionKind::MenuSessionNeedsApproval);
    assert!(waiting.progress.is_none());
    let running = row("Task run");
    assert_eq!(running.kind(), MenuSessionKind::MenuSessionWorking);
    assert_eq!(
        running.progress,
        Some(app::ChatTurnProgress {
            started_unix: 1_000,
            tokens_label: crate::timeline::tokens_label(3_400),
        })
    );
    // Nothing unknown is shown: no clock and no count without the host's.
    assert!(row("Task run-unknown").progress.is_none());
}

/// A live process alone is not a running turn (ADR 0009's active badge
/// covers liveness; the panel's WORKING does not).
#[test]
fn process_alive_without_running_turn_is_not_working() {
    let mut state = desktop();
    feed(
        &mut state,
        "mac-b",
        "Mac-B",
        vec![
            v1::AgentSession {
                process_state: "running".into(),
                ..session("idle", "idle", 1)
            },
            v1::AgentSession {
                process_state: "running".into(),
                ..session("unknown", "unknown", 2)
            },
            v1::AgentSession {
                descendant_activity: "running".into(),
                ..session("parent", "idle", 3)
            },
        ],
    );
    let view = menu(&state);
    assert!(view.sessions.is_empty());
    assert_eq!(view.badge(), MenuBarBadge::None);
    assert_eq!(view.sessions_empty, t!(menu::SESSIONS_EMPTY));
    assert_eq!(view.summary, t!(menu::NOTHING_NEEDS_YOU));
}

/// ADR 0009: an offline host's activity cannot be confirmed. Its sessions
/// that needed the person or were working become one notice, and count for
/// nothing else.
#[test]
fn offline_host_gives_one_notice_and_no_rows() {
    let mut state = desktop();
    state.network.as_mut().unwrap().members[2].presence = "offline".into();
    feed(
        &mut state,
        "mac-c",
        "Mac-C",
        vec![
            session("wait", "waiting_approval", 1),
            session("run", "running", 2),
            session("idle", "idle", 3),
        ],
    );
    feed(
        &mut state,
        "mac-b",
        "Mac-B",
        vec![session("idle", "idle", 1)],
    );
    let view = menu(&state);
    assert!(view.sessions.is_empty());
    assert_eq!(view.badge(), MenuBarBadge::None);
    assert_eq!(
        view.offline_hosts,
        [app::MenuHostNotice {
            device_id: "mac-c".into(),
            text: t!(menu::HOST_OFFLINE_SESSIONS, host = "Mac-C", count = 2),
        }]
    );
    assert_eq!(view.summary, t!(menu::NOTHING_NEEDS_YOU));

    // One session reads in the singular; a host with nothing to confirm
    // gets no notice.
    feed(
        &mut state,
        "mac-c",
        "Mac-C",
        vec![session("run", "running", 2)],
    );
    state.network.as_mut().unwrap().members[1].presence = "unreachable".into();
    let view = menu(&state);
    assert_eq!(
        view.offline_hosts,
        [app::MenuHostNotice {
            device_id: "mac-c".into(),
            text: t!(menu::HOST_OFFLINE_SESSION, host = "Mac-C", count = 1),
        }]
    );
}

#[test]
fn devices_follow_presence_order() {
    let mut state = desktop();
    let network = state.network.as_mut().unwrap();
    network.members[2].presence = "offline".into();
    network
        .members
        .push(member("mac-d", "alpha", "reconnecting", false));
    network.members.push(v1::MemberView {
        kind: "phone".into(),
        ..member("phone", "Phone", "online", false)
    });
    state.known_hosts.insert(
        "mac-b".into(),
        crate::state::KnownHost {
            platform: "windows".into(),
            services: Vec::new(),
        },
    );
    let view = menu(&state);
    let rows: Vec<_> = view
        .devices
        .iter()
        .map(|d| (d.device_id.as_str(), d.presence(), d.kind()))
        .collect();
    use app::DeviceKindCode::*;
    assert_eq!(
        rows,
        [
            ("mac-a", Presence::Online, DeviceKindMac),
            ("mac-d", Presence::Reconnecting, DeviceKindOther),
            ("mac-b", Presence::Online, DeviceKindWindows),
            ("phone", Presence::Online, DeviceKindPhone),
            ("mac-c", Presence::Offline, DeviceKindOther),
        ]
    );
    assert!(view.devices[0].this_device);
    assert_eq!(view.devices[0].presence_text, t!(render::DEVICE_THIS));
    assert_eq!(view.devices[4].presence_text, t!(render::DEVICE_OFFLINE));
}

/// The service card: at least one action and at most one PRIMARY, which
/// raises the main window; Restart goes through the gated restart.
#[test]
fn every_attention_row_has_one_primary_at_most() {
    let mut state = desktop();
    assert!(menu(&state).attention.is_empty());

    let info = state.self_info.as_mut().unwrap();
    info.state.as_mut().unwrap().accessibility = "missing".into();
    let view = menu(&state);
    assert_eq!(view.service(), ServiceState::ServiceNeedsSetup);
    assert_eq!(view.focus(), MenuFocus::FirstAttention);
    let card = &view.attention[0];
    assert_eq!(card.kind(), AttentionKind::AttentionService);
    assert_eq!(card.tone(), Tone::Failed);
    assert_eq!(card.title, t!(menu::SERVICE_NEEDS_SETUP));
    assert_eq!(card.actions.len(), 1);
    assert_eq!(card.actions[0].id, OPEN_MUSTER);
    assert_eq!(
        card.actions[0].presentation(),
        Presentation::RaiseMainWindow
    );

    state.menu.service_error = Some("connection refused".into());
    state.busy = 1;
    let view = menu(&state);
    let card = &view.attention[0];
    assert_eq!(card.title, t!(menu::SERVICE_UNREACHABLE));
    assert_eq!(
        card.detail,
        t!(
            menu::SERVICE_UNREACHABLE_DETAIL,
            error = "connection refused"
        )
    );
    let ids: Vec<_> = card.actions.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(ids, [OPEN_MUSTER, RESTART_SERVICE]);
    let restart = &card.actions[1];
    assert!(!restart.enabled);
    assert_eq!(restart.disabled_reason, t!(network::FINISH_BEFORE_RESTART));
    assert_eq!(restart.presentation(), Presentation::None);

    for card in menu(&state).attention {
        assert!(!card.actions.is_empty(), "{:?}", card.kind());
        let primary = card
            .actions
            .iter()
            .filter(|a| a.role() == ActionRole::Primary)
            .count();
        assert!(primary <= 1, "{:?}", card.kind());
    }
}

/// ADR 0018: the owner may close the setup page. The card stands for that
/// page (Open Muster lands on it), so once it is closed the panel is ready
/// and keeps its sessions; showing the page again brings the card back.
#[tokio::test]
async fn closed_setup_page_keeps_the_sessions() {
    use app::desktop_setup_action::Action;
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let mut state = desktop();
    let device = |state: &State| state.self_info.as_ref().unwrap().state.clone().unwrap();
    let mut missing = device(&state);
    missing.accessibility = "missing".into();
    state.self_info.as_mut().unwrap().state = Some(missing);
    feed(
        &mut state,
        "mac-b",
        "Mac-B",
        vec![session("wait", "waiting_approval", 1)],
    );
    let view = menu(&state);
    assert_eq!(view.service(), ServiceState::ServiceNeedsSetup);
    assert_eq!(
        view.attention[0].detail,
        t!(menu::SERVICE_NEEDS_SETUP_DETAIL)
    );
    assert!(crate::render::desktop_setup_visible(&state));

    setup_action(&mut state, &ctx, Action::Dismiss);
    assert!(!crate::render::desktop_setup_visible(&state));
    let view = menu(&state);
    assert_eq!(view.service(), ServiceState::ServiceReady);
    assert!(view.attention.is_empty());
    assert_eq!(
        kinds(&view),
        [(
            "Task wait".into(),
            MenuSessionKind::MenuSessionNeedsApproval
        )]
    );
    assert_eq!(view.badge(), MenuBarBadge::NeedsYou);
    assert_eq!(view.summary, t!(menu::SESSION_NEEDS_YOU, count = 1));

    setup_action(&mut state, &ctx, Action::Show);
    assert_eq!(menu(&state).service(), ServiceState::ServiceNeedsSetup);

    // A grant that landed in this session reopens the page to offer its
    // restart. That is the page's business: the panel is ready.
    let mut granted = device(&state);
    granted.accessibility = "granted".into();
    state.self_info.as_mut().unwrap().state = Some(granted);
    state.desktop_accessibility_granted = true;
    assert!(crate::render::desktop_setup_visible(&state));
    assert_eq!(menu(&state).service(), ServiceState::ServiceReady);
}

#[tokio::test]
async fn restart_service_uses_the_gated_restart() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let mut state = desktop();
    state.menu.service_error = Some("connection refused".into());
    state.busy = 1;
    act(&mut state, &ctx, SERVICE_ROW, RESTART_SERVICE);
    assert!(state.effects.is_empty());
    assert_eq!(
        state.desktop_setup_error,
        t!(network::FINISH_BEFORE_RESTART)
    );
    state.busy = 0;
    act(&mut state, &ctx, SERVICE_ROW, RESTART_SERVICE);
    assert_eq!(
        state.effects.values().collect::<Vec<_>>(),
        [&EffectKind::DesktopHelper]
    );
}

/// A failed DeviceInfo call shows the service card; the daemon speaking
/// again on its device watch takes it away before the next call.
#[tokio::test]
async fn service_card_clears_when_the_daemon_answers() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let mut state = desktop();
    crate::update::msg(
        &mut state,
        &ctx,
        Msg::Info(Err(Error::Unavailable("connection refused".into()))),
    );
    let view = menu(&state);
    assert_eq!(view.service(), ServiceState::ServiceUnreachable);
    assert_eq!(view.badge(), MenuBarBadge::Problem);
    assert!(view.summary.starts_with(&t!(menu::SERVICE_UNREACHABLE)));

    crate::update::msg(
        &mut state,
        &ctx,
        Msg::DeviceState(v1::DeviceState {
            accessibility: "granted".into(),
            ..Default::default()
        }),
    );
    let view = menu(&state);
    assert_eq!(view.service(), ServiceState::ServiceReady);
    assert!(view.attention.is_empty());
    assert_eq!(view.badge(), MenuBarBadge::None);
    assert_eq!(view.summary, t!(menu::NOTHING_NEEDS_YOU));
}

/// While every window is closed no DeviceInfo call runs. The feed's
/// watches all go through this Mac's daemon, so a feed error on a closed
/// connection is enough to show the card; a page from the daemon's own
/// watch takes it away. A remote host's error alone says nothing about
/// this Mac's daemon.
#[tokio::test]
async fn closed_daemon_connection_shows_unreachable() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let mut state = desktop();
    show_item(&mut state, &ctx, true);
    assert!(state.menu_watches["mac-a"].local);
    assert!(!state.menu_watches["mac-b"].local);
    deliver(
        &mut state,
        &ctx,
        "mac-b",
        stamped("mac-b", "Mac-B", vec![session("b", "running", 1)]),
    );

    deliver(
        &mut state,
        &ctx,
        "mac-b",
        CatalogUpdate::Page(Err(Error::Unavailable("peer timed out".into()))),
    );
    let view = menu(&state);
    assert_eq!(view.service(), ServiceState::ServiceReady);
    assert_eq!(view.sessions.len(), 1, "the rows keep their last report");

    ctx.backend.local().close();
    deliver(
        &mut state,
        &ctx,
        "mac-b",
        CatalogUpdate::Page(Err(Error::Unavailable("closed".into()))),
    );
    let view = menu(&state);
    assert_eq!(view.service(), ServiceState::ServiceUnreachable);
    assert_eq!(view.badge(), MenuBarBadge::Problem);
    assert_eq!(
        view.attention[0].detail,
        t!(
            menu::SERVICE_UNREACHABLE_DETAIL,
            error = "unavailable: closed"
        )
    );

    // The daemon's own watch answers: it is reachable. A remote page does
    // not say so.
    deliver(&mut state, &ctx, "mac-b", stamped("mac-b", "Mac-B", vec![]));
    assert_eq!(menu(&state).service(), ServiceState::ServiceUnreachable);
    deliver(&mut state, &ctx, "mac-a", stamped("mac-a", "Mac-A", vec![]));
    assert_eq!(menu(&state).service(), ServiceState::ServiceReady);
}

// ------------------------------------------------------------- watermark

#[tokio::test]
async fn dismissed_failure_stays_hidden_until_a_newer_one() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let mut state = desktop();
    state.menu.seen = Seen::load(dir.path());
    feed(&mut state, "mac-b", "Mac-B", vec![failed("s", 100)]);
    let view = menu(&state);
    assert_eq!(
        kinds(&view),
        [("Task s".into(), MenuSessionKind::MenuSessionFailedUnseen)]
    );
    assert_eq!(view.badge(), MenuBarBadge::NeedsYou);

    act(&mut state, &ctx, &key("mac-b", "s"), DISMISS);
    let view = menu(&state);
    assert!(view.sessions.is_empty());
    assert_eq!(view.badge(), MenuBarBadge::None);
    // The watermark is the viewer's, kept across launches.
    assert_eq!(Seen::load(dir.path()).get(&key("mac-b", "s")), Some(100));

    // A newer failure of the same session is unseen again.
    feed(&mut state, "mac-b", "Mac-B", vec![failed("s", 200)]);
    assert_eq!(menu(&state).sessions.len(), 1);
    // Opening its conversation sees it, from any list.
    let session = state.menu_sessions["mac-b"][0].clone();
    agents::show_chat(&mut state, &ctx, "mac-b".into(), session);
    assert!(menu(&state).sessions.is_empty());
    assert_eq!(state.menu.seen.get(&key("mac-b", "s")), Some(200));
}

#[test]
fn watermark_keeps_the_newest_500() {
    let dir = tempfile::tempdir().unwrap();
    let mut seen = Seen::load(dir.path());
    for i in 0..=SEEN_CAP {
        seen.set(&format!("k{i}"), i as u64);
    }
    assert_eq!(seen.entries.len(), SEEN_CAP);
    assert_eq!(seen.get("k0"), Option::None);
    assert_eq!(seen.get("k1"), Some(1));
    // Setting an entry again makes it the newest; it never moves back.
    seen.set("k1", 0);
    assert_eq!(seen.get("k1"), Some(1));
    seen.set("new", 7);
    assert_eq!(seen.get("k2"), Option::None);
    assert_eq!(seen.get("k1"), Some(1));

    let reloaded = Seen::load(dir.path());
    assert_eq!(reloaded.entries.len(), SEEN_CAP);
    assert_eq!(reloaded.ordered(), seen.ordered());
    assert_eq!(reloaded.ordered().last(), Some(&("new", 7)));
}

// ------------------------------------------------------------- the feed

#[tokio::test]
async fn ambient_watch_survives_background() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let mut state = desktop();
    show_item(&mut state, &ctx, true);
    let watched: Vec<_> = state.menu_watches.keys().cloned().collect();
    assert_eq!(watched.len(), 3, "{watched:?}");
    let epochs: Vec<_> = watched.iter().map(|d| epoch(&state, d)).collect();

    crate::update::lifecycle(&mut state, &ctx, app::Lifecycle::Background);
    assert!(state.catalog_watches.is_empty());
    assert_eq!(
        watched.iter().map(|d| epoch(&state, d)).collect::<Vec<_>>(),
        epochs
    );
    assert!(
        state
            .menu_watches
            .values()
            .all(|w| !w._watch.token.is_cancelled())
    );

    // A presence change ends only the watch of the host that left.
    let mut status = state.network.clone().unwrap();
    status.members[2].presence = "offline".into();
    crate::update::msg(&mut state, &ctx, Msg::Network(status));
    assert!(!state.menu_watches.contains_key("mac-c"));
    assert_eq!(
        epoch(&state, "mac-b"),
        epochs[watched.iter().position(|d| d == "mac-b").unwrap()]
    );

    // Hiding the item ends the feed and forgets what it heard.
    let tokens: Vec<_> = state
        .menu_watches
        .values()
        .map(|w| w._watch.token.clone())
        .collect();
    feed(
        &mut state,
        "mac-b",
        "Mac-B",
        vec![session("s", "running", 1)],
    );
    show_item(&mut state, &ctx, false);
    assert!(state.menu_watches.is_empty() && state.menu_sessions.is_empty());
    assert!(tokens.iter().all(|t| t.is_cancelled()));

    // And so does `cancel_all`.
    show_item(&mut state, &ctx, true);
    assert!(!state.menu_watches.is_empty());
    state.cancel_all();
    assert!(state.menu_watches.is_empty());
}

#[tokio::test]
async fn feed_survives_background_while_main_list_watches_all() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let mut state = desktop();
    state.agents.device_id = "*".into();
    agents::open_agents(&mut state, &ctx);
    assert_eq!(state.catalog_watches.len(), 3);
    show_item(&mut state, &ctx, true);

    crate::update::lifecycle(&mut state, &ctx, app::Lifecycle::Background);
    assert!(state.catalog_watches.is_empty());
    let current = epoch(&state, "mac-b");
    // A message from a replaced watch is not the feed's.
    crate::update::msg(
        &mut state,
        &ctx,
        Msg::MenuCatalog {
            device: "mac-b".into(),
            menu_epoch: current + 1000,
            update: page(vec![session("stale", "waiting_approval", 1)]),
        },
    );
    assert!(menu(&state).sessions.is_empty());
    crate::update::msg(
        &mut state,
        &ctx,
        Msg::MenuCatalog {
            device: "mac-b".into(),
            menu_epoch: current,
            update: page(vec![v1::AgentSession {
                device_id: "mac-b".into(),
                device_name: "Mac-B".into(),
                ..session("s", "waiting_approval", 1)
            }]),
        },
    );
    let view = menu(&state);
    assert_eq!(
        kinds(&view),
        [("Task s".into(), MenuSessionKind::MenuSessionNeedsApproval)]
    );
    assert_eq!(view.badge(), MenuBarBadge::NeedsYou);
    // It never lands in the main list's store.
    assert!(state.agents.sessions.is_empty());

    // The host stops offering it.
    crate::update::msg(
        &mut state,
        &ctx,
        Msg::MenuCatalog {
            device: "mac-b".into(),
            menu_epoch: current,
            update: CatalogUpdate::Unavailable(vec!["s".into()]),
        },
    );
    assert!(menu(&state).sessions.is_empty());
}

#[tokio::test]
async fn feed_survives_filter_change() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let mut state = desktop();
    state.agents.device_id = "*".into();
    agents::open_agents(&mut state, &ctx);
    show_item(&mut state, &ctx, true);
    let before = (epoch(&state, "mac-b"), epoch(&state, "mac-c"));
    let agents_epoch = state.agents_epoch;

    agents::intent_open_agents(
        &mut state,
        &ctx,
        app::OpenAgents {
            device_id: "mac-b".into(),
        },
    );
    assert_ne!(state.agents_epoch, agents_epoch);
    assert_eq!(state.catalog_watches.len(), 1);
    assert_eq!(
        (epoch(&state, "mac-b"), epoch(&state, "mac-c")),
        before,
        "the feed ignores the main list's filter"
    );
    crate::update::msg(
        &mut state,
        &ctx,
        Msg::MenuCatalog {
            device: "mac-c".into(),
            menu_epoch: before.1,
            update: page(vec![v1::AgentSession {
                device_id: "mac-c".into(),
                device_name: "Mac-C".into(),
                ..session("c", "waiting_approval", 1)
            }]),
        },
    );
    assert_eq!(
        kinds(&menu(&state)),
        [("Task c".into(), MenuSessionKind::MenuSessionNeedsApproval)]
    );
}

/// A host that refuses this viewer: its rows go and count for nothing, its
/// watch ends, and it is asked again only when the panel opens (or the
/// network changes). A transient error keeps the rows.
#[tokio::test]
async fn refusing_host_drops_its_rows_until_asked_again() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let mut state = desktop();
    show_item(&mut state, &ctx, true);
    deliver(
        &mut state,
        &ctx,
        "mac-b",
        stamped("mac-b", "Mac-B", vec![session("b", "waiting_approval", 1)]),
    );
    deliver(
        &mut state,
        &ctx,
        "mac-b",
        CatalogUpdate::Page(Err(Error::Rpc("internal".into()))),
    );
    assert_eq!(menu(&state).sessions.len(), 1);

    let refused_epoch = epoch(&state, "mac-b");
    deliver(
        &mut state,
        &ctx,
        "mac-b",
        CatalogUpdate::Page(Err(Error::Unauthorized("access revoked".into()))),
    );
    let view = menu(&state);
    assert!(view.sessions.is_empty() && view.offline_hosts.is_empty());
    assert_eq!(view.badge(), MenuBarBadge::None);
    assert_eq!(view.summary, t!(menu::NOTHING_NEEDS_YOU));
    assert!(!state.menu_sessions.contains_key("mac-b"));
    assert!(state.menu_watches["mac-b"].refused);

    // A network status does not ask again; nor does a closed panel.
    let status = state.network.clone().unwrap();
    crate::update::msg(&mut state, &ctx, Msg::Network(status));
    assert_eq!(epoch(&state, "mac-b"), refused_epoch);
    open_panel(&mut state, &ctx, false);
    assert_eq!(epoch(&state, "mac-b"), refused_epoch);

    // Opening the panel does, with a new watch; the others keep theirs.
    let others = (epoch(&state, "mac-a"), epoch(&state, "mac-c"));
    open_panel(&mut state, &ctx, true);
    assert_ne!(epoch(&state, "mac-b"), refused_epoch);
    assert!(!state.menu_watches["mac-b"].refused);
    assert_eq!((epoch(&state, "mac-a"), epoch(&state, "mac-c")), others);
    deliver(
        &mut state,
        &ctx,
        "mac-b",
        stamped("mac-b", "Mac-B", vec![session("b", "waiting_approval", 1)]),
    );
    assert_eq!(menu(&state).sessions.len(), 1);
}

/// `Lifecycle::NetworkChanged` gives every host a new watch, refused ones
/// included. The rows already known stay until the hosts answer, and a
/// message from a replaced watch is dropped.
#[tokio::test]
async fn network_change_reconnects_every_watch_and_keeps_rows() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let mut state = desktop();
    show_item(&mut state, &ctx, true);
    deliver(
        &mut state,
        &ctx,
        "mac-b",
        stamped("mac-b", "Mac-B", vec![session("b", "waiting_approval", 1)]),
    );
    deliver(
        &mut state,
        &ctx,
        "mac-c",
        CatalogUpdate::Page(Err(Error::Unauthorized(String::new().into()))),
    );
    let before = epochs(&state);
    let tokens: Vec<_> = state
        .menu_watches
        .values()
        .map(|w| w._watch.token.clone())
        .collect();

    crate::update::lifecycle(&mut state, &ctx, app::Lifecycle::NetworkChanged);
    let after = epochs(&state);
    assert_eq!(
        after.keys().collect::<Vec<_>>(),
        before.keys().collect::<Vec<_>>()
    );
    assert!(
        after.iter().all(|(device, epoch)| before[device] < *epoch),
        "{before:?} → {after:?}"
    );
    assert!(tokens.iter().all(|t| t.is_cancelled()));
    assert!(state.menu_watches.values().all(|w| !w.refused));
    assert_eq!(
        kinds(&menu(&state)),
        [("Task b".into(), MenuSessionKind::MenuSessionNeedsApproval)]
    );

    // The replaced watch's last words are not the feed's.
    crate::update::msg(
        &mut state,
        &ctx,
        Msg::MenuCatalog {
            device: "mac-b".into(),
            menu_epoch: before["mac-b"],
            update: stamped("mac-b", "Mac-B", Vec::new()),
        },
    );
    assert_eq!(menu(&state).sessions.len(), 1);
    deliver(
        &mut state,
        &ctx,
        "mac-b",
        stamped("mac-b", "Mac-B", Vec::new()),
    );
    assert!(menu(&state).sessions.is_empty());
}

/// An offline host keeps its last report, as one notice, until it leaves
/// the network; then the feed forgets it.
#[tokio::test]
async fn offline_host_keeps_its_report_until_it_leaves() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let mut state = desktop();
    show_item(&mut state, &ctx, true);
    deliver(
        &mut state,
        &ctx,
        "mac-c",
        stamped(
            "mac-c",
            "Mac-C",
            vec![
                session("wait", "waiting_approval", 1),
                session("run", "running", 2),
            ],
        ),
    );
    assert_eq!(menu(&state).sessions.len(), 2);

    let mut status = state.network.clone().unwrap();
    status.members[2].presence = "offline".into();
    crate::update::msg(&mut state, &ctx, Msg::Network(status.clone()));
    assert!(!state.menu_watches.contains_key("mac-c"));
    assert_eq!(state.menu_sessions["mac-c"].len(), 2);
    let view = menu(&state);
    assert!(view.sessions.is_empty());
    assert_eq!(
        view.offline_hosts,
        [app::MenuHostNotice {
            device_id: "mac-c".into(),
            text: t!(menu::HOST_OFFLINE_SESSIONS, host = "Mac-C", count = 2),
        }]
    );

    status.members.remove(2);
    crate::update::msg(&mut state, &ctx, Msg::Network(status));
    assert!(!state.menu_sessions.contains_key("mac-c"));
    let view = menu(&state);
    assert!(view.offline_hosts.is_empty() && view.sessions.is_empty());
    assert_eq!(view.devices.len(), 2);
}

/// A running feed watch stamps what it sends with its own device and
/// epoch, so its messages land and a replaced watch's do not. The embedded
/// test backend refuses the synthetic device IDs at once, which is enough
/// to see the stamps.
#[tokio::test]
async fn spawned_watch_delivers_its_device_and_epoch() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, mut rx) = context_and_loop(dir.path()).await;
    let mut state = desktop();
    show_item(&mut state, &ctx, true);
    let expected = epochs(&state);
    let mut heard = BTreeMap::new();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    while !(heard.contains_key("mac-b") && heard.contains_key("mac-c")) {
        let next = tokio::time::timeout_at(deadline, rx.recv())
            .await
            .expect("both remote watches report")
            .expect("the loop stays open");
        let crate::Loop::Msg(msg) = next else {
            continue;
        };
        let Msg::MenuCatalog {
            device, menu_epoch, ..
        } = *msg
        else {
            continue;
        };
        assert_eq!(expected.get(&device), Some(&menu_epoch), "{device}");
        heard.insert(device, menu_epoch);
    }
}

#[tokio::test]
async fn open_feed_only_session_opens_chat() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let mut state = desktop();
    state.agents.device_id = "mac-b".into();
    feed(
        &mut state,
        "mac-c",
        "Mac-C",
        vec![session("c", "waiting_approval", 1)],
    );
    // The main list's own path refuses it: it is not among its rows.
    agents::intent_open_agent(
        &mut state,
        &ctx,
        app::OpenAgent {
            session: "c".into(),
            device_id: "mac-c".into(),
        },
    );
    assert!(state.chat.is_none());
    assert_eq!(state.toasts.len(), 1);
    state.toasts.clear();

    let row = menu(&state).sessions[0].key.clone();
    act(&mut state, &ctx, &row, OPEN);
    assert!(state.toasts.is_empty(), "{:?}", state.toasts);
    let chat = state.chat.as_ref().expect("the chat opened");
    assert_eq!(
        (chat.device.as_str(), chat.session.id.as_str()),
        ("mac-c", "c")
    );
    assert_eq!(chat.session.state, "waiting_approval");
    assert_eq!(state.selected, "mac-c");
    assert_eq!(state.screen, Screen::Chat);
}

#[tokio::test]
async fn open_after_background_opens_chat() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let mut state = desktop();
    show_item(&mut state, &ctx, true);
    crate::update::lifecycle(&mut state, &ctx, app::Lifecycle::Background);
    let current = epoch(&state, "mac-b");
    crate::update::msg(
        &mut state,
        &ctx,
        Msg::MenuCatalog {
            device: "mac-b".into(),
            menu_epoch: current,
            update: page(vec![v1::AgentSession {
                device_id: "mac-b".into(),
                device_name: "Mac-B".into(),
                ..session("b", "running", 1)
            }]),
        },
    );
    act(&mut state, &ctx, &key("mac-b", "b"), OPEN);
    let chat = state.chat.as_ref().expect("the chat opened");
    assert_eq!(
        (chat.device.as_str(), chat.session.id.as_str()),
        ("mac-b", "b")
    );
    assert!(state.toasts.is_empty(), "{:?}", state.toasts);

    // A row that has gone says so instead of opening something else.
    act(&mut state, &ctx, &key("mac-b", "gone"), OPEN);
    assert_eq!(state.toasts.len(), 1);
    assert_eq!(state.chat.as_ref().unwrap().session.id, "b");
}

#[tokio::test]
async fn open_from_panel_uses_same_draft_key() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    for mode in ["code", "chat"] {
        let mut state = desktop();
        let listed = v1::AgentSession {
            device_id: "mac-b".into(),
            device_name: "Mac-B".into(),
            mode: mode.into(),
            ..session("b", "running", 1)
        };
        state.agents.sessions = vec![listed.clone()];
        state.menu_sessions.insert("mac-b".into(), vec![listed]);

        agents::intent_open_agent(
            &mut state,
            &ctx,
            app::OpenAgent {
                session: "b".into(),
                device_id: "mac-b".into(),
            },
        );
        let from_list = state.chat.as_ref().unwrap().draft.key.clone();
        state.chat = Option::None;
        act(&mut state, &ctx, &key("mac-b", "b"), OPEN);
        let from_panel = state.chat.as_ref().unwrap().draft.key.clone();
        assert!(!from_list.is_empty());
        assert_eq!(from_panel, from_list, "{mode}");
    }
}

// ------------------------------------------------------------- gating

#[tokio::test]
async fn embedded_core_has_no_menu_bar() {
    assert_eq!(Menu::new(false).supported, cfg!(target_os = "macos"));
    assert!(!Menu::new(true).supported);

    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let mut state = State::new(true, Some("phone".into()));
    state.network = desktop().network;
    state.self_info = desktop().self_info;
    show_item(&mut state, &ctx, true);
    assert!(state.menu_watches.is_empty());
    assert!(!state.menu.status_item_shown);
    feed(
        &mut state,
        "mac-b",
        "Mac-B",
        vec![session("b", "waiting_approval", 1)],
    );
    act(&mut state, &ctx, &key("mac-b", "b"), OPEN);
    assert!(state.chat.is_none());
    assert!(view(&state).is_none());
    assert!(crate::render::view_model(&state).menu_bar.is_none());
}

// ------------------------------------------------------------- sharing (ADR 0017)

/// Sharing's status as musterd answers it, through the answer path.
fn sharing(state: &mut State, status: v1::DeskStatus) {
    crate::update::desk::msg_answer(state, "test", 0, Ok(Box::new(status)));
}

/// Sharing on with Mac-B and Mac-C shared, everything granted.
fn shared() -> v1::DeskStatus {
    v1::DeskStatus {
        policy: Some(v1::DeskPolicy {
            enabled: true,
            grants: ["mac-b", "mac-c"]
                .into_iter()
                .map(|id| v1::DeskGrant {
                    device_id: id.into(),
                    share: true,
                })
                .collect(),
            ..Default::default()
        }),
        mode: v1::DeskMode::Ready as i32,
        ..Default::default()
    }
}

/// A status with one row of each kind sharing adds.
fn every_desk_row() -> v1::DeskStatus {
    let now = crate::update::desk::now_ms();
    let mut status = shared();
    status.mode = v1::DeskMode::Interrupted as i32;
    let policy = status.policy.as_mut().unwrap();
    policy.enabled = false;
    policy.clipboard_notice = true;
    status.permissions = Some(v1::DeskPermissions {
        accessibility: v1::DeskAccess::NotDetermined as i32,
        holder_path: "/Applications/Muster.app/Contents/MacOS/musterd".into(),
        ..Default::default()
    });
    status.end = Some(v1::DeskEnd {
        device_id: "mac-b".into(),
        reason: v1::DeskReason::GrantRevoked as i32,
        at_unix_ms: now,
    });
    status.invites = vec![v1::DeskInvite {
        device_id: "mac-c".into(),
        received_unix_ms: now,
        expires_unix_ms: u64::MAX,
    }];
    status
}

/// Where input goes follows the desk; RECEIVING wins while this Mac both
/// sends and receives (R145), and the icon's label says it.
#[test]
fn mode_from_desk_receiving_wins() {
    let mut state = desktop();
    let mut status = shared();
    assert_eq!(menu(&state).mode(), MenuBarMode::Idle, "while loading");
    sharing(&mut state, status.clone());
    let view = menu(&state);
    assert_eq!(view.mode(), MenuBarMode::Idle);
    assert_eq!(
        view.icon_label,
        t!(menu::ICON_LABEL, summary = view.summary)
    );

    status.mode = v1::DeskMode::Sending as i32;
    status.sending_to = "mac-b".into();
    sharing(&mut state, status.clone());
    let view = menu(&state);
    assert_eq!(view.mode(), MenuBarMode::Sending);
    assert_eq!(
        view.icon_label,
        t!(
            menu::ICON_LABEL_SHARING,
            summary = view.summary,
            sharing = t!(desk::STATUS_SENDING, mac = "Mac-B")
        )
    );

    status.mode = v1::DeskMode::Receiving as i32;
    status.visitor = "mac-c".into();
    sharing(&mut state, status.clone());
    assert_eq!(menu(&state).mode(), MenuBarMode::Receiving);
    status.mode = v1::DeskMode::ReceivingPointer as i32;
    sharing(&mut state, status.clone());
    assert_eq!(menu(&state).mode(), MenuBarMode::Receiving);
    status.mode = v1::DeskMode::Pointing as i32;
    status.visitor.clear();
    sharing(&mut state, status);
    assert_eq!(menu(&state).mode(), MenuBarMode::Sending);
}

#[test]
fn badge_problem_from_desk_and_invite_raises_needs_you() {
    let mut state = desktop();
    let mut status = shared();
    status.invites = vec![v1::DeskInvite {
        device_id: "mac-c".into(),
        received_unix_ms: 1,
        expires_unix_ms: u64::MAX,
    }];
    sharing(&mut state, status.clone());
    let view = menu(&state);
    assert_eq!(view.badge(), MenuBarBadge::NeedsYou);
    assert_eq!(view.attention[0].kind(), AttentionKind::AttentionDeskInvite);
    assert_eq!(view.focus(), MenuFocus::FirstAttention);

    status.permissions = Some(v1::DeskPermissions {
        post_event: v1::DeskAccess::Denied as i32,
        accessibility: v1::DeskAccess::Granted as i32,
        ..Default::default()
    });
    sharing(&mut state, status.clone());
    let view = menu(&state);
    assert_eq!(view.badge(), MenuBarBadge::Problem);
    assert_eq!(view.attention[0].kind(), AttentionKind::AttentionPermission);

    // Interrupted is a problem too, until it is dismissed.
    let mut interrupted = shared();
    interrupted.mode = v1::DeskMode::Interrupted as i32;
    interrupted.policy.as_mut().unwrap().enabled = false;
    sharing(&mut state, interrupted);
    assert_eq!(menu(&state).badge(), MenuBarBadge::Problem);
}

/// Extends `every_attention_row_has_one_primary_at_most` to every kind
/// sharing adds.
#[test]
fn every_attention_kind_has_an_action_and_at_most_one_primary() {
    let mut state = desktop();
    let mut status = every_desk_row();
    sharing(&mut state, status.clone());
    let now = crate::update::desk::now_ms();
    let mut rows: Vec<_> = crate::update::desk::attention_rows(&state, now)
        .into_iter()
        .map(|item| item.row)
        .collect();
    // The relay and update kinds need a shared Mac with the switch on.
    let policy = status.policy.as_mut().unwrap();
    policy.enabled = true;
    status.mode = v1::DeskMode::Ready as i32;
    status.peers = vec![
        v1::DeskPeerStatus {
            device_id: "mac-b".into(),
            path: v1::DeskPath::Relay as i32,
            ..Default::default()
        },
        v1::DeskPeerStatus {
            device_id: "mac-c".into(),
            incompatible: true,
            ..Default::default()
        },
    ];
    sharing(&mut state, status);
    rows.extend(
        crate::update::desk::attention_rows(&state, now)
            .into_iter()
            .map(|item| item.row),
    );
    let kinds: HashSet<_> = rows.iter().map(|r| r.kind()).collect();
    for kind in [
        AttentionKind::AttentionPermission,
        AttentionKind::AttentionDeskInterrupted,
        AttentionKind::AttentionDeskEnded,
        AttentionKind::AttentionRelayBlocked,
        AttentionKind::AttentionDeskInvite,
        AttentionKind::AttentionNeedsUpdate,
        AttentionKind::AttentionClipboardNotice,
    ] {
        assert!(kinds.contains(&kind), "{kind:?}");
    }
    for row in &rows {
        assert!(!row.actions.is_empty(), "{:?}", row.kind());
        let primary = row
            .actions
            .iter()
            .filter(|a| a.role() == ActionRole::Primary)
            .count();
        assert!(primary <= 1, "{:?}", row.kind());
        assert!(!row.title.is_empty() && !row.scope_label.is_empty());
        for action in &row.actions {
            if let Some(confirm) = &action.confirm {
                assert!(!confirm.offer_dont_ask, "{}", action.id);
            }
        }
    }
}

/// While the service is not ready only its card shows; sharing's rows wait.
#[test]
fn service_card_suppresses_desk_rows() {
    let mut state = desktop();
    sharing(&mut state, every_desk_row());
    state.menu.service_error = Some("connection refused".into());
    let view = menu(&state);
    assert_eq!(view.attention.len(), 1);
    assert_eq!(view.attention[0].kind(), AttentionKind::AttentionService);
    assert!(view.attention_more.is_none());

    state.menu.service_error = Option::None;
    state.self_info = Option::None;
    let view = menu(&state);
    assert_eq!(view.service(), ServiceState::ServiceStarting);
    assert!(view.attention.is_empty());
}

#[test]
fn clipboard_migration_does_not_change_the_menu() {
    let mut state = desktop();
    let mut status = shared();
    sharing(&mut state, status.clone());
    let before = menu(&state);
    status.policy.as_mut().unwrap().clipboard_notice = true;
    sharing(&mut state, status);
    let after = menu(&state);
    assert_eq!(before.attention, after.attention);
    assert_eq!(before.attention_more, after.attention_more);
    assert_eq!(before.focus, after.focus);
    assert_eq!(before.badge, after.badge);
    assert_eq!(before.summary, after.summary);
}

/// FAILED first, then the kinds in ADR 0017's order, then the newest, at
/// most three with the rest counted.
#[test]
fn attention_order_failed_then_kind_then_time_capped_at_three() {
    let now = crate::update::desk::now_ms();
    let mut state = desktop();
    let mut status = shared();
    status.policy.as_mut().unwrap().clipboard_notice = true;
    status.permissions = Some(v1::DeskPermissions {
        accessibility: v1::DeskAccess::NotDetermined as i32,
        ..Default::default()
    });
    status.end = Some(v1::DeskEnd {
        device_id: "mac-c".into(),
        reason: v1::DeskReason::AdapterDown as i32,
        at_unix_ms: now,
    });
    status.peers = vec![v1::DeskPeerStatus {
        device_id: "mac-b".into(),
        path: v1::DeskPath::Relay as i32,
        ..Default::default()
    }];
    status.invites = ["mac-c", "mac-b"]
        .into_iter()
        .enumerate()
        .map(|(i, id)| v1::DeskInvite {
            device_id: id.into(),
            received_unix_ms: now + i as u64,
            expires_unix_ms: u64::MAX,
        })
        .collect();
    sharing(&mut state, status);
    let view = menu(&state);
    let keys: Vec<_> = view.attention.iter().map(|r| r.key.clone()).collect();
    assert_eq!(
        keys,
        [
            "desk.permission.accessibility".to_owned(),
            format!("desk.ended.{now}"),
            "desk.relay.mac-b".to_owned(),
        ]
    );
    let more = view.attention_more.as_ref().unwrap();
    assert_eq!(more.count, 2);
    assert_eq!(more.label, t!(menu::MORE_IN_MUSTER, count = 2));
    assert_eq!(view.badge(), MenuBarBadge::Problem);

    // Past the cap the order goes on: the newer invite before the older.
    state.menu.dismissed = Seen::default();
    for key in &keys {
        state.menu.dismissed.set(key, 1);
    }
    let view = menu(&state);
    let keys: Vec<_> = view.attention.iter().map(|r| r.key.as_str()).collect();
    assert_eq!(keys, ["desk.invite.mac-b", "desk.invite.mac-c"]);
    assert!(view.attention_more.is_none());
    assert_eq!(view.badge(), MenuBarBadge::NeedsYou);
}
