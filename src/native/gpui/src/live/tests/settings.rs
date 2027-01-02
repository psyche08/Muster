use super::*;
mod translation_settings;
mod work;

mod navigation;
fn settings(section: Section) -> app::ViewModel {
    app::ViewModel {
        screen: Screen::Settings as i32,
        settings_section: Some(app::SettingsTarget {
            section: section as i32,
            ..Default::default()
        }),
        ..Default::default()
    }
}

#[gpui_kit::test]
fn settings_search_opens_the_visible_result_and_never_dispatches_an_empty_match(
    cx: &mut TestAppContext,
) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(820.), px(480.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let root = view.unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        root.update(cx, |d, cx| d.apply(settings(Section::General), w, cx));
        w.render_frame(cx);
        w.click(
            ElementId::from(("input", root.read(cx).settings_search.entity_id())),
            cx,
        );
        w.input("DDC", cx);
        w.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, w, cx| {
        w.render_frame(cx);
        assert!(root.read(cx).sent.is_empty());
        assert!(w.try_find("settings-Displays").is_none());
        w.click("clear-settings-search", cx);
        w.input("ASR  翻译", cx);
        w.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, w, cx| {
        w.render_frame(cx);
        let d = root.read(cx);
        assert_eq!(d.sent.len(), 1);
        assert!(matches!(&d.sent[0].it,Some(It::OpenSettings(s)) if s.section()==Section::LlmApi));
        assert!(d.settings_search.read(cx).value().is_empty());
        assert!(w.find("settings-General").visible());
    })
    .unwrap();
}

#[cfg(target_os = "macos")]
#[gpui_kit::test]
fn orca_history_is_local_reviewed_and_separate_from_access_drafts(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(980.), px(650.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let root = view.unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        let mut vm = settings(Section::Access);
        vm.application_access = Some(app::ApplicationAccessView {
            orca_bundle_id: "org.example.synthetic-orca".into(),
            changed: true,
            ..Default::default()
        });
        let id = "settings-orca-separate-history";
        root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        assert!(w.try_find(id).is_none());
        root.update(cx, |d, cx| {
            d.network.orca_installed = true;
            cx.notify();
        });
        w.render_frame(cx);
        for key in ["enter", "escape"] {
            w.click(id, cx);
            assert!(root.read(cx).network.review.is_some());
            w.press(key, cx);
            assert!(root.read(cx).network.review.is_none());
        }
        w.click(id, cx);
        vm.application_access
            .as_mut()
            .unwrap()
            .orca_separate_history = true;
        root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        assert!(root.read(cx).network.review.is_none());
        assert!(root.read(cx).sent.is_empty());
        for (i, target) in [false, true].into_iter().enumerate() {
            w.click(id, cx);
            w.click("confirm-access-review", cx);
            let d = root.read(cx);
            assert_eq!(d.sent.len(), i + 1);
            assert_eq!(d.sent[i].it, Some(It::SetOrcaSeparateHistory(target)));
            assert_eq!(d.vm.application_access, vm.application_access);
            vm.application_access
                .as_mut()
                .unwrap()
                .orca_separate_history = target;
            root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
            w.render_frame(cx);
        }
        vm.screen = Screen::Device as i32;
        root.update(cx, |d, cx| d.apply(vm, w, cx));
        w.render_frame(cx);
        assert!(w.try_find(id).is_none());
    })
    .unwrap();
}
