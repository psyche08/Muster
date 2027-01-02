use super::*;
use v1::agent_organize_request::Action;

fn agent(id: &str) -> v1::AgentSession {
    v1::AgentSession {
        device_id: "host".into(),
        id: id.into(),
        title: "Same title".into(),
        ..Default::default()
    }
}
fn sent(d: &Desktop) -> &It {
    match d.sent.last().unwrap().it.as_ref().unwrap() {
        It::ComposerAction(a) => a.action.as_ref().unwrap().it.as_ref().unwrap(),
        it => it,
    }
}
#[gpui_kit::test]
fn session_actions_capture_the_offer_and_never_follow_a_recycled_row(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1100.), px(850.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let root = view.unwrap();
    cx.update_window(window.into(), |_,w,cx|{
        let mut vm=app::ViewModel{screen:Screen::Agents as i32,workspace:Screen::Agents as i32,
            agents:Some(app::AgentsView{sections:vec![app::AgentCatalogSection{expanded:true,
                rows:vec![app::AgentCatalogRow{key:"first-key".into(),session:Some(agent("first")),can_archive:true,can_end_process:true,can_organize:true,..Default::default()}],..Default::default()}],
                ..Default::default()}),..Default::default()};
        let menu=("row-actions",1usize);
        root.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        w.click(menu,cx);
        w.click("pin-session",cx);
        assert!(matches!(sent(root.read(cx)),It::AgentOrganize(a) if a.row_key=="first-key"&&a.action==Action::Pin as i32));
        w.click(menu,cx);
        w.click("archive-session",cx);
        assert_eq!(root.read(cx).sent.len(),1);
        w.click("close-session-menu",cx);
        w.click(menu,cx);
        w.click("end-process",cx);
        let row=&mut vm.agents.as_mut().unwrap().sections[0].rows[0];
        row.key="new-key".into();
        row.session=Some(agent("second"));
        row.session.as_mut().unwrap().pinned=true;
        root.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        assert!(w.try_find("confirm-process").is_none());
        w.click(menu,cx);
        w.click("pin-session",cx);
        assert!(matches!(sent(root.read(cx)),It::AgentOrganize(a) if a.row_key=="new-key"&&a.action==Action::Unpin as i32));
        w.click(menu,cx);
        w.click("archive-session",cx);
        w.click("confirm-archive",cx);
        assert!(matches!(sent(root.read(cx)),It::AgentOrganize(a) if a.row_key=="new-key"&&a.action==Action::Archive as i32));
        w.click(menu,cx);
        w.click("end-process",cx);
        w.click("confirm-process",cx);
        assert!(matches!(sent(root.read(cx)),It::AgentEndProcess(a) if a.row_key=="new-key"));
        assert_eq!(root.read(cx).sent.len(),4);
        let row=&mut vm.agents.as_mut().unwrap().sections[0].rows[0];
        row.organizing=true;
        row.can_end_process=false;
        root.update(cx,|d,cx|d.apply(vm,w,cx));
        w.render_frame(cx);
        assert!(w.try_find(menu).is_none());
    }).unwrap();
}

#[gpui_kit::test]
fn tabs_preserve_the_draft_and_follow_projected_groups_and_host(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1190.), px(850.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let root = view.unwrap();
    cx.update_window(window.into(),|_,w,cx|{
        let mut s=agent("owner");
        s.subagents=vec![agent("kid1"),agent("kid2")];
        s.subsessions=vec![agent("sub")];
        s.parent_session_id="parent".into();
        let mut vm=chat(app::ChatView{device_id:"host".into(),session:Some(s),end_process_key:"key".into(),
            subagent_groups:vec![app::SubagentGroup{title:"Ready".into(),session_ids:vec!["gone".into(),"kid2".into()],..Default::default()}],
            trace:vec![app::TraceSpan{id:"1".into(),kind:"turn".into(),title:"Request".into(),user_message:true,..Default::default()},
                app::TraceSpan{id:"2".into(),kind:"tool".into(),title:"Read".into(),detail:"Notes".into(),..Default::default()}],
            ..Default::default()},"draft1");
        root.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        let input=root.read(cx).composer.as_ref().unwrap().input.clone();
        w.click(("input",input.entity_id()),cx);
        w.input("Preserve",cx);
        w.click("chat-actions",cx);
        w.click("end-process",cx);
        w.press("enter",cx);
        assert!(root.read(cx).sent.is_empty());
        assert!(root.read(cx).session_menu.is_none());
        w.click("chat-actions",cx);
        w.click("end-process",cx);
        vm.chat.as_mut().unwrap().end_process_key.clear();
        root.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
        w.render_frame(cx);
        assert!(root.read(cx).session_menu.is_none());
        w.click("tab-trace",cx);
        w.click(("span",1usize),cx);
        w.click("tool-spans",cx);
        assert!(w.try_find(("span",1usize)).is_none());
        w.click("tab-sessions",cx);
        w.click(("open-related",0usize),cx);
        assert!(matches!(sent(root.read(cx)),It::OpenAgent(a) if a.device_id=="host"&&a.session=="sub"));
        w.click("tab-agents",cx);
        w.click(("open-related",0usize),cx);
        assert!(matches!(sent(root.read(cx)),It::OpenAgent(a) if a.device_id=="host"&&a.session=="kid2"));
        w.click("tab-chat",cx);
        w.click("chat-actions",cx);
        w.click("parent-session",cx);
        assert!(matches!(sent(root.read(cx)),It::OpenAgent(a) if a.device_id=="host"&&a.session=="parent"));
        assert_eq!(input.read(cx).value(),"Preserve");
        assert_eq!(root.read(cx).sent.len(),3);
        assert!(root.read(cx).sent.iter().all(|i| matches!(&i.it,Some(It::ComposerAction(a)) if a.draft.as_ref().unwrap().text=="Preserve")));
        w.click("session-shell",cx);
        assert_eq!(root.read(cx).sent.len(),3);
    }).unwrap();
}

#[gpui_kit::test]
fn summary_uses_the_recorded_change_not_the_current_path(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1080.), px(810.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let root = view.unwrap();
    cx.update_window(window.into(),|_,w,cx|{
        let block=app::ChatBlock{id:"row".into(),kind:"summary".into(),message:Some(v1::AgentMessage{
            id:"event".into(),kind:"turn_summary".into(),usage:Some(v1::TurnUsage{
                changes:vec![v1::TurnFileChange{path:"old.md".into(),open_path:"current.md".into(),..Default::default()}],..Default::default()
            }),..Default::default()}),..Default::default()};
        let vm=chat(app::ChatView{device_id:"host".into(),session:Some(agent("owner")),timeline:vec![block],..Default::default()},"draft");
        root.update(cx,|d,cx|d.apply(vm,w,cx));
        w.render_frame(cx);
        w.click("expand-row",cx);
        w.click("open-change-row-0",cx);
        assert!(matches!(sent(root.read(cx)),It::OpenChange(a) if a.summary_id=="event"&&a.path=="old.md"));
    }).unwrap();
}
