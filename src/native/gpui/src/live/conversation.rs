use super::*;

pub(super) struct Composer {
    pub(super) input: Entity<TextareaState>,
    draft: app::ChatDraft,
    submitted: Option<(String, String)>,
}
fn nonce() -> String {
    uuid::Uuid::new_v4().to_string()
}

impl Composer {
    fn new(
        mut draft: app::ChatDraft,
        placeholder: String,
        window: &mut Window,
        cx: &mut Context<Desktop>,
    ) -> Self {
        if draft.revision.is_empty() {
            draft.revision = nonce()
        }
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(placeholder)
                .default_value(draft.text.clone())
        });
        Self {
            input,
            draft,
            submitted: None,
        }
    }
    fn read(&mut self, cx: &App) {
        let text = self.input.read(cx).value();
        if self.draft.text != text.as_ref() {
            self.draft.text = text.to_string();
            self.draft.revision = nonce();
        }
    }
    pub(super) fn with_draft(&mut self, intent: app::Intent, cx: &App) -> app::Intent {
        self.read(cx);
        app::Intent {
            it: Some(It::ComposerAction(Box::new(app::ComposerAction {
                draft: Some(self.draft.clone()),
                action: Some(Box::new(intent)),
            }))),
        }
    }
    fn submission(&mut self, cx: &App) -> Option<It> {
        if self.input.read(cx).is_composing() {
            return None;
        }
        self.read(cx);
        if self.draft.text.trim().is_empty() {
            return None;
        }
        let rev = &self.draft.revision;
        if !self.submitted.as_ref().is_some_and(|(_, r)| r == rev) {
            self.submitted = Some((nonce(), rev.clone()));
        }
        Some(It::AgentSend(app::AgentSend {
            text: self.draft.text.clone(),
            draft_id: self.submitted.as_ref()?.0.clone(),
            ..Default::default()
        }))
    }
    fn reconcile(
        &mut self,
        chat: &app::ChatView,
        incoming: &app::ChatDraft,
        window: &mut Window,
        cx: &mut Context<Desktop>,
    ) {
        if self.input.read(cx).is_composing() {
            return;
        }
        self.read(cx);
        let mut clear = incoming.revision == self.draft.revision && incoming.text.is_empty();
        if let Some((id, rev)) = &self.submitted
            && *id == chat.sent_draft_id
        {
            clear |= *rev == self.draft.revision;
            self.submitted = None;
        }
        if chat.handoff_previous_revision == self.draft.revision
            && incoming.revision != self.draft.revision
        {
            self.draft = incoming.clone();
        } else if clear && !self.draft.text.is_empty() {
            self.draft.text.clear();
        } else {
            return;
        }
        self.input
            .update(cx, |i, cx| i.set_value(self.draft.text.clone(), window, cx));
    }
}

fn can_send(chat: &app::ChatView) -> bool {
    chat.draft.is_some()
        && !chat.sending
        && !chat.completing
        && !chat.handoff_busy
        && !chat.translating
        && chat.composer_disabled_reason.is_empty()
        && chat.unconfirmed.is_none()
}

fn markdown(id: String, text: String) -> impl IntoElement {
    // Transcript text must not trigger outbound requests or launch file URLs.
    TextView::markdown(id, text)
        .selectable(true)
        .scrollable(false)
        .link(|_, _| None)
        .image_source(|_| ImageSource::Custom(std::sync::Arc::new(|_, _| None)))
}

impl Desktop {
    pub(super) fn update_chat(
        &mut self,
        vm: &app::ViewModel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let old = self.vm.chat.as_ref();
        let Some(chat) = vm.chat.as_ref() else {
            self.composer = None;
            self.transcript.reset(0);
            self.disclosures.clear();
            return;
        };
        if let Some(draft) = &chat.draft {
            if let Some(editor) = self.composer.as_mut().filter(|e| e.draft.key == draft.key) {
                editor.reconcile(chat, draft, window, cx);
            } else {
                let mut editor =
                    Composer::new(draft.clone(), chat.composer_placeholder.clone(), window, cx);
                if self
                    .recovered
                    .as_ref()
                    .is_some_and(|e| e.draft.key == draft.key)
                {
                    editor = self.recovered.take().unwrap();
                    editor.reconcile(chat, draft, window, cx);
                }
                self.composer = Some(editor);
            }
        } else {
            self.composer = None
        }
        let same = old.filter(|prev| {
            prev.device_id == chat.device_id
                && prev.session.as_ref().map(|s| &s.id) == chat.session.as_ref().map(|s| &s.id)
        });
        if same.is_none() {
            self.disclosures.clear()
        }
        let timeline = &chat.timeline;
        if same.is_some_and(|prev| prev.timeline == *timeline) {
            return;
        }
        let top = self.transcript.logical_scroll_top();
        let anchor = same
            .and_then(|prev| prev.timeline.get(top.item_ix))
            .and_then(|item| timeline.iter().position(|b| b.id == item.id));
        let follow = self.transcript.is_following_tail();
        let paging = same.is_some_and(|prev| {
            prev.has_newer != chat.has_newer
                || prev.timeline.first().map(|b| &b.id) != timeline.first().map(|b| &b.id)
        });
        self.transcript.reset(timeline.len());
        if let Some(item_ix) = anchor
            && (!follow || paging)
        {
            self.transcript.set_follow_mode(FollowMode::Tail);
            self.transcript.pause_following_tail();
            self.transcript.scroll_to(ListOffset { item_ix, ..top });
        } else if chat.has_newer {
            self.transcript.set_follow_mode(FollowMode::Normal);
            self.transcript.scroll_to(ListOffset::default());
        } else {
            self.transcript.set_follow_mode(FollowMode::Tail);
            self.transcript.scroll_to_end();
        }
    }

    fn block(&self, block: &app::ChatBlock, cx: &Context<Self>) -> Div {
        let user = block.message.as_ref().is_some_and(|m| m.role == "user");
        let mut content = col()
            .w_full()
            .gap_2()
            .rounded_lg()
            .px_3()
            .py_2()
            .when(user, |d| d.bg(rgb(0xe8f5ef)))
            .when(!block.tone.is_empty(), |d| d.bg(rgb(0xfff2de)));
        if matches!(
            block.kind.as_str(),
            "working" | "activity" | "reasoning" | "summary" | "diff"
        ) {
            let id = block.id.clone();
            let expanded = self
                .disclosures
                .get(&id)
                .copied()
                .unwrap_or(block.default_expanded);
            let load = matches!(block.details.as_str(), "unloaded" | "failed");
            let label = if block.title.is_empty() {
                t("Details", "详细信息")
            } else {
                block.title.as_str()
            };
            content = content.child(
                row().child(
                    Button::new(format!("expand-{id}"))
                        .ghost()
                        .small()
                        .label(format!(
                            "{} {label}",
                            if expanded && !load { "▾" } else { "▸" }
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.disclosures.insert(id.clone(), load || !expanded);
                            this.transcript.remeasure();
                            if load {
                                this.dispatch(
                                    It::AgentLoadWork(app::AgentLoadWork { block: id.clone() }),
                                    cx,
                                )
                            }
                            cx.notify()
                        })),
                ),
            );
            if !block.details_error.is_empty() {
                content = content.child(subtle(block.details_error.clone()))
            }
            if !expanded || load {
                for step in &block.step_preview {
                    content = content.child(subtle(step.title.clone()))
                }
                return content;
            }
        } else if !block.title.is_empty() {
            content = content.child(title(block.title.clone()))
        }
        if let Some(m) = &block.message {
            if user {
                content = content.child(subtle(labels().you))
            }
            if block
                .parts
                .iter()
                .any(|p| !p.chinese.is_empty() || p.translation_only)
            {
                for (i, part) in block.parts.iter().enumerate() {
                    if !part.translation_only || part.chinese.is_empty() {
                        content = content.child(markdown(
                            format!("{}-original-{i}", block.id),
                            part.text.clone(),
                        ));
                    }
                    if !part.chinese.is_empty() {
                        content = content.child(markdown(
                            format!("{}-zh-{i}", block.id),
                            part.chinese.clone(),
                        ));
                    }
                }
            } else if !m.text.is_empty() {
                content = content.child(markdown(block.id.clone(), m.text.clone()));
            }
        }
        for line in [&block.english, &block.translation_error]
            .into_iter()
            .filter(|s| !s.is_empty())
        {
            content = content.child(subtle(line.clone()));
        }
        for step in &block.activity_rows {
            content = content.child(title(step.title.clone()));
            for s in [&step.detail, &step.output, &step.status]
                .into_iter()
                .filter(|s| !s.is_empty())
            {
                content = content.child(subtle(s.clone()));
            }
        }
        for diff in &block.diffs {
            content = content
                .child(title(format!(
                    "{}   +{}   −{}",
                    diff.path, diff.added, diff.removed
                )))
                .child(
                    div()
                        .font_family("monospace")
                        .text_xs()
                        .child(diff.patch.clone()),
                );
        }
        for child in &block.children {
            content = content.child(self.block(child, cx))
        }
        content
    }

    pub(super) fn conversation(&self, cx: &Context<Self>) -> Div {
        let mut body = col().flex_1().min_w_0().h_full();
        let Some(chat) = &self.vm.chat else {
            return body
                .justify_center()
                .items_center()
                .gap_2()
                .child(title(t("Choose a conversation", "选择会话")))
                .child(subtle(t(
                    "Select a session from the list to see its history.",
                    "从左侧列表选择会话，查看历史消息。",
                )));
        };
        let mut head = row()
            .px_4()
            .h(px(52.))
            .flex_none()
            .border_b_1()
            .border_color(rgb(LINE))
            .child(
                title(
                    chat.session
                        .as_ref()
                        .map(|s| s.title.clone())
                        .unwrap_or_default(),
                )
                .truncate()
                .flex_1(),
            )
            .child(subtle(format!(
                "{}  ·  {}",
                chat.provider_label, chat.message_count
            )));
        for (id, label, visible) in [
            ("first", labels().first, chat.has_earlier),
            ("earlier", labels().earlier, chat.has_earlier),
            ("newer", labels().newer, chat.has_newer),
            ("latest", labels().latest, chat.has_newer),
        ] {
            if visible {
                head = head.child(action(
                    id,
                    label,
                    It::AgentLoadEarlier(app::AgentLoadEarlier {
                        all: id == "first",
                        latest: id == "latest",
                        newer: id == "newer",
                    }),
                    cx,
                ))
            }
        }
        if chat.can_browse_files {
            head = head.child(action(
                "files",
                t("Files", "文件"),
                It::OpenFiles(Default::default()),
                cx,
            ));
        }
        body = body.child(head);
        if chat.loading {
            body = body.child(subtle(t("Loading…", "正在加载…")).px_4())
        }
        let draw = cx.processor(|this, index: usize, _, cx| {
            let mut line = row().w_full().px_4().py_1().justify_center();
            if let Some(block) = this.vm.chat.as_ref().and_then(|v| v.timeline.get(index)) {
                line = line.child(this.block(block, cx).max_w(px(840.)));
            }
            line.into_any_element()
        });
        body = body.child(
            div()
                .id("transcript")
                .flex_1()
                .min_h_0()
                .child(list(self.transcript.clone(), draw).size_full())
                .test_support(),
        );
        let mut footer = col().gap_2().p_3().border_t_1().border_color(rgb(LINE));
        for msg in [
            &chat.load_error,
            &chat.composer_disabled_reason,
            &chat.response_error,
            &chat.completion_error,
            &chat.locked_use_status,
        ]
        .into_iter()
        .filter(|m| !m.is_empty())
        {
            footer = footer.child(subtle(msg.clone()));
        }
        if let Some(uncertain) = &chat.unconfirmed {
            footer = footer.child(
                row()
                    .child(subtle(uncertain.message.clone()).flex_1())
                    .child(action(
                        "verify-send",
                        t("Check delivery", "检查发送状态"),
                        It::ResolveAgentSend(app::ResolveAgentSend {
                            token: uncertain.token.clone(),
                            ..Default::default()
                        }),
                        cx,
                    )),
            );
        }
        for pending in &chat.interactions {
            footer = footer.child(title(pending.prompt.clone()));
            let mut choices = row().flex_wrap();
            for option in &pending.actions {
                choices = choices.child(
                    action(
                        format!("respond-{}-{}", pending.id, option.id),
                        option.label.clone(),
                        It::AgentRespond(app::AgentRespond {
                            interaction: pending.id.clone(),
                            option: option.id.clone(),
                            ..Default::default()
                        }),
                        cx,
                    )
                    .disabled(!chat.responding_interaction.is_empty()),
                );
            }
            footer = footer.child(choices);
        }
        if let Some(options) = &chat.chat_options {
            let mut choices = row().flex_wrap();
            for (i, option) in options.models.iter().enumerate() {
                choices = choices.child(
                    action(
                        ("choose-model", i),
                        option.name.clone(),
                        It::ChatSetOptions(app::ChatSetOptions {
                            model: option.name.clone(),
                            ..Default::default()
                        }),
                        cx,
                    )
                    .disabled(options.model_fixed || chat.chat_options_busy)
                    .when(option.selected, |b| b.primary()),
                );
            }
            for (i, option) in options.efforts.iter().enumerate() {
                choices = choices.child(
                    action(
                        ("choose-effort", i),
                        option.name.clone(),
                        It::ChatSetOptions(app::ChatSetOptions {
                            effort: option.name.clone(),
                            ..Default::default()
                        }),
                        cx,
                    )
                    .disabled(chat.chat_options_busy)
                    .when(option.selected, |b| b.primary()),
                );
            }
            footer = footer.child(choices);
        }
        if !chat.chat_options_error.is_empty() {
            footer = footer.child(subtle(chat.chat_options_error.clone()))
        }
        if let Some(editor) = &self.composer {
            let controls = row()
                .child(
                    subtle(format!("{}  {}", chat.current_model, chat.current_effort))
                        .flex_1()
                        .truncate(),
                )
                .when(chat.can_choose_model, |d| {
                    d.child(
                        action(
                            "options",
                            t("Model", "模型"),
                            It::ChatOptionsLoad(Default::default()),
                            cx,
                        )
                        .disabled(chat.chat_options_busy),
                    )
                })
                .when_some(
                    chat.auto_translation.as_ref().filter(|a| a.available),
                    |d, auto| {
                        d.child(
                            action(
                                "translate",
                                t("Translate", "翻译"),
                                It::TranslationAction(app::TranslationAction {
                                    action: app::translation_action::Action::SetEnabled as i32,
                                    enabled: !auto.enabled,
                                    device: chat.device_id.clone(),
                                    session: chat
                                        .session
                                        .as_ref()
                                        .map(|s| s.id.clone())
                                        .unwrap_or_default(),
                                    ..Default::default()
                                }),
                                cx,
                            )
                            .disabled(auto.busy)
                            .when(auto.enabled, |b| b.primary()),
                        )
                    },
                )
                .when(chat.can_interrupt, |d| {
                    d.child(action(
                        "stop",
                        t("Stop", "停止"),
                        It::AgentInterrupt(Default::default()),
                        cx,
                    ))
                })
                .child(
                    Button::new("send")
                        .primary()
                        .label(t("Send", "发送"))
                        .disabled(!can_send(chat))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.vm.chat.as_ref().is_some_and(can_send)
                                && let Some(send) = this
                                    .composer
                                    .as_mut()
                                    .and_then(|editor| editor.submission(cx))
                            {
                                this.dispatch(send, cx)
                            }
                        })),
                );
            footer = footer
                .child(
                    Textarea::new(&editor.input)
                        .h(px(74.))
                        .readonly(chat.handoff_busy || chat.translating)
                        .aria_label(t("Message", "消息"))
                        .accessibility_id("draft"),
                )
                .child(controls);
        }
        body.child(
            footer
                .id("chat-controls")
                .max_h(px(235.))
                .overflow_y_scroll(),
        )
    }
}
