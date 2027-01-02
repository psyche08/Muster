use super::super::tests::{phone, remote_terminal};
use super::*;
use crate::render::view_model;

fn line(text: impl Into<String>) -> v1::TerminalLine {
    v1::TerminalLine {
        text: text.into(),
        ..Default::default()
    }
}

fn send(state: &mut State, ctx: &Ctx, cmd: Action, query: &str) {
    action(
        state,
        ctx,
        app::TerminalHistoryAction {
            action: cmd as i32,
            token: token(state),
            query: query.into(),
        },
    );
}

fn attach(state: &mut State) {
    let mut term = remote_terminal();
    super::super::terminals::apply_frame(
        &mut term,
        v1::TerminalFrame {
            full: true,
            ..Default::default()
        },
    );
    state.terminal = Some(term);
}

fn review(state: &State) -> View {
    view_model(state).terminal.unwrap().history.unwrap()
}

#[test]
fn newest_bounded_plain_lines_and_original_numbers() {
    let mut snapshot = Snapshot::new(
        (0..=ROWS).map(|i| line(format!("行{i}"))).collect(),
        String::new(),
    );
    let last = snapshot.view();
    assert!(last.limited && last.can_previous && !last.can_next);
    assert_eq!(last.total, ROWS as u32);
    assert_eq!(last.rows.last().unwrap().text, "行2000");
    snapshot.search("行1".into());
    let first = snapshot.view();
    assert_eq!(first.rows.len(), PAGE);
    assert_eq!(first.rows[0].text, "行1");
    assert_eq!(first.rows[1].number, 10);
    assert!(first.can_next && !first.can_previous);

    let wide = line(format!("{}界", "x".repeat(PAGE_BYTES - 1)));
    let snapshot = Snapshot::new(vec![wide; 40], String::new());
    let page = snapshot.view();
    assert!(page.limited);
    assert_eq!(page.total, 32);
    assert_eq!(page.rows.len(), 1);
    assert_eq!(page.rows[0].text.len(), PAGE_BYTES - 1);
    let text = Snapshot::new(vec![line("\x1b[0m\t中\0\r\n")], String::new());
    assert_eq!(text.view().rows[0].text, "[0m\t中");
}

#[tokio::test]
async fn remote_pages_search_refresh_and_late_result() {
    let (_dir, ctx, mut state) = phone().await;
    state.screen = Screen::Terminal;
    state.terminal = Some(remote_terminal());
    assert_eq!(token(&state), 0);
    attach(&mut state);
    let old = token(&state);
    send(&mut state, &ctx, Action::Open, "");
    let id = token(&state);
    assert_ne!(id, old);
    assert!(review(&state).loading);
    finish(
        &mut state,
        id,
        Ok((0..140).map(|i| line(format!("Build {i}"))).collect()),
    );
    assert_eq!(review(&state).offset, 128);
    for (cmd, offset) in [
        (Action::First, 0),
        (Action::Previous, 0),
        (Action::Next, 64),
        (Action::Last, 128),
        (Action::Next, 128),
    ] {
        send(&mut state, &ctx, cmd, "");
        assert_eq!(review(&state).offset, offset);
    }
    send(&mut state, &ctx, Action::Search, "missing");
    assert_eq!(review(&state).matches, 0);
    send(&mut state, &ctx, Action::Search, "build 13");
    assert_eq!(review(&state).matches, 11);
    send(&mut state, &ctx, Action::Search, &"x".repeat(1025));
    assert_eq!(review(&state).query, "build 13");
    assert!(state.toasts.last().unwrap().error);
    send(&mut state, &ctx, Action::Refresh, "");
    let refresh = token(&state);
    finish(&mut state, id, Ok(vec![line("old")]));
    assert!(review(&state).loading);
    finish(
        &mut state,
        refresh,
        Err(Error::Unavailable("offline".into())),
    );
    assert!(!review(&state).error.is_empty());
    send(&mut state, &ctx, Action::Refresh, "");
    let retry = token(&state);
    finish(
        &mut state,
        retry,
        Ok(vec![line("Build 131"), line("other")]),
    );
    assert_eq!(review(&state).matches, 1);
    assert_eq!(review(&state).rows[0].text, "Build 131");

    send(&mut state, &ctx, Action::Refresh, "");
    let prior = token(&state);
    attach(&mut state);
    send(&mut state, &ctx, Action::Open, "");
    finish(&mut state, prior, Ok(vec![line("stale")]));
    action(
        &mut state,
        &ctx,
        app::TerminalHistoryAction {
            token: prior,
            action: Action::Close as i32,
            ..Default::default()
        },
    );
    assert!(review(&state).loading);
}

#[tokio::test]
async fn hidden_busy_ended_or_closed_drops_reader_and_cancels_requests() {
    let (_dir, ctx, mut state) = phone().await;
    state.screen = Screen::Chat;
    state.session_terminal.active = true;
    attach(&mut state);
    for i in 0..5 {
        send(&mut state, &ctx, Action::Open, "");
        let id = token(&state);
        assert!(review(&state).loading);
        match i {
            0 => send(&mut state, &ctx, Action::Close, ""),
            1 => state.screen = Screen::Agents,
            2 => state.foreground = false,
            3 => state.session_terminal.busy = true,
            _ => state.terminal.as_mut().unwrap().ended = true,
        }
        release_hidden(&mut state);
        state.screen = Screen::Chat;
        state.foreground = true;
        state.session_terminal.busy = false;
        state.terminal.as_mut().unwrap().ended = false;
        finish(&mut state, id, Ok(vec![line("hidden")]));
        assert_ne!(id, token(&state));
        assert!(!state.terminal.as_ref().unwrap().history.open());
    }
}

#[tokio::test]
async fn ssh_scrollback_is_read_only_while_live_grid_keeps_advancing() {
    let (_dir, ctx, mut state) = phone().await;
    state.screen = Screen::Terminal;
    let (input, mut sent) = tokio::sync::mpsc::unbounded_channel();
    let mut grid = Box::new(muster_terminal::grid::Grid::new(80, 2));
    grid.feed(b"older\r\nmiddle\r\nnow");
    let mut term = remote_terminal();
    let frame = grid.full_frame("s");
    term.kind = TerminalKind::Ssh {
        grid,
        input,
        _reader: None,
    };
    term.source = "ssh".into();
    super::super::terminals::apply_frame(&mut term, frame);
    state.terminal = Some(term);
    send(&mut state, &ctx, Action::Open, "");
    let page = view_model(&state).terminal.unwrap();
    assert!(page.lines.is_empty() && page.cursor_hidden && !page.can_paste && !page.resizable);
    assert_eq!(page.history.unwrap().rows[0].text, "older");
    terminal_input(&mut state, &ctx, b"x".to_vec());
    super::super::terminals::intent_terminal_resize(
        &mut state,
        &ctx,
        app::TerminalResize { cols: 90, rows: 3 },
    );
    assert!(sent.try_recv().is_err());
    let term = state.terminal.as_mut().unwrap();
    assert_eq!(term.rows, 2);
    let TerminalKind::Ssh { grid, .. } = &mut term.kind else {
        unreachable!()
    };
    grid.feed(b"\r\nnew");
    let frame = grid.full_frame("s");
    super::super::terminals::apply_frame(term, frame);
    assert_eq!(review(&state).rows.last().unwrap().text, "now");
    send(&mut state, &ctx, Action::Close, "");
    let live = view_model(&state).terminal.unwrap();
    assert!(live.history.is_none() && live.can_paste);
    assert_eq!(live.lines.last().unwrap().text, "new");
    terminal_input(&mut state, &ctx, b"x".to_vec());
    assert!(sent.try_recv().is_ok());
}
