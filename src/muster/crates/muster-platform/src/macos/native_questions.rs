//! Native question form adapter. The transcript supplies the exact questions;
//! Only the verified session can receive a card press or a plain wrap-up reply.
use super::*;
use muster_agent::ax_engine::question::{self, Form};
use muster_agent::questions::{AnswerPlan, remaining_matches, validate};
use muster_proto::v1::{InteractionQuestion, QuestionAnswer};
use std::time::Instant;

pub(super) fn pending_question(
    snapshot: Option<&muster_agent::questions::Snapshot>,
    previous: Option<&PendingInteraction>,
) -> Option<PendingInteraction> {
    snapshot.and_then(|s| s.pending.clone()).or_else(|| {
        previous
            .filter(|q| {
                q.kind == "question"
                    && !snapshot.is_some_and(|s| {
                        s.resolved.contains(&q.id)
                            || s.retired.contains(&q.id)
                            || s.complete && s.find(&q.id).is_none()
                    })
            })
            .cloned()
    })
}

pub(super) fn update_question(
    previous: &mut Option<PendingInteraction>,
    current: Option<PendingInteraction>,
    events: &mut Vec<ControllerEvent>,
) {
    if *previous == current {
        return;
    }
    if let Some(old) = previous.take()
        && current.as_ref().is_none_or(|q| q.id != old.id)
    {
        events.push(ControllerEvent::Resolved {
            interaction: old.id,
        });
    }
    *previous = current.clone();
    if let Some(question) = current {
        events.push(ControllerEvent::Interaction(question));
    }
}

pub(super) fn update_snapshot(
    previous: &mut Option<PendingInteraction>,
    current: Option<PendingInteraction>,
    snapshot: Option<&muster_agent::questions::Snapshot>,
    events: &mut Vec<ControllerEvent>,
) {
    let mut changes = Vec::new();
    update_question(previous, current, &mut changes);
    events.extend(changes.into_iter().filter(|e| !matches!(e, ControllerEvent::Resolved { interaction } if snapshot.is_some_and(|s| s.find(interaction).is_some()))));
}

pub(super) fn update_additional(
    previous: &mut Vec<PendingInteraction>,
    snapshot: Option<&muster_agent::questions::Snapshot>,
    events: &mut Vec<ControllerEvent>,
) {
    let Some(snapshot) = snapshot else {
        return;
    };
    previous.retain(|q| {
        if snapshot.retired.contains(&q.id)
            || snapshot.resolved.contains(&q.id)
            || snapshot.complete && snapshot.find(&q.id).is_none()
        {
            events.push(ControllerEvent::Resolved {
                interaction: q.id.clone(),
            });
            false
        } else {
            true
        }
    });
    for q in &snapshot.additional {
        if let Some(old) = previous.iter_mut().find(|old| old.id == q.id) {
            if old != q || events.iter().any(|e| matches!(e, ControllerEvent::Resolved { interaction } if interaction == &q.id)) { *old = q.clone(); events.push(ControllerEvent::Interaction(q.clone())); }
        } else {
            previous.push(q.clone());
            events.push(ControllerEvent::Interaction(q.clone()));
        }
    }
    // A previously secondary question can become the primary one.
    previous.retain(|q| snapshot.pending.as_ref().is_none_or(|p| p.id != q.id));
}

/// The app's question cards. An app without them has no question source
/// either, so its empty sets are never consulted.
fn cards(profile: &AppProfile) -> &'static muster_agent::profile::Questions {
    const NONE: muster_agent::profile::Questions = muster_agent::profile::Questions {
        recommended_suffix: None,
        choice_description: false,
        skip: &[],
        editor_placeholders: &[],
        open: &[],
        submit: &[],
        commands_via_focused_space: false,
        next: &[],
        back: &[],
        other: &[],
        paged: false,
        refresh_renderer: false,
        button_choices: false,
        immediate_suggestions: false,
    };
    profile.controls().questions.as_ref().unwrap_or(&NONE)
}

type Tree = question::Tree<Element>;
enum FilledQuestion {
    Immediate { needs_submit: bool },
    Form(Tree, Form),
}
/// A question form's own command button.
#[derive(Clone, Copy)]
enum QuestionCommand {
    Submit,
    Next,
    Back,
}
impl QuestionCommand {
    fn labels(self, cards: &'static muster_agent::profile::Questions) -> &'static [&'static str] {
        match self {
            Self::Submit => cards.submit,
            Self::Next => cards.next,
            Self::Back => cards.back,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Submit => "Submit",
            Self::Next => "Next",
            Self::Back => "Back",
        }
    }
    fn log_name(self) -> &'static str {
        match self {
            Self::Submit => "submit",
            Self::Next => "next",
            Self::Back => "back",
        }
    }
}
// Preserve the distinction between a provider not supplying an optional focus
// attribute and an AX transport/proxy failure. The latter cannot authorize input.
fn submit_application_focus(
    observed: Result<bool, ax::AXError>,
) -> muster_agent::questions::SubmitApplicationFocus {
    use muster_agent::questions::SubmitApplicationFocus;
    match observed {
        Ok(true) => SubmitApplicationFocus::Matching,
        Ok(false) => SubmitApplicationFocus::Different,
        Err(-25205 | -25212) => SubmitApplicationFocus::NotSupplied,
        Err(_) => SubmitApplicationFocus::Failed,
    }
}

/// The conversation's web area as a question form is looked for in it:
/// one capture, read with `Reading::Form` under the form plan, and the
/// element of each node for the presses (ADR 0006 plan 6.2). The panels
/// hold no question form, and one file open in Claude's side panel filled
/// the node limit (ADR 0006). Proposals, wrap-ups and earlier questions
/// are in the transcript, which is read.
///
/// Electron replaces a card's elements while it turns a page, and a walk
/// that meets one of them stops there. Such a walk is taken again under the
/// rule of every scan (`repeat_scan`); one that ends at the node or time
/// limit is not.
fn read_tree(root: &Element, profile: &AppProfile) -> Result<Tree, Error> {
    use muster_agent::ax_engine::host::{AxHost, Reading};
    use muster_agent::native_scan::{SCAN_RETRY_PAUSE, repeat_scan};
    let controls = profile.controls();
    let mut host = super::super::ax_capture::LiveHost::new(root.clone());
    let mut attempts = 0;
    loop {
        attempts += 1;
        let mut plan = muster_agent::ax_engine::plan::form(controls);
        let Ok(capture) = host.capture(None, Reading::Form, ax::WALK_BUDGET, &mut plan) else {
            break;
        };
        let tree = Tree::of(&capture, controls, |index| {
            host.element(capture.node_ref(index)?).cloned()
        });
        if let Some(tree) = tree {
            return Ok(tree);
        }
        log::info!(
            "AX question tree incomplete: nodes={} stop={} walk_ms={} attempt={attempts}",
            capture.tree.nodes.len(),
            capture
                .stop
                .map_or_else(|| "none".to_owned(), |stop| stop.describe()),
            host.elapsed_of(&capture).as_millis()
        );
        host.release(&capture);
        if !capture.stop.is_some_and(|stop| repeat_scan(stop, attempts)) {
            break;
        }
        std::thread::sleep(SCAN_RETRY_PAUSE);
    }
    // An incomplete walk that a later one made up for logs its attempt
    // only; this line is the refusal.
    log::warn!("AX question tree refused: attempts={attempts}");
    Err(Error::Unavailable(
        "The question accessibility tree is incomplete; try again".into(),
    ))
}

fn numeric_value(element: &Element) -> Option<i64> {
    use core_foundation::number::CFNumber;
    element
        .attribute("AXValue")?
        .downcast::<CFNumber>()?
        .to_i64()
}

fn selection_state(
    value: Option<bool>,
    number: Option<i64>,
    selected: Option<bool>,
) -> Option<bool> {
    // AXSelected describes selection of an accessibility element, not a
    // checkbox's checked state. Electron checkboxes can expose it as false
    // while AXValue is 1. Prefer the control value, and never treat a mixed
    // checkbox (2) as a confirmed answer.
    if let Some(value) = value {
        return Some(value);
    }
    match number {
        Some(0) => Some(false),
        Some(1) => Some(true),
        Some(_) => None,
        None => selected,
    }
}

fn selected(element: &Element) -> Option<bool> {
    selection_state(
        element.bool("AXValue"),
        numeric_value(element),
        element.bool("AXSelected"),
    )
}

impl NativeAppController {
    pub(super) fn inspect_question_form(&self) -> Result<String, Error> {
        let started = Instant::now();
        let initial = self.question_snapshot()?;
        let pending = (self.question_source)()
            .and_then(|s| s.pending)
            .ok_or_else(|| Error::NotFound("No pending native question".into()))?;
        let generation = self.input_generation();
        let mut history_pages = 0;
        if let Some(question) = pending.questions.first() {
            for _ in 0..3 {
                let tree = self.fresh_question_tree(&pending, generation)?;
                if tree
                    .form_for(&pending, question, cards(self.profile))
                    .is_some()
                {
                    break;
                }
                let Some(button) = tree.earlier_messages(question) else {
                    break;
                };
                self.check_question_control(&pending, generation, &tree.nodes[button].element)?;
                tree.nodes[button].element.press().map_err(|code| {
                    Error::Unavailable(format!("Load earlier messages failed ({code})").into())
                })?;
                history_pages += 1;
                std::thread::sleep(Duration::from_millis(150));
            }
        }
        while started.elapsed() < Duration::from_secs(5) {
            muster_agent::control_guard::check()?;
            std::thread::sleep(Duration::from_millis(100));
        }
        let mut final_snapshot = self.question_snapshot()?;
        final_snapshot["initial_forms"] = initial["forms"].clone();
        final_snapshot["observed_for_ms"] = serde_json::json!(started.elapsed().as_millis());
        final_snapshot["history_pages_loaded"] = serde_json::json!(history_pages);
        Ok(final_snapshot.to_string())
    }

    fn question_snapshot(&self) -> Result<serde_json::Value, Error> {
        muster_agent::control_guard::check()?;
        self.check_identity()?;
        let pending = (self.question_source)()
            .and_then(|s| s.pending)
            .ok_or_else(|| Error::NotFound("No pending native question".into()))?;
        let web = self.surface.lock().unwrap().web_area.clone();
        if !self.operation_root()?.contains(&web) {
            return Err(Error::Unavailable("Question is no longer visible".into()));
        }
        let renderer_query = cards(self.profile).refresh_renderer && self.app.query_renderer(&web);
        let tree = read_tree(&web, self.profile)?;
        let forms: Vec<_> = pending.questions.iter().map(|q| {
            match tree.form_for(&pending, q, cards(self.profile)) {
                Some(form) => serde_json::json!({
                    "question": q.id, "matched": true, "multi_select": q.multi_select,
                    "choices": form.choices.iter().map(|&i| serde_json::json!({
                        "role": tree.nodes[i].role,
                        "selected": selected(&tree.nodes[i].element),
                        "ax_selected": tree.nodes[i].element.bool("AXSelected"),
                        "ax_value_bool": tree.nodes[i].element.bool("AXValue"),
                        "ax_value_number": numeric_value(&tree.nodes[i].element),
                        "enabled": tree.nodes[i].element.bool("AXEnabled")
                    })).collect::<Vec<_>>(),
                    "custom_editor": form.editor.is_some(), "other": form.other.is_some(),
                    "submit_visible": tree.command_control(&form, cards(self.profile).submit, false).is_some(),
                    "submit_enabled": tree.command(&form, cards(self.profile).submit).is_some()
                }),
                None => serde_json::json!({"question": q.id, "matched": false, "miss": tree.form_miss(&pending, q, cards(self.profile))})
            }
        }).collect();
        let application_focus = self.app.element("AXFocusedUIElement");
        let nodes: Vec<_> = tree.nodes.iter().enumerate().map(|(id, n)| serde_json::json!({
            "id": id, "parent": n.parent, "role": n.role,
            "labels": n.labels.iter().map(|s| s.chars().take(400).collect::<String>()).collect::<Vec<_>>(),
            "enabled": n.enabled, "composer": n.composer,
            "selected": selected(&n.element),
            "focused": n.element.bool("AXFocused"),
            "application_focus_matches": application_focus.as_ref() == Some(&n.element),
        })).collect();
        Ok(
            serde_json::json!({"session": self.session, "interaction": pending.id, "forms": forms, "nodes": nodes, "read_only": true, "renderer_query": renderer_query}),
        )
    }

    fn question_guard(
        &self,
        expected: &PendingInteraction,
        generation: u64,
    ) -> Result<Element, Error> {
        muster_agent::control_guard::check()?;
        self.check_identity()?;
        if self.input_generation() != generation {
            return Err(Error::Conflict(
                "Local input changed; question submission stopped".into(),
            ));
        }
        if !(self.question_source)()
            .and_then(|s| s.find(&expected.id).cloned())
            .is_some_and(|current| remaining_matches(expected, &current))
        {
            return Err(Error::Conflict(
                "The question was answered or changed in the native app".into(),
            ));
        }
        let web = self.surface.lock().unwrap().web_area.clone();
        if (self.resolver)(&WebAreaKey::of(&web)).as_deref() != Some(self.session.as_str())
            || !self.operation_root()?.contains(&web)
        {
            return Err(Error::Unavailable(
                "Question view is no longer the selected session".into(),
            ));
        }
        Ok(web)
    }
    fn check_question_control(
        &self,
        expected: &PendingInteraction,
        generation: u64,
        element: &Element,
    ) -> Result<(), Error> {
        let web = self.question_guard(expected, generation)?;
        if !web.contains(element) || !element.bool("AXEnabled").unwrap_or(false) {
            return Err(Error::Unavailable(
                "The question control changed; nothing was submitted".into(),
            ));
        }
        Ok(())
    }
    fn press_question(
        &self,
        expected: &PendingInteraction,
        generation: u64,
        element: &Element,
    ) -> Result<(), Error> {
        self.check_question_control(expected, generation, element)?;
        // Conservative: any question press may be the one that answers.
        muster_agent::control_guard::delivery_attempt();
        self.question_writes
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        element
            .press()
            .map_err(|code| Error::Unavailable(format!("Question AX press failed ({code})").into()))
    }
    fn fresh_question_tree(
        &self,
        pending: &PendingInteraction,
        generation: u64,
    ) -> Result<Tree, Error> {
        let started = Instant::now();
        self.question_guard(pending, generation)?;
        let guard_ms = started.elapsed().as_millis();
        // A valid composer/session identity does not imply that the retained
        // web-area proxy contains the current paginated form. Re-resolve from
        // a new application proxy, just as a new diagnostic inspection does.
        // This is read-only discovery of the same session, never a tab switch
        // or another press of the answer control.
        let fresh = self.fresh_surface()?;
        let surface_ms = started.elapsed().as_millis();
        self.question_guard(pending, generation)?;
        let recheck_ms = started.elapsed().as_millis();
        let tree = read_tree(&fresh.web_area, self.profile)?;
        log::info!(
            "AX question tree: session={} nodes={} guard_ms={guard_ms} surface_ms={} recheck_ms={} read_ms={} total_ms={}",
            self.session,
            tree.nodes.len(),
            surface_ms - guard_ms,
            recheck_ms - surface_ms,
            started.elapsed().as_millis() - recheck_ms,
            started.elapsed().as_millis()
        );
        *self.surface.lock().unwrap() = fresh;
        Ok(tree)
    }

    async fn locate_submit(
        &self,
        pending: &PendingInteraction,
        generation: u64,
        question: &InteractionQuestion,
    ) -> Result<(Tree, Form), Error> {
        let (tree, form) = self
            .locate_controls(pending, generation, question, true)
            .await?;
        Ok((
            tree,
            form.ok_or_else(|| Error::Unavailable("The submit control is missing".into()))?,
        ))
    }

    async fn locate_controls(
        &self,
        pending: &PendingInteraction,
        generation: u64,
        question: &InteractionQuestion,
        require_submit: bool,
    ) -> Result<(Tree, Option<Form>), Error> {
        let mut nodes = 0;
        let result = self
            .wait_for_controls(pending, generation, question, require_submit, &mut nodes)
            .await;
        let Err(error @ Error::Unavailable(_)) = result else {
            return result.map(|(tree, form)| (tree, Some(form)));
        };
        self.question_guard(pending, generation)?;
        let Some(tool) = self.recover_view(Stage::Question, generation, nodes).await else {
            return Err(error);
        };
        // Never re-enter the opener, page navigation or previous answers.
        let tree = self.fresh_question_tree(pending, generation)?;
        self.question_guard(pending, generation)?;
        let form = if tool == Tool::Form {
            tree.recovered_form(pending, question, cards(self.profile), require_submit)
        } else {
            tree.ready_form(pending, question, cards(self.profile), require_submit)
        };
        match form {
            Some(form) => Ok((tree, Some(form))),
            None if !require_submit
                && tool == Tool::Form
                && self.profile.controls().pages.code
                    == Some(muster_agent::profile::CodePage::DesktopId)
                && muster_agent::claude_cards::is_wrap(pending) =>
            {
                Ok((tree, None))
            }
            None => Err(error),
        }
    }

    async fn wait_for_controls(
        &self,
        pending: &PendingInteraction,
        generation: u64,
        question: &InteractionQuestion,
        require_submit: bool,
        nodes: &mut usize,
    ) -> Result<(Tree, Form), Error> {
        let mut step = Step::new(
            if require_submit {
                "question submit ready"
            } else {
                "locate question panel"
            },
            Duration::from_secs(3),
        );
        let mut opened = false;
        let mut history_pages = 0;
        let mut last: Option<Tree> = None;
        loop {
            if let Some(tree) = &last {
                self.controls_step(&step, tree, pending, question, require_submit)?;
            }
            step.check()?;
            let tree = self.fresh_question_tree(pending, generation)?;
            *nodes = tree.nodes.len();
            self.controls_step(&step, &tree, pending, question, require_submit)?;
            let matched_at = Instant::now();
            let form = tree.ready_form(pending, question, cards(self.profile), require_submit);
            log::info!(
                "AX question match: session={} question={} submit={} matched={} nodes={} match_ms={} step_ms={}",
                self.session,
                question.id,
                require_submit,
                form.is_some(),
                tree.nodes.len(),
                matched_at.elapsed().as_millis(),
                step.elapsed().as_millis()
            );
            self.controls_step(&step, &tree, pending, question, require_submit)?;
            if let Some(form) = form {
                log::info!(
                    "AX question controls ready: session={} question={} submit={} elapsed_ms={}",
                    self.session,
                    question.id,
                    require_submit,
                    step.elapsed().as_millis()
                );
                return Ok((tree, form));
            }
            if !require_submit
                && !opened
                && let Some(button) = tree.question_opener(pending, question, cards(self.profile))
            {
                let element = &tree.nodes[button].element;
                self.check_question_control(pending, generation, element)?;
                // This profile-defined action only opens the reply panel. It
                // does not deliver an answer, and is never retried in this wait.
                opened = true;
                element.press().map_err(|code| {
                    Error::Unavailable(format!("Question panel AX press failed ({code})").into())
                })?;
                // Waiting for the expanded controls is a new step. Locating
                // and pressing the opener must not consume this budget.
                step = Step::new("expanded question controls", Duration::from_secs(3));
                log::info!(
                    "AX question panel opened: session={} question={}",
                    self.session,
                    question.id
                );
            }
            if !require_submit
                && !opened
                && history_pages < 3
                && let Some(button) = tree.earlier_messages(question)
            {
                self.check_question_control(pending, generation, &tree.nodes[button].element)?;
                tree.nodes[button].element.press().map_err(|code| {
                    Error::Unavailable(
                        format!("Load earlier messages failed ({code}); no answer submitted")
                            .into(),
                    )
                })?;
                history_pages += 1;
                step = Step::new("load earlier question controls", Duration::from_secs(3));
                log::info!(
                    "AX question history loaded: session={} question={} page={history_pages}",
                    self.session,
                    question.id
                );
                last = Some(tree);
                tokio::time::sleep(Duration::from_millis(150)).await;
                continue;
            }
            self.controls_step(&step, &tree, pending, question, require_submit)?;
            // Ordinary attribute polling can keep returning Chromium's old
            // browser-side AX cache while covered. Ask the renderer a read-only
            // geometry question, then let its asynchronous update arrive. Never
            // repeat the preceding option press or relax the live guard.
            if cards(self.profile).refresh_renderer {
                let web = self.question_guard(pending, generation)?;
                let queried = self.app.query_renderer(&web);
                log::info!(
                    "AX question renderer query: session={} question={} accepted={queried}",
                    self.session,
                    question.id
                );
            }
            last = Some(tree);
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// `step.check()` for a controls wait, saying first why the latest tree
    /// did not offer the controls. Content-free: counts and roles, never text.
    fn controls_step(
        &self,
        step: &Step,
        tree: &Tree,
        pending: &PendingInteraction,
        question: &InteractionQuestion,
        require_submit: bool,
    ) -> Result<(), Error> {
        if step.expired() {
            let visible: Vec<_> = pending
                .questions
                .iter()
                .filter(|q| tree.form_for(pending, q, cards(self.profile)).is_some())
                .map(|q| q.id.as_str())
                .collect();
            let why = match tree.form_for(pending, question, cards(self.profile)) {
                Some(_) => "form matched; submit control not ready".to_owned(),
                None => tree.form_miss(pending, question, cards(self.profile)),
            };
            log::warn!(
                "AX question controls timeout: session={} question={} submit={} visible={visible:?} why={why}",
                self.session,
                question.id,
                require_submit
            );
        }
        step.check()
    }
    async fn first_question_page(
        &self,
        pending: &PendingInteraction,
        generation: u64,
    ) -> Result<(), Error> {
        let mut expected = None;
        loop {
            let (tree, index, form) = muster_agent::questions::wait_for_page(
                pending,
                cards(self.profile),
                expected,
                || self.fresh_question_tree(pending, generation),
                || {
                    let web = self.question_guard(pending, generation)?;
                    self.app.query_renderer(&web);
                    Ok(())
                },
            )
            .await?;
            let Some(previous) = index.checked_sub(1) else {
                return Ok(());
            };
            log::info!(
                "AX question back: session={} from={} to={}",
                self.session,
                index,
                previous
            );
            self.activate_question_command(
                pending,
                generation,
                &pending.questions[index],
                &tree,
                &form,
                QuestionCommand::Back,
            )?;
            // A stale capture of this page cannot authorize another press.
            expected = Some(previous);
        }
    }

    async fn fill_question(
        &self,
        pending: &PendingInteraction,
        generation: u64,
        plan: &AnswerPlan,
    ) -> Result<FilledQuestion, Error> {
        // Locate each requested question. This is admission for the next
        // action, not a selected-value or provider-receipt confirmation.
        tokio::time::sleep(Duration::from_millis(200)).await;
        let (mut tree, form) = self
            .locate_controls(pending, generation, &plan.question, false)
            .await?;
        let Some(mut form) = form else {
            // First page of one plain wrap-up only. An action or a partially
            // visible card still requires its own unique native control.
            let reply = tree
                .missing_wrap_reply(pending, plan, cards(self.profile))
                .ok_or_else(|| {
                    Error::Unavailable(
                        "Claude's reply controls are missing or ambiguous; nothing was submitted"
                            .into(),
                    )
                })?;
            self.question_guard(pending, generation)?;
            if !muster_agent::control_guard::current_delivery().is_some_and(|d| d.not_started()) {
                return Err(Error::Conflict(
                    "Cannot verify the original submission state".into(),
                ));
            }
            log::info!("ax_recovery provider=claude stage=Question route=wrap_reply");
            Box::pin(self.send_prompt_locked(reply, Some(pending), Draft::Keep, Some(generation)))
                .await?;
            return Ok(FilledQuestion::Immediate {
                needs_submit: false,
            });
        };
        if tree.answers_on_press(&form, cards(self.profile), pending, plan) {
            let choice = plan
                .question
                .options
                .iter()
                .position(|o| plan.labels.contains(&o.label))
                .ok_or_else(|| Error::Invalid("The selected option is not offered".into()))?;
            log::info!(
                "AX question dispatch: session={} question={} option={} immediate=true",
                self.session,
                plan.question.id,
                choice
            );
            self.press_question(
                pending,
                generation,
                &tree.nodes[form.choices[choice]].element,
            )?;
            return Ok(FilledQuestion::Immediate {
                needs_submit: tree.option_needs_submit(&form, cards(self.profile), pending, plan),
            });
        }
        for (index, option) in plan.question.options.iter().enumerate() {
            let want = plan.labels.contains(&option.label);
            // Read the current control only to avoid toggling an existing
            // checkbox in the wrong direction. Never wait for post-click echo.
            let current = selected(&tree.nodes[form.choices[index]].element);
            if want && current != Some(true)
                || !want && current == Some(true) && plan.question.multi_select
            {
                self.press_question(
                    pending,
                    generation,
                    &tree.nodes[form.choices[index]].element,
                )?;
                tree = self.fresh_question_tree(pending, generation)?;
                form = tree
                    .form_for(pending, &plan.question, cards(self.profile))
                    .ok_or_else(|| {
                        Error::Unavailable(
                            "Question controls changed before the remaining actions".into(),
                        )
                    })?;
            }
        }
        if let Some(other) = form.other {
            let want = !plan.text.is_empty();
            let current = selected(&tree.nodes[other].element);
            if want && current != Some(true) || !want && current == Some(true) {
                self.press_question(pending, generation, &tree.nodes[other].element)?;
            }
        }
        if !plan.text.is_empty()
            && let Some(element) = self
                .empty_question_editor(pending, generation, &plan.question, &plan.text)
                .await?
        {
            self.check_question_control(pending, generation, &element)?;
            muster_agent::control_guard::delivery_attempt();
            self.question_writes
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            element.set_string("AXValue", &plan.text).map_err(|code| {
                Error::Unavailable(format!("Question text input failed ({code})").into())
            })?;
        }
        tree = self.fresh_question_tree(pending, generation)?;
        form = tree
            .form_for(pending, &plan.question, cards(self.profile))
            .ok_or_else(|| {
                Error::Unavailable("Question controls changed before the page action".into())
            })?;
        Ok(FilledQuestion::Form(tree, form))
    }

    /// Return a freshly bound empty editor, or None for an exact existing answer.
    /// Never carry a proxy across a clear or asynchronous wait.
    async fn empty_question_editor(
        &self,
        pending: &PendingInteraction,
        generation: u64,
        question: &InteractionQuestion,
        text: &str,
    ) -> Result<Option<Element>, Error> {
        use muster_agent::native_send::{
            CLEAR_DEADLINE, QuestionEditor, QuestionEditorWait, QuestionPreparation,
        };
        let step = Step::new("question answer field preparation", CLEAR_DEADLINE);
        let mut wait = QuestionEditorWait::for_question(self.profile, pending, question);
        let mut previous: Option<Element> = None;
        loop {
            step.check()?;
            let tree = self.fresh_question_tree(pending, generation)?;
            let form = tree
                .form_for(pending, question, cards(self.profile))
                .ok_or_else(|| {
                    Error::Unavailable(
                        "The exact question form changed; nothing was submitted".into(),
                    )
                })?;
            let editor = form.editor.ok_or_else(|| {
                Error::Unavailable("The question's custom answer field is not visible".into())
            })?;
            let element = &tree.nodes[editor].element;
            self.check_question_control(pending, generation, element)?;
            let value = element.string("AXValue");
            let placeholder = element.string("AXPlaceholderValue");
            let characters = element.number("AXNumberOfCharacters");
            let submit_enabled = tree
                .command_control(&form, cards(self.profile).submit, false)
                .and_then(|i| tree.nodes[i].element.bool("AXEnabled"));
            let selected_range = element.range("AXSelectedTextRange");
            let decision = wait.observe_question(
                step.elapsed(),
                QuestionEditor {
                    value: value.as_deref(),
                    placeholder: placeholder.as_deref(),
                    characters,
                },
                text,
                submit_enabled,
                selected_range,
            );
            let rebound = previous.as_ref().is_some_and(|old| old != element);
            if !matches!(decision, QuestionPreparation::Wait) {
                log::info!(
                    "AX question editor session={} question={} decision={decision:?} value_chars={:?} characters={characters:?} placeholder_match={} submit_enabled={submit_enabled:?} selection={selected_range:?} profile_hint={} rebound={rebound} attempts={} elapsed_ms={}",
                    self.session,
                    question.id,
                    value.as_ref().map(|v| v.chars().count()),
                    value.is_some() && value == placeholder,
                    value.as_deref().is_some_and(|v| cards(self.profile)
                        .editor_placeholders
                        .contains(&v.trim())),
                    wait.attempts(),
                    step.elapsed().as_millis()
                );
            }
            previous = Some(element.clone());
            step.check()?;
            match decision {
                QuestionPreparation::Ready { write } => return Ok(write.then(|| element.clone())),
                QuestionPreparation::DeleteSelection => {
                    let expected = value.as_deref().ok_or_else(|| {
                        Error::Unavailable(
                            "Question answer value is unreadable; no delete key sent".into(),
                        )
                    })?;
                    self.delete_question_selection(
                        pending, generation, question, element, expected, &step,
                    )?;
                }
                QuestionPreparation::Clear(with) => {
                    self.check_question_control(pending, generation, element)?;
                    step.check()?;
                    // Question text does not inherit the main composer's placeholder labels.
                    super::clear_editor(None, element, with).map_err(|code| {
                        Error::Unavailable(
                            format!(
                                "Question answer field clear failed ({code}); nothing was submitted"
                            )
                            .into(),
                        )
                    })?;
                }
                QuestionPreparation::Refresh => {
                    let web = self.question_guard(pending, generation)?;
                    step.check()?;
                    let accepted = self.app.query_renderer(&web);
                    log::info!("AX question editor renderer refresh accepted={accepted}");
                }
                QuestionPreparation::Wait => {}
                QuestionPreparation::Timeout => {
                    return Err(Error::Unavailable(
                        "The question's answer field could not be emptied; nothing was submitted"
                            .into(),
                    ));
                }
                QuestionPreparation::Unreadable => {
                    return Err(Error::Unavailable(
                        "The question's answer field cannot be read; nothing was submitted".into(),
                    ));
                }
            }
            step.check()?;
            tokio::time::sleep(Duration::from_millis(50).min(step.remaining())).await;
        }
    }

    fn delete_question_selection(
        &self,
        pending: &PendingInteraction,
        generation: u64,
        question: &InteractionQuestion,
        editor: &Element,
        expected: &str,
        step: &Step,
    ) -> Result<(), Error> {
        use muster_agent::{native_send::QuestionDeleteProof, questions::SubmitApplicationFocus};
        let fresh = self.fresh_question_tree(pending, generation)?;
        let same = fresh
            .form_for(pending, question, cards(self.profile))
            .and_then(|f| f.editor)
            .is_some_and(|i| fresh.nodes[i].element == *editor);
        if !same {
            return Err(Error::Conflict(
                "Question editor changed; no delete key sent".into(),
            ));
        }
        self.check_question_control(pending, generation, editor)?;
        // Avoid AX walks after focus acquisition, as for guarded Submit Space.
        let live = || -> Result<(), Error> {
            step.check()?;
            if self.input_generation() != generation {
                return Err(Error::Conflict(
                    "Local input changed; no delete key sent".into(),
                ));
            }
            if modifiers_held() {
                return Err(Error::Conflict(
                    "A modifier key is held; no delete key sent".into(),
                ));
            }
            if !(self.question_source)()
                .and_then(|s| s.find(&pending.id).cloned())
                .is_some_and(|current| remaining_matches(pending, &current))
            {
                return Err(Error::Conflict(
                    "Question changed; no delete key sent".into(),
                ));
            }
            Ok(())
        };
        let focus = || {
            let application = submit_application_focus(
                self.app
                    .element_result("AXFocusedUIElement")
                    .map(|e| e == *editor),
            );
            let same_window = application == SubmitApplicationFocus::NotSupplied
                && editor
                    .element("AXWindow")
                    .is_some_and(|w| self.app.element("AXFocusedWindow").as_ref() == Some(&w));
            (
                editor.bool("AXEnabled"),
                editor.bool("AXFocused"),
                application,
                same_window,
            )
        };
        live()?;
        editor.set_bool("AXFocused", true).map_err(|code| {
            Error::Unavailable(
                format!("Cannot focus question editor ({code}); no delete key sent").into(),
            )
        })?;
        let started = Instant::now();
        let mut sample = 0;
        loop {
            live()?;
            let (enabled, focused, application, same_window) = focus();
            let ready = muster_agent::questions::poll_focused_submit(
                enabled,
                focused,
                application,
                same_window,
                sample,
                started.elapsed(),
            )
            .map_err(|_| {
                Error::Conflict("Question editor focus is unproven; no delete key sent".into())
            })?;
            if ready {
                break;
            }
            sample += 1;
            std::thread::sleep(Duration::from_millis(25));
        }
        live()?;
        let before = editor.range("AXSelectedTextRange");
        if before.is_none() {
            return Err(Error::Conflict(
                "Question selection is unreadable; no selection or delete sent".into(),
            ));
        }
        let selection_started = Instant::now();
        editor
            .set_range("AXSelectedTextRange", 0, expected.encode_utf16().count())
            .map_err(|code| {
                Error::Unavailable(
                    format!("Cannot select question answer ({code}); no delete key sent").into(),
                )
            })?;
        let mut sample = 0;
        loop {
            live()?;
            let value = editor.string("AXValue");
            let range = editor.range("AXSelectedTextRange");
            let value_settable = editor.settable("AXValue");
            let (enabled, focused, application, same_window) = focus();
            let elapsed = selection_started.elapsed();
            let admission = muster_agent::native_send::poll_question_selection(
                expected,
                before,
                elapsed,
                QuestionDeleteProof {
                    value: value.as_deref(),
                    selected_range: range,
                    value_settable,
                    enabled,
                    focused,
                    application,
                    same_focused_window: same_window,
                },
            );
            log::info!(
                "AX question selection sample={sample} elapsed_ms={} ready={:?} before={before:?} range={range:?} value_unchanged={} value_settable={value_settable} enabled={enabled:?} focused={focused:?} application={application:?} same_window={same_window}",
                elapsed.as_millis(),
                admission.as_ref().ok(),
                value.as_deref() == Some(expected)
            );
            live()?;
            if admission? {
                break;
            }
            sample += 1;
            std::thread::sleep(Duration::from_millis(25));
        }
        live()?;
        // This edits a proven selection only. No Return or final Submit, and
        // no automatic second key even if dispatch reports an error.
        crate::macos::app_keys::send(&self.app, muster_agent::native_key::Key::Backspace)
            .map(drop)
            .map_err(|e| {
                e.error(format!(
                    "Question draft deletion failed ({e}); no automatic retry"
                ))
            })?;
        log::info!("AX question delete dispatched once; awaiting empty field");
        Ok(())
    }

    fn submit_question_page(
        &self,
        pending: &PendingInteraction,
        generation: u64,
        question: &InteractionQuestion,
        tree: &Tree,
        form: &Form,
    ) -> Result<(), Error> {
        self.activate_question_command(
            pending,
            generation,
            question,
            tree,
            form,
            QuestionCommand::Submit,
        )
    }

    /// Activates the form's own Submit, Next or Back. Claude's card commands
    /// take focus on AXPress without acting (ADR 0006), so such a
    /// profile focuses the exact control and sends one Space.
    fn activate_question_command(
        &self,
        pending: &PendingInteraction,
        generation: u64,
        question: &InteractionQuestion,
        tree: &Tree,
        form: &Form,
        command: QuestionCommand,
    ) -> Result<(), Error> {
        let name = command.name();
        let labels = command.labels(cards(self.profile));
        let index = tree.command(form, labels).ok_or_else(|| {
            Error::Unavailable(format!("The question's {name} button is not visible").into())
        })?;
        let element = &tree.nodes[index].element;
        if !cards(self.profile).commands_via_focused_space {
            return self.press_question(pending, generation, element);
        }
        // Complete AX discovery before acquiring focus. A successful focus
        // write is not evidence that focus survives another tree traversal.
        let fresh = self.fresh_question_tree(pending, generation)?;
        let current = fresh
            .form_for(pending, question, cards(self.profile))
            .and_then(|form| fresh.command(&form, labels))
            .map(|index| &fresh.nodes[index].element)
            .filter(|current| *current == element)
            .ok_or_else(|| {
                Error::Conflict(format!("Question {name} changed; no key sent").into())
            })?;
        self.check_question_control(pending, generation, current)?;
        current.set_bool("AXFocused", true).map_err(|code| {
            Error::Unavailable(
                format!("Cannot focus the question {name} ({code}); no key sent").into(),
            )
        })?;
        use muster_agent::questions::SubmitApplicationFocus;
        let focus_started = Instant::now();
        let mut sample = 0;
        let (focus_source, same_window) = loop {
            muster_agent::control_guard::check()?;
            if self.input_generation() != generation {
                return Err(Error::Conflict(
                    "Local input changed; no submit key sent".into(),
                ));
            }
            let enabled = current.bool("AXEnabled");
            let focused = current.bool("AXFocused");
            let application_focus = self.app.element_result("AXFocusedUIElement");
            let focus_source = submit_application_focus(
                application_focus
                    .as_ref()
                    .map(|element| element == current)
                    .map_err(|code| *code),
            );
            let same_window = if focus_source == SubmitApplicationFocus::NotSupplied {
                current.element("AXWindow").is_some_and(|window| {
                    self.app.element("AXFocusedWindow").as_ref() == Some(&window)
                })
            } else {
                false
            };
            match muster_agent::questions::poll_focused_submit(
                enabled,
                focused,
                focus_source,
                same_window,
                sample,
                focus_started.elapsed(),
            ) {
                Ok(true) => break (focus_source, same_window),
                Ok(false) => {
                    sample += 1;
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(error) => {
                    log::warn!(
                        "AX question {} focus rejected: session={} question={} enabled={:?} focused={:?} application={:?} native_error={:?} same_window={} samples={} elapsed_ms={}; no activation key sent",
                        command.log_name(),
                        self.session,
                        question.id,
                        enabled,
                        focused,
                        focus_source,
                        application_focus.err(),
                        same_window,
                        sample + 1,
                        focus_started.elapsed().as_millis(),
                    );
                    return Err(error);
                }
            }
        };
        // No additional AX traversal after the focus sample: recheck the
        // cheap authorization/input guards immediately before the single key.
        muster_agent::control_guard::check()?;
        if self.input_generation() != generation {
            return Err(Error::Conflict(
                "Local input changed; no submit key sent".into(),
            ));
        }
        // The key goes to the app, not through the HID stream, so a person's
        // held Command elsewhere could still turn Space into a shortcut.
        if modifiers_held() {
            return Err(Error::Conflict(
                "A modifier key is held; no submit key sent".into(),
            ));
        }
        muster_agent::control_guard::delivery_attempt();
        self.question_writes
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        log::info!(
            "AX question {} dispatch: session={} question={} method=focused_space focus={:?} same_window={} samples={} elapsed_ms={}",
            command.log_name(),
            self.session,
            question.id,
            focus_source,
            same_window,
            sample + 1,
            focus_started.elapsed().as_millis()
        );
        crate::macos::app_keys::send(&self.app, muster_agent::native_key::Key::Space)
            .map(drop)
            .map_err(|e| {
                e.error(format!(
                    "Question {name} Space dispatch failed ({e}); do not retry automatically"
                ))
            })
    }

    pub(super) async fn answer_form(
        &self,
        interaction: &str,
        answers: &[QuestionAnswer],
    ) -> Result<(), Error> {
        // An unconfirmed earlier send blocks answers too; its evidence is
        // re-read first and the refusal precedes any question action.
        self.unconfirmed.admit()?;
        // Settle brief input activity during read-only preparation. Once any
        // control is touched, retain this generation for the entire answer.
        let ((pending, plans), generation) = muster_agent::control_guard::prepare_stable(
            || self.input_generation(),
            || {
                self.check_identity()?;
                let pending = (self.question_source)()
                    .and_then(|s| s.find(interaction).cloned())
                    .ok_or_else(|| Error::NotFound("This question is no longer pending".into()))?;
                let plans = validate(&pending, answers)?;
                Ok((pending, plans))
            },
        )
        .await?;
        // A draft left in the conversation's own composer breaks answering:
        // it adds a second, enabled Send to the surface and holds the app's
        // focus, so the card's Submit cannot take focus and no activation key
        // is sent. Empty every input this answer depends on first, and confirm
        // it empty, so the console starts from a known state.
        {
            let mut trace = Trace::new("answer", self.profile.app.provider, &self.session);
            trace.stage("clear_composer");
            // A conversation with no visible composer has nothing to clear.
            self.empty_composer(&trace, generation, None, true).await?;
            trace.finish();
        }
        if cards(self.profile).paged
            && plans.len() > 1
            && !muster_agent::claude_cards::immediate(&plans[0].question)
        {
            self.first_question_page(&pending, generation).await?;
        }
        for (index, plan) in plans.iter().enumerate() {
            let snapshot = (self.question_source)();
            if snapshot
                .as_ref()
                .is_some_and(|s| s.resolved.contains(&pending.id))
            {
                return Ok(());
            }
            if snapshot
                .and_then(|s| s.find(&pending.id).cloned())
                .as_ref()
                .is_some_and(|q| {
                    remaining_matches(&pending, q) && !q.questions.contains(&plan.question)
                })
            {
                continue;
            }
            let page = self.fill_question(&pending, generation, plan).await?;
            let final_page = index + 1 == plans.len();
            match page {
                FilledQuestion::Immediate { needs_submit: true } if final_page => {
                    // Wait only for the next action's control, never a selected
                    // value or provider acknowledgement. A missing Submit is
                    // an explicit failure, not silently reported as dispatched.
                    let (tree, form) = self
                        .locate_submit(&pending, generation, &plan.question)
                        .await?;
                    self.submit_question_page(&pending, generation, &plan.question, &tree, &form)?;
                }
                FilledQuestion::Immediate { .. } => {}
                FilledQuestion::Form(_, _) if final_page => {
                    let (tree, form) = self
                        .locate_submit(&pending, generation, &plan.question)
                        .await?;
                    self.submit_question_page(&pending, generation, &plan.question, &tree, &form)?;
                }
                FilledQuestion::Form(tree, form) => {
                    if tree.command(&form, cards(self.profile).next).is_some() {
                        self.activate_question_command(
                            &pending,
                            generation,
                            &plan.question,
                            &tree,
                            &form,
                            QuestionCommand::Next,
                        )?;
                    } else if pending.optional
                        && tree.individual_submit(
                            &form,
                            &pending,
                            &plan.question,
                            cards(self.profile),
                        )
                    {
                        self.submit_question_page(
                            &pending,
                            generation,
                            &plan.question,
                            &tree,
                            &form,
                        )?;
                    } else if cards(self.profile).paged {
                        // The next page appears only after Next; waiting for
                        // it would only end in a locate timeout.
                        return Err(Error::Unavailable(
                            "The question's Next button is not available".into(),
                        ));
                    }
                }
            }
            log::info!(
                "AX question actions dispatched: session={} question={} completed={}/{}",
                self.session,
                plan.question.id,
                index + 1,
                plans.len()
            );
        }
        // The caller reports actions performed and asks the user to verify the
        // native conversation. A later provider event remains the only source
        // of InteractionResolved; no acknowledgement is fabricated here.
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn absent_focus_is_distinct_from_ax_failure_or_conflicting_focus() {
        use muster_agent::questions::SubmitApplicationFocus as Focus;
        assert_eq!(super::submit_application_focus(Ok(true)), Focus::Matching);
        assert_eq!(super::submit_application_focus(Ok(false)), Focus::Different);
        for code in [-25205, -25212] {
            assert_eq!(
                super::submit_application_focus(Err(code)),
                Focus::NotSupplied
            );
        }
        // Failure, invalid element, cannot complete, disabled API, unknown status.
        for code in [-25200, -25202, -25204, -25211, 0, -99999] {
            assert_eq!(super::submit_application_focus(Err(code)), Focus::Failed);
        }
    }
    use super::*;
    #[test]
    fn checkbox_value_wins_over_unrelated_element_selection() {
        assert_eq!(selection_state(None, Some(1), Some(false)), Some(true));
        assert_eq!(selection_state(None, Some(0), Some(true)), Some(false));
        assert_eq!(selection_state(Some(true), None, Some(false)), Some(true));
        assert_eq!(selection_state(Some(false), None, Some(true)), Some(false));
        assert_eq!(selection_state(None, Some(2), Some(true)), None);
        assert_eq!(selection_state(None, None, Some(true)), Some(true));
        assert_eq!(selection_state(None, None, None), None);
    }
    #[test]
    fn missing_observation_does_not_resolve_a_question() {
        let q = PendingInteraction {
            id: "question:call".into(),
            kind: "question".into(),
            ..Default::default()
        };
        assert_eq!(pending_question(None, Some(&q)), Some(q.clone()));
        let mut snapshot = muster_agent::questions::Snapshot::default();
        assert_eq!(pending_question(Some(&snapshot), Some(&q)), Some(q.clone()));
        snapshot.resolved.insert(q.id.clone());
        assert!(pending_question(Some(&snapshot), Some(&q)).is_none());
        snapshot.resolved.clear();
        snapshot.complete = true;
        assert!(pending_question(Some(&snapshot), Some(&q)).is_none());
    }
    fn question(id: &str, prompt: &str) -> InteractionQuestion {
        InteractionQuestion {
            id: id.into(),
            prompt: prompt.into(),
            options: vec![muster_proto::v1::QuestionOption {
                id: "0".into(),
                label: "Yes".into(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }
    #[test]
    fn partial_question_update_does_not_emit_whole_call_resolution() {
        let mut previous = Some(PendingInteraction {
            id: "question:call".into(),
            questions: vec![question("0", "First?"), question("1", "Second?")],
            ..Default::default()
        });
        let mut partial = previous.clone().unwrap();
        partial.questions.remove(0);
        let mut events = Vec::new();
        update_question(&mut previous, Some(partial), &mut events);
        assert!(matches!(
            events.as_slice(),
            [ControllerEvent::Interaction(_)]
        ));
        events.clear();
        update_question(&mut previous, None, &mut events);
        assert!(matches!(
            events.as_slice(),
            [ControllerEvent::Resolved { .. }]
        ));
    }
    #[test]
    fn optional_proposal_and_required_wrap_reordering_never_resolves_live_proposal() {
        let mut a = PendingInteraction {
            id: "a".into(),
            kind: "question".into(),
            optional: true,
            ..Default::default()
        };
        a.questions = vec![question("claude:proposal:task_a", "Task")];
        let b = PendingInteraction {
            id: "b".into(),
            kind: "question".into(),
            ..Default::default()
        };
        let snapshot = muster_agent::questions::Snapshot {
            pending: Some(b.clone()),
            additional: vec![a.clone()],
            ..Default::default()
        };
        let mut previous = Some(a.clone());
        let mut extras = Vec::new();
        let mut events = Vec::new();
        update_snapshot(&mut previous, Some(b), Some(&snapshot), &mut events);
        update_additional(&mut extras, Some(&snapshot), &mut events);
        assert!(
            !events
                .iter()
                .any(|e| matches!(e,ControllerEvent::Resolved {interaction} if interaction=="a"))
        );
        assert_eq!(extras, vec![a]);
    }

    /// Read-only, on a Mac whose app displays the named session: the form
    /// walk of its conversation beside the walk it replaced, done here by
    /// hand. Presses nothing, writes nothing, moves no focus. Both walks
    /// read the conversation's texts, as an answer does; only counts and
    /// times are printed. Run it while the conversation is idle: a turn
    /// that streams changes the tree between the two walks.
    #[test]
    #[ignore = "needs an unlocked Mac and a running provider that displays the named session"]
    fn question_form_read_on_device() {
        let provider = std::env::var("MUSTER_SURFACE_TEST_PROVIDER").unwrap();
        let session = std::env::var("MUSTER_SURFACE_TEST_SESSION").unwrap();
        // For an app whose web area names its conversation by title only.
        let title = std::env::var("MUSTER_SURFACE_TEST_TITLE").ok();
        let profile = profiles()
            .into_iter()
            .find(|p| p.provider() == provider)
            .unwrap();
        let pids = app_pids(profile);
        let [pid] = pids.as_slice() else {
            panic!("need one signed provider")
        };
        let front = crate::macos::events::foreground_owner();
        let app = Element::application(*pid);
        app.enable_manual_accessibility();
        let Ok(root) = crate::macos::session_window::root(&app) else {
            panic!("frame not ready: no usable session window")
        };
        let resolver: Resolver = if provider == "claude" {
            claude_resolver()
        } else {
            let (id, title) = (session.clone(), title.clone());
            Arc::new(move |key| {
                key.url
                    .as_deref()
                    .and_then(muster_agent::native_sidebar::codex_thread_id)
                    .or_else(|| (title.is_some() && key.title == title).then(|| id.clone()))
            })
        };
        let Ok(surface) = find_surface(profile, &root, &session, &resolver) else {
            panic!("the app does not display the session")
        };
        let short = &session[..8.min(session.len())];

        // The walk this replaced: one request per attribute and node.
        let started = Instant::now();
        // An element the app lists under two parents (a table's cell, under
        // its row and under its column) is counted once, as the form walk
        // reads it once.
        let (mut by_hand, mut labelled, mut repeats) = (0usize, 0usize, 0usize);
        let mut seen: Vec<Element> = Vec::new();
        let mut todo = vec![(surface.web_area.clone(), false)];
        while let Some((element, in_region)) = todo.pop() {
            if seen.contains(&element) {
                repeats += 1;
                continue;
            }
            seen.push(element.clone());
            by_hand += 1;
            assert!(by_hand <= ax::MAX_NODES, "by hand: node limit");
            let (panel, region) = panel_walk(profile, &element, in_region);
            labelled += usize::from(
                ["AXTitle", "AXDescription", "AXValue"]
                    .into_iter()
                    .filter_map(|key| element.string(key))
                    .any(|s| !s.trim().is_empty()),
            );
            if !panel {
                todo.extend(element.children().into_iter().map(|child| (child, region)));
            }
        }
        let hand_ms = started.elapsed().as_millis();

        let started = Instant::now();
        let Ok(tree) = read_tree(&surface.web_area, profile) else {
            panic!("the form walk is incomplete")
        };
        let walk_ms = started.elapsed().as_millis();
        let count = |wanted: &dyn Fn(&question::Node<Element>) -> bool| {
            tree.nodes.iter().filter(|node| wanted(node)).count()
        };
        let form_labelled = count(&|node| !node.labels.is_empty());
        let composers = count(&|node| node.composer);
        // Every sampled node is the element at its index.
        let step = (tree.nodes.len() / 24).max(1);
        let (mut sampled, mut wrong) = (0, 0);
        for node in tree.nodes.iter().step_by(step) {
            sampled += 1;
            wrong +=
                usize::from(node.element.string("AXRole").as_deref() != Some(node.role.as_str()));
        }
        eprintln!(
            "provider={provider} session={short} by_hand=({by_hand} nodes, {labelled} labelled, {repeats} repeats, {hand_ms} ms) form=({} nodes, {form_labelled} labelled, {composers} composer, {} collapsed, {} enabled controls, {walk_ms} ms) aligned={}/{sampled}",
            tree.nodes.len(),
            count(&|node| node.collapsed),
            count(&|node| {
                node.enabled
                    && matches!(
                        node.role.as_str(),
                        "AXButton" | "AXRadioButton" | "AXCheckBox"
                    )
            }),
            sampled - wrong
        );
        assert_eq!((tree.nodes.len(), form_labelled), (by_hand, labelled));
        assert_eq!(wrong, 0);
        assert_eq!(composers, 1);
        assert!(crate::macos::events::foreground_owner() == front);
    }
}
