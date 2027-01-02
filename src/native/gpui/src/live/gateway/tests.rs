use super::{Desktop, Draft, It, LlmConfig, LlmGateway, LlmMember, LlmRoute, Screen, Section, app};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{App, AppContext, ElementId, TestAppContext, base, px, size};

#[gpui_kit::test]
fn saves_bind_to_one_revision_and_charged_actions_need_confirmation(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1180.), px(1200.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let app = view.unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        let mut config = LlmConfig {
            revision: "first".into(),
            translation_gateway: "sample".into(),
            translation_model: "Translate".into(),
            gateways: vec![LlmGateway {
                id: "sample".into(),
                name: "Studio".into(),
                base_url: "https://models.example.org".into(),
                ..Default::default()
            }],
            routes: vec![LlmRoute {
                id: "route".into(),
                name: "Workspace".into(),
                first_content_seconds: 120,
                allow_external: true,
                members: ["Model A", "Model B"]
                    .into_iter()
                    .map(|m| LlmMember {
                        gateway: "sample".into(),
                        model: m.into(),
                        protocol: "chat".into(),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let project = |config: &LlmConfig, error: &str| app::ViewModel {
            screen: Screen::Settings as i32,
            settings_section: Some(app::SettingsTarget {
                section: Section::ProviderRoutes as i32,
                id: 1,
            }),
            gateway: Some(app::GatewayView {
                supported: true,
                config: Some(Box::new(config.clone())),
                error: error.into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        app.update(cx, |d, cx| d.apply(project(&config, ""), w, cx));
        w.render_frame(cx);
        w.click(("test-route", 0usize), cx);
        assert!(app.read(cx).sent.is_empty());
        w.click("cancel-provider", cx);
        assert!(app.read(cx).sent.is_empty());
        w.click(("provider", 0usize), cx);
        let key = |cx: &App| {
            let Draft::Provider(p) = &app.read(cx).gateway_editor.as_ref().unwrap().draft else {
                panic!()
            };
            p.key.clone()
        };
        assert!(key(cx).read(cx).context_menu_capabilities().is_masked());
        w.click(ElementId::from(("input", key(cx).entity_id())), cx);
        w.input("synthetic", cx);
        w.click("save-provider", cx);
        let Some(It::GatewaySettings(saved)) = &app.read(cx).sent[0].it else {
            panic!()
        };
        assert_eq!(saved.config.as_deref(), Some(&config));
        assert_eq!(saved.keys["sample"], "synthetic");
        app.update(cx, |d, cx| d.apply(project(&config, "try again"), w, cx));
        w.render_frame(cx);
        assert!(key(cx).read(cx).value().is_empty());
        config.revision = "second".into();
        app.update(cx, |d, cx| d.apply(project(&config, ""), w, cx));
        w.render_frame(cx);
        assert!(app.read(cx).gateway_editor.is_none());
        w.click(("route", 0usize), cx);
        w.click("order-1-0", cx);
        w.click("feature-0-0", cx);
        w.click("save-provider", cx);
        let Some(It::GatewaySettings(saved)) = &app.read(cx).sent[1].it else {
            panic!()
        };
        assert!(saved.keys.is_empty());
        config.routes[0].members.swap(0, 1);
        config.routes[0].members[0].tools = true;
        assert_eq!(saved.config.as_deref(), Some(&config));
        config.revision = "third".into();
        app.update(cx, |d, cx| d.apply(project(&config, ""), w, cx));
        w.render_frame(cx);
        w.click(("test-route", 0usize), cx);
        w.click("save-provider", cx);
        let Some(It::GatewaySettings(test)) = &app.read(cx).sent[2].it else {
            panic!()
        };
        assert!(test.keys.is_empty() && test.config.is_none() && test.test_route == "route");
    })
    .unwrap()
}
