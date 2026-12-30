mod settings;
use super::*;
#[cfg(target_os = "macos")]
mod apple;
mod audio;

use app::effect::Ef;
use audio::Event as Mic;
use std::sync::mpsc;
use uuid::Uuid;

#[derive(Default)]
pub(super) struct State {
    pub(super) editor: Option<settings::Editor>,
    confirm: Option<settings::Confirm>,
    session: Option<(String, String)>,
    capture: Option<Capture>,
    playback: Option<Playback>,
    // A retry can reuse effect numbers. Never reply on the new connection.
    epoch: Rc<()>,
}
struct Playback {
    id: u64,
    _stop: mpsc::Sender<()>,
}
struct Capture {
    id: String,
    editor: EntityId,
    on_device: bool,
    gateway: bool,
    revision: Option<String>,
    finish: mpsc::Sender<()>,
    stage: Stage,
}
#[derive(PartialEq)]
enum Stage {
    Starting,
    Recording(u32),
    Limit,
    Encoding,
    Waiting,
}

impl State {
    pub(super) fn pending(&self) -> bool {
        self.capture.is_some()
    }
    pub(super) fn hide(&mut self) {
        self.blur();
        self.playback = None;
    }
    pub(super) fn blur(&mut self) {
        if self
            .capture
            .as_ref()
            .is_some_and(|c| c.stage != Stage::Waiting)
        {
            self.capture = None;
        }
    }
}

impl Desktop {
    fn mic_target(&self) -> Option<(&app::ComposerVoiceView, EntityId)> {
        let chat = self.vm.chat.as_ref()?;
        let route = chat.voice.as_ref()?;
        let editor = self.composer.as_ref()?;
        (self.fault.is_none()
            && self.vm.screen() == Screen::Chat
            && self.form.is_none()
            && chat.code_preview.is_none()
            && !chat.terminal.as_ref().is_some_and(|t| t.attached)
            && route.available
            && conversation::editable(chat))
        .then_some((route, editor.input.entity_id()))
    }
    fn voice_revision(&self) -> Option<&str> {
        self.vm
            .gateway
            .as_ref()?
            .config
            .as_ref()
            .map(|c| c.revision.as_str())
    }
    fn capture_matches(&self) -> bool {
        let Some(c) = &self.voice.capture else {
            return false;
        };
        self.mic_target().is_some_and(|(route, id)| {
            c.editor == id
                && c.on_device == route.on_device
                && c.gateway == route.gateway_asr
                && c.revision.as_deref() == self.voice_revision()
        })
    }
    pub(super) fn sync_voice(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let session = self
            .vm
            .chat
            .as_ref()
            .filter(|c| {
                self.vm.screen() == Screen::Chat
                    && self.form.is_none()
                    && !c.terminal.as_ref().is_some_and(|t| t.attached)
            })
            .and_then(|c| Some((c.device_id.clone(), c.session.as_ref()?.id.clone())));
        if session != self.voice.session {
            self.voice.session = session;
            self.voice.capture = None;
            self.voice.playback = None;
            return;
        }
        if !self.capture_matches() {
            self.voice.capture = None;
            return;
        }
        let capture = self.voice.capture.as_ref().unwrap();
        if capture.stage != Stage::Waiting {
            return;
        }
        let Some((v, _)) = self.mic_target() else {
            return;
        };
        if v.transcribing || v.transcript_id != capture.id {
            return;
        }
        if !v.error.is_empty() || v.text.trim().is_empty() {
            self.notice = Some(if v.error.is_empty() {
                t("No speech detected.", "未识别到语音。").into()
            } else {
                v.error.clone()
            });
        } else {
            let text = v.text.clone();
            let Some(editor) = &mut self.composer else {
                return;
            };
            if !editor.append_dictation(&text, w, cx) {
                return;
            }
        }
        self.voice.capture = None;
    }

    fn begin_recording(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((v, editor)) = self.mic_target() else {
            return;
        };
        if v.transcribing
            || self.voice.pending()
            || self.voice.session.is_none()
            || !w.is_window_active()
            || self
                .composer
                .as_ref()
                .is_some_and(|e| e.input.read(cx).is_composing())
        {
            return;
        }
        let id = Uuid::new_v4().to_string();
        let on_device = v.on_device;
        let (finish, commands) = mpsc::channel();
        let (events, rx) = async_channel::unbounded();
        self.voice.capture = Some(Capture {
            id: id.clone(),
            editor,
            on_device,
            gateway: v.gateway_asr,
            revision: self.voice_revision().map(str::to_string),
            finish,
            stage: Stage::Starting,
        });
        self.voice.playback = None;
        self.notice = None;
        let worker = std::thread::Builder::new()
            .name("gpui-record".into())
            .spawn(move || {
                if let Err(reason) = audio::record(on_device, commands, &events) {
                    let _ = events.send_blocking(Mic::Failed(reason));
                }
            });
        if worker.is_err() {
            self.voice.capture = None;
            self.notice = Some(t("Could not start recording.", "录音启动失败。").into());
        } else {
            cx.spawn_in(w, async move |weak, cx| {
                while let Ok(event) = rx.recv().await {
                    if weak
                        .update_in(cx, |this, _, cx| this.record_event(&id, event, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        cx.notify();
    }

    fn record_event(&mut self, id: &str, event: Mic, cx: &mut Context<Self>) {
        if self.voice.capture.as_ref().is_none_or(|c| c.id != id) {
            return;
        }
        if !self.capture_matches() {
            self.voice.capture = None;
            cx.notify();
            return;
        }
        let c = self.voice.capture.as_mut().unwrap();
        match event {
            Mic::Recording(n) if c.stage != Stage::Encoding => c.stage = Stage::Recording(n),
            Mic::Limit if c.stage != Stage::Encoding => c.stage = Stage::Limit,
            Mic::Failed(reason) => {
                self.voice.capture = None;
                self.notice = Some(reason.to_string());
            }
            Mic::Clip(audio) if c.stage == Stage::Encoding => {
                if self
                    .composer
                    .as_ref()
                    .is_none_or(|e| e.input.read(cx).is_composing())
                    || self.connection.as_ref().is_some_and(Connection::closed)
                {
                    self.voice.capture = None;
                    self.notice = Some(
                        t(
                            "Recording discarded. Finish editing before dictating.",
                            "录音已丢弃，请完成输入后再录音。",
                        )
                        .into(),
                    );
                } else {
                    c.stage = Stage::Waiting;
                    self.dispatch(
                        It::VoiceTranscribe(app::VoiceTranscribe {
                            id: id.into(),
                            audio,
                            media_type: "audio/wav".into(),
                        }),
                        cx,
                    );
                }
            }
            _ => return,
        }
        cx.notify()
    }

    pub(super) fn microphone(&self, v: &app::ComposerVoiceView, cx: &Context<Self>) -> Div {
        let mut bar = row();
        if let Some(c) = &self.voice.capture {
            let ready = c.stage == Stage::Waiting && !v.transcribing && v.transcript_id == c.id;
            let status = match c.stage {
                Stage::Starting => t("Checking access…", "检查权限中…").into(),
                Stage::Recording(n) => format!("● {:02}:{:02}", n / 60, n % 60),
                Stage::Limit => t("Two-minute limit", "已达两分钟上限").into(),
                Stage::Encoding => t("Preparing…", "处理中…").into(),
                Stage::Waiting if ready => t("Transcript ready", "转写完成").into(),
                Stage::Waiting => t("Transcribing…", "转写中…").into(),
            };
            bar = bar.child(subtle(status).text_color(rgb(0xae4932)));
            if matches!(c.stage, Stage::Recording(_) | Stage::Limit) {
                bar = bar.child(subtle(if c.gateway {
                    t("Host gateway", "主机网关")
                } else if c.on_device {
                    t("Apple Speech", "Apple 语音识别")
                } else {
                    t("ASR service", "识别服务")
                }));
            }
            if matches!(c.stage, Stage::Recording(_) | Stage::Limit) {
                bar = bar.child(
                    Button::new("mic-finish")
                        .small()
                        .primary()
                        .label(t("Transcribe", "转写"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(c) = &mut this.voice.capture
                                && matches!(c.stage, Stage::Recording(_) | Stage::Limit)
                                && c.finish.send(()).is_ok()
                            {
                                c.stage = Stage::Encoding;
                                cx.notify()
                            }
                        })),
                );
            }
            if ready {
                bar = bar.child(
                    Button::new("mic-insert")
                        .small()
                        .label(t("Insert", "插入"))
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.sync_voice(w, cx);
                            cx.notify()
                        })),
                );
            }
            return bar.child(
                Button::new("mic-discard")
                    .small()
                    .label(if c.stage == Stage::Waiting {
                        t("Ignore result", "忽略结果")
                    } else {
                        t("Discard", "丢弃")
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.voice.capture = None;
                        cx.notify()
                    })),
            );
        }
        if v.available {
            bar = bar.child(
                Button::new("mic-start")
                    .small()
                    .label(if v.transcribing {
                        t("Transcribing…", "转写中…")
                    } else {
                        t("Record", "录音")
                    })
                    .disabled(v.transcribing || self.mic_target().is_none())
                    .on_click(cx.listener(|this, _, w, cx| this.begin_recording(w, cx))),
            );
        } else if v.setup && v.gateway_asr {
            if let Some(s) = &self.vm.voice_input {
                use muster_proto::v1::{VoiceInputRequest, voice_input_request::Action};
                bar = bar
                    .child(
                        action(
                            "enable-host-mic",
                            t("Enable voice input", "启用语音输入"),
                            It::VoiceInput(VoiceInputRequest {
                                action: Action::Save as i32,
                                enabled: true,
                                api_format: s.api_format.clone(),
                                base_url: s.base_url.clone(),
                                model: s.model.clone(),
                                language: s.language.clone(),
                                ..Default::default()
                            }),
                            cx,
                        )
                        .disabled(s.busy),
                    )
                    .child(subtle(t(
                        "Manage recognition on the session host.",
                        "识别服务由会话主机配置。",
                    )));
            }
        } else if v.setup {
            bar = bar.child(action(
                "mic-setup",
                t("Set up voice", "设置语音"),
                setting(Section::LlmApi),
                cx,
            ));
        }
        bar
    }

    pub(super) fn speak_action(
        &self,
        block: &app::ChatBlock,
        cx: &Context<Self>,
    ) -> Option<Button> {
        if !block.can_speak {
            return None;
        }
        let chat = self.vm.chat.as_ref()?;
        let msg = block.message.as_ref()?;
        Some(
            action(
                format!("speak-{}", block.id),
                t("Read aloud", "朗读"),
                It::TranslationAction(app::TranslationAction {
                    action: app::translation_action::Action::Speak as i32,
                    device: chat.device_id.clone(),
                    session: chat.session.as_ref()?.id.clone(),
                    message_id: msg.id.clone(),
                    ..Default::default()
                }),
                cx,
            )
            .ghost()
            .disabled(self.voice.pending()),
        )
    }
    pub(super) fn playback_control(&self, cx: &Context<Self>) -> Option<Button> {
        self.voice.playback.as_ref()?;
        Some(
            Button::new("stop-playback")
                .small()
                .label(t("Stop reading", "停止朗读"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.voice.playback = None;
                    cx.notify()
                })),
        )
    }
}

impl Desktop {
    pub(super) fn speech_effect(
        &mut self,
        id: u64,
        request: app::TranscribeSpeech,
        cx: &mut Context<Self>,
    ) {
        use muster_proto::Message;
        let epoch = self.voice.epoch.clone();
        let task = cx.background_executor().spawn(async move {
            #[cfg(target_os = "macos")]
            {
                apple::recognize(request)
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = request;
                None::<app::SpeechFacts>
            }
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |d, _| {
                if Rc::ptr_eq(&epoch, &d.voice.epoch)
                    && let Some(client) = &d.connection
                {
                    if let Some(facts) = result {
                        client.core().effect_result(
                            id,
                            app::EffectResult {
                                ok: true,
                                data: facts.encode_to_vec(),
                                ..Default::default()
                            },
                        )
                    } else {
                        client.answer(
                            id,
                            Some(t("Speech recognition is unavailable.", "语音识别不可用。")),
                        )
                    }
                }
            });
        })
        .detach()
    }

    pub(super) fn playback_effect(&mut self, id: u64, request: Ef, cx: &mut Context<Self>) {
        let failed = t(
            "Could not play speech. Check audio output.",
            "无法朗读，请检查音频输出。",
        );
        if self.voice.pending() || self.voice.session.is_none() || self.fault.is_some() {
            if let Some(client) = &self.connection {
                client.answer(id, Some(t("Playback cancelled.", "朗读已取消。")))
            }
            return;
        }
        let epoch = self.voice.epoch.clone();
        let (control, stop) = mpsc::channel();
        let (events, rx) = async_channel::unbounded();
        self.voice.playback = Some(Playback { id, _stop: control });
        let worker = std::thread::Builder::new()
            .name("gpui-speech".into())
            .spawn(move || {
                let started = match request {
                    Ef::PlaySpeech(bytes) => audio::play(bytes, stop, &events),
                    #[cfg(target_os = "macos")]
                    Ef::SpeakOnDevice(r) => apple::speak(r, stop, &events),
                    _ => Err(()),
                };
                if started.is_err() {
                    let _ = events.send_blocking(false);
                }
            });
        if worker.is_err() {
            self.voice.playback = None;
            if let Some(client) = &self.connection {
                client.answer(id, Some(failed))
            }
            return;
        }
        cx.spawn(async move |weak, cx| {
            let first = rx.recv().await;
            let _ = weak.update(cx, |this, _| {
                if Rc::ptr_eq(&epoch, &this.voice.epoch)
                    && let Some(client) = &this.connection
                {
                    client.answer(id, (first == Ok(false)).then_some(failed));
                }
            });
            // Closing the worker's channel marks the end of output.
            while rx.recv().await.is_ok() {}
            let _ = weak.update(cx, |this, cx| {
                if Rc::ptr_eq(&epoch, &this.voice.epoch)
                    && this.voice.playback.as_ref().is_some_and(|p| p.id == id)
                {
                    this.voice.playback = None;
                    cx.notify();
                }
            });
        })
        .detach()
    }
}

#[cfg(test)]
mod tests;
