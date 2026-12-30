use super::*;
use app::{
    TerminalHistoryView as PageView, terminal_history_action::Action as Cmd,
    terminal_history_view::Row,
};

#[gpui_kit::test]
fn review_separates_search_from_input_and_drops_the_field_on_close(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1040.), px(690.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let root = view.unwrap();
    let vm = |token, history| app::ViewModel {
        screen: Screen::Terminal as i32,
        workspace: Screen::Terminals as i32,
        terminals: Some(Default::default()),
        terminal: Some(app::TerminalView {
            device_id: "local".into(),
            session: "sample".into(),
            cols: 80,
            rows: 24,
            history_token: token,
            history,
            ..Default::default()
        }),
        ..Default::default()
    };
    cx.update_window(window.into(), |_, w, cx| {
        root.update(cx, |d, cx| d.apply(vm(0, None), w, cx));
        w.render_frame(cx);
        assert!(w.try_find("terminal-history").is_none());
        root.update(cx, |d, cx| d.apply(vm(12, None), w, cx));
        w.render_frame(cx);
        let compose = root.read(cx).term.input.clone();
        w.click(ElementId::from(("input", compose.entity_id())), cx);
        w.input("draft", cx);
        w.click("terminal-history", cx);
        root.update(cx, |d, cx| {
            d.apply(
                vm(
                    13,
                    Some(PageView {
                        loading: true,
                        ..Default::default()
                    }),
                ),
                w,
                cx,
            )
        });
        w.render_frame(cx);
        assert!(w.try_find("type").is_none() && w.try_find("terminal-output").is_none());
        assert!(w.try_find("history-search").is_none());
        let history = PageView {
            rows: vec![
                Row {
                    number: 65,
                    text: "checkpoint".into(),
                },
                Row {
                    number: 66,
                    text: "编译通过".into(),
                },
            ],
            offset: 64,
            matches: 66,
            total: 66,
            can_previous: true,
            ..Default::default()
        };
        root.update(cx, |d, cx| d.apply(vm(13, Some(history.clone())), w, cx));
        w.render_frame(cx);
        w.click("history-copy", cx);
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some("checkpoint\n编译通过")
        );
        w.click("history-prev", cx);
        let field = root.read(cx).term.reader.as_ref().unwrap().query.clone();
        w.click(ElementId::from(("input", field.entity_id())), cx);
        w.input("编译", cx);
        root.update(cx, |d, cx| d.apply(vm(13, Some(history)), w, cx));
        w.render_frame(cx);
        w.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_,w,cx|{
        w.render_frame(cx);
        let compose=root.read(cx).term.input.clone();
        let field=root.read(cx).term.reader.as_ref().unwrap().query.clone();
        w.click("history-clear",cx);
        w.click("history-refresh",cx);
        root.update(cx,|d,cx|d.apply(vm(14,Some(PageView{error:"offline".into(),..Default::default()})),w,cx));
        w.render_frame(cx);
        assert_ne!(root.read(cx).term.reader.as_ref().unwrap().query,field);
        assert!(w.try_find("history-copy").is_none());
        w.click("history-close",cx);
        root.update(cx,|d,cx|d.apply(vm(15,None),w,cx));
        w.render_frame(cx);
        assert!(w.find("terminal-output").visible());
        assert!(root.read(cx).term.reader.is_none());
        assert_eq!(compose.read(cx).value(),"draft");
        let sent=&root.read(cx).sent;
        let expected=[(12,Cmd::Open,""),(13,Cmd::Previous,""),(13,Cmd::Search,"编译"),(13,Cmd::Search,""),(13,Cmd::Refresh,""),(14,Cmd::Close,"")];
        assert_eq!(sent.len(),expected.len(),"{sent:?}");
        for (intent,(token,cmd,q)) in sent.iter().zip(expected) {
            assert!(matches!(&intent.it,Some(It::TerminalHistory(h)) if h.token==token && h.action()==cmd && h.query==q));
        }
    }).unwrap()
}
