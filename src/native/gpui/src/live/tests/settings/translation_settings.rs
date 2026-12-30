use super::*;
use app::{translation_preference_change::Setting, translation_preferences::ExcludedLanguage};

#[gpui_kit::test]
fn direct_search_and_rapid_changes_only_edit_the_selected_fields(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1050.), px(790.)), |w, cx| {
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
        w.input("草稿 译文", cx);
        w.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(),|_,w,cx|{
        assert!(matches!(&root.read(cx).sent[0].it,Some(It::OpenSettings(s)) if s.section()==Section::LlmApi));
        let mut vm=settings(Section::LlmApi);
        vm.translation_preferences=Some(Default::default());
        root.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        let mut expected=Vec::new();
        #[cfg(target_os="macos")]
        if crate::live::device_translation::available(){
            w.click("translation-device",cx);
            expected.push(Setting::OnDevice(true));
        }
        #[cfg(not(target_os="macos"))]
        assert!(w.try_find("translation-device").is_none());
        w.click("translation-only",cx);
        w.click("draft-zh",cx);
        w.click("reply-en",cx);
        w.click(("exclude-language",3usize),cx);
        expected.extend([Setting::TranslationOnly(true),Setting::DraftToChinese(true),Setting::ReplyToEnglish(true),
            Setting::ExcludedLanguage(ExcludedLanguage::Japanese as i32)]);
        vm.translation_preferences.as_mut().unwrap().on_device=true;
        root.update(cx,|d,cx|d.apply(vm,w,cx));
        w.render_frame(cx);
        w.click("translation-gateway",cx);
        expected.push(Setting::OnDevice(false));
        let sent=&root.read(cx).sent[1..];
        assert_eq!(sent.len(),expected.len());
        for (intent,setting) in sent.iter().zip(expected){
            assert!(matches!(&intent.it,Some(It::TranslationPreferenceChange(edit)) if edit.setting.as_ref()==Some(&setting)));
        }
        w.click("models-tab",cx);
        w.render_frame(cx);
        assert!(w.try_find("translation-only").is_none());
        w.click("translation-tab",cx);
        w.render_frame(cx);
        assert!(w.find("translation-only").visible());
        root.update(cx,|d,cx|d.apply(settings(Section::General),w,cx));
        assert!(!root.read(cx).translation_settings);
    }).unwrap()
}
