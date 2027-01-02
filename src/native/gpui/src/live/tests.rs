use super::{Desktop, Fault, It, Screen, Section, app};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{App, AppContext, ElementId, TestAppContext, base, px, size};
use muster_app_core::preview::{Page, Preview};
use muster_proto::v1;
mod navigation;
mod settings;
mod terminal_history;
mod terminal_mouse;
mod workspace;

fn chat(mut chat: app::ChatView, key: &str) -> app::ViewModel {
    chat.draft = Some(app::ChatDraft {
        key: key.into(),
        ..Default::default()
    });
    chat.composer_disabled_reason.clear();
    app::ViewModel {
        screen: Screen::Chat as i32,
        workspace: Screen::Agents as i32,
        chat: Some(chat),
        agents: Some(Default::default()),
        ..Default::default()
    }
}

#[gpui_kit::test]
fn late_receipts_and_reconnect_keep_newer_text_in_its_own_editor(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1040.), px(740.)), |w, cx| {
        let desktop = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(desktop.clone());
        base::Root::new(desktop, w, cx)
    });
    let app = view.unwrap();
    let [sample, _, _] = Preview::samples();
    cx.update_window(window.into(), |_, w, cx| {
        let mut current = chat(sample.view(), "opaque-a");
        app.update(cx, |d, cx| d.apply(current.clone(), w, cx));
        w.render_frame(cx);
        let input = |cx: &App| {
            ElementId::from((
                "input",
                app.read(cx).composer.as_ref().unwrap().input.entity_id(),
            ))
        };
        w.click(input(cx), cx);
        w.input("第一条", cx);
        assert!(app.read(cx).sent.is_empty());
        w.click("send", cx);
        let sent = |cx: &App| {
            let Some(It::ComposerAction(a)) = app.read(cx).sent.last().unwrap().it.as_ref() else {
                panic!("no snapshot")
            };
            let Some(It::AgentSend(send)) = a.action.as_ref().unwrap().it.as_ref() else {
                panic!("not a send")
            };
            assert_eq!(a.draft.as_ref().unwrap().key, "opaque-a");
            assert_eq!(send.text, a.draft.as_ref().unwrap().text);
            assert!(!send.draft_id.is_empty());
            send.draft_id.clone()
        };
        let first = sent(cx);
        w.click("send", cx);
        assert_eq!(first, sent(cx));
        w.click(input(cx), cx);
        w.input(" + later", cx);
        current.chat.as_mut().unwrap().sent_draft_id = first;
        app.update(cx, |d, cx| d.apply(current.clone(), w, cx));
        w.render_frame(cx);
        let edited = app
            .read(cx)
            .composer
            .as_ref()
            .unwrap()
            .input
            .read(cx)
            .value();
        assert!(edited.contains("later") && edited.contains("第一条"));
        app.update(cx, |d, cx| {
            d.fault = Some(Fault::Daemon);
            d.dispatch(super::agents("*"), cx);
            assert_eq!(d.sent.len(), 2);
            d.reset_connection(w, cx);
            assert!(d.vm.chat.is_none() && !d.ready);
            d.apply(chat(sample.view(), "opaque-b"), w, cx);
            assert!(
                d.composer
                    .as_ref()
                    .unwrap()
                    .input
                    .read(cx)
                    .value()
                    .is_empty()
            );
            d.apply(current.clone(), w, cx);
            assert_eq!(d.composer.as_ref().unwrap().input.read(cx).value(), edited);
        });
        w.render_frame(cx);
        w.click("send", cx);
        let last = sent(cx);
        assert_ne!(last, current.chat.as_ref().unwrap().sent_draft_id);
        current.chat.as_mut().unwrap().sent_draft_id = last;
        app.update(cx, |d, cx| d.apply(current, w, cx));
        assert!(
            app.read(cx)
                .composer
                .as_ref()
                .unwrap()
                .input
                .read(cx)
                .value()
                .is_empty()
        );
    })
    .unwrap()
}

#[gpui_kit::test]
fn virtual_list_keeps_the_visible_message_on_prepend(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(960.), px(680.)), |w, cx| {
        let desktop = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(desktop.clone());
        base::Root::new(desktop, w, cx)
    });
    let app = view.unwrap();
    let [_, _, mut history] = Preview::samples();
    cx.update_window(window.into(), |_, w, cx| {
        app.update(cx, |d, cx| d.apply(chat(history.view(), "sample"), w, cx));
        w.render_frame(cx);
        let anchor = |cx: &App| {
            let d = app.read(cx);
            let pos = d.transcript.logical_scroll_top();
            (
                d.vm.chat.as_ref().unwrap().timeline[pos.item_ix].id.clone(),
                pos.offset_in_item,
            )
        };
        let before = anchor(cx);
        app.update(cx, |d, cx| {
            d.apply(chat(history.page(Page::Earlier), "sample"), w, cx)
        });
        w.render_frame(cx);
        assert_eq!(anchor(cx), before);
        w.click("tab-trace", cx);
        w.click("tab-chat", cx);
        w.render_frame(cx);
        assert_eq!(anchor(cx), before);
        w.click("settings", cx);
        let Some(It::ComposerAction(a)) = app.read(cx).sent.last().unwrap().it.as_ref() else {
            panic!("missing draft")
        };
        assert!(matches!(
            a.action.as_ref().unwrap().it,
            Some(It::OpenSettings(_))
        ));
    })
    .unwrap()
}

#[gpui_kit::test]
fn sidebar_and_settings_send_typed_intents_without_optimistic_writes(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1080.), px(760.)), |w, cx| {
        let desktop = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(desktop.clone());
        base::Root::new(desktop, w, cx)
    });
    let app = view.unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        let session = v1::AgentSession {
            device_id: "device-b".into(),
            id: "one".into(),
            title: "Example".into(),
            ..Default::default()
        };
        let vm = app::ViewModel {
            screen: Screen::Agents as i32,
            workspace: Screen::Agents as i32,
            agents: Some(app::AgentsView {
                sections: vec![app::AgentCatalogSection {
                    title: "Group".into(),
                    expanded: true,
                    count: 1,
                    rows: vec![app::AgentCatalogRow {
                        session: Some(session),
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        };
        app.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        w.click(("entry", 1usize), cx);
        let Some(It::OpenAgent(open)) = &app.read(cx).sent[0].it else {
            panic!("no session")
        };
        assert_eq!(open.device_id, "device-b");
        assert_eq!(open.session, "one");
        w.click(
            ElementId::from(("input", app.read(cx).search.entity_id())),
            cx,
        );
        w.input("example", cx);
        w.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, w, cx| {
        let mut vm = app.read(cx).vm.as_ref().clone();
        let Some(It::AgentCatalogAction(query)) = &app.read(cx).sent.last().unwrap().it else {
            panic!("missing search")
        };
        assert_eq!(query.value, "example");
        vm.screen = Screen::Settings as i32;
        vm.settings_section = Some(app::SettingsTarget {
            section: Section::Appearance as i32,
            id: 1,
        });
        vm.work_display = Some(Default::default());
        app.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        w.click("style-true-ChangesAndChecks", cx);
        let Some(It::SetWorkDisplay(choice)) = &app.read(cx).sent.last().unwrap().it else {
            panic!("missing choice")
        };
        assert!(choice.completed);
        assert_eq!(choice.style(), app::work_display::Style::ChangesAndChecks);
        w.click(
            ElementId::from(("input", app.read(cx).settings_search.entity_id())),
            cx,
        );
        w.input("ASR", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, w, cx| {
        let mut vm = app.read(cx).vm.as_ref().clone();
        w.render_frame(cx);
        assert!(w.find("settings-LlmApi-Recognition").visible());
        assert!(w.try_find("settings-Appearance").is_none());
        assert_eq!(app.read(cx).vm.work_display, Some(Default::default()));
        vm.settings_section.as_mut().unwrap().section = Section::LlmApi as i32;
        vm.gateway = Some(app::GatewayView {
            supported: true,
            config: Some(Box::new(v1::LlmConfig {
                revision: "r1".into(),
                ax_model: "ax-original".into(),
                tts_model: "tts-original".into(),
                translation_model: "translation-original".into(),
                asr_model: "asr-original".into(),
                gateways: vec![v1::LlmGateway {
                    id: "lan".into(),
                    name: "Local".into(),
                    ..Default::default()
                }],
                ..Default::default()
            })),
            ..Default::default()
        });
        app.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        w.click(("edit-model", 1usize), cx);
        w.click(("gateway", 0usize), cx);
        w.click("save-model", cx);
        let Some(It::GatewaySettings(edit)) = &app.read(cx).sent.last().unwrap().it else {
            panic!("missing edit")
        };
        let mut expected = vm.gateway.as_ref().unwrap().config.clone().unwrap();
        expected.translation_gateway = "lan".into();
        assert!(edit.keys.is_empty());
        assert_eq!(edit.config.as_ref(), Some(&expected));
        vm.gateway.as_mut().unwrap().config = Some(expected.clone());
        app.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        w.click(("edit-model", 0usize), cx);
        assert!(w.try_find("x-api-key").is_none());
        w.click(("gateway", 0usize), cx);
        w.click("x-api-key", cx);
        w.click("save-model", cx);
        let Some(It::GatewaySettings(edit)) = &app.read(cx).sent.last().unwrap().it else {
            panic!()
        };
        expected.ax_gateway = "lan".into();
        expected.ax_api_key_header = true;
        assert_eq!(edit.config.as_ref(), Some(&expected));
        vm.gateway.as_mut().unwrap().config = Some(expected.clone());
        app.update(cx, |d, cx| d.apply(vm, w, cx));
        w.render_frame(cx);
        w.click(("edit-model", 0usize), cx);
        w.click("default-gateway", cx);
        w.click("save-model", cx);
        let Some(It::GatewaySettings(edit)) = &app.read(cx).sent.last().unwrap().it else {
            panic!()
        };
        expected.ax_gateway.clear();
        assert_eq!(edit.config.as_ref(), Some(&expected));
    })
    .unwrap()
}

#[gpui_kit::test]
fn new_session_and_workspace_paths_follow_the_projected_host(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1080.), px(760.)), |w, cx| {
        let desktop = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(desktop.clone());
        base::Root::new(desktop, w, cx)
    });
    let app = view.unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        let mut vm = app::ViewModel {
            screen: Screen::Agents as i32,
            workspace: Screen::Agents as i32,
            agents: Some(app::AgentsView {
                new_session: Some(app::NewSessionView {
                    device_id: "device".into(),
                    provider: "sample".into(),
                    devices: vec![app::NewSessionDevice {
                        device_id: "device".into(),
                        name: "Studio".into(),
                        providers: vec![app::NewSessionProvider {
                            id: "sample".into(),
                            kind: "cli".into(),
                            label: "Example".into(),
                            ..Default::default()
                        }],
                        ..Default::default()
                    }],
                    places: vec![app::NewSessionPlace {
                        name: "Demo".into(),
                        path: "/demo".into(),
                        ..Default::default()
                    }],
                    models: vec!["test-model".into()],
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        app.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        w.click("new-session", cx);
        w.click("create-session", cx);
        assert_eq!(app.read(cx).sent.len(), 1);
        w.click(("place", 0usize), cx);
        w.click(("model", 1usize), cx);
        w.click("create-session", cx);
        let Some(It::NewSessionCreate(create)) = &app.read(cx).sent.last().unwrap().it else {
            panic!("no creation")
        };
        assert_eq!(create.device_id, "device");
        assert_eq!(create.directory, "/demo");
        assert_eq!(create.model, "test-model");
        assert!(create.prompt.is_empty());
        vm.screen = Screen::Files as i32;
        vm.files = Some(app::FilesView {
            path: "src/lib".into(),
            entries: vec![v1::FileEntry {
                name: "app.rs".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        app.update(cx, |d, cx| d.apply(vm, w, cx));
        w.render_frame(cx);
        w.click(("path", 0usize), cx);
        let Some(It::OpenFile(file)) = &app.read(cx).sent.last().unwrap().it else {
            panic!("no file")
        };
        assert_eq!(file.path, "src/lib/app.rs");
        w.click("parent", cx);
        let Some(It::OpenFiles(dir)) = &app.read(cx).sent.last().unwrap().it else {
            panic!("no folder")
        };
        assert_eq!(dir.path, "src");
    })
    .unwrap();
}

#[gpui_kit::test]
fn answers_and_queued_actions_are_bound_to_the_projected_interaction(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1080.), px(760.)), |w, cx| {
        let desktop = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(desktop.clone());
        base::Root::new(desktop, w, cx)
    });
    let app = view.unwrap();
    let [sample, _, _] = Preview::samples();
    cx.update_window(window.into(), |_, w, cx| {
        let mut vm = chat(sample.view(), "one");
        let question = v1::PendingInteraction {
            id: "ask".into(),
            kind: "question".into(),
            prompt: "Choose".into(),
            questions: vec![v1::InteractionQuestion {
                id: "q1".into(),
                multi_select: true,
                prompt: "Which?".into(),
                options: ["alpha", "beta"]
                    .into_iter()
                    .map(|name| v1::QuestionOption {
                        id: name.into(),
                        label: name.into(),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            }],
            ..Default::default()
        };
        vm.chat.as_mut().unwrap().interactions.push(question);
        app.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        w.click("question-ask-0-0", cx);
        w.click("question-ask-0-1", cx);
        assert!(app.read(cx).sent.is_empty());
        w.click("answer-ask", cx);
        let response = |cx: &App| {
            let Some(It::ComposerAction(wrap)) = &app.read(cx).sent.last().unwrap().it else {
                panic!("no draft")
            };
            let Some(It::AgentRespond(reply)) = &wrap.action.as_ref().unwrap().it else {
                panic!("no answer")
            };
            reply.clone()
        };
        let reply = response(cx);
        assert_eq!(reply.interaction, "ask");
        assert_eq!(reply.answers[0].question_id, "q1");
        assert_eq!(reply.answers[0].option_ids, ["alpha", "beta"]);
        let c = vm.chat.as_mut().unwrap();
        c.interactions.clear();
        c.queue = Some(app::QueuedMessagesView {
            messages: vec![v1::PendingInteraction {
                id: "queued".into(),
                prompt: "Example".into(),
                actions: vec![v1::InteractionAction {
                    id: "now".into(),
                    label: "Send".into(),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        });
        app.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        w.click("respond-queued-now", cx);
        assert_eq!(response(cx).interaction, "queued");
        assert_eq!(response(cx).option, "now");
        vm.chat.as_mut().unwrap().response_unknown = true;
        app.update(cx, |d, cx| d.apply(vm, w, cx));
        w.render_frame(cx);
        w.click("respond-queued-now", cx);
        assert_eq!(app.read(cx).sent.len(), 2);
    })
    .unwrap()
}

#[gpui_kit::test]
fn return_submits_once_shift_return_inserts_a_line_and_retry_is_explicit(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(960.), px(680.)), |w, cx| {
        let desktop = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(desktop.clone());
        base::Root::new(desktop, w, cx)
    });
    let app = view.unwrap();
    let [sample, _, _] = Preview::samples();
    cx.update_window(window.into(), |_, w, cx| {
        app.update(cx, |d, cx| d.apply(chat(sample.view(), "one"), w, cx));
        w.render_frame(cx);
        let input = app.read(cx).composer.as_ref().unwrap().input.entity_id();
        w.click(ElementId::from(("input", input)), cx);
        w.input("first", cx);
        w.press("shift-enter", cx);
        w.input("second", cx);
        w.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, w, cx| {
        let sent = |cx: &App| {
            let Some(It::ComposerAction(action)) = &app.read(cx).sent.last().unwrap().it else {
                panic!("missing snapshot")
            };
            let Some(It::AgentSend(s)) = &action.action.as_ref().unwrap().it else {
                panic!("no send")
            };
            s.clone()
        };
        assert_eq!(app.read(cx).sent.len(), 1);
        let send = sent(cx);
        assert_eq!(send.text, "first\nsecond");
        let mut vm = chat(sample.view(), "one");
        vm.chat.as_mut().unwrap().unconfirmed = Some(app::UnconfirmedSend {
            token: "receipt".into(),
            ..Default::default()
        });
        app.update(cx, |d, cx| d.apply(vm, w, cx));
        w.render_frame(cx);
        w.click("retry-send", cx);
        assert_eq!(app.read(cx).sent.len(), 1);
        w.click("confirm-retry", cx);
        let retry = sent(cx);
        assert_eq!(retry.release_unconfirmed, "receipt");
        assert_ne!(send.draft_id, retry.draft_id);
    })
    .unwrap()
}

#[cfg(unix)]
#[gpui_kit::test]
fn picker_result_is_editor_scoped_and_empty_text_is_not_an_upload_receipt(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1080.), px(760.)), |w, cx| {
        let desktop = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(desktop.clone());
        base::Root::new(desktop, w, cx)
    });
    let app = view.unwrap();
    let [sample, _, _] = Preview::samples();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("attachment.txt");
    std::fs::write(&path, b"example").unwrap();
    let fixture = |key| {
        let mut vm = chat(sample.view(), key);
        let c = vm.chat.as_mut().unwrap();
        c.attachment_count_limit = 1;
        c.attachment_bytes_limit = 20;
        vm
    };
    cx.update_window(window.into(), |_, w, cx| {
        app.update(cx, |d, cx| d.apply(fixture("a"), w, cx));
        w.render_frame(cx);
        w.click("attach", cx);
        app.update(cx, |d, cx| d.apply(fixture("b"), w, cx));
    })
    .unwrap();
    cx.simulate_path_prompt_response(|_| Some(vec![path.clone()]));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find(("detach-file", 0usize)).is_none());
        w.click("attach", cx);
    })
    .unwrap();
    cx.simulate_path_prompt_response(|options| {
        assert!(options.multiple && options.files && !options.directories);
        Some(vec![path])
    });
    cx.run_until_parked();
    cx.update_window(window.into(), |_, w, cx| {
        w.render_frame(cx);
        assert!(app.read(cx).sent.is_empty());
        assert!(w.find(("detach-file", 0usize)).visible());
        w.click("send", cx);
        let Some(It::ComposerAction(snapshot)) = app.read(cx).sent.last().unwrap().it.clone()
        else {
            panic!("missing snapshot")
        };
        let Some(It::AgentSend(send)) = snapshot.action.unwrap().it else {
            panic!("no send")
        };
        assert!(send.text.is_empty());
        assert_eq!(send.attachments[0].name, "attachment.txt");
        assert_eq!(send.attachments[0].data, b"example");
        let mut vm = fixture("b");
        vm.chat.as_mut().unwrap().draft = snapshot.draft;
        vm.chat.as_mut().unwrap().sending = true;
        app.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        assert!(w.find(("detach-file", 0usize)).visible());
        vm.chat.as_mut().unwrap().sending = false;
        vm.chat.as_mut().unwrap().sent_draft_id = send.draft_id;
        app.update(cx, |d, cx| d.apply(vm, w, cx));
        w.render_frame(cx);
        assert!(w.try_find(("detach-file", 0usize)).is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn onboarding_uses_the_local_device_and_drops_the_invite_when_leaving(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1000.), px(800.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let app = view.unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        let mut vm = app::ViewModel {
            screen: Screen::Onboarding as i32,
            self_: Some(v1::DeviceInfo { device_id: "one".into(), name: "Studio".into(), kind: "desktop".into(), ..Default::default() }),
            ..Default::default()
        };
        app.update(cx, |d,cx| d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        assert!(w.try_find("setup-submit").is_none());
        vm.network = Some(Default::default());
        app.update(cx, |d,cx| d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        let field = app.read(cx).network.setup.as_ref().unwrap().invite.clone();
        assert!(field.read(cx).context_menu_capabilities().is_masked());
        w.click(ElementId::from(("input", field.entity_id())), cx);
        w.input("  synthetic-invite  ", cx);
        w.click("setup-submit", cx);
        let Some(It::JoinNetwork(join)) = app.read(cx).sent.last().unwrap().it.as_ref() else {panic!()};
        assert_eq!(join.invite_text, "synthetic-invite");
        assert_eq!((join.device_name.as_str(),join.device_kind.as_str()), ("Studio","desktop"));
        vm.screen = Screen::Join as i32;
        app.update(cx, |d,cx| d.apply(vm.clone(),w,cx));
        assert!(app.read(cx).network.setup.is_none());
        vm.screen = Screen::Onboarding as i32;
        app.update(cx, |d,cx| d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        assert!(app.read(cx).network.setup.as_ref().unwrap().invite.read(cx).value().is_empty());
        w.click("setup-create",cx);
        let name = &app.read(cx).network.setup.as_ref().unwrap().name;
        w.click(ElementId::from(("input",name.entity_id())),cx);
        w.input("Studio network",cx);
        w.click("setup-submit",cx);
        assert!(matches!(&app.read(cx).sent[1].it, Some(It::CreateNetwork(c)) if c.name=="Studio network" && c.vnet_cidr.is_empty()));
        vm.screen = Screen::Invite as i32;
        vm.invite = Some(app::InviteView { text: "synthetic".into(), expires_unix: u64::MAX });
        app.update(cx,|d,cx| d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        assert!(w.try_find("copy-invite").is_none());
        vm.can_invite = true;
        app.update(cx,|d,cx| d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        assert!(w.find("copy-invite").visible());
        vm.invite.as_mut().unwrap().expires_unix=1;
        app.update(cx,|d,cx| d.apply(vm,w,cx));
        w.render_frame(cx);
        assert!(w.try_find("copy-invite").is_none());
        assert_eq!(app.read(cx).sent.len(),2);
    }).unwrap()
}

#[gpui_kit::test]
fn roster_controls_follow_projected_capabilities_and_invalidate_stale_edits(
    cx: &mut TestAppContext,
) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1090.), px(820.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let app = view.unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        let access = app::AccessView {
            sections: vec![app::AccessSection {
                title: "Agents".into(),
                toggle: Some(app::AccessItem {scope:"agents".into(), label:"Enabled".into(),granted:true,..Default::default()}),
                items: vec![app::AccessItem {scope:"agents:codex".into(),label:"Codex".into(),granted:true,requires_toggle:true}],
                ..Default::default()
            }], ..Default::default()
        };
        let mut vm=app::ViewModel {
            screen: Screen::Settings as i32,
            settings_section: Some(app::SettingsTarget {section:Section::Members as i32,id:1}),
            pending: vec![v1::PendingJoin {device_id:"two".into(),invite_id:"first".into(),name:"Tablet".into(),fingerprint:"A1".into(),..Default::default()}],
            join_access: Some(access.clone()), network:Some(Default::default()),
            ..Default::default()
        };
        app.update(cx, |d,cx| d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        assert!(w.try_find("invite-device").is_none());
        vm.can_invite=true;
        app.update(cx, |d,cx| d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        w.click(("review-join",0usize),cx);
        vm.pending[0].invite_id="second".into();
        app.update(cx, |d,cx| d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        assert!(app.read(cx).network.editor.is_none());
        assert!(app.read(cx).sent.is_empty());
        w.click(("review-join",0usize),cx);
        w.click("grant-0-1",cx);
        w.click("grant-0-0",cx);
        w.click("confirm-member",cx);
        assert!(app.read(cx).sent.is_empty(), "empty scopes would accept requested grants");
        w.click("grant-0-0",cx);
        w.click("confirm-member",cx);
        assert!(matches!(&app.read(cx).sent[0].it, Some(It::DecideJoin(j)) if j.approve && j.device_id=="two" && j.scopes==["agents"]));
        vm.screen=Screen::Device as i32;
        vm.selected_device="three".into();
        vm.network.as_mut().unwrap().members=vec![v1::MemberView {device_id: "three".into(), name:"Laptop".into(),role:"member".into(),..Default::default()}];
        vm.device_access=Some(access);
        vm.device_actions=Some(app::DeviceActions {can_edit_access:true,can_remove:true,..Default::default()});
        app.update(cx, |d,cx| d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        w.click("edit-grants",cx);
        vm.device_access.as_mut().unwrap().sections[0].items[0].granted=false;
        app.update(cx, |d,cx| d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        assert!(app.read(cx).network.editor.is_none());
        w.click("remove-device",cx);
        w.click("cancel-member",cx);
        assert_eq!(app.read(cx).sent.len(),1);
        w.click("edit-grants",cx);
        w.click("grant-0-1",cx);
        w.click("confirm-member",cx);
        assert!(matches!(&app.read(cx).sent[1].it, Some(It::SetScopes(s)) if s.device_id=="three" && s.role.is_empty() && s.scopes==["agents","agents:codex"]));
        vm.device_actions = None;
        app.update(cx, |d,cx| d.apply(vm,w,cx));
        w.render_frame(cx);
        assert!(w.try_find("edit-grants").is_none() && w.try_find("remove-device").is_none());
    }).unwrap()
}

#[gpui_kit::test]
fn presence_actions_require_current_capability_and_separate_consent(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1150.), px(920.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let root = view.unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        let mut vm = app::ViewModel {
            screen: Screen::Device as i32,
            selected_device: "peer".into(),
            device_actions: Some(app::DeviceActions::default()),
            network: Some(v1::NetworkStatus {
                members: vec![v1::MemberView {
                    device_id: "peer".into(),
                    name: "Studio".into(),
                    fingerprint: "A1".into(),
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        };
        root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        assert!(w.try_find("presence-enroll").is_none());
        vm.device_actions.as_mut().unwrap().presence_enrolled = Some(false);
        root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        assert!(w.try_find("presence-revoke").is_none());
        w.click("presence-with-control", cx);
        assert!(root.read(cx).sent.is_empty());
        vm.network.as_mut().unwrap().members[0].fingerprint = "B2".into();
        root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        assert!(w.try_find("confirm-member").is_none());
        w.click("presence-enroll", cx);
        w.click("confirm-member", cx);
        assert!(
            matches!(&root.read(cx).sent[0].it,Some(It::SetMemberPresence(r))
            if r.device_id == "peer" && !r.revoke && !r.grant_locked_control)
        );
        w.click("presence-with-control", cx);
        vm.device_actions.as_mut().unwrap().presence_enrolled = Some(true);
        root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        assert!(w.try_find("confirm-member").is_none());
        w.click("presence-with-control", cx);
        w.click("confirm-member", cx);
        assert!(
            matches!(&root.read(cx).sent[1].it, Some(It::SetMemberPresence(r))
            if r.device_id == "peer" && !r.revoke && r.grant_locked_control)
        );
        w.click("presence-revoke", cx);
        w.click("confirm-member", cx);
        assert!(
            matches!(&root.read(cx).sent[2].it, Some(It::SetMemberPresence(r))
            if r.device_id == "peer" && r.revoke && !r.grant_locked_control)
        );
        w.click("presence-revoke", cx);
        vm.network.as_mut().unwrap().members[0].role = "member".into();
        root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        assert!(w.try_find("confirm-member").is_none());
        w.click("presence-revoke", cx);
        vm.device_actions.as_mut().unwrap().presence_enrolled = None;
        root.update(cx, |d, cx| d.apply(vm, w, cx));
        w.render_frame(cx);
        assert!(w.try_find("confirm-member").is_none());
        assert_eq!(root.read(cx).sent.len(), 3);
    })
    .unwrap();
}

#[gpui_kit::test]
fn access_mode_and_local_app_reviews_expire_with_their_projections(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1150.), px(920.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let root = view.unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        let mut vm = app::ViewModel {
            screen: Screen::Settings as i32,
            settings_section: Some(app::SettingsTarget { section: Section::Members as i32,id:1 }),
            network: Some(v1::NetworkStatus {
                network_id: "studio".into(), access_mode: "basic".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        root.update(cx, |d,cx| d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        assert!(w.try_find("change-network-mode").is_none());
        vm.can_invite = true;
        root.update(cx, |d,cx| d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        w.click("change-network-mode",cx);
        assert!(root.read(cx).sent.is_empty());
        vm.can_invite = false;
        root.update(cx, |d,cx| d.apply(vm.clone(),w,cx));
        assert!(root.read(cx).network.review.is_none());
        vm.can_invite = true;
        root.update(cx, |d,cx| d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        w.click("change-network-mode",cx);
        w.click("confirm-access-review",cx);
        assert!(matches!(&root.read(cx).sent[0].it, Some(It::SetNetworkAccessMode(r)) if r.mode=="advanced"));
        vm.settings_section = Some(app::SettingsTarget { section:Section::Access as i32,id:2 });
        vm.policy = Some(v1::Policy {open_ports:vec!["tcp/22".into()],..Default::default()});
        vm.application_access = Some(app::ApplicationAccessView {
            agents:vec![app::AgentControlChoice {label:"Editor".into(),bundle_id:"example.editor".into(),
                ..Default::default()},app::AgentControlChoice {label:"CLI".into(), ..Default::default()}],
            ..Default::default()
        });
        root.update(cx, |d,cx| d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        assert!(w.try_find(("app-control",1usize)).is_none());
        w.click(("app-control",0usize),cx);
        assert!(matches!(&root.read(cx).sent[1].it, Some(It::EditApplicationAccess(r))
            if r.bundle_id=="example.editor" && r.enabled));
        assert!(w.try_find("review-app-access").is_none());
        let apps = vm.application_access.as_mut().unwrap();
        apps.changed = true;
        apps.agents[0].enabled = true;
        apps.bundles.push("example.editor".into());
        root.update(cx, |d,cx| d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        w.click("review-app-access",cx);
        vm.policy.as_mut().unwrap().offer_agent = true;
        root.update(cx, |d,cx| d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        assert!(w.try_find("confirm-access-review").is_none());
        w.click("review-app-access",cx);
        w.click("cancel-access-review",cx);
        assert_eq!(root.read(cx).sent.len(),2);
        w.click("review-app-access",cx);
        w.click("confirm-access-review",cx);
        assert!(matches!(&root.read(cx).sent[2].it,Some(It::SetPolicy(r)) if r.policy==vm.policy));
    }).unwrap();
}

#[gpui_kit::test]
fn terminal_keyboard_resize_paste_and_managed_shell_stay_on_the_visible_grid(
    cx: &mut TestAppContext,
) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1100.), px(760.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let app = view.unwrap();
    cx.update_window(window.into(),|_,w,cx|{
        let mut vm=app::ViewModel{
            screen:Screen::Terminals as i32,workspace:Screen::Terminals as i32,
            terminals:Some(app::TerminalsView{
                can_create:true,device_id:"*".into(),
                sources:vec![v1::TerminalSource{source:"host/tmux".into(),label:"New shell".into()}],
                sessions:vec![v1::TerminalSession{id:"term".into(),device_id:"host".into(),title:"Example".into(),..Default::default()}],
                ..Default::default()
            }),..Default::default()
        };
        app.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        w.click(("new-terminal",0usize),cx);
        assert!(matches!(&app.read(cx).sent[0].it,Some(It::TerminalCreate(r)) if r.source=="host/tmux"&&!r.attach_managed));
        w.click(("term",0usize),cx);
        assert!(matches!(&app.read(cx).sent[1].it,Some(It::OpenTerminal(r)) if r.device_id=="host" && r.session=="term"));
        vm.screen=Screen::Terminal as i32;
        vm.terminal=Some(app::TerminalView{
            device_id:"host".into(),session:"term".into(),cursor_x:3,cursor_y:1,cols:90,rows:24,
            lines:vec![v1::TerminalLine{text:"演示 > ".into(),cell_widths:vec![2,2,1,1,1],..Default::default()}],
            ..Default::default()
        });
        app.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        assert!(w.try_find("fit-terminal").is_none()&&w.try_find("terminal-paste").is_none());
        let origin=w.find("terminal-output").bounds().origin;
        w.drag(origin+gpui_kit::point(px(2.),px(4.)),origin+gpui_kit::point(px(20.),px(4.)),cx);
        w.press("ctrl-shift-c",cx);
        assert_eq!(cx.read_from_clipboard().and_then(|c|c.text()).as_deref(),Some("演示"));
        assert_eq!(app.read(cx).sent.len(),2);
        w.click("terminal-output",cx);
        w.press("ctrl-c",cx);
        w.press("up",cx);
        assert!(matches!(&app.read(cx).sent[2].it,Some(It::TerminalKey(k)) if k.key=="ctrl-c"));
        assert!(matches!(&app.read(cx).sent[3].it,Some(It::TerminalKey(k)) if k.key=="up"));
        let term=vm.terminal.as_mut().unwrap();term.resizable=true;term.can_paste=true;term.history_token=19;
        app.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        w.click("fit-terminal",cx);
        assert!(matches!(&app.read(cx).sent[4].it,Some(It::TerminalResize(r)) if r.cols>0 && r.rows>0));
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("one\ntwo".into()));
        w.click("terminal-paste",cx);
        use app::terminal_paste_action::{Decision, Edit};
        assert!(matches!(&app.read(cx).sent[5].it,Some(It::TerminalPasteAction(r)) if r.token==19 && r.edit==Some(Edit::Prepare("one\ntwo".into()))));
        let input=app.read(cx).term.input.clone();
        w.click(ElementId::from(("input",input.entity_id())),cx);
        w.input("测试文本",cx);
        w.click("type",cx);
        assert!(matches!(&app.read(cx).sent[6].it,Some(It::TerminalCommit(r)) if r.token==19 && r.text=="测试文本"));
        w.click(ElementId::from(("input",input.entity_id())),cx);
        w.input("只在旧终端",cx);
        vm.terminal.as_mut().unwrap().paste_review=Some(app::TerminalPasteReview {
            token: 25, text:"one\ntwo".into(),returns:1,..Default::default()
        });
        app.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        assert!(w.try_find("terminal-output").is_none() && w.try_find("paste-trim").is_none());
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("changed".into()));
        w.click("paste-cancel",cx);
        let r=vm.terminal.as_mut().unwrap().paste_review.as_mut().unwrap();
        r.token=27;
        r.text.push('\n');
        r.trailing_return=true;
        r.returns=2;
        r.mode_changed=true;
        app.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        w.click("paste-trim",cx);
        w.click("paste-confirm",cx);
        for (i, token, d) in [(7,25,Decision::Cancel),(8,27,Decision::OmitTrailingReturns),(9,27,Decision::Paste)] {
            assert!(matches!(&app.read(cx).sent[i].it,Some(It::TerminalPasteAction(r)) if r.token==token && r.edit==Some(Edit::Decide(d as i32))));
        }
        vm.terminal.as_mut().unwrap().paste_review=None;
        vm.screen=Screen::Chat as i32;
        vm.chat=Some(app::ChatView{terminal:Some(app::SessionTerminalView{attached:true,can_end:true,can_restart:true,..Default::default()}),..Default::default()});
        vm.terminal.as_mut().unwrap().session="managed".into();
        app.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        assert!(app.read(cx).term.input.read(cx).value().is_empty());
        w.click("end-shell",cx);
        assert!(w.find("confirm-shell").visible());
        vm.terminal.as_mut().unwrap().device_id="another".into();
        app.update(cx,|d,cx|d.apply(vm,w,cx));
        w.render_frame(cx);
        assert!(w.try_find("confirm-shell").is_none());
        assert_eq!(app.read(cx).sent.len(),10);
        w.click("detach",cx);
        assert!(matches!(&app.read(cx).sent[10].it,Some(It::SessionTerminalAction(a)) if a.action()==app::session_terminal_action::Action::Detach));
    }).unwrap()
}

#[gpui_kit::test]
fn task_edits_are_local_revision_bound_and_never_replay_uncertain_results(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1140.), px(860.)), |w, cx| {
        let desktop = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(desktop.clone());
        base::Root::new(desktop, w, cx)
    });
    let desktop = view.unwrap();
    cx.update_window(window.into(),|_,w,cx|{
        let issue=v1::MulticaIssue{id:"issue".into(),title:"Synthetic issue".into(),revision:"rev-a".into(),..Default::default()};
        let mut vm=app::ViewModel{
            screen:Screen::Multica as i32,
            multica_workspace:Some(app::MulticaWorkspaceView{
                visible:true,selected_device:"studio".into(),
                devices:vec![app::MulticaDevice{device_id:"studio".into(),name:"Studio".into(),connected:true,
                    service:Some(v1::MulticaService{can_view:true,..Default::default()})}],
                ..Default::default()
            }),
            multica_page:Some(v1::MulticaPage{
                workspace_id:"work".into(),offset:12,issues:vec![issue.clone()],runs:vec![v1::MulticaRun{id:"run-5".into(),can_cancel:true,..Default::default()}],
                ..Default::default()
            }),
            ..Default::default()
        };
        desktop.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        assert!(w.try_find("new-task").is_none());
        w.click(("issue",0usize),cx);
        assert!(matches!(&desktop.read(cx).sent[0].it,Some(It::MulticaBrowse(q)) if q.workspace_id=="work" && q.offset==12 && q.issue_id=="issue"));
        vm.multica_page.as_mut().unwrap().issue=Some(issue);
        desktop.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        assert!(w.try_find("task-edit").is_none());
        vm.multica_workspace.as_mut().unwrap().selected_is_local=true;
        desktop.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        w.click("task-edit",cx);
        w.render_frame(cx);
        assert!(w.try_find("confirm-task").is_some());
        vm.multica_page.as_mut().unwrap().issue.as_mut().unwrap().revision="rev-b".into();
        desktop.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        assert!(w.try_find("confirm-task").is_none());
        w.click(("stop-run",0usize),cx);
        w.render_frame(cx);
        assert_eq!(desktop.read(cx).sent.len(),1);
        w.click("confirm-task",cx);
        w.render_frame(cx);
        let Some(It::MulticaMutation(m))=&desktop.read(cx).sent[1].it else{panic!()};
        assert!(m.op_id.is_empty() && m.workspace_id=="work");
        assert!(matches!(&m.action,Some(v1::multica_mutation::Action::IssueAction(a)) if a.kind()==v1::multica_issue_action::Kind::Cancel && a.id=="issue" && a.revision=="rev-b" && a.value=="run-5"));
        assert!(w.try_find("task-edit").is_none());
        let workspace=vm.multica_workspace.as_mut().unwrap();
        workspace.mutation_uncertain=true;
        workspace.mutation_message="Check result".into();
        workspace.mutation_result=1;
        desktop.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        assert!(w.try_find("task-edit").is_none());
        w.click("review-task-receipt",cx);
        assert!(matches!(desktop.read(cx).sent[2].it,Some(It::MulticaMutationAcknowledge(true))));
        vm.multica_workspace.as_mut().unwrap().devices[0].connected=false;
        desktop.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        assert!(w.try_find("task-list").is_none());
        vm.screen=Screen::Settings as i32;
        vm.settings_section=Some(app::SettingsTarget{section:Section::FileProtection as i32,id:1});
        vm.file_guard=Some(app::FileGuardView{visible:true,..Default::default()});
        desktop.update(cx,|d,cx|{d.apply(vm.clone(),w,cx);d.apply(vm,w,cx)});
        assert_eq!(desktop.read(cx).sent.len(),4);
        assert!(matches!(&desktop.read(cx).sent[3].it,Some(It::FileGuard(a)) if a.action()==app::file_guard_action::Action::Refresh));
    }).unwrap();
}

#[gpui_kit::test]
fn local_multica_setup_requires_confirmation_and_preserves_other_routes(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1100.), px(1040.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let desktop = view.unwrap();
    cx.update_window(window.into(),|_,w,cx|{
        let mut vm=app::ViewModel{
            screen:Screen::Settings as i32,
            settings_section:Some(app::SettingsTarget{section:Section::Integrations as i32,id:1}),
            multica:Some(v1::MulticaStatus{supported:true,container_name:"lab".into(),data_dir:"/samples/lab".into(),..Default::default()}),
            ..Default::default()
        };
        desktop.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        w.click("multica-config",cx);
        w.render_frame(cx);
        assert!(w.try_find("install-now").is_none());
        w.click("keep-running",cx);
        w.click("review-install",cx);
        w.render_frame(cx);
        assert!(desktop.read(cx).sent.is_empty());
        w.click("install-now",cx);
        assert!(matches!(&desktop.read(cx).sent[0].it,Some(It::Multica(r)) if r.action()==v1::multica_request::Action::Install && r.keep_alive && r.container_name=="lab" && r.route.is_none()));
        let s=vm.multica.as_mut().unwrap();
        s.installed=true;
        s.routes.push(v1::MulticaRouteStatus{provider:"example".into(),title:"Example".into(),
            choices:vec![v1::MulticaRouteChoice{kind:v1::multica_route::Kind::MusterGateway as i32,title:"Gateway".into(),available:true,..Default::default()}],
            gateways:vec![v1::GatewayOption{version:"version-1".into(),name:"Example".into(),..Default::default()}],
            ..Default::default()});
        desktop.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        w.click(("task-route",0usize),cx);
        w.render_frame(cx);
        w.click(("route-kind",0usize),cx);
        w.render_frame(cx);
        w.click(("task-model",0usize),cx);
        w.render_frame(cx);
        w.click("save-task-route",cx);
        assert!(matches!(&desktop.read(cx).sent[1].it,Some(It::Multica(r)) if r.action()==v1::multica_request::Action::Route && r.data_dir.is_empty() && r.route.as_ref().is_some_and(|a|a.provider=="example" && a.gateway_version=="version-1")));
        vm.screen=Screen::Multica as i32;
        vm.multica_workspace=Some(app::MulticaWorkspaceView{visible:true,selected_device:"test".into(),selected_is_local:true,
            devices:vec![app::MulticaDevice{device_id:"test".into(),connected:true,..Default::default()}],
            local_service:Some(v1::MulticaService{can_manage:true,workspaces:vec!["existing".into()],..Default::default()}),
            ..Default::default()});
        vm.multica_page=Some(v1::MulticaPage{workspaces:vec![v1::MulticaWorkspace{id:"new".into(),name:"Studio".into()}],..Default::default()});
        desktop.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        w.click("task-sharing",cx);
        w.render_frame(cx);
        w.click("offer-tasks",cx);
        w.click(("share-space",0usize),cx);
        w.render_frame(cx);
        w.click("save-sharing",cx);
        assert!(matches!(&desktop.read(cx).sent[2].it,Some(It::MulticaService(s)) if s.offered && s.workspaces==["existing","new"]));
        w.render_frame(cx);
        w.click("task-sharing",cx);
        vm.multica_workspace.as_mut().unwrap().selected_is_local=false;
        desktop.update(cx,|d,cx|d.apply(vm,w,cx));
        w.render_frame(cx);
        assert!(w.try_find("save-sharing").is_none() && w.try_find("task-sharing").is_none());
    }).unwrap();
}

#[gpui_kit::test]
fn only_the_reviewed_command_can_run_and_return_is_explicit(cx: &mut TestAppContext) {
    use app::code_action::Action;
    cx.update(crate::init);
    let mut handle = None;
    let window = cx.open_window(size(px(1080.), px(760.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        handle = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let d = handle.unwrap();
    let [sample, _, _] = Preview::samples();
    cx.update_window(window.into(), |_, w, cx| {
        let mut vm = chat(sample.view(), "workspace");
        let mut block = app::ChatBlock {
            id: "command-row".into(),
            ..Default::default()
        };
        let message = block.message.get_or_insert_with(Default::default);
        message.kind = "text".into();
        message.id = "reply".into();
        message.role = "assistant".into();
        message.text = "~~~sh\nprintf sample\n~~~\n~~~text\nexample\n~~~".into();
        block.parts = muster_terminal::commands::parts(message, true);
        let id = block.parts[0].command_id.clone();
        assert!(!id.is_empty());
        vm.chat.as_mut().unwrap().timeline = vec![block];
        let apply = |vm: &app::ViewModel, w: &mut gpui_kit::Window, cx: &mut App| {
            d.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
            w.render_frame(cx);
        };
        let sent = |i: usize, cx: &App| {
            let Some(It::ComposerAction(c)) = &d.read(cx).sent[i].it else {
                panic!()
            };
            let Some(It::CodeAction(a)) = &c.action.as_ref().unwrap().it else {
                panic!()
            };
            a.clone()
        };
        apply(&vm, w, cx);
        assert!(w.try_find("preview-command-row-1").is_none());
        assert!(w.try_find("run-only").is_none());
        w.click("preview-command-row-0", cx);
        assert_eq!(sent(0, cx).action, Action::Preview as i32);
        assert_eq!(sent(0, cx).id, id);
        assert_eq!(d.read(cx).sent.len(), 1);
        vm.chat.as_mut().unwrap().code_preview = Some(app::CodePreview {
            id: id.clone(),
            code: "printf sample\n".into(),
            language: "sh".into(),
            device_name: "Studio".into(),
            cwd: "/work/sample".into(),
        });
        apply(&vm, w, cx);
        w.click("run-only", cx);
        assert_eq!(sent(1, cx).action, Action::Run as i32);
        assert_eq!(sent(1, cx).id, id);
        assert!(!sent(1, cx).auto_return);
        w.click("run-return", cx);
        assert_eq!(d.read(cx).sent.len(), 2);
        let preview = vm.chat.as_mut().unwrap().code_preview.take();
        apply(&vm, w, cx);
        vm.chat.as_mut().unwrap().code_preview = preview;
        apply(&vm, w, cx);
        w.click("run-return", cx);
        assert!(sent(2, cx).auto_return);
        let c = vm.chat.as_mut().unwrap();
        c.code_preview = None;
        c.code_runs = vec![app::CodeRunView {
            run: Some(v1::TerminalRun {
                id: "run-1".into(),
                state: "completed".into(),
                output: "sample".into(),
                exit_known: true,
                ..Default::default()
            }),
            delivery: "unknown".into(),
            ..Default::default()
        }];
        apply(&vm, w, cx);
        w.click("show-runs", cx);
        w.click(("run-detail", 0usize), cx);
        w.render_frame(cx);
        assert!(w.try_find(("return-run", 0usize)).is_none());
        let r = &mut vm.chat.as_mut().unwrap().code_runs[0];
        r.delivery = "ready".into();
        r.can_return = true;
        apply(&vm, w, cx);
        w.click(("return-run", 0usize), cx);
        assert_eq!(sent(3, cx).action, Action::Return as i32);
        assert_eq!(sent(3, cx).id, "run-1");
        assert_eq!(d.read(cx).sent.len(), 4);
    })
    .unwrap()
}
