//! Sharing's projection (ADR 0017), on Mac-A's desktop core with
//! Mac-B and Mac-C paired. Statuses are written as musterd sends them; the
//! watch tests run against the in-process daemon.

use super::*;
use crate::update::menu_bar::tests as fixtures;
use muster_proto::app::{AccessState, MenuBarBadge, PermissionKind};
use muster_proto::v1::{DeskAccess, DeskAvailability, DeskPath};
use std::path::Path;
use std::sync::{Arc, Mutex};

// ------------------------------------------------------------- fixtures

/// A shell that keeps the effects it is asked to perform.
#[derive(Default)]
struct Recorder {
    effects: Mutex<Vec<app::effect::Ef>>,
}

impl crate::Shell for Recorder {
    fn on_view(&self, _: &[u8]) {}
    fn on_effect(&self, _: u64, effect: &[u8]) {
        let effect = app::Effect::decode(effect).unwrap();
        self.effects.lock().unwrap().extend(effect.ef);
    }
    fn hw_public_key(&self) -> Option<Vec<u8>> {
        None
    }
    fn hw_sign(&self, _: &[u8]) -> Option<Vec<u8>> {
        None
    }
}

async fn recording(dir: &Path) -> (Ctx, Arc<Recorder>) {
    let shell = Arc::new(Recorder::default());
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
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let ctx = Ctx {
        backend,
        shell: shell.clone(),
        tx,
        cache: Arc::new(crate::cache::Cache::new(dir.join("cache"))),
    };
    (ctx, shell)
}

/// Mac-A's desktop core; Mac-B and Mac-C are Macs that speak `desk.v1`.
pub(super) fn macs() -> State {
    let mut state = fixtures::desktop();
    for id in ["mac-b", "mac-c"] {
        state.known_hosts.insert(
            id.into(),
            crate::state::KnownHost {
                platform: "macos".into(),
                services: vec![muster_proto::DESK.into()],
            },
        );
    }
    state
}

/// A peer that is linked both ways, available, and grants everything.
pub(super) fn peer(id: &str) -> v1::DeskPeerStatus {
    v1::DeskPeerStatus {
        device_id: id.into(),
        entry: true,
        linked_out: true,
        linked_in: true,
        availability: DeskAvailability::Available as i32,
        rights_for_you: Some(v1::DeskRights {
            input: true,
            clipboard: true,
            displays: true,
            relay: true,
        }),
        path: DeskPath::Direct as i32,
        rtt_us: 2_000,
        ..Default::default()
    }
}

/// Sharing on, READY, with these entries; every entry's Mac is linked.
pub(super) fn ready(grants: &[(&str, bool)]) -> v1::DeskStatus {
    v1::DeskStatus {
        policy: Some(v1::DeskPolicy {
            enabled: true,
            enabled_by_default: true,
            interface: "auto".into(),
            grants: grants.iter().map(|(id, share)| grant(id, *share)).collect(),
            ..Default::default()
        }),
        mode: DeskMode::Ready as i32,
        peers: grants.iter().map(|(id, _)| peer(id)).collect(),
        ..Default::default()
    }
}

fn granted() -> v1::DeskPermissions {
    v1::DeskPermissions {
        accessibility: DeskAccess::Granted as i32,
        input_monitoring: DeskAccess::Granted as i32,
        listen_event: DeskAccess::Granted as i32,
        post_event: DeskAccess::Granted as i32,
        restart_required: false,
        holder_path: "/Applications/Muster.app/Contents/MacOS/musterd".into(),
    }
}

pub(super) fn desk(state: &State) -> app::DeskView {
    view(state).expect("a macOS desktop core has a desk view")
}

fn row<'a>(view: &'a app::DeskView, id: &str) -> &'a app::DeskMemberRow {
    view.members
        .iter()
        .find(|m| m.device_id == id)
        .unwrap_or_else(|| panic!("no member {id}"))
}

fn lines(row: &app::DeskMemberRow) -> (app::AccessLine, app::AccessLine) {
    (row.inbound.clone().unwrap(), row.outbound.clone().unwrap())
}

fn peer_of<'a>(status: &'a mut v1::DeskStatus, id: &str) -> &'a mut v1::DeskPeerStatus {
    status.peers.iter_mut().find(|p| p.device_id == id).unwrap()
}

fn rows_now(state: &State) -> Vec<app::MenuAttentionRow> {
    attention_rows(state, now_ms())
        .into_iter()
        .map(|item| item.row)
        .collect()
}

fn find_row<'a>(rows: &'a [app::MenuAttentionRow], key: &str) -> &'a app::MenuAttentionRow {
    rows.iter()
        .find(|r| r.key == key)
        .unwrap_or_else(|| panic!("no row {key} in {:?}", keys(rows)))
}

fn keys(rows: &[app::MenuAttentionRow]) -> Vec<&str> {
    rows.iter().map(|r| r.key.as_str()).collect()
}

pub(super) fn ids(actions: &[app::PanelAction]) -> Vec<&str> {
    actions.iter().map(|a| a.id.as_str()).collect()
}

pub(super) fn intent_desk(state: &mut State, ctx: &Ctx, op: app::desk_intent::Op) {
    crate::update::intent(
        state,
        ctx,
        app::Intent {
            it: Some(It::Desk(app::DeskIntent { op: Some(op) })),
        },
    );
}

/// Lets spawned tasks and expired timers run on the paused clock.
async fn settle() {
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
}

/// The reopen timers that fired so far, without waiting.
fn fired(rx: &mut mpsc::UnboundedReceiver<Loop>) -> Vec<u64> {
    let mut fired = Vec::new();
    while let Ok(next) = rx.try_recv() {
        if let Loop::Msg(msg) = next
            && let Msg::DeskWatchRetry { retry } = *msg
        {
            fired.push(retry);
        }
    }
    fired
}

/// The next sharing message from the reducer's loop.
async fn next(rx: &mut mpsc::UnboundedReceiver<Loop>) -> Msg {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let next = tokio::time::timeout_at(deadline, rx.recv())
            .await
            .expect("a desk message arrives")
            .expect("the loop stays open");
        let Loop::Msg(msg) = next else {
            continue;
        };
        if matches!(
            *msg,
            Msg::Desk { .. } | Msg::DeskWatchEnded { .. } | Msg::DeskAnswer { .. }
        ) {
            return *msg;
        }
    }
}

// ------------------------------------------------------------- the watch

/// R9: with no sharing service musterd answers OFF, which reads "Not
/// running". This musterd reports permissions only from a running service
/// (a Mac missing one runs it with ADAPTER_DOWN, which reads
/// NEEDS_PERMISSION), so OFF always reads "Not running" today; the last
/// part feeds a status musterd does not send, to keep R9's rule for one
/// that reports them while OFF (archived ADR 0436 §5).
#[tokio::test]
async fn off_mode_without_service() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, mut rx) = fixtures::context_and_loop(dir.path()).await;
    let mut state = macs();
    open_watch(&mut state, &ctx);
    let msg = next(&mut rx).await;
    assert!(matches!(msg, Msg::Desk { .. }));
    crate::update::msg(&mut state, &ctx, msg);

    let view = desk(&state);
    assert!(!view.loading);
    assert_eq!(view.mode(), DeskMode::Off);
    assert_eq!(view.status, t!(desk::STATUS_NOT_RUNNING));
    assert_eq!(view.tone(), Tone::Attention);
    assert!(view.status_fix.is_none());
    assert_eq!(fixtures::menu(&state).mode(), MenuBarMode::Idle);

    // A Mac added while nothing runs: neither direction can work.
    let mut status = state.desk.status.clone().unwrap();
    let policy = status.policy.as_mut().unwrap();
    policy.enabled = true;
    policy.grants = vec![grant("mac-b", true)];
    set_status(&mut state, status.clone());
    let view = desk(&state);
    assert_eq!(view.status, t!(desk::STATUS_NOT_RUNNING));
    let (inbound, outbound) = lines(row(&view, "mac-b"));
    for line in [&inbound, &outbound] {
        assert_eq!(line.state(), AccessState::Unavailable);
        assert_eq!(
            line.text,
            t!(desk::IN_UNAVAILABLE, reason = t!(desk::REASON_ADAPTER_DOWN))
        );
    }

    // Synthetic, not sent by this musterd: an OFF status that carries a
    // missing permission sharing needs reads NEEDS_PERMISSION.
    status.permissions = Some(v1::DeskPermissions {
        accessibility: DeskAccess::Denied as i32,
        ..granted()
    });
    set_status(&mut state, status);
    let view = desk(&state);
    assert_eq!(view.mode(), DeskMode::NeedsPermission);
    assert_eq!(view.tone(), Tone::Failed);
    assert_eq!(
        view.status,
        t!(
            desk::STATUS_WAITING_PERMISSION,
            permission = t!(desk::PERM_ACCESSIBILITY)
        )
    );
    assert_eq!(view.status_fix.as_ref().unwrap().id, FIX);
}

/// R10: the watch reports every end; the view waits for musterd again and
/// the watch reopens after 2 s, 4 s, then doubling up to 30 s, or at once
/// when musterd answers DeviceInfo. The reopen timer runs on tokio's paused
/// clock: nothing fires before its delay, and the retry it sends reopens.
#[tokio::test]
async fn desk_watch_reopens_after_daemon_restart() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, mut rx) = fixtures::context_and_loop(dir.path()).await;
    let mut state = macs();
    open_watch(&mut state, &ctx);
    let first = state.desk.watching().unwrap();
    let msg = next(&mut rx).await;
    assert!(matches!(&msg, Msg::Desk { epoch, .. } if *epoch == first));
    crate::update::msg(&mut state, &ctx, msg);
    assert!(!desk(&state).loading);

    // musterd goes away: its connection closes and the watch says so. From
    // here every open fails at once, with no I/O, so the clock can stop.
    ctx.backend.local().close();
    let msg = next(&mut rx).await;
    assert!(matches!(&msg, Msg::DeskWatchEnded { epoch } if *epoch == first));
    tokio::time::pause();
    crate::update::msg(&mut state, &ctx, msg);
    assert_eq!(state.desk.watching(), None);
    let view = desk(&state);
    assert!(view.loading, "nothing is claimed until musterd answers");
    assert!(!view.switch_editable);
    assert_eq!(fixtures::menu(&state).mode(), MenuBarMode::Idle);
    assert_eq!(state.desk.reopen_in, Some(Duration::from_secs(2)));

    // An end the core already handled changes nothing.
    crate::update::msg(&mut state, &ctx, Msg::DeskWatchEnded { epoch: first });
    assert_eq!(state.desk.reopen_in, Some(Duration::from_secs(2)));

    // Each reopen that ends before a status waits longer; only its timer
    // reopens the watch.
    for (wait, then) in [(2, 4), (4, 8), (8, 16), (16, 30), (30, 30)] {
        let delay = Duration::from_secs(wait);
        assert_eq!(state.desk.reopen_in, Some(delay));
        settle().await;
        tokio::time::advance(delay - Duration::from_millis(1)).await;
        settle().await;
        assert!(fired(&mut rx).is_empty(), "nothing before {wait} s");
        // Timer deadlines round up to the next millisecond.
        tokio::time::advance(Duration::from_millis(2)).await;
        settle().await;
        assert_eq!(fired(&mut rx), [state.desk.retry], "the retry at {wait} s");
        let retry = state.desk.retry;
        crate::update::msg(&mut state, &ctx, Msg::DeskWatchRetry { retry });
        let epoch = state.desk.watching().expect("the timer reopens the watch");
        let msg = next(&mut rx).await;
        assert!(matches!(&msg, Msg::DeskWatchEnded { epoch: e } if *e == epoch));
        crate::update::msg(&mut state, &ctx, msg);
        assert_eq!(state.desk.reopen_in, Some(Duration::from_secs(then)));
    }
    tokio::time::resume();

    // The restarted musterd answers DeviceInfo: the watch opens at once.
    let dir = tempfile::tempdir().unwrap();
    let (ctx, mut rx) = fixtures::context_and_loop(dir.path()).await;
    let stale = state.desk.retry;
    let info = state.self_info.clone().unwrap();
    crate::update::msg(&mut state, &ctx, Msg::Info(Ok(info)));
    let epoch = state.desk.watching().expect("reopened without waiting");
    assert_eq!(state.desk.reopen_in, None);
    let msg = next(&mut rx).await;
    assert!(matches!(&msg, Msg::Desk { epoch: e, .. } if *e == epoch));
    crate::update::msg(&mut state, &ctx, msg);
    assert!(!desk(&state).loading);
    assert_eq!(state.desk.failures, 0);
    // The timer it replaced fires into nothing.
    crate::update::msg(&mut state, &ctx, Msg::DeskWatchRetry { retry: stale });
    assert_eq!(state.desk.watching(), Some(epoch));
}

#[tokio::test]
async fn desk_watch_survives_background_and_ends_with_cancel_all() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    crate::update::network::load_basics(&mut state, &ctx);
    let epoch = state
        .desk
        .watching()
        .expect("load_basics opens the desk watch");
    let token = state.desk.watch.as_ref().unwrap()._watch.token.clone();

    crate::update::lifecycle(&mut state, &ctx, app::Lifecycle::Background);
    assert_eq!(state.desk.watching(), Some(epoch));
    assert!(!token.is_cancelled());

    // Loading again keeps the watch it has.
    crate::update::network::load_basics(&mut state, &ctx);
    assert_eq!(state.desk.watching(), Some(epoch));

    state.cancel_all();
    assert_eq!(state.desk.watching(), None);
    assert!(token.is_cancelled());
    // The end it reports does not reopen it.
    crate::update::msg(&mut state, &ctx, Msg::DeskWatchEnded { epoch });
    assert_eq!(state.desk.reopen_in, None);
    assert_eq!(state.desk.watching(), None);
}

#[tokio::test]
async fn embedded_core_has_no_desk_view() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = State::new(true, Some("phone".into()));
    state.network = macs().network;
    crate::update::network::load_basics(&mut state, &ctx);
    assert_eq!(state.desk.watching(), None);
    set_status(&mut state, ready(&[("mac-b", true)]));
    assert!(view(&state).is_none());
    assert!(crate::render::view_model(&state).desk.is_none());
    intent_desk(&mut state, &ctx, app::desk_intent::Op::SetEnabled(false));
    assert!(state.desk.sent.is_empty());
}

#[test]
fn loading_view_claims_nothing() {
    let state = macs();
    let view = desk(&state);
    assert_eq!(
        view,
        app::DeskView {
            supported: true,
            key: KEY.into(),
            loading: true,
            loading_text: t!(desk::LOADING),
            switch_label: t!(desk::SWITCH_LABEL),
            switch_editable: false,
            concealed_note: t!(desk::CONCEALED_NOTE),
            // Navigation, not a claim: the Members tile keeps Manage….
            manage: Some(raising(panel_action(
                MANAGE,
                t!(desk::MANAGE),
                ActionRole::Secondary
            ))),
            ..Default::default()
        }
    );
    let menu = fixtures::menu(&state);
    assert_eq!(menu.mode(), MenuBarMode::Idle);
    assert!(!menu.quit_keeps_sharing);
    assert!(menu.pause_and_quit_label.is_empty());
    assert!(
        crate::render::view_model(&state)
            .desk
            .is_some_and(|d| d.loading)
    );
}

#[test]
fn answers_drop_diagnostics() {
    let mut state = macs();
    let mut status = ready(&[("mac-b", true)]);
    status.diagnostics = Some(v1::DeskDiagnostics {
        window_started_unix_ms: 1,
        ..Default::default()
    });
    msg_answer(&mut state, "set_enabled", 0, Ok(Box::new(status)));
    assert!(state.desk.status.as_ref().unwrap().diagnostics.is_none());
}

/// `DeskStatus` has no revision, and a write's answer can reach the core
/// after a newer status from the watch: Mac-B is visiting when Pause
/// Sharing is clicked, the answer still says RECEIVING, and the watch has
/// already sent PAUSED. While the watch is open and has delivered a status,
/// the answer's status is dropped; its notice, the Pause Sharing and Quit
/// echo and the arrangement draft are still handled (archived ADR 0436 §4).
#[tokio::test]
async fn answers_never_overwrite_a_newer_watch_status() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    let mut visiting = ready(&[("mac-b", true)]);
    visiting.mode = DeskMode::Receiving as i32;
    visiting.visitor = "mac-b".into();
    let mut paused = ready(&[("mac-b", true)]);
    paused.policy.as_mut().unwrap().enabled = false;
    paused.mode = DeskMode::Paused as i32;

    // Open, but no status yet: the answer is the newest there is.
    open_watch(&mut state, &ctx);
    let epoch = state.desk.watching().unwrap();
    msg_answer(&mut state, "set_enabled", 0, Ok(Box::new(visiting.clone())));
    assert_eq!(desk(&state).mode(), DeskMode::Receiving);

    // The watch speaks: a later, older answer changes nothing but the echo
    // and the notice.
    state.desk.notice = "an earlier refusal".into();
    msg_status(&mut state, epoch, paused.clone());
    msg_answer(&mut state, "set_enabled", 7, Ok(Box::new(visiting.clone())));
    let view = desk(&state);
    assert_eq!(view.mode(), DeskMode::Paused);
    assert!(view.take_back.is_none());
    assert!(view.visitor.is_empty());
    assert_eq!(fixtures::menu(&state).mode(), MenuBarMode::Idle);
    assert_eq!(view.paused_for_quit, 7);
    assert!(view.notice.is_empty());

    // An accepted Apply too.
    applied(&mut state, 1, false, Ok(Box::new(visiting.clone())));
    assert_eq!(desk(&state).mode(), DeskMode::Paused);

    // Without a watch the answer is kept, as before.
    state.desk.stop();
    msg_answer(&mut state, "set_enabled", 0, Ok(Box::new(visiting)));
    assert_eq!(desk(&state).mode(), DeskMode::Receiving);
}

/// A sharing change arrives with the policy; it must not drop an open
/// Access page draft (archived ADR 0436 §4).
#[tokio::test]
async fn desk_only_policy_change_keeps_access_draft() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    let policy = v1::Policy {
        ax_allowlist: vec!["com.example.editor".into()],
        desk: Some(Box::new(v1::DeskPolicy {
            enabled: true,
            ..Default::default()
        })),
        ..Default::default()
    };
    crate::update::msg(&mut state, &ctx, Msg::Policy(Ok(policy.clone())));
    state.application_access_draft = Some(vec!["com.example.draft".into()]);

    let mut paused = policy.clone();
    paused.desk.as_mut().unwrap().enabled = false;
    crate::update::msg(&mut state, &ctx, Msg::Policy(Ok(paused.clone())));
    assert!(state.application_access_draft.is_some());
    assert_eq!(state.policy, Some(paused.clone()));

    let mut changed = paused;
    changed.ax_allowlist.push("com.example.other".into());
    crate::update::msg(&mut state, &ctx, Msg::Policy(Ok(changed)));
    assert!(state.application_access_draft.is_none());
}

// ------------------------------------------------------------- the switch

#[test]
fn flowbar_hold_disables_switch_with_reason() {
    let mut state = macs();
    let mut status = ready(&[("mac-b", true)]);
    let policy = status.policy.as_mut().unwrap();
    policy.enabled = false;
    policy.stopped_reason = FLOWBAR.into();
    status.mode = DeskMode::Paused as i32;
    set_status(&mut state, status.clone());
    let view = desk(&state);
    assert!(!view.enabled);
    assert!(!view.switch_editable);
    assert_eq!(view.switch_disabled_reason, t!(desk::DISCONNECT_FLOWBAR));
    assert_eq!(view.status, t!(desk::STATUS_HELD_FLOWBAR));
    let resume = view.switch_action.unwrap();
    assert_eq!(resume.id, RESUME_SHARING);
    assert!(!resume.enabled);

    // Once the owner chose, Flowbar no longer holds the switch.
    status.policy.as_mut().unwrap().enabled_by_default = false;
    set_status(&mut state, status);
    let view = desk(&state);
    assert!(view.switch_editable);
    assert!(view.switch_disabled_reason.is_empty());
    assert_eq!(view.status, t!(desk::STATUS_PAUSED));
    assert!(view.switch_action.unwrap().enabled);
}

#[tokio::test]
async fn one_switch_maps_to_set_enabled() {
    use app::desk_intent::Op as I;
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    set_status(&mut state, ready(&[("mac-b", true)]));
    let view = desk(&state);
    assert_eq!(view.switch_label, t!(desk::SWITCH_LABEL));
    assert_eq!(view.switch_caption, t!(desk::SWITCH_CAPTION));
    assert_eq!(view.switch_action.as_ref().unwrap().id, PAUSE_SHARING);

    intent_desk(&mut state, &ctx, I::SetEnabled(false));
    intent_desk(&mut state, &ctx, I::SetAllowRelay(true));
    fixtures::act(&mut state, &ctx, KEY, PAUSE_SHARING);
    fixtures::act(&mut state, &ctx, KEY, RESUME_SHARING);
    assert_eq!(
        state.desk.sent,
        [
            Op::SetEnabled(false),
            Op::SetOptions(v1::DeskOptions {
                allow_relay: Some(true),
                ..Default::default()
            }),
            Op::SetEnabled(false),
            Op::SetEnabled(true),
        ]
    );
}

/// ADR 0017: the member switch writes its one bit and nothing else, and no
/// request carries a clipboard switch. The typed `set_share` only turns a
/// share off: turning one on in one click is refused, since Share asks
/// first through `share_action` (R12).
#[tokio::test]
async fn member_share_switch_writes_one_bit() {
    use app::desk_intent::Op as I;
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    set_status(&mut state, ready(&[("mac-b", false)]));
    let view = desk(&state);
    let member = row(&view, "mac-b");
    assert!(!member.share);
    assert_eq!(member.share_label, t!(desk::SHARE_WITH, mac = "Mac-B"));
    for on in [true, false] {
        intent_desk(
            &mut state,
            &ctx,
            I::SetShare(app::DeskShare {
                device_id: "mac-b".into(),
                on,
            }),
        );
    }
    assert_eq!(state.desk.sent, [Op::SetRights(grant("mac-b", false))]);
    fixtures::act(&mut state, &ctx, &member.key, SHARE_ON);
    assert_eq!(
        state.desk.sent,
        [
            Op::SetRights(grant("mac-b", false)),
            Op::SetRights(grant("mac-b", true)),
        ]
    );
}

/// The "Share with {mac}" switch, in the panel and in Settings: turning it
/// on is Rust's Share action with a Confirm that names what is shared, the
/// locked-Mac rule and the concealed note, never "don't ask again";
/// turning it off is sent at once. Each writes the one right, and only the
/// way the switch offers now.
#[tokio::test]
async fn member_share_switch_asks_before_sharing() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    set_status(&mut state, ready(&[("mac-b", false), ("mac-c", true)]));
    let view = desk(&state);

    let b = row(&view, "mac-b");
    let on = b.share_action.as_ref().unwrap();
    assert_eq!(on.id, SHARE_ON);
    assert_eq!(on.label, b.share_label);
    assert!(on.enabled);
    assert_eq!(on.presentation(), Presentation::None);
    let confirm = on.confirm.as_ref().unwrap();
    assert_eq!(confirm.title, t!(desk::SHARE_TITLE, mac = "Mac-B"));
    assert_eq!(
        confirm.message,
        t!(
            desk::SHARE_MESSAGE,
            mac = "Mac-B",
            note = t!(desk::CONCEALED_NOTE)
        )
    );
    assert!(confirm.message.contains(&t!(desk::CONCEALED_NOTE)));
    assert_eq!(confirm.confirm_label, t!(desk::SHARE_CONFIRM));
    assert_eq!(confirm.cancel_label, t!(menu::CANCEL));
    assert!(!confirm.offer_dont_ask);

    let c = row(&view, "mac-c");
    let off = c.share_action.as_ref().unwrap();
    assert_eq!(off.id, SHARE_OFF);
    assert_eq!(off.label, c.share_label);
    assert!(off.confirm.is_none(), "turning a share off asks nothing");

    // Only the way each switch offers is written; `dont_ask` changes
    // nothing.
    for (key, id) in [
        (b.key.as_str(), SHARE_OFF),
        (c.key.as_str(), SHARE_ON),
        ("desk.member.mac-z", SHARE_ON),
        (b.key.as_str(), SHARE_ON),
        (c.key.as_str(), SHARE_OFF),
    ] {
        crate::update::intent(
            &mut state,
            &ctx,
            app::Intent {
                it: Some(It::MenuAction(app::MenuAction {
                    row_key: key.into(),
                    action_id: id.into(),
                    dont_ask: true,
                })),
            },
        );
    }
    assert_eq!(
        state.desk.sent,
        [
            Op::SetRights(grant("mac-b", true)),
            Op::SetRights(grant("mac-c", false)),
        ]
    );
}

// ------------------------------------------------------------- status lines

#[test]
fn status_lines_name_target_and_visitor() {
    let mut state = macs();
    let mut status = ready(&[("mac-b", true), ("mac-c", true)]);
    set_status(&mut state, status.clone());
    let view = desk(&state);
    assert_eq!(view.status, t!(desk::STATUS_READY_MANY, count = 2));
    assert_eq!(view.tone(), Tone::Plain);
    assert!(view.release_hint.is_empty() && view.take_back.is_none());
    assert_eq!(view.release_chord, RELEASE_CHORD);
    // Settings › Release says the chord in every mode.
    let release_line = t!(desk::RELEASE_LINE, chord = RELEASE_CHORD);
    assert_eq!(view.release_line, release_line);

    status.policy.as_mut().unwrap().grants[1].share = false;
    set_status(&mut state, status.clone());
    assert_eq!(desk(&state).status, t!(desk::STATUS_READY_ONE, count = 1));

    status.mode = DeskMode::Sending as i32;
    status.sending_to = "mac-b".into();
    set_status(&mut state, status.clone());
    let view = desk(&state);
    assert_eq!(view.status, t!(desk::STATUS_SENDING, mac = "Mac-B"));
    assert_eq!(view.tone(), Tone::Progress);
    assert_eq!(view.sending_to, "Mac-B");
    assert_eq!(
        view.release_hint,
        t!(desk::RELEASE_HINT, chord = RELEASE_CHORD)
    );
    assert!(view.take_back.is_none());
    assert_eq!(view.release_line, release_line);
    assert_eq!(fixtures::menu(&state).mode(), MenuBarMode::Sending);

    status.mode = DeskMode::Pointing as i32;
    set_status(&mut state, status.clone());
    let view = desk(&state);
    assert_eq!(view.status, t!(desk::STATUS_POINTING, mac = "Mac-B"));
    assert!(!view.release_hint.is_empty());

    status.mode = DeskMode::Receiving as i32;
    status.sending_to.clear();
    status.visitor = "mac-c".into();
    set_status(&mut state, status.clone());
    let view = desk(&state);
    assert_eq!(view.status, t!(desk::STATUS_RECEIVING, mac = "Mac-C"));
    assert_eq!(view.visitor, "Mac-C");
    assert!(view.release_hint.is_empty());
    assert_eq!(view.release_line, release_line);
    assert_eq!(view.take_back.as_ref().unwrap().id, TAKE_BACK);

    status.mode = DeskMode::ReceivingPointer as i32;
    set_status(&mut state, status);
    let view = desk(&state);
    assert_eq!(
        view.status,
        t!(desk::STATUS_RECEIVING_POINTER, mac = "Mac-C")
    );
    assert!(view.take_back.is_some());
    assert_eq!(fixtures::menu(&state).mode(), MenuBarMode::Receiving);
}

#[tokio::test]
async fn take_back_and_resume_send_release_and_resume() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    set_status(&mut state, ready(&[("mac-b", true)]));
    fixtures::act(&mut state, &ctx, KEY, TAKE_BACK);
    fixtures::act(&mut state, &ctx, KEY, RESUME_DESK);
    assert_eq!(state.desk.sent, [Op::Release(true), Op::Resume(true)]);
}

#[test]
fn interrupted_unavailable_and_secure_input_lines() {
    let mut state = macs();
    let mut status = ready(&[("mac-b", true)]);

    status.mode = DeskMode::Interrupted as i32;
    let policy = status.policy.as_mut().unwrap();
    policy.enabled = false;
    policy.stopped_reason = "interrupted".into();
    set_status(&mut state, status.clone());
    let view = desk(&state);
    assert_eq!(view.status, t!(desk::STATUS_INTERRUPTED));
    assert_eq!(view.tone(), Tone::Failed);

    let policy = status.policy.as_mut().unwrap();
    policy.enabled = true;
    policy.stopped_reason.clear();
    status.mode = DeskMode::Unavailable as i32;
    status.reasons = vec![DeskReason::Interrupted as i32];
    set_status(&mut state, status.clone());
    let view = desk(&state);
    assert_eq!(view.status, t!(desk::STATUS_RESUMING));
    assert_eq!(view.tone(), Tone::Progress);

    status.reasons = vec![DeskReason::InterfaceDown as i32];
    status.policy.as_mut().unwrap().interface = "thunderbolt".into();
    set_status(&mut state, status.clone());
    let view = desk(&state);
    assert_eq!(
        view.status,
        t!(
            desk::STATUS_UNAVAILABLE,
            reason = t!(desk::REASON_INTERFACE_DOWN)
        )
    );
    assert_eq!(view.tone(), Tone::Attention);
    assert_eq!(
        view.detail,
        t!(
            desk::NOT_CONNECTED_OVER,
            interface = t!(desk::INTERFACE_THUNDERBOLT)
        )
    );

    // Secure Input is a detail, never the reason.
    status.reasons = vec![DeskReason::SecureInput as i32, DeskReason::Asleep as i32];
    set_status(&mut state, status.clone());
    let view = desk(&state);
    assert_eq!(
        view.status,
        t!(desk::STATUS_UNAVAILABLE, reason = t!(desk::REASON_ASLEEP))
    );
    assert_eq!(view.detail, t!(desk::DETAIL_SECURE_INPUT));

    // Unavailable reads plainly while no Mac is shared.
    status.policy.as_mut().unwrap().grants[0].share = false;
    set_status(&mut state, status.clone());
    assert_eq!(desk(&state).tone(), Tone::Plain);

    // Secure Input alone, while ready, is the detail of a ready line.
    status.policy.as_mut().unwrap().grants[0].share = true;
    status.mode = DeskMode::Ready as i32;
    status.reasons = vec![DeskReason::SecureInput as i32];
    set_status(&mut state, status);
    let view = desk(&state);
    assert_eq!(view.status, t!(desk::STATUS_READY_ONE, count = 1));
    assert_eq!(view.detail, t!(desk::DETAIL_SECURE_INPUT));
}

#[test]
fn needs_permission_mode_from_adapter_down_and_missing_grant() {
    let mut state = macs();
    let mut status = ready(&[("mac-b", true)]);
    status.mode = DeskMode::Unavailable as i32;
    status.reasons = vec![DeskReason::AdapterDown as i32];
    status.permissions = Some(v1::DeskPermissions {
        post_event: DeskAccess::NotDetermined as i32,
        ..granted()
    });
    set_status(&mut state, status);
    let view = desk(&state);
    assert_eq!(view.mode(), DeskMode::NeedsPermission);
    assert_eq!(
        view.status,
        t!(
            desk::STATUS_WAITING_PERMISSION,
            permission = t!(desk::PERM_POST_EVENT)
        )
    );
    assert_eq!(view.status_fix.as_ref().unwrap().id, FIX);
    let rows = rows_now(&state);
    let row = find_row(&rows, "desk.permission.post_event");
    assert_eq!(row.kind(), AttentionKind::AttentionPermission);
    assert_eq!(row.tone(), Tone::Failed);
    assert_eq!(fixtures::menu(&state).badge(), MenuBarBadge::Problem);
}

/// A fresh Mac: sharing is on by default and nothing is shared, so a
/// missing grant is no problem yet (ADR 0017).
#[test]
fn fresh_mac_has_no_permission_row_or_problem_badge() {
    let mut state = macs();
    let mut status = ready(&[]);
    status.mode = DeskMode::Unavailable as i32;
    status.reasons = vec![DeskReason::AdapterDown as i32];
    status.permissions = Some(v1::DeskPermissions {
        accessibility: DeskAccess::NotDetermined as i32,
        post_event: DeskAccess::Denied as i32,
        ..granted()
    });
    set_status(&mut state, status);
    let view = desk(&state);
    assert_eq!(view.mode(), DeskMode::Unavailable);
    assert_eq!(view.tone(), Tone::Plain);
    assert!(view.permissions.iter().all(|p| !p.required));
    // Missing, but nothing needs it: plain, never a problem.
    for permission in &view.permissions {
        let tone = match permission.state() {
            PermissionState::Granted => Tone::Success,
            _ => Tone::Plain,
        };
        assert_eq!(permission.tone(), tone, "{}", permission.key);
    }
    assert!(rows_now(&state).is_empty());
    let menu = fixtures::menu(&state);
    assert_eq!(menu.badge(), MenuBarBadge::None);
    assert!(!menu.quit_keeps_sharing);
}

#[tokio::test]
async fn stopped_by_names_delivering_peer_with_via() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    let mut status = ready(&[("mac-b", true), ("mac-c", true)]);
    status.mode = DeskMode::Stopped as i32;
    let run = |author: &str, delivered_by: &str| v1::DeskDocSummary {
        run: Some(v1::DeskRun {
            stamp: Some(v1::DeskStamp {
                lamport: 7,
                author: author.into(),
            }),
            active: false,
            epoch: "e1".into(),
            reason: DeskReason::Chord as i32,
            delivered_by: delivered_by.into(),
        }),
        ..Default::default()
    };

    // musterd answered before the stop.
    set_status(&mut state, ready(&[("mac-b", true), ("mac-c", true)]));
    status.doc = Some(run("mac-b", "mac-b"));
    set_status(&mut state, status.clone());
    let view = desk(&state);
    assert_eq!(view.status, t!(desk::STATUS_STOPPED_BY, mac = "Mac-B"));
    assert_eq!(view.stopped_by, view.status);
    assert_eq!(view.tone(), Tone::Attention);
    assert_eq!(view.resume.as_ref().unwrap().id, RESUME_DESK);

    status.doc = Some(run("mac-c", "mac-b"));
    set_status(&mut state, status.clone());
    assert_eq!(
        desk(&state).stopped_by,
        t!(desk::STATUS_STOPPED_VIA, author = "Mac-C", mac = "Mac-B")
    );
    // A peer's chord also leaves an ended row with Resume Sharing.
    let rows = rows_now(&state);
    let ended = rows
        .iter()
        .find(|r| r.kind() == AttentionKind::AttentionDeskEnded)
        .unwrap();
    assert_eq!(ended.title, desk(&state).stopped_by);
    assert_eq!(ended.key, "desk.ended.chord.7/mac-c/e1", "keyed by the run");
    assert_eq!(ids(&ended.actions), [RESUME_DESK, DISMISS]);
    fixtures::act(&mut state, &ctx, &ended.key, RESUME_DESK);
    assert_eq!(state.desk.sent, [Op::Resume(true)]);

    // This Mac's own chord names the chord, and leaves no row.
    status.doc = Some(run("mac-a", ""));
    set_status(&mut state, status.clone());
    let view = desk(&state);
    assert_eq!(
        view.status,
        t!(desk::STATUS_STOPPED_HERE, chord = RELEASE_CHORD)
    );
    assert!(rows_now(&state).is_empty());

    // Resume needs the switch on.
    status.policy.as_mut().unwrap().enabled = false;
    set_status(&mut state, status);
    assert!(desk(&state).resume.is_none());
}

// ------------------------------------------------------------- access lines

/// U-c: a Mac whose share is off reads NOT_SHARED both ways, with the same
/// text, whatever else holds.
#[test]
fn share_off_reads_not_shared_both_ways() {
    let mut state = macs();
    let mut status = ready(&[("mac-b", false), ("mac-c", true)]);
    status.visitor = "mac-b".into();
    status.mode = DeskMode::Receiving as i32;
    set_status(&mut state, status);
    let view = desk(&state);
    let member = row(&view, "mac-b");
    let (inbound, outbound) = lines(member);
    let expected = t!(desk::NOT_SHARED, mac = "Mac-B");
    for line in [&inbound, &outbound, member.summary.as_ref().unwrap()] {
        assert_eq!(line.state(), AccessState::NotShared);
        assert_eq!(line.text, expected);
    }
    assert!(member.menu_actions.is_empty());
    let (inbound, outbound) = lines(row(&view, "mac-c"));
    assert_eq!(inbound.state(), AccessState::Full);
    assert_eq!(outbound.state(), AccessState::Full);
}

#[test]
fn switch_off_reads_not_sharing_both_ways() {
    let mut state = macs();
    let mut status = ready(&[("mac-b", true)]);
    status.policy.as_mut().unwrap().enabled = false;
    status.mode = DeskMode::Paused as i32;
    set_status(&mut state, status);
    let view = desk(&state);
    let (inbound, outbound) = lines(row(&view, "mac-b"));
    for line in [&inbound, &outbound] {
        assert_eq!(line.state(), AccessState::NotSharing);
        assert_eq!(line.text, t!(desk::NOT_SHARING));
    }
}

#[test]
fn mutual_members_read_both_ways() {
    let mut state = macs();
    set_status(&mut state, ready(&[("mac-b", true)]));
    let view = desk(&state);
    let member = row(&view, "mac-b");
    let (inbound, outbound) = lines(member);
    assert_eq!(inbound.text, t!(desk::IN_FULL, mac = "Mac-B"));
    assert_eq!(outbound.text, t!(desk::OUT_FULL, mac = "Mac-B"));
    let summary = member.summary.as_ref().unwrap();
    assert_eq!(summary.state(), AccessState::Full);
    assert_eq!(summary.text, t!(desk::BOTH_WAYS));
    assert_eq!(member.path_label, t!(desk::PATH_DIRECT, ms = 2));
}

/// A peer that admits input and sends no clipboard may run an older Muster.
#[test]
fn input_without_clipboard_reads_keyboard_only() {
    let mut state = macs();
    let mut status = ready(&[("mac-b", true)]);
    peer_of(&mut status, "mac-b")
        .rights_for_you
        .as_mut()
        .unwrap()
        .clipboard = false;
    set_status(&mut state, status);
    let view = desk(&state);
    let member = row(&view, "mac-b");
    let (_, outbound) = lines(member);
    assert_eq!(outbound.state(), AccessState::KeyboardOnly);
    assert_eq!(outbound.tone(), Tone::Attention);
    assert_eq!(outbound.text, t!(desk::OUT_KEYBOARD_ONLY, mac = "Mac-B"));
    // The panel's line is the more severe one.
    assert_eq!(member.summary.as_ref().unwrap(), &outbound);
}

#[test]
fn locked_macs_read_pointer_only() {
    let mut state = macs();
    let mut status = ready(&[("mac-b", true)]);
    peer_of(&mut status, "mac-b").availability = DeskAvailability::PointerOnly as i32;
    status.reasons = vec![DeskReason::Locked as i32];
    set_status(&mut state, status);
    let view = desk(&state);
    let (inbound, outbound) = lines(row(&view, "mac-b"));
    assert_eq!(inbound.state(), AccessState::PointerOnly);
    assert_eq!(inbound.text, t!(desk::IN_POINTER_ONLY, mac = "Mac-B"));
    assert_eq!(outbound.state(), AccessState::PointerOnly);
    assert_eq!(outbound.text, t!(desk::OUT_POINTER_ONLY, mac = "Mac-B"));
}

#[test]
fn summary_picks_the_more_severe_direction() {
    let mut state = macs();
    let mut status = ready(&[("mac-b", true)]);
    status.visitor = "mac-b".into();
    peer_of(&mut status, "mac-b").reasons = vec![DeskReason::NotGranted as i32];
    set_status(&mut state, status.clone());
    let view = desk(&state);
    let member = row(&view, "mac-b");
    let (inbound, outbound) = lines(member);
    assert_eq!(inbound.state(), AccessState::Active);
    assert_eq!(outbound.state(), AccessState::Waiting);
    assert_eq!(member.summary.as_ref().unwrap(), &outbound);

    // A tie goes to the outbound line.
    let mut status = ready(&[("mac-b", true)]);
    status.visitor = "mac-b".into();
    status.sending_to = "mac-b".into();
    set_status(&mut state, status);
    let view = desk(&state);
    let member = row(&view, "mac-b");
    let (inbound, outbound) = lines(member);
    assert_eq!(inbound.tone(), outbound.tone());
    assert_eq!(outbound.state(), AccessState::Active);
    assert_eq!(member.summary.as_ref().unwrap(), &outbound);
}

/// A one-way full line is never the panel's line: an offline, connecting,
/// paused or locked Mac reads as such, not as "Mac-B can use this Mac",
/// and this Mac being locked reads over "This Mac can use Mac-B".
#[test]
fn summary_never_shows_one_way_full_access() {
    let mut state = macs();
    let check = |state: &mut State, edit: &dyn Fn(&mut State, &mut v1::DeskStatus)| {
        let mut status = ready(&[("mac-b", true)]);
        edit(state, &mut status);
        set_status(state, status);
        let view = desk(state);
        let member = row(&view, "mac-b");
        let (inbound, outbound) = lines(member);
        let summary = member.summary.clone().unwrap();
        assert_ne!(summary.state(), AccessState::Full, "{}", summary.text);
        (inbound, outbound, summary)
    };

    // Offline: the roster says so.
    let (inbound, outbound, summary) = check(&mut state, &|state, _| {
        state.network.as_mut().unwrap().members[1].presence = "offline".into();
    });
    assert_eq!(inbound.state(), AccessState::Full);
    assert_eq!(outbound.state(), AccessState::Offline);
    assert_eq!(summary, outbound);
    assert_eq!(summary.text, t!(desk::OUT_OFFLINE, mac = "Mac-B"));
    state.network.as_mut().unwrap().members[1].presence = "online".into();

    // Connecting: linked neither way yet.
    let (_, outbound, summary) = check(&mut state, &|_, status| {
        let p = peer_of(status, "mac-b");
        p.linked_in = false;
        p.linked_out = false;
    });
    assert_eq!(outbound.state(), AccessState::Connecting);
    assert_eq!(summary, outbound);

    // Mac-B paused its own switch.
    let (_, outbound, summary) = check(&mut state, &|_, status| {
        peer_of(status, "mac-b").reasons = vec![DeskReason::Paused as i32];
    });
    assert_eq!(outbound.state(), AccessState::NotSharing);
    assert_eq!(summary.text, t!(desk::OUT_PAUSED, mac = "Mac-B"));

    // Mac-B is locked: the pointer only.
    let (_, outbound, summary) = check(&mut state, &|_, status| {
        peer_of(status, "mac-b").availability = DeskAvailability::PointerOnly as i32;
    });
    assert_eq!(outbound.state(), AccessState::PointerOnly);
    assert_eq!(summary, outbound);

    // This Mac is locked and Mac-B is open: the limited direction reads.
    let (inbound, outbound, summary) = check(&mut state, &|_, status| {
        status.reasons = vec![DeskReason::Locked as i32];
    });
    assert_eq!(inbound.state(), AccessState::PointerOnly);
    assert_eq!(outbound.state(), AccessState::Full);
    assert_eq!(summary, inbound);
}

/// Every reason a Mac reports reads as a line (menu-bar-ui §9.7).
#[test]
fn access_line_covers_every_reason() {
    let mut state = macs();
    for code in 1..=31 {
        let reason = DeskReason::try_from(code).unwrap();
        assert!(!access::reason_text(reason).is_empty(), "{reason:?}");
        let mut status = ready(&[("mac-b", true)]);
        let peer = peer_of(&mut status, "mac-b");
        peer.availability = DeskAvailability::Unavailable as i32;
        peer.reasons = vec![code];
        status.reasons = vec![code];
        status.mode = DeskMode::Unavailable as i32;
        set_status(&mut state, status);
        let view = desk(&state);
        assert!(!view.status.is_empty(), "{reason:?}");
        let (inbound, outbound) = lines(row(&view, "mac-b"));
        for line in [&inbound, &outbound] {
            assert_ne!(line.state(), AccessState::None, "{reason:?}");
            assert!(!line.text.is_empty(), "{reason:?}");
        }
    }
}

#[test]
fn outbound_rules_in_order() {
    let mut state = macs();
    let check = |state: &mut State, edit: &dyn Fn(&mut v1::DeskStatus), want: AccessState| {
        let mut status = ready(&[("mac-b", true)]);
        edit(&mut status);
        set_status(state, status);
        let (_, outbound) = lines(row(&desk(state), "mac-b"));
        assert_eq!(outbound.state(), want, "{}", outbound.text);
        outbound
    };
    let line = check(
        &mut state,
        &|s| peer_of(s, "mac-b").incompatible = true,
        AccessState::NeedsUpdate,
    );
    assert_eq!(line.text, t!(desk::OUT_NEEDS_UPDATE, mac = "Mac-B"));
    check(
        &mut state,
        &|s| {
            let p = peer_of(s, "mac-b");
            p.linked_in = false;
            p.linked_out = false;
        },
        AccessState::Connecting,
    );
    check(
        &mut state,
        &|s| peer_of(s, "mac-b").availability = DeskAvailability::Unknown as i32,
        AccessState::Connecting,
    );
    check(
        &mut state,
        &|s| peer_of(s, "mac-b").reasons = vec![DeskReason::Paused as i32],
        AccessState::NotSharing,
    );
    check(
        &mut state,
        &|s| peer_of(s, "mac-b").reasons = vec![DeskReason::Stopped as i32],
        AccessState::Unavailable,
    );
    check(
        &mut state,
        &|s| peer_of(s, "mac-b").rights_for_you.as_mut().unwrap().input = false,
        AccessState::Waiting,
    );
    check(
        &mut state,
        &|s| {
            let p = peer_of(s, "mac-b");
            p.path = DeskPath::Relay as i32;
            p.rights_for_you.as_mut().unwrap().relay = false;
        },
        AccessState::RelayBlocked,
    );
    check(
        &mut state,
        &|s| peer_of(s, "mac-b").reasons = vec![DeskReason::RemoteControlled as i32],
        AccessState::Unavailable,
    );
    let line = check(
        &mut state,
        &|s| {
            let p = peer_of(s, "mac-b");
            p.reasons = vec![DeskReason::InterfaceDown as i32];
            p.lane = Some(v1::DeskLane {
                kind: v1::DeskInterfaceKind::Thunderbolt as i32,
                interface: "bridge0".into(),
                ..Default::default()
            });
        },
        AccessState::Unavailable,
    );
    assert_eq!(
        line.text,
        t!(
            desk::NOT_CONNECTED_OVER,
            interface = t!(desk::INTERFACE_THUNDERBOLT)
        )
    );

    // Offline comes first, and a Mac without desk.v1 needs an update.
    let mut status = ready(&[("mac-b", true)]);
    state.network.as_mut().unwrap().members[1].presence = "offline".into();
    set_status(&mut state, status.clone());
    let (_, outbound) = lines(row(&desk(&state), "mac-b"));
    assert_eq!(outbound.state(), AccessState::Offline);
    state.network.as_mut().unwrap().members[1].presence = "online".into();
    state.known_hosts.get_mut("mac-b").unwrap().services.clear();
    status.peers.clear();
    set_status(&mut state, status);
    let (_, outbound) = lines(row(&desk(&state), "mac-b"));
    assert_eq!(outbound.state(), AccessState::NeedsUpdate);
}

#[test]
fn inbound_rules_in_order() {
    let mut state = macs();
    let mut status = ready(&[("mac-b", true)]);
    status.mode = DeskMode::Stopped as i32;
    set_status(&mut state, status);
    let (inbound, _) = lines(row(&desk(&state), "mac-b"));
    assert_eq!(inbound.text, t!(desk::IN_STOPPED));

    let mut status = ready(&[("mac-b", true)]);
    peer_of(&mut status, "mac-b").path = DeskPath::Relay as i32;
    set_status(&mut state, status.clone());
    let (inbound, _) = lines(row(&desk(&state), "mac-b"));
    assert_eq!(inbound.state(), AccessState::RelayBlocked);
    assert_eq!(inbound.text, t!(desk::RELAY_OFF));

    status.policy.as_mut().unwrap().allow_relay = true;
    status.reasons = vec![DeskReason::Asleep as i32];
    set_status(&mut state, status);
    let (inbound, _) = lines(row(&desk(&state), "mac-b"));
    assert_eq!(
        inbound.text,
        t!(desk::IN_UNAVAILABLE, reason = t!(desk::REASON_ASLEEP))
    );
}

#[test]
fn path_labels() {
    let mut state = macs();
    let mut status = ready(&[("mac-b", true), ("mac-c", true)]);
    let b = peer_of(&mut status, "mac-b");
    b.lane = Some(v1::DeskLane {
        state: v1::DeskLaneState::Up as i32,
        kind: v1::DeskInterfaceKind::Thunderbolt as i32,
        interface: "bridge0".into(),
        rtt_us: 400,
        ..Default::default()
    });
    let c = peer_of(&mut status, "mac-c");
    c.path = DeskPath::Relay as i32;
    set_status(&mut state, status.clone());
    let view = desk(&state);
    assert_eq!(
        row(&view, "mac-b").path_label,
        t!(
            desk::PATH_LANE,
            interface = t!(desk::INTERFACE_THUNDERBOLT),
            ms = "<1"
        )
    );
    assert_eq!(row(&view, "mac-c").path_label, t!(desk::PATH_RELAY));

    let c = peer_of(&mut status, "mac-c");
    c.path = DeskPath::Direct as i32;
    c.rtt_us = 0;
    peer_of(&mut status, "mac-b").linked_out = false;
    peer_of(&mut status, "mac-b").linked_in = false;
    set_status(&mut state, status);
    let view = desk(&state);
    assert_eq!(row(&view, "mac-b").path_label, "");
    assert_eq!(
        row(&view, "mac-c").path_label,
        t!(desk::PATH_DIRECT_UNMEASURED)
    );
}

// ------------------------------------------------------------- members

#[test]
fn members_order_online_first_and_cap_the_panel() {
    let mut state = macs();
    let network = state.network.as_mut().unwrap();
    for (id, name, presence) in [
        ("mac-d", "Mac-D", "offline"),
        ("mac-e", "Mac-E", "online"),
        ("mac-f", "Mac-F", "online"),
    ] {
        network
            .members
            .push(fixtures::member(id, name, presence, false));
    }
    let entries = [
        ("mac-d", true),
        ("mac-f", true),
        ("mac-c", true),
        ("mac-e", false),
        ("mac-b", true),
    ];
    let mut status = ready(&entries);
    status.color_slots.insert("mac-b".into(), 3);
    set_status(&mut state, status);
    let view = desk(&state);
    let order: Vec<_> = view.members.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(order, ["Mac-B", "Mac-C", "Mac-E", "Mac-F", "Mac-D"]);
    assert_eq!(view.panel_members, 4);
    assert_eq!(view.members_more.as_ref().unwrap().count, 1);
    assert_eq!(view.members_tile, t!(desk::MEMBERS_TILE, count = 5));
    let manage = view.manage.as_ref().unwrap();
    assert_eq!(manage.id, MANAGE);
    assert_eq!(manage.presentation(), Presentation::RaiseMainWindow);
    let b = row(&view, "mac-b");
    assert_eq!(b.key, "desk.member.mac-b");
    assert_eq!(b.color_slot, 3);
    assert_eq!(b.presence(), Presence::Online);
    assert_eq!(row(&view, "mac-d").presence(), Presence::Offline);
    // The dot in words, as the device rows say it.
    assert_eq!(b.presence_text, t!(render::DEVICE_ONLINE));
    assert_eq!(
        row(&view, "mac-d").presence_text,
        t!(render::DEVICE_OFFLINE)
    );
    state.network.as_mut().unwrap().members[1].presence = "reconnecting".into();
    assert_eq!(
        row(&desk(&state), "mac-b").presence_text,
        t!(render::DEVICE_RECONNECTING)
    );
    // A Mac the roster no longer lists: no word.
    state
        .network
        .as_mut()
        .unwrap()
        .members
        .retain(|m| m.device_id != "mac-b");
    let view = desk(&state);
    let b = row(&view, "mac-b");
    assert_eq!(b.presence(), Presence::Unknown);
    assert!(b.presence_text.is_empty());
}

/// The panel's "N more" row under Shared Macs has a destination of its
/// own: it sends `manage`, which opens Settings › Shared Macs, where every
/// member is listed, never the Agents screen S15's "N more" rows open
/// (archived ADR 0436 §2.7). `manage` is present whenever `members_more` is.
#[tokio::test]
async fn members_more_row_sends_manage_to_shared_macs() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    assert!(desk(&state).members_more.is_none(), "nothing while loading");
    let network = state.network.as_mut().unwrap();
    for (id, name) in [("mac-d", "Mac-D"), ("mac-e", "Mac-E"), ("mac-f", "Mac-F")] {
        network
            .members
            .push(fixtures::member(id, name, "online", false));
    }
    let four = [
        ("mac-b", true),
        ("mac-c", true),
        ("mac-d", true),
        ("mac-e", true),
    ];
    set_status(&mut state, ready(&four));
    assert!(desk(&state).members_more.is_none(), "four fit the panel");

    let five = [&four[..], &[("mac-f", false)]].concat();
    set_status(&mut state, ready(&five));
    let view = desk(&state);
    let more = view.members_more.as_ref().expect("the fifth Mac is more");
    assert_eq!(more.count, 1);
    assert_eq!(more.label, t!(menu::MORE_IN_MUSTER, count = 1));
    let manage = view.manage.as_ref().expect("the row's destination");
    assert_eq!(manage.id, MANAGE);
    assert!(manage.enabled);
    assert_eq!(manage.presentation(), Presentation::RaiseMainWindow);

    state.screen = Screen::Agents;
    fixtures::act(&mut state, &ctx, &view.key, &manage.id);
    assert_eq!(state.screen, Screen::Settings);
    let target = crate::render::view_model(&state)
        .settings_section
        .expect("Settings › Shared Macs was asked for");
    assert_eq!(target.section(), SettingsSection::SharedMacs);
    assert!(state.desk.sent.is_empty(), "navigation writes nothing");
}

/// Remove and Stop Sharing name keyboard, mouse and the clipboard only:
/// no display text before S13.
#[tokio::test]
async fn remove_and_stop_sharing_confirm_and_write() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    set_status(&mut state, ready(&[("mac-b", true)]));
    let view = desk(&state);
    let member = row(&view, "mac-b");
    let remove = &member.actions[0];
    assert_eq!(remove.id, REMOVE);
    assert_eq!(remove.role(), ActionRole::Destructive);
    let confirm = remove.confirm.as_ref().unwrap();
    assert_eq!(confirm.title, t!(desk::REMOVE_TITLE, mac = "Mac-B"));
    assert_eq!(confirm.message, t!(desk::REMOVE_MESSAGE, mac = "Mac-B"));
    assert!(!confirm.message.to_lowercase().contains("display"));
    assert_eq!(confirm.cancel_label, t!(menu::CANCEL));
    let stop = &member.menu_actions[0];
    assert_eq!(stop.id, STOP_SHARING);
    assert_eq!(stop.label, t!(desk::STOP_SHARING, mac = "Mac-B"));
    let confirm = stop.confirm.as_ref().unwrap();
    assert_eq!(
        confirm.message,
        t!(desk::STOP_SHARING_MESSAGE, mac = "Mac-B")
    );
    assert!(!confirm.message.to_lowercase().contains("display"));

    fixtures::act(&mut state, &ctx, &member.key, STOP_SHARING);
    // No layout, so no tile offers Stop Sharing (the map's own test sends
    // one through a drawn tile).
    fixtures::act(&mut state, &ctx, "desk.tile.mac-b/ABC-123", STOP_SHARING);
    fixtures::act(&mut state, &ctx, &member.key, REMOVE);
    assert_eq!(
        state.desk.sent,
        [
            Op::SetRights(grant("mac-b", false)),
            Op::RemoveMember("mac-b".into()),
        ]
    );
}

#[tokio::test]
async fn candidates_confirm_and_send_add_member() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    // Mac-C runs an older Muster.
    state.known_hosts.get_mut("mac-c").unwrap().services.clear();
    let mut status = ready(&[]);
    status.invites = vec![v1::DeskInvite {
        device_id: "mac-b".into(),
        received_unix_ms: 1,
        expires_unix_ms: u64::MAX,
    }];
    set_status(&mut state, status);
    let view = desk(&state);
    let names: Vec<_> = view.candidates.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Mac-B", "Mac-C"], "roster order, never this Mac");

    let b = &view.candidates[0];
    assert_eq!(b.key, "desk.candidate.mac-b");
    assert!(b.invited_me);
    assert_eq!(b.detail, t!(desk::INVITED_ME, mac = "Mac-B"));
    let add = b.add.as_ref().unwrap();
    assert!(add.enabled);
    let confirm = add.confirm.as_ref().unwrap();
    assert_eq!(confirm.title, t!(desk::ADD_TITLE, mac = "Mac-B"));
    assert_eq!(
        confirm.message,
        t!(
            desk::ADD_MESSAGE,
            mac = "Mac-B",
            note = t!(desk::CONCEALED_NOTE)
        )
    );

    let c = &view.candidates[1];
    assert_eq!(c.detail, t!(desk::NEEDS_DESK));
    let add = c.add.as_ref().unwrap();
    assert!(!add.enabled);
    assert_eq!(add.disabled_reason, t!(desk::NEEDS_DESK));

    fixtures::act(&mut state, &ctx, &c.key, ADD);
    fixtures::act(&mut state, &ctx, &b.key, ADD);
    assert_eq!(state.desk.sent, [Op::AddMember(grant("mac-b", true))]);

    // A Mac whose platform is not known, or not a Mac, is no candidate.
    state.known_hosts.get_mut("mac-c").unwrap().platform = "windows".into();
    assert_eq!(desk(&state).candidates.len(), 1);
}

/// R12: Allow, Add and the member switch are deliberate every time.
#[tokio::test]
async fn grant_actions_never_offer_dont_ask() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    let mut status = ready(&[("mac-b", false)]);
    status.invites = vec![v1::DeskInvite {
        device_id: "mac-c".into(),
        received_unix_ms: 1,
        expires_unix_ms: u64::MAX,
    }];
    set_status(&mut state, status);

    let rows = rows_now(&state);
    let invite = find_row(&rows, "desk.invite.mac-c");
    let allow = &invite.actions[0];
    assert_eq!(allow.id, ALLOW);
    assert_eq!(allow.role(), ActionRole::Primary);
    assert!(!allow.confirm.as_ref().unwrap().offer_dont_ask);
    let view = desk(&state);
    let candidate = &view.candidates[0];
    assert!(
        !candidate
            .add
            .as_ref()
            .unwrap()
            .confirm
            .as_ref()
            .unwrap()
            .offer_dont_ask
    );
    let member = row(&view, "mac-b");
    let share = member.share_action.as_ref().unwrap();
    assert_eq!(share.id, SHARE_ON);
    assert!(!share.confirm.as_ref().unwrap().offer_dont_ask);
    // `dont_ask` is ignored: each still writes exactly one grant.
    for (key, id) in [
        (invite.key.as_str(), ALLOW),
        (candidate.key.as_str(), ADD),
        (member.key.as_str(), SHARE_ON),
    ] {
        crate::update::intent(
            &mut state,
            &ctx,
            app::Intent {
                it: Some(It::MenuAction(app::MenuAction {
                    row_key: key.into(),
                    action_id: id.into(),
                    dont_ask: true,
                })),
            },
        );
    }
    // The typed switch intent never grants: Share asks first.
    intent_desk(
        &mut state,
        &ctx,
        app::desk_intent::Op::SetShare(app::DeskShare {
            device_id: "mac-c".into(),
            on: true,
        }),
    );
    fixtures::act(&mut state, &ctx, &invite.key, DECLINE);
    assert_eq!(
        state.desk.sent,
        [
            Op::AcceptInvite(grant("mac-c", true)),
            Op::AddMember(grant("mac-c", true)),
            Op::SetRights(grant("mac-b", true)),
            Op::DeclineInvite("mac-c".into()),
        ]
    );
    // Nothing is remembered that would skip the next confirmation.
    for key in [
        invite.key.as_str(),
        candidate.key.as_str(),
        "desk.member.mac-b",
    ] {
        assert!(state.menu.dismissed.get(key).is_none(), "{key}");
    }
}

// ------------------------------------------------------------- empty states

#[tokio::test]
async fn empty_states_follow_sharing() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    let mut status = ready(&[]);
    status.policy.as_mut().unwrap().enabled = false;
    set_status(&mut state, status.clone());
    let view = desk(&state);
    assert_eq!(view.empty_text, t!(desk::EMPTY_OFF));
    assert!(view.empty_action.is_none());

    // On, nothing shared, Macs to add.
    status.policy.as_mut().unwrap().enabled = true;
    set_status(&mut state, status.clone());
    let view = desk(&state);
    assert_eq!(view.empty_text, t!(desk::EMPTY_NO_MACS));
    let add = view.empty_action.unwrap();
    assert_eq!(add.id, ADD_A_MAC);
    assert_eq!(add.presentation(), Presentation::RaiseMainWindow);

    // Every Mac has an older Muster.
    for host in state.known_hosts.values_mut() {
        host.services.clear();
    }
    set_status(&mut state, status.clone());
    let view = desk(&state);
    assert_eq!(view.empty_text, t!(desk::EMPTY_NEEDS_UPDATE));
    assert!(view.empty_action.is_none());

    // No other Mac at all.
    state.known_hosts.clear();
    set_status(&mut state, status.clone());
    let view = desk(&state);
    assert_eq!(view.empty_text, t!(desk::EMPTY_NONE_PAIRED));
    let add = view.empty_action.unwrap();
    assert_eq!(add.id, ADD_DEVICE);
    assert_eq!(add.presentation(), Presentation::RaiseMainWindow);
    // The existing pairing flow, as an admin may start it.
    state.network.as_mut().unwrap().members[0].role = "admin".into();
    fixtures::act(&mut state, &ctx, KEY, ADD_DEVICE);
    assert_eq!(state.screen, Screen::Invite);

    // Sharing on: no empty state.
    set_status(&mut state, ready(&[("mac-b", true)]));
    let view = desk(&state);
    assert!(view.empty_text.is_empty() && view.empty_action.is_none());
}

// ------------------------------------------------------------- Quit

/// R8: sharing is on only with the switch on and a Mac shared; with every
/// grant off nothing about Quit, permissions or the badge says otherwise.
#[test]
fn quit_fields_need_sharing_on_and_a_member() {
    let mut state = macs();
    let mut status = ready(&[("mac-b", false), ("mac-c", false)]);
    status.permissions = Some(v1::DeskPermissions {
        accessibility: DeskAccess::Denied as i32,
        ..granted()
    });
    set_status(&mut state, status.clone());
    let menu = fixtures::menu(&state);
    assert!(!menu.quit_keeps_sharing);
    assert!(menu.quit_caption.is_empty());
    assert!(menu.pause_and_quit_label.is_empty());
    assert_eq!(menu.badge(), MenuBarBadge::None);
    assert!(desk(&state).permissions.iter().all(|p| !p.required));
    assert!(rows_now(&state).is_empty());

    status.policy.as_mut().unwrap().grants[1].share = true;
    set_status(&mut state, status.clone());
    let menu = fixtures::menu(&state);
    assert!(menu.quit_keeps_sharing);
    assert_eq!(menu.quit_caption, t!(desk::QUIT_CAPTION));
    assert_eq!(menu.pause_and_quit_label, t!(desk::PAUSE_AND_QUIT));
    assert_eq!(menu.badge(), MenuBarBadge::Problem);
    assert!(desk(&state).permissions.iter().all(|p| p.required));

    status.policy.as_mut().unwrap().enabled = false;
    set_status(&mut state, status);
    let menu = fixtures::menu(&state);
    assert!(!menu.quit_keeps_sharing);
    assert!(menu.pause_and_quit_label.is_empty());
}

#[tokio::test]
async fn pause_for_quit_echoes_after_the_daemon_answers() {
    use app::desk_intent::Op as I;
    let dir = tempfile::tempdir().unwrap();
    let (ctx, mut rx) = fixtures::context_and_loop(dir.path()).await;
    let mut state = macs();
    set_status(&mut state, ready(&[("mac-b", true)]));
    intent_desk(&mut state, &ctx, I::PauseForQuit(7));
    assert_eq!(state.desk.sent, [Op::SetEnabled(false)]);
    assert_eq!(desk(&state).paused_for_quit, 0, "no echo before the answer");
    let msg = next(&mut rx).await;
    assert!(matches!(msg, Msg::DeskAnswer { quit: 7, .. }));
    crate::update::msg(&mut state, &ctx, msg);
    let view = desk(&state);
    assert_eq!(view.paused_for_quit, 7);
    assert!(!view.enabled);
    assert!(view.notice.is_empty());
}

#[test]
fn refused_write_sets_notice_and_gives_no_echo() {
    let mut state = macs();
    set_status(&mut state, ready(&[("mac-b", true)]));
    let refused = || Error::Unavailable("the desk service is not running".into());
    msg_answer(&mut state, "set_enabled", 9, Err(refused()));
    let view = desk(&state);
    assert_eq!(view.paused_for_quit, 0);
    assert_eq!(
        view.notice,
        t!(desk::WRITE_FAILED, error = refused().shown())
    );
    assert_eq!(view.notice_tone(), Tone::Failed);
    assert!(state.toasts.is_empty(), "never only a toast");

    // The next success clears it.
    msg_answer(
        &mut state,
        "set_enabled",
        0,
        Ok(Box::new(ready(&[("mac-b", true)]))),
    );
    let view = desk(&state);
    assert!(view.notice.is_empty());
    assert_eq!(view.notice_tone(), Tone::Plain);
}

// ------------------------------------------------------------- options

#[tokio::test]
async fn interface_options_and_set_interface() {
    use app::desk_intent::Op as I;
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    let mut status = ready(&[("mac-b", true)]);
    set_status(&mut state, status.clone());
    let view = desk(&state);
    assert_eq!(view.interface, "auto");
    let values: Vec<_> = view
        .interface_options
        .iter()
        .map(|o| o.value.as_str())
        .collect();
    assert_eq!(
        values,
        ["auto", "thunderbolt", "wifi", "ethernet", "peerlink"]
    );
    assert_eq!(view.interface_options[0].label, t!(desk::INTERFACE_AUTO));
    assert_eq!(
        view.interface_options[0].detail,
        t!(desk::INTERFACE_AUTO_DETAIL)
    );
    assert!(!view.allow_relay);

    // A BSD name set from the CLI is offered as it is.
    status.policy.as_mut().unwrap().interface = "en5".into();
    set_status(&mut state, status);
    let view = desk(&state);
    assert_eq!(view.interface, "en5");
    let last = view.interface_options.last().unwrap();
    assert_eq!((last.value.as_str(), last.label.as_str()), ("en5", "en5"));

    intent_desk(&mut state, &ctx, I::SetInterface("thunderbolt".into()));
    intent_desk(&mut state, &ctx, I::SetInterface(String::new()));
    assert_eq!(
        state.desk.sent,
        [Op::SetOptions(v1::DeskOptions {
            interface: Some("thunderbolt".into()),
            ..Default::default()
        })]
    );
}

/// Every interface write, even of the same value, makes this Mac and its
/// peers forget the lanes they learned (ADR 0017), so app-core writes
/// "Connect over" only when the choice changes it (archived ADR 0436 §5).
#[tokio::test]
async fn reselecting_the_interface_writes_nothing() {
    use app::desk_intent::Op as I;
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    let interface = |value: &str| {
        Op::SetOptions(v1::DeskOptions {
            interface: Some(value.into()),
            ..Default::default()
        })
    };

    // Before musterd says what is selected, nothing is written.
    intent_desk(&mut state, &ctx, I::SetInterface("thunderbolt".into()));
    assert!(state.desk.sent.is_empty());

    // A stored "" is Automatic.
    let mut status = ready(&[("mac-b", true)]);
    status.policy.as_mut().unwrap().interface = String::new();
    set_status(&mut state, status.clone());
    assert_eq!(desk(&state).interface, "auto");
    intent_desk(&mut state, &ctx, I::SetInterface("auto".into()));
    assert!(
        state.desk.sent.is_empty(),
        "Automatic again forgets nothing"
    );
    intent_desk(&mut state, &ctx, I::SetInterface("thunderbolt".into()));
    assert_eq!(state.desk.sent, [interface("thunderbolt")]);

    // Once musterd stores it, choosing it again writes nothing; a BSD name
    // set from the CLI is compared as it is.
    for value in ["thunderbolt", "en5"] {
        state.desk.sent.clear();
        status.policy.as_mut().unwrap().interface = value.into();
        set_status(&mut state, status.clone());
        intent_desk(&mut state, &ctx, I::SetInterface(value.into()));
        assert!(state.desk.sent.is_empty(), "{value} again");
        intent_desk(&mut state, &ctx, I::SetInterface("auto".into()));
        assert_eq!(state.desk.sent, [interface("auto")]);
    }
}

// ------------------------------------------------------------- permissions

#[test]
fn permission_rows_projection() {
    let mut state = macs();
    let mut status = ready(&[("mac-b", true)]);
    status.permissions = Some(v1::DeskPermissions {
        accessibility: DeskAccess::NotDetermined as i32,
        input_monitoring: DeskAccess::Unknown as i32,
        listen_event: DeskAccess::Unknown as i32,
        post_event: DeskAccess::Granted as i32,
        ..granted()
    });
    set_status(&mut state, status.clone());
    let view = desk(&state);
    let kinds: Vec<_> = view.permissions.iter().map(|p| p.kind()).collect();
    assert_eq!(
        kinds,
        [PermissionKind::Accessibility, PermissionKind::PostEvent],
        "Input Monitoring is hidden while unknown"
    );
    let ax = &view.permissions[0];
    assert_eq!(ax.key, "desk.permission.accessibility");
    assert_eq!(ax.state(), PermissionState::Missing);
    assert_eq!(ax.tone(), Tone::Failed, "missing while sharing needs it");
    assert_eq!(ax.title, t!(desk::PERM_ACCESSIBILITY));
    assert_eq!(ax.state_text, t!(desk::PERM_MISSING));
    assert_eq!(ax.holder_name, "musterd");
    assert_eq!(
        ax.holder_path,
        "/Applications/Muster.app/Contents/MacOS/musterd"
    );
    assert_eq!(ax.instruction, t!(desk::PERM_INSTRUCTION));
    assert!(ax.required);
    assert_eq!(ids(&ax.fixes), [REQUEST, OPEN_SETTINGS, COPY_PATH]);
    assert_eq!(ax.fixes[0].role(), ActionRole::Primary);
    assert!(
        ax.fixes[1..]
            .iter()
            .all(|f| f.role() == ActionRole::Secondary)
    );
    let post = &view.permissions[1];
    assert_eq!(post.key, "desk.permission.post_event");
    assert_eq!(post.state(), PermissionState::Granted);
    assert_eq!(post.tone(), Tone::Success);
    assert_eq!(post.title, t!(desk::PERM_POST_EVENT));

    // Input Monitoring is the worse of its two reads; a restart marks every
    // granted row.
    status.permissions = Some(v1::DeskPermissions {
        input_monitoring: DeskAccess::Granted as i32,
        listen_event: DeskAccess::Denied as i32,
        restart_required: true,
        ..granted()
    });
    set_status(&mut state, status);
    let view = desk(&state);
    let states: Vec<_> = view
        .permissions
        .iter()
        .map(|p| (p.kind(), p.state()))
        .collect();
    assert_eq!(
        states,
        [
            (
                PermissionKind::Accessibility,
                PermissionState::RestartRequired
            ),
            (PermissionKind::InputMonitoring, PermissionState::Missing),
            (PermissionKind::PostEvent, PermissionState::RestartRequired),
        ]
    );
    assert_eq!(
        ids(&view.permissions[0].fixes),
        [OPEN_SETTINGS, RESTART_SERVICE, COPY_PATH]
    );
    assert_eq!(view.permissions[0].state_text, t!(desk::PERM_RESTART));
    assert_eq!(view.permissions[0].tone(), Tone::Attention);
    assert_eq!(view.permissions[1].tone(), Tone::Failed);
    assert_eq!(ids(&view.permissions[1].fixes), [OPEN_SETTINGS, COPY_PATH]);
    // Only the missing row is a problem in the panel.
    let rows = rows_now(&state);
    assert_eq!(keys(&rows), ["desk.permission.input_monitoring"]);
    let row = &rows[0];
    assert_eq!(
        row.title,
        t!(
            desk::PERM_ROW_TITLE,
            permission = t!(desk::PERM_INPUT_MONITORING)
        )
    );
    assert_eq!(row.detail, t!(desk::NEEDED_INPUT_MONITORING));
    assert_eq!(row.scope_label, t!(menu::SCOPE_THIS_MAC));
}

#[tokio::test]
async fn permission_fixes_emit_their_effects() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, shell) = recording(dir.path()).await;
    let mut state = macs();
    let mut status = ready(&[("mac-b", true)]);
    status.permissions = Some(v1::DeskPermissions {
        accessibility: DeskAccess::NotDetermined as i32,
        input_monitoring: DeskAccess::Granted as i32,
        listen_event: DeskAccess::NotDetermined as i32,
        post_event: DeskAccess::Denied as i32,
        ..granted()
    });
    set_status(&mut state, status);

    for kind in ["accessibility", "input_monitoring", "post_event"] {
        let key = format!("desk.permission.{kind}");
        fixtures::act(&mut state, &ctx, &key, OPEN_SETTINGS);
        fixtures::act(&mut state, &ctx, &key, REQUEST);
    }
    fixtures::act(&mut state, &ctx, "desk.permission.accessibility", COPY_PATH);
    let urls: Vec<_> = shell
        .effects
        .lock()
        .unwrap()
        .iter()
        .map(|ef| match ef {
            app::effect::Ef::OpenUrl(open) => open.url.clone(),
            app::effect::Ef::CopyText(copy) => format!("copy {}", copy.text),
            other => panic!("unexpected effect {other:?}"),
        })
        .collect();
    let pane = "x-apple.systempreferences:com.apple.preference.security?";
    assert_eq!(
        urls,
        [
            format!("{pane}Privacy_Accessibility"),
            format!("{pane}Privacy_ListenEvent"),
            format!("{pane}Privacy_Accessibility"),
            "copy /Applications/Muster.app/Contents/MacOS/musterd".into(),
        ]
    );
    // Request asks for the half never asked; Post Event was refused, so it
    // offers no request.
    assert_eq!(
        state.desk.sent,
        [Op::RequestPermission(0), Op::RequestPermission(2)]
    );

    // Fix… is the first fix of the first missing permission.
    shell.effects.lock().unwrap().clear();
    state.desk.sent.clear();
    fixtures::act(&mut state, &ctx, KEY, FIX);
    assert_eq!(state.desk.sent, [Op::RequestPermission(0)]);
}

#[tokio::test]
async fn restart_fix_respects_can_restart_desktop() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    let mut status = ready(&[("mac-b", true)]);
    status.permissions = Some(v1::DeskPermissions {
        restart_required: true,
        ..granted()
    });
    set_status(&mut state, status);
    state.busy = 1;
    let view = desk(&state);
    let restart = &view.permissions[0].fixes[1];
    assert_eq!(restart.id, RESTART_SERVICE);
    assert!(!restart.enabled);
    assert_eq!(restart.disabled_reason, t!(network::FINISH_BEFORE_RESTART));
    fixtures::act(
        &mut state,
        &ctx,
        "desk.permission.accessibility",
        RESTART_SERVICE,
    );
    assert!(state.effects.is_empty());
    state.busy = 0;
    assert!(desk(&state).permissions[0].fixes[1].enabled);
    fixtures::act(
        &mut state,
        &ctx,
        "desk.permission.accessibility",
        RESTART_SERVICE,
    );
    assert_eq!(
        state.effects.values().collect::<Vec<_>>(),
        [&EffectKind::DesktopHelper]
    );
}

// ------------------------------------------------------------- attention

#[tokio::test]
async fn interrupted_row_turns_sharing_on_again() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    let mut status = ready(&[("mac-b", true)]);
    status.mode = DeskMode::Interrupted as i32;
    let policy = status.policy.as_mut().unwrap();
    policy.enabled = false;
    policy.stopped_reason = "interrupted".into();
    set_status(&mut state, status);
    let rows = rows_now(&state);
    let row = find_row(&rows, "desk.interrupted");
    assert_eq!(row.kind(), AttentionKind::AttentionDeskInterrupted);
    assert_eq!(row.tone(), Tone::Failed);
    assert_eq!(ids(&row.actions), [TURN_ON, DISMISS]);
    assert_eq!(fixtures::menu(&state).badge(), MenuBarBadge::Problem);
    fixtures::act(&mut state, &ctx, "desk.interrupted", TURN_ON);
    assert_eq!(state.desk.sent, [Op::SetEnabled(true)]);
}

/// A dismissal holds across launches while its row would show, and ends
/// with the condition: the next interruption shows again.
#[tokio::test]
async fn dismissed_interrupted_stays_dismissed_across_reload() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    state.menu.dismissed = crate::update::menu_bar::Seen::load_dismissed(dir.path());
    let mut interrupted = ready(&[("mac-b", true)]);
    interrupted.mode = DeskMode::Interrupted as i32;
    interrupted.policy.as_mut().unwrap().enabled = false;
    set_status(&mut state, interrupted.clone());
    fixtures::act(&mut state, &ctx, "desk.interrupted", DISMISS);
    assert!(rows_now(&state).is_empty());
    assert_eq!(fixtures::menu(&state).badge(), MenuBarBadge::None);

    // Another launch reads the same dismissal.
    let mut relaunched = macs();
    relaunched.menu.dismissed = crate::update::menu_bar::Seen::load_dismissed(dir.path());
    set_status(&mut relaunched, interrupted.clone());
    assert!(rows_now(&relaunched).is_empty());

    // Sharing runs again, then stops again: the row is back.
    set_status(&mut relaunched, ready(&[("mac-b", true)]));
    set_status(&mut relaunched, interrupted);
    assert_eq!(keys(&rows_now(&relaunched)), ["desk.interrupted"]);
    assert!(
        crate::update::menu_bar::Seen::load_dismissed(dir.path())
            .get("desk.interrupted")
            .is_none()
    );
}

/// archived ADR 0436 §7: a dismissed update row stays dismissed after a relaunch,
/// although the first status arrives before Mac-C's DeviceInfo says it has
/// no desk.v1; it ends once Mac-C speaks desk.v1.
#[tokio::test]
async fn dismissed_update_row_survives_relaunch_before_device_info() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let older = |state: &mut State| {
        state.known_hosts.insert(
            "mac-c".into(),
            crate::state::KnownHost {
                platform: "macos".into(),
                services: Vec::new(),
            },
        );
    };
    let mut status = ready(&[("mac-c", true)]);
    status.peers.clear();
    let mut state = macs();
    older(&mut state);
    state.menu.dismissed = crate::update::menu_bar::Seen::load_dismissed(dir.path());
    set_status(&mut state, status.clone());
    assert_eq!(keys(&rows_now(&state)), ["desk.update.mac-c"]);
    fixtures::act(&mut state, &ctx, "desk.update.mac-c", DISMISS);
    assert!(rows_now(&state).is_empty());

    // Another launch: musterd answers before Mac-C's DeviceInfo.
    let mut relaunched = macs();
    relaunched.known_hosts.remove("mac-c");
    relaunched.menu.dismissed = crate::update::menu_bar::Seen::load_dismissed(dir.path());
    set_status(&mut relaunched, status.clone());
    let stored = crate::update::menu_bar::Seen::load_dismissed(dir.path());
    assert!(stored.get("desk.update.mac-c").is_some(), "kept on disk");
    // Sharing paused for a while does not end it either.
    status.policy.as_mut().unwrap().enabled = false;
    set_status(&mut relaunched, status.clone());
    status.policy.as_mut().unwrap().enabled = true;
    set_status(&mut relaunched, status.clone());
    older(&mut relaunched);
    assert!(rows_now(&relaunched).is_empty(), "still dismissed");

    // Mac-C updates: the condition ends, and so does the dismissal.
    relaunched
        .known_hosts
        .get_mut("mac-c")
        .unwrap()
        .services
        .push(muster_proto::DESK.into());
    set_status(&mut relaunched, status);
    assert!(relaunched.menu.dismissed.get("desk.update.mac-c").is_none());
}

/// A relay row's dismissal waits while Mac-B is not linked (its path is
/// not known), and ends on a direct path.
#[tokio::test]
async fn dismissed_relay_row_waits_for_a_known_path() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    let mut status = ready(&[("mac-b", true)]);
    peer_of(&mut status, "mac-b").path = DeskPath::Relay as i32;
    set_status(&mut state, status.clone());
    fixtures::act(&mut state, &ctx, "desk.relay.mac-b", DISMISS);
    assert!(rows_now(&state).is_empty());

    // musterd restarted: Mac-B is not linked yet.
    let mut unlinked = status.clone();
    let p = peer_of(&mut unlinked, "mac-b");
    p.linked_in = false;
    p.linked_out = false;
    p.path = DeskPath::Unknown as i32;
    set_status(&mut state, unlinked);
    set_status(&mut state, status.clone());
    assert!(rows_now(&state).is_empty(), "still dismissed");

    // A direct path ends the condition; the next relay path shows again.
    let mut direct = status.clone();
    peer_of(&mut direct, "mac-b").path = DeskPath::Direct as i32;
    set_status(&mut state, direct);
    set_status(&mut state, status);
    assert_eq!(keys(&rows_now(&state)), ["desk.relay.mac-b"]);
}

/// A peer's chord row is keyed by the stopped run, so its dismissal holds
/// while the watch reopens; it expires 10 minutes after this core saw the
/// stop, and a stop already there at launch is old news (no row).
#[tokio::test]
async fn chord_row_keyed_by_run_across_reopen_and_relaunch() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    state.menu.dismissed = crate::update::menu_bar::Seen::load_dismissed(dir.path());
    let mut stopped = ready(&[("mac-b", true)]);
    stopped.mode = DeskMode::Stopped as i32;
    stopped.doc = Some(v1::DeskDocSummary {
        run: Some(v1::DeskRun {
            stamp: Some(v1::DeskStamp {
                lamport: 9,
                author: "mac-b".into(),
            }),
            active: false,
            epoch: "e2".into(),
            reason: DeskReason::Chord as i32,
            delivered_by: "mac-b".into(),
        }),
        ..Default::default()
    });
    set_status(&mut state, ready(&[("mac-b", true)]));
    set_status(&mut state, stopped.clone());
    let key = "desk.ended.chord.9/mac-b/e2";
    assert_eq!(keys(&rows_now(&state)), [key]);
    let (_, at) = state.desk.chord.clone().unwrap();
    assert_eq!(attention_rows(&state, at + ENDED_FOR_MS - 1).len(), 1);
    assert!(attention_rows(&state, at + ENDED_FOR_MS).is_empty());

    // The watch ends and reopens on the same stop: same row, same time.
    state.desk.status = None;
    set_status(&mut state, stopped.clone());
    assert_eq!(state.desk.chord.as_ref().unwrap().1, at);
    fixtures::act(&mut state, &ctx, key, DISMISS);
    state.desk.status = None;
    set_status(&mut state, stopped.clone());
    assert!(rows_now(&state).is_empty(), "the dismissal holds");

    // A relaunch finds the desk stopped: the status line says it, no row.
    let mut relaunched = macs();
    relaunched.menu.dismissed = crate::update::menu_bar::Seen::load_dismissed(dir.path());
    set_status(&mut relaunched, stopped);
    assert_eq!(
        desk(&relaunched).status,
        t!(desk::STATUS_STOPPED_BY, mac = "Mac-B")
    );
    assert!(rows_now(&relaunched).is_empty());
}

#[tokio::test]
async fn desk_ended_rows_per_reason() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    let now = now_ms();
    let cases = [
        (
            DeskReason::Silence,
            t!(desk::ENDED_SILENCE, mac = "Mac-B"),
            Tone::Attention,
        ),
        (
            DeskReason::GrantRevoked,
            t!(desk::ENDED_REVOKED, mac = "Mac-B"),
            Tone::Attention,
        ),
        (
            DeskReason::Released,
            t!(desk::ENDED_RELEASED, mac = "Mac-B"),
            Tone::Attention,
        ),
        (
            DeskReason::LocalInput,
            t!(desk::ENDED_LOCAL_INPUT, mac = "Mac-B"),
            Tone::Attention,
        ),
        (
            DeskReason::RemoteControlled,
            t!(desk::ENDED_REMOTE, mac = "Mac-B"),
            Tone::Attention,
        ),
        (
            DeskReason::AdapterDown,
            t!(desk::ENDED_ADAPTER_DOWN, mac = "Mac-B"),
            Tone::Failed,
        ),
        (
            DeskReason::Interrupted,
            t!(desk::ENDED_INTERRUPTED, mac = "Mac-B"),
            Tone::Attention,
        ),
        (
            DeskReason::InterfaceDown,
            t!(
                desk::ENDED_INTERFACE_DOWN,
                mac = "Mac-B",
                interface = t!(desk::INTERFACE_THUNDERBOLT)
            ),
            Tone::Attention,
        ),
    ];
    for (reason, title, tone) in cases {
        let mut status = ready(&[("mac-b", true)]);
        status.end = Some(v1::DeskEnd {
            device_id: "mac-b".into(),
            reason: reason as i32,
            at_unix_ms: now - 1_000,
        });
        set_status(&mut state, status);
        let rows = attention_rows(&state, now);
        assert_eq!(rows.len(), 1, "{reason:?}");
        let row = &rows[0].row;
        assert_eq!(row.key, format!("desk.ended.{}", now - 1_000));
        assert_eq!(row.kind(), AttentionKind::AttentionDeskEnded);
        assert_eq!(row.title, title, "{reason:?}");
        assert_eq!(row.tone(), tone, "{reason:?}");
        assert_eq!(row.scope_label, "Mac-B");
        let expected: &[&str] = if reason == DeskReason::GrantRevoked {
            &[OPEN_MUSTER_SETTINGS, DISMISS]
        } else {
            &[DISMISS]
        };
        assert_eq!(ids(&row.actions), expected, "{reason:?}");
        if reason == DeskReason::GrantRevoked {
            assert_eq!(row.actions[0].presentation(), Presentation::RaiseMainWindow);
        }
    }
    // Reasons this Mac caused leave no row.
    let mut status = ready(&[("mac-b", true)]);
    status.end = Some(v1::DeskEnd {
        device_id: "mac-b".into(),
        reason: DeskReason::Paused as i32,
        at_unix_ms: now,
    });
    set_status(&mut state, status);
    assert!(attention_rows(&state, now).is_empty());

    // Open Settings… on a revoked row only navigates; Dismiss hides it.
    let mut status = ready(&[("mac-b", true)]);
    status.end = Some(v1::DeskEnd {
        device_id: "mac-b".into(),
        reason: DeskReason::GrantRevoked as i32,
        at_unix_ms: now,
    });
    set_status(&mut state, status);
    let key = format!("desk.ended.{now}");
    fixtures::act(&mut state, &ctx, &key, OPEN_MUSTER_SETTINGS);
    assert!(state.desk.sent.is_empty());
    fixtures::act(&mut state, &ctx, &key, DISMISS);
    assert!(attention_rows(&state, now).is_empty());
}

#[test]
fn desk_ended_expires_after_ten_minutes() {
    let mut state = macs();
    let at = now_ms();
    let mut status = ready(&[("mac-b", true)]);
    status.end = Some(v1::DeskEnd {
        device_id: "mac-b".into(),
        reason: DeskReason::Silence as i32,
        at_unix_ms: at,
    });
    set_status(&mut state, status);
    assert_eq!(attention_rows(&state, at + ENDED_FOR_MS - 1).len(), 1);
    assert!(attention_rows(&state, at + ENDED_FOR_MS).is_empty());
}

#[tokio::test]
async fn relay_blocked_rows_in_both_directions() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    let mut status = ready(&[("mac-b", true), ("mac-c", true)]);
    peer_of(&mut status, "mac-b").path = DeskPath::Relay as i32;
    let c = peer_of(&mut status, "mac-c");
    c.path = DeskPath::Relay as i32;
    c.rights_for_you.as_mut().unwrap().relay = false;
    status.policy.as_mut().unwrap().allow_relay = false;
    set_status(&mut state, status.clone());
    let rows = rows_now(&state);
    let inbound = find_row(&rows, "desk.relay.mac-b");
    assert_eq!(inbound.kind(), AttentionKind::AttentionRelayBlocked);
    assert_eq!(inbound.title, t!(desk::RELAY_IN_TITLE, mac = "Mac-B"));
    assert_eq!(ids(&inbound.actions), [OPEN_MUSTER_SETTINGS, DISMISS]);
    assert_eq!(inbound.actions[0].label, t!(desk::ALLOW_OVER_RELAY));
    assert_eq!(
        inbound.actions[0].presentation(),
        Presentation::RaiseMainWindow
    );
    fixtures::act(&mut state, &ctx, "desk.relay.mac-b", OPEN_MUSTER_SETTINGS);
    assert!(state.desk.sent.is_empty());

    // With relay allowed here, only Mac-C's own refusal is left.
    status.policy.as_mut().unwrap().allow_relay = true;
    set_status(&mut state, status.clone());
    let rows = rows_now(&state);
    assert_eq!(keys(&rows), ["desk.relay.mac-c"]);
    assert_eq!(rows[0].title, t!(desk::OUT_RELAY, mac = "Mac-C"));
    assert_eq!(ids(&rows[0].actions), [DISMISS]);

    // A direct path clears it.
    peer_of(&mut status, "mac-c").path = DeskPath::Direct as i32;
    set_status(&mut state, status);
    assert!(rows_now(&state).is_empty());
}

#[test]
fn needs_update_row_for_incompatible_member() {
    let mut state = macs();
    let mut status = ready(&[("mac-b", true), ("mac-c", false)]);
    peer_of(&mut status, "mac-b").incompatible = true;
    peer_of(&mut status, "mac-c").incompatible = true;
    set_status(&mut state, status);
    let rows = rows_now(&state);
    assert_eq!(keys(&rows), ["desk.update.mac-b"], "only shared Macs");
    assert_eq!(rows[0].title, t!(desk::UPDATE_TITLE, mac = "Mac-B"));
    assert_eq!(rows[0].tone(), Tone::Attention);
    assert_eq!(ids(&rows[0].actions), [DISMISS]);
}

/// U-e: the one-time notice after an upgrade; Dismiss asks musterd to
/// clear its flag.
#[tokio::test]
async fn clipboard_notice_row_and_dismiss() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    set_status(&mut state, ready(&[("mac-b", true)]));
    assert!(
        rows_now(&state).is_empty(),
        "a fresh install shows no notice"
    );
    let mut status = ready(&[("mac-b", true)]);
    status.policy.as_mut().unwrap().clipboard_notice = true;
    set_status(&mut state, status);
    let rows = rows_now(&state);
    let row = find_row(&rows, "desk.clipboard_notice");
    assert_eq!(row.kind(), AttentionKind::AttentionClipboardNotice);
    assert_eq!(row.tone(), Tone::Attention);
    assert_eq!(row.title, t!(desk::CLIPBOARD_NOTICE));
    assert_eq!(row.detail, t!(desk::CONCEALED_NOTE));
    assert_eq!(ids(&row.actions), [DISMISS]);
    fixtures::act(&mut state, &ctx, "desk.clipboard_notice", DISMISS);
    assert_eq!(state.desk.sent, [Op::DismissClipboardNotice(true)]);
}

/// Manage…, Add a Mac… and every Open Settings… raise the main window and
/// ask for Settings › Shared Macs, writing nothing; each saves the open
/// drafts first.
#[tokio::test]
async fn settings_actions_raise_the_main_window_and_save_the_draft() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    // Nothing shared yet, Mac-B on a relay while relay is off, and Mac-C
    // stopped sharing with this Mac.
    let mut status = ready(&[("mac-b", false), ("mac-c", true)]);
    peer_of(&mut status, "mac-c").path = DeskPath::Relay as i32;
    status.end = Some(v1::DeskEnd {
        device_id: "mac-c".into(),
        reason: DeskReason::GrantRevoked as i32,
        at_unix_ms: now_ms(),
    });
    status.policy.as_mut().unwrap().grants[1].share = false;
    set_status(&mut state, status.clone());
    let view = desk(&state);
    let add = view.empty_action.as_ref().unwrap();
    assert_eq!(add.id, ADD_A_MAC);
    let manage = view.manage.as_ref().unwrap();
    for action in [add, manage] {
        assert_eq!(action.presentation(), Presentation::RaiseMainWindow);
    }
    fixtures::act(&mut state, &ctx, KEY, MANAGE);
    fixtures::act(&mut state, &ctx, KEY, ADD_A_MAC);

    status.policy.as_mut().unwrap().grants[1].share = true;
    set_status(&mut state, status);
    let rows = rows_now(&state);
    let ended = rows
        .iter()
        .find(|r| r.kind() == AttentionKind::AttentionDeskEnded)
        .unwrap();
    let relay = find_row(&rows, "desk.relay.mac-c");
    for row in [ended, relay] {
        let open = &row.actions[0];
        assert_eq!(open.id, OPEN_MUSTER_SETTINGS);
        assert_eq!(open.presentation(), Presentation::RaiseMainWindow);
        fixtures::act(&mut state, &ctx, &row.key, OPEN_MUSTER_SETTINGS);
    }
    let target = state.settings_section.expect("Settings asked for");
    assert_eq!(
        (target.section(), target.id),
        (SettingsSection::SharedMacs, 4)
    );
    assert_eq!(state.screen, Screen::Settings);
    assert!(state.desk.sent.is_empty());
    for id in [OPEN_MUSTER_SETTINGS, MANAGE, ADD_A_MAC, ADD_DEVICE, ARRANGE] {
        let action = It::MenuAction(app::MenuAction {
            row_key: KEY.into(),
            action_id: id.into(),
            dont_ask: false,
        });
        assert!(crate::drafts::saves_before(&action), "{id}");
    }
    assert!(crate::drafts::saves_before(&It::OpenSettings(
        app::OpenSettings {
            section: SettingsSection::SharedMacs as i32,
        }
    )));
}

#[test]
fn lock_picker_off_host_and_only_shared_peers() {
    let mut state = macs();
    let mut status = ready(&[("mac-b", true), ("mac-c", false)]);
    let policy = status.policy.as_mut().unwrap();
    policy.lock_source = "mac-b".into();
    policy.follow_desk_locks = true;
    set_status(&mut state, status);
    let view = desk(&state);
    assert_eq!(view.lock_source, "mac-b");
    let values: Vec<_> = view.lock_sources.iter().map(|c| c.value.as_str()).collect();
    assert_eq!(values, ["", state.self_id.as_str(), "mac-b"]);
}
