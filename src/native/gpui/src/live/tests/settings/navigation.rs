use super::*;
use gpui_kit::{Focusable, ScrollDelta, point};

#[gpui_kit::test]
fn settings_shortcuts_choose_a_specific_translation_card_without_editing(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(840.), px(460.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let root = view.unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        root.update(cx, |d, cx| d.apply(settings(Section::General), w, cx));
        w.render_frame(cx);
        w.press("secondary-f", cx);
        let search = root.read(cx).settings_search.clone();
        assert!(search.read(cx).focus_handle(cx).is_focused(w));
        w.input("TTS", cx);
        root.update(cx, |d, cx| d.apply(settings(Section::General), w, cx));
        w.render_frame(cx);
        assert!(search.read(cx).focus_handle(cx).is_focused(w));
        assert_eq!(search.read(cx).value(), "TTS");
        w.press("escape", cx);
        assert!(search.read(cx).value().is_empty());
        assert!(root.read(cx).sent.is_empty());
        w.input("翻译", cx);
        w.render_frame(cx);
        for id in ["Engine", "Directions", "TranslationModel"] {
            assert!(
                w.try_find(format!("settings-LlmApi-{id}")).is_some(),
                "{id}"
            );
        }
        w.press("down", cx);
        w.press("down", cx);
        w.press("up", cx);
        w.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, w, cx| {
        let mut vm = settings(Section::LlmApi);
        vm.translation_preferences = Some(Default::default());
        root.update(cx, |d, cx| d.apply(vm, w, cx));
        w.render_frame(cx);
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        assert!(w.find("translation-only").visible());
        let d = root.read(cx);
        assert!(d.translation_settings);
        assert_eq!(d.sent.len(), 1);
        assert!(matches!(d.sent[0].it, Some(It::OpenSettings(s)) if s.section()==Section::LlmApi));
    })
    .unwrap();
}

#[gpui_kit::test]
fn settings_jump_waits_for_target_and_content_then_respects_manual_scroll(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(850.), px(380.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let root = view.unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        let mut vm = settings(Section::LlmApi);
        vm.gateway = Some(app::GatewayView {
            supported: true,
            ..Default::default()
        });
        vm.translation_preferences = Some(Default::default());
        root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        w.click(("input", root.read(cx).settings_search.entity_id()), cx);
        w.input("TTS", cx);
        w.click("settings-LlmApi-ReadAloud", cx);
        root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        assert!(w.try_find(("edit-model", 3usize)).is_none());
        vm.settings_section.as_mut().unwrap().id += 1;
        root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        w.simulate_next_frame(cx);
        vm.gateway.as_mut().unwrap().config = Some(Default::default());
        root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        let read_aloud = ("edit-model", 3usize);
        let before = w.find(read_aloud).bounds().origin.y;
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        let after = w.find(read_aloud).bounds().origin.y;
        assert!(
            after < before && w.find(read_aloud).visible(),
            "{before:?} -> {after:?}"
        );
        w.scroll(read_aloud, ScrollDelta::Lines(point(0., 12.)), cx);
        w.render_frame(cx);
        let scrolled = w.find(read_aloud).bounds().origin.y;
        assert!(scrolled > after);
        root.update(cx, |d, cx| d.apply(vm, w, cx));
        w.render_frame(cx);
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        assert_eq!(w.find(read_aloud).bounds().origin.y, scrolled);
        assert_eq!(root.read(cx).sent.len(), 1);
    })
    .unwrap();
}
