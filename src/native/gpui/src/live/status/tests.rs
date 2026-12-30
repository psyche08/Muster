use super::{Desktop, It, Panel, app, switch};
use gpui_kit::{
    AnyWindowHandle, AppContext, Entity, TestAppContext, base, px, size, test::TestWindowExt,
};

fn projection() -> app::ViewModel {
    let action = app::PanelAction {
        label: "Allow".into(),
        id: "opaque".into(),
        role: app::ActionRole::Primary as i32,
        enabled: true,
        confirm: Some(app::Confirm {
            title: "Share?".into(),
            message: "Review invitation".into(),
            confirm_label: "Continue".into(),
            cancel_label: "Cancel".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    app::ViewModel {
        menu_bar: Some(app::MenuBarView {
            supported: true,
            panel_open: true,
            attention: vec![app::MenuAttentionRow {
                kind: app::AttentionKind::AttentionDeskInvite as i32,
                key: "first".into(),
                title: "Workshop".into(),
                actions: vec![action.clone()],
                ..Default::default()
            }],
            sessions: vec![app::MenuSessionRow {
                key: "session-on-host".into(),
                title: "Workshop".into(),
                ..Default::default()
            }],
            ..Default::default()
        }),
        desk: Some(Box::new(app::DeskView {
            supported: true,
            switch_label: "Sharing".into(),
            switch_editable: true,
            switch_action: Some(action),
            ..Default::default()
        })),
        ..Default::default()
    }
}

fn open(cx: &mut TestAppContext) -> (Entity<Desktop>, AnyWindowHandle, AnyWindowHandle) {
    cx.update(crate::init);
    let mut view = None;
    let main = cx.open_window(size(px(1080.), px(760.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        d.update(cx, |d, cx| d.apply(projection(), w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let owner = view.unwrap();
    let panel = cx.open_window(size(px(360.), px(604.)), |w, cx| {
        let p = cx.new(|cx| Panel::new(owner.clone(), main.into(), w, cx));
        base::Root::new(p, w, cx)
    });
    owner.update(cx, |d, _| d.status.popup = Some(panel.into()));
    (owner, panel.into(), main.into())
}

#[gpui_kit::test]
fn invitation_needs_current_owner_and_explicit_confirmation(cx: &mut TestAppContext) {
    let (owner, panel, _) = open(cx);
    cx.update_window(panel, |_, w, cx| {
        w.render_frame(cx);
        w.click(("first", 0usize), cx);
        w.render_frame(cx);
        assert!(w.try_find("panel-confirm").is_some());
        w.press("enter", cx);
        assert!(w.try_find("panel-confirm").is_none());
        w.click(("first", 0usize), cx);
        owner.update(cx, |d, cx| {
            let mut vm = projection();
            vm.menu_bar.as_mut().unwrap().attention[0].key = "replacement".into();
            d.apply(vm, w, cx);
            cx.notify();
        });
    })
    .unwrap();
    cx.update_window(panel, |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("panel-confirm").is_none());
        assert!(owner.read(cx).sent.is_empty());
        w.click(("replacement", 0usize), cx);
        w.render_frame(cx);
        w.click("panel-confirm", cx);
        let sent = &owner.read(cx).sent;
        assert_eq!(sent.len(), 1);
        assert!(matches!(
            &sent[0].it,Some(It::MenuAction(a))
                if a.row_key=="replacement" && a.action_id=="opaque"
        ));
    })
    .unwrap();
}

#[gpui_kit::test]
fn panel_opens_a_feed_session_by_key_and_retires_the_popup(cx: &mut TestAppContext) {
    let (owner, panel, _) = open(cx);
    cx.update_window(panel, |_, w, cx| {
        w.render_frame(cx);
        w.click("panel-share", cx);
        assert!(matches!(
            &owner.read(cx).sent[0].it, Some(It::Desk(a))
                if matches!(a.op, Some(app::desk_intent::Op::SetEnabled(true)))
        ));
        w.click(("panel-session", 0usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        let d = owner.read(cx);
        assert!(matches!(
            &d.sent[1].it, Some(It::MenuAction(a))
                if a.row_key=="session-on-host" && a.action_id=="open"
        ));
        assert!(d.status.popup.is_none());
        assert!(matches!(
            &d.sent[2].it,Some(It::MenuPanel(m)) if !m.open
        ));
    });
}

#[gpui_kit::test]
fn right_click_rejects_confirmation_and_missing_invitation_text_cannot_grant(
    cx: &mut TestAppContext,
) {
    let (owner, panel, _) = open(cx);
    cx.update_window(panel, |_, w, cx| {
        let mut vm = projection();
        assert!(switch(&vm).is_none());
        vm.menu_bar.as_mut().unwrap().attention[0].actions[0].confirm = None;
        let button = vm.desk.as_mut().unwrap().switch_action.as_mut().unwrap();
        button.confirm = None;
        assert!(switch(&vm).is_some());
        owner.update(cx, |d, cx| d.apply(vm, w, cx));
        w.render_frame(cx);
        w.click(("first", 0usize), cx);
        assert!(owner.read(cx).sent.is_empty());
    })
    .unwrap();
}

#[gpui_kit::test]
fn panel_teardown_keeps_service_delivery_in_the_main_window(cx: &mut TestAppContext) {
    let (owner, panel, main) = open(cx);
    let mut context = cx.update_window(main, |_, w, cx| w.to_async(cx)).unwrap();
    cx.update_window(panel, |_, w, cx| w.render_frame(cx))
        .unwrap();
    let deliver = |cx: &mut gpui_kit::AsyncWindowContext| {
        assert!(Desktop::in_main(&owner.downgrade(), cx, |d, w, cx| {
            assert_eq!(w.window_handle(), main);
            d.apply(projection(), w, cx);
            cx.notify();
        }));
    };
    deliver(&mut context);
    cx.update_window(panel, |_, w, cx| {
        w.render_frame(cx);
        w.click("panel-settings", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update(|cx| assert!(owner.read(cx).status.popup.is_none()));
    deliver(&mut context);
}
