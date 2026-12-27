//! Answer a Codex desktop thread's question card through the thread's own
//! window (ADR 0005): what a Windows host's Codex adapter does beside
//! sending. The adapter reads the window and presses controls; which
//! controls answer which question is decided here, by the same question
//! engine a Mac uses (`ax_engine::question`), so a recording decides it the
//! same way.
//!
//! The rules: the thread is the one the window shows after Muster opened
//! it ([`native_code_send`]'s identity check); every press needs the same
//! window, process and input generation ([`Window::check`]) and the same
//! pending question as when the answer started; a control is pressed only
//! where the engine finds exactly one; an answer field that already holds
//! other text is left as it is. Only the provider's own record resolves the
//! question: nothing here reports an answer the rollout does not show.
use crate::{
    Error,
    ax_engine::question::{Form, Tree, normalized},
    control_guard,
    native_code_send::{self, Conversation},
    profile::Questions,
    questions::{self, AnswerPlan, Source},
    unconfirmed::WriteGuard,
};
use muster_proto::v1::{InteractionQuestion, PendingInteraction, QuestionAnswer};
use std::{
    thread,
    time::{Duration, Instant},
};

/// The question card controls of the window that shows the thread, beside
/// what [`native_code_send::Window`] reads and does.
pub trait Cards: native_code_send::Window {
    /// What the adapter acts on for one node of a [`Cards::question_tree`].
    type Control;
    /// One whole snapshot of the window as the question engine reads it.
    fn question_tree(&self) -> Result<Tree<Self::Control>, Error>;
    /// Whether a choice reads as selected; `None` when it says nothing.
    fn selected(&self, control: &Self::Control) -> Option<bool>;
    /// Press a choice, an opener or a card command, once.
    fn press_control(&self, control: &Self::Control) -> Result<(), Error>;
    /// The text a card's answer field holds now.
    fn field_value(&self, control: &Self::Control) -> Result<String, Error>;
    /// Put `text` into a card's answer field.
    fn write_field(&self, control: &Self::Control, text: &str) -> Result<(), Error>;
    /// Wait until an action disturbs nobody at the PC. It comes before the
    /// last look at the question, so nothing waits between that look and
    /// the action.
    fn calm(&self) -> Result<(), Error> {
        Ok(())
    }
    /// The card has had its last press: the window is not needed any more.
    fn leave(&self) {}
}

/// How long a card's controls may take to appear, and again after the
/// question's opener was pressed.
const LOCATE: Duration = if cfg!(test) {
    Duration::from_millis(300)
} else {
    Duration::from_secs(3)
};
const POLL: Duration = if cfg!(test) {
    Duration::from_millis(10)
} else {
    Duration::from_millis(150)
};

/// How long Codex may take to record the answer after the card's last
/// press.
fn record_budget() -> Duration {
    if cfg!(test) {
        Duration::from_millis(300)
    } else {
        control_guard::receipt_budget()
    }
}

fn codex_cards() -> Result<&'static Questions, Error> {
    crate::profile::CODEX.questions.as_ref().ok_or_else(|| {
        Error::Unavailable(crate::display!(
            agent_errors::QUESTION_FORMS_NOT_SUPPORTED_CONTROLLER
        ))
    })
}

fn no_longer_pending() -> Error {
    Error::NotFound(crate::display!(
        agent_errors::CODEX_QUESTION_NO_LONGER_PENDING
    ))
}

fn changed() -> Error {
    Error::Conflict(crate::display!(agent_errors::CODEX_QUESTION_CHANGED))
}

fn not_shown() -> Error {
    Error::Unavailable(crate::display!(agent_errors::CODEX_QUESTION_CARD_NOT_SHOWN))
}

/// Answer `interaction` of the thread `to` with `answers`, in the window
/// `window` reads, as the user would on the card.
pub fn answer(
    window: &impl Cards,
    to: &Conversation,
    interaction: &str,
    answers: &[QuestionAnswer],
    source: &Source,
    pending: &WriteGuard,
) -> Result<(), Error> {
    let cards = codex_cards()?;
    // An unconfirmed earlier send blocks answers too (ADR 0005).
    pending.admit()?;
    let asked = source()
        .and_then(|s| s.find(interaction).cloned())
        .ok_or_else(no_longer_pending)?;
    let plans = questions::validate(&asked, answers)?;
    window.check()?;
    window.navigate(to.route())?;
    native_code_send::opened(window, to)?;
    let card = Card {
        window,
        source,
        asked: &asked,
        cards,
        presses: std::cell::Cell::new(0),
    };
    for (index, plan) in plans.iter().enumerate() {
        if resolved(source, interaction) {
            return Ok(());
        }
        card.fill(plan, index + 1 == plans.len())?;
        log::info!(
            "codex desktop question actions dispatched session={} question={} completed={}/{} presses={}",
            to.session(),
            plan.question.id,
            index + 1,
            plans.len(),
            card.presses.get()
        );
    }
    window.leave();
    recorded(source, interaction)
}

fn resolved(source: &Source, interaction: &str) -> bool {
    source().is_some_and(|s| s.resolved.contains(interaction))
}

/// Wait for Codex's own record of the answer.
fn recorded(source: &Source, interaction: &str) -> Result<(), Error> {
    let deadline = Instant::now() + record_budget();
    loop {
        if resolved(source, interaction) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(Error::UnknownOutcome(crate::display!(
                agent_errors::CODEX_QUESTION_ANSWER_NOT_RECORDED
            )));
        }
        thread::sleep(POLL);
    }
}

/// One answer in progress: the window, the question as it was asked, and
/// how many presses it has made.
struct Card<'a, W: Cards> {
    window: &'a W,
    source: &'a Source,
    asked: &'a PendingInteraction,
    cards: &'static Questions,
    presses: std::cell::Cell<usize>,
}

impl<W: Cards> Card<'_, W> {
    /// The same window, process and input generation, and the same pending
    /// question, as when the answer started.
    fn live(&self) -> Result<(), Error> {
        self.window.check()?;
        let current = (self.source)().and_then(|s| s.find(&self.asked.id).cloned());
        if !current.is_some_and(|current| questions::remaining_matches(self.asked, &current)) {
            return Err(changed());
        }
        self.window.check()
    }

    fn press(&self, control: &W::Control) -> Result<(), Error> {
        self.window.calm()?;
        self.live()?;
        // From here an abort can no longer be reported as not started.
        control_guard::delivery_attempt();
        self.window.press_control(control)?;
        self.presses.set(self.presses.get() + 1);
        Ok(())
    }

    /// The question's form, read afresh: once its opener was pressed, if
    /// the card shows it collapsed; with an enabled Submit when
    /// `require_submit`.
    fn locate(
        &self,
        question: &InteractionQuestion,
        require_submit: bool,
    ) -> Result<(Tree<W::Control>, Form), Error> {
        let mut deadline = Instant::now() + LOCATE;
        let mut opened = false;
        loop {
            let tree = self.window.question_tree()?;
            if let Some(form) = tree.ready_form(self.asked, question, self.cards, require_submit) {
                return Ok((tree, form));
            }
            if !require_submit
                && !opened
                && let Some(opener) = tree.question_opener(self.asked, question, self.cards)
            {
                // The opener only shows the reply panel; it answers nothing
                // and is pressed once.
                self.press(&tree.nodes[opener].element)?;
                opened = true;
                deadline = Instant::now() + LOCATE;
            } else if Instant::now() >= deadline {
                let why = match tree.form_for(self.asked, question, self.cards) {
                    Some(_) => "form matched; Submit not enabled".to_owned(),
                    None => tree.form_miss(self.asked, question, self.cards),
                };
                log::warn!(
                    "codex desktop question card not found question={} submit={require_submit} opened={opened} nodes={} why={why}",
                    question.id,
                    tree.nodes.len()
                );
                return Err(not_shown());
            }
            thread::sleep(POLL);
        }
    }

    /// The question's form in a new snapshot, at once: a press that changed
    /// more than its own control stops the answer.
    fn reread(&self, question: &InteractionQuestion) -> Result<(Tree<W::Control>, Form), Error> {
        let tree = self.window.question_tree()?;
        let form = tree
            .form_for(self.asked, question, self.cards)
            .ok_or_else(changed)?;
        Ok((tree, form))
    }

    /// Choose the plan's options, type its text, and press what the card
    /// takes next: Submit on the `last` question, else Next where the card
    /// pages.
    fn fill(&self, plan: &AnswerPlan, last: bool) -> Result<(), Error> {
        let (mut tree, mut form) = self.locate(&plan.question, false)?;
        if tree.answers_on_press(&form, self.cards, self.asked, plan) {
            // An optional suggestion answers when its option is pressed.
            let choice = plan
                .question
                .options
                .iter()
                .position(|o| plan.labels.contains(&o.label))
                .ok_or_else(|| {
                    Error::Invalid(crate::display!(agent_errors::OPTION_NOT_OFFERED_2))
                })?;
            let needs_submit = tree.option_needs_submit(&form, self.cards, self.asked, plan);
            self.press(&tree.nodes[form.choices[choice]].element)?;
            if needs_submit && last {
                self.submit(&plan.question)?;
            }
            return Ok(());
        }
        for (index, option) in plan.question.options.iter().enumerate() {
            let want = plan.labels.contains(&option.label);
            // Read only so as not to toggle a choice the wrong way; never
            // wait for a press to echo.
            let current = self
                .window
                .selected(&tree.nodes[form.choices[index]].element);
            if want && current != Some(true)
                || !want && current == Some(true) && plan.question.multi_select
            {
                self.press(&tree.nodes[form.choices[index]].element)?;
                (tree, form) = self.reread(&plan.question)?;
            }
        }
        if let Some(other) = form.other {
            let want = !plan.text.is_empty();
            let current = self.window.selected(&tree.nodes[other].element);
            if want && current != Some(true) || !want && current == Some(true) {
                self.press(&tree.nodes[other].element)?;
                (tree, form) = self.reread(&plan.question)?;
            }
        }
        if !plan.text.is_empty() {
            let field = form.editor.ok_or_else(|| {
                Error::Unavailable(crate::display!(
                    agent_errors::CODEX_QUESTION_ANSWER_FIELD_MISSING
                ))
            })?;
            let control = &tree.nodes[field].element;
            let value = self.window.field_value(control)?;
            if normalized(&value) != normalized(&plan.text) {
                if !native_code_send::blank(&value)
                    && !self.cards.editor_placeholders.contains(&value.trim())
                {
                    return Err(Error::Conflict(crate::display!(
                        agent_errors::CODEX_QUESTION_ANSWER_FIELD_HOLDS_TEXT
                    )));
                }
                self.window.calm()?;
                self.live()?;
                control_guard::delivery_attempt();
                self.window.write_field(control, &plan.text)?;
            }
            (tree, form) = self.reread(&plan.question)?;
        }
        if last {
            return self.submit(&plan.question);
        }
        if let Some(next) = tree.command(&form, self.cards.next) {
            self.press(&tree.nodes[next].element)
        } else if self.asked.optional
            && tree.individual_submit(&form, self.asked, &plan.question, self.cards)
        {
            self.submit(&plan.question)
        } else if self.cards.paged {
            Err(not_shown())
        } else {
            // Every question of the card shows at once; the last one's
            // Submit sends them all.
            Ok(())
        }
    }

    /// Press the card's own enabled Submit.
    fn submit(&self, question: &InteractionQuestion) -> Result<(), Error> {
        let (tree, form) = self.locate(question, true)?;
        let submit = tree
            .command(&form, self.cards.submit)
            .ok_or_else(not_shown)?;
        self.press(&tree.nodes[submit].element)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ax_engine::question::Node, questions::Snapshot};
    use muster_proto::v1::QuestionOption;
    use std::sync::{Arc, Mutex};

    const THREAD: &str = "019a0000-0000-7000-8000-000000000001";

    /// A card as the fake window shows it, by node: what each press does is
    /// decided by [`Fake::press_control`].
    #[derive(Clone, Default)]
    struct Shown {
        /// The card is collapsed behind its opener.
        collapsed: bool,
        /// Each choice's selected state, by option index.
        selected: Vec<bool>,
        other: bool,
        field: String,
        /// Submit is enabled only once something is chosen.
        submitted: bool,
        /// Who answered: the record Codex writes.
        resolved: bool,
    }

    struct Fake {
        question: PendingInteraction,
        link: String,
        state: Arc<Mutex<Shown>>,
        presses: Mutex<Vec<&'static str>>,
        writes: Mutex<Vec<String>>,
        /// Codex records the answer when Submit is pressed (or an optional
        /// suggestion is chosen).
        records: bool,
        /// Someone answers the question elsewhere while Muster waits for a
        /// pause.
        answered_meanwhile: bool,
        /// The window was let go of.
        left: Mutex<bool>,
    }

    /// Node identities in the fake tree.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Id {
        Root,
        Card,
        Prompt,
        Opener,
        Choice(usize),
        Other,
        Field,
        Submit,
        Composer,
    }

    fn node(
        element: Id,
        parent: Option<usize>,
        role: &str,
        label: &str,
        enabled: bool,
    ) -> Node<Id> {
        Node {
            element,
            parent,
            role: role.into(),
            labels: if label.is_empty() {
                Vec::new()
            } else {
                vec![label.into()]
            },
            enabled,
            composer: element == Id::Composer,
            collapsed: false,
        }
    }

    impl native_code_send::Window for Fake {
        type Editor = ();
        type Submit = ();
        fn check(&self) -> Result<(), Error> {
            Ok(())
        }
        fn navigate(&self, _: &str) -> Result<(), Error> {
            Ok(())
        }
        fn thread_link(&self) -> Result<String, Error> {
            Ok(self.link.clone())
        }
        fn editor(&self) -> Result<((), String), Error> {
            unreachable!()
        }
        fn write(&self, _: &(), _: &str) -> Result<(), Error> {
            unreachable!()
        }
        fn clear(&self, _: &(), _: &str) -> Result<(), Error> {
            unreachable!()
        }
        fn submit_control(&self, _: &(), _: &str) -> Result<(), Error> {
            unreachable!()
        }
        fn press(&self, _: &()) -> Result<(), Error> {
            unreachable!()
        }
    }

    impl Cards for Fake {
        type Control = Id;
        fn question_tree(&self) -> Result<Tree<Id>, Error> {
            let shown = self.state.lock().unwrap().clone();
            let q = &self.question.questions[0];
            let mut nodes = vec![
                node(Id::Root, None, "AXWebArea", "", true),
                node(Id::Card, Some(0), "AXGroup", "", true),
                node(Id::Prompt, Some(1), "AXStaticText", &q.prompt, true),
            ];
            if shown.submitted {
                nodes.push(node(
                    Id::Composer,
                    Some(0),
                    "AXTextArea",
                    "Ask anything",
                    true,
                ));
                return Ok(Tree { nodes });
            }
            if shown.collapsed {
                nodes.push(node(
                    Id::Opener,
                    Some(1),
                    "AXButton",
                    "Answer question",
                    true,
                ));
            } else {
                for (i, option) in q.options.iter().enumerate() {
                    nodes.push(node(
                        Id::Choice(i),
                        Some(1),
                        "AXRadioButton",
                        &option.label,
                        true,
                    ));
                }
                if q.allow_text {
                    nodes.push(node(Id::Other, Some(1), "AXRadioButton", "Other", true));
                    nodes.push(node(Id::Field, Some(1), "AXTextArea", "Reply…", true));
                }
                let chosen = shown.selected.iter().any(|s| *s) || shown.other;
                nodes.push(node(Id::Submit, Some(1), "AXButton", "Submit", chosen));
            }
            nodes.push(node(
                Id::Composer,
                Some(0),
                "AXTextArea",
                "Ask anything",
                true,
            ));
            Ok(Tree { nodes })
        }
        fn selected(&self, control: &Id) -> Option<bool> {
            let shown = self.state.lock().unwrap();
            match control {
                Id::Choice(i) => shown.selected.get(*i).copied(),
                Id::Other => Some(shown.other),
                _ => None,
            }
        }
        fn press_control(&self, control: &Id) -> Result<(), Error> {
            let mut shown = self.state.lock().unwrap();
            let name = match control {
                Id::Opener => {
                    shown.collapsed = false;
                    "opener"
                }
                Id::Choice(i) => {
                    shown.selected.iter_mut().for_each(|s| *s = false);
                    shown.other = false;
                    shown.selected[*i] = true;
                    if self.question.optional && self.records {
                        shown.resolved = true;
                    }
                    "choice"
                }
                Id::Other => {
                    shown.selected.iter_mut().for_each(|s| *s = false);
                    shown.other = true;
                    "other"
                }
                Id::Submit => {
                    shown.submitted = true;
                    shown.resolved = self.records;
                    "submit"
                }
                other => panic!("pressed {other:?}"),
            };
            self.presses.lock().unwrap().push(name);
            Ok(())
        }
        fn field_value(&self, _: &Id) -> Result<String, Error> {
            Ok(self.state.lock().unwrap().field.clone())
        }
        fn write_field(&self, _: &Id, text: &str) -> Result<(), Error> {
            self.writes.lock().unwrap().push(text.into());
            self.state.lock().unwrap().field = text.into();
            Ok(())
        }
        fn calm(&self) -> Result<(), Error> {
            if self.answered_meanwhile {
                self.state.lock().unwrap().resolved = true;
            }
            Ok(())
        }
        fn leave(&self) {
            *self.left.lock().unwrap() = true;
        }
    }

    fn question(optional: bool, allow_text: bool) -> PendingInteraction {
        PendingInteraction {
            id: "call-1".into(),
            session: THREAD.into(),
            kind: "question".into(),
            optional,
            questions: vec![InteractionQuestion {
                id: "q0".into(),
                prompt: "Which synthetic option?".into(),
                options: ["Alpha", "Beta"]
                    .iter()
                    .enumerate()
                    .map(|(i, label)| QuestionOption {
                        id: i.to_string(),
                        label: (*label).into(),
                        ..Default::default()
                    })
                    .collect(),
                allow_text,
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn fake(question: PendingInteraction) -> Fake {
        let options = question.questions[0].options.len();
        Fake {
            state: Arc::new(Mutex::new(Shown {
                selected: vec![false; options],
                ..Default::default()
            })),
            question,
            link: format!("codex://threads/{THREAD}"),
            presses: Mutex::default(),
            writes: Mutex::default(),
            records: true,
            answered_meanwhile: false,
            left: Mutex::default(),
        }
    }

    /// The rollout as the fake window's state says Codex wrote it.
    fn source(fake: &Fake) -> Source {
        let state = fake.state.clone();
        let question = fake.question.clone();
        Arc::new(move || {
            let resolved = state.lock().unwrap().resolved;
            Some(Snapshot {
                complete: true,
                pending: (!resolved).then(|| question.clone()),
                resolved: if resolved {
                    [question.id.clone()].into()
                } else {
                    Default::default()
                },
                ..Default::default()
            })
        })
    }

    fn answer_with(fake: &Fake, answer: QuestionAnswer) -> Result<(), Error> {
        let guard = WriteGuard::default();
        let to = Conversation::within(&crate::profile::CODEX_APP, THREAD, None).unwrap();
        super::answer(fake, &to, "call-1", &[answer], &source(fake), &guard)
    }

    fn choose(option: &str) -> QuestionAnswer {
        QuestionAnswer {
            question_id: "q0".into(),
            option_ids: vec![option.into()],
            ..Default::default()
        }
    }

    #[test]
    fn a_required_choice_is_selected_then_submitted_and_waits_for_codex() {
        let fake = fake(question(false, false));
        answer_with(&fake, choose("1")).unwrap();
        assert_eq!(*fake.presses.lock().unwrap(), ["choice", "submit"]);
        assert_eq!(fake.state.lock().unwrap().selected, [false, true]);
    }

    #[test]
    fn a_question_answered_while_muster_waits_for_a_pause_gets_no_press() {
        let mut fake = fake(question(false, false));
        fake.answered_meanwhile = true;
        assert!(matches!(
            answer_with(&fake, choose("1")),
            Err(Error::Conflict(_))
        ));
        assert!(fake.presses.lock().unwrap().is_empty());
    }

    #[test]
    fn the_window_is_let_go_of_before_codex_records_the_answer() {
        let mut fake = fake(question(false, false));
        fake.records = false;
        assert!(matches!(
            answer_with(&fake, choose("1")),
            Err(Error::UnknownOutcome(_))
        ));
        assert!(*fake.left.lock().unwrap());
    }

    #[test]
    fn an_optional_suggestion_answers_on_its_own_press() {
        let mut fake = fake(question(true, false));
        fake.state.lock().unwrap().collapsed = true;
        answer_with(&fake, choose("0")).unwrap();
        // The opener shows the card once; the option answers it.
        assert_eq!(*fake.presses.lock().unwrap(), ["opener", "choice"]);
        fake.records = false;
        *fake.state.lock().unwrap() = Shown {
            selected: vec![false; 2],
            ..Default::default()
        };
        fake.presses.lock().unwrap().clear();
        assert!(matches!(
            answer_with(&fake, choose("0")),
            Err(Error::UnknownOutcome(_))
        ));
    }

    #[test]
    fn free_text_chooses_other_types_into_the_empty_field_and_submits() {
        let fake = fake(question(false, true));
        fake.state.lock().unwrap().field = "Reply…".into();
        let text = QuestionAnswer {
            question_id: "q0".into(),
            text: "A synthetic answer".into(),
            ..Default::default()
        };
        answer_with(&fake, text).unwrap();
        assert_eq!(*fake.presses.lock().unwrap(), ["other", "submit"]);
        assert_eq!(*fake.writes.lock().unwrap(), ["A synthetic answer"]);
    }

    #[test]
    fn a_field_holding_other_text_is_left_and_nothing_is_submitted() {
        let fake = fake(question(false, true));
        fake.state.lock().unwrap().field = "Someone's own words".into();
        let text = QuestionAnswer {
            question_id: "q0".into(),
            text: "A synthetic answer".into(),
            ..Default::default()
        };
        assert!(matches!(answer_with(&fake, text), Err(Error::Conflict(_))));
        assert!(fake.writes.lock().unwrap().is_empty());
        assert!(!fake.presses.lock().unwrap().contains(&"submit"));
        assert_eq!(fake.state.lock().unwrap().field, "Someone's own words");
    }

    #[test]
    fn another_thread_or_a_settled_question_presses_nothing() {
        let mut other = fake(question(false, false));
        other.link = "codex://threads/019a0000-0000-7000-8000-000000000002".into();
        assert!(matches!(
            answer_with(&other, choose("0")),
            Err(Error::Conflict(_))
        ));
        assert!(other.presses.lock().unwrap().is_empty());

        let settled = fake(question(false, false));
        settled.state.lock().unwrap().resolved = true;
        assert!(matches!(
            answer_with(&settled, choose("0")),
            Err(Error::NotFound(_))
        ));
        assert!(settled.presses.lock().unwrap().is_empty());
    }

    #[test]
    fn a_card_that_never_shows_stops_without_a_press() {
        let fake = fake(question(false, false));
        // Required questions have no opener: a collapsed card is not found.
        fake.state.lock().unwrap().collapsed = true;
        assert!(matches!(
            answer_with(&fake, choose("0")),
            Err(Error::Unavailable(_))
        ));
        assert!(fake.presses.lock().unwrap().is_empty());
    }
}
