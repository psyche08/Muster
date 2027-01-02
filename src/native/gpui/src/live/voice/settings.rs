//! Local microphone settings and the host ASR route share one form. Only
//! AppCore sequences their writes. A local secret never enters LlmConfig.
use super::*;
use crate::live::settings::card;
use gpui_kit::component::switch::Switch;
use muster_agent::voice::{Config, Format};
use muster_proto::v1::{
    self, VoiceInputRequest as Request, VoiceInputStatus as Status, voice_input_request::Action,
};
use network::input;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Confirm {
    Test,
    Clear,
}

pub(in crate::live) struct Editor {
    initial: Status,
    revision: Option<String>,
    gateway: String,
    gateway_model: Entity<InputState>,
    enabled: bool,
    preset: String,
    format: String,
    url: Entity<InputState>,
    model: Entity<InputState>,
    language: Entity<InputState>,
    key: Entity<InputState>,
}

fn saved_preset(s: &Status) -> Option<&v1::VoiceInputPreset> {
    s.presets
        .iter()
        .find(|p| {
            p.id != "custom"
                && p.api_format == s.api_format
                && (p.on_device || p.base_url == s.base_url)
        })
        .or_else(|| s.presets.iter().find(|p| p.id == "custom"))
}

impl Editor {
    fn new(
        s: &Status,
        config: Option<&v1::LlmConfig>,
        w: &mut Window,
        cx: &mut Context<Desktop>,
    ) -> Self {
        let mut editor = Self {
            initial: s.clone(),
            revision: config.map(|c| c.revision.clone()),
            gateway: config.map(|c| c.asr_gateway.clone()).unwrap_or_default(),
            gateway_model: input(
                config.map_or("", |c| &c.asr_model),
                t("Model ID", "模型名称"),
                false,
                w,
                cx,
            ),
            enabled: s.enabled,
            preset: saved_preset(s).map(|p| p.id.clone()).unwrap_or_default(),
            format: s.api_format.clone(),
            url: input(&s.base_url, "https://example.com/v1", false, w, cx),
            model: input(&s.model, t("Transcription model", "转写模型"), false, w, cx),
            language: input(
                &s.language,
                t("Optional, e.g. zh or en", "可选，例 zh 或 en"),
                false,
                w,
                cx,
            ),
            key: input("", t("Enter API key", "输入 API 密钥"), true, w, cx),
        };
        // Invalidate the entry itself (including its undo state) if the
        // destination changes while a replacement key is being edited.
        cx.subscribe_in(&editor.url, w, |d, url, event: &InputEvent, w, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(e) = &mut d.voice.editor
                && &e.url == url
            {
                e.reset_key(w, cx);
                cx.notify()
            }
        })
        .detach();
        if !s.key_stored
            && s.base_url.is_empty()
            && !s
                .presets
                .iter()
                .any(|p| p.on_device && p.api_format == s.api_format)
            && let Some(first) = s.presets.first()
        {
            editor.choose(first, w, cx);
            editor.gateway = config.map(|c| c.asr_gateway.clone()).unwrap_or_default();
        }
        editor
    }

    fn reset_key(&mut self, w: &mut Window, cx: &mut Context<Desktop>) {
        self.key = input("", t("Enter API key", "输入 API 密钥"), true, w, cx);
    }

    fn choose(&mut self, p: &v1::VoiceInputPreset, w: &mut Window, cx: &mut Context<Desktop>) {
        self.gateway.clear();
        self.preset = p.id.clone();
        self.format = p.api_format.clone();
        self.reset_key(w, cx);
        self.url
            .update(cx, |i, cx| i.set_value(p.base_url.clone(), w, cx));
        self.model
            .update(cx, |i, cx| i.set_value(p.model.clone(), w, cx));
        if !Format::parse(&self.format).is_ok_and(Format::takes_language) {
            self.language.update(cx, |i, cx| i.set_value("", w, cx));
        }
    }

    fn request(
        &self,
        s: &Status,
        config: Option<&v1::LlmConfig>,
        cx: &App,
    ) -> Result<Option<It>, String> {
        let old = &self.initial;
        if s.busy {
            return Ok(None);
        }
        if self.revision.as_deref() != config.map(|c| c.revision.as_str())
            || old.enabled != s.enabled
            || old.api_format != s.api_format
            || old.base_url != s.base_url
            || old.model != s.model
            || old.language != s.language
            || old.key_stored != s.key_stored
        {
            return Err(t(
                "Settings changed. Reopen the editor.",
                "配置已更新，请重新编辑。",
            )
            .into());
        }
        if [
            &self.key,
            &self.url,
            &self.language,
            &self.model,
            &self.gateway_model,
        ]
        .iter()
        .any(|i| i.read(cx).is_composing())
        {
            return Ok(None);
        }
        let mut r = Request {
            action: Action::Save as i32,
            enabled: self.enabled,
            api_format: s.api_format.clone(),
            base_url: s.base_url.clone(),
            model: s.model.clone(),
            language: s.language.clone(),
            api_key: String::new(),
        };
        if self.gateway.is_empty() {
            let fmt = Format::parse(&self.format)?;
            r.api_format = fmt.name().into();
            r.base_url = if fmt.on_device() {
                String::new()
            } else {
                self.url.read(cx).value().trim().into()
            };
            r.model = if fmt == Format::OpenAi {
                self.model.read(cx).value().trim().into()
            } else {
                String::new()
            };
            r.language = if fmt.takes_language() {
                self.language.read(cx).value().trim().into()
            } else {
                String::new()
            };
            if fmt.needs_key() {
                r.api_key = self.key.read(cx).value().trim().into();
                if s.key_stored
                    && r.api_key.is_empty()
                    && (r.base_url != s.base_url || r.api_format != s.api_format)
                {
                    return Err(t(
                        "Enter a new key for a different service address.",
                        "更换服务地址后，请重新输入密钥。",
                    )
                    .into());
                }
            }
            Config {
                format: fmt,
                enabled: r.enabled,
                base_url: r.base_url.clone(),
                model: r.model.clone(),
                language: r.language.clone(),
            }
            .validate(s.key_stored || !r.api_key.is_empty())?;
        }
        let local = (r.enabled != s.enabled
            || r.api_format != s.api_format
            || r.language != s.language
            || r.model != s.model
            || r.base_url != s.base_url
            || !r.api_key.is_empty())
        .then_some(r);
        if let Some(c) = config {
            let model = self.gateway_model.read(cx).value().trim().to_owned();
            if self.gateway != c.asr_gateway || !self.gateway.is_empty() && model != c.asr_model {
                let mut next = c.clone();
                next.asr_gateway = self.gateway.clone();
                if !self.gateway.is_empty() {
                    next.asr_model = model
                }
                return Ok(Some(It::GatewaySettings(app::GatewaySettings {
                    config: Some(Box::new(next)),
                    voice: local,
                    ..Default::default()
                })));
            }
        }
        Ok(local.map(It::VoiceInput))
    }
}

impl Desktop {
    pub(in crate::live) fn reset_voice_editor(&mut self) {
        self.voice.editor = None;
        self.voice.confirm = None;
    }

    fn voice_command(&mut self, confirm: Confirm, cx: &mut Context<Self>) {
        if self
            .vm
            .voice_input
            .as_ref()
            .is_none_or(|s| s.busy || !s.key_stored)
        {
            return;
        }
        if self.voice.confirm != Some(confirm) {
            self.voice.confirm = Some(confirm);
            cx.notify();
            return;
        }
        self.voice.confirm = None;
        let action = if confirm == Confirm::Test {
            Action::Test
        } else {
            Action::ClearKey
        };
        self.dispatch(
            It::VoiceInput(Request {
                action: action as i32,
                ..Default::default()
            }),
            cx,
        );
    }

    pub(in crate::live) fn asr_card(&self, s: &Status, cx: &Context<Self>) -> Div {
        let config = self.vm.gateway.as_ref().and_then(|g| g.config.as_deref());
        let busy = s.busy || self.vm.gateway.as_ref().is_some_and(|g| g.busy);
        let name = config
            .and_then(|c| c.gateways.iter().find(|g| g.id == c.asr_gateway))
            .map(|g| g.name.as_str())
            .or_else(|| saved_preset(s).map(|p| p.label.as_str()))
            .unwrap_or_default();
        let mut card = card().gap_2().child(
            row()
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .child(title(t("Speech recognition", "语音识别")))
                        .child(
                            subtle(format!(
                                "{}  ·  {}",
                                name,
                                if s.enabled {
                                    t("Voice input enabled", "已启用语音输入")
                                } else {
                                    t("Voice input disabled", "已关闭语音输入")
                                }
                            ))
                            .truncate(),
                        ),
                )
                .when(self.voice.editor.is_none(), |d| {
                    d.child(
                        Button::new("edit-asr")
                            .small()
                            .label(t("Edit", "编辑"))
                            .disabled(busy || self.model_editor.is_some())
                            .on_click(cx.listener(|this, _, w, cx| {
                                let Some(s) = this
                                    .vm
                                    .voice_input
                                    .as_ref()
                                    .filter(|s| s.supported && !s.busy)
                                else {
                                    return;
                                };
                                this.voice.editor = Some(Editor::new(
                                    s,
                                    this.vm.gateway.as_ref().and_then(|g| g.config.as_deref()),
                                    w,
                                    cx,
                                ));
                                this.voice.confirm = None;
                                cx.notify()
                            })),
                    )
                }),
        );
        if !s.message.is_empty() {
            card = card.child(subtle(s.message.clone()))
        }
        let Some(e) = &self.voice.editor else {
            if s.key_stored {
                let mut commands = row().flex_wrap();
                if !Format::parse(&s.api_format).is_ok_and(Format::on_device) {
                    commands = commands.child(
                        Button::new("test-asr")
                            .small()
                            .ghost()
                            .label(t("Test saved service", "测试已保存的服务"))
                            .disabled(busy || self.model_editor.is_some())
                            .on_click(
                                cx.listener(|this, _, _, cx| this.voice_command(Confirm::Test, cx)),
                            ),
                    );
                }
                commands = commands.child(
                    Button::new("clear-asr")
                        .small()
                        .ghost()
                        .label(t("Remove local key", "清除本机密钥"))
                        .disabled(busy || self.model_editor.is_some())
                        .on_click(
                            cx.listener(|this, _, _, cx| this.voice_command(Confirm::Clear, cx)),
                        ),
                );
                card = card.child(commands);
                if let Some(confirm) = self.voice.confirm {
                    card = card
                        .child(subtle(if confirm == Confirm::Test {
                            t(
                                "Send a short silent clip to the saved service? Charges may apply.",
                                "向已保存的服务发送一段静音音频进行测试？可能产生费用。",
                            )
                        } else {
                            t(
                                "Remove the saved key from this device?",
                                "从本机移除已保存的密钥？",
                            )
                        }))
                        .child(
                            row()
                                .child(
                                    Button::new("asr-back")
                                        .label(t("Cancel", "取消"))
                                        .small()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.voice.confirm = None;
                                            cx.notify()
                                        })),
                                )
                                .child(
                                    Button::new("asr-confirm")
                                        .label(t("Confirm", "确认"))
                                        .small()
                                        .disabled(busy)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.voice_command(confirm, cx)
                                        })),
                                ),
                        );
                }
            }
            return card;
        };
        let mut choices = row().flex_wrap();
        for (idx, p) in s.presets.iter().enumerate() {
            let preset = p.clone();
            choices = choices.child(
                Button::new(("asr-preset", idx))
                    .small()
                    .label(p.label.clone())
                    .when(e.gateway.is_empty() && p.id == e.preset, |b| b.primary())
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if let Some(e) = &mut this.voice.editor {
                            e.choose(&preset, w, cx);
                            cx.notify()
                        }
                    })),
            );
        }
        card = card
            .child(
                row()
                    .child(title(t("Show Record in the composer", "在输入栏显示录音按钮")).flex_1())
                    .child(
                        Switch::new("asr-enabled")
                            .checked(e.enabled)
                            .accessibility_label(t("Voice input", "语音输入"))
                            .on_change(cx.listener(|this, enabled: &bool, _, cx| {
                                if let Some(e) = &mut this.voice.editor {
                                    e.enabled = *enabled;
                                    cx.notify()
                                }
                            })),
                    ),
            )
            .child(subtle(t("Recognition service", "识别服务")))
            .child(choices);
        if let Some(c) = config.filter(|c| !c.gateways.is_empty()) {
            let mut gateways = row().flex_wrap();
            for (idx, g) in c.gateways.iter().enumerate() {
                let id = g.id.clone();
                gateways = gateways.child(
                    Button::new(("asr-gateway", idx))
                        .small()
                        .label(g.name.clone())
                        .when(e.gateway == g.id, |b| b.primary())
                        .disabled(g.disabled)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if let Some(e) = &mut this.voice.editor {
                                e.reset_key(w, cx);
                                e.gateway = id.clone();
                                cx.notify()
                            }
                        })),
                );
            }
            card = card.child(subtle(t("Gateways", "网关"))).child(gateways)
        }
        if !e.gateway.is_empty() {
            card = card
                .child(subtle(t(
                    "Recordings go to this gateway. Choose its model below.",
                    "录音会发送到所选网关，请填写对应模型。",
                )))
                .child(Input::new(&e.gateway_model));
        } else {
            let fmt = Format::parse(&e.format).ok();
            if let Some(p) = s.presets.iter().find(|p| p.id == e.preset) {
                card = card.child(subtle(p.hint.clone()))
            }
            if fmt.is_some_and(Format::needs_key) {
                card = card
                    .child(subtle(t(
                        "Send recordings to this API URL",
                        "录音将发送到以下 API 地址",
                    )))
                    .child(Input::new(&e.url));
                if fmt == Some(Format::OpenAi) {
                    card = card
                        .child(subtle(t("Model", "模型")))
                        .child(Input::new(&e.model))
                }
                card = card
                    .child(subtle(if s.key_stored {
                        t("API key · leave blank to keep", "API 密钥 · 留空保留")
                    } else {
                        t("API key", "API 密钥")
                    }))
                    .child(Input::new(&e.key));
            }
            if fmt.is_some_and(Format::takes_language) {
                card = card
                    .child(subtle(t("Language", "语言")))
                    .child(Input::new(&e.language));
            }
        }
        let result = e.request(s, config, cx);
        let submit = matches!(&result, Ok(Some(_))) && !busy;
        if let Err(error) = result {
            card = card.child(subtle(error).text_color(rgb(0xae4932)))
        }
        card.child(
            row()
                .justify_end()
                .child(
                    Button::new("cancel-asr")
                        .small()
                        .label(t("Cancel", "取消"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.reset_voice_editor();
                            cx.notify()
                        })),
                )
                .child(
                    Button::new("save-asr")
                        .small()
                        .primary()
                        .label(t("Save", "保存"))
                        .disabled(!submit)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(e) = &this.voice.editor
                                && let Some(s) = &this.vm.voice_input
                                && !this.vm.gateway.as_ref().is_some_and(|g| g.busy)
                                && let Ok(Some(it)) = e.request(
                                    s,
                                    this.vm.gateway.as_ref().and_then(|g| g.config.as_deref()),
                                    cx,
                                )
                            {
                                this.reset_voice_editor();
                                this.dispatch(it, cx);
                            }
                        })),
                ),
        )
    }
}
