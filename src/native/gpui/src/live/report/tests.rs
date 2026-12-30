use super::{Desktop, It, Kind, Screen, app};
use gpui_kit::{AppContext, TestAppContext, base, px, size, test::TestWindowExt};
use muster_proto::v1;

#[gpui_kit::test]
fn reports_preserve_unsent_input_only_on_same_device_and_require_explicit_publish(
    cx: &mut TestAppContext,
) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1130.), px(970.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let root = view.unwrap();
    cx.update_window(window.into(),|_,w,cx|{
        let mut vm=app::ViewModel{screen:Screen::Settings as i32,
            report:Some(app::ReportView{
                devices:vec!["one","two"].into_iter().map(|id|app::ReportDevice{device_id:id.into(),name:"Desktop".into()}).collect(),
                device_id:"one".into(),
                sessions:vec![app::ReportSession{id:"lesson".into(),title:"Workshop".into(),..Default::default()}],
                ..Default::default()
            }),..Default::default()
        };
        root.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        w.click("report-prepare",cx);
        assert!(root.read(cx).sent.is_empty());
        w.click(("report-session",0usize),cx);
        w.render_frame(cx);
        w.click("report-prepare",cx);
        assert!(matches!(&root.read(cx).sent[0].it,Some(It::Report(a)) if a.kind()==Kind::Prepare && a.device_id=="one" && a.sessions==["lesson"] && !a.logs));
        let v=vm.report.as_mut().unwrap();
        v.files=vec![v1::ReportFile{name:"session.md".into(),excerpt:"[redacted]".into(),bytes:2048}];
        root.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        w.press("enter",cx);
        w.click("report-publish",cx);
        assert_eq!(root.read(cx).sent.len(),1);
        let title=root.read(cx).report.as_ref().unwrap().title.clone();
        title.update(cx,|input,cx|input.set_value("Workshop feedback",w,cx));
        w.render_frame(cx);
        w.click("report-publish",cx);
        assert!(matches!(&root.read(cx).sent[1].it,Some(It::Report(a)) if a.kind()==Kind::Submit && a.title=="Workshop feedback" && a.device_id.is_empty() && a.sessions.is_empty()));
        vm.report.as_mut().unwrap().error="Try again".into();
        root.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        assert_eq!(root.read(cx).report.as_ref().unwrap().title.entity_id(),title.entity_id());
        let v=vm.report.as_mut().unwrap();
        v.device_id="two".into();
        v.files.clear();
        root.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        let form=root.read(cx).report.as_ref().unwrap();
        assert!(form.selected.is_empty() && form.title.read(cx).value().is_empty() && !form.logs);
        vm.report=None;
        root.update(cx,|d,cx|d.apply(vm,w,cx));
        assert!(root.read(cx).report.is_none());
    }).unwrap();
}
