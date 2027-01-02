use super::{Desktop, It, Screen, app};
use gpui_kit::{AppContext, TestAppContext, base, px, size, test::TestWindowExt};
use muster_proto::v1;

#[gpui_kit::test]
fn extension_setup_and_requests_require_fresh_explicit_confirmation(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1120.), px(960.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let root = view.unwrap();
    cx.update_window(window.into(),|_,w,cx|{
        let mut vm=app::ViewModel{
            screen:Screen::Browser as i32,
            network:Some(v1::NetworkStatus{members:vec![v1::MemberView{device_id:"studio".into(),fingerprint:"ABCD".into(),..Default::default()}],..Default::default()}),
            browser:Some(app::BrowserView{device:"studio".into(),local:true,..Default::default()}),
            ..Default::default()
        };
        root.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        w.click("browser-setup",cx);
        w.render_frame(cx);
        w.press("enter",cx);
        assert!(root.read(cx).sent.is_empty());
        vm.network.as_mut().unwrap().members[0].fingerprint="1234".into();
        root.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        assert!(w.try_find("browser-confirm").is_none());
        w.click("browser-ping",cx);
        w.render_frame(cx);
        w.click("browser-review",cx);
        w.render_frame(cx);
        assert!(root.read(cx).sent.is_empty());
        w.click("browser-confirm",cx);
        assert!(matches!(&root.read(cx).sent[0].it,Some(It::BrowserRun(r)) if r.json==r#"{"op":"ping"}"#));
        vm.browser.as_mut().unwrap().local=false;
        root.update(cx,|d,cx|d.apply(vm,w,cx));
        w.render_frame(cx);
        assert!(w.try_find("browser-setup").is_none() && w.try_find("browser-reveal").is_none());
        w.click("browser-check",cx);
        assert!(matches!(&root.read(cx).sent[1].it,Some(It::BrowserSetup(s)) if !s.install));
    }).unwrap();
}
