//! The question form of a conversation, found in one capture (ADR 0006
//! D3, plan 6.2).
//!
//! The transcript supplies the exact questions. This finds, among the nodes
//! of one capture of the conversation's web area, the controls that answer
//! one of them, and names them by their index in that capture. Nothing here
//! reads or drives an app: the platform adapter takes the capture and acts
//! on the nodes this names, so what is decided here is decided the same way
//! on a recording.
use muster_proto::v1::{InteractionQuestion, PendingInteraction};

use crate::ax_engine::capture::Capture;
use crate::profile::{Controls, Questions};
use crate::questions::AnswerPlan;

/// A node of the capture as a form is looked for in it. `element` is what
/// the adapter acts on, the element the node was read from; a decision
/// never looks at it.
pub struct Node<E = ()> {
    pub element: E,
    pub parent: Option<usize>,
    pub role: String,
    /// Title, description and value where the app states them, with
    /// whitespace runs folded.
    pub labels: Vec<String>,
    pub enabled: bool,
    /// The conversation's composer, which no form may reach.
    pub composer: bool,
    /// A disclosure the app says is closed.
    pub collapsed: bool,
}

/// The nodes of one capture, in its order: a node's index here is its
/// index in the capture.
pub struct Tree<E = ()> {
    pub nodes: Vec<Node<E>>,
}

/// One question's form: nodes of the tree it was found in.
pub struct Form {
    pub root: usize,
    /// One control per option of the question, in the question's order.
    pub choices: Vec<usize>,
    pub editor: Option<usize>,
    pub other: Option<usize>,
}

pub fn normalized(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

struct ChoiceNames<'a> {
    labels: Vec<&'a str>,
    combined: Vec<String>,
}

/// Claude renders the first recommendation separately from the option's
/// text. Keep the original labels for answers and older renderers.
fn option_names<'a>(q: &'a InteractionQuestion, cards: &Questions) -> Vec<ChoiceNames<'a>> {
    let mut names: Vec<_> = q
        .options
        .iter()
        .map(crate::claude_cards::option_labels)
        .collect();
    if let Some(suffix) = cards.recommended_suffix.filter(|s| !s.is_empty()) {
        for (option, labels) in q.options.iter().zip(&mut names) {
            if !option.id.starts_with("action:")
                && let Some(base) = option.label.strip_suffix(suffix)
                && !base.trim().is_empty()
            {
                // A stripped label must not turn a footer command or the
                // custom-answer row into an option.
                let displayed = normalized(base);
                let reserved = [
                    cards.next,
                    cards.back,
                    cards.submit,
                    cards.skip,
                    cards.other,
                ]
                .into_iter()
                .flatten()
                .any(|label| *label == displayed);
                if !reserved {
                    labels.push(base);
                }
                break;
            }
        }
    }
    names
        .into_iter()
        .zip(&q.options)
        .map(|(labels, option)| {
            let mut combined = Vec::new();
            if cards.choice_description
                && !option.id.starts_with("action:")
                && !option.description.trim().is_empty()
            {
                for label in &labels {
                    if !label.trim().is_empty() {
                        combined.push(normalized(&format!("{label} {}", option.description)));
                    }
                }
            }
            ChoiceNames { labels, combined }
        })
        .collect()
}

impl<E> Tree<E> {
    /// The nodes of `capture`, a walk with `Reading::Form`, each with the
    /// element `element` gives for its index.
    ///
    /// `None` when the capture stopped early or a node has no element: a
    /// form is chosen as the only match among everything that was to be
    /// read, which a partial tree cannot show (ADR 0009).
    pub fn of(
        capture: &Capture,
        controls: &Controls,
        mut element: impl FnMut(usize) -> Option<E>,
    ) -> Option<Self> {
        if !capture.complete() {
            return None;
        }
        let mut nodes = Vec::with_capacity(capture.tree.nodes.len());
        for (index, node) in capture.tree.nodes.iter().enumerate() {
            nodes.push(Node {
                element: element(index)?,
                parent: node.parent,
                role: node.role.clone(),
                labels: [&node.title, &node.description, &node.value]
                    .into_iter()
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| normalized(s))
                    .collect(),
                enabled: node.enabled,
                composer: controls.composer.matches(node),
                collapsed: capture.facts.get(index).is_some_and(|f| f.collapsed),
            });
        }
        Some(Self { nodes })
    }

    /// The nodes of a whole window snapshot `ax` (a Windows UI Automation
    /// read), each with its element from `elements`, by index. The
    /// composer is what the profile's composer selector matches and the
    /// nodes `composer` names, which the adapter found by its own rules. A
    /// snapshot has no disclosure facts: nothing reads as collapsed.
    ///
    /// `None` when the snapshot is partial or an element is missing: a
    /// form is chosen as the only match among everything that was to be
    /// read, which a partial tree cannot show (ADR 0009).
    pub fn of_snapshot(
        ax: &crate::desktop_chat::AxTree,
        controls: &Controls,
        composer: &[usize],
        elements: Vec<E>,
    ) -> Option<Self> {
        if !ax.complete || elements.len() != ax.nodes.len() {
            return None;
        }
        let nodes = ax
            .nodes
            .iter()
            .zip(elements)
            .enumerate()
            .map(|(index, (node, element))| Node {
                element,
                parent: node.parent,
                role: node.role.clone(),
                labels: [&node.title, &node.description, &node.value]
                    .into_iter()
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| normalized(s))
                    .collect(),
                enabled: node.enabled,
                composer: composer.contains(&index) || controls.composer.matches(node),
                collapsed: false,
            })
            .collect();
        Some(Self { nodes })
    }

    fn inside(&self, mut id: usize, root: usize) -> bool {
        loop {
            if id == root {
                return true;
            }
            match self.nodes[id].parent {
                Some(p) => id = p,
                None => return false,
            }
        }
    }
    fn named(&self, id: usize, label: &str) -> bool {
        let expected = normalized(label);
        // Labels may be on a text child of a radio/button (Claude's cards).
        self.nodes
            .iter()
            .enumerate()
            .any(|(i, n)| self.inside(i, id) && n.labels.iter().any(|s| s == &expected))
    }
    fn choice_named(&self, id: usize, names: &ChoiceNames<'_>) -> bool {
        let node = &self.nodes[id];
        names.labels.iter().any(|name| self.named(id, name))
            || matches!(node.role.as_str(), "AXCheckBox" | "AXRadioButton")
                && node
                    .labels
                    .iter()
                    .any(|label| names.combined.contains(label))
    }
    fn control(&self, id: usize, enabled_only: bool) -> bool {
        matches!(
            self.nodes[id].role.as_str(),
            "AXButton" | "AXRadioButton" | "AXCheckBox"
        ) && (!enabled_only || self.nodes[id].enabled)
    }
    fn unique(&self, root: usize, label: &str) -> Option<usize> {
        self.unique_control(root, label, true)
    }
    fn unique_control(&self, root: usize, label: &str, enabled_only: bool) -> Option<usize> {
        let found: Vec<_> = (0..self.nodes.len())
            .filter(|&i| {
                self.inside(i, root) && self.control(i, enabled_only) && self.named(i, label)
            })
            .collect();
        (found.len() == 1).then(|| found[0])
    }
    fn editor(&self, root: usize) -> Option<usize> {
        let found: Vec<_> = (0..self.nodes.len())
            .filter(|&i| {
                self.inside(i, root)
                    && matches!(self.nodes[i].role.as_str(), "AXTextArea" | "AXTextField")
                    && !self.nodes[i].composer
            })
            .collect();
        (found.len() == 1).then(|| found[0])
    }
    /// Claude virtualizes older messages. A live proposal may therefore have
    /// no form in the current tree until its earlier transcript rows are loaded.
    /// This is navigation only; never interpret a generic task button as Start.
    pub fn earlier_messages(&self, question: &InteractionQuestion) -> Option<usize> {
        if !question.id.starts_with("claude:proposal:") {
            return None;
        }
        let matches: Vec<_> = self
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| {
                n.role == "AXButton"
                    && n.enabled
                    && n.labels.iter().any(|label| {
                        matches!(label.as_str(), "Load earlier messages" | "加载更早的消息") // i18n: protocol (desktop app label)
                    })
            })
            .map(|(i, _)| i)
            .collect();
        (matches.len() == 1).then(|| matches[0])
    }
    #[cfg(test)]
    fn form(&self, q: &InteractionQuestion, cards: &Questions) -> Option<Form> {
        self.form_labels(q, cards, &[normalized(&q.prompt)], None, false)
    }
    /// The prompt text a question's form is found by: its own prompt, or a
    /// wrap-up card's prompt combined with its recap when the app shows both.
    fn prompt_labels(&self, pending: &PendingInteraction, q: &InteractionQuestion) -> Vec<String> {
        let mut labels = vec![normalized(&q.prompt)];
        if crate::claude_cards::is_wrap(pending) {
            let combined = normalized(&format!("{} {}", pending.prompt, q.prompt));
            if self.nodes.iter().any(|n| n.labels.contains(&combined)) {
                labels = vec![combined];
            }
        }
        labels
    }
    // Chromium may expose an optional question as several static text
    // nodes. Accept the whole group only, with no controls, nested groups,
    // competing labels or omitted siblings. Never match a substring.
    fn split_prompts(&self, prompt: &str) -> std::collections::HashSet<usize> {
        let mut groups = std::collections::HashMap::<usize, Vec<&str>>::new();
        let invalid = "";
        for n in &self.nodes {
            let Some(parent) = n.parent else { continue };
            let root = &self.nodes[parent];
            if root.role != "AXGroup" || root.composer || root.labels.iter().any(|s| !s.is_empty())
            {
                continue;
            }
            let label = n.labels.first().filter(|first| {
                n.role == "AXStaticText" && !n.composer && n.labels.iter().all(|s| s == *first)
            });
            groups
                .entry(parent)
                .or_default()
                .push(label.map_or(invalid, String::as_str));
        }
        groups
            .into_iter()
            .filter_map(|(root, parts)| {
                (parts.len() >= 2
                    && !parts.contains(&invalid)
                    && (parts.concat() == prompt || parts.join(" ") == prompt))
                    .then_some(root)
            })
            .collect()
    }

    pub fn form_for(
        &self,
        pending: &PendingInteraction,
        q: &InteractionQuestion,
        cards: &Questions,
    ) -> Option<Form> {
        let labels = self.prompt_labels(pending, q);
        self.form_labels(
            q,
            cards,
            &labels,
            crate::claude_cards::is_wrap(pending).then_some(pending.prompt.as_str()),
            pending.optional && !cards.open.is_empty(),
        )
    }
    fn form_labels(
        &self,
        q: &InteractionQuestion,
        cards: &Questions,
        labels: &[String],
        recap: Option<&str>,
        split: bool,
    ) -> Option<Form> {
        let mut found: Option<Form> = None;
        let names = option_names(q, cards);
        let split = if split {
            self.split_prompts(&labels[0])
        } else {
            Default::default()
        };
        for (id, node) in self.nodes.iter().enumerate() {
            if !node.labels.iter().any(|s| labels.contains(s)) && !split.contains(&id) {
                continue;
            }
            let mut parent = node.parent.or(Some(id));
            while let Some(root) = parent {
                // Never widen the question form to the main chat composer.
                if self
                    .nodes
                    .iter()
                    .enumerate()
                    .any(|(i, n)| self.inside(i, root) && n.composer)
                {
                    break;
                }
                if let Some(recap) = recap
                    && self.crosses_prose(root, q, labels, recap)
                {
                    break;
                }
                let choices: Option<Vec<_>> = q
                    .options
                    .iter()
                    .zip(&names)
                    .map(|(o, names)| {
                        let mut matches: Vec<_> = (0..self.nodes.len())
                            .filter(|&i| {
                                self.inside(i, root)
                                    && self.control(i, true)
                                    && self.choice_named(i, names)
                            })
                            .collect();
                        // Current Claude labels the dismissal with the exact
                        // proposal title; a generic prefix must never borrow
                        // the dismissal control of a neighbouring proposal.
                        if q.id.starts_with(crate::claude_cards::PROPOSAL_QUESTION)
                            && o.id == "action:dismiss"
                            && let Some(button) =
                                self.unique(root, &format!("Dismiss suggestion {}", q.prompt))
                        {
                            matches.push(button);
                        }
                        matches.sort_unstable();
                        matches.dedup();
                        (matches.len() == 1).then(|| matches[0])
                    })
                    .collect();
                let editor = self.editor(root);
                if let Some(choices) = choices {
                    // A projected label must never bind two different answers
                    // to one control.
                    if choices
                        .iter()
                        .enumerate()
                        .any(|(i, id)| choices[..i].contains(id))
                    {
                        return None;
                    }
                    if !choices.is_empty() || editor.is_some() {
                        let other = cards
                            .other
                            .iter()
                            .find_map(|label| self.unique(root, label));
                        let form = Form {
                            root,
                            choices,
                            editor,
                            other,
                        };
                        if let Some(previous) = &found {
                            if previous.choices != form.choices || previous.editor != form.editor {
                                return None;
                            }
                        } else {
                            found = Some(form);
                        }
                        break;
                    }
                }
                parent = self.nodes[root].parent;
            }
        }
        found
    }
    /// A wrap-up is a small text-and-buttons box. Whether `root` holds
    /// unrelated transcript prose, which the form must never cross to borrow
    /// another card's buttons.
    fn crosses_prose(
        &self,
        root: usize,
        q: &InteractionQuestion,
        labels: &[String],
        recap: &str,
    ) -> bool {
        let mut allowed = labels.to_vec();
        allowed.extend([normalized(recap), normalized(&q.prompt)]);
        allowed.extend(["⌘", "↵", "Next step", "下一步"].map(str::to_owned)); // i18n: protocol (desktop app label)
        for option in &q.options {
            allowed.extend(
                crate::claude_cards::option_labels(option)
                    .into_iter()
                    .map(normalized),
            );
        }
        self.nodes.iter().enumerate().any(|(i, n)| {
            self.inside(i, root)
                && n.role == "AXStaticText"
                && n.labels.iter().any(|label| !allowed.contains(label))
        })
    }
    /// Why `form_for` found nothing, as counts and AX roles only, never any
    /// prompt, option or answer text (ADR 0001): how the prompt appears, how
    /// each option's labels resolve to controls anywhere (`<controls>c/
    /// <enabled>e`), and what each ancestor of the first exact prompt offers
    /// until the climb stops at the composer or at wrap-up prose. `u/z/m`
    /// count options with one, no, or several matching enabled controls
    /// there; `+editor` marks a free-text field.
    pub fn form_miss(
        &self,
        pending: &PendingInteraction,
        q: &InteractionQuestion,
        cards: &Questions,
    ) -> String {
        let labels = self.prompt_labels(pending, q);
        let prompt = labels[0].as_str();
        let labelled = |pred: &dyn Fn(&str) -> bool| {
            self.nodes
                .iter()
                .filter(|n| n.labels.iter().any(|l| pred(l)))
                .count()
        };
        let exact: Vec<usize> = (0..self.nodes.len())
            .filter(|&i| self.nodes[i].labels.iter().any(|l| labels.contains(l)))
            .collect();
        let longer = labelled(&|l| l != prompt && l.contains(prompt));
        let fragments = labelled(&|l| l != prompt && l.chars().count() >= 8 && prompt.contains(l));
        let names = option_names(q, cards);
        let options: Vec<String> = names
            .iter()
            .map(|option| {
                let controls = (0..self.nodes.len())
                    .filter(|&i| self.control(i, false) && self.choice_named(i, option))
                    .count();
                let enabled = (0..self.nodes.len())
                    .filter(|&i| self.control(i, true) && self.choice_named(i, option))
                    .count();
                format!("{controls}c/{enabled}e")
            })
            .collect();
        let recap = crate::claude_cards::is_wrap(pending).then_some(pending.prompt.as_str());
        let mut climb = Vec::new();
        if let Some(&first) = exact.first() {
            let mut parent = self.nodes[first].parent.or(Some(first));
            while let Some(root) = parent {
                let role = &self.nodes[root].role;
                if climb.len() >= 12 {
                    climb.push("…".to_owned());
                    break;
                }
                if (0..self.nodes.len()).any(|i| self.inside(i, root) && self.nodes[i].composer) {
                    climb.push(format!("{role}:composer"));
                    break;
                }
                if let Some(recap) = recap
                    && self.crosses_prose(root, q, &labels, recap)
                {
                    climb.push(format!("{role}:prose"));
                    break;
                }
                let (mut unique, mut zero, mut many) = (0, 0, 0);
                for option in &names {
                    let found = (0..self.nodes.len())
                        .filter(|&i| {
                            self.inside(i, root)
                                && self.control(i, true)
                                && self.choice_named(i, option)
                        })
                        .count();
                    match found {
                        1 => unique += 1,
                        0 => zero += 1,
                        _ => many += 1,
                    }
                }
                let editor = if self.editor(root).is_some() {
                    "+editor"
                } else {
                    ""
                };
                climb.push(format!("{role}:u{unique}/z{zero}/m{many}{editor}"));
                parent = self.nodes[root].parent;
            }
        }
        let header = if q.header.is_empty() {
            "none".to_owned()
        } else {
            (0..self.nodes.len())
                .filter(|&i| self.control(i, true) && self.named(i, &q.header))
                .count()
                .to_string()
        };
        format!(
            "nodes={} prompt_exact={} prompt_in_longer={longer} prompt_fragments={fragments} options={} [{}] header_controls={header} climb=[{}]",
            self.nodes.len(),
            exact.len(),
            q.options.len(),
            options.join(" "),
            climb.join(" ")
        )
    }
    /// A collapsed reply panel exposes an opener beside its question text.
    /// Start at the button and stop at its first text-bearing container: never
    /// widen through a different card to find matching historical prompt text.
    pub fn question_opener(
        &self,
        pending: &PendingInteraction,
        question: &InteractionQuestion,
        cards: &Questions,
    ) -> Option<usize> {
        if self.form_for(pending, question, cards).is_some() {
            return None;
        }
        if question
            .id
            .starts_with(crate::claude_cards::PROPOSAL_QUESTION)
            || question.id == crate::claude_cards::OFFER_QUESTION
        {
            let found: Vec<_> = self
                .nodes
                .iter()
                .enumerate()
                .filter(|(i, n)| {
                    n.collapsed
                        && n.enabled
                        && matches!(n.role.as_str(), "AXButton" | "AXDisclosureTriangle")
                        && self.named(*i, &question.prompt)
                })
                .map(|(i, _)| i)
                .collect();
            return (found.len() == 1).then(|| found[0]);
        }
        if !pending.optional {
            return None;
        }
        let prompt = normalized(&question.prompt);
        let split = self.split_prompts(&prompt);
        let mut found = Vec::new();
        for (button, node) in self.nodes.iter().enumerate() {
            if node.role != "AXButton"
                || !node.enabled
                || !cards.open.iter().any(|label| self.named(button, label))
            {
                continue;
            }
            let mut parent = node.parent;
            while let Some(root) = parent {
                let descendants: Vec<_> = self
                    .nodes
                    .iter()
                    .enumerate()
                    .filter(|&(i, _)| self.inside(i, root))
                    .collect();
                if descendants.iter().any(|&(i, n)| {
                    n.composer
                        || matches!(n.role.as_str(), "AXTextArea" | "AXTextField")
                        || (self.control(i, false) && i != button)
                }) {
                    break;
                }
                let text: Vec<_> = descendants
                    .iter()
                    .filter(|&&(i, _)| !self.inside(i, button))
                    .flat_map(|(_, n)| &n.labels)
                    .filter(|s| !s.is_empty())
                    .collect();
                if !text.is_empty() {
                    if text.iter().any(|s| **s == prompt)
                        || descendants.iter().any(|&(i, n)| {
                            !self.inside(i, button) && n.role == "AXGroup" && split.contains(&i)
                        })
                    {
                        found.push(button);
                    }
                    break;
                }
                parent = self.nodes[root].parent;
            }
        }
        (found.len() == 1).then(|| found[0])
    }

    pub fn option_needs_submit(
        &self,
        form: &Form,
        cards: &Questions,
        pending: &PendingInteraction,
        plan: &AnswerPlan,
    ) -> bool {
        // Optional suggestions send/advance immediately; Send is for free text.
        // Claude's final page needs its separate (initially disabled) Submit.
        !crate::questions::immediate_option(cards, pending, plan)
            && self.command_control(form, cards.submit, false).is_some()
    }

    /// A single-select checkbox page advances on press in recent Claude.
    /// Never press Next as well. The final page still needs a fresh Submit.
    /// Radio and multi-select pages keep their explicit page controls.
    pub fn answers_on_press(
        &self,
        form: &Form,
        cards: &Questions,
        pending: &PendingInteraction,
        plan: &AnswerPlan,
    ) -> bool {
        crate::questions::immediate_option(cards, pending, plan)
            || (cards.button_choices
                && !plan.question.multi_select
                && plan.labels.len() == 1
                && plan.text.is_empty()
                && (form
                    .choices
                    .iter()
                    .all(|&i| self.nodes[i].role == "AXButton")
                    || (cards.paged
                        && pending
                            .questions
                            .windows(2)
                            .any(|pages| pages[0] == plan.question)
                        && form
                            .choices
                            .iter()
                            .all(|&i| self.nodes[i].role == "AXCheckBox")
                        && self.command(form, cards.next).is_some())))
    }

    /// A recovered, complete capture can prove the entire closing card is
    /// absent. An incomplete or ambiguous card cannot authorize a reply.
    pub fn missing_wrap_reply<'a>(
        &self,
        pending: &PendingInteraction,
        plan: &'a AnswerPlan,
        cards: &Questions,
    ) -> Option<&'a str> {
        if !crate::claude_cards::is_wrap(pending)
            || pending.kind != "question"
            || pending.questions[0] != plan.question
            || !plan.question.allow_text
            || plan.question.multi_select
            || !plan.text.is_empty()
            || self.nodes.iter().filter(|n| n.composer).count() != 1
        {
            return None;
        }
        let [label] = plan.labels.as_slice() else {
            return None;
        };
        let mut selected = plan
            .question
            .options
            .iter()
            .enumerate()
            .filter(|(_, o)| &o.label == label);
        let (index, option) = selected.next()?;
        if selected.next().is_some()
            || option.id != index.to_string()
            || label.trim().is_empty()
            || !crate::claude_cards::reply_text(label)
            || label.chars().any(char::is_control)
        {
            return None;
        }
        let prompt = normalized(&plan.question.prompt);
        let options = option_names(&plan.question, cards);
        if prompt.is_empty()
            || self.nodes.iter().enumerate().any(|(i, n)| {
                n.labels.iter().any(|l| {
                    !l.is_empty()
                        && (l.contains(&prompt)
                            || (l.chars().count() >= 8 && prompt.contains(l))
                            || plan.question.options.iter().any(|o| l == &o.label))
                }) || (self.control(i, false) && options.iter().any(|o| self.choice_named(i, o)))
            })
        {
            return None;
        }
        Some(label)
    }

    /// The AX agent's form tool can additionally prove a prompt split
    /// across sibling static texts. Keep the same choice, recap, unique
    /// form, composer boundary and submit requirements.
    pub fn recovered_form(
        &self,
        pending: &PendingInteraction,
        question: &InteractionQuestion,
        cards: &Questions,
        require_submit: bool,
    ) -> Option<Form> {
        let labels = self.prompt_labels(pending, question);
        let form = self.form_labels(
            question,
            cards,
            &labels,
            crate::claude_cards::is_wrap(pending).then_some(pending.prompt.as_str()),
            true,
        )?;
        (!require_submit || self.command(&form, cards.submit).is_some()).then_some(form)
    }

    pub fn ready_form(
        &self,
        pending: &PendingInteraction,
        question: &InteractionQuestion,
        cards: &Questions,
        require_submit: bool,
    ) -> Option<Form> {
        let form = self.form_for(pending, question, cards)?;
        (!require_submit || self.command(&form, cards.submit).is_some()).then_some(form)
    }

    pub fn visible_question<'a>(
        &self,
        pending: &'a PendingInteraction,
        cards: &Questions,
    ) -> Option<(&'a InteractionQuestion, Form)> {
        let mut matches = pending
            .questions
            .iter()
            .filter_map(|q| self.form_for(pending, q, cards).map(|form| (q, form)));
        let found = matches.next()?;
        matches.next().is_none().then_some(found)
    }

    pub fn individual_submit(
        &self,
        form: &Form,
        pending: &PendingInteraction,
        question: &InteractionQuestion,
        cards: &Questions,
    ) -> bool {
        let Some(submit) = self.command(form, cards.submit) else {
            return false;
        };
        let mut root = form.root;
        while !self.inside(submit, root) {
            let Some(parent) = self.nodes[root].parent else {
                return false;
            };
            root = parent;
        }
        !pending
            .questions
            .iter()
            .filter(|q| q.id != question.id)
            .any(|q| {
                self.nodes.iter().enumerate().any(|(i, node)| {
                    self.inside(i, root)
                        && node
                            .labels
                            .iter()
                            .any(|label| label == &normalized(&q.prompt))
                })
            })
    }
    pub fn command(&self, form: &Form, labels: &[&str]) -> Option<usize> {
        self.command_control(form, labels, true)
    }
    pub fn command_control(
        &self,
        form: &Form,
        labels: &[&str],
        enabled_only: bool,
    ) -> Option<usize> {
        let mut parent = Some(form.root);
        while let Some(root) = parent {
            if self
                .nodes
                .iter()
                .enumerate()
                .any(|(i, n)| self.inside(i, root) && n.composer)
            {
                return None;
            }
            // A disabled local command still establishes this card's boundary.
            // Never walk outward to borrow an enabled command from a neighbour.
            // Labels are in preference order: the first that names a control
            // here decides, and two controls of that name are ambiguous.
            // Claude's paged card has the footer's Next and the pager's "Next
            // question" side by side; Next is the command (ADR 0020).
            let mut decided = None;
            for label in labels {
                let found: Vec<_> = (0..self.nodes.len())
                    .filter(|&i| {
                        self.inside(i, root)
                            && !form.choices.contains(&i)
                            && self.control(i, false)
                            && self.named(i, label)
                    })
                    .collect();
                match found.as_slice() {
                    [] => continue,
                    [id] => decided = Some(Some(*id)),
                    _ => decided = Some(None),
                }
                break;
            }
            if let Some(found) = decided {
                return found.filter(|&id| !enabled_only || self.nodes[id].enabled);
            }
            parent = self.nodes[root].parent;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::{CLAUDE, CODEX};

    fn claude() -> &'static Questions {
        CLAUDE.questions.as_ref().unwrap()
    }
    fn codex() -> &'static Questions {
        CODEX.questions.as_ref().unwrap()
    }
    fn node(parent: Option<usize>, role: &str, label: &str) -> Node {
        Node {
            element: (),
            parent,
            role: role.into(),
            labels: vec![label.into()],
            enabled: true,
            composer: false,
            collapsed: false,
        }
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
    fn ax_recovery_resolves_only_complete_split_questions() {
        let q = question("0", "Continue now?");
        let pending = PendingInteraction {
            questions: vec![q.clone()],
            ..Default::default()
        };
        let mut tree = Tree {
            nodes: vec![
                node(None, "AXGroup", ""),
                node(Some(0), "AXGroup", ""),
                node(Some(1), "AXStaticText", "Continue"),
                node(Some(1), "AXStaticText", "now?"),
                node(Some(0), "AXButton", "Yes"),
            ],
        };
        assert!(tree.ready_form(&pending, &q, claude(), false).is_none());
        assert_eq!(
            tree.recovered_form(&pending, &q, claude(), false)
                .unwrap()
                .choices,
            [4]
        );
        assert!(tree.recovered_form(&pending, &q, claude(), true).is_none());
        tree.nodes.push(node(Some(1), "AXStaticText", "more"));
        assert!(tree.recovered_form(&pending, &q, claude(), false).is_none());
        tree.nodes.pop();
        tree.nodes.push(node(Some(0), "AXButton", "Yes"));
        assert!(tree.recovered_form(&pending, &q, claude(), false).is_none());
    }

    fn collapsed_question(label: &str) -> (Tree, PendingInteraction) {
        // Reduced structure from the installed frontend's question wrapper:
        // question text and an Answer question button reopen its reply panel.
        let tree = Tree {
            nodes: vec![
                node(None, "AXWebArea", ""),
                node(Some(0), "AXGroup", ""),
                node(Some(1), "AXGroup", ""),
                node(Some(2), "AXStaticText", "First?"),
                node(Some(1), "AXGroup", ""),
                node(Some(4), "AXButton", ""),
                node(Some(5), "AXStaticText", label),
                node(Some(0), "AXTextArea", "Prompt"),
            ],
        };
        (
            tree,
            PendingInteraction {
                optional: true,
                questions: vec![question("0", "First?")],
                ..Default::default()
            },
        )
    }
    #[test]
    fn a_missed_form_is_explained_by_counts_without_any_text() {
        let mut q = question("0", "Which gateway should run the secret job?");
        q.options.push(muster_proto::v1::QuestionOption {
            id: "1".into(),
            label: "No".into(),
            ..Default::default()
        });
        q.header = "Gateway".into();
        let pending = PendingInteraction {
            questions: vec![q.clone()],
            ..Default::default()
        };
        // The prompt sits in the transcript; its options dock beside the composer.
        let mut tree = Tree {
            nodes: vec![
                node(None, "AXWebArea", ""),
                node(Some(0), "AXGroup", ""),
                node(
                    Some(1),
                    "AXStaticText",
                    "Which gateway should run the secret job?",
                ),
                node(Some(0), "AXGroup", ""),
                node(Some(3), "AXButton", "Yes"),
                node(Some(4), "AXRadioButton", "Yes"),
                node(Some(3), "AXButton", "No"),
                node(Some(3), "AXTextArea", "Ask anything"),
            ],
        };
        tree.nodes[7].composer = true;
        assert!(tree.form_for(&pending, &q, codex()).is_none());
        let miss = tree.form_miss(&pending, &q, codex());
        assert!(miss.contains("prompt_exact=1"), "{miss}");
        // The nested Yes button/radio pair is ambiguous; No is unique.
        assert!(miss.contains("options=2 [2c/2e 1c/1e]"), "{miss}");
        assert!(
            miss.contains("climb=[AXGroup:u0/z2/m0 AXWebArea:composer]"),
            "{miss}"
        );
        assert!(miss.contains("header_controls=0"), "{miss}");
        for text in ["gateway", "secret", "Yes", "No ", "Gateway", "Ask"] {
            assert!(!miss.contains(text), "{text} leaked into {miss}");
        }
    }
    #[test]
    fn collapsed_optional_question_opens_by_exact_prompt_and_localized_button() {
        for label in ["Answer question", "回答问题", "回答問題"] {
            let (mut tree, mut pending) = collapsed_question(label);
            tree.nodes[7].composer = true;
            let q = pending.questions[0].clone();
            assert_eq!(tree.question_opener(&pending, &q, codex()), Some(5));
            assert_eq!(tree.question_opener(&pending, &q, claude()), None);
            pending.optional = false;
            assert_eq!(tree.question_opener(&pending, &q, codex()), None);
            pending.optional = true;
            tree.nodes[5].enabled = false;
            assert_eq!(tree.question_opener(&pending, &q, codex()), None);
        }
    }
    #[test]
    fn optional_prompt_requires_all_static_siblings_in_order() {
        let (mut tree, mut pending) = collapsed_question("Answer question");
        pending.questions[0].prompt = "Which option?".into();
        let q = &pending.questions[0];
        tree.nodes[3].labels = vec!["Which".into()];
        tree.nodes.push(node(Some(2), "AXStaticText", "option?"));
        assert_eq!(tree.question_opener(&pending, q, codex()), Some(5));
        tree.nodes[8].parent = Some(1);
        assert_eq!(tree.question_opener(&pending, q, codex()), None);
        tree.nodes[8].parent = Some(2);
        tree.nodes.swap(3, 8);
        assert_eq!(tree.question_opener(&pending, q, codex()), None);
        tree.nodes.swap(3, 8);
        tree.nodes.push(node(Some(2), "AXStaticText", "extra"));
        assert_eq!(tree.question_opener(&pending, q, codex()), None);
        tree.nodes.pop();
        tree.nodes[5] = node(Some(4), "AXRadioButton", "Yes");
        tree.nodes[6].labels.clear();
        assert!(tree.form_for(&pending, q, codex()).is_some());
        assert!(tree.form_for(&pending, q, claude()).is_none());
        tree.nodes[8].role = "AXButton".into();
        assert!(tree.form_for(&pending, q, codex()).is_none());
    }

    #[test]
    fn opener_does_not_cross_another_card_to_historical_prompt_text() {
        let (mut tree, pending) = collapsed_question("Answer question");
        let q = &pending.questions[0];
        tree.nodes[3].labels = vec!["Unrelated question?".into()];
        tree.nodes.push(node(Some(0), "AXStaticText", "First?"));
        assert_eq!(tree.question_opener(&pending, q, codex()), None);
        tree.nodes[3].labels = vec!["First? extra words".into()];
        assert_eq!(tree.question_opener(&pending, q, codex()), None);
    }
    #[test]
    fn opener_rejects_ambiguous_cards_composer_and_already_open_forms() {
        let (mut tree, pending) = collapsed_question("Answer question");
        let q = &pending.questions[0];
        tree.nodes.extend([
            node(Some(0), "AXGroup", ""),
            node(Some(8), "AXStaticText", "First?"),
            node(Some(8), "AXButton", "Answer question"),
        ]);
        assert_eq!(tree.question_opener(&pending, q, codex()), None);
        tree.nodes.truncate(8);
        tree.nodes[7].parent = Some(1);
        tree.nodes[7].composer = true;
        assert_eq!(tree.question_opener(&pending, q, codex()), None);
        tree.nodes[7].parent = Some(0);
        tree.nodes.push(node(Some(1), "AXRadioButton", "Yes"));
        assert!(tree.form(q, codex()).is_some());
        assert_eq!(tree.question_opener(&pending, q, codex()), None);
    }
    #[test]
    fn codex_suggestion_does_not_wait_for_free_text_send_after_answering() {
        let q = question("0", "First?");
        let pending = PendingInteraction {
            optional: true,
            questions: vec![q.clone()],
            ..Default::default()
        };
        let plan = AnswerPlan {
            question: q.clone(),
            labels: vec!["Yes".into()],
            text: String::new(),
        };
        let mut tree = Tree {
            nodes: vec![
                node(None, "AXWebArea", ""),
                node(Some(0), "AXGroup", ""),
                node(Some(1), "AXStaticText", "First?"),
                node(Some(1), "AXRadioButton", "Yes"),
                node(Some(1), "AXButton", "Send"),
            ],
        };
        for enabled in [false, true] {
            tree.nodes[4].enabled = enabled;
            let form = tree.form(&q, codex()).unwrap();
            assert!(!tree.option_needs_submit(&form, codex(), &pending, &plan));
            assert!(!tree.option_needs_submit(&form, claude(), &pending, &plan));
            let required = PendingInteraction {
                optional: false,
                ..pending.clone()
            };
            assert!(tree.option_needs_submit(&form, claude(), &required, &plan));
        }
    }

    #[test]
    fn claude_next_step_buttons_use_exact_labels_and_need_no_submit() {
        let mut q = question("0", "现在部署吗？");
        q.options[0].label = "部署".into();
        q.options.push(muster_proto::v1::QuestionOption {
            id: "1".into(),
            label: "先不部署".into(),
            ..Default::default()
        });
        let pending = PendingInteraction {
            optional: true,
            questions: vec![q.clone()],
            ..Default::default()
        };
        let plan = AnswerPlan {
            question: q.clone(),
            labels: vec!["部署".into()],
            text: String::new(),
        };
        // A next-step card has a recap, a question and immediate action
        // buttons; the primary button may also contain a keyboard shortcut.
        let mut tree = Tree {
            nodes: vec![
                node(None, "AXWebArea", ""),
                node(Some(0), "AXGroup", ""),
                node(Some(1), "AXStaticText", "Checks passed."),
                node(Some(1), "AXStaticText", "现在部署吗？"),
                node(Some(1), "AXButton", "部署 ⌘ ↵"),
                node(Some(4), "AXStaticText", "部署"),
                node(Some(4), "AXStaticText", "⌘"),
                node(Some(4), "AXStaticText", "↵"),
                node(Some(1), "AXButton", "先不部署"),
                node(Some(0), "AXTextArea", "Prompt"),
                node(Some(0), "AXButton", "Send"),
            ],
        };
        tree.nodes[9].composer = true;
        let form = tree.form(&q, claude()).unwrap();
        assert_eq!(form.choices, vec![4, 8]);
        assert!(!tree.option_needs_submit(&form, claude(), &pending, &plan));
        tree.nodes[8].enabled = false;
        assert!(tree.form(&q, claude()).is_none());
        tree.nodes[8].enabled = true;
        tree.nodes[3].labels = vec!["Unrelated question".into()];
        assert!(tree.form(&q, claude()).is_none());
    }

    #[test]
    fn disabled_reply_submit_is_not_borrowed_from_another_card() {
        let mut q = question("0", "Reply to this question?");
        q.options.clear();
        q.allow_text = true;
        let mut tree = Tree {
            nodes: vec![
                node(None, "AXWebArea", ""),
                node(Some(0), "AXGroup", ""),
                node(Some(1), "AXStaticText", "Reply to this question?"),
                node(Some(1), "AXTextArea", "Reply…"),
                node(Some(1), "AXButton", "Send"),
                node(Some(0), "AXGroup", ""),
                node(Some(5), "AXStaticText", "Different question?"),
                node(Some(5), "AXButton", "Send"),
            ],
        };
        tree.nodes[4].enabled = false;
        let form = tree.form(&q, codex()).unwrap();
        assert_eq!(tree.command_control(&form, codex().submit, false), Some(4));
        assert_eq!(tree.command(&form, codex().submit), None);
        tree.nodes[4].enabled = true;
        assert_eq!(tree.command(&form, codex().submit), Some(4));
        tree.nodes.push(node(Some(1), "AXButton", "Send"));
        assert_eq!(tree.command_control(&form, codex().submit, false), None);
    }

    #[test]
    fn independent_async_cards_scope_identical_options_and_submit_buttons() {
        let q1 = question("0", "First?");
        let q2 = question("1", "Second?");
        let tree = Tree {
            nodes: vec![
                node(None, "AXWebArea", ""),
                node(Some(0), "AXGroup", ""),
                node(Some(1), "AXStaticText", "First?"),
                node(Some(1), "AXRadioButton", "Yes"),
                node(Some(1), "AXButton", "Submit"),
                node(Some(0), "AXGroup", ""),
                node(Some(5), "AXStaticText", "Second?"),
                node(Some(5), "AXRadioButton", "Yes"),
                node(Some(5), "AXButton", "Submit"),
            ],
        };
        let pending = PendingInteraction {
            questions: vec![q1.clone(), q2.clone()],
            ..Default::default()
        };
        for (q, button) in [(&q1, 4), (&q2, 8)] {
            let form = tree.form(q, codex()).unwrap();
            assert_eq!(tree.command(&form, codex().submit), Some(button));
            assert!(tree.individual_submit(&form, &pending, q, codex()));
        }
    }
    #[test]
    fn shared_submit_is_not_a_per_question_submit_and_aliases_are_deduplicated() {
        let q1 = question("0", "First?");
        let q2 = question("1", "Second?");
        let mut tree = Tree {
            nodes: vec![
                node(None, "AXWebArea", ""),
                node(Some(0), "AXGroup", ""),
                node(Some(1), "AXGroup", ""),
                node(Some(2), "AXStaticText", "First?"),
                node(Some(2), "AXRadioButton", "Yes"),
                node(Some(1), "AXGroup", ""),
                node(Some(5), "AXStaticText", "Second?"),
                node(Some(5), "AXRadioButton", "Yes"),
                node(Some(1), "AXButton", "Submit"),
            ],
        };
        tree.nodes[8].labels.push("Submit answers".into());
        let pending = PendingInteraction {
            questions: vec![q1.clone(), q2],
            ..Default::default()
        };
        let form = tree.form(&q1, codex()).unwrap();
        assert_eq!(tree.command(&form, codex().submit), Some(8));
        assert!(!tree.individual_submit(&form, &pending, &q1, codex()));
        tree.nodes.push(node(Some(1), "AXTextArea", "Ask anything"));
        tree.nodes.last_mut().unwrap().composer = true;
        assert!(
            tree.command(&form, codex().submit).is_none(),
            "must never reach the main composer"
        );
    }
    #[test]
    fn claude_question_lookup_excludes_history_and_sidebar_back() {
        let first = question("0", "First?");
        let second = question("1", "Second?");
        let third = question("2", "Third?");
        let pending = PendingInteraction {
            questions: vec![first.clone(), second.clone(), third.clone()],
            ..Default::default()
        };
        // Sanitized structure from the live Mac-B 2/3 form: history contains
        // every prompt, but only the current form owns option buttons and Back.
        let mut tree = Tree {
            nodes: vec![
                node(None, "AXWebArea", ""),
                node(Some(0), "AXButton", "Back"),
                node(Some(0), "AXGroup", ""),
                node(Some(2), "AXStaticText", "First?"),
                node(Some(2), "AXStaticText", "Second?"),
                node(Some(2), "AXStaticText", "Third?"),
                node(Some(0), "AXGroup", ""),
                node(Some(6), "AXStaticText", "2"),
                node(Some(6), "AXStaticText", "Second?"),
                node(Some(6), "AXButton", "Yes details 1"),
                node(Some(9), "AXStaticText", "Yes"),
                node(Some(6), "AXButton", "Back"),
                node(Some(6), "AXButton", "Next"),
                node(Some(0), "AXTextArea", "Prompt"),
            ],
        };
        tree.nodes[12].enabled = false;
        tree.nodes[13].composer = true;
        assert!(tree.form(&first, claude()).is_none());
        let (visible, form) = tree.visible_question(&pending, claude()).unwrap();
        assert_eq!(visible.id, "1");
        assert_eq!(form.choices, vec![9]);
        assert_eq!(tree.command(&form, &["Back"]), Some(11));
        assert_eq!(tree.command(&form, &["Next"]), None);
        assert!(tree.form(&second, claude()).is_some());
        assert!(tree.form(&third, claude()).is_none());
        assert!(tree.form(&first, claude()).is_none());
        // A nonadjacent page or partial option list cannot acknowledge a press.
        tree.nodes[8].labels = vec!["Third?".into()];
        assert!(tree.form(&second, claude()).is_none());
        tree.nodes[10].labels = vec!["Different answer".into()];
        assert!(tree.form(&third, claude()).is_none());
    }

    #[test]
    fn claude_final_option_requires_its_separate_enabled_submit() {
        let q = question("2", "Third?");
        // Captured Mac-B structure: ordinary option buttons expose no checked
        // value, while a distinct Submit exists but starts disabled.
        let mut tree = Tree {
            nodes: vec![
                node(None, "AXWebArea", ""),
                node(Some(0), "AXGroup", ""),
                node(Some(1), "AXStaticText", "Third?"),
                node(Some(1), "AXButton", "Yes"),
                node(Some(1), "AXButton", "Submit"),
            ],
        };
        tree.nodes[4].enabled = false;
        let form = tree
            .ready_form(&PendingInteraction::default(), &q, claude(), false)
            .unwrap();
        assert_eq!(tree.command_control(&form, claude().submit, false), Some(4));
        assert!(
            tree.ready_form(&PendingInteraction::default(), &q, claude(), true)
                .is_none()
        );
        // No selected-value echo is needed: only the required next control.
        tree.nodes[4].enabled = true;
        let form = tree
            .ready_form(&PendingInteraction::default(), &q, claude(), true)
            .unwrap();
        assert_eq!(tree.command(&form, claude().submit), Some(4));
        tree.nodes[2].labels = vec!["Different question".into()];
        assert!(
            tree.ready_form(&PendingInteraction::default(), &q, claude(), true)
                .is_none()
        );
    }

    #[test]
    fn claude_radio_page_selects_then_activates_its_own_next_by_keyboard() {
        // A two-question page as the failed answers' logs imply (ADR 0006):
        // radio options with text children and the page's own Back and Next.
        // The second prompt is not in the tree until Next acts.
        let mut second = question("1", "Second?");
        second.options[0].label = "Later".into();
        let pending = PendingInteraction {
            questions: vec![question("0", "First?"), second.clone()],
            ..Default::default()
        };
        let mut no = question("0", "First?");
        no.options.push(muster_proto::v1::QuestionOption {
            id: "1".into(),
            label: "No".into(),
            ..Default::default()
        });
        let tree = Tree {
            nodes: vec![
                node(None, "AXWebArea", ""),
                node(Some(0), "AXGroup", ""),
                node(Some(1), "AXStaticText", "First?"),
                node(Some(1), "AXRadioButton", ""),
                node(Some(3), "AXStaticText", "Yes"),
                node(Some(1), "AXRadioButton", ""),
                node(Some(5), "AXStaticText", "No"),
                node(Some(1), "AXButton", "Back"),
                node(Some(1), "AXButton", "Next"),
                node(Some(0), "AXTextArea", "Prompt"),
            ],
        };
        let form = tree.form_for(&pending, &no, claude()).unwrap();
        assert_eq!(form.choices, vec![3, 5]);
        let plan = AnswerPlan {
            question: no.clone(),
            labels: vec!["Yes".into()],
            text: String::new(),
        };
        // A radio press only selects: the answer moves on through Next.
        assert!(!tree.answers_on_press(&form, claude(), &pending, &plan));
        let cards = claude();
        assert!(cards.paged && cards.commands_via_focused_space);
        assert_eq!(tree.command(&form, cards.next), Some(8));
        assert_eq!(tree.command(&form, cards.back), Some(7));
        assert!(tree.form_for(&pending, &second, claude()).is_none());
        // Plain option buttons still answer on press.
        let mut buttons = tree;
        buttons.nodes[3].role = "AXButton".into();
        buttons.nodes[5].role = "AXButton".into();
        let form = buttons.form_for(&pending, &no, claude()).unwrap();
        assert!(buttons.answers_on_press(&form, claude(), &pending, &plan));
    }

    #[test]
    fn claude_single_choice_checkboxes_advance_once_and_wait_for_send_all() {
        let first = question("0", "First?");
        let second = question("1", "Second?");
        let mut pending = PendingInteraction {
            questions: vec![first.clone(), second.clone()],
            ..Default::default()
        };
        let mut tree = Tree {
            nodes: vec![
                node(None, "AXGroup", ""),
                node(Some(0), "AXStaticText", "First?"),
                node(Some(0), "AXCheckBox", "Yes"),
                node(Some(0), "AXButton", "Next question"),
                node(Some(0), "AXButton", "Skip"),
            ],
        };
        let mut plan = AnswerPlan {
            question: first,
            labels: vec!["Yes".into()],
            text: String::new(),
        };
        let form = tree.form_for(&pending, &plan.question, claude()).unwrap();
        assert!(tree.answers_on_press(&form, claude(), &pending, &plan));
        assert!(!tree.answers_on_press(&form, codex(), &pending, &plan));
        pending.questions[0].multi_select = true;
        plan.question.multi_select = true;
        assert!(!tree.answers_on_press(&form, claude(), &pending, &plan));
        tree.nodes[1].labels[0] = "Second?".into();
        plan.question = second;
        let form = tree.form_for(&pending, &plan.question, claude()).unwrap();
        assert!(!tree.answers_on_press(&form, claude(), &pending, &plan));
        tree.nodes[3].enabled = false;
        assert!(
            tree.ready_form(&pending, &plan.question, claude(), true)
                .is_none()
        );
        tree.nodes[4].labels[0] = "Send all".into();
        assert_eq!(tree.command(&form, claude().submit), Some(4));
        assert!(tree.command(&form, codex().submit).is_none());
        tree.nodes[4].enabled = false;
        tree.nodes[2].labels[0] = "Send all".into();
        assert!(tree.command(&form, claude().submit).is_none());
    }

    #[test]
    fn claude_checkbox_name_can_include_the_exact_option_description() {
        let mut q = question("0", "Which color?");
        q.options[0].label = "Blue (Recommended)".into();
        q.options[0].description = "Choose Blue".into();
        q.options.push(muster_proto::v1::QuestionOption {
            id: "1".into(),
            label: "Green".into(),
            description: "Choose Green".into(),
            ..Default::default()
        });
        let mut tree = Tree {
            nodes: vec![
                node(None, "AXGroup", ""),
                node(Some(0), "AXStaticText", "Which color?"),
                node(Some(0), "AXCheckBox", "Blue Choose Blue"),
                node(Some(0), "AXCheckBox", "Green Choose Green"),
            ],
        };
        assert_eq!(tree.form(&q, claude()).unwrap().choices, [2, 3]);
        q.options[0].label = "Blue".into();
        assert!(tree.form(&q, codex()).is_none());
        tree.nodes[2].labels[0] = "Blue Choose Blue again".into();
        assert!(tree.form(&q, claude()).is_none());
        tree.nodes[2].labels[0] = "Blue Choose Blue".into();
        tree.nodes[2].role = "AXButton".into();
        assert!(tree.form(&q, claude()).is_none());
        tree.nodes[2].role = "AXCheckBox".into();
        tree.nodes.push(node(Some(0), "AXCheckBox", "Blue"));
        assert!(tree.form(&q, claude()).is_none());
    }

    #[test]
    fn claude_recommendation_badge_preserves_the_exact_option_binding() {
        let mut q = question("0", "Which color?");
        q.options[0].label = "Blue (Recommended)".into();
        q.options.push(muster_proto::v1::QuestionOption {
            id: "1".into(),
            label: "Green".into(),
            ..Default::default()
        });
        let mut tree = Tree {
            nodes: vec![
                node(None, "AXGroup", ""),
                node(Some(0), "AXStaticText", "Which color?"),
                node(Some(0), "AXRadioButton", ""),
                node(Some(2), "AXStaticText", "Blue"),
                node(Some(2), "AXStaticText", "Recommended"),
                node(Some(0), "AXRadioButton", "Green"),
            ],
        };
        assert_eq!(tree.form(&q, claude()).unwrap().choices, [2, 5]);
        assert!(tree.form(&q, codex()).is_none());
        tree.nodes[3].labels[0] = "Blue (Recommended)".into();
        assert_eq!(tree.form(&q, claude()).unwrap().choices, [2, 5]);
        tree.nodes[3].labels[0] = "Blue sky".into();
        assert!(tree.form(&q, claude()).is_none());
        tree.nodes[3].labels[0] = "Blue".into();
        tree.nodes
            .push(node(Some(0), "AXRadioButton", "Blue (Recommended)"));
        assert!(tree.form(&q, claude()).is_none());
        tree.nodes.pop();
        q.options[1].label = "Blue".into();
        assert!(tree.form(&q, claude()).is_none());
        q.options[1].label = "Green (Recommended)".into();
        assert!(tree.form(&q, claude()).is_none());
        q.options[1].label = "Green".into();
        for footer in [
            "Next",
            "Skip",
            "跳过",
            "Previous question",
            "Submit",
            "Other",
        ] {
            q.options[0].label = format!("{footer} (Recommended)");
            tree.nodes[2] = node(Some(0), "AXButton", footer);
            assert!(tree.form(&q, claude()).is_none());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn paged_question_waits_for_controls_and_never_reuses_a_stale_page() {
        use crate::questions::wait_for_page;
        let pending = PendingInteraction {
            questions: vec![question("0", "First?"), question("1", "Second?")],
            ..Default::default()
        };
        let page = |prompt: &str, back: bool| {
            let mut tree = Tree {
                nodes: vec![
                    node(None, "AXGroup", ""),
                    node(Some(0), "AXStaticText", prompt),
                    node(Some(0), "AXRadioButton", "Yes"),
                    node(Some(0), "AXButton", "Previous question"),
                ],
            };
            tree.nodes[3].enabled = back;
            tree
        };
        let mut ambiguous = page("First?", true);
        ambiguous
            .nodes
            .push(node(Some(0), "AXStaticText", "Second?"));
        let mut frames = [
            Tree { nodes: vec![] },
            ambiguous,
            page("Second?", false),
            page("Second?", true),
            page("Second?", true),
            page("First?", false),
        ]
        .into_iter();
        let mut reads = || Ok(frames.next().expect("no extra reads"));
        let mut refreshes = 0;
        let mut refresh = || {
            refreshes += 1;
            Ok(())
        };
        let (_, index, _) = wait_for_page(&pending, claude(), None, &mut reads, &mut refresh)
            .await
            .unwrap();
        assert_eq!(index, 1);
        let (_, index, _) = wait_for_page(&pending, claude(), Some(0), &mut reads, &mut refresh)
            .await
            .unwrap();
        assert_eq!(index, 0);
        assert_eq!(refreshes, 4);

        let start = tokio::time::Instant::now();
        let stale = wait_for_page(
            &pending,
            claude(),
            Some(0),
            || Ok(page("Second?", true)),
            || Ok(()),
        )
        .await;
        assert!(matches!(stale, Err(crate::Error::Unavailable(_))));
        assert_eq!(start.elapsed(), std::time::Duration::from_secs(3));
        let revoked = crate::control_guard::scope(
            std::sync::Arc::new(|| false),
            wait_for_page::<()>(
                &pending,
                claude(),
                None,
                || panic!("read after revocation"),
                || panic!("refresh after revocation"),
            ),
        )
        .await;
        assert!(revoked.is_err());
    }

    /// Claude's current paged card (its own frontend, 2026-12): a pager
    /// in the header ("Previous question", "1 of 2", "Next question") and a
    /// footer with Skip and Next, or Submit on the last page. There is no
    /// Back. Before ADR 0020 the second page offered no Back, so an answer
    /// that found the card there was refused, and the first page's Next
    /// was ambiguous with the pager's "Next question".
    #[test]
    fn claude_pager_steps_back_and_the_footer_next_is_the_command() {
        let first = question("0", "First?");
        let mut second = question("1", "Second?");
        second.options[0].label = "Later".into();
        let pending = PendingInteraction {
            questions: vec![first.clone(), second.clone()],
            ..Default::default()
        };
        let page = |prompt: &str, option: &str, at_start: bool, last: &str| {
            let mut tree = Tree {
                nodes: vec![
                    node(None, "AXWebArea", ""),
                    node(Some(0), "AXGroup", ""),
                    node(Some(1), "AXButton", "Previous question"),
                    node(
                        Some(1),
                        "AXStaticText",
                        if at_start { "1 of 2" } else { "2 of 2" },
                    ),
                    node(Some(1), "AXButton", "Next question"),
                    node(Some(1), "AXStaticText", prompt),
                    node(Some(1), "AXRadioButton", ""),
                    node(Some(6), "AXStaticText", option),
                    node(Some(1), "AXButton", "Skip"),
                    node(Some(1), "AXButton", last),
                    node(Some(0), "AXTextArea", "Prompt"),
                ],
            };
            // The pager's arrow is disabled at its end.
            tree.nodes[if at_start { 2 } else { 4 }].enabled = false;
            tree.nodes[10].composer = true;
            tree
        };
        let cards = claude();

        let one = page("First?", "Yes", true, "Next");
        let form = one.form_for(&pending, &first, cards).unwrap();
        assert_eq!(one.visible_question(&pending, cards).unwrap().0.id, "0");
        assert_eq!(one.command(&form, cards.next), Some(9));
        assert_eq!(one.command(&form, cards.back), None);

        // The card was left on its second page: Back is the pager's arrow,
        // and that page has Submit but no Next.
        let two = page("Second?", "Later", false, "Submit");
        assert!(two.form_for(&pending, &first, cards).is_none());
        let (visible, form) = two.visible_question(&pending, cards).unwrap();
        assert_eq!(visible.id, "1");
        assert_eq!(two.command(&form, cards.back), Some(2));
        assert_eq!(two.command(&form, cards.submit), Some(9));
        assert_eq!(two.command(&form, cards.next), None);

        // A disabled footer Next is still the command: the pager's arrow
        // never stands in for it.
        let mut unanswered = page("First?", "Yes", true, "Next");
        unanswered.nodes[9].enabled = false;
        let form = unanswered.form_for(&pending, &first, cards).unwrap();
        assert_eq!(unanswered.command(&form, cards.next), None);
        assert_eq!(
            unanswered.command_control(&form, cards.next, false),
            Some(9)
        );

        // Two controls of the preferred name stay ambiguous; a later name
        // does not break the tie.
        let mut twice = page("First?", "Yes", true, "Next");
        twice.nodes[8] = node(Some(1), "AXButton", "Next");
        let form = twice.form_for(&pending, &first, cards).unwrap();
        assert_eq!(twice.command(&form, cards.next), None);
    }

    #[test]
    fn missing_wrap_reply_requires_a_plain_choice_and_an_absent_card() {
        let mut p = crate::claude_cards::wrap_up(&serde_json::json!({"recap":"Checked.","ask":"Continue the example?","actions":[{"label":"Proceed","message":"Longer provider text"},{"label":"Wait"}]}),"w","s").unwrap();
        let mut tree = Tree {
            nodes: vec![
                node(None, "AXWebArea", ""),
                node(Some(0), "AXTextArea", "Prompt"),
            ],
        };
        tree.nodes[1].composer = true;
        let plan = |p: &PendingInteraction| AnswerPlan {
            question: p.questions[0].clone(),
            labels: vec![p.questions[0].options[0].label.clone()],
            text: String::new(),
        };
        assert_eq!(
            tree.missing_wrap_reply(&p, &plan(&p), claude()),
            Some("Proceed")
        );
        for text in ["Continue the example?", "Continue the", "Wait"] {
            tree.nodes.push(node(Some(0), "AXStaticText", text));
            assert!(tree.missing_wrap_reply(&p, &plan(&p), claude()).is_none());
            tree.nodes.pop();
        }
        let original = plan(&p);
        p.questions[0].options[0].id = "action:commit".into();
        assert!(tree.missing_wrap_reply(&p, &original, claude()).is_none());
        assert!(tree.missing_wrap_reply(&p, &plan(&p), claude()).is_none());
        p.questions[0].options[0].id = "0".into();
        p.questions[0].options[0].label = "/command".into();
        assert!(tree.missing_wrap_reply(&p, &plan(&p), claude()).is_none());
        p.questions[0].options[0].label = "Proceed".into();
        tree.nodes[1].composer = false;
        assert!(tree.missing_wrap_reply(&p, &plan(&p), claude()).is_none());
    }

    #[test]
    fn wrap_matches_combined_recap_ask_and_never_a_historical_or_sidebar_button() {
        let p=crate::claude_cards::wrap_up(&serde_json::json!({"recap":"Checked.","ask":"Continue?","blocked":true,"actions":[{"action":"commit"}]}),"w","s").unwrap();
        let mut tree = Tree {
            nodes: vec![
                node(None, "AXWebArea", ""),
                node(Some(0), "AXGroup", ""),
                node(Some(1), "AXStaticText", "Continue?"),
                node(Some(1), "AXButton", "Commit"),
                node(Some(0), "AXGroup", ""),
                node(Some(4), "AXStaticText", "Checked. Continue?"),
                node(Some(4), "AXButton", "Commit changes"),
                node(Some(0), "AXTextArea", "Prompt"),
            ],
        };
        tree.nodes[7].composer = true;
        let form = tree.form_for(&p, &p.questions[0], claude()).unwrap();
        assert_eq!(form.choices, vec![6]);
        tree.nodes[6].enabled = false;
        assert!(tree.form_for(&p, &p.questions[0], claude()).is_none());
        tree.nodes[6].enabled = true;
        tree.nodes.push(node(Some(0), "AXGroup", ""));
        tree.nodes
            .push(node(Some(8), "AXStaticText", "Checked. Continue?"));
        tree.nodes.push(node(Some(8), "AXButton", "Commit"));
        assert!(tree.form_for(&p, &p.questions[0], claude()).is_none());
    }
    #[test]
    fn proposal_buttons_are_bound_to_title_and_offer_is_immediate() {
        let p = crate::claude_cards::proposal(
            &serde_json::json!({"title":"Review this","initiation":"offer"}),
            "o",
            "s",
            false,
        )
        .unwrap();
        let tree = Tree {
            nodes: vec![
                node(None, "AXWebArea", ""),
                node(Some(0), "AXGroup", ""),
                node(Some(1), "AXStaticText", "Review this"),
                node(Some(1), "AXButton", "New session"),
                node(Some(1), "AXButton", "Do it here"),
            ],
        };
        assert_eq!(
            tree.form_for(&p, &p.questions[0], claude())
                .unwrap()
                .choices,
            vec![3, 4]
        );
        assert!(crate::questions::immediate_response(
            claude(),
            &p,
            &p.questions[0]
        ));
    }
    #[test]
    fn task_expansion_requires_explicit_disclosure_metadata_and_unique_title() {
        let p = crate::claude_cards::proposal(
            &serde_json::json!({"title":"Task","initiation":"own_initiative"}),
            "p",
            "s",
            false,
        )
        .unwrap();
        let mut tree = Tree {
            nodes: vec![
                node(None, "AXWebArea", ""),
                node(Some(0), "AXButton", "Task"),
            ],
        };
        assert!(
            tree.question_opener(&p, &p.questions[0], claude())
                .is_none()
        );
        tree.nodes[1].collapsed = true;
        assert_eq!(tree.question_opener(&p, &p.questions[0], claude()), Some(1));
        let mut duplicate = node(Some(0), "AXButton", "Task");
        duplicate.collapsed = true;
        tree.nodes.push(duplicate);
        assert!(
            tree.question_opener(&p, &p.questions[0], claude())
                .is_none()
        );
    }

    #[test]
    fn historical_proposal_can_load_earlier_rows_without_guessing_a_task_action() {
        let mut p = crate::claude_cards::proposal(
            &serde_json::json!({"title":"修正 1.18.2 文档与补齐 Filter 契约","initiation":"own_initiative"}),
            "p", "s", false,
        ).unwrap();
        p.questions[0].id = "claude:proposal:task_906e6165".into();
        let mut tree = Tree {
            nodes: vec![
                node(None, "AXWebArea", ""),
                node(Some(0), "AXButton", "Load earlier messages"),
                node(Some(0), "AXButton", "New session"),
            ],
        };
        assert!(tree.form_for(&p, &p.questions[0], claude()).is_none());
        assert_eq!(tree.earlier_messages(&p.questions[0]), Some(1));
        let mut ordinary = p.questions[0].clone();
        ordinary.id = "claude:wrap_up".into();
        assert_eq!(tree.earlier_messages(&ordinary), None);
        tree.nodes
            .push(node(Some(0), "AXButton", "Load earlier messages"));
        assert_eq!(tree.earlier_messages(&p.questions[0]), None);
    }

    #[test]
    fn current_proposal_dismissal_requires_the_exact_task_title() {
        let p = crate::claude_cards::proposal(
            &serde_json::json!({"title":"修正 1.18.2 文档与补齐 Filter 契约","initiation":"own_initiative"}),
            "p", "s", false,
        ).unwrap();
        let q = &p.questions[0];
        // Mac-A native AX shape after loading the two earlier message pages.
        let mut tree = Tree {
            nodes: vec![
                node(None, "AXWebArea", ""),
                node(Some(0), "AXGroup", "1 suggested task"),
                node(Some(1), "AXStaticText", "New session"),
                node(Some(1), "AXPopUpButton", &q.prompt),
                node(
                    Some(1),
                    "AXButton",
                    &format!("Dismiss suggestion {}", q.prompt),
                ),
                node(Some(1), "AXPopUpButton", "Options"),
                node(Some(1), "AXButton", "Do it here"),
                node(Some(1), "AXButton", "Start"),
            ],
        };
        assert_eq!(tree.form_for(&p, q, claude()).unwrap().choices, vec![7, 4]);
        tree.nodes[4].labels = vec!["Dismiss suggestion A different task".into()];
        assert!(tree.form_for(&p, q, claude()).is_none());
        tree.nodes[4].labels = vec![format!("Dismiss suggestion {}", q.prompt)];
        tree.nodes
            .push(node(Some(1), "AXButton", &tree.nodes[4].labels[0]));
        assert!(tree.form_for(&p, q, claude()).is_none());
    }

    // --- The reading, on recordings ---------------------------------

    use crate::ax_engine::capture::{Descent, Facts};
    use crate::ax_engine::host::replay::{Fault, ReplayHost};
    use crate::ax_engine::host::{AxHost, Reading};
    use crate::ax_engine::plan;
    use crate::desktop_chat::tests::tree as recording;
    use crate::desktop_chat::{AxNode, AxTree};
    use crate::native_scan::ScanStop;
    use std::time::Duration;

    const QUESTION: &str = include_str!("../../tests/fixtures/ax/claude-code-question.dump");
    const LONG: Duration = Duration::from_secs(2);

    /// The conversation's web area of a recording: the one that holds the
    /// composer.
    fn conversation(tree: &AxTree, controls: &Controls) -> usize {
        let areas: Vec<_> = (0..tree.nodes.len())
            .filter(|&i| tree.nodes[i].role == "AXWebArea")
            .filter(|&i| {
                tree.preorder(i)
                    .into_iter()
                    .any(|j| controls.composer.matches(&tree.nodes[j]))
            })
            .collect();
        assert_eq!(areas.len(), 1);
        areas[0]
    }

    fn enter(_: &AxTree, _: usize) -> Descent {
        Descent::Enter
    }

    /// The form walk of the conversation in `host`, as the adapter takes
    /// it: a frame to find the area, then one capture below it.
    fn form_capture(host: &mut ReplayHost, area: usize, controls: &Controls) -> Capture {
        let frame = host
            .capture(None, Reading::Frame, LONG, &mut enter)
            .unwrap();
        let at = (0..frame.tree.nodes.len())
            .find(|&i| host.origin(&frame, i) == Some(area))
            .unwrap();
        let mut plan = plan::form(controls);
        host.capture(frame.node_ref(at), Reading::Form, LONG, &mut plan)
            .unwrap()
    }

    /// The recorded card's first page: a prompt, two options, the free-text
    /// option with its field, and Next. The recording is redacted, so the
    /// question is asked in its placeholders.
    fn recorded_question() -> (PendingInteraction, InteractionQuestion) {
        let mut q = question("0", "value-64");
        q.options[0].label = "value-68".into();
        q.options.push(muster_proto::v1::QuestionOption {
            id: "1".into(),
            label: "value-70".into(),
            ..Default::default()
        });
        let pending = PendingInteraction {
            questions: vec![q.clone()],
            ..Default::default()
        };
        (pending, q)
    }

    #[test]
    fn the_recorded_question_card_is_found_in_one_form_capture() {
        let source = recording(QUESTION);
        let area = conversation(&source, &CLAUDE);
        let below = source.preorder(area).len();
        let mut host = ReplayHost::new(vec![source]);
        let capture = form_capture(&mut host, area, &CLAUDE);
        assert!(capture.complete());
        assert_eq!(host.log.last(), Some(&(Reading::Form, area)));
        // The side panel is kept as one node and nothing below it is read.
        assert_eq!((below, capture.tree.nodes.len()), (1007, 814));
        let kept: Vec<_> = (0..capture.tree.nodes.len())
            .filter(|&i| capture.facts[i].kept)
            .map(|i| capture.tree.nodes[i].subrole.as_str())
            .collect();
        assert_eq!(kept, ["AXLandmarkComplementary"]);

        let tree = Tree::of(&capture, &CLAUDE, |_| Some(())).unwrap();
        assert_eq!(tree.nodes.len(), capture.tree.nodes.len());
        assert_eq!(tree.nodes.iter().filter(|n| n.composer).count(), 1);
        let (pending, q) = recorded_question();
        // The prompt is also in the transcript above the card; only the
        // card offers the options.
        let prompts = tree
            .nodes
            .iter()
            .filter(|n| n.labels.iter().any(|l| l == "value-64"))
            .count();
        assert_eq!(prompts, 2);
        let form = tree.form_for(&pending, &q, claude()).unwrap();
        let title = |i: usize| capture.tree.nodes[i].title.as_str();
        assert_eq!(
            form.choices.iter().map(|&i| title(i)).collect::<Vec<_>>(),
            ["text-92", "text-93"]
        );
        assert_eq!(title(form.other.unwrap()), "text-94");
        let editor = &capture.tree.nodes[form.editor.unwrap()];
        assert_eq!(
            (editor.role.as_str(), editor.description.as_str()),
            ("AXTextArea", "text-95")
        );
        // The first page has Next and neither Back nor Submit.
        let next = tree.command(&form, claude().next).unwrap();
        assert_eq!(title(next), "Next");
        assert!(tree.command(&form, claude().back).is_none());
        assert!(
            tree.command_control(&form, claude().submit, false)
                .is_none()
        );
        // Each control is named by a node of this capture, which is what
        // the adapter presses.
        for index in form.choices.iter().copied().chain([next]) {
            let node = capture.node_ref(index).unwrap();
            assert_eq!(host.origin_of(node), host.origin(&capture, index));
            assert!(host.pressable(node));
        }
        // A question the card does not show has no form here.
        let mut other = q.clone();
        other.prompt = "value-65".into();
        assert!(tree.form_for(&pending, &other, claude()).is_none());
    }

    #[test]
    fn a_form_walk_that_could_not_read_a_node_decides_nothing() {
        let source = recording(QUESTION);
        let area = conversation(&source, &CLAUDE);
        // The option's own button answers "invalid" during the form walk,
        // the second capture of the look.
        let button = (0..source.nodes.len())
            .find(|&i| source.nodes[i].title == "text-92")
            .unwrap();
        let mut host = ReplayHost::new(vec![source]);
        host.fault(Fault::Read {
            capture: 2,
            node: button,
            code: -25202,
        });
        let capture = form_capture(&mut host, area, &CLAUDE);
        assert_eq!(capture.stop, Some(ScanStop::NodeRead(Some(-25202))));
        assert!(Tree::of(&capture, &CLAUDE, |_| Some(())).is_none());
        // The same walk again, once the app answers, is whole.
        let capture = form_capture(&mut host, area, &CLAUDE);
        assert!(Tree::of(&capture, &CLAUDE, |_| Some(())).is_some());
    }

    /// A Windows snapshot is a tree as a capture is; the adapter's own
    /// composer and the profile's both bound the form, and a partial read
    /// or a missing element decides nothing.
    #[test]
    fn a_window_snapshot_is_a_tree_bounded_by_either_composer() {
        let node = |parent: Option<usize>, role: &str, title: &str| AxNode {
            role: role.into(),
            title: title.into(),
            value: if role == "AXStaticText" {
                title.into()
            } else {
                String::new()
            },
            parent,
            enabled: true,
            ..Default::default()
        };
        let mut ax = crate::desktop_chat::AxTree {
            nodes: vec![
                node(None, "AXWebArea", ""),
                node(Some(0), "AXGroup", ""),
                node(Some(1), "AXStaticText", "First?"),
                node(Some(1), "AXRadioButton", "Yes"),
                node(Some(1), "AXButton", "Submit"),
                node(Some(0), "AXTextArea", ""),
                node(Some(0), "AXTextArea", "Ask anything"),
            ],
            complete: true,
        };
        let q = question("0", "First?");
        let pending = PendingInteraction {
            questions: vec![q.clone()],
            ..Default::default()
        };
        let tree = Tree::of_snapshot(&ax, &CODEX, &[5], (0..7).collect()).unwrap();
        let composers: Vec<_> = (0..7).filter(|&i| tree.nodes[i].composer).collect();
        assert_eq!(composers, [5, 6]);
        assert_eq!(tree.nodes[2].labels, ["First?", "First?"]);
        let form = tree.ready_form(&pending, &q, codex(), true).unwrap();
        assert_eq!((form.root, form.choices.as_slice()), (1, &[3][..]));
        assert_eq!(tree.command(&form, codex().submit), Some(4));
        // The card's controls are not reached from beside the composer.
        ax.nodes[4].parent = Some(0);
        let tree = Tree::of_snapshot(&ax, &CODEX, &[5], (0..7).collect()).unwrap();
        let form = tree.form_for(&pending, &q, codex()).unwrap();
        assert_eq!(tree.command(&form, codex().submit), None);
        assert!(Tree::of_snapshot(&ax, &CODEX, &[5], (0..6).collect()).is_none());
        ax.complete = false;
        assert!(Tree::of_snapshot(&ax, &CODEX, &[5], (0..7).collect()).is_none());
    }

    #[test]
    fn a_tree_is_the_capture_with_what_a_form_is_found_by() {
        let node = |parent: Option<usize>, role: &str, title: &str, value: &str| AxNode {
            role: role.into(),
            title: title.into(),
            value: value.into(),
            parent,
            enabled: role != "AXButton",
            ..Default::default()
        };
        let mut area = node(None, "AXWebArea", "", "");
        area.children = vec![1, 2, 3];
        let mut composer = node(Some(0), "AXTextArea", "", "a  draft\nof two lines");
        composer.description = "Prompt".into();
        let mut capture = Capture::recorded(
            AxTree {
                nodes: vec![
                    area,
                    node(Some(0), "AXStaticText", "", "  Which   one? "),
                    node(Some(0), "AXButton", "Task", " "),
                    composer,
                ],
                complete: true,
            },
            7,
        );
        capture.facts[2] = Facts {
            collapsed: true,
            ..Default::default()
        };
        let tree = Tree::of(&capture, &CLAUDE, Some).unwrap();
        let seen: Vec<_> = tree
            .nodes
            .iter()
            .map(|n| {
                (
                    n.element,
                    n.parent,
                    n.labels.join("|"),
                    n.enabled,
                    n.composer,
                    n.collapsed,
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                (0, None, String::new(), true, false, false),
                (1, Some(0), "Which one?".into(), true, false, false),
                (2, Some(0), "Task".into(), false, false, true),
                (
                    3,
                    Some(0),
                    "Prompt|a draft of two lines".into(),
                    true,
                    true,
                    false
                ),
            ]
        );
        // A node without an element cannot be acted on: no tree.
        assert!(Tree::of(&capture, &CLAUDE, |i| (i != 2).then_some(i)).is_none());
        capture.stop = Some(ScanStop::TimeLimit);
        assert!(Tree::of(&capture, &CLAUDE, Some).is_none());
    }
}
