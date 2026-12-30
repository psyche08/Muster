use super::{Desktop, It, Kind, Screen, Section, View, app};
use gpui_kit::{AppContext, TestAppContext, base, px, size, test::TestWindowExt};

pub(super) fn vm(view: &View) -> app::ViewModel {
    app::ViewModel {
        screen: Screen::Settings as i32,
        settings_section: Some(app::SettingsTarget {
            section: Section::FileProtection as i32,
            id: 1,
        }),
        file_guard: Some(view.clone()),
        ..Default::default()
    }
}

#[gpui_kit::test]
fn editor_survives_snapshots_and_submits_all_policy_fields(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1180.), px(930.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let root = view.unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        let mut page = View {
            visible: true,
            shows_rules: true,
            can_edit: true,
            operations: vec![app::FileGuardOperationView {
                key: "write".into(),
                label: "Write".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        root.update(cx, |d, cx| d.apply(vm(&page), w, cx));
        w.render_frame(cx);
        assert!(w.try_find("policy-export").is_none());
        w.click("policy-new", cx);
        assert!(
            matches!(&root.read(cx).sent[1].it,Some(It::FileGuard(a)) if a.action()==Kind::Edit)
        );
        page.editor = Some(app::FileGuardRuleView {
            enabled: true,
            ..Default::default()
        });
        root.update(cx, |d, cx| d.apply(vm(&page), w, cx));
        w.render_frame(cx);
        assert!(!root.read(cx).prepare_update(true, cx).ok);
        w.click("policy-name", cx);
        w.input("设计文档", cx);
        w.click("policy-path-0", cx);
        w.input("~/Documents/Design", cx);
        w.click(("policy-subtree", 0usize), cx);
        w.click("policy-audit", cx);
        w.click("policy-operations", cx);
        w.click(("policy-operation", 0usize), cx);
        w.click("policy-block", cx);
        w.click("policy-add-entry", cx);
        w.click("policy-value-0", cx);
        w.input("ABCDE12345", cx);
        w.click("policy-allow", cx);
        w.click("policy-add-entry", cx);
        w.click("policy-signing-0", cx);
        w.click("policy-team-id-0", cx);
        w.input("platform", cx);
        w.click("policy-value-0", cx);
        w.input("com.example.viewer", cx);
        w.click(("policy-tree", 0usize), cx);
        w.click("policy-others", cx);
        w.click("policy-others-block", cx);
        page.editor_field = "paths".into();
        page.editor_error = "Review the protected path".into();
        root.update(cx, |d, cx| d.apply(vm(&page), w, cx));
        w.render_frame(cx);
        assert!(w.try_find("policy-path-0").is_some());
        w.click("policy-save", cx);
        let Some(It::FileGuard(action)) = &root.read(cx).sent.last().unwrap().it else {
            panic!()
        };
        assert_eq!(action.action(), Kind::SaveRule);
        let saved = action.rule.clone().unwrap();
        assert_eq!(saved.name, "设计文档");
        assert_eq!(saved.paths[0].path, "~/Documents/Design");
        assert!(!saved.paths[0].subtree);
        assert_eq!(saved.operations, ["write"]);
        assert!(saved.enabled && saved.audit && saved.others_blocked);
        assert_eq!(saved.block[0].value, "ABCDE12345");
        assert_eq!(saved.allow[0].kind, "signing");
        assert_eq!(saved.allow[0].team, "platform");
        assert_eq!(saved.allow[0].value, "com.example.viewer");
        assert!(!saved.allow[0].tree);

        page.editor = None;
        page.rules = vec![app::FileGuardRuleView {
            id: "r1".into(),
            title: saved.name.clone(),
            ..saved
        }];
        page.dirty = true;
        page.can_export_policy = true;
        root.update(cx, |d, cx| d.apply(vm(&page), w, cx));
        w.render_frame(cx);
        w.click(("policy-remove", 0usize), cx);
        w.click("policy-review-cancel", cx);
        assert_eq!(root.read(cx).sent.len(), 3);
        w.click("policy-discard", cx);
        root.update(cx, |d, cx| {
            d.protection.picker = Some(uuid::Uuid::new_v4());
            page.rules.clear();
            page.can_export_policy = false;
            page.can_edit = false;
            d.apply(vm(&page), w, cx);
        });
        w.render_frame(cx);
        assert!(!root.read(cx).protection.pending());
        assert!(w.try_find("policy-review-ok").is_none());
        assert!(w.try_find("policy-new").is_none());
        assert!(w.try_find("policy-export").is_none());
    })
    .unwrap();
}
