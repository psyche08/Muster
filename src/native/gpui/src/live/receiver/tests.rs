use super::{
    Audience, Desktop, It, Kind, ReceiverRow, ReceiverView, Screen, Section, Service, app,
};
use gpui_kit::{AppContext, TestAppContext, base, px, size, test::TestWindowExt};
use muster_proto::v1;

#[gpui_kit::test]
fn receiver_emits_only_projected_device_and_revision_and_clears_fields_on_cancel(
    cx: &mut TestAppContext,
) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1160.), px(1030.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let root = view.unwrap();
    cx.update_window(window.into(),|_,w,cx|{
        let row=ReceiverRow{service:Service::Network as i32,offered:Some(true),audience:Audience::Assigned as i32};
        let mut vm=app::ViewModel{
            screen:Screen::Settings as i32,
            settings_section:Some(app::SettingsTarget{section:Section::Access as i32,id:7}),
            receiver:Some(Box::new(ReceiverView{
                services:vec![row],editable:true,revision:15,..Default::default()
            })),..Default::default()
        };
        root.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        w.click("receiver-Network",cx);
        assert!(matches!(&root.read(cx).sent[0].it,Some(It::Receiver(a)) if a.kind()==Kind::Begin && a.revision==15));
        let v=vm.receiver.as_mut().unwrap();
        v.draft=Some(row);
        v.revision=16;
        v.custom_ports=true;
        v.rules=vec![v1::DeviceGrant{scope:"net:tcp/443".into(),..Default::default()}];
        v.members=vec!["first","second"].into_iter().map(|id|app::ReceiverMember{
            device_id:id.into(),name:"Workshop".into(),fingerprint:id.into()
        }).collect();
        root.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        let port=root.read(cx).network.port.clone().unwrap();
        port.update(cx,|e,cx|e.set_value("udp/53",w,cx));
        w.render_frame(cx);
        w.click("receiver-open",cx);
        w.click("receiver-pick-0-1",cx);
        let d=root.read(cx);
        assert!(matches!(&d.sent[1].it,Some(It::Receiver(a)) if a.kind()==Kind::OpenPort && a.scope=="udp/53"));
        assert!(matches!(&d.sent[2].it,Some(It::Receiver(a)) if a.kind()==Kind::Assign && a.scope=="net:tcp/443" && a.device_id=="second" && a.revision==16));
        let v=vm.receiver.as_mut().unwrap();
        v.error="Invalid".into();
        v.revision+=1;
        root.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        assert_eq!(root.read(cx).network.port.as_ref().unwrap().read(cx).value().as_ref(),"udp/53");
        let v=vm.receiver.as_mut().unwrap();
        v.reviewing=true;
        v.changed=true;
        v.rules[0].device_ids=vec!["second".into()];
        v.error.clear();
        v.revision+=1;
        root.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        assert!(w.try_find("receiver-open").is_none());
        assert!(w.try_find("receiver-pick-0-0").is_none());
        w.click("receiver-save",cx);
        assert!(matches!(&root.read(cx).sent[3].it,Some(It::Receiver(a)) if a.kind()==Kind::Save && a.revision==18));
        vm.receiver=None;
        root.update(cx,|d,cx|d.apply(vm,w,cx));
        assert!(root.read(cx).network.port.is_none() && root.read(cx).network.selector.is_none());
    }).unwrap();
}
