use super::{Alert, Desktop, Kind};
use gpui_kit::{
    AppContext, SystemNotificationResponse, TestAppContext, VisualTestContext, base, px, size,
};

#[gpui_kit::test]
fn desktop_alerts_are_private_replaceable_and_focus_only(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_app_identity("test.muster.viewer", "Viewer");
        crate::init(cx);
    });
    let mut view = None;
    let window = cx.open_window(size(px(1080.), px(760.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let view = view.unwrap();
    let mut ui = VisualTestContext::from_window(window.into(), cx);
    let alert = |ui: &mut VisualTestContext, event, enabled| {
        ui.update(|w, cx| view.update(cx, |d, cx| d.desktop_alert(event, enabled, w, cx)));
    };
    ui.update(|w, _| w.activate_window());
    ui.run_until_parked();
    assert!(ui.update(|w, _| w.is_window_active()));
    alert(&mut ui, Alert::Show(Kind::Question), true);
    ui.deactivate_window();
    alert(&mut ui, Alert::Show(Kind::Join), false);
    assert!(cx.shown_system_notifications().is_empty());

    alert(&mut ui, Alert::Show(Kind::Question), true);
    let first = cx.delivered_system_notifications().pop().unwrap();
    assert_eq!(first.title, "Muster");
    assert!(first.actions.is_empty() && uuid::Uuid::parse_str(&first.tag).is_ok());
    alert(&mut ui, Alert::Show(Kind::Question), true);
    alert(&mut ui, Alert::Show(Kind::Join), true);
    assert_eq!(cx.delivered_system_notifications().len(), 2);
    alert(&mut ui, Alert::Withdraw(Kind::Question), true);
    let current = cx.delivered_system_notifications().pop().unwrap();
    assert_eq!(cx.delivered_system_notifications().len(), 1);
    assert_ne!(current.body, first.body);
    let click = |tag, action_id| {
        cx.simulate_system_notification_response(SystemNotificationResponse { tag, action_id });
        cx.run_until_parked();
    };
    click(first.tag, None);
    click(current.tag.clone(), Some("unexpected".into()));
    assert!(!ui.update(|w, _| w.is_window_active()));
    click(current.tag.clone(), None);
    assert!(ui.update(|w, _| w.is_window_active()));
    assert!(cx.delivered_system_notifications().is_empty());
    ui.deactivate_window();
    click(current.tag, None);
    assert!(!ui.update(|w, _| w.is_window_active()));
    alert(&mut ui, Alert::Show(Kind::Join), true);
    let old = cx.delivered_system_notifications().pop().unwrap();
    ui.update(|w, cx| view.update(cx, |d, cx| d.reset_connection(w, cx)));
    click(old.tag, None);
    assert!(cx.delivered_system_notifications().is_empty());
    assert!(!ui.update(|w, _| w.is_window_active()));
    assert!(ui.update(|_, cx| view.read(cx).sent.is_empty()));
}
