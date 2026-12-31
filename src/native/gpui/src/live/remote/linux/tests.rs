use super::{Action, Desktop, Frame, Kind, Rc, RefCell, Surface, v1};
use gpui_kit::{AppContext, Bounds, Keystroke, ScrollDelta, TestAppContext, base, point, px, size};
use v1::desktop_keyboard::{Input, Stroke};

struct CanvasTest {
    _desktop: gpui_kit::Entity<Desktop>,
    surface: Surface,
}

impl gpui_kit::Render for CanvasTest {
    fn render(
        &mut self,
        _: &mut gpui_kit::Window,
        _: &mut gpui_kit::Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        self.surface.element().unwrap()
    }
}

#[gpui_kit::test]
fn linux_video_paint_binds_pointer_to_the_measured_region(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt;
    cx.update(crate::init);
    let actions = Rc::new(RefCell::new(Vec::new()));
    let sink = actions.clone();
    let mut handles = None;
    let window = cx.open_window(size(px(800.), px(600.)), |w, cx| {
        let desktop = cx.new(|cx| Desktop::empty(w, cx));
        let surface = desktop.update(cx, |_, cx| {
            let mut s = Surface::new(9, move |a| sink.borrow_mut().push(a), w, cx);
            s.present(
                Frame {
                    pixels: image::RgbaImage::new(640, 360),
                },
                w,
            );
            s.grant(true, true);
            handles = Some((s.controls.clone(), s.focus.clone()));
            s
        });
        let host = cx.new(|_| CanvasTest {
            _desktop: desktop,
            surface,
        });
        base::Root::new(host, w, cx)
    });
    let (input, focus) = handles.unwrap();
    cx.update_window(window.into(), |_, w, _| w.activate_window())
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, w, cx| {
        assert!(w.is_window_active());
        w.render_frame(cx);
        assert!(w.try_find("remote-video").is_some());
        let bounds = input.borrow().bounds.unwrap();
        assert!(bounds.size.width > px(500.));
        assert!(!input.borrow_mut().press(bounds.origin));
        w.focus(&focus, cx);
        w.render_frame(cx);
        assert!(focus.is_focused(w));
        assert!(input.borrow_mut().press(bounds.center()));
        input
            .borrow_mut()
            .key(&Keystroke::parse("b").unwrap(), true);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, w, cx| {
        w.blur(cx);
        w.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!input.borrow().typing());
    assert!(matches!(actions.borrow().as_slice(),[
        Action::Pointer(p),Action::Keyboard(_),Action::Pointer(up),Action::Keyboard(_)
    ] if p.kind == Kind::DragStart as i32 && up.kind==Kind::DragEnd as i32));
}

#[gpui_kit::test]
fn linux_video_surface_maps_the_picture_and_releases_input(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(840.), px(620.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let root = view.unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        root.update(cx, |_, cx| {
            let sent = Rc::new(RefCell::new(Vec::new()));
            let out = sent.clone();
            let mut surface = Surface::new(7, move |a| out.borrow_mut().push(a), w, cx);
            assert_eq!(surface.session,7);
            assert!(surface.element().is_none());
            surface.present(Frame { pixels:image::RgbaImage::new(320,180) },w);
            assert!(surface.element().is_some());
            let pos = |x,y|point(px(x),px(y));
            let press = |x,y| surface.controls.borrow_mut().press(pos(x,y));
            surface.controls.borrow_mut().bounds = Some(Bounds::new(pos(50.,40.),size(px(640.),px(480.))));
            assert!(!press(55.,100.));
            surface.grant(true,false);
            assert!(!press(55.,99.)); // Above the picture.
            assert!(press(50.,100.));
            surface.controls.borrow_mut().motion(pos(369.5,279.5));
            surface.controls.borrow_mut().end(pos(900.,800.));
            let k = Keystroke::parse("ctrl-a").unwrap();
            surface.controls.borrow_mut().key(&k,true);
            let pointer = |i,kind:Kind,x,y| {
                assert!(matches!(&sent.borrow()[i], Action::Pointer(p) if p.kind==kind as i32 && p.x==x && p.y==y));
            };
            pointer(0,Kind::DragStart,0,0);
            pointer(1,Kind::DragMove,32768,32768);
            pointer(2,Kind::DragEnd,65535,65535);
            assert_eq!(sent.borrow().len(),3);
            surface.grant(true,true);
            assert!(press(50.,100.));
            let scroll = ScrollDelta::Lines(point(0.,0.5));
            for _ in 0..2 {
                surface.controls.borrow_mut().wheel(pos(200.,200.),scroll);
            }
            assert!(matches!(&sent.borrow()[4],Action::Pointer(p) if p.kind==Kind::Scroll as i32 && p.scroll==1));
            surface.controls.borrow_mut().key(&k,true);
            surface.controls.borrow_mut().key(&k,true);
            surface.release();
            surface.release();
            surface.controls.borrow_mut().key(&k,true);
            surface.controls.borrow_mut().motion(pos(60.,150.));
            surface.controls.borrow_mut().wheel(pos(100.,200.),scroll);
            let keys = sent.borrow().iter().filter_map(|a|match a {
                Action::Keyboard(v1::DesktopKeyboard{ input:Some(Input::Stroke(Stroke{code,down,modifiers})), ..})=>Some((*code,*down,*modifiers)),
                _=>None
            }).collect::<Vec<_>>();
            assert_eq!(keys,[(0xa2,true,2),(65,true,2),(65,false,2),(0xa2,false,0)]);
            pointer(7,Kind::DragEnd,0,0);
            surface.grant(false,false);
            assert!(!press(50.,100.));
            let retained = surface.controls.clone();
            surface.close(w);
            assert!(!retained.borrow_mut().press(pos(200.,200.)));
            assert_eq!(sent.borrow().len(),10);
        });
    }).unwrap();
}
