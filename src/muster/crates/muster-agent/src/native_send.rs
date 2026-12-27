//! Bounded readiness after a single draft write. This never authorizes a
//! submission; the adapter must still check its live guard and exact surface.
use std::{borrow::Cow, time::Duration};

/// Apply the byte limit to the original input. Only plain prompts may fold
/// pasted Windows line endings. A structured reply must match its plan.
pub fn composer_text(text: &str, structured_reply: bool) -> Result<Cow<'_, str>, crate::Error> {
    if text.is_empty() {
        return Err(crate::Error::Invalid(crate::display!(
            agent_errors::EMPTY_MESSAGE
        )));
    }
    if text.len() > 64 * 1024 {
        return Err(crate::Error::Invalid(crate::display!(
            agent_errors::NATIVE_COMPOSER_TOO_LONG
        )));
    }
    let text = if !structured_reply && text.contains("\r\n") {
        Cow::Owned(text.replace("\r\n", "\n"))
    } else {
        Cow::Borrowed(text)
    };
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return Err(crate::Error::Invalid(crate::display!(
            agent_errors::NATIVE_COMPOSER_CONTROL
        )));
    }
    Ok(text)
}

/// The selected composer's controls from one complete, session-bound scan.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ComposerButton {
    Submit,
    Stop,
    Other,
}

impl ComposerButton {
    /// A submit reported disabled cannot act. Codex keeps a disabled Send
    /// beside a working composer's Steer, and may keep it beside Stop; it
    /// must not hide the one live control. An unknown state stays ambiguous.
    pub fn from_scoped(submits: &[Option<bool>], stops: &[Option<bool>]) -> Self {
        let mut live = submits.iter().filter(|state| **state != Some(false));
        match (live.next(), live.next(), stops) {
            (Some(Some(true)), None, []) => Self::Submit,
            (None, None, [Some(true)]) => Self::Stop,
            _ => Self::Other,
        }
    }
}

/// Evidence for the one working prompt whose exact draft was verified before
/// pressing Submit. The adapter binds both observations to its input generation
/// and session view. A Stop left over from before the press is insufficient.
pub struct WorkingQueuePress {
    profile: &'static crate::profile::App,
}

impl WorkingQueuePress {
    pub fn observed(
        profile: &'static crate::profile::App,
        before_draft: ComposerButton,
        before_press: ComposerButton,
    ) -> Option<Self> {
        (matches!(profile.provider(), "codex" | "claude")
            && before_draft == ComposerButton::Stop
            && before_press == ComposerButton::Submit)
            .then_some(Self { profile })
    }

    pub fn accepted(&self, button: ComposerButton, draft: Option<&str>) -> bool {
        button == ComposerButton::Stop && draft.is_some_and(|v| self.profile.is_empty(v))
    }
}

/// Tab extraction must never replace an existing draft. A missing AX value is
/// unknown, not empty; Claude may expose a newline and Codex its placeholder.
/// A usable (or unreadable) submit control prevents treating literal placeholder
/// text that the user typed as an empty composer.
pub fn completion_baseline<'a>(
    value: Option<&'a str>,
    placeholders: &[&str],
    may_submit: bool,
) -> Result<&'a str, crate::Error> {
    match value {
        Some(value)
            if !may_submit && (value.trim().is_empty() || placeholders.contains(&value.trim())) =>
        {
            Ok(value)
        }
        Some(_) => Err(crate::Error::Conflict(crate::display!(
            agent_errors::NATIVE_COMPOSER_CONTAINS_DRAFT_PRESERVED
        ))),
        None => Err(crate::Error::Unavailable(crate::display!(
            agent_errors::CANNOT_READ_NATIVE_DRAFT
        ))),
    }
}

#[cfg(test)]
mod completion_tests {
    use super::*;
    #[test]
    fn completion_preserves_existing_and_unreadable_drafts() {
        assert_eq!(completion_baseline(Some("\n"), &[], false).unwrap(), "\n");
        assert_eq!(completion_baseline(Some(""), &[], false).unwrap(), "");
        assert!(completion_baseline(Some("existing draft"), &[], false).is_err());
        assert!(completion_baseline(Some(" \n existing draft \n"), &[], false).is_err());
        assert!(completion_baseline(None, &[], false).is_err());
        let placeholders = ["Work with Codex"];
        assert_eq!(
            completion_baseline(Some("Work with Codex\n"), &placeholders, false).unwrap(),
            "Work with Codex\n"
        );
        assert!(completion_baseline(Some("Work with Codex"), &placeholders, true).is_err());
        assert!(completion_baseline(Some("another suggestion"), &placeholders, false).is_err());
    }
}

/// What a conversation's visible controls say about its turn, when the
/// app's own runtime status is not available. A draft in the composer hides
/// Stop in both Claude and Codex (Claude shows Send, Codex Queue), and
/// Claude's Send looks the same idle or busy: a draft without Stop says
/// nothing, rather than idle.
pub fn observed_state(
    waiting_approval: bool,
    stop: bool,
    draft: bool,
) -> crate::model::SessionState {
    use crate::model::SessionState;
    if waiting_approval {
        SessionState::WaitingApproval
    } else if stop {
        SessionState::Running
    } else if draft {
        SessionState::Unknown
    } else {
        SessionState::Idle
    }
}

/// A bounded AX tree projection; parents must precede their children.
pub struct ControlNode {
    pub parent: Option<usize>,
    pub composer: bool,
    pub submit: bool,
    pub queued_delete: bool,
}

/// Keep submit controls inside the unique composer's branch. A queued-message
/// row has its own delete action and must not be mistaken for the composer.
pub fn composer_submits(nodes: &[ControlNode]) -> Vec<usize> {
    if nodes
        .iter()
        .enumerate()
        .any(|(i, n)| n.parent.is_some_and(|p| p >= i))
    {
        return Vec::new();
    }
    let composers: Vec<_> = nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.composer)
        .map(|(i, _)| i)
        .collect();
    if composers.len() != 1 {
        return Vec::new();
    }
    composer_submits_for(nodes, composers[0])
}

/// A selected editor may coexist with auxiliary editors. A submit must reach
/// the selected editor before reaching any branch holding another editor.
pub fn composer_submits_for(nodes: &[ControlNode], selected: usize) -> Vec<usize> {
    if !nodes.get(selected).is_some_and(|n| n.composer)
        || nodes
            .iter()
            .enumerate()
            .any(|(i, n)| n.parent.is_some_and(|p| p >= i))
    {
        return Vec::new();
    }
    let mut has_composer: Vec<_> = (0..nodes.len()).map(|i| i == selected).collect();
    let mut has_other: Vec<_> = nodes
        .iter()
        .enumerate()
        .map(|(i, n)| n.composer && i != selected)
        .collect();
    let mut has_delete: Vec<_> = nodes.iter().map(|n| n.queued_delete).collect();
    for i in (0..nodes.len()).rev() {
        if let Some(p) = nodes[i].parent {
            has_composer[p] |= has_composer[i];
            has_other[p] |= has_other[i];
            has_delete[p] |= has_delete[i];
        }
    }
    nodes
        .iter()
        .enumerate()
        .filter_map(|(i, n)| {
            if !n.submit {
                return None;
            }
            let mut parent = n.parent;
            while let Some(p) = parent {
                // The web area is not an acceptable composer scope.
                nodes[p].parent?;
                if has_other[p] {
                    return None;
                }
                if has_composer[p] {
                    return Some(i);
                }
                if has_delete[p] {
                    return None;
                }
                parent = nodes[p].parent;
            }
            None
        })
        .collect()
}

/// Resolve stale disabled duplicates only after semantic composer scoping.
/// Unknown enabled state remains a candidate; two actionable buttons still
/// refuse submission. Keep disabled-only candidates for the readiness wait.
pub fn actionable_submits(enabled: &[Option<bool>]) -> Vec<usize> {
    let has_enabled = enabled.contains(&Some(true));
    enabled
        .iter()
        .enumerate()
        .filter_map(|(index, state)| (!has_enabled || *state != Some(false)).then_some(index))
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
pub enum Readiness {
    Wait,
    Focus,
    Ready,
    EchoTimeout,
    SubmitTimeout,
    MissingButton,
    DisabledButton,
    AmbiguousButtons,
}

/// Every echo observed on the diagnostic builds arrived within 472 ms; the
/// 2 s timeouts never recovered inside that window, yet a retry found the
/// exact draft in place. Wait longer, still well inside the 15 s Locked Use
/// lease. An unconfirmed draft is never submitted.
pub const ECHO_DEADLINE: Duration = Duration::from_secs(4);
/// After the echo, the composer's submit control must settle within this.
pub const SUBMIT_DEADLINE: Duration = Duration::from_secs(2);

/// Codex exposes an inline link as a separate AX run with an extra LF.
/// Accept this rendering only after our own plain-text write. Never fold
/// whitespace in existing drafts, structured replies, or delivery receipts.
pub fn draft_echo(value: &str, text: &str, allow_link_breaks: bool) -> bool {
    let (value, text) = (value.trim_end(), text.trim_end());
    if value == text {
        return true;
    }
    if !allow_link_breaks || value.len() <= text.len() {
        return false;
    }
    let mut actual = value.bytes().peekable();
    for (i, byte) in text.bytes().enumerate() {
        if byte == b'h'
            && i > 0
            && text.as_bytes()[i - 1] == b' '
            && actual.peek() == Some(&b'\n')
            && (text[i..].starts_with("https://") || text[i..].starts_with("http://"))
        {
            actual.next();
        }
        if actual.next() != Some(byte) {
            return false;
        }
    }
    actual.next().is_none()
}

/// Content-free description of a composer value that does not echo the
/// draft, for diagnostics only. It never relaxes the exact echo check.
pub fn echo_mismatch(value: Option<&str>, text: &str) -> &'static str {
    let Some(value) = value else {
        return "unreadable";
    };
    let (value, text) = (value.trim_end(), text.trim_end());
    if value == text {
        "exact"
    } else if value.trim().is_empty() {
        "empty"
    } else if text.starts_with(value) {
        "partial"
    } else if value.split_whitespace().eq(text.split_whitespace()) {
        // Unicode whitespace includes no-break spaces that editors substitute.
        "whitespace"
    } else {
        "different"
    }
}

/// Some rich editors serialize spaces differently in AXValue. Never
/// accept a whitespace-folded comparison as proof. Require the complete
/// UTF-16 range to echo the original text, including all interior spacing.
pub fn exact_echo(
    value: Option<&str>,
    text: &str,
    range: impl FnOnce() -> Option<(usize, String)>,
) -> bool {
    let Some(value) = value else { return false };
    value.trim_end() == text.trim_end()
        || (value.split_whitespace().eq(text.split_whitespace())
            && range().is_some_and(|(length, read)| {
                length == read.encode_utf16().count() && read.trim_end() == text.trim_end()
            }))
}

/// Start resolving a stalled renderer while the grant still has time
/// for the next step. A miss here is not the final echo deadline.
pub const RECOVERY_AFTER: Duration = Duration::from_millis(900);

/// Whether the send-readiness Focus step may focus the composer (ADR
/// 0006). Where focusing a control can bring the app to the front (UIA
/// `SetFocus` on Windows), it runs only when the target is already in
/// front or a console lease covers the operation. Otherwise the step is
/// skipped, and readiness ends as "send button not ready" instead of
/// taking the foreground from the person at the computer.
pub fn may_focus(focus_takes_foreground: bool, target_in_front: bool, leased: bool) -> bool {
    !focus_takes_foreground || target_in_front || leased
}

#[derive(Default)]
pub struct DraftWait {
    ready_deadline: Option<Duration>,
    focused: bool,
    focus_completed: bool,
}

impl DraftWait {
    /// Allow one short settling window per admitted agent read. Keep
    /// elapsed time monotonic and never grant a second focus action.
    pub fn recovered(&mut self, elapsed: Duration) {
        self.ready_deadline = Some(elapsed + SUBMIT_DEADLINE);
    }

    /// Focus is a separate OS action. Start send readiness after it returns,
    /// once only; repeated observations cannot prolong this step.
    pub fn focus_completed(&mut self, elapsed: Duration) {
        if self.focused && !self.focus_completed {
            self.focus_completed = true;
            self.ready_deadline = Some(elapsed + SUBMIT_DEADLINE);
        }
    }

    pub fn observe(
        &mut self,
        elapsed: Duration,
        echoed: bool,
        buttons: usize,
        enabled: bool,
    ) -> Readiness {
        let deadline = self.ready_deadline.unwrap_or(ECHO_DEADLINE);
        if !echoed {
            return if elapsed >= deadline {
                Readiness::EchoTimeout
            } else {
                Readiness::Wait
            };
        }
        if buttons > 1 {
            return Readiness::AmbiguousButtons;
        }
        if elapsed >= deadline {
            return if self.ready_deadline.is_none() {
                Readiness::EchoTimeout
            } else if buttons == 0 {
                Readiness::MissingButton
            } else if enabled {
                Readiness::SubmitTimeout
            } else {
                Readiness::DisabledButton
            };
        }
        if buttons == 1 && enabled {
            return Readiness::Ready;
        }
        self.ready_deadline.get_or_insert(elapsed + SUBMIT_DEADLINE);
        if !self.focused {
            self.focused = true;
            Readiness::Focus
        } else {
            Readiness::Wait
        }
    }
}

/// How to empty an editor before writing into it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClearWith {
    /// Select the whole value and replace the selection with nothing: an
    /// editing command the editor applies to its own document.
    Selection,
    /// Write an empty value: a DOM write a rich editor may re-read.
    Value,
}

/// What an editor's value says about emptying it.
#[derive(Debug, PartialEq, Eq)]
pub enum Clearing {
    /// The editor is empty: write the text.
    Done,
    /// Perform this attempt now.
    Clear(ClearWith),
    /// An attempt is settling; read the value again.
    Wait,
    /// The editor still holds a draft. Nothing was written or submitted.
    Timeout,
    /// The value cannot be read. An unreadable draft is not an empty one.
    Unreadable,
}

/// A draft left in an editor is not replaced by writing a value over it:
/// Electron's rich editors re-read their own document and merge, so the field
/// ends up holding the old draft *and* Muster's text. The exact echo can then
/// never match, the request is reported as not sent, and the mixed draft stays
/// behind for the next attempt to grow. Every submission therefore empties
/// each editor it will use, confirms it empty, and only then writes. Both
/// mechanisms are attempted in turn because no profile can state which one a
/// given app build honors, and the confirmation decides.
pub const CLEAR_DEADLINE: Duration = Duration::from_secs(2);
/// How long one attempt may settle before the next mechanism is tried.
const CLEAR_SETTLE: Duration = Duration::from_millis(400);

#[derive(Default)]
pub struct ClearWait {
    attempts: usize,
    last: Option<Duration>,
}

/// Facts from one freshly resolved question editor. Character count is useful
/// only to corroborate an empty projection, never a substitute for value.
pub struct QuestionEditor<'a> {
    pub value: Option<&'a str>,
    pub placeholder: Option<&'a str>,
    pub characters: Option<i64>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum QuestionPreparation {
    Ready { write: bool },
    Clear(ClearWith),
    DeleteSelection,
    Refresh,
    Wait,
    Timeout,
    Unreadable,
}

#[derive(Default)]
pub struct QuestionEditorWait {
    editor_placeholders: &'static [&'static str],
    allow_empty_line: bool,
    clear: ClearWait,
    refresh_due: bool,
    focused_delete: bool,
    delete_dispatched: bool,
}
impl QuestionEditorWait {
    /// Codex's native question field ignores the two attribute-based clears
    /// observed in archived ADR 0098. Other editors retain their existing strategy.
    pub fn for_provider(provider: &str) -> Self {
        Self {
            focused_delete: provider == "codex",
            ..Self::default()
        }
    }
    /// Only a single text-capable question can use its disabled Submit as empty
    /// evidence; a shared button may be disabled because another field is empty.
    pub fn for_question(
        profile: &crate::profile::App,
        pending: &crate::PendingInteraction,
        question: &muster_proto::v1::InteractionQuestion,
    ) -> Self {
        let mut wait = Self::for_provider(profile.app.provider);
        if pending.kind == "question"
            && pending.questions.len() == 1
            && pending.questions.first() == Some(question)
            && question.allow_text
            && !question.multi_select
        {
            // Codex exposes an empty paragraph even beside suggestions (ADR 0006).
            wait.allow_empty_line = profile.provider() == "codex";
            if question.options.is_empty() {
                wait.editor_placeholders = profile
                    .controls()
                    .questions
                    .as_ref()
                    .map_or(&[], |q| q.editor_placeholders);
            }
        }
        wait
    }

    pub fn observe_question(
        &mut self,
        elapsed: Duration,
        editor: QuestionEditor<'_>,
        answer: &str,
        submit_enabled: Option<bool>,
        selected_range: Option<(usize, usize)>,
    ) -> QuestionPreparation {
        let projected_empty = editor.value.is_some_and(|value| {
            (self.allow_empty_line && value == "\n"
                || self.editor_placeholders.contains(&value.trim()))
                && editor
                    .placeholder
                    .is_none_or(|hint| hint.trim().is_empty() || hint.trim() == value.trim())
                && editor.characters == i64::try_from(value.encode_utf16().count()).ok()
        }) && submit_enabled == Some(false)
            && selected_range == Some((0, 0));
        if elapsed < CLEAR_DEADLINE && projected_empty {
            return QuestionPreparation::Ready { write: true };
        }
        self.observe(elapsed, editor, answer)
    }

    pub fn observe(
        &mut self,
        elapsed: Duration,
        editor: QuestionEditor<'_>,
        answer: &str,
    ) -> QuestionPreparation {
        use QuestionPreparation::*;
        if elapsed >= CLEAR_DEADLINE {
            return Timeout;
        }
        let Some(value) = editor.value else {
            return Unreadable;
        };
        let placeholder =
            !value.is_empty() && editor.placeholder == Some(value) && editor.characters == Some(0);
        if placeholder || value.trim().is_empty() && editor.characters.is_none_or(|n| n == 0) {
            return Ready { write: true };
        }
        if value == answer
            && editor.characters.is_none_or(|n| n > 0)
            && (editor.placeholder != Some(value) || editor.characters.is_some_and(|n| n > 0))
        {
            return Ready { write: false };
        }
        // Read-only cache refresh is useful even when the clear's settling
        // interval has elapsed. It neither resets time nor authorizes a press.
        if self.refresh_due {
            self.refresh_due = false;
            return Refresh;
        }
        if self.focused_delete {
            if self.delete_dispatched {
                return Wait;
            }
            self.delete_dispatched = true;
            self.refresh_due = true;
            return DeleteSelection;
        }
        match self.clear.observe(elapsed, Some(true)) {
            Clearing::Clear(with) => {
                self.refresh_due = true;
                Clear(with)
            }
            Clearing::Wait => Wait,
            Clearing::Timeout => Timeout,
            Clearing::Unreadable => Unreadable,
            Clearing::Done => unreachable!("the observation above contains a draft"),
        }
    }

    pub fn attempts(&self) -> usize {
        self.clear.attempts() + usize::from(self.delete_dispatched)
    }
}

/// Proof for one app-directed deletion; a successful focus/range write alone
/// is never evidence that the current editor owns that selection.
pub struct QuestionDeleteProof<'a> {
    pub value: Option<&'a str>,
    pub selected_range: Option<(usize, usize)>,
    pub value_settable: bool,
    pub enabled: Option<bool>,
    pub focused: Option<bool>,
    pub application: crate::questions::SubmitApplicationFocus,
    pub same_focused_window: bool,
}

pub fn admit_question_delete(
    expected: &str,
    proof: QuestionDeleteProof<'_>,
) -> Result<(), crate::Error> {
    admit_question_editor(expected, &proof)?;
    if proof.selected_range != Some((0, expected.encode_utf16().count())) {
        return Err(crate::Error::Conflict(crate::display!(
            agent_errors::QUESTION_ANSWER_SELECTION_CHANGED_NO_DELETE
        )));
    }
    Ok(())
}

fn admit_question_editor(
    expected: &str,
    proof: &QuestionDeleteProof<'_>,
) -> Result<(), crate::Error> {
    if expected.is_empty() || !proof.value_settable || proof.value != Some(expected) {
        return Err(crate::Error::Conflict(crate::display!(
            agent_errors::QUESTION_ANSWER_VALUE_CHANGED_NO_DELETE
        )));
    }
    crate::questions::admit_focused_submit(
        proof.enabled,
        proof.focused,
        proof.application,
        proof.same_focused_window,
    )
    .map_err(|_| {
        crate::Error::Conflict(crate::display!(
            agent_errors::QUESTION_ANSWER_FOCUS_UNPROVEN_NO_DELETE
        ))
    })
}

pub const QUESTION_SELECTION_DEADLINE: Duration = Duration::from_millis(250);

/// Observe after one selection write. Only the unchanged pre-write range may
/// settle; a new partial range or lost value/focus proof rejects immediately.
/// The caller also enforces the original preparation and authorization budget.
pub fn poll_question_selection(
    expected: &str,
    before: Option<(usize, usize)>,
    elapsed: Duration,
    proof: QuestionDeleteProof<'_>,
) -> Result<bool, crate::Error> {
    admit_question_editor(expected, &proof)?;
    let length = expected.encode_utf16().count();
    if elapsed >= QUESTION_SELECTION_DEADLINE
        || !before.is_some_and(|(start, count)| start <= length && count <= length - start)
    {
        return Err(crate::Error::Conflict(crate::display!(
            agent_errors::QUESTION_SELECTION_UNAVAILABLE_DID_NOT_SETTLE
        )));
    }
    if proof.selected_range == Some((0, length)) {
        admit_question_delete(expected, proof)?;
        return Ok(true);
    }
    if proof.selected_range == before {
        return Ok(false);
    }
    Err(crate::Error::Conflict(crate::display!(
        agent_errors::QUESTION_ANSWER_SELECTION_CHANGED_NO_DELETE
    )))
}

#[cfg(test)]
mod question_editor_tests {
    use super::*;
    #[test]
    fn selection_can_settle_without_another_write() {
        let expected = "示例🦀"; // Four UTF-16 units, three Unicode scalars.
        let proof = |range| QuestionDeleteProof {
            value: Some(expected),
            selected_range: range,
            value_settable: true,
            enabled: Some(true),
            focused: Some(true),
            application: crate::questions::SubmitApplicationFocus::Matching,
            same_focused_window: false,
        };
        for before in [Some((0, 0)), Some((1, 2)), Some((4, 0))] {
            for millis in [0, 25, 100, 249] {
                assert!(
                    !poll_question_selection(
                        expected,
                        before,
                        Duration::from_millis(millis),
                        proof(before)
                    )
                    .unwrap()
                );
            }
            assert!(
                poll_question_selection(
                    expected,
                    before,
                    Duration::from_millis(249),
                    proof(Some((0, 4)))
                )
                .unwrap()
            );
            // A late complete range, like a persistent old one, authorizes no key.
            for range in [before, Some((0, 4))] {
                assert!(
                    poll_question_selection(
                        expected,
                        before,
                        QUESTION_SELECTION_DEADLINE,
                        proof(range)
                    )
                    .is_err()
                );
            }
        }
    }

    #[test]
    fn pending_selection_requires_unchanged_valid_field_and_range() {
        use crate::questions::SubmitApplicationFocus;
        let expected = "draft";
        let proof = || QuestionDeleteProof {
            value: Some(expected),
            selected_range: Some((0, 0)),
            value_settable: true,
            enabled: Some(true),
            focused: Some(true),
            application: SubmitApplicationFocus::Matching,
            same_focused_window: false,
        };
        for before in [
            None,
            Some((6, 0)),
            Some((0, 6)),
            Some((usize::MAX, 1)),
            Some((4, usize::MAX)),
        ] {
            assert!(poll_question_selection(expected, before, Duration::ZERO, proof()).is_err());
        }
        for range in [None, Some((1, 0)), Some((0, 2)), Some((0, 6))] {
            assert!(
                poll_question_selection(
                    expected,
                    Some((0, 0)),
                    Duration::ZERO,
                    QuestionDeleteProof {
                        selected_range: range,
                        ..proof()
                    }
                )
                .is_err()
            );
        }
        for p in [
            QuestionDeleteProof {
                value: None,
                ..proof()
            },
            QuestionDeleteProof {
                value: Some("new draft"),
                ..proof()
            },
            QuestionDeleteProof {
                value_settable: false,
                ..proof()
            },
            QuestionDeleteProof {
                enabled: Some(false),
                ..proof()
            },
            QuestionDeleteProof {
                focused: Some(false),
                ..proof()
            },
            QuestionDeleteProof {
                application: SubmitApplicationFocus::Different,
                ..proof()
            },
            QuestionDeleteProof {
                application: SubmitApplicationFocus::Failed,
                ..proof()
            },
        ] {
            assert!(poll_question_selection(expected, Some((0, 0)), Duration::ZERO, p).is_err());
        }
    }

    fn reply_question() -> (
        crate::PendingInteraction,
        muster_proto::v1::InteractionQuestion,
    ) {
        let q = muster_proto::v1::InteractionQuestion {
            id: "synthetic-reply".into(),
            prompt: "Choose a test value".into(),
            allow_text: true,
            ..Default::default()
        };
        (
            crate::PendingInteraction {
                kind: "question".into(),
                questions: vec![q.clone()],
                ..Default::default()
            },
            q,
        )
    }

    #[test]
    fn codex_empty_answer_line_skips_deletion_even_with_suggestions() {
        use crate::profile::CODEX_APP;
        let (mut pending, mut q) = reply_question();
        pending.optional = true;
        for with_suggestions in [false, true] {
            if with_suggestions {
                q.options.push(Default::default());
                pending.questions[0] = q.clone();
            }
            let mut wait = QuestionEditorWait::for_question(&CODEX_APP, &pending, &q);
            assert_eq!(
                wait.observe_question(
                    Duration::ZERO,
                    QuestionEditor {
                        value: Some("\n"),
                        placeholder: None,
                        characters: Some(1),
                    },
                    "custom reply",
                    Some(false),
                    Some((0, 0)),
                ),
                QuestionPreparation::Ready { write: true }
            );
            assert_eq!(wait.attempts(), 0);
        }
    }

    #[test]
    fn empty_answer_line_requires_exact_evidence_and_preserves_real_drafts() {
        use crate::profile::CODEX_APP;
        let (pending, q) = reply_question();
        let observe = |value, count, hint, submit, range| {
            QuestionEditorWait::for_question(&CODEX_APP, &pending, &q).observe_question(
                Duration::ZERO,
                QuestionEditor {
                    value: Some(value),
                    placeholder: hint,
                    characters: Some(count),
                },
                "x",
                submit,
                range,
            )
        };
        let disabled = Some(false);
        let start = Some((0, 0));
        for decision in [
            observe("y", 1, None, disabled, start),
            observe(" ", 1, None, disabled, start),
            observe("\n\n", 2, None, disabled, start),
            observe("\n", 2, None, disabled, start),
            observe("\n", 1, Some("hint"), disabled, start),
            observe("\n", 1, None, None, start),
            observe("\n", 1, None, Some(true), start),
            observe("\n", 1, None, disabled, None),
            observe("\n", 1, None, disabled, Some((0, 1))),
        ] {
            assert_eq!(decision, QuestionPreparation::DeleteSelection);
        }
        assert_eq!(
            observe("x", 1, None, disabled, start),
            QuestionPreparation::Ready { write: false }
        );
    }

    #[test]
    fn single_reply_hint_requires_write_even_with_nonzero_projected_count() {
        use crate::profile::CODEX_APP;
        let (pending, q) = reply_question();
        // Synthetic projections of the screenshot's hint, not captured AX bytes.
        for value in ["Reply…", "Reply…\n", "Reply...", " Reply...\n"] {
            for hint in [None, Some(""), Some(value.trim())] {
                for answer in ["test answer", value] {
                    let mut wait = QuestionEditorWait::for_question(&CODEX_APP, &pending, &q);
                    assert_eq!(
                        wait.observe_question(
                            Duration::ZERO,
                            QuestionEditor {
                                value: Some(value),
                                placeholder: hint,
                                characters: Some(value.encode_utf16().count() as i64),
                            },
                            answer,
                            Some(false),
                            Some((0, 0))
                        ),
                        QuestionPreparation::Ready { write: true }
                    );
                    assert_eq!(wait.attempts(), 0);
                }
            }
        }
    }

    #[test]
    fn reply_hint_cannot_override_conflicting_missing_or_late_evidence() {
        use crate::profile::CODEX_APP;
        let (pending, q) = reply_question();
        let editor = || QuestionEditor {
            value: Some("Reply…\n"),
            placeholder: None,
            characters: Some(7),
        };
        for (submit, range, elapsed) in [
            (Some(true), Some((0, 0)), Duration::ZERO),
            (None, Some((0, 0)), Duration::ZERO),
            (Some(false), None, Duration::ZERO),
            (Some(false), Some((0, 1)), Duration::ZERO),
            (Some(false), Some((1, 0)), Duration::ZERO),
            (Some(false), Some((0, 0)), CLEAR_DEADLINE),
        ] {
            assert_ne!(
                QuestionEditorWait::for_question(&CODEX_APP, &pending, &q).observe_question(
                    elapsed,
                    editor(),
                    "answer",
                    submit,
                    range
                ),
                QuestionPreparation::Ready { write: true }
            );
        }
        for e in [
            QuestionEditor {
                value: Some("a draft"),
                ..editor()
            },
            QuestionEditor {
                value: None,
                ..editor()
            },
            QuestionEditor {
                placeholder: Some("another hint"),
                ..editor()
            },
            QuestionEditor {
                characters: None,
                ..editor()
            },
            QuestionEditor {
                characters: Some(6),
                ..editor()
            },
            QuestionEditor {
                characters: Some(-1),
                ..editor()
            },
        ] {
            assert_ne!(
                QuestionEditorWait::for_question(&CODEX_APP, &pending, &q).observe_question(
                    Duration::ZERO,
                    e,
                    "answer",
                    Some(false),
                    Some((0, 0))
                ),
                QuestionPreparation::Ready { write: true }
            );
        }
    }

    #[test]
    fn empty_projections_are_scoped_to_the_exact_question_and_provider() {
        use crate::profile::{CLAUDE_APP, CODEX_APP};
        let (pending, q) = reply_question();
        let mut shared = pending.clone();
        shared.questions.push(q.clone());
        let mut choice = q.clone();
        choice.options.push(Default::default());
        let mut choice_pending = pending.clone();
        choice_pending.questions = vec![choice.clone()];
        let mut no_text = q.clone();
        no_text.allow_text = false;
        let mut no_text_pending = pending.clone();
        no_text_pending.questions = vec![no_text.clone()];
        let mut multi = q.clone();
        multi.multi_select = true;
        let mut multi_pending = pending.clone();
        multi_pending.questions = vec![multi.clone()];
        let prepare = |mut wait: QuestionEditorWait, value: &str| {
            wait.observe_question(
                Duration::ZERO,
                QuestionEditor {
                    value: Some(value),
                    placeholder: None,
                    characters: Some(value.encode_utf16().count() as i64),
                },
                "answer",
                Some(false),
                Some((0, 0)),
            )
        };
        for (profile, p, question) in [
            (&CODEX_APP, &shared, &q),
            (&CODEX_APP, &choice_pending, &q),
            (&CODEX_APP, &multi_pending, &multi),
            (&CODEX_APP, &no_text_pending, &no_text),
            (&CLAUDE_APP, &pending, &q),
        ] {
            for value in ["\n", "Reply…\n"] {
                let wait = QuestionEditorWait::for_question(profile, p, question);
                assert_ne!(
                    prepare(wait, value),
                    QuestionPreparation::Ready { write: true }
                );
            }
        }
        let choice_wait = QuestionEditorWait::for_question(&CODEX_APP, &choice_pending, &choice);
        assert_eq!(
            prepare(choice_wait, "Reply…\n"),
            QuestionPreparation::DeleteSelection
        );
    }

    fn field(value: Option<&str>) -> QuestionEditor<'_> {
        QuestionEditor {
            value,
            placeholder: None,
            characters: None,
        }
    }
    #[test]
    fn codex_deletes_once_then_only_observes_within_original_budget() {
        let mut wait = QuestionEditorWait::for_provider("codex");
        assert_eq!(
            wait.observe(Duration::ZERO, field(Some("draft")), "answer"),
            QuestionPreparation::DeleteSelection
        );
        assert_eq!(
            wait.observe(Duration::from_millis(100), field(Some("draft")), "answer"),
            QuestionPreparation::Refresh
        );
        for ms in [200, 500, 1000, 1900] {
            assert_eq!(
                wait.observe(Duration::from_millis(ms), field(Some("draft")), "answer"),
                QuestionPreparation::Wait
            );
        }
        assert_eq!(wait.attempts(), 1);
        assert_eq!(
            wait.observe(CLEAR_DEADLINE, field(Some("")), "answer"),
            QuestionPreparation::Timeout
        );
        let mut wait = QuestionEditorWait::for_provider("codex");
        wait.observe(Duration::ZERO, field(Some("draft")), "answer");
        assert_eq!(
            wait.observe(Duration::from_millis(500), field(Some("")), "answer"),
            QuestionPreparation::Ready { write: true }
        );
        assert_eq!(
            QuestionEditorWait::for_provider("claude").observe(
                Duration::ZERO,
                field(Some("draft")),
                "answer"
            ),
            QuestionPreparation::Clear(ClearWith::Selection)
        );
    }
    #[test]
    fn deletion_needs_unchanged_full_utf16_selection_and_focus() {
        use crate::questions::SubmitApplicationFocus::*;
        let expected = "示例🦀";
        let proof = || QuestionDeleteProof {
            value: Some(expected),
            selected_range: Some((0, 4)),
            value_settable: true,
            enabled: Some(true),
            focused: Some(true),
            application: Matching,
            same_focused_window: false,
        };
        assert!(admit_question_delete(expected, proof()).is_ok());
        assert!(
            admit_question_delete(
                expected,
                QuestionDeleteProof {
                    value_settable: false,
                    ..proof()
                }
            )
            .is_err()
        );
        for range in [None, Some((1, 3)), Some((0, 3)), Some((0, 5))] {
            assert!(
                admit_question_delete(
                    expected,
                    QuestionDeleteProof {
                        selected_range: range,
                        ..proof()
                    }
                )
                .is_err()
            );
        }
        for value in [None, Some("changed")] {
            assert!(
                admit_question_delete(expected, QuestionDeleteProof { value, ..proof() }).is_err()
            );
        }
        for application in [Different, Failed, NotSupplied] {
            assert!(
                admit_question_delete(
                    expected,
                    QuestionDeleteProof {
                        application,
                        ..proof()
                    }
                )
                .is_err()
            );
        }
        assert!(
            admit_question_delete(
                expected,
                QuestionDeleteProof {
                    application: NotSupplied,
                    same_focused_window: true,
                    ..proof()
                }
            )
            .is_ok()
        );
        for observed in [None, Some(false)] {
            assert!(
                admit_question_delete(
                    expected,
                    QuestionDeleteProof {
                        focused: observed,
                        ..proof()
                    }
                )
                .is_err()
            );
            assert!(
                admit_question_delete(
                    expected,
                    QuestionDeleteProof {
                        enabled: observed,
                        ..proof()
                    }
                )
                .is_err()
            );
        }
    }
    #[test]
    fn stale_draft_refreshes_then_admits_one_write_from_empty() {
        let mut wait = QuestionEditorWait::default();
        assert_eq!(
            wait.observe(Duration::ZERO, field(Some("old")), "new"),
            QuestionPreparation::Clear(ClearWith::Selection)
        );
        assert_eq!(
            wait.observe(Duration::from_millis(50), field(Some("old")), "new"),
            QuestionPreparation::Refresh
        );
        assert_eq!(
            wait.observe(Duration::from_millis(100), field(Some("")), "new"),
            QuestionPreparation::Ready { write: true }
        );
        assert_eq!(wait.attempts(), 1);
    }
    #[test]
    fn exact_answer_is_not_written_twice_or_trimmed_into_a_match() {
        let mut wait = QuestionEditorWait::default();
        assert_eq!(
            wait.observe(Duration::ZERO, field(Some("answer")), "answer"),
            QuestionPreparation::Ready { write: false }
        );
        assert_eq!(wait.attempts(), 0);
        assert_eq!(
            wait.observe(Duration::ZERO, field(Some(" answer ")), "answer"),
            QuestionPreparation::Clear(ClearWith::Selection)
        );
    }
    #[test]
    fn placeholder_requires_same_field_zero_character_evidence() {
        for (characters, placeholder, empty) in [
            (Some(0), Some("hint"), true),
            (None, Some("hint"), false),
            (Some(4), Some("hint"), false),
            (Some(0), Some("different"), false),
            (Some(-1), Some("hint"), false),
        ] {
            let result = QuestionEditorWait::default().observe(
                Duration::ZERO,
                QuestionEditor {
                    value: Some("hint"),
                    placeholder,
                    characters,
                },
                "answer",
            );
            assert_eq!(result == QuestionPreparation::Ready { write: true }, empty);
        }
        // Wanting the placeholder literally still requires a write into an empty field.
        assert_eq!(
            QuestionEditorWait::default().observe(
                Duration::ZERO,
                QuestionEditor {
                    value: Some("hint"),
                    placeholder: Some("hint"),
                    characters: Some(0)
                },
                "hint"
            ),
            QuestionPreparation::Ready { write: true }
        );
    }
    #[test]
    fn unreadable_or_contradictory_empty_fields_are_not_ready() {
        assert_eq!(
            QuestionEditorWait::default().observe(
                Duration::ZERO,
                QuestionEditor {
                    value: None,
                    placeholder: None,
                    characters: Some(0)
                },
                "answer"
            ),
            QuestionPreparation::Unreadable
        );
        assert_eq!(
            QuestionEditorWait::default().observe(
                Duration::ZERO,
                QuestionEditor {
                    value: Some(""),
                    placeholder: None,
                    characters: Some(6)
                },
                "answer"
            ),
            QuestionPreparation::Clear(ClearWith::Selection)
        );
        for characters in [Some(0), None, Some(-1)] {
            assert_ne!(
                QuestionEditorWait::default().observe(
                    Duration::ZERO,
                    QuestionEditor {
                        value: Some("hint"),
                        placeholder: Some("hint"),
                        characters
                    },
                    "hint"
                ),
                QuestionPreparation::Ready { write: false }
            );
        }
    }
    #[test]
    fn refresh_never_extends_deadline_or_admits_a_late_empty_result() {
        let mut wait = QuestionEditorWait::default();
        wait.observe(Duration::ZERO, field(Some("old")), "answer");
        assert_eq!(
            wait.observe(Duration::from_millis(1900), field(Some("old")), "answer"),
            QuestionPreparation::Refresh
        );
        for value in ["", "answer", "old"] {
            assert_eq!(
                wait.observe(CLEAR_DEADLINE, field(Some(value)), "answer"),
                QuestionPreparation::Timeout
            );
        }
    }
}

impl ClearWait {
    /// `draft` is whether the editor's value is a draft; `None` is unreadable.
    pub fn observe(&mut self, elapsed: Duration, draft: Option<bool>) -> Clearing {
        match draft {
            None => Clearing::Unreadable,
            Some(false) => Clearing::Done,
            Some(true) if elapsed >= CLEAR_DEADLINE => Clearing::Timeout,
            Some(true) if self.last.is_some_and(|at| elapsed < at + CLEAR_SETTLE) => Clearing::Wait,
            Some(true) => {
                self.last = Some(elapsed);
                self.attempts += 1;
                Clearing::Clear(if self.attempts % 2 == 1 {
                    ClearWith::Selection
                } else {
                    ClearWith::Value
                })
            }
        }
    }

    /// Whether this editor held a draft that had to be emptied. Diagnostics
    /// only; it never relaxes the confirmation.
    pub fn attempts(&self) -> usize {
        self.attempts
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_prompt_folds_only_paired_line_endings_and_preserves_the_byte_limit() {
        let plain = "α\n\tbeta\n";
        assert!(matches!(composer_text(plain, false), Ok(Cow::Borrowed(_))));
        assert_eq!(composer_text("α\r\n\tbeta\n", false).unwrap(), plain);
        assert!(composer_text("a\r\nb", true).is_err());
        assert!(composer_text("", false).is_err());
        assert!(composer_text(&"α".repeat(32768), false).is_ok());
        let long = composer_text(&("a".repeat(65535) + "\r\n"), false).unwrap_err();
        for bad in ["\r", "\0", "\u{1b}", "\r\r\n", "\u{85}"] {
            let error = composer_text(&format!("private{bad}"), false).unwrap_err();
            assert_ne!(error.to_string(), long.to_string());
            assert!(!error.to_string().contains("private"));
        }
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn an_editor_is_emptied_through_both_mechanisms_before_any_write() {
        let mut wait = ClearWait::default();
        // An empty editor is written into directly.
        assert_eq!(wait.observe(ms(0), Some(false)), Clearing::Done);
        assert_eq!(wait.attempts(), 0);

        // A draft is emptied through the editor's own editing command first,
        // then by a value write, alternating while the value is re-read.
        let mut wait = ClearWait::default();
        assert_eq!(
            wait.observe(ms(0), Some(true)),
            Clearing::Clear(ClearWith::Selection)
        );
        assert_eq!(wait.observe(ms(100), Some(true)), Clearing::Wait);
        assert_eq!(wait.observe(ms(399), Some(true)), Clearing::Wait);
        assert_eq!(
            wait.observe(ms(400), Some(true)),
            Clearing::Clear(ClearWith::Value)
        );
        assert_eq!(
            wait.observe(ms(800), Some(true)),
            Clearing::Clear(ClearWith::Selection)
        );
        // The editor accepted it: the write may proceed.
        assert_eq!(wait.observe(ms(850), Some(false)), Clearing::Done);
        assert_eq!(wait.attempts(), 3);
    }

    #[test]
    fn an_editor_that_keeps_its_draft_or_cannot_be_read_blocks_the_write() {
        let mut wait = ClearWait::default();
        assert_eq!(
            wait.observe(ms(0), Some(true)),
            Clearing::Clear(ClearWith::Selection)
        );
        for at in [400, 800, 1_200, 1_600] {
            assert!(matches!(
                wait.observe(ms(at), Some(true)),
                Clearing::Clear(_)
            ));
            assert_eq!(wait.observe(ms(at + 100), Some(true)), Clearing::Wait);
        }
        assert_eq!(wait.observe(ms(2_000), Some(true)), Clearing::Timeout);
        // The deadline is final: a later read does not reopen the attempts.
        assert_eq!(wait.observe(ms(2_400), Some(true)), Clearing::Timeout);
        // An unreadable value is never treated as an emptied editor.
        assert_eq!(wait.observe(ms(10), None), Clearing::Unreadable);
    }

    #[test]
    fn observed_state_puts_approval_first_and_never_guesses_idle_over_a_draft() {
        use crate::model::SessionState::*;
        for stop in [false, true] {
            for draft in [false, true] {
                assert_eq!(observed_state(true, stop, draft), WaitingApproval);
            }
        }
        assert_eq!(observed_state(false, true, false), Running);
        assert_eq!(observed_state(false, true, true), Running);
        assert_eq!(observed_state(false, false, true), Unknown);
        assert_eq!(observed_state(false, false, false), Idle);
    }

    #[test]
    fn only_a_working_composer_that_returns_to_stop_acknowledges_the_queue() {
        use ComposerButton::{Other, Stop, Submit};
        let enabled = [Some(true)];
        assert_eq!(ComposerButton::from_scoped(&enabled, &[]), Submit);
        assert_eq!(ComposerButton::from_scoped(&[], &enabled), Stop);
        for stops in [&[None][..], &[Some(false)], &[Some(true), Some(true)]] {
            assert_eq!(ComposerButton::from_scoped(&[], stops), Other);
        }
        assert_eq!(ComposerButton::from_scoped(&enabled, &enabled), Other);
        for provider in ["codex", "claude"] {
            let profile = crate::profile::app(provider).unwrap();
            assert!(WorkingQueuePress::observed(profile, Other, Submit).is_none());
            assert!(WorkingQueuePress::observed(profile, Stop, Stop).is_none());
            let press = WorkingQueuePress::observed(profile, Stop, Submit).unwrap();
            assert!(press.accepted(Stop, Some("\n")));
            assert!(!press.accepted(Stop, None));
            assert!(!press.accepted(Stop, Some("synthetic draft")));
            assert!(!press.accepted(Other, Some("")));
            assert!(!press.accepted(Submit, Some("")));
        }
        let other = crate::profile::app("deepseek").unwrap();
        assert!(WorkingQueuePress::observed(other, Stop, Submit).is_none());
    }

    #[test]
    fn a_disabled_send_beside_steer_or_stop_does_not_hide_the_live_control() {
        use ComposerButton::{Other, Stop, Submit};
        let (on, off) = (Some(true), Some(false));
        // Codex while working: disabled Send beside enabled Steer.
        assert_eq!(ComposerButton::from_scoped(&[off, on], &[]), Submit);
        assert_eq!(ComposerButton::from_scoped(&[on, off], &[]), Submit);
        // An empty working composer may keep the disabled Send beside Stop.
        assert_eq!(ComposerButton::from_scoped(&[off], &[on]), Stop);
        assert_eq!(ComposerButton::from_scoped(&[off, off], &[on]), Stop);
        // Unknown, live or missing controls stay ambiguous.
        for (submits, stops) in [
            (&[None, on][..], &[][..]),
            (&[on, on], &[]),
            (&[off], &[]),
            (&[off, off], &[]),
            (&[None], &[on]),
            (&[off, on], &[on]),
            (&[off], &[None]),
            (&[off], &[on, on]),
        ] {
            assert_eq!(ComposerButton::from_scoped(submits, stops), Other);
        }
        for provider in ["codex", "claude"] {
            let profile = crate::profile::app(provider).unwrap();
            let before_draft = ComposerButton::from_scoped(&[off], &[on]);
            let before_press = ComposerButton::from_scoped(&[off, on], &[]);
            let press = WorkingQueuePress::observed(profile, before_draft, before_press).unwrap();
            assert!(press.accepted(ComposerButton::from_scoped(&[off], &[on]), Some("")));
            // A draft still in place, or Steer still live, is not acceptance.
            assert!(!press.accepted(ComposerButton::from_scoped(&[off], &[on]), Some("x")));
            assert!(!press.accepted(ComposerButton::from_scoped(&[off, on], &[]), Some("")));
        }
    }

    #[test]
    fn working_submit_excludes_stop_and_queued_row_steer() {
        use crate::profile::CODEX;
        let button = |label: &str| crate::desktop_chat::AxNode {
            role: "AXButton".into(),
            title: label.into(),
            ..Default::default()
        };
        let submit = |label: &str| CODEX.send.matches(&button(label));
        let node = |parent: Option<usize>, composer: bool, label: &str| ControlNode {
            parent,
            composer,
            submit: submit(label),
            queued_delete: CODEX.queue.as_ref().unwrap().row.matches(&button(label)),
        };
        let mut nodes = vec![
            node(None, false, ""),
            node(Some(0), false, ""),
            node(Some(1), false, ""),
            node(Some(2), false, "Steer"),
            node(Some(2), false, "Delete queued message"),
            node(Some(1), true, ""),
            node(Some(1), false, "Stop"),
            node(Some(0), false, "Send"), // unrelated action in another panel
        ];
        assert!(composer_submits(&nodes).is_empty());
        for label in ["Queue", "Steer", "Send"] {
            nodes[6].submit = submit(label);
            assert_eq!(composer_submits(&nodes), vec![6]);
        }
        // A queued row identified only by its actions menu is still not the composer.
        nodes[4] = node(Some(2), false, "Queued message actions");
        assert_eq!(composer_submits(&nodes), vec![6]);
        nodes.push(node(Some(1), true, ""));
        assert!(composer_submits(&nodes).is_empty());
        for label in [
            "Stop",
            "Stop generating",
            "Stop streaming",
            "Interrupt",
            "Resume",
        ] {
            assert!(!submit(label));
        }
    }

    #[test]
    fn disabled_duplicate_is_excluded_but_unknown_or_live_duplicates_are_ambiguous() {
        // Mac-C: Send/disabled plus Send/Send/enabled after exact draft echo.
        assert_eq!(actionable_submits(&[Some(false), Some(true)]), vec![1]);
        assert_eq!(actionable_submits(&[Some(true), Some(false)]), vec![0]);
        assert_eq!(actionable_submits(&[None, Some(true)]), vec![0, 1]);
        assert_eq!(actionable_submits(&[Some(true), Some(true)]), vec![0, 1]);
        assert_eq!(actionable_submits(&[Some(false)]), vec![0]);
        assert!(actionable_submits(&[]).is_empty());
        for candidates in [&[Some(true), Some(true)][..], &[None, Some(true)][..]] {
            assert_eq!(
                DraftWait::default().observe(
                    ms(100),
                    true,
                    actionable_submits(candidates).len(),
                    true
                ),
                Readiness::AmbiguousButtons
            );
        }
    }

    #[test]
    fn delayed_echo_then_delayed_button_can_become_ready_without_another_write() {
        let mut wait = DraftWait::default();
        assert_eq!(wait.observe(ms(600), false, 0, false), Readiness::Wait);
        assert_eq!(wait.observe(ms(750), true, 0, false), Readiness::Focus);
        assert_eq!(wait.observe(ms(1200), true, 1, false), Readiness::Wait);
        assert_eq!(wait.observe(ms(1400), true, 1, true), Readiness::Ready);
    }

    #[test]
    fn missing_or_disabled_buttons_get_one_focus_and_a_fixed_deadline() {
        for (buttons, expected) in [
            (0, Readiness::MissingButton),
            (1, Readiness::DisabledButton),
        ] {
            let mut wait = DraftWait::default();
            assert_eq!(
                wait.observe(ms(100), true, buttons, false),
                Readiness::Focus
            );
            assert_eq!(
                wait.observe(ms(1700), true, buttons, false),
                Readiness::Wait
            );
            assert_eq!(wait.observe(ms(2100), true, buttons, false), expected);
        }
    }

    #[test]
    fn a_late_echo_inside_the_deadline_still_becomes_ready() {
        let mut wait = DraftWait::default();
        assert_eq!(wait.observe(ms(2100), false, 1, true), Readiness::Wait);
        assert_eq!(wait.observe(ms(3900), false, 1, true), Readiness::Wait);
        assert_eq!(wait.observe(ms(3950), true, 1, true), Readiness::Ready);
    }

    #[test]
    fn slow_focus_does_not_consume_send_readiness_or_allow_repeated_extension() {
        let mut wait = DraftWait::default();
        assert_eq!(wait.observe(ms(3900), true, 0, false), Readiness::Focus);
        wait.focus_completed(ms(4150));
        assert_eq!(wait.observe(ms(6100), true, 1, false), Readiness::Wait);
        wait.focus_completed(ms(6100)); // cannot restart the same step
        assert_eq!(
            wait.observe(ms(6150), true, 1, true),
            Readiness::SubmitTimeout
        );
    }

    #[test]
    fn expired_echo_cannot_be_revived_by_late_controls() {
        let mut wait = DraftWait::default();
        assert_eq!(
            wait.observe(ms(4000), true, 1, true),
            Readiness::EchoTimeout
        );
    }

    #[test]
    fn whitespace_differences_need_a_complete_exact_range() {
        let prompt = "one  two\n  🦀";
        let rendered = "one\u{a0} two\n  🦀";
        let count = prompt.encode_utf16().count();
        assert!(exact_echo(Some(prompt), prompt, || unreachable!()));
        assert!(exact_echo(Some(rendered), prompt, || Some((
            count,
            prompt.into()
        ))));
        assert!(!exact_echo(Some(rendered), prompt, || Some((
            count + 1,
            prompt.into()
        ))));
        assert!(!exact_echo(Some(rendered), prompt, || Some((
            count,
            rendered.into()
        ))));
        assert!(!exact_echo(Some(rendered), prompt, || None));
        assert!(!exact_echo(Some("different"), prompt, || unreachable!()));
        assert!(!exact_echo(None, prompt, || unreachable!()));
    }

    #[test]
    fn recovered_draft_gets_a_fresh_deadline_but_never_refocuses() {
        let mut wait = DraftWait::default();
        assert_eq!(wait.observe(ms(20), true, 0, false), Readiness::Focus);
        wait.focus_completed(ms(30));
        assert_eq!(
            wait.observe(ms(2100), true, 0, false),
            Readiness::MissingButton
        );
        wait.recovered(ms(4000));
        assert_eq!(wait.observe(ms(4100), true, 0, false), Readiness::Wait);
        assert_eq!(wait.observe(ms(4300), true, 1, true), Readiness::Ready);
        assert_eq!(
            wait.observe(ms(6000), true, 1, true),
            Readiness::SubmitTimeout
        );
    }

    #[test]
    fn long_bilingual_drafts_match_only_complete_codex_link_echoes() {
        let paragraph = "中文与 English · 🧪 https://example.invalid/data?q=1\n\n\
                         \tprint(\"C:\\\\sample\")\nMore http://example.invalid/second\n";
        for size in [4096, 12 * 1024, 32 * 1024, 65535, 65536] {
            let mut draft = paragraph.repeat((size - 4) / paragraph.len());
            draft.push_str(&"x".repeat(size - 4 - draft.len()));
            draft.push_str("末!");
            assert_eq!(draft.len(), size);
            let text = composer_text(&draft, false).unwrap();
            let ax = draft.replace(" http", " \nhttp");
            assert!(draft_echo(&ax, &text, true));
            assert!(!draft_echo(&ax, &text, false));
            assert!(!draft_echo(&ax[..ax.len() - 1], &text, true));
            assert!(!draft_echo(&ax.replace("末!", "末?"), &text, true));
            assert!(!draft_echo(&ax.replacen("\t", " ", 1), &text, true));
            assert!(!draft_echo(&format!("{ax}x"), &text, true));
        }
        assert!(composer_text(&"x".repeat(65537), false).is_err());
    }

    #[test]
    fn codex_ax_link_runs_are_not_general_whitespace_equivalence() {
        let draft = "文档 https://example.invalid/a and http://example.invalid/b\n  next";
        let ax = "文档 \nhttps://example.invalid/a and \nhttp://example.invalid/b\n  next";
        assert!(draft_echo(ax, draft, true));
        assert!(!draft_echo(ax, draft, false));
        assert!(draft_echo(draft, draft, false));
        for changed in [
            ax.replace("/a", "/c"),
            ax.replace("  next", " next"),
            ax.replace(" \n", "\n"),
            ax.replace(" \n", " \n\n"),
            ax.replace(" and", " \nand"),
        ] {
            assert!(!draft_echo(&changed, draft, true));
        }
        assert!(!draft_echo(draft, ax, true));
    }

    #[test]
    fn echo_mismatch_describes_without_relaxing_the_check() {
        assert_eq!(echo_mismatch(None, "hello"), "unreadable");
        assert_eq!(echo_mismatch(Some("hello\n"), "hello"), "exact");
        assert_eq!(echo_mismatch(Some(""), "hello"), "empty");
        assert_eq!(echo_mismatch(Some("hel"), "hello"), "partial");
        assert_eq!(
            echo_mismatch(Some("a\u{a0} b\r\nc"), "a b\nc"),
            "whitespace"
        );
        assert_eq!(echo_mismatch(Some("older draft"), "hello"), "different");
    }

    #[test]
    fn never_accepts_a_missing_echo_or_ambiguous_submit() {
        let mut wait = DraftWait::default();
        assert_eq!(
            wait.observe(ECHO_DEADLINE, false, 1, true),
            Readiness::EchoTimeout
        );
        assert_eq!(
            DraftWait::default().observe(ms(10), true, 2, true),
            Readiness::AmbiguousButtons
        );
        let mut changed = DraftWait::default();
        assert_eq!(changed.observe(ms(100), true, 0, false), Readiness::Focus);
        assert_eq!(
            changed.observe(ms(2100), false, 1, true),
            Readiness::EchoTimeout
        );
    }
}

/// What the OS reports when asked for one live element's parent.
pub enum Parent<N> {
    Element(N),
    Unavailable,
    InvalidElement,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ancestry {
    Present,
    InvalidTarget,
    NeedsScan,
}

/// Every parent must still list its child. Only the OS reporting the
/// *target itself* invalid rules out membership without a descendant scan.
pub fn reciprocal_path<N: Clone + PartialEq>(
    ancestor: &N,
    descendant: &N,
    mut parent: impl FnMut(&N) -> Parent<N>,
    mut lists_child: impl FnMut(&N, &N) -> bool,
    mut within_budget: impl FnMut() -> bool,
) -> Ancestry {
    let mut node = descendant.clone();
    let mut seen = Vec::new();
    for depth in 0..64 {
        if !within_budget() || seen.contains(&node) {
            return Ancestry::NeedsScan;
        }
        if &node == ancestor {
            return Ancestry::Present;
        }
        seen.push(node.clone());
        let next = match parent(&node) {
            Parent::Element(next) => next,
            Parent::InvalidElement if depth == 0 => return Ancestry::InvalidTarget,
            _ => return Ancestry::NeedsScan,
        };
        if !within_budget() || !lists_child(&next, &node) {
            return Ancestry::NeedsScan;
        }
        node = next;
    }
    Ancestry::NeedsScan
}

/// For callers whose parent observation provides no OS error.
pub fn reciprocal_ancestor<N: Clone + PartialEq>(
    ancestor: &N,
    descendant: &N,
    mut parent: impl FnMut(&N) -> Option<N>,
    lists_child: impl FnMut(&N, &N) -> bool,
    within_budget: impl FnMut() -> bool,
) -> bool {
    reciprocal_path(
        ancestor,
        descendant,
        |n| parent(n).map_or(Parent::Unavailable, Parent::Element),
        lists_child,
        within_budget,
    ) == Ancestry::Present
}

#[cfg(test)]
mod ancestry_tests {
    use super::reciprocal_ancestor;

    #[test]
    fn invalid_target_skips_the_walk_but_an_invalid_parent_does_not() {
        use super::{Ancestry, Parent, reciprocal_path};
        let path = |failed_node| {
            reciprocal_path(
                &0,
                &3,
                |n| {
                    if *n == failed_node {
                        Parent::InvalidElement
                    } else {
                        Parent::Element(n - 1)
                    }
                },
                |_, _| true,
                || true,
            )
        };
        assert_eq!(path(3), Ancestry::InvalidTarget);
        assert_eq!(path(2), Ancestry::NeedsScan);
        assert_eq!(path(1), Ancestry::NeedsScan);
        assert_eq!(path(0), Ancestry::Present);
        assert_eq!(
            reciprocal_path(&0, &3, |_| Parent::Unavailable, |_, _| true, || true),
            Ancestry::NeedsScan
        );
    }

    #[test]
    fn ancestry_checks_edges_without_visiting_unrelated_descendants() {
        let mut reads = 0;
        assert!(reciprocal_ancestor(
            &0u32,
            &3u32,
            |n| {
                reads += 1;
                n.checked_sub(1)
            },
            |parent, child| parent + 1 == *child,
            || true
        ));
        assert_eq!(reads, 3);
    }

    #[test]
    fn stale_edges_cycles_unknown_parents_and_budgets_are_not_proof() {
        assert!(!reciprocal_ancestor(
            &0,
            &3,
            |n| Some(n - 1),
            |_, _| false,
            || true
        ));
        assert!(!reciprocal_ancestor(
            &0,
            &3,
            |_| Some(3),
            |_, _| true,
            || true
        ));
        assert!(!reciprocal_ancestor(&0, &3, |_| None, |_, _| true, || true));
        assert!(!reciprocal_ancestor(
            &0,
            &3,
            |n| Some(n - 1),
            |_, _| true,
            || false
        ));
        assert!(!reciprocal_ancestor(
            &0,
            &100,
            |n| Some(n - 1),
            |_, _| true,
            || true
        ));
    }

    #[test]
    fn focus_never_takes_the_foreground_from_a_person_without_a_lease() {
        use super::may_focus;
        // macOS focuses through AX without activating the app.
        assert!(may_focus(false, false, false));
        // Windows' SetFocus may activate the window.
        assert!(!may_focus(true, false, false));
        assert!(may_focus(true, true, false));
        assert!(may_focus(true, false, true));
    }
}
