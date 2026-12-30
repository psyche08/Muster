use super::{Desktop, Fault, It, Screen, Section, app};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{App, AppContext, ElementId, TestAppContext, base, px, size};
use muster_app_core::preview::{Page, Preview};
use muster_proto::v1;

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
        assert!(w.find("settings-LlmApi").visible());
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
        let mut expected = vm.gateway.unwrap().config.unwrap();
        expected.translation_gateway = "lan".into();
        assert!(edit.keys.is_empty());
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
