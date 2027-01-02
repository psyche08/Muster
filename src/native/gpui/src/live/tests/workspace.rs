use super::*;

#[gpui_kit::test]
fn workspace_filters_preserve_source_indices_and_reset_on_navigation(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1040.), px(690.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let root = view.unwrap();
    let mut vm = app::ViewModel {
        screen: Screen::Files as i32,
        workspace: Screen::Agents as i32,
        files: Some(app::FilesView {
            session: "alpha".into(),
            device_id: "host".into(),
            path: "src".into(),
            entries: ["bin", "ReadMe.md", "说明.md"]
                .into_iter()
                .enumerate()
                .map(|(i, name)| v1::FileEntry {
                    name: name.into(),
                    dir: i == 0,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let field = |cx: &App| {
        root.read(cx)
            .workspace_filter
            .as_ref()
            .unwrap()
            .query
            .clone()
    };
    let apply = |vm: &app::ViewModel, w: &mut gpui_kit::Window, cx: &mut App| {
        root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
    };
    let input = cx
        .update_window(window.into(), |_, w, cx| {
            apply(&vm, w, cx);
            let input = field(cx);
            w.click(ElementId::from(("input", input.entity_id())), cx);
            w.input("README", cx);
            input
        })
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, w, cx| {
        w.render_frame(cx);
        assert!(root.read(cx).sent.is_empty());
        assert!(w.try_find(("path", 0usize)).is_none());
        w.click(("path", 1usize), cx);
        let Some(It::OpenFile(f)) = &root.read(cx).sent.last().unwrap().it else {
            panic!("missing file")
        };
        assert_eq!(f.path, "src/ReadMe.md");
        vm.screen = Screen::File as i32;
        vm.file = Some(app::FileView {
            device_id: "host".into(),
            session: "alpha".into(),
            path: f.path.clone(),
            ..Default::default()
        });
        apply(&vm, w, cx);
        vm.screen = Screen::Files as i32;
        apply(&vm, w, cx);
        assert_eq!(field(cx).entity_id(), input.entity_id());
        assert!(w.try_find(("path", 2usize)).is_none());
        // Refresh moves the same file to another index.
        vm.files.as_mut().unwrap().entries.remove(0);
        apply(&vm, w, cx);
        w.click(("path", 0usize), cx);
        let Some(It::OpenFile(f)) = &root.read(cx).sent.last().unwrap().it else {
            panic!("missing file")
        };
        assert_eq!(f.path, "src/ReadMe.md");
        vm.files.as_mut().unwrap().path = "docs".into();
        apply(&vm, w, cx);
        let next = field(cx);
        assert!(next.read(cx).value().is_empty());
        w.click(ElementId::from(("input", next.entity_id())), cx);
        w.input("说明", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find(("path", 0usize)).is_none());
        w.click(("path", 1usize), cx);
        let Some(It::OpenFile(f)) = &root.read(cx).sent.last().unwrap().it else {
            panic!("missing file")
        };
        assert_eq!(f.path, "docs/说明.md");
        vm.files.as_mut().unwrap().session = "beta".into();
        apply(&vm, w, cx);
        assert!(field(cx).read(cx).value().is_empty());
        vm.screen = Screen::Git as i32;
        vm.git = Some(app::GitView {
            session: "beta".into(),
            device_id: "host".into(),
            commits: vec![
                v1::GitCommit {
                    hash: "12345".into(),
                    subject: "Example".into(),
                    ..Default::default()
                },
                v1::GitCommit {
                    hash: "abcdef".into(),
                    author: "Demo".into(),
                    subject: "Update docs".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        });
    })
    .unwrap();
    for text in ["demo", "update", "CDEF", "absent"] {
        cx.update_window(window.into(), |_, w, cx| {
            apply(&vm, w, cx);
            let search = field(cx);
            w.click(ElementId::from(("input", search.entity_id())), cx);
            w.input(text, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, w, cx| {
            w.render_frame(cx);
            assert!(w.try_find(("commit", 0usize)).is_none());
            if text == "absent" {
                assert!(w.try_find(("commit", 1usize)).is_none());
            } else {
                w.click(("commit", 1usize), cx);
                let Some(It::OpenGit(g)) = &root.read(cx).sent.last().unwrap().it else {
                    panic!("missing commit")
                };
                assert_eq!(g.diff_commit, "abcdef");
            }
        })
        .unwrap();
        vm.git.as_mut().unwrap().device_id.push('2');
    }
    cx.update_window(window.into(), |_, w, cx| {
        vm.screen = Screen::Agents as i32;
        apply(&vm, w, cx);
        assert!(root.read(cx).workspace_filter.is_none());
    })
    .unwrap();
}
