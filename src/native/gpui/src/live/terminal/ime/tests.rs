use super::{Desktop, Handler, It, Screen, app, token};
use gpui_kit::{
    App, AppContext, ClipboardItem, ElementId, Entity, InputHandler, TestAppContext, Window, base,
    point, px, size, test::TestWindowExt,
};
use muster_proto::v1;

fn setup(
    cx: &mut TestAppContext,
    run: impl FnOnce(Entity<Desktop>, app::ViewModel, &mut Window, &mut App),
) {
    cx.update(crate::init);
    let mut root = None;
    let window = cx.open_window(size(px(1080.), px(760.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        root = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    cx.update_window(window.into(), |_, w, _| w.activate_window())
        .unwrap();
    cx.run_until_parked();
    let root = root.unwrap();
    let vm = cx
        .update_window(window.into(), |_, w, cx| {
            let vm = app::ViewModel {
                screen: Screen::Terminal as i32,
                workspace: Screen::Terminals as i32,
                terminal: Some(app::TerminalView {
                    device_id: "example".into(),
                    session: "pty".into(),
                    history_token: 9,
                    can_paste: true,
                    cursor_x: 3,
                    cursor_y: 1,
                    cols: 80,
                    rows: 24,
                    cursor_hidden: true,
                    lines: vec![v1::TerminalLine {
                        index: 1,
                        text: "中e\u{301}private".into(),
                        cell_widths: vec![2, 1, 0],
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            };
            root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
            vm
        })
        .unwrap();
    // Focus listeners for the newly attached panel activate at the end of
    // the window update. Run user events on the next update.
    cx.run_until_parked();
    cx.update_window(window.into(), |_, w, cx| {
        w.render_frame(cx);
        w.click("terminal-output", cx);
        w.render_frame(cx);
        assert!(root.read(cx).term.focus.is_focused(w));
        run(root, vm, w, cx);
    })
    .unwrap();
}

fn handler(root: &Entity<Desktop>, cx: &App) -> Handler {
    let d = root.read(cx);
    d.term.composition.handler(
        token(&d.vm).unwrap(),
        d.term.focus.clone(),
        root.downgrade(),
    )
}

#[gpui_kit::test]
fn terminal_ime_handles_direct_text_and_commits_only_the_selected_candidate(
    cx: &mut TestAppContext,
) {
    setup(cx, |root, _, w, cx| {
        w.input("a中", cx);
        let mut input = handler(&root, cx);
        let sent = &root.read(cx).sent;
        assert_eq!(sent.len(), 2);
        assert!(
            matches!(&sent[0].it, Some(It::TerminalCommit(r)) if r.token == 9 && r.text == "a")
        );
        assert!(matches!(&sent[1].it, Some(It::TerminalCommit(r)) if r.text == "中"));
        assert!(input.text_for_range(0..3, &mut None, w, cx).is_none());
        let pos = input.bounds_for_range(0..0, w, cx).unwrap();
        let g = root.read(cx).term.surface.geometry.get().unwrap();
        assert_eq!(pos.origin, g.origin + point(px(3. * g.cw), px(g.lh)));
        input.replace_and_mark_text_in_range(None, "🙂pin", Some(2..5), w, cx);
        w.render_frame(cx);
        assert_eq!(input.marked_text_range(w, cx), Some(0..5));
        assert_eq!(input.selected_text_range(false, w, cx).unwrap().range, 2..5);
        assert_eq!(
            input.text_for_range(0..2, &mut None, w, cx).as_deref(),
            Some("🙂")
        );
        assert!(input.text_for_range(0..1, &mut None, w, cx).is_none());
        assert!(input.bounds_for_range(5..5, w, cx).unwrap().origin.x > pos.origin.x);
        input.replace_and_mark_text_in_range(Some(2..5), "拼", None, w, cx);
        w.press("up", cx);
        w.press("enter", cx);
        assert_eq!(root.read(cx).sent.len(), 2);
        input.replace_text_in_range(Some(2..3), "品", w, cx);
        input.unmark_text(w, cx);
        assert!(input.marked_text_range(w, cx).is_none());
        w.press("ctrl-c", cx);
        assert_eq!(root.read(cx).sent.len(), 4);
        assert!(matches!(&root.read(cx).sent[2].it, Some(It::TerminalCommit(r)) if r.text=="🙂品"));
        assert!(matches!(&root.read(cx).sent[3].it, Some(It::TerminalKey(r)) if r.key=="ctrl-c"));
    });
}

#[gpui_kit::test]
fn terminal_ime_drops_cancelled_blurred_and_replaced_handlers(cx: &mut TestAppContext) {
    setup(cx, |root, mut vm, w, cx| {
        let mut old = handler(&root, cx);
        old.replace_and_mark_text_in_range(None, "cancel", None, w, cx);
        old.unmark_text(w, cx);
        assert!(!root.read(cx).term.composition.active());
        old.replace_and_mark_text_in_range(None, "🙂", None, w, cx);
        old.replace_text_in_range(Some(1..2), "invalid", w, cx);
        assert!(!root.read(cx).term.composition.active());
        old.replace_and_mark_text_in_range(None, "blur", None, w, cx);
        w.click(
            ElementId::from(("input", root.read(cx).term.input.entity_id())),
            cx,
        );
        assert!(!root.read(cx).term.focus.is_focused(w));
        assert!(!root.read(cx).term.composition.active());
        w.click("terminal-output", cx);
        w.render_frame(cx);
        old.replace_text_in_range(None, "after blur", w, cx);
        assert!(root.read(cx).sent.is_empty());
        assert!(!root.read(cx).term.composition.active());
        let mut prior = handler(&root, cx);
        prior.replace_and_mark_text_in_range(None, "old", None, w, cx);
        vm.terminal.as_mut().unwrap().history_token = 10;
        root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        prior.replace_text_in_range(None, "wrong terminal", w, cx);
        assert!(root.read(cx).sent.is_empty());
        let mut current = handler(&root, cx);
        current.paste(ClipboardItem::new_string("x\ny".into()), w, cx);
        assert!(
            matches!(&root.read(cx).sent[0].it, Some(It::TerminalPasteAction(r)) if r.token==10)
        );
        vm.terminal.as_mut().unwrap().paste_review = Some(Default::default());
        root.update(cx, |d, cx| d.apply(vm, w, cx));
        current.replace_text_in_range(None, "late", w, cx);
        assert_eq!(root.read(cx).sent.len(), 1);
    });
}
