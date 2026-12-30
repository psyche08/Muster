use super::{Capture, Desktop, It, Mic, Playback, Screen, Section, Stage, app, mpsc};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext, TestAppContext, base, px, size};
use muster_app_core::preview::Preview;
use muster_proto::v1;

fn fake_capture(d: &mut Desktop, stage: Stage) -> mpsc::Receiver<()> {
    let (finish, rx) = mpsc::channel();
    let (route, editor) = d.mic_target().expect("composer");
    d.voice.capture = Some(Capture {
        id: "attempt".into(),
        editor,
        on_device: route.on_device,
        gateway: route.gateway_asr,
        revision: d.voice_revision().map(str::to_owned),
        finish,
        stage,
    });
    rx
}

fn session() -> app::ViewModel {
    let [sample, _, _] = Preview::samples();
    let mut chat = sample.view();
    chat.draft = Some(app::ChatDraft {
        key: "opaque-a".into(),
        text: "original".into(),
        ..Default::default()
    });
    chat.composer_disabled_reason.clear();
    chat.voice = Some(app::ComposerVoiceView {
        available: true,
        ..Default::default()
    });
    app::ViewModel {
        screen: Screen::Chat as i32,
        workspace: Screen::Agents as i32,
        chat: Some(chat),
        agents: Some(Default::default()),
        ..Default::default()
    }
}

#[gpui_kit::test]
fn dictation_appends_once_to_current_text_without_sending(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1120.), px(780.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let app = view.unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        let mut vm = session();
        let finish = app.update(cx, |d, cx| {
            d.apply(vm.clone(), w, cx);
            fake_capture(d, Stage::Recording(8))
        });
        w.render_frame(cx);
        w.click("mic-finish", cx);
        assert!(finish.try_recv().is_ok());
        app.update(cx, |d, cx| {
            d.record_event("old", Mic::Clip(vec![1]), cx);
            assert!(d.sent.is_empty());
            d.record_event(
                "attempt",
                Mic::Clip(muster_agent::voice::silence_wav(100)),
                cx,
            );
        });
        w.render_frame(cx);
        w.click("send", cx);
        app.update(cx, |d, cx| {
            assert_eq!(d.sent.len(), 1);
            let Some(It::ComposerAction(a)) = &d.sent[0].it else {
                panic!()
            };
            assert_eq!(a.draft.as_ref().unwrap().key, "opaque-a");
            let Some(It::VoiceTranscribe(r)) = &a.action.as_ref().unwrap().it else {
                panic!()
            };
            assert_eq!(r.id, "attempt");
            assert_eq!(r.media_type, "audio/wav");
            d.composer
                .as_ref()
                .unwrap()
                .input
                .update(cx, |e, cx| e.set_value("newer draft", w, cx));
            let v = vm.chat.as_mut().unwrap().voice.as_mut().unwrap();
            v.transcript_id = "old".into();
            v.text = "wrong".into();
            d.apply(vm.clone(), w, cx);
            let v = vm.chat.as_mut().unwrap().voice.as_mut().unwrap();
            v.transcript_id = "attempt".into();
            v.text = "听写".into();
            d.apply(vm.clone(), w, cx);
            d.apply(vm.clone(), w, cx);
            assert_eq!(
                d.composer.as_ref().unwrap().input.read(cx).value(),
                "newer draft\n听写"
            );
            assert!(!d.voice.pending());
            assert_eq!(d.sent.len(), 1);
        })
    })
    .unwrap()
}

#[gpui_kit::test]
fn session_route_focus_and_reconnect_cancel_audio(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1120.), px(780.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let app = view.unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        app.update(cx, |d, cx| {
            let vm = session();
            for case in 0..6 {
                d.apply(vm.clone(), w, cx);
                let finish = fake_capture(d, Stage::Recording(4));
                let mut next = vm.clone();
                let chat = next.chat.as_mut().unwrap();
                match case {
                    0 => chat.device_id = "peer".into(),
                    1 => chat.session.as_mut().unwrap().id = "other".into(),
                    2 => chat.voice.as_mut().unwrap().gateway_asr = true,
                    3 => chat.draft.as_mut().unwrap().key = "opaque-b".into(),
                    4 => d.voice.blur(),
                    _ => d.reset_connection(w, cx),
                }
                d.apply(next, w, cx);
                assert_eq!(finish.try_recv(), Err(mpsc::TryRecvError::Disconnected));
                d.record_event("attempt", Mic::Clip(vec![1]), cx);
                assert!(d.sent.is_empty());
            }
            d.apply(vm.clone(), w, cx);
            let (stop, rx) = mpsc::channel();
            d.voice.playback = Some(Playback { id: 2, _stop: stop });
            let mut next = vm;
            next.screen = Screen::Settings as i32;
            d.apply(next, w, cx);
            assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Disconnected));
        })
    })
    .unwrap()
}

#[gpui_kit::test]
fn setup_saves_gateway_and_mic_without_reusing_a_local_secret(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1120.), px(850.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let app = view.unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        let vm = app::ViewModel {
            screen: Screen::Settings as i32,
            settings_section: Some(app::SettingsTarget {
                section: Section::LlmApi as i32,
                id: 1,
            }),
            gateway: Some(app::GatewayView {
                supported: true,
                config: Some(Box::new(v1::LlmConfig {
                    revision: "r1".into(),
                    translation_gateway: "existing".into(),
                    asr_model: "listen".into(),
                    gateways: vec![v1::LlmGateway {
                        id: "studio".into(),
                        name: "Studio".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                })),
                ..Default::default()
            }),
            voice_input: Some(v1::VoiceInputStatus {
                supported: true,
                enabled: true,
                key_stored: true,
                api_format: "openai".into(),
                base_url: "https://example.invalid/v1".into(),
                model: "original".into(),
                presets: vec![v1::VoiceInputPreset {
                    id: "one".into(),
                    api_format: "openai".into(),
                    base_url: "https://other.invalid/v1".into(),
                    model: "alt".into(),
                    label: "One".into(),
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        };
        app.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        w.click("edit-asr", cx);
        w.click(("asr-preset", 0usize), cx);
        w.click("save-asr", cx);
        assert!(app.read(cx).sent.is_empty());
        w.click(("asr-gateway", 0usize), cx);
        w.click("asr-enabled", cx);
        w.click("save-asr", cx);
        let Some(It::GatewaySettings(edit)) = &app.read(cx).sent.last().unwrap().it else {
            panic!()
        };
        let mic = edit.voice.as_ref().unwrap();
        assert!(!mic.enabled);
        assert_eq!(mic.model, "original");
        assert!(mic.api_key.is_empty());
        let next = edit.config.as_ref().unwrap();
        assert_eq!(next.translation_gateway, "existing");
        assert_eq!(next.asr_gateway, "studio");
        assert_eq!(next.asr_model, "listen");
        w.render_frame(cx);
        w.click("clear-asr", cx);
        assert_eq!(app.read(cx).sent.len(), 1);
        w.click("asr-confirm", cx);
        let Some(It::VoiceInput(r)) = &app.read(cx).sent.last().unwrap().it else {
            panic!()
        };
        assert_eq!(r.action, v1::voice_input_request::Action::ClearKey as i32);
    })
    .unwrap()
}

#[gpui_kit::test]
fn read_aloud_uses_the_projected_message_id_and_host_setup_only_enables_input(
    cx: &mut TestAppContext,
) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1120.), px(780.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let app = view.unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        let mut current = session();
        let chat = current.chat.as_mut().unwrap();
        chat.device_id = "studio".into();
        chat.session.as_mut().unwrap().id = "workshop".into();
        let mut row = app::ChatBlock {
            id: "response".into(),
            can_speak: true,
            ..Default::default()
        };
        let message = row.message.get_or_insert_with(Default::default);
        message.id = "message-id".into();
        message.role = "assistant".into();
        message.text = "Sample response".into();
        chat.timeline = vec![row];
        chat.voice = Some(app::ComposerVoiceView {
            setup: true,
            gateway_asr: true,
            ..Default::default()
        });
        current.voice_input = Some(v1::VoiceInputStatus {
            supported: true,
            enabled: false,
            api_format: "openai".into(),
            model: "original".into(),
            ..Default::default()
        });
        app.update(cx, |d, cx| d.apply(current, w, cx));
        w.render_frame(cx);
        w.click("speak-response", cx);
        w.click("enable-host-mic", cx);
        let sent = &app.read(cx).sent;
        assert_eq!(sent.len(), 2);
        let inner = |idx: usize| {
            let Some(It::ComposerAction(a)) = &sent[idx].it else {
                panic!()
            };
            a.action.as_ref().unwrap().it.as_ref().unwrap()
        };
        let It::TranslationAction(speak) = inner(0) else {
            panic!()
        };
        assert_eq!(speak.action, app::translation_action::Action::Speak as i32);
        assert_eq!(speak.message_id, "message-id");
        assert_eq!(speak.device, "studio");
        assert_eq!(speak.session, "workshop");
        assert!(speak.source.is_empty());
        let It::VoiceInput(activate) = inner(1) else {
            panic!()
        };
        assert_eq!(
            activate.action,
            v1::voice_input_request::Action::Save as i32
        );
        assert!(activate.enabled && activate.api_key.is_empty());
        assert_eq!(activate.model, "original");
    })
    .unwrap()
}
