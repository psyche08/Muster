mod content;
mod inspect;
mod runs;
mod translation;
pub(super) use inspect::Inspection;
pub(super) use translation::TranslationUi;
mod uploads;
use super::*;
use app::work_display::Presentation;

// A direct row has no disclosure, even if this ID once had a manual toggle.
// StepGroup is a shared disclosure for flat siblings, not a second per-row toggle.
fn disclosure(block: &app::ChatBlock) -> bool {
    match block.kind.as_str() {
        "message" => matches!(
            block.presentation(),
            Presentation::Expanded | Presentation::Collapsed
        ),
        "activity" | "reasoning" => block.presentation() != Presentation::Direct,
        "working" | "summary" | "diff" => true,
        _ => false,
    }
}

fn step_open(block: &app::ChatBlock, states: &std::collections::HashMap<String, bool>) -> bool {
    block
        .step_group
        .as_ref()
        .is_none_or(|g| g.id.is_empty() || states.get(&g.id).copied().unwrap_or(g.expanded))
}

pub(super) struct Composer {
    pub(super) input: Entity<TextareaState>,
    draft: app::ChatDraft,
    files: Vec<muster_proto::v1::AgentAttachment>,
    pub(super) importing: Option<uuid::Uuid>,
    submitted: Option<(String, String)>,
    tools: bool,
    confirm_end: bool,
    confirm_retry: Option<String>,
}
fn nonce() -> String {
    uuid::Uuid::new_v4().to_string()
}

impl Composer {
    pub(super) fn editing(&self, cx: &App) -> bool {
        let field = self.input.read(cx);
        field.is_composing()
            || !field.value().is_empty()
            || self.importing.is_some()
            || !self.files.is_empty()
    }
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
                .submit_on_enter(true)
                .placeholder(placeholder)
                .default_value(draft.text.clone())
        });
        cx.subscribe(&input, |this, source, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { shift: false, .. })
                && this.composer.as_ref().is_some_and(|e| e.input == source)
            {
                this.submit(cx);
            }
        })
        .detach();
        Self {
            files: vec![],
            importing: None,
            input,
            draft,
            submitted: None,
            tools: false,
            confirm_end: false,
            confirm_retry: None,
        }
    }
    pub(super) fn append_dictation(
        &mut self,
        text: &str,
        w: &mut Window,
        cx: &mut Context<Desktop>,
    ) -> bool {
        if self.input.read(cx).is_composing() {
            return false;
        }
        let mut value = self.input.read(cx).value().to_string();
        if !value.is_empty() && !value.ends_with('\n') {
            value.push('\n')
        }
        value.push_str(text);
        self.input.update(cx, |i, cx| i.set_value(value, w, cx));
        self.read(cx);
        true
    }

    fn read(&mut self, cx: &App) {
        let text = self.input.read(cx).value();
        if self.draft.text != text.as_ref() {
            self.draft.text = text.to_string();
            self.draft.revision = nonce();
            self.confirm_retry = None;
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
        if self.importing.is_some() || self.draft.text.trim().is_empty() && self.files.is_empty() {
            return None;
        }
        let rev = &self.draft.revision;
        if !self.submitted.as_ref().is_some_and(|(_, r)| r == rev) {
            self.submitted = Some((nonce(), rev.clone()));
        }
        Some(It::AgentSend(app::AgentSend {
            text: self.draft.text.clone(),
            draft_id: self.submitted.as_ref()?.0.clone(),
            attachments: self.files.clone(),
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
        if self.confirm_retry.as_ref() != chat.unconfirmed.as_ref().map(|u| &u.token) {
            self.confirm_retry = None
        }
        if !chat.can_end_side_chat {
            self.confirm_end = false
        }
        // Empty text can also be an image-only draft. Files leave the
        // editor only after a matching sent receipt or explicit removal.
        let mut clear = self.files.is_empty()
            && incoming.revision == self.draft.revision
            && incoming.text.is_empty();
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
        } else if clear && (!self.draft.text.is_empty() || !self.files.is_empty()) {
            self.files.clear();
            self.draft.text.clear();
        } else {
            return;
        }
        self.input
            .update(cx, |i, cx| i.set_value(self.draft.text.clone(), window, cx));
    }
}

pub(super) fn editable(chat: &app::ChatView) -> bool {
    chat.draft.is_some()
        && !chat.sending
        && !chat.completing
        && !chat.handoff_busy
        && !chat.translating
        && chat.composer_disabled_reason.is_empty()
}
fn can_send(chat: &app::ChatView) -> bool {
    editable(chat) && chat.unconfirmed.is_none()
}

impl Desktop {
    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.voice.pending()
            || self.session_menu.is_some()
            || self.show_runs
            || !self.inspection.conversation()
        {
            return;
        }
        let Some(chat) = self.vm.chat.as_ref().filter(|c| can_send(c)) else {
            return;
        };
        if let Some(send) = self
            .composer
            .as_mut()
            .filter(|e| e.fits(chat))
            .and_then(|e| e.submission(cx))
        {
            self.dispatch(send, cx)
        }
    }

    fn retry(&mut self, token: &str, cx: &mut Context<Self>) {
        if self.voice.pending() {
            return;
        }
        let Some(chat) = self.vm.chat.as_ref().filter(|c| editable(c)) else {
            return;
        };
        let Some(editor) = self.composer.as_mut().filter(|e| e.fits(chat)) else {
            return;
        };
        editor.read(cx);
        if chat.unconfirmed.as_ref().is_none_or(|u| u.token != token)
            || editor.confirm_retry.as_deref() != Some(token)
        {
            return;
        }
        editor.confirm_retry = None;
        editor.submitted = None;
        if let Some(It::AgentSend(mut send)) = editor.submission(cx) {
            send.release_unconfirmed = token.into();
            self.dispatch(It::AgentSend(send), cx);
        }
    }

    fn extra_actions(&self, chat: &app::ChatView, editor: &Composer, cx: &Context<Self>) -> Div {
        use app::agent_handoff::Action;
        let mut controls = row().flex_wrap().flex_none();
        if chat.can_complete {
            controls = controls.child(
                action(
                    "suggest",
                    t("Read suggestion", "获取建议"),
                    It::ComposerComplete(Default::default()),
                    cx,
                )
                .disabled(chat.completing || chat.sending),
            );
        }
        if chat.can_create_side_chat {
            controls = controls.child(action(
                "new-side",
                t("Start side chat", "新建侧聊"),
                It::SideChatAction(Default::default()),
                cx,
            ));
        }
        if chat.can_end_side_chat {
            if editor.confirm_end {
                controls = controls.child(
                    action(
                        "confirm-end-side",
                        t("Confirm end", "确认结束侧聊"),
                        It::SideChatAction(app::SideChatAction { end: true }),
                        cx,
                    )
                    .danger(),
                );
            }
            controls = controls.child(
                Button::new("end-side")
                    .small()
                    .label(if editor.confirm_end {
                        t("Cancel", "取消")
                    } else {
                        t("End side chat", "结束侧聊")
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(e) = &mut this.composer {
                            e.confirm_end = !e.confirm_end;
                            cx.notify()
                        }
                    })),
            );
        }
        for (id, label, kind) in [
            ("handoff-save", &chat.handoff_save, Action::Save),
            ("handoff-receive", &chat.handoff_receive, Action::Receive),
        ] {
            if !label.is_empty() {
                controls = controls.child(
                    action(
                        id,
                        label.clone(),
                        It::AgentHandoff(app::AgentHandoff {
                            action: kind as i32,
                            peer: chat.handoff_peer.clone(),
                        }),
                        cx,
                    )
                    .disabled(
                        chat.handoff_busy
                            || editor.importing.is_some()
                            || !editor.files.is_empty()
                            || chat.sending
                            || chat.loading,
                    ),
                );
            }
        }
        controls
    }

    pub(super) fn update_chat(
        &mut self,
        vm: &app::ViewModel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let old = self.vm.chat.as_ref();
        if vm.chat.as_ref().and_then(|c| c.code_preview.as_ref())
            != old.and_then(|c| c.code_preview.as_ref())
        {
            self.submitted_preview = None;
        }
        if vm.screen() != Screen::Chat
            || vm.chat.as_ref().is_none_or(|c| {
                c.code_preview.is_some() || c.code_runs.is_empty() && c.code_error.is_empty()
            })
        {
            self.show_runs = false;
            self.open_run = None;
        }
        let Some(chat) = vm.chat.as_ref() else {
            self.inspection = Inspection::default();
            self.translation = TranslationUi::default();
            self.composer = None;
            self.cards = Default::default();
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
            self.inspection = Inspection::default();
            self.translation = TranslationUi::default();
            self.show_runs = false;
            self.open_run = None;
            self.submitted_preview = None;
            self.cards = Default::default();
            self.disclosures.clear()
        }
        self.inspection.update(chat);
        self.translation.reconcile(chat);
        self.cards.update(chat, window, cx);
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

    fn block(
        &self,
        block: &app::ChatBlock,
        index: usize,
        w: &mut Window,
        cx: &Context<Self>,
    ) -> Div {
        let user = block.message.as_ref().is_some_and(|m| m.role == "user");
        let mut content = col()
            .w_full()
            .gap_2()
            .rounded_lg()
            .px_3()
            .py_2()
            .when(user, |d| d.bg(rgb(0xe8f5ef)))
            .when(!block.tone.is_empty(), |d| d.bg(rgb(0xfff2de)));
        if disclosure(block) {
            let id = block.id.clone();
            let expanded = self
                .disclosures
                .get(&id)
                .copied()
                .unwrap_or(block.default_expanded);
            let load = matches!(block.details.as_str(), "unloaded" | "failed");
            let label = content::heading(block);
            content = content.child(
                row().child(
                    Button::new(format!("expand-{id}"))
                        .ghost()
                        .max_w_full()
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
        } else if !block.title.is_empty() && block.presentation() != Presentation::Direct {
            content = content.child(title(block.title.clone()))
        }
        if let Some(m) = &block.message {
            self.pending_prose(index, block, w, cx);
            if !m.preview_jpegs.is_empty() {
                content = content.child(self.previews(m, cx))
            }
            if user && !disclosure(block) {
                content = content.child(subtle(labels().you))
            }
            content = content.child(self.message_parts(block, m, cx));
        }
        for line in [&block.english, &block.translation_error]
            .into_iter()
            .filter(|s| !s.is_empty())
        {
            content = content.child(subtle(line.clone()));
        }
        for step in &block.activity_rows {
            content = content.child(title(step.title.clone()));
            for s in [
                step.detail.as_str(),
                step.output.as_str(),
                inspect::status_label(&step.status),
            ]
            .into_iter()
            .filter(|s| !s.is_empty())
            {
                content = content.child(subtle(s.to_owned()));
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
        if let Some(actions) = self.translated_actions(block, cx) {
            content = content.child(actions);
        }
        for child in &block.children {
            if let Some(group) = child.step_group.as_ref().filter(|g| !g.id.is_empty()) {
                let open = step_open(child, &self.disclosures);
                if !group.title.is_empty() {
                    let key = group.id.clone();
                    content = content.child(
                        row().child(
                            Button::new(format!("expand-{key}"))
                                .small()
                                .max_w_full()
                                .ghost()
                                .label(format!("{} {}", if open { "▾" } else { "▸" }, group.title))
                                .on_click(cx.listener(move |d, _, _, cx| {
                                    d.disclosures.insert(key.clone(), !open);
                                    d.transcript.remeasure();
                                    cx.notify();
                                })),
                        ),
                    );
                }
                if !open {
                    continue;
                }
            }
            content = content.child(self.block(child, index, w, cx))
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
        if let Some(terminal) = chat.terminal.as_ref().filter(|t| t.attached) {
            return self.terminal_body(Some(terminal), cx);
        }
        let mut head = row()
            .when_some(self.playback_control(cx), |d, b| d.child(b))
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
        if let Some(term) = &chat.terminal
            && !term.error.is_empty()
        {
            body = body.child(subtle(term.error.clone()).px_4().py_1());
        }
        if let Some(preview) = &chat.code_preview {
            return body.child(self.review_command(preview, chat, cx));
        }
        if !chat.code_runs.is_empty() || !chat.code_error.is_empty() {
            head = head.child(
                Button::new("show-runs")
                    .small()
                    .label(if self.show_runs {
                        t("Conversation", "返回会话").into()
                    } else {
                        format!(
                            "{} {}{}",
                            t("Runs", "运行记录"),
                            chat.code_runs.len(),
                            if chat.code_error.is_empty() { "" } else { " !" }
                        )
                    })
                    .on_click(cx.listener(|d, _, _, cx| {
                        d.show_runs = !d.show_runs;
                        d.voice.blur();
                        cx.notify()
                    })),
            );
        }
        body = body
            .child(head.when_some(directory::chat_button(chat, cx), |h, b| h.child(b)))
            .child(self.tabs(chat, cx));
        if self.show_runs {
            return body.child(self.run_history(chat, cx));
        }
        if let Some(page) = self.session_page(chat, cx) {
            return body.child(page);
        }
        if chat.loading {
            body = body.child(subtle(t("Loading…", "正在加载…")).px_4())
        }
        let draw = cx.processor(|this, index: usize, w, cx| {
            let mut line = row().w_full().px_4().py_1().justify_center();
            if let Some(block) = this.vm.chat.as_ref().and_then(|v| v.timeline.get(index)) {
                line = line.child(this.block(block, index, w, cx).max_w(px(840.)));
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
        if let Some(panel) = self.translation_panel(chat, cx) {
            footer = footer.child(panel)
        }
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
        if chat.can_cancel_locked_use {
            footer = footer.child(action(
                "cancel-locked-use",
                t("Cancel locked use", "取消锁定使用"),
                It::CancelLockedUse(Default::default()),
                cx,
            ));
        }
        if let Some(uncertain) = &chat.unconfirmed {
            let mut choices = row().flex_wrap().child(
                action(
                    "verify-send",
                    t("Check delivery", "检查发送状态"),
                    It::ResolveAgentSend(app::ResolveAgentSend {
                        token: uncertain.token.clone(),
                        ..Default::default()
                    }),
                    cx,
                )
                .disabled(chat.sending),
            );
            if let Some(editor) = &self.composer {
                let token = uncertain.token.clone();
                let confirming = editor.confirm_retry.as_ref() == Some(&token);
                if confirming {
                    let key = token.clone();
                    choices = choices.child(
                        Button::new("confirm-retry")
                            .label(t("I checked. Send again", "已核实未送达，重新发送"))
                            .small()
                            .danger()
                            .on_click(cx.listener(move |this, _, _, cx| this.retry(&key, cx))),
                    );
                }
                choices = choices.child(
                    Button::new("retry-send")
                        .small()
                        .label(if confirming {
                            t("Cancel", "取消")
                        } else {
                            t("Retry draft", "重新发送草稿")
                        })
                        .disabled(
                            !editable(chat) || editor.importing.is_some() || !editor.fits(chat),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(editor) = &mut this.composer {
                                editor.read(cx);
                                editor.confirm_retry = (!confirming).then(|| token.clone());
                                cx.notify();
                            }
                        })),
                );
            }
            footer = footer
                .child(subtle(uncertain.message.clone()))
                .child(choices);
        }
        if !chat.interactions.is_empty()
            || chat
                .queue
                .as_ref()
                .is_some_and(|q| !q.messages.is_empty() || !q.error.is_empty())
        {
            footer = footer.child(self.cards(chat, cx));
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
            let has_tools = chat.can_create_side_chat
                || chat.can_end_side_chat
                || chat.can_complete
                || !chat.handoff_peer.is_empty();
            if has_tools && editor.tools {
                footer = footer.child(self.extra_actions(chat, editor, cx))
            }
            if !chat.composer_suggestion.is_empty() {
                footer = footer.child(
                    row()
                        .child(subtle(chat.composer_suggestion.clone()).truncate().flex_1())
                        .child(
                            Button::new("use-suggestion")
                                .label(t("Use suggestion", "使用建议"))
                                .small()
                                .disabled(!editable(chat))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let Some(editor) = &mut this.composer else {
                                        return;
                                    };
                                    let Some(chat) = &this.vm.chat else { return };
                                    if !editor.input.read(cx).value().is_empty()
                                        || editor.input.read(cx).is_composing()
                                    {
                                        this.notice = Some(
                                            t(
                                                "Clear the draft first to use the suggestion.",
                                                "请先清空草稿，再使用建议。",
                                            )
                                            .into(),
                                        );
                                    } else {
                                        editor.input.update(cx, |i, cx| {
                                            i.set_value(
                                                chat.composer_suggestion.clone(),
                                                window,
                                                cx,
                                            )
                                        });
                                    }
                                    cx.notify();
                                })),
                        ),
                );
            }
            if !editor.files.is_empty() {
                footer = footer.child(self.uploads(chat, editor, cx))
            }
            let controls = row()
                .flex_wrap()
                .when(has_tools, |d| {
                    d.child(
                        Button::new("more-chat")
                            .label(t("More", "更多"))
                            .small()
                            .when(editor.tools, |b| b.primary())
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(e) = &mut this.composer {
                                    e.tools = !e.tools;
                                    e.confirm_end = false;
                                    cx.notify()
                                }
                            })),
                    )
                })
                .when(chat.attachment_count_limit > 0, |d| {
                    d.child(
                        Button::new("attach")
                            .small()
                            .label(t("Attach", "附件"))
                            .disabled(!can_send(chat) || editor.importing.is_some())
                            .on_click(cx.listener(|this, _, _, cx| this.pick_files(cx))),
                    )
                })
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
                                if auto.on_device {
                                    t("On-device translation", "本机翻译")
                                } else {
                                    t("Translate", "翻译")
                                },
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
                .when_some(
                    chat.voice
                        .as_ref()
                        .filter(|v| v.setup || v.available || self.voice.pending()),
                    |d, v| d.child(self.microphone(v, cx)),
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
                        .disabled(
                            self.voice.pending()
                                || !can_send(chat)
                                || editor.importing.is_some()
                                || !editor.fits(chat),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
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
