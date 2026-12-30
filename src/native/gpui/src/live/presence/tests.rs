use super::{Desktop, LIMIT, Operation, app};
use gpui_kit::{AppContext, TestAppContext, base, px, size, test::TestWindowExt};

#[gpui_kit::test]
fn desktop_presence_never_accepts_a_default_keystroke_or_replays_a_review(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut root = None;
    let window = cx.open_window(size(px(1024.), px(690.)), |w, cx| {
        let view = cx.new(|cx| Desktop::empty(w, cx));
        root = Some(view.clone());
        base::Root::new(view, w, cx)
    });
    let root = root.unwrap();
    let show = |cx: &mut TestAppContext| {
        cx.update_window(window.into(), |_, w, cx| {
            root.update(cx, |d, cx| {
                d.ready = true;
                d.show_presence_review(
                    Operation::Sign(
                        7,
                        app::Authenticate {
                            reason: "Verify the synthetic operation".into(),
                            message: vec![],
                        },
                    ),
                    w,
                    cx,
                );
            });
            w.render_frame(cx);
            assert!(w.find("presence-continue").visible());
        })
        .unwrap();
    };
    for action in ["enter", "escape", "cancel", "blur", "reset", "expiry"] {
        show(cx);
        if action == "expiry" {
            cx.run_until_parked();
            cx.executor().advance_clock(LIMIT);
            cx.run_until_parked();
        }
        cx.update_window(window.into(), |_, w, cx| {
            match action {
                "cancel" => w.click("presence-cancel", cx),
                "blur" => root.update(cx, |d, _| d.blur_presence()),
                "reset" => root.update(cx, |d, cx| d.reset_connection(w, cx)),
                "expiry" => {}
                _ => w.press(action, cx),
            }
            assert!(root.read(cx).presence.pending.is_none(), "{action}");
            assert!(root.read(cx).sent.is_empty());
        })
        .unwrap();
    }
}

#[cfg(target_os = "macos")]
#[test]
fn desktop_presence_ad_hoc_package_cannot_reach_secure_keys() {
    assert!(!super::supported());
}
