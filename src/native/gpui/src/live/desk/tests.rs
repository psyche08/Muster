//! Synthetic local desk projections only.

use super::{Desktop, It, Op, Screen, Section, app};
use gpui_kit::{AppContext, TestAppContext, base, point, px, size, test::TestWindowExt};
use muster_proto::v1;

fn button(id: &str) -> app::PanelAction {
    app::PanelAction {
        id: id.into(),
        label: id.into(),
        enabled: true,
        ..Default::default()
    }
}
fn confirm(id: &str) -> app::PanelAction {
    app::PanelAction {
        confirm: Some(app::Confirm {
            title: "Allow sharing?".into(),
            confirm_label: "Allow".into(),
            cancel_label: "Cancel".into(),
            ..Default::default()
        }),
        ..button(id)
    }
}
fn member(device: &str) -> app::DeskMemberRow {
    app::DeskMemberRow {
        key: format!("row-{device}"),
        device_id: device.into(),
        name: "Studio".into(),
        share_label: "Share with Studio".into(),
        share_action: Some(confirm("allow")),
        actions: vec![confirm("remove")],
        ..Default::default()
    }
}
fn settings(desk: app::DeskView) -> app::ViewModel {
    app::ViewModel {
        screen: Screen::Settings as i32,
        settings_section: Some(app::SettingsTarget {
            section: Section::SharedMacs as i32,
            id: 1,
        }),
        desk: Some(Box::new(app::DeskView {
            supported: true,
            key: "root".into(),
            ..desk
        })),
        ..Default::default()
    }
}

#[gpui_kit::test]
fn sharing_review_follows_the_offer_across_reorder_but_expires_on_replacement(
    cx: &mut TestAppContext,
) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1120.), px(910.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let root = view.unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        let mut vm = settings(app::DeskView {
            members: vec![member("first"), member("second")],
            candidates: vec![app::DeskCandidateRow {
                key: "invite".into(),
                device_id: "third".into(),
                name: "Studio".into(),
                add: Some(confirm("add")),
                ..Default::default()
            }],
            ..Default::default()
        });
        root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        w.click(("desk-share", 0usize), cx);
        assert!(root.read(cx).sent.is_empty());
        vm.desk.as_mut().unwrap().members.swap(0, 1);
        root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        w.click("desk-confirm", cx);
        assert!(matches!(&root.read(cx).sent[0].it,Some(It::MenuAction(a))
            if a.action_id=="allow" && a.row_key=="row-first" && !a.dont_ask));
        w.click(("desk-share", 0usize), cx);
        vm.desk.as_mut().unwrap().members[0].device_id = "new".into();
        root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        assert!(w.try_find("desk-confirm").is_none());
        w.click(("desk-add", 0usize), cx);
        w.press("enter", cx);
        assert!(root.read(cx).desk.review.is_none());
        w.click(("desk-add", 0usize), cx);
        vm.desk.as_mut().unwrap().candidates.clear();
        root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        assert!(w.try_find("desk-confirm").is_none());
        w.click("desk-member-1-0", cx);
        vm.desk.as_mut().unwrap().members[1].actions[0].enabled = false;
        root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        assert!(root.read(cx).desk.review.is_none());
        let m = &mut vm.desk.as_mut().unwrap().members;
        m[0].share = true;
        m[0].share_action = Some(button("disable"));
        m[1].share_action = Some(button("malformed"));
        root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        w.click(("desk-share", 1usize), cx);
        assert_eq!(root.read(cx).sent.len(), 1);
        w.click(("desk-share", 0usize), cx);
        assert!(
            matches!(&root.read(cx).sent[1].it,Some(It::MenuAction(a)) if a.action_id=="disable")
        );
        assert!(root.read(cx).desk.review.is_none());
    })
    .unwrap()
}

#[gpui_kit::test]
fn sharing_controls_are_projection_driven_and_write_one_value_at_a_time(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1120.), px(910.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let root = view.unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        let choice = |value: &str| app::DeskChoice {
            value: value.into(),
            label: "Same label".into(),
            ..Default::default()
        };
        let mut vm = settings(app::DeskView {
            loading: true,
            switch_label: "Share".into(),
            switch_editable: true,
            lock_sources: vec![choice(""), choice("exact-device")],
            interface: "auto".into(),
            interface_options: vec![choice("auto"), choice("exact-lane")],
            permissions: vec![app::PermissionRow {
                key: "permission".into(),
                fixes: vec![button("fix")],
                ..Default::default()
            }],
            ..Default::default()
        });
        root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        assert!(w.try_find("desk-enabled").is_none());
        vm.desk.as_mut().unwrap().loading = false;
        root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        w.click(("desk-interface", 0usize), cx);
        w.click(("desk-lock", 0usize), cx);
        assert!(root.read(cx).sent.is_empty());
        w.click("desk-enabled", cx);
        w.click("desk-relay", cx);
        w.click(("desk-interface", 1usize), cx);
        w.click(("desk-lock", 1usize), cx);
        w.click("desk-permission-0-0", cx);
        let d = root.read(cx);
        assert_eq!(d.vm.as_ref(), &vm);
        for (i, op) in [
            Op::SetEnabled(true),
            Op::SetAllowRelay(true),
            Op::SetInterface("exact-lane".into()),
            Op::SetLockSource("exact-device".into()),
        ]
        .into_iter()
        .enumerate()
        {
            assert!(matches!(
                &d.sent[i].it,
                Some(It::Desk(v))
                    if v.op.as_ref() == Some(&op)
            ));
        }
        assert!(matches!(
            &d.sent[4].it,
            Some(It::MenuAction(a))
                if a.row_key == "permission" &&  a.action_id == "fix"
        ));
        vm.desk = None;
        root.update(cx, |d, cx| d.apply(vm, w, cx));
        w.render_frame(cx);
        assert!(w.try_find("settings-SharedMacs").is_none());
    })
    .unwrap()
}

fn draft() -> app::DeskDraftView {
    let rect = |x, width| v1::DeskRect {
        x,
        y: -100.,
        width,
        height: 800.,
    };
    let tile = |key: &str, x| app::DeskTileView {
        key: key.into(),
        device_id: key.into(),
        uuid: key.into(),
        title: key.into(),
        rect: Some(rect(x, 1200.)),
        places: vec![app::DeskPlaceOption {
            of: "base".into(),
            label: "Next to".into(),
            enabled: true,
            ..Default::default()
        }],
        ..Default::default()
    };
    app::DeskDraftView {
        key: "layout".into(),
        extent: Some(rect(-1200., 2400.)),
        tiles: vec![tile("base", -1200.), tile("other", 0.)],
        selected: "other".into(),
        selected_x: 0.,
        selected_y: -100.,
        apply: Some(button("apply")),
        cancel: Some(button("close")),
        ..Default::default()
    }
}
#[gpui_kit::test]
fn draft_drag_uses_the_original_transform_and_opaque_keys(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1130.), px(960.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let root = view.unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        let vm = settings(app::DeskView {
            draft: Some(draft()),
            ..Default::default()
        });
        root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        let b = w.find("desk-map").bounds();
        let start = b.origin + point(b.size.width * 0.5 + px(80.), b.size.height * 0.5);
        w.drag(start, start + point(px(21.), px(42.)), cx);
        let d = root.read(cx);
        assert!(matches!(
            &d.sent[0].it,
            Some(It::Desk(v))
                if matches!(&v.op, Some(Op::SelectTile(key)) if key == "other")
        ));
        let moves = d
            .sent
            .iter()
            .filter_map(|i| match &i.it {
                Some(It::Desk(app::DeskIntent {
                    op: Some(Op::DragTile(m)),
                })) => Some(m),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(moves.len() > 1);
        let last = moves.last().unwrap();
        assert_eq!(last.key, "other");
        assert!(last.end && last.canvas_scale > 0.);
        assert!((last.x * last.canvas_scale - 21.).abs() < 0.001);
        assert!(((last.y + 100.) * last.canvas_scale - 42.).abs() < 0.001);
        assert!(
            moves[..moves.len() - 1]
                .iter()
                .all(|m| !m.end && m.canvas_scale == last.canvas_scale)
        );
        assert_eq!(d.vm.as_ref(), &vm);
        w.press("shift-left", cx);
        assert!(
            matches!(&root.read(cx).sent.last().unwrap().it,Some(It::Desk(v))
            if matches!(&v.op,Some(Op::MoveTile(p)) if p.key=="other" && p.x== -10. && p.y== -100.))
        );
        w.press("escape", cx);
        assert!(
            matches!(&root.read(cx).sent.last().unwrap().it,Some(It::MenuAction(a))
            if a.row_key=="layout"&&a.action_id=="close")
        );
    })
    .unwrap();
}
#[gpui_kit::test]
fn interrupted_drag_does_not_resume_on_a_late_mouse_up(cx: &mut TestAppContext) {
    use gpui_kit::*;
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1130.), px(960.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let root = view.unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        let vm = settings(app::DeskView {
            draft: Some(draft()),
            ..Default::default()
        });
        root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        let b = w.find("desk-map").bounds();
        let position = b.origin + point(b.size.width * 0.5 + px(80.), b.size.height * 0.5);
        w.dispatch_event(
            MouseDownEvent {
                position,
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
        w.dispatch_event(
            MouseMoveEvent {
                position: position + point(px(10.), px(10.)),
                pressed_button: Some(MouseButton::Left),
                modifiers: Default::default(),
            }
            .to_platform_input(),
            cx,
        );
        root.update(cx, |d, cx| {
            assert!(d.desk.map.dragging());
            d.apply(vm, w, cx);
            assert!(d.desk.coords.is_none());
            d.interrupt_desk_drag(w, cx);
            assert!(d.desk.coords.is_some());
            assert!(!d.desk.map.dragging());
        });
        let count = root.read(cx).sent.len();
        w.dispatch_event(
            MouseUpEvent {
                position: b.origin,
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
        assert_eq!(root.read(cx).sent.len(), count);
    })
    .unwrap();
}

#[gpui_kit::test]
fn placement_and_apply_follow_core_conflict_actions(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1140.), px(970.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let root = view.unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        let mut vm = settings(app::DeskView {
            draft: Some(draft()),
            ..Default::default()
        });
        root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        w.click(("desk-place", 0usize), cx);
        assert!(matches!(
            &root.read(cx).sent[0].it,
            Some(It::Desk(v)) if matches!(
                &v.op, Some(Op::Place(p)) if p.device_id == "other" && p.of == "base"
            )
        ));
        let x = root.read(cx).desk.coords.as_ref().unwrap().x.clone();
        x.update(cx, |input, cx| input.set_value("NaN", w, cx));
        w.render_frame(cx);
        w.click("desk-move", cx);
        assert_eq!(root.read(cx).sent.len(), 1);
        x.update(cx, |input, cx| input.set_value("-12.5", w, cx));
        w.render_frame(cx);
        w.click("desk-move", cx);
        assert!(matches!(
            &root.read(cx).sent[1].it,
            Some(It::Desk(v)) if matches!(
                &v.op, Some(Op::MoveTile(p))
                    if p.key == "other" && p.x == -12.5 && p.y == -100.
            )
        ));
        let d = vm.desk.as_mut().unwrap().draft.as_mut().unwrap();
        d.selected_x = -12.5;
        d.modified = true;
        d.tiles[1].places[0].enabled = false;
        d.conflict = "Changed on another Mac".into();
        d.apply.as_mut().unwrap().enabled = false;
        d.load_theirs = Some(button("theirs"));
        d.apply_mine = Some(button("mine"));
        root.update(cx, |d, cx| d.apply(vm, w, cx));
        w.render_frame(cx);
        w.click("desk-apply", cx);
        w.click(("desk-place", 0usize), cx);
        assert_eq!(root.read(cx).sent.len(), 2);
        w.click("desk-load", cx);
        assert!(matches!(
            &root.read(cx).sent[2].it,
            Some(It::MenuAction(a))
                if a.action_id == "theirs"
        ));
        w.click("desk-mine", cx);
        assert!(matches!(
            &root.read(cx).sent[3].it,
            Some(It::MenuAction(a))
                if a.action_id == "mine"
        ));
    })
    .unwrap();
}
