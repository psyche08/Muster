//! This Mac's displays (archived ADR 0436 §6), on Mac-A's desktop core: a built-in
//! panel driven by DisplayServices and a Studio Display driven by DDC/CI.
//! Statuses are written as musterd sends them; the watch tests run against
//! the in-process daemon, which controls no display.

use super::*;
use crate::update::menu_bar::tests as fixtures;
use muster_proto::app::{MenuBarBadge, ServiceState};
use std::path::Path;

// ------------------------------------------------------------- fixtures

const BUILT_IN: &str = "37D8832A-2D66-02CA-B9F7-8F30A301B230";
const STUDIO: &str = "9C2B1A55-0D3E-4F21-8A77-1B5C2E6F0A10";

fn built_in() -> v1::MonitorPanel {
    v1::MonitorPanel {
        uuid: BUILT_IN.into(),
        name: "Built-in Retina Display".into(),
        built_in: true,
        main: true,
        method: MonitorMethod::DisplayServices as i32,
        has_level: true,
        level: 0.654,
        points_w: 1512,
        points_h: 982,
        pixels_w: 3024,
        pixels_h: 1964,
        refresh_hz: 120.0,
        width_mm: 302,
        height_mm: 196,
        disconnect: MonitorDisconnect::Allowed as i32,
        ..Default::default()
    }
}

fn studio() -> v1::MonitorPanel {
    v1::MonitorPanel {
        uuid: STUDIO.into(),
        name: "Studio Display".into(),
        method: MonitorMethod::Ddc as i32,
        has_level: true,
        level: 0.5,
        ddc_available: true,
        ddc_enabled: true,
        points_w: 2560,
        points_h: 1440,
        pixels_w: 5120,
        pixels_h: 2880,
        refresh_hz: 60.0,
        width_mm: 597,
        height_mm: 336,
        disconnect: MonitorDisconnect::Allowed as i32,
        ..Default::default()
    }
}

/// The helper has listed these displays.
fn listed(panels: Vec<v1::MonitorPanel>) -> v1::MonitorsStatus {
    v1::MonitorsStatus {
        panels,
        listed: true,
        rev: 1,
        ..Default::default()
    }
}

/// Mac-A's desktop core with both displays listed.
fn displays() -> State {
    let mut state = fixtures::desktop();
    set_status(&mut state, listed(vec![built_in(), studio()]));
    state
}

fn monitors(state: &State) -> app::MonitorsView {
    view(state).expect("a macOS desktop core shows its displays")
}

fn row_of(view: &app::MonitorsView, uuid: &str) -> app::MonitorRow {
    view.groups
        .iter()
        .flat_map(|g| &g.rows)
        .find(|r| r.uuid == uuid)
        .cloned()
        .unwrap_or_else(|| panic!("no row {uuid}"))
}

fn ids(actions: &[app::PanelAction]) -> Vec<&str> {
    actions.iter().map(|a| a.id.as_str()).collect()
}

fn rows_now(state: &State) -> Vec<app::MenuAttentionRow> {
    attention_rows(state)
        .into_iter()
        .map(|item| item.row)
        .collect()
}

fn keys(rows: &[app::MenuAttentionRow]) -> Vec<&str> {
    rows.iter().map(|r| r.key.as_str()).collect()
}

/// One display changed, the rest as they are; the revision grows.
fn change(state: &mut State, uuid: &str, edit: impl FnOnce(&mut v1::MonitorPanel)) {
    let mut status = state.monitors.status.clone().unwrap();
    status.rev += 1;
    edit(
        status
            .panels
            .iter_mut()
            .find(|p| p.uuid == uuid)
            .expect("a listed display"),
    );
    set_status(state, status);
}

fn intent_monitors(state: &mut State, ctx: &Ctx, op: app::monitors_intent::Op) {
    crate::update::intent(
        state,
        ctx,
        app::Intent {
            it: Some(It::Monitors(app::MonitorsIntent { op: Some(op) })),
        },
    );
}

fn set_level(key: &str, percent: u32, commit: bool) -> app::monitors_intent::Op {
    app::monitors_intent::Op::SetLevel(app::SetLevel {
        key: key.into(),
        percent,
        commit,
    })
}

fn key(uuid: &str) -> String {
    format!("monitors.{uuid}")
}

fn detail(parts: &[String]) -> String {
    parts.join(SEPARATOR)
}

/// The next displays message from the reducer's loop.
async fn next(rx: &mut mpsc::UnboundedReceiver<Loop>) -> Msg {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let next = tokio::time::timeout_at(deadline, rx.recv())
            .await
            .expect("a monitors message arrives")
            .expect("the loop stays open");
        let Loop::Msg(msg) = next else {
            continue;
        };
        if matches!(
            *msg,
            Msg::Monitors { .. } | Msg::MonitorsWatchEnded { .. } | Msg::MonitorsAnswer { .. }
        ) {
            return *msg;
        }
    }
}

async fn context(dir: &Path) -> Ctx {
    fixtures::context(dir).await
}

// ------------------------------------------------------------- the watch

/// R10: the watch reports every end; the view waits for musterd again and
/// the watch reopens after 2 s, 4 s, then doubling up to 30 s, or at once
/// when musterd answers DeviceInfo.
#[tokio::test]
async fn monitors_watch_reopens_after_daemon_restart() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, mut rx) = fixtures::context_and_loop(dir.path()).await;
    let mut state = displays();
    // musterd is gone: the watch cannot start, and says so.
    ctx.backend.local().close();
    open_watch(&mut state, &ctx);
    let first = state.monitors.watching().unwrap();
    let msg = next(&mut rx).await;
    assert!(matches!(
        &msg,
        Msg::MonitorsWatchEnded { epoch, unavailable: false } if *epoch == first
    ));
    crate::update::msg(&mut state, &ctx, msg);
    assert_eq!(state.monitors.watching(), None);
    let view = monitors(&state);
    assert!(view.loading, "nothing is claimed until musterd answers");
    assert!(view.groups.is_empty());
    assert!(view.empty_text.is_empty());
    assert_eq!(state.monitors.reopen_in, Some(Duration::from_secs(2)));

    // An end the core already handled changes nothing.
    let stale = Msg::MonitorsWatchEnded {
        epoch: first,
        unavailable: false,
    };
    crate::update::msg(&mut state, &ctx, stale);
    assert_eq!(state.monitors.reopen_in, Some(Duration::from_secs(2)));

    for secs in [4, 8, 16, 30, 30] {
        let retry = state.monitors.retry;
        crate::update::msg(&mut state, &ctx, Msg::MonitorsWatchRetry { retry });
        let epoch = state.monitors.watching().expect("the timer reopens it");
        let msg = next(&mut rx).await;
        assert!(matches!(&msg, Msg::MonitorsWatchEnded { epoch: e, .. } if *e == epoch));
        crate::update::msg(&mut state, &ctx, msg);
        assert_eq!(state.monitors.reopen_in, Some(Duration::from_secs(secs)));
    }

    // The restarted musterd answers DeviceInfo: the watch opens at once and
    // its first status shows the displays again.
    let dir = tempfile::tempdir().unwrap();
    let (ctx, _rx) = fixtures::context_and_loop(dir.path()).await;
    let stale = state.monitors.retry;
    let info = state.self_info.clone().unwrap();
    crate::update::msg(&mut state, &ctx, Msg::Info(Ok(info)));
    let epoch = state.monitors.watching().expect("reopened without waiting");
    assert_eq!(state.monitors.reopen_in, None);
    let status = Box::new(listed(vec![built_in()]));
    crate::update::msg(&mut state, &ctx, Msg::Monitors { epoch, status });
    assert!(!monitors(&state).loading);
    assert_eq!(state.monitors.failures, 0);
    crate::update::msg(&mut state, &ctx, Msg::MonitorsWatchRetry { retry: stale });
    assert_eq!(state.monitors.watching(), Some(epoch));
}

/// A daemon that controls no display brightness answers Unavailable: the
/// Displays view goes until a later watch answers.
#[tokio::test]
async fn unavailable_daemon_hides_section() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, mut rx) = fixtures::context_and_loop(dir.path()).await;
    let mut state = fixtures::desktop();
    assert!(monitors(&state).loading, "shown while musterd may answer");
    open_watch(&mut state, &ctx);
    let first = state.monitors.watching().unwrap();
    let msg = next(&mut rx).await;
    assert!(matches!(
        &msg,
        Msg::MonitorsWatchEnded { epoch, unavailable: true } if *epoch == first
    ));
    crate::update::msg(&mut state, &ctx, msg);
    assert!(view(&state).is_none());
    assert!(crate::render::view_model(&state).monitors.is_none());
    assert_eq!(state.monitors.reopen_in, Some(Duration::from_secs(2)));
    // Nothing is asked of it meanwhile.
    intent_monitors(&mut state, &ctx, set_level(&key(BUILT_IN), 40, true));
    crate::update::intent(
        &mut state,
        &ctx,
        app::Intent {
            it: Some(It::MenuPanel(app::MenuPanel {
                open: true,
                status_item_shown: true,
            })),
        },
    );
    assert!(state.monitors.sent.is_empty());

    // A later watch that answers brings it back.
    let retry = state.monitors.retry;
    crate::update::msg(&mut state, &ctx, Msg::MonitorsWatchRetry { retry });
    let epoch = state.monitors.watching().unwrap();
    let status = Box::new(listed(vec![built_in()]));
    crate::update::msg(&mut state, &ctx, Msg::Monitors { epoch, status });
    assert_eq!(monitors(&state).groups.len(), 1);
}

#[tokio::test]
async fn monitors_watch_survives_background_and_ends_with_cancel_all() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let mut state = fixtures::desktop();
    crate::update::network::load_basics(&mut state, &ctx);
    let epoch = state
        .monitors
        .watching()
        .expect("load_basics opens the monitors watch");
    let token = state.monitors.watch.as_ref().unwrap()._watch.token.clone();

    crate::update::lifecycle(&mut state, &ctx, app::Lifecycle::Background);
    assert_eq!(state.monitors.watching(), Some(epoch));
    assert!(!token.is_cancelled());
    crate::update::network::load_basics(&mut state, &ctx);
    assert_eq!(state.monitors.watching(), Some(epoch));

    state.cancel_all();
    assert_eq!(state.monitors.watching(), None);
    assert!(token.is_cancelled());
    let ended = Msg::MonitorsWatchEnded {
        epoch,
        unavailable: false,
    };
    crate::update::msg(&mut state, &ctx, ended);
    assert_eq!(state.monitors.reopen_in, None);
    assert_eq!(state.monitors.watching(), None);
}

#[tokio::test]
async fn embedded_core_has_no_monitors_view() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let mut state = State::new(true, Some("phone".into()));
    crate::update::network::load_basics(&mut state, &ctx);
    assert_eq!(state.monitors.watching(), None);
    set_status(&mut state, listed(vec![built_in()]));
    assert!(view(&state).is_none());
    assert!(crate::render::view_model(&state).monitors.is_none());
    assert!(attention_rows(&state).is_empty());
    intent_monitors(&mut state, &ctx, set_level(&key(BUILT_IN), 40, true));
    assert!(state.monitors.sent.is_empty());
}

/// The panel re-reads the list and the DisplayServices levels when it
/// opens; DDC is never read for that.
#[tokio::test]
async fn panel_open_sends_list_never_refresh() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let mut state = displays();
    let panel = |state: &mut State, open: bool| {
        crate::update::intent(
            state,
            &ctx,
            app::Intent {
                it: Some(It::MenuPanel(app::MenuPanel {
                    open,
                    status_item_shown: true,
                })),
            },
        );
    };
    panel(&mut state, true);
    assert_eq!(state.monitors.sent, [Op::List(true)]);
    // Already open: no second read.
    panel(&mut state, true);
    panel(&mut state, false);
    assert_eq!(state.monitors.sent, [Op::List(true)]);
    panel(&mut state, true);
    assert_eq!(state.monitors.sent, [Op::List(true), Op::List(true)]);
}

/// Statuses and answers both carry the whole list; one older than what the
/// watch already brought never moves a slider back.
#[test]
fn answers_older_than_the_watch_are_dropped() {
    let mut state = displays();
    change(&mut state, BUILT_IN, |p| p.level = 0.8);
    let rev = state.monitors.status.as_ref().unwrap().rev;
    let mut older = listed(vec![built_in(), studio()]);
    older.rev = rev - 1;
    msg_answer(&mut state, SET_LEVEL, BUILT_IN.into(), Ok(Box::new(older)));
    assert_eq!(row_of(&monitors(&state), BUILT_IN).applied_percent, 80);
    let mut newer = listed(vec![built_in(), studio()]);
    newer.rev = rev + 1;
    msg_answer(&mut state, LIST, String::new(), Ok(Box::new(newer)));
    assert_eq!(row_of(&monitors(&state), BUILT_IN).applied_percent, 65);
}

// ------------------------------------------------------------- the view

#[test]
fn monitors_projection_from_status() {
    let state = displays();
    let view = monitors(&state);
    assert!(view.supported);
    assert!(!view.loading);
    assert_eq!(view.scope_label, t!(menu::SCOPE_THIS_MAC));
    assert!(view.empty_text.is_empty());
    assert!(view.notice.is_empty());
    assert_eq!(view.groups.len(), 1, "this Mac's displays only");
    let group = &view.groups[0];
    assert_eq!(group.key, "monitors.group.mac-a");
    assert_eq!(group.device_id, "mac-a");
    assert_eq!(group.title, t!(menu::SCOPE_THIS_MAC));
    assert!(group.this_mac && group.expanded);
    assert_eq!(group.presence(), Presence::Online);
    assert_eq!(group.summary, t!(monitors::GROUP_DISPLAYS, count = 2));
    assert_eq!(
        group
            .rows
            .iter()
            .map(|r| r.key.as_str())
            .collect::<Vec<_>>(),
        [key(BUILT_IN), key(STUDIO)],
        "in the order the system lists them"
    );

    let panel = row_of(&view, BUILT_IN);
    assert_eq!(panel.title, "Built-in Retina Display");
    assert_eq!(
        panel.detail,
        detail(&[
            t!(monitors::DETAIL_BUILT_IN),
            t!(monitors::DETAIL_DIAGONAL, inches = 14),
            t!(monitors::DETAIL_MAIN),
            t!(monitors::DETAIL_RESOLUTION, width = 1512, height = 982),
            t!(monitors::DETAIL_REFRESH, hz = 120),
        ])
    );
    assert!(panel.built_in);
    assert_eq!(panel.method(), MonitorMethod::DisplayServices);
    assert_eq!(panel.method_text, t!(monitors::METHOD_DISPLAY_SERVICES));
    assert_eq!(panel.apply(), ApplyMode::Continuous);
    assert_eq!(panel.preview_interval_ms, 50);
    assert!(panel.has_level);
    assert_eq!(panel.applied_percent, 65, "level × 100, rounded");
    assert!(!panel.has_target);
    assert_eq!(panel.write(), MonitorWrite::Idle);
    assert_eq!(panel.block(), DisplayBlock::None);
    assert_eq!(panel.tone(), Tone::Plain);
    assert!(panel.state_text.is_empty());
    assert_eq!(
        panel.a11y_label,
        t!(
            monitors::A11Y_BRIGHTNESS,
            display = "Built-in Retina Display"
        )
    );

    let monitor = row_of(&view, STUDIO);
    assert_eq!(monitor.title, "Studio Display");
    assert_eq!(
        monitor.detail,
        detail(&[
            t!(monitors::DETAIL_EXTERNAL),
            t!(monitors::DETAIL_DIAGONAL, inches = 27),
            t!(monitors::DETAIL_RESOLUTION, width = 2560, height = 1440),
            t!(monitors::DETAIL_REFRESH, hz = 60),
        ])
    );
    assert_eq!(monitor.method_text, t!(monitors::METHOD_DDC));
    assert_eq!(
        monitor.apply(),
        ApplyMode::OnRelease,
        "DDC applies on release"
    );
    assert_eq!(monitor.preview_interval_ms, 0);
    assert_eq!(monitor.applied_percent, 50);
    assert!(monitor.ddc_available && monitor.ddc_enabled);
    assert_eq!(ids(&monitor.actions), [DISCONNECT, REFRESH]);
    assert_eq!(ids(&panel.actions), [DISCONNECT], "Refresh is for DDC");

    // Software dimming previews while dragging too; one display reads in
    // the singular.
    let mut state = fixtures::desktop();
    let software = v1::MonitorPanel {
        method: MonitorMethod::Software as i32,
        ddc_enabled: false,
        ..studio()
    };
    set_status(&mut state, listed(vec![software]));
    let view = monitors(&state);
    assert_eq!(
        view.groups[0].summary,
        t!(monitors::GROUP_DISPLAY, count = 1)
    );
    let row = row_of(&view, STUDIO);
    assert_eq!(row.method_text, t!(monitors::METHOD_SOFTWARE));
    assert_eq!(row.apply(), ApplyMode::Continuous);
    assert_eq!(row.preview_interval_ms, 50);
}

#[test]
fn unnamed_display_gets_fallback_title() {
    let mut state = fixtures::desktop();
    let unnamed = |uuid: &str, built_in: bool| v1::MonitorPanel {
        uuid: uuid.into(),
        name: String::new(),
        built_in,
        method: MonitorMethod::Software as i32,
        points_w: 1920,
        points_h: 1080,
        ..Default::default()
    };
    let mut status = listed(vec![
        unnamed("A", true),
        unnamed("B", false),
        unnamed("C", false),
    ]);
    status.disconnected = vec![unnamed("D", false)];
    set_status(&mut state, status);
    let view = monitors(&state);
    let title = |uuid: &str| row_of(&view, uuid).title;
    assert_eq!(title("A"), t!(monitors::UNNAMED_BUILT_IN));
    assert_eq!(title("B"), t!(monitors::UNNAMED_EXTERNAL, number = 1));
    assert_eq!(title("C"), t!(monitors::UNNAMED_EXTERNAL, number = 2));
    assert_eq!(
        view.disconnected[0].title,
        t!(monitors::UNNAMED_EXTERNAL, number = 3)
    );
    for uuid in ["A", "B", "C"] {
        let row = row_of(&view, uuid);
        assert!(!row.detail.is_empty());
        assert!(row.a11y_label.contains(&row.title));
    }
    assert_eq!(
        row_of(&view, "B").detail,
        detail(&[
            t!(monitors::DETAIL_EXTERNAL),
            t!(monitors::DETAIL_RESOLUTION, width = 1920, height = 1080),
        ])
    );
}

#[test]
fn loading_until_listed_never_shows_empty_text() {
    let mut state = fixtures::desktop();
    // Rust says what is happening; "Ask before dimming" waits too.
    let loading = app::MonitorsView {
        supported: true,
        loading: true,
        loading_text: t!(monitors::LOADING),
        scope_label: t!(menu::SCOPE_THIS_MAC),
        ..Default::default()
    };
    assert_eq!(monitors(&state), loading);
    // musterd answered before its helper listed anything.
    set_status(
        &mut state,
        v1::MonitorsStatus {
            rev: 3,
            ..Default::default()
        },
    );
    assert_eq!(monitors(&state), loading);

    // Listed, and nothing can be changed: now it says so.
    set_status(&mut state, listed(Vec::new()));
    let view = monitors(&state);
    assert!(!view.loading);
    assert!(view.loading_text.is_empty());
    assert!(view.groups.is_empty());
    assert_eq!(view.empty_text, t!(monitors::EMPTY));
    let none = v1::MonitorPanel {
        method: MonitorMethod::None as i32,
        block: MonitorBlock::NoControl as i32,
        ..studio()
    };
    set_status(&mut state, listed(vec![none]));
    let view = monitors(&state);
    assert_eq!(view.empty_text, t!(monitors::EMPTY));
    assert_eq!(row_of(&view, STUDIO).method_text, t!(monitors::METHOD_NONE));
    set_status(&mut state, listed(vec![built_in()]));
    assert!(monitors(&state).empty_text.is_empty());
}

#[test]
fn write_states_and_blocks() {
    let mut state = displays();
    change(&mut state, BUILT_IN, |p| {
        p.write = MonitorWrite::Pending as i32;
        p.has_target = true;
        p.target = 0.3;
    });
    let row = row_of(&monitors(&state), BUILT_IN);
    assert!(row.has_target);
    assert_eq!(row.target_percent, 30);
    assert_eq!(row.applied_percent, 65);
    assert_eq!(row.tone(), Tone::Progress);
    assert!(row.state_text.is_empty());

    change(&mut state, STUDIO, |p| {
        p.write = MonitorWrite::Deferred as i32;
        p.has_target = true;
        p.target = 0.2;
    });
    let row = row_of(&monitors(&state), STUDIO);
    assert_eq!(row.write(), MonitorWrite::Deferred);
    assert_eq!(row.state_text, t!(monitors::WRITE_DEFERRED));
    assert_eq!(row.tone(), Tone::Progress);
    assert_eq!(row.target_percent, 20);

    for (block, shown, text) in [
        (
            MonitorBlock::Locked,
            DisplayBlock::Locked,
            t!(monitors::BLOCK_LOCKED),
        ),
        (
            MonitorBlock::Covered,
            DisplayBlock::Covered,
            t!(monitors::BLOCK_COVERED),
        ),
        (
            MonitorBlock::Asleep,
            DisplayBlock::Asleep,
            t!(monitors::BLOCK_ASLEEP),
        ),
        (
            MonitorBlock::NoControl,
            DisplayBlock::NoControl,
            t!(monitors::BLOCK_NO_CONTROL),
        ),
    ] {
        // A block outranks the write: nothing is written while it holds.
        change(&mut state, STUDIO, |p| {
            p.block = block as i32;
            p.write = MonitorWrite::Failed as i32;
        });
        let row = row_of(&monitors(&state), STUDIO);
        assert_eq!(row.block(), shown);
        assert_eq!(row.state_text, text);
        assert_eq!(row.tone(), Tone::Plain);
        assert!(!ids(&row.actions).contains(&RETRY), "{block:?}");
    }
}

#[test]
fn stale_ddc_row_reads_last_read_minutes() {
    let mut state = displays();
    let read = super::super::desk::now_ms() - 3 * 60_000 - 5_000;
    change(&mut state, STUDIO, |p| {
        p.write = MonitorWrite::Stale as i32;
        p.read_unix_ms = read;
    });
    let row = row_of(&monitors(&state), STUDIO);
    assert_eq!(
        row.method_text,
        t!(
            monitors::METHOD_STALE,
            method = t!(monitors::METHOD_DDC),
            minutes = 3
        )
    );
    assert_eq!(row.tone(), Tone::Plain);
    assert_eq!(ids(&row.actions), [DISCONNECT, REFRESH]);
    // Never read: the method alone.
    change(&mut state, STUDIO, |p| p.read_unix_ms = 0);
    assert_eq!(
        row_of(&monitors(&state), STUDIO).method_text,
        t!(monitors::METHOD_DDC)
    );
}

#[test]
fn flowbar_brightness_sync_notice() {
    let mut status = v1::MonitorsStatus::default();
    assert_eq!(notice(&status), None);
    status.flowbar_brightness_sync = true;
    assert_eq!(notice(&status), Some(t!(monitors::FLOWBAR_BRIGHTNESS_SYNC)));

    let mut state = displays();
    let mut status = listed(vec![built_in()]);
    status.flowbar_brightness_sync = true;
    status.rev = 9;
    set_status(&mut state, status);
    let view = monitors(&state);
    assert_eq!(view.notice, t!(monitors::FLOWBAR_BRIGHTNESS_SYNC));
    assert_eq!(view.notice_tone(), Tone::Attention);
}

/// A refused request shows until the next success, above Flowbar's notice;
/// a refused preview or list read does not.
#[test]
fn refused_request_sets_notice_until_next_success() {
    let mut state = displays();
    let refused = || Err(Error::Rpc("the display is busy".into()));
    msg_answer(&mut state, PREVIEW, BUILT_IN.into(), refused());
    msg_answer(&mut state, LIST, String::new(), refused());
    assert!(monitors(&state).notice.is_empty());

    msg_answer(&mut state, SET_LEVEL, BUILT_IN.into(), refused());
    let view = monitors(&state);
    assert_eq!(
        view.notice,
        t!(monitors::REQUEST_FAILED, error = "the display is busy")
    );
    assert_eq!(view.notice_tone(), Tone::Failed);

    let mut status = listed(vec![built_in(), studio()]);
    status.flowbar_brightness_sync = true;
    status.rev = 2;
    set_status(&mut state, status.clone());
    assert_eq!(monitors(&state).notice_tone(), Tone::Failed);
    msg_answer(&mut state, SET_DDC, STUDIO.into(), Ok(Box::new(status)));
    let view = monitors(&state);
    assert_eq!(view.notice, t!(monitors::FLOWBAR_BRIGHTNESS_SYNC));
    assert_eq!(view.notice_tone(), Tone::Attention);
}

/// A later monitors slice (ADR 0017) adds remote groups, Dim all and Restore; until then this Mac's
/// displays are all there is.
#[test]
fn no_dim_restore_or_remote_groups_before_s13() {
    let mut state = displays();
    let plain = monitors(&state);
    change(&mut state, STUDIO, |p| p.dimmed = true);
    assert_eq!(monitors(&state), plain, "a dim is not shown yet");
    assert!(plain.groups.iter().all(|g| g.this_mac));
    let mut every = plain
        .groups
        .iter()
        .flat_map(|g| &g.rows)
        .flat_map(|r| ids(&r.actions))
        .collect::<Vec<_>>();
    every.sort_unstable();
    every.dedup();
    assert_eq!(every, [DISCONNECT, REFRESH]);
}

// ------------------------------------------------------------- controls

#[tokio::test]
async fn preview_only_for_continuous_rows() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let mut state = displays();
    // DDC is written on release only: a preview is never sent.
    intent_monitors(&mut state, &ctx, set_level(&key(STUDIO), 30, false));
    assert!(state.monitors.sent.is_empty());
    intent_monitors(&mut state, &ctx, set_level(&key(BUILT_IN), 40, false));
    intent_monitors(&mut state, &ctx, set_level(&key(STUDIO), 150, true));
    intent_monitors(&mut state, &ctx, set_level("monitors.unknown", 10, true));
    assert_eq!(
        state.monitors.sent,
        [
            Op::SetLevel(v1::MonitorSetLevel {
                uuid: BUILT_IN.into(),
                level: 0.4,
                commit: false,
            }),
            Op::SetLevel(v1::MonitorSetLevel {
                uuid: STUDIO.into(),
                level: 1.0,
                commit: true,
            }),
        ]
    );
    // Only the commit is remembered for Try Again.
    assert_eq!(state.monitors.committed.get(STUDIO), Some(&1.0));
    assert_eq!(state.monitors.committed.get(BUILT_IN), None);
}

#[tokio::test]
async fn ddc_switch_sends_set_ddc() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let mut state = displays();
    let op = app::monitors_intent::Op::SetDdc(app::SetDdc {
        key: key(STUDIO),
        enabled: false,
    });
    intent_monitors(&mut state, &ctx, op);
    assert_eq!(
        state.monitors.sent,
        [Op::SetDdc(v1::MonitorDdc {
            uuid: STUDIO.into(),
            enabled: false,
        })]
    );
}

/// "Ask before dimming" shows musterd's stored setting once the displays
/// are listed and writes it back; it is not a Dim control (a later monitors slice, ADR 0017).
#[tokio::test]
async fn ask_before_dim_reads_and_writes_the_stored_setting() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let mut state = displays();
    let view = monitors(&state);
    assert!(!view.ask_before_dim);
    assert_eq!(view.ask_before_dim_label, t!(monitors::ASK_BEFORE_DIM));
    let mut status = listed(vec![built_in(), studio()]);
    status.ask_before_dim = true;
    status.rev = 2;
    set_status(&mut state, status.clone());
    assert!(monitors(&state).ask_before_dim);

    let ask = |on| app::monitors_intent::Op::SetAskBeforeDim(on);
    intent_monitors(&mut state, &ctx, ask(false));
    intent_monitors(&mut state, &ctx, ask(true));
    assert_eq!(
        state.monitors.sent,
        [Op::SetAskBeforeDim(false), Op::SetAskBeforeDim(true)]
    );
    // A refusal says so, like any other request.
    let refused = Err(Error::Rpc("the store is read-only".into()));
    msg_answer(&mut state, SET_ASK_BEFORE_DIM, String::new(), refused);
    assert_eq!(
        monitors(&state).notice,
        t!(monitors::REQUEST_FAILED, error = "the store is read-only")
    );
    msg_answer(
        &mut state,
        SET_ASK_BEFORE_DIM,
        String::new(),
        Ok(Box::new(status)),
    );
    assert!(monitors(&state).notice.is_empty());
}

/// The sharing switch is about other Macs; this Mac's displays are the
/// owner's whatever it says.
#[tokio::test]
async fn share_switch_never_gates_display_controls() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let mut state = displays();
    state.desk.status = Some(v1::DeskStatus {
        policy: Some(v1::DeskPolicy {
            enabled: false,
            ..Default::default()
        }),
        mode: v1::DeskMode::Paused as i32,
        ..Default::default()
    });
    intent_monitors(&mut state, &ctx, set_level(&key(BUILT_IN), 20, true));
    fixtures::act(&mut state, &ctx, &key(STUDIO), REFRESH);
    fixtures::act(&mut state, &ctx, &key(STUDIO), DISCONNECT);
    assert_eq!(state.monitors.sent.len(), 3);
}

#[tokio::test]
async fn failed_write_keeps_applied_percent_and_clears_target() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let mut state = displays();
    state.menu.panel_open = true;
    change(&mut state, BUILT_IN, |p| {
        p.write = MonitorWrite::Failed as i32;
        p.has_target = true;
        p.target = 0.8;
    });
    let row = row_of(&monitors(&state), BUILT_IN);
    assert_eq!(row.write(), MonitorWrite::Failed);
    assert!(
        !row.has_target,
        "the thumb returns to the level last verified"
    );
    assert_eq!(row.target_percent, 0);
    assert!(row.has_level);
    assert_eq!(row.applied_percent, 65);
    assert_eq!(row.tone(), Tone::Failed);
    assert_eq!(row.state_text, t!(monitors::WRITE_FAILED));
    assert_eq!(ids(&row.actions), [DISCONNECT, RETRY]);
    let retry = row.actions.iter().find(|a| a.id == RETRY).unwrap();
    assert_eq!(retry.label, t!(common::RETRY));
    assert_eq!(retry.role(), ActionRole::Primary);

    // Try Again on a row that has not failed is not sent.
    fixtures::act(&mut state, &ctx, &key(STUDIO), RETRY);
    assert!(state.monitors.sent.is_empty());
}

#[tokio::test]
async fn try_again_resends_last_committed_level() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let mut state = displays();
    state.menu.panel_open = true;
    intent_monitors(&mut state, &ctx, set_level(&key(BUILT_IN), 70, true));
    change(&mut state, BUILT_IN, |p| {
        p.write = MonitorWrite::Failed as i32
    });
    state.monitors.sent.clear();
    fixtures::act(&mut state, &ctx, &key(BUILT_IN), RETRY);
    assert_eq!(
        state.monitors.sent,
        [Op::SetLevel(v1::MonitorSetLevel {
            uuid: BUILT_IN.into(),
            level: 0.7,
            commit: true,
        })]
    );
}

#[tokio::test]
async fn try_again_without_level_refreshes() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let mut state = displays();
    state.menu.panel_open = true;
    change(&mut state, STUDIO, |p| {
        p.write = MonitorWrite::Failed as i32
    });
    fixtures::act(&mut state, &ctx, &key(STUDIO), RETRY);
    assert_eq!(state.monitors.sent, [Op::Refresh(STUDIO.into())]);
}

// ------------------------------------------------------------- disconnect

#[tokio::test]
async fn disconnect_reasons_and_confirm() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let mut state = displays();
    let row = row_of(&monitors(&state), STUDIO);
    let disconnect = &row.actions[0];
    assert_eq!(disconnect.id, DISCONNECT);
    assert_eq!(disconnect.label, t!(monitors::DISCONNECT));
    assert_eq!(disconnect.role(), ActionRole::Destructive);
    assert!(disconnect.enabled);
    assert_eq!(
        disconnect.confirm,
        Some(app::Confirm {
            title: t!(monitors::DISCONNECT_TITLE, display = "Studio Display"),
            message: t!(monitors::DISCONNECT_MESSAGE),
            confirm_label: t!(monitors::DISCONNECT_CONFIRM),
            cancel_label: t!(menu::CANCEL),
            offer_dont_ask: false,
        })
    );
    fixtures::act(&mut state, &ctx, &key(STUDIO), DISCONNECT);
    assert_eq!(state.monitors.sent, [Op::Disconnect(STUDIO.into())]);

    // The last active display: offered, disabled, with the reason, and
    // never sent.
    change(&mut state, BUILT_IN, |p| {
        p.disconnect = MonitorDisconnect::LastDisplay as i32;
    });
    let row = row_of(&monitors(&state), BUILT_IN);
    let disconnect = &row.actions[0];
    assert_eq!(disconnect.id, DISCONNECT);
    assert!(!disconnect.enabled);
    assert_eq!(disconnect.disabled_reason, t!(monitors::KEEP_ONE_DISPLAY));
    fixtures::act(&mut state, &ctx, &key(BUILT_IN), DISCONNECT);
    assert_eq!(state.monitors.sent.len(), 1);

    // This macOS cannot disconnect a display: no action at all.
    change(&mut state, BUILT_IN, |p| {
        p.disconnect = MonitorDisconnect::Unavailable as i32;
    });
    assert!(row_of(&monitors(&state), BUILT_IN).actions.is_empty());
}

#[tokio::test]
async fn disconnected_displays_offer_reconnect_and_forget() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let mut state = fixtures::desktop();
    let mut status = listed(vec![built_in()]);
    status.disconnected = vec![v1::MonitorPanel {
        uuid: STUDIO.into(),
        name: "Studio Display".into(),
        ..Default::default()
    }];
    set_status(&mut state, status);
    let view = monitors(&state);
    assert_eq!(view.groups[0].rows.len(), 1, "listed only as disconnected");
    let gone = &view.disconnected[0];
    assert_eq!(gone.key, format!("monitors.disconnected.{STUDIO}"));
    assert_eq!(gone.uuid, STUDIO);
    assert_eq!(gone.title, "Studio Display");
    assert_eq!(ids(&gone.actions), [RECONNECT, FORGET]);
    assert!(gone.actions.iter().all(|a| a.confirm.is_none()));
    let row_key = gone.key.clone();
    fixtures::act(&mut state, &ctx, &row_key, RECONNECT);
    fixtures::act(&mut state, &ctx, &row_key, FORGET);
    fixtures::act(&mut state, &ctx, "monitors.disconnected.unknown", FORGET);
    assert_eq!(
        state.monitors.sent,
        [Op::Connect(STUDIO.into()), Op::Forget(STUDIO.into())]
    );
}

// ------------------------------------------------------------- attention

#[tokio::test]
async fn reconnect_failure_row_with_retry_and_forget() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let mut state = fixtures::desktop();
    let still_gone = |rev: u64| {
        let mut status = listed(vec![built_in()]);
        status.rev = rev;
        status.disconnected = vec![v1::MonitorPanel {
            uuid: STUDIO.into(),
            name: "Studio Display".into(),
            ..Default::default()
        }];
        status
    };
    set_status(&mut state, still_gone(1));
    assert!(rows_now(&state).is_empty());

    // The reconnect answered after the next list, which still lists it.
    msg_answer(
        &mut state,
        CONNECT,
        STUDIO.into(),
        Ok(Box::new(still_gone(2))),
    );
    let rows = rows_now(&state);
    let row_key = format!("monitors.reconnect.{STUDIO}");
    assert_eq!(keys(&rows), [row_key.as_str()]);
    let row = &rows[0];
    assert_eq!(row.kind(), AttentionKind::AttentionReconnectFailed);
    assert_eq!(row.tone(), Tone::Failed);
    assert_eq!(
        row.title,
        t!(monitors::RECONNECT_FAILED, display = "Studio Display")
    );
    assert_eq!(row.scope_label, t!(menu::SCOPE_THIS_MAC));
    assert_eq!(ids(&row.actions), [RECONNECT, FORGET]);
    assert_eq!(row.actions[0].label, t!(common::RETRY));
    assert_eq!(fixtures::menu(&state).badge(), MenuBarBadge::Problem);

    // Try Again asks again; Forget forgets.
    fixtures::act(&mut state, &ctx, &row_key, RECONNECT);
    fixtures::act(&mut state, &ctx, &row_key, FORGET);
    assert_eq!(
        state.monitors.sent,
        [Op::Connect(STUDIO.into()), Op::Forget(STUDIO.into())]
    );

    // It came back: the row goes.
    let mut back = listed(vec![built_in(), studio()]);
    back.rev = 3;
    msg_answer(&mut state, CONNECT, STUDIO.into(), Ok(Box::new(back)));
    assert!(rows_now(&state).is_empty());

    // A reconnect that failed outright names the error.
    set_status(&mut state, still_gone(4));
    msg_answer(
        &mut state,
        CONNECT,
        STUDIO.into(),
        Err(Error::Rpc("the display did not answer".into())),
    );
    let rows = rows_now(&state);
    assert_eq!(rows[0].detail, "the display did not answer");
    assert!(!monitors(&state).notice.is_empty());

    // Forgotten: no longer listed, so the row goes too.
    let mut forgotten = listed(vec![built_in()]);
    forgotten.rev = 5;
    msg_answer(&mut state, FORGET, STUDIO.into(), Ok(Box::new(forgotten)));
    assert!(rows_now(&state).is_empty());
    assert!(monitors(&state).notice.is_empty());
}

#[tokio::test]
async fn display_failed_row_only_when_panel_closed() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let mut state = displays();
    let failed_key = format!("monitors.failed.{BUILT_IN}");

    // Seen on its row while the panel was open: no row of its own, even
    // after the panel closes.
    state.menu.panel_open = true;
    change(&mut state, BUILT_IN, |p| {
        p.write = MonitorWrite::Failed as i32
    });
    assert!(rows_now(&state).is_empty());
    state.menu.panel_open = false;
    change(&mut state, BUILT_IN, |p| p.level = 0.6);
    assert!(rows_now(&state).is_empty());

    // The next write verified; then one fails with the panel closed.
    change(&mut state, BUILT_IN, |p| {
        p.write = MonitorWrite::Idle as i32
    });
    change(&mut state, BUILT_IN, |p| {
        p.write = MonitorWrite::Failed as i32
    });
    let rows = rows_now(&state);
    assert_eq!(keys(&rows), [failed_key.as_str()]);
    let row = &rows[0];
    assert_eq!(row.kind(), AttentionKind::AttentionDisplayFailed);
    assert_eq!(row.tone(), Tone::Failed);
    assert_eq!(
        row.title,
        t!(
            monitors::DISPLAY_FAILED,
            display = "Built-in Retina Display"
        )
    );
    assert_eq!(ids(&row.actions), [RETRY, DISMISS]);
    let menu = fixtures::menu(&state);
    assert_eq!(menu.badge(), MenuBarBadge::Problem);
    assert_eq!(menu.attention[0].key, failed_key);
    // Opening the panel does not clear it.
    state.menu.panel_open = true;
    change(&mut state, BUILT_IN, |p| p.level = 0.61);
    assert_eq!(keys(&rows_now(&state)), [failed_key.as_str()]);
    fixtures::act(&mut state, &ctx, &failed_key, RETRY);
    assert_eq!(state.monitors.sent, [Op::Refresh(BUILT_IN.into())]);

    // Dismissed, it stays hidden while the failure lasts.
    fixtures::act(&mut state, &ctx, &failed_key, DISMISS);
    assert!(rows_now(&state).is_empty());
    change(&mut state, BUILT_IN, |p| p.level = 0.62);
    assert!(rows_now(&state).is_empty());

    // The next verified write ends it; a later failure shows again.
    state.menu.panel_open = false;
    change(&mut state, BUILT_IN, |p| {
        p.write = MonitorWrite::Idle as i32
    });
    assert!(state.menu.dismissed.get(&failed_key).is_none());
    change(&mut state, BUILT_IN, |p| {
        p.write = MonitorWrite::Failed as i32
    });
    assert_eq!(keys(&rows_now(&state)), [failed_key.as_str()]);
}

#[tokio::test]
async fn software_fallback_text_and_attention_row() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let mut state = displays();
    change(&mut state, STUDIO, |p| {
        p.method = MonitorMethod::Software as i32
    });
    let row = row_of(&monitors(&state), STUDIO);
    assert_eq!(row.method_text, t!(monitors::METHOD_SOFTWARE_FALLBACK));
    assert_eq!(row.apply(), ApplyMode::Continuous);
    assert_eq!(ids(&row.actions), [DISCONNECT], "Refresh is for DDC rows");

    let failed_key = format!("monitors.failed.{STUDIO}");
    let rows = rows_now(&state);
    assert_eq!(keys(&rows), [failed_key.as_str()]);
    let notice = &rows[0];
    assert_eq!(notice.kind(), AttentionKind::AttentionDisplayFailed);
    assert_eq!(notice.tone(), Tone::Attention);
    assert_eq!(
        notice.title,
        t!(monitors::SOFTWARE_FALLBACK, display = "Studio Display")
    );
    assert_eq!(ids(&notice.actions), [OPEN_MUSTER_SETTINGS, DISMISS]);
    assert_eq!(
        notice.actions[0].presentation(),
        Presentation::RaiseMainWindow
    );
    assert_eq!(fixtures::menu(&state).badge(), MenuBarBadge::None);

    // Dismissed; a write that then fails with the panel closed still shows.
    fixtures::act(&mut state, &ctx, &failed_key, DISMISS);
    assert!(rows_now(&state).is_empty());
    std::thread::sleep(Duration::from_millis(2));
    change(&mut state, STUDIO, |p| {
        p.write = MonitorWrite::Failed as i32
    });
    let rows = rows_now(&state);
    assert_eq!(rows[0].key, failed_key);
    assert_eq!(rows[0].tone(), Tone::Failed);

    // DDC/CI turned off for the display: plain software dimming, no row.
    change(&mut state, STUDIO, |p| {
        p.ddc_enabled = false;
        p.write = MonitorWrite::Idle as i32;
    });
    assert!(rows_now(&state).is_empty());
    assert_eq!(
        row_of(&monitors(&state), STUDIO).method_text,
        t!(monitors::METHOD_SOFTWARE)
    );
}

/// musterd outlives Muster.app: a dismissed DISPLAY_FAILED row stays hidden
/// after a relaunch while its condition lasts, and shows again once the
/// condition ended and came back.
#[tokio::test]
async fn dismissed_display_rows_stay_dismissed_across_relaunch() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = context(dir.path()).await;
    let built_in_key = format!("monitors.failed.{BUILT_IN}");
    let studio_key = format!("monitors.failed.{STUDIO}");
    // The built-in panel's write failed while the panel was closed; the
    // Studio Display stopped answering DDC/CI and is dimmed in software.
    let mut ongoing = listed(vec![built_in(), studio()]);
    ongoing.panels[0].write = MonitorWrite::Failed as i32;
    ongoing.panels[1].method = MonitorMethod::Software as i32;

    let mut state = fixtures::desktop();
    state.menu.dismissed = crate::update::menu_bar::Seen::load_dismissed(dir.path());
    set_status(&mut state, ongoing.clone());
    assert_eq!(
        keys(&rows_now(&state)),
        [built_in_key.as_str(), studio_key.as_str()]
    );
    fixtures::act(&mut state, &ctx, &built_in_key, DISMISS);
    fixtures::act(&mut state, &ctx, &studio_key, DISMISS);
    assert!(rows_now(&state).is_empty());

    // Another launch, later, hears the same conditions first.
    std::thread::sleep(Duration::from_millis(2));
    let mut relaunched = fixtures::desktop();
    relaunched.menu.dismissed = crate::update::menu_bar::Seen::load_dismissed(dir.path());
    set_status(&mut relaunched, ongoing);
    assert!(rows_now(&relaunched).is_empty());
    assert_eq!(fixtures::menu(&relaunched).badge(), MenuBarBadge::None);
    change(&mut relaunched, STUDIO, |p| p.level = 0.4);
    assert!(rows_now(&relaunched).is_empty());

    // Both end, which drops the dismissals, and come back: the rows show.
    change(&mut relaunched, BUILT_IN, |p| {
        p.write = MonitorWrite::Idle as i32
    });
    change(&mut relaunched, STUDIO, |p| {
        p.method = MonitorMethod::Ddc as i32
    });
    let stored = crate::update::menu_bar::Seen::load_dismissed(dir.path());
    assert!(stored.get(&built_in_key).is_none());
    assert!(stored.get(&studio_key).is_none());
    change(&mut relaunched, BUILT_IN, |p| {
        p.write = MonitorWrite::Failed as i32
    });
    change(&mut relaunched, STUDIO, |p| {
        p.method = MonitorMethod::Software as i32
    });
    assert_eq!(
        keys(&rows_now(&relaunched)),
        [built_in_key.as_str(), studio_key.as_str()]
    );
    assert_eq!(fixtures::menu(&relaunched).badge(), MenuBarBadge::Problem);
}

/// Both rows are FAILED; RECONNECT_FAILED comes first, and the service card
/// alone shows while musterd does not answer.
#[test]
fn display_rows_rank_and_yield_to_the_service_card() {
    let mut state = displays();
    let mut status = listed(vec![built_in(), studio()]);
    status.rev = 2;
    status.panels[0].write = MonitorWrite::Failed as i32;
    status.disconnected = vec![v1::MonitorPanel {
        uuid: "GONE".into(),
        ..Default::default()
    }];
    set_status(&mut state, status);
    state
        .monitors
        .reconnect_failed
        .insert("GONE".into(), (1, String::new()));
    let menu = fixtures::menu(&state);
    assert_eq!(
        menu.attention
            .iter()
            .map(|r| r.key.as_str())
            .collect::<Vec<_>>(),
        [
            "monitors.reconnect.GONE",
            &format!("monitors.failed.{BUILT_IN}")
        ]
    );
    state.menu.service_error = Some("musterd is not running".into());
    let menu = fixtures::menu(&state);
    assert_eq!(menu.service(), ServiceState::ServiceUnreachable);
    assert_eq!(menu.attention.len(), 1);
    assert_eq!(menu.attention[0].kind(), AttentionKind::AttentionService);
}
