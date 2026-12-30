use super::*;
use app::work_display::{Group, Merge, Merging, Presentation, Rows};

fn appearance() -> app::ViewModel {
    let mut vm = settings(Section::Appearance);
    vm.work_display = Some(app::WorkDisplay {
        rows: Some(Rows {
            commands: Presentation::Collapsed as i32,
            reasoning: Presentation::Expanded as i32,
            merging: Some(Merging {
                reads: Merge::GroupA as i32,
                ..Default::default()
            }),
            ..Default::default()
        }),
        groups: vec![
            Group {
                id: Merge::GroupA as i32,
                default_name: "Group A".into(),
                ..Default::default()
            },
            Group {
                id: Merge::GroupD as i32,
                default_name: "Group D".into(),
                inactive: true,
                ..Default::default()
            },
        ],
        ..Default::default()
    });
    vm
}

fn edit(d: &Desktop) -> &app::SetWorkDisplay {
    let Some(It::SetWorkDisplay(value)) = &d.sent.last().unwrap().it else {
        panic!("missing work edit")
    };
    value
}

#[gpui_kit::test]
fn group_heading_search_navigates_to_the_matching_tab(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(820.), px(480.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let root = view.unwrap();
    for (query, button) in [
        ("分组标题", "edit-group-2"),
        ("Merge messages", "merge-Reasoning"),
        ("消息类型", "row-Prompts-Direct"),
    ] {
        cx.update_window(window.into(), |_, w, cx| {
            root.update(cx, |d, cx| d.apply(settings(Section::General), w, cx));
            w.render_frame(cx);
            w.click(("input", root.read(cx).settings_search.entity_id()), cx);
            w.input(query, cx);
            w.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, w, cx| {
            assert!(matches!(&root.read(cx).sent.last().unwrap().it,
                Some(It::OpenSettings(s)) if s.section()==Section::Appearance));
            root.update(cx, |d, cx| d.apply(appearance(), w, cx));
            w.render_frame(cx);
            assert!(w.find(button).visible());
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn work_display_edits_one_field_and_waits_for_the_projected_rows(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1050.), px(780.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let root = view.unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        let mut vm = appearance();
        root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        w.click("work-Types", cx);
        w.click("row-Commands-Direct", cx);
        let mut rows = vm.work_display.as_ref().unwrap().rows.unwrap();
        assert_eq!(
            root.read(cx).vm.work_display.as_ref().unwrap().rows,
            Some(rows)
        );
        rows.set_commands(Presentation::Direct);
        assert_eq!(edit(root.read(cx)).rows, Some(rows));
        w.click("row-Reasoning-Collapsed", cx);
        assert_eq!(root.read(cx).sent.len(), 1);
        vm.work_display.as_mut().unwrap().rows = Some(rows);
        root.update(cx, |d, cx| d.apply(vm, w, cx));
        w.render_frame(cx);
        w.click("work-Merge", cx);
        w.click("merge-Reasoning", cx);
        assert!(w.try_find("assign-Reasoning-1").is_none());
        assert!(w.try_find("assign-Reasoning-5").is_none());
        w.click("merge-Commands", cx);
        assert!(w.find("assign-Commands-1").visible());
        w.click("assign-Commands-2", cx);
        rows.merging.as_mut().unwrap().set_commands(Merge::GroupA);
        assert_eq!(edit(root.read(cx)).rows, Some(rows));
    })
    .unwrap();
}

#[gpui_kit::test]
fn group_heading_save_requires_the_exact_valid_preview_and_delete_requires_review(
    cx: &mut TestAppContext,
) {
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1100.), px(900.)), |w, cx| {
        let d = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(d.clone());
        base::Root::new(d, w, cx)
    });
    let root = view.unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        let mut vm = appearance();
        root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        w.click("work-Headings", cx);
        w.click("add-group", cx);
        assert!(w.try_find("delete-heading").is_none());
        let initial = edit(root.read(cx)).clone();
        assert!(initial.preview);
        let group = initial.group.unwrap();
        assert!(!group.inactive);
        assert_eq!(group.id(), Merge::GroupD);
        w.click("preset-types", cx);
        w.click("group-Expanded", cx);
        let draft = edit(root.read(cx)).group.clone().unwrap();
        assert_eq!(draft.heading, "{types} · {count}");
        assert_eq!(draft.presentation(), Presentation::Expanded);
        for (response, error) in [(group, ""), (draft.clone(), "Duplicate name")] {
            vm.group_preview = Some(app::GroupPreview {
                draft: Some(response),
                error: error.into(),
                example: "Sample".into(),
            });
            root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
            w.render_frame(cx);
            w.click("save-heading", cx);
            assert!(
                root.read(cx)
                    .sent
                    .iter()
                    .all(|intent| matches!(&intent.it,Some(It::SetWorkDisplay(a)) if a.preview))
            );
        }
        vm.group_preview.as_mut().unwrap().error.clear();
        root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        w.click("save-heading", cx);
        let saved = edit(root.read(cx));
        assert!(!saved.preview);
        assert_eq!(saved.group.as_ref(), Some(&draft));
        vm.work_display.as_mut().unwrap().groups[1] = draft;
        vm.group_preview = None;
        root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
        w.render_frame(cx);
        w.click("edit-group-5", cx);
        w.click("delete-heading", cx);
        w.click("keep-group", cx);
        assert!(edit(root.read(cx)).preview);
        w.click("delete-heading", cx);
        vm.work_display.as_mut().unwrap().groups[1].name = "Changed".into();
        root.update(cx, |d, cx| d.apply(vm, w, cx));
        w.render_frame(cx);
        assert!(w.try_find("confirm-delete-group").is_none());
        assert!(edit(root.read(cx)).preview && edit(root.read(cx)).group.is_none());
        w.click("edit-group-5", cx);
        w.click("delete-heading", cx);
        w.click("confirm-delete-group", cx);
        let deletion = edit(root.read(cx));
        assert!(!deletion.preview);
        let g = deletion.group.as_ref().unwrap();
        assert!(g.inactive && g.id() == Merge::GroupD);
    })
    .unwrap();
}
