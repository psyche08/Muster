use super::{Action, Desktop, It, Profile, Screen, Workspace, app, v1};
use gpui_kit::{AppContext, TestAppContext, base, px, size, test::TestWindowExt};

#[gpui_kit::test]
fn editing_and_confirmation_follow_the_current_projection(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1180.), px(850.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let root = view.unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        let mut page = Workspace {
            devices: vec![app::RemoteDevice {
                device_id: "host".into(),
                name: "Workshop".into(),
                connected: true,
            }],
            settings: Some(Profile::ORIGINAL),
            ..Default::default()
        };
        let vm = |v: &Workspace| app::ViewModel {
            screen: Screen::Remote as i32,
            remote_workspace: Some(v.clone()),
            ..Default::default()
        };
        root.update(cx, |d, cx| d.apply(vm(&page), w, cx));
        w.render_frame(cx);
        w.click("remote-device-0", cx);
        assert!(matches!(
            &root.read(cx).sent[0].it,
            Some(It::OpenRemote(d)) if d.device_id == "host"
        ));
        page.selected_device = "host".into();
        page.can_connect = true;
        root.update(cx, |d, cx| d.apply(vm(&page), w, cx));
        w.render_frame(cx);
        w.click("remote-edit", cx);
        w.click("remote-fps-60", cx);
        w.click("remote-cancel", cx);
        assert!(root.read(cx).remote.draft.is_none());
        w.click("remote-edit", cx);
        w.click("remote-fps-30", cx);
        w.click("remote-rate-5", cx);
        w.click("remote-connect", cx);
        assert_eq!(root.read(cx).sent.len(), 1);
        root.update(cx, |d, cx| d.apply(vm(&page), w, cx));
        w.render_frame(cx);
        w.click("remote-save", cx);
        let expected = Profile {
            fps: 30,
            bitrate_kbps: 5000,
            ..Profile::ORIGINAL
        };
        assert!(matches!(
            &root.read(cx).sent[1].it,
            Some(It::SetDesktopStreamSettings(profile)) if *profile == expected
        ));
        page.settings = Some(expected);
        root.update(cx, |d, cx| d.apply(vm(&page), w, cx));
        assert!(root.read(cx).remote.draft.is_none());
        page.session_open = true;
        page.can_connect = false;
        page.takeover = Some(v1::DesktopTakeoverPrompt {
            confirmation: 41,
            controller: "Studio".into(),
        });
        root.update(cx, |d, cx| d.apply(vm(&page), w, cx));
        w.render_frame(cx);
        assert!(w.try_find("remote-edit").is_none());
        assert!(w.try_find("remote-connect").is_none());
        assert_eq!(root.read(cx).sent.len(), 2);
        w.click("remote-takeover", cx);
        assert!(matches!(
            &root.read(cx).sent[2].it,
            Some(It::DesktopSession(req)) if req.device == "host"
                && req.action == Some(Action::ConfirmTakeover(41))
        ));
        page.takeover = None;
        root.update(cx, |d, cx| d.apply(vm(&page), w, cx));
        w.render_frame(cx);
        assert!(w.try_find("remote-takeover").is_none());
        w.click("remote-end", cx);
        assert!(matches!(
            &root.read(cx).sent[3].it,
            Some(It::EndDesktopSession(id)) if id == "host"
        ));
    })
    .unwrap();
}
