use super::super::tests::{phone, remote_terminal};
use super::*;
use crate::render::view_model;

fn attach(state: &mut State) {
    state.screen = Screen::Terminal;
    let mut t = remote_terminal();
    t.source = "pty".into();
    // Keep the queue pending to check exact bytes without starting I/O.
    let TerminalKind::Remote { input, .. } = &mut t.kind else {
        unreachable!()
    };
    input.in_flight = Some("busy".into());
    terminals::apply_frame(
        &mut t,
        v1::TerminalFrame {
            full: true,
            ..Default::default()
        },
    );
    state.terminal = Some(t);
}
fn pending(state: &State) -> &[u8] {
    let TerminalKind::Remote { input, .. } = &state.terminal.as_ref().unwrap().kind else {
        unreachable!()
    };
    assert!(!input.stopped);
    &input.pending
}
fn edit(state: &mut State, ctx: &Ctx, token: u64, edit: Edit) {
    action(
        state,
        ctx,
        app::TerminalPasteAction {
            token,
            edit: Some(edit),
        },
    );
}
fn prepare(state: &mut State, ctx: &Ctx, text: &str) {
    let live = terminal_history::token(state);
    edit(state, ctx, live, Edit::Prepare(text.into()));
}
fn decide(state: &mut State, ctx: &Ctx, token: u64, d: Decision) {
    edit(state, ctx, token, Edit::Decide(d as i32));
}
fn enable() -> v1::TerminalFrame {
    v1::TerminalFrame {
        input_modes: Some(v1::TerminalInputModes {
            application_cursor_keys: true,
            bracketed_paste: true,
            ..Default::default()
        }),
        ..Default::default()
    }
}
fn review(state: &State) -> app::TerminalPasteReview {
    let t = view_model(state).terminal.unwrap();
    assert!(!t.can_paste && !t.resizable && t.lines.is_empty());
    t.paste_review.unwrap()
}

#[tokio::test]
async fn native_commits_are_typed_once_on_the_same_attachment_and_review_returns() {
    let (_dir, ctx, mut state) = phone().await;
    attach(&mut state);
    let write = |s: &mut State, token, text: &str| {
        commit(
            s,
            &ctx,
            app::TerminalCommit {
                token,
                text: text.into(),
            },
        )
    };
    let stale = terminal_history::token(&state);
    attach(&mut state);
    let live = terminal_history::token(&state);
    assert_ne!(live, stale);
    terminals::apply_frame(state.terminal.as_mut().unwrap(), enable());
    write(&mut state, stale, "old");
    write(&mut state, 0, "missing");
    write(&mut state, live, "\x1b[A");
    write(&mut state, live, &"x".repeat(MAX_PASTE + 1));
    state.foreground = false;
    write(&mut state, live, "hidden");
    state.foreground = true;
    assert!(pending(&state).is_empty());
    write(&mut state, live, "输入🙂e\u{301}");
    write(&mut state, live, "a\tb\r\n");
    write(&mut state, live, "blocked");
    let snapshot = review(&state);
    assert_eq!((snapshot.tabs, snapshot.returns), (1, 1));
    assert_eq!(pending(&state), "输入🙂e\u{301}".as_bytes());
    decide(
        &mut state,
        &ctx,
        snapshot.token,
        Decision::OmitTrailingReturns,
    );
    assert_eq!(
        pending(&state),
        "输入🙂e\u{301}\x1b[200~a\tb\x1b[201~".as_bytes()
    );
}

#[tokio::test]
async fn mode_deltas_and_replaced_subscriptions_cannot_reinterpret_pending_input() {
    let (_dir, ctx, mut state) = phone().await;
    attach(&mut state);
    let up = |s: &mut State| {
        terminals::intent_terminal_key(s, &ctx, app::TerminalKey { key: "up".into() })
    };
    up(&mut state);
    terminals::apply_frame(state.terminal.as_mut().unwrap(), enable());
    up(&mut state);
    prepare(&mut state, &ctx, "中\u{1b}\0");
    let old = CancellationToken::new();
    old.cancel();
    msg(
        &mut state,
        &ctx,
        Msg::TerminalFrame {
            attach: old,
            device: "mac".into(),
            session: "s".into(),
            frame: Default::default(),
        },
    );
    up(&mut state);
    terminals::apply_frame(state.terminal.as_mut().unwrap(), Default::default());
    up(&mut state);
    assert_eq!(
        pending(&state),
        "\x1b[A\x1bOA\x1b[200~中\x1b[201~\x1bOA\x1b[A".as_bytes()
    );
    ctx.backend.shutdown().await;
}

#[tokio::test]
async fn review_binds_sanitized_text_to_the_live_mode_and_one_decision() {
    let (_dir, ctx, mut state) = phone().await;
    attach(&mut state);
    prepare(&mut state, &ctx, "first\r\nsecond\t中\0\x1b[201~\r\n\n");
    let first = review(&state);
    assert_eq!(first.text, "first\nsecond\t中[201~\n\n");
    assert_eq!((first.returns, first.tabs), (3, 1));
    assert!(first.trailing_return && !first.bracketed_paste);
    terminals::terminal_input(&mut state, &ctx, b"blocked".to_vec());
    prepare(&mut state, &ctx, "replacement");
    terminals::apply_frame(state.terminal.as_mut().unwrap(), enable());
    release_stale(&mut state);
    let next = review(&state);
    assert!(next.mode_changed && next.bracketed_paste);
    assert_ne!(first.token, next.token);
    decide(&mut state, &ctx, first.token, Decision::Paste);
    assert!(pending(&state).is_empty());
    decide(&mut state, &ctx, next.token, Decision::OmitTrailingReturns);
    decide(&mut state, &ctx, next.token, Decision::Paste);
    assert_eq!(
        pending(&state),
        "\x1b[200~first\rsecond\t中[201~\x1b[201~".as_bytes()
    );
    ctx.backend.shutdown().await;
}

#[tokio::test]
async fn paste_cancellation_background_and_reattach_discard_clipboard_data() {
    let (_dir, ctx, mut state) = phone().await;
    attach(&mut state);
    prepare(&mut state, &ctx, "\t");
    let cancel = review(&state).token;
    decide(&mut state, &ctx, cancel, Decision::Cancel);
    assert!(state.terminal.as_ref().unwrap().paste_review.is_none());
    prepare(&mut state, &ctx, "one\n");
    let old = review(&state).token;
    state.foreground = false;
    release_stale(&mut state);
    state.foreground = true;
    decide(&mut state, &ctx, old, Decision::Paste);
    assert!(pending(&state).is_empty());
    let live = terminal_history::token(&state);
    prepare(&mut state, &ctx, "two\n");
    let stale = review(&state).token;
    attach(&mut state);
    edit(&mut state, &ctx, live, Edit::Prepare("old".into()));
    prepare(&mut state, &ctx, "new\r");
    decide(&mut state, &ctx, stale, Decision::Paste);
    let new = review(&state).token;
    decide(&mut state, &ctx, new, Decision::Paste);
    assert_eq!(pending(&state), b"new\r");
    ctx.backend.shutdown().await;
}

#[tokio::test]
async fn paste_size_includes_remote_brackets_without_stopping_input() {
    let (_dir, ctx, mut state) = phone().await;
    attach(&mut state);
    terminals::apply_frame(state.terminal.as_mut().unwrap(), enable());
    prepare(&mut state, &ctx, &"x".repeat(MAX_PASTE + 1));
    prepare(&mut state, &ctx, &"x".repeat(MAX_PASTE));
    assert!(pending(&state).is_empty());
    prepare(&mut state, &ctx, &"x".repeat(MAX_PASTE - 12));
    assert_eq!(pending(&state).len(), MAX_PASTE);
    ctx.backend.shutdown().await;
}
