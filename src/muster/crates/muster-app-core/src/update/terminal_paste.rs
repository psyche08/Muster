//! Clipboard review is scoped to one foreground attachment. The shell never
//! reads the clipboard again when confirming and cannot change the payload.
use super::*;
use crate::state::next_content_revision;
use app::terminal_paste_action::{Decision, Edit};
use muster_terminal::{MAX_PASTE, paste_bytes};

fn too_large(state: &mut State, len: usize) -> bool {
    if len <= MAX_PASTE {
        return false;
    }
    state.toast(
        t!(
            terminals::PASTE_TOO_LARGE,
            size_kb = len.div_ceil(1024),
            limit_kb = MAX_PASTE / 1024
        ),
        true,
    );
    true
}

fn bracketed(t: &Terminal) -> bool {
    t.input_modes().is_some_and(|m| m.bracketed_paste)
}

pub(super) fn send(state: &mut State, ctx: &Ctx, text: &str) {
    if text.is_empty() || too_large(state, text.len()) {
        return;
    }
    let Some(t) = state.terminal.as_ref().filter(|t| t.accepts_input()) else {
        return;
    };
    let bytes = paste_bytes(text, bracketed(t));
    // Allow for the delimiters. A single oversized paste must not stop an
    // otherwise healthy remote queue, nor be split across acknowledgements.
    if matches!(t.kind, TerminalKind::Remote { .. }) && too_large(state, bytes.len()) {
        return;
    }
    terminals::terminal_input(state, ctx, bytes);
}

/// An input method can finish asynchronously, after the original attachment
/// has gone away. A commit is typed text, not a bracketed clipboard paste.
pub(super) fn commit(state: &mut State, ctx: &Ctx, input: app::TerminalCommit) {
    let app::TerminalCommit { token, text } = input;
    if token == 0
        || token != terminal_history::token(state)
        || !state.terminal.as_ref().is_some_and(Terminal::accepts_input)
        || text.is_empty()
        || too_large(state, text.len())
    {
        return;
    }
    if text.contains(['\n', '\r', '\t']) {
        action(
            state,
            ctx,
            app::TerminalPasteAction {
                token,
                edit: Some(Edit::Prepare(text)),
            },
        );
    } else if !text.chars().any(char::is_control) {
        terminals::terminal_input(state, ctx, text.into_bytes());
    }
}

pub(super) fn action(state: &mut State, ctx: &Ctx, a: app::TerminalPasteAction) {
    let live = terminal_history::token(state);
    if live == 0 || a.token == 0 {
        return;
    }
    match a.edit {
        Some(Edit::Prepare(text)) if a.token == live => {
            if too_large(state, text.len()) {
                return;
            }
            let Some(t) = state.terminal.as_mut().filter(|t| t.accepts_input()) else {
                return;
            };
            // The encoder keeps UTF-8 and maps every line ending to CR.
            let plain = String::from_utf8(paste_bytes(&text, false)).expect("filtered UTF-8");
            let returns = plain.matches('\r').count() as u32;
            let tabs = plain.matches('\t').count() as u32;
            if returns == 0 && tabs == 0 {
                send(state, ctx, &plain);
                return;
            }
            t.paste_review = Some(app::TerminalPasteReview {
                token: next_content_revision(),
                returns,
                tabs,
                trailing_return: plain.ends_with('\r'),
                text: plain.replace('\r', "\n"),
                bracketed_paste: bracketed(t),
                mode_changed: false,
            });
        }
        Some(Edit::Decide(value)) => {
            let Some(t) = state.terminal.as_mut() else {
                return;
            };
            let Some(review) = t.paste_review.as_ref().filter(|r| r.token == a.token) else {
                return;
            };
            if review.bracketed_paste != bracketed(t) {
                return;
            }
            let Some(review) = t.paste_review.take() else {
                return;
            };
            let text = match Decision::try_from(value) {
                Ok(Decision::Paste) => &review.text,
                Ok(Decision::OmitTrailingReturns) if review.trailing_return => {
                    review.text.trim_end_matches('\n')
                }
                _ => return,
            };
            send(state, ctx, text);
        }
        _ => {}
    }
}

pub(crate) fn release_stale(state: &mut State) {
    let visible = terminal_history::token(state) != 0;
    let Some(t) = state.terminal.as_mut().filter(|t| t.paste_review.is_some()) else {
        return;
    };
    if !visible
        || t.history.open()
        || matches!(&t.kind, TerminalKind::Remote { input, .. } if input.stopped)
    {
        t.paste_review = None;
        return;
    }
    // A shell may have exited an editor while the user was reading. Require
    // a fresh decision instead of applying an old click to an unbracketed paste.
    let current = bracketed(t);
    if let Some(review) = &mut t.paste_review
        && current != review.bracketed_paste
    {
        review.token = next_content_revision();
        review.bracketed_paste = current;
        review.mode_changed = true;
    }
}

#[cfg(test)]
mod tests;
