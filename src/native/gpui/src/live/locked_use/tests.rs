use super::{Desktop, It, Screen, Section, app, v1};
use gpui_kit::{AppContext, TestAppContext, base, px, size, test::TestWindowExt};

fn members() -> app::ViewModel {
    app::ViewModel {
        screen: Screen::Settings as i32,
        settings_section: Some(app::SettingsTarget {
            section: Section::Members as i32,
            ..Default::default()
        }),
        self_: Some(v1::DeviceInfo {
            device_id: "local".into(),
            name: "Studio".into(),
            ..Default::default()
        }),
        network: Some(v1::NetworkStatus {
            network_id: "example".into(),
            members: vec![v1::MemberView {
                device_id: "host".into(),
                name: "Workshop".into(),
                fingerprint: "ABCD".into(),
                ..Default::default()
            }],
            ..Default::default()
        }),
        device_locked_use: vec![app::DeviceLockedUseView {
            device_id: "host".into(),
            enabled: true,
            ..Default::default()
        }],
        ..Default::default()
    }
}

#[gpui_kit::test]
fn member_change_rechecks_the_owner_target_and_authentication_setting(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1080.), px(810.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let root = view.unwrap();
    cx.update_window(window.into(), |_,w,cx| {
        let original = members();
        root.update(cx, |d,cx| d.apply(original.clone(),w,cx));
        w.render_frame(cx);
        for key in ["enter", "escape"] {
            w.click("lease-host",cx);
            assert!(root.read(cx).network.review.is_some());
            w.press(key,cx);
            assert!(root.read(cx).network.review.is_none());
        }
        for changed in 0..5 {
            w.click("lease-host",cx);
            let mut vm = original.clone();
            match changed {
                0 => vm.device_locked_use[0].enabled = false,
                1 => vm.device_locked_use[0].on = true,
                2 => vm.network.as_mut().unwrap().members[0].fingerprint = "replacement".into(),
                3 => vm.network.as_mut().unwrap().network_id = "other".into(),
                _ => vm.require_locked_use_auth = true,
            }
            root.update(cx, |d,cx| d.apply(vm,w,cx));
            w.render_frame(cx);
            assert!(root.read(cx).network.review.is_none());
            if changed == 0 {
                w.click("lease-host",cx);
                assert!(root.read(cx).network.review.is_none());
            }
            root.update(cx, |d,cx| d.apply(original.clone(),w,cx));
            w.render_frame(cx);
        }
        assert!(root.read(cx).sent.is_empty());
        for desired in [true, false] {
            let mut vm = original.clone();
            vm.device_locked_use[0].on = !desired;
            root.update(cx, |d,cx| d.apply(vm,w,cx));
            w.render_frame(cx);
            w.click("lease-host",cx);
            w.click("confirm-access-review",cx);
            assert!(matches!(&root.read(cx).sent.last().unwrap().it, Some(It::SetDeviceLockedUse(r)) if r.on == desired && r.device_id == "host"));
        }
        let mut vm = original.clone();
        vm.settings_section.as_mut().unwrap().section = Section::ThisDevice as i32;
        root.update(cx, |d,cx| d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        w.click("lease-verification",cx);
        vm.require_locked_use_auth = true;
        root.update(cx, |d,cx| d.apply(vm,w,cx));
        w.render_frame(cx);
        assert!(root.read(cx).network.review.is_none());
        w.click("lease-verification",cx);
        w.click("confirm-access-review",cx);
        assert_eq!(root.read(cx).sent.len(),3);
        assert_eq!(root.read(cx).sent.last().unwrap().it,Some(It::SetRequireLockedUseAuth(false)));
    }).unwrap();
}
