//! Input state belongs to one projected interaction. The core validates the answers.
use super::*;
use muster_proto::v1::{InteractionQuestion, PendingInteraction, QuestionAnswer};
use std::collections::HashMap;

struct Answer {
    selected: Vec<String>,
    text: Option<Entity<InputState>>,
}
struct Form {
    questions: Vec<InteractionQuestion>,
    answers: Vec<Answer>,
}

#[derive(Default)]
pub(super) struct Cards(HashMap<String, Form>);

impl Cards {
    pub(super) fn update(
        &mut self,
        chat: &app::ChatView,
        window: &mut Window,
        cx: &mut Context<Desktop>,
    ) {
        self.0.retain(|id, old| {
            chat.interactions
                .iter()
                .any(|i| i.id == *id && old.questions == i.questions)
        });
        for card in &chat.interactions {
            if card.questions.is_empty() {
                continue;
            }
            self.0.entry(card.id.clone()).or_insert_with(|| Form {
                questions: card.questions.clone(),
                answers: card
                    .questions
                    .iter()
                    .map(|q| Answer {
                        selected: vec![],
                        text: q.allow_text.then(|| {
                            cx.new(|cx| {
                                InputState::new(window, cx)
                                    .placeholder(t("Your answer", "输入回答"))
                            })
                        }),
                    })
                    .collect(),
            });
        }
    }
}

fn actions(card: &PendingInteraction, disabled: bool, cx: &Context<Desktop>) -> Div {
    let mut buttons = row().flex_wrap();
    for option in &card.actions {
        buttons = buttons.child(
            action(
                format!("respond-{}-{}", card.id, option.id),
                option.label.clone(),
                It::AgentRespond(app::AgentRespond {
                    interaction: card.id.clone(),
                    option: option.id.clone(),
                    ..Default::default()
                }),
                cx,
            )
            .when(
                option.role() == muster_proto::v1::interaction_action::Role::Destructive,
                |b| b.danger(),
            )
            .disabled(disabled),
        )
    }
    buttons
}

impl Desktop {
    fn answer(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(chat) = self.vm.chat.as_ref() else {
            return;
        };
        if chat.response_unknown || !chat.responding_interaction.is_empty() {
            return;
        }
        let Some(form) = self.cards.0.get(id) else {
            return;
        };
        let mut answers = vec![];
        for (q, a) in form.questions.iter().zip(&form.answers) {
            if a.text.as_ref().is_some_and(|e| e.read(cx).is_composing()) {
                return;
            }
            let text = a
                .text
                .as_ref()
                .map(|i| i.read(cx).value().trim().to_owned())
                .unwrap_or_default();
            answers.push(QuestionAnswer {
                question_id: q.id.clone(),
                option_ids: a.selected.clone(),
                text,
            });
        }
        self.dispatch(
            It::AgentRespond(app::AgentRespond {
                interaction: id.to_string(),
                answers,
                ..Default::default()
            }),
            cx,
        )
    }

    pub(super) fn cards(&self, chat: &app::ChatView, cx: &Context<Self>) -> Div {
        let disabled = chat.response_unknown || !chat.responding_interaction.is_empty();
        let mut stack = col().gap_2().flex_none();
        if let Some(queue) = &chat.queue {
            if !queue.messages.is_empty() {
                stack = stack.child(subtle(t("Queued messages", "排队中的消息")))
            }
            if !queue.error.is_empty() && queue.error != chat.response_error {
                stack = stack.child(subtle(queue.error.clone()))
            }
            for message in &queue.messages {
                stack = stack.child(
                    row()
                        .flex_wrap()
                        .child(div().flex_1().child(message.prompt.clone()))
                        .child(actions(
                            message,
                            disabled || queue.submitting || queue.outcome_unknown,
                            cx,
                        )),
                );
            }
        }
        for pending in &chat.interactions {
            let mut card = col()
                .flex_none()
                .bg(rgb(0xf2f7f6))
                .rounded_md()
                .p_3()
                .gap_2()
                .child(title(pending.prompt.clone()));
            if let Some(form) = self.cards.0.get(&pending.id) {
                for (qi, (q, answer)) in form.questions.iter().zip(&form.answers).enumerate() {
                    if !q.header.is_empty() {
                        card = card.child(subtle(q.header.clone()))
                    }
                    card = card.child(div().child(q.prompt.clone()));
                    for (oi, opt) in q.options.iter().enumerate() {
                        let active = answer.selected.contains(&opt.id);
                        let id = pending.id.clone();
                        let oid = opt.id.clone();
                        card = card.child(
                            row()
                                .child(
                                    Button::new(format!("question-{id}-{qi}-{oi}"))
                                        .small()
                                        .label(opt.label.clone())
                                        .disabled(disabled)
                                        .when(active, |b| b.primary())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let Some(form) = this.cards.0.get_mut(&id) else {
                                                return;
                                            };
                                            let Some(q) = form.questions.get(qi) else {
                                                return;
                                            };
                                            if !q.options.iter().any(|o| o.id == oid) {
                                                return;
                                            }
                                            let selected = &mut form.answers[qi].selected;
                                            if selected.contains(&oid) {
                                                selected.retain(|value| value != &oid)
                                            } else {
                                                if !q.multi_select {
                                                    selected.clear()
                                                }
                                                selected.push(oid.clone());
                                            }
                                            cx.notify();
                                        })),
                                )
                                .child(subtle(opt.description.clone()).flex_1()),
                        );
                    }
                    if let Some(input) = &answer.text {
                        card = card.child(Input::new(input).disabled(disabled))
                    }
                }
                let id = pending.id.clone();
                card = card.child(
                    row().justify_end().child(
                        Button::new(format!("answer-{id}"))
                            .label(t("Submit answers", "提交回答"))
                            .small()
                            .primary()
                            .disabled(disabled)
                            .on_click(cx.listener(move |this, _, _, cx| this.answer(&id, cx))),
                    ),
                );
            } else {
                card = card.child(actions(pending, disabled, cx))
            }
            stack = stack.child(card);
        }
        stack
    }
}
