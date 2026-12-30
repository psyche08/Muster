use super::*;
use app::terminal_mouse_action::{Button, Kind};
use gpui_kit::{Modifiers, ScrollDelta, point};

#[gpui_kit::test]
fn terminal_mouse_keeps_shift_and_override_local(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1040.), px(690.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let root = view.unwrap();
    let vm = |token, sending| app::ViewModel {
        screen: Screen::Terminal as i32,
        workspace: Screen::Terminals as i32,
        terminals: Some(Default::default()),
        terminal: Some(app::TerminalView {
            session: "demo".into(),
            device_id: "host".into(),
            cols: 80,
            rows: 24,
            history_token: 7,
            mouse: Some(app::TerminalMouseView {
                token,
                sending,
                drag: true,
                wheel: true,
                motion: false,
            }),
            ..Default::default()
        }),
        ..Default::default()
    };
    cx.update_window(window.into(), |_, w, cx| {
        root.update(cx, |d, cx| d.apply(vm(12, true), w, cx));
        w.render_frame(cx);
        let origin = w.find("terminal-output").bounds().origin;
        let start = origin + point(px(3.), px(5.));
        let end = origin + point(px(38.), px(5.));
        w.click_with_modifiers(
            "terminal-output",
            Modifiers {
                shift: true,
                ..Default::default()
            },
            cx,
        );
        assert!(root.read(cx).sent.is_empty());
        w.drag(start, end, cx);
        let reports: Vec<_> = root
            .read(cx)
            .sent
            .iter()
            .map(|x| match &x.it {
                Some(It::TerminalMouse(a)) if a.token == 12 && a.button() == Button::Left => *a,
                _ => panic!("expected left mouse"),
            })
            .collect();
        let first = reports.first().unwrap();
        let last = reports.last().unwrap();
        assert_eq!((first.kind(), first.column, first.row), (Kind::Press, 0, 0));
        assert_eq!(last.kind(), Kind::Release);
        assert!(last.column > first.column && last.row == 0);
        assert!(reports.iter().any(|a| a.kind() == Kind::Move));
        let latest = |cx: &App| match &root.read(cx).sent.last().unwrap().it {
            Some(It::TerminalMouse(a)) => *a,
            _ => panic!("expected mouse intent"),
        };
        w.right_click("terminal-output", cx);
        assert_eq!(
            (latest(cx).kind(), latest(cx).button()),
            (Kind::Release, Button::Right)
        );
        let count = root.read(cx).sent.len();
        let scroll = ScrollDelta::Lines(point(0., -0.6));
        w.scroll("terminal-output", scroll, cx);
        assert_eq!(root.read(cx).sent.len(), count);
        w.scroll("terminal-output", scroll, cx);
        assert_eq!((latest(cx).kind(), latest(cx).steps), (Kind::WheelDown, 1));
        w.click("terminal-mouse", cx);
        assert_eq!(
            (latest(cx).kind(), latest(cx).token),
            (Kind::SelectLocally, 12)
        );
        root.update(cx, |d, cx| d.apply(vm(13, false), w, cx));
        w.render_frame(cx);
        let count = root.read(cx).sent.len();
        w.drag(start, end, cx);
        w.scroll("terminal-output", ScrollDelta::Lines(point(0., 2.)), cx);
        assert_eq!(root.read(cx).sent.len(), count);
        w.click("terminal-mouse", cx);
        assert_eq!(
            (latest(cx).kind(), latest(cx).token),
            (Kind::SendToProgram, 13)
        );
    })
    .unwrap();
}
