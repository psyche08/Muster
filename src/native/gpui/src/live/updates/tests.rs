use super::{Action, Desktop, It, Screen, Section, Update, app};
use gpui_kit::{AppContext, TestAppContext, base, px, size, test::TestWindowExt};

#[gpui_kit::test]
fn settings_actions_and_unsaved_work_follow_the_live_view(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1180.), px(850.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let root = view.unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        let vm = |updates| app::ViewModel {
            screen: Screen::Settings as i32,
            settings_section: Some(app::SettingsTarget {
                section: Section::General as i32,
                id: 1,
            }),
            desktop_update: Some(updates),
            ..Default::default()
        };
        assert!(!root.read(cx).prepare_update(true, cx).ok);
        let mut state = Update {
            status: "unpackaged".into(),
            ..Default::default()
        };
        root.update(cx, |d, cx| d.apply(vm(state.clone()), w, cx));
        w.render_frame(cx);
        assert!(w.try_find("update-check").is_none());
        assert!(w.try_find("update-auto").is_none());
        for (index, (status, button, expected)) in [
            ("idle", "update-check", Action::Check),
            ("available", "update-download", Action::Download),
            ("ready", "update-install", Action::Install),
            ("idle", "update-auto", Action::AutoOn),
            ("idle", "update-auto", Action::AutoOff),
        ]
        .into_iter()
        .enumerate()
        {
            state.supported = true;
            state.status = status.into();
            state.can_check = true;
            state.can_download = status == "available";
            state.can_install = status == "ready";
            state.automatic = expected == Action::AutoOff;
            root.update(cx, |d, cx| d.apply(vm(state.clone()), w, cx));
            w.render_frame(cx);
            w.click(button, cx);
            assert!(matches!(&root.read(cx).sent[index].it,
                Some(It::DesktopUpdateAction(a)) if a.action() == expected));
        }
        assert_eq!(root.read(cx).prepare_update(true, cx).text, "foreground");
        assert_eq!(root.read(cx).prepare_update(false, cx).text, "background");
        root.update(cx, |d, _| d.picking = true);
        let blocked = root.read(cx).prepare_update(false, cx);
        assert!(!blocked.ok);
        assert_eq!(blocked.text, "defer");
    })
    .unwrap();
}
