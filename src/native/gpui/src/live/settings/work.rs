//! A row edit carries the entire preference record. Wait for the new
//! projection before offering another edit against it.
use super::*;
use app::work_display::{Group, Merge, Presentation, Rows};

mod headings;

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(in crate::live) enum Page {
    #[default]
    Turns,
    Types,
    Merge,
    Headings,
}

#[derive(Default)]
pub(in crate::live) struct Panel {
    page: Page,
    choosing: Option<Kind>,
    submitted: Option<Rows>,
    editor: Option<headings::Editor>,
}

impl Panel {
    pub(super) fn open_match(&mut self, query: &str) {
        if self.editor.is_some() || query.trim().is_empty() {
            return;
        }
        self.choosing = None;
        let query = query.to_lowercase();
        let contains = |words: &[&str]| words.iter().any(|w| query.contains(w));
        self.page = if contains(&["组标题", "格式", "heading", "template"]) {
            Page::Headings
        } else if contains(&["合并", "merge"]) {
            Page::Merge
        } else if contains(&["消息类型", "message type"]) {
            Page::Types
        } else {
            Page::Turns
        };
    }

    pub(super) fn scroll_key(&self) -> (Page, bool) {
        (self.page, self.editor.is_some())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Prompts,
    Replies,
    Reasoning,
    Updates,
    Commands,
    Searches,
    Reads,
    Tools,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::Prompts => t("Your messages", "我的消息"),
            Self::Replies => t("Assistant replies", "助手回复"),
            Self::Reasoning => t("Reasoning", "思考过程"),
            Self::Updates => t("Assistant updates", "助手进度"),
            Self::Commands => t("Commands", "命令"),
            Self::Searches => t("Searches", "搜索"),
            Self::Reads => t("File reads", "读取文件"),
            Self::Tools => t("Other tool calls", "其他工具调用"),
        }
    }
    fn presentation(self, rows: &mut Rows) -> &mut i32 {
        match self {
            Self::Prompts => &mut rows.prompts,
            Self::Replies => &mut rows.replies,
            Self::Reasoning => &mut rows.reasoning,
            Self::Commands => &mut rows.commands,
            Self::Searches => &mut rows.searches,
            Self::Reads => &mut rows.reads,
            Self::Tools => &mut rows.tools,
            Self::Updates => unreachable!(),
        }
    }
    fn assignment(self, merge: &mut app::work_display::Merging) -> &mut i32 {
        match self {
            Self::Reasoning => &mut merge.reasoning,
            Self::Updates => &mut merge.updates,
            Self::Commands => &mut merge.commands,
            Self::Searches => &mut merge.searches,
            Self::Reads => &mut merge.reads,
            Self::Tools => &mut merge.tools,
            Self::Prompts | Self::Replies => unreachable!(),
        }
    }
}

fn group_name(group: &Group) -> &str {
    if group.name.is_empty() {
        &group.default_name
    } else {
        &group.name
    }
}

fn work_intent(edit: app::SetWorkDisplay) -> app::Intent {
    app::Intent {
        it: Some(It::SetWorkDisplay(edit)),
    }
}
fn active(vm: &app::ViewModel) -> Option<&app::WorkDisplay> {
    if vm.screen() == Screen::Settings
        && vm.settings_section.as_ref()?.section() == Section::Appearance
    {
        vm.work_display.as_ref()
    } else {
        None
    }
}

impl Desktop {
    pub(in crate::live) fn sync_work_display(&mut self, vm: &app::ViewModel) {
        let Some(view) = active(vm) else {
            if self.work.editor.is_some() {
                self.close_heading();
            }
            if active(&self.vm).is_some() || vm.screen() != Screen::Settings {
                self.work = Panel::default();
            }
            return;
        };
        if self.work.submitted != view.rows {
            self.work.submitted = None;
        }
        if view.rows.is_none()
            || matches!(self.work.page, Page::Merge | Page::Headings)
                && view.rows.and_then(|r| r.merging).is_none()
            || self.work.page == Page::Headings && view.groups.is_empty()
        {
            self.work.page = Page::Turns;
        }
        if let Some(editor) = &self.work.editor
            && !editor.matches(view)
        {
            self.close_heading();
        }
    }

    pub(super) fn work_settings(&self, cx: &Context<Self>) -> Div {
        let Some(view) = active(&self.vm) else {
            return self.turn_styles(cx);
        };
        if let Some(editor) = &self.work.editor {
            return editor.render(self, cx);
        }
        let Some(rows) = view.rows else {
            return self.turn_styles(cx);
        };
        let mut tabs = row().flex_wrap();
        for (page, name) in [
            (Page::Turns, t("Turn display", "工作过程")),
            (Page::Types, t("Message types", "消息类型")),
            (Page::Merge, t("Merge messages", "合并消息")),
            (Page::Headings, t("Group headings", "分组标题")),
        ] {
            if matches!(page, Page::Merge | Page::Headings) && rows.merging.is_none()
                || page == Page::Headings && view.groups.is_empty()
            {
                continue;
            }
            tabs = tabs.child(
                Button::new(format!("work-{page:?}"))
                    .small()
                    .label(name)
                    .when(page == self.work.page, |b| b.primary())
                    .on_click(cx.listener(move |d, _, _, cx| {
                        d.work.page = page;
                        d.work.choosing = None;
                        cx.notify();
                    })),
            );
        }
        col().gap_3().child(tabs).child(match self.work.page {
            Page::Turns => self.turn_styles(cx),
            Page::Types => self.message_types(rows, cx),
            Page::Merge => self.merge_choices(rows, &view.groups, cx),
            Page::Headings => self.heading_list(&view.groups, cx),
        })
    }

    fn row_choice(
        &self,
        id: String,
        name: &str,
        current: Rows,
        next: Rows,
        cx: &Context<Self>,
    ) -> Button {
        Button::new(id)
            .small()
            .max_w_full()
            .label(name.to_owned())
            .when(current == next, |b| b.primary())
            .disabled(self.work.submitted.is_some())
            .on_click(cx.listener(move |d, _, _, cx| {
                if d.work.submitted.is_some() || active(&d.vm).and_then(|v| v.rows) != Some(current)
                {
                    return;
                }
                d.work.choosing = None;
                if current != next {
                    d.work.submitted = Some(current);
                    d.post(work_intent(app::SetWorkDisplay {
                        rows: Some(next),
                        ..Default::default()
                    }));
                }
                cx.notify();
            }))
    }

    fn message_types(&self, rows: Rows, cx: &Context<Self>) -> Div {
        use Kind::*;
        let mut panel=card().py_3().child(subtle(t(
            "Direct shows the content without a toggle. Expanded and Collapsed set how a message first appears.",
            "直接显示时不提供折叠按钮。展开或折叠决定首次查看时的状态。")));
        for kind in [
            Prompts, Replies, Reasoning, Commands, Searches, Reads, Tools,
        ] {
            let mut choices = row().flex_wrap();
            for (mode, label) in [
                (Presentation::Direct, t("Direct", "直接显示")),
                (Presentation::Expanded, t("Expanded", "展开")),
                (Presentation::Collapsed, t("Collapsed", "折叠")),
            ] {
                let mut next = rows;
                *kind.presentation(&mut next) = mode as i32;
                choices = choices.child(self.row_choice(
                    format!("row-{kind:?}-{mode:?}"),
                    label,
                    rows,
                    next,
                    cx,
                ));
            }
            panel = panel.child(
                row()
                    .py_1()
                    .flex_wrap()
                    .child(title(kind.label()).flex_1())
                    .child(choices),
            );
        }
        panel
    }

    fn merge_choices(&self, rows: Rows, groups: &[Group], cx: &Context<Self>) -> Div {
        use Kind::*;
        let Some(merge) = rows.merging else {
            return div();
        };
        let mut panel=card().py_3().child(subtle(t(
            "Only adjacent steps in one turn share a heading. Prompts, final replies and approvals stay separate.",
            "同一轮中相邻的步骤可以共用一个标题。提问、最终回复和审批始终单独显示。")));
        for kind in [Reasoning, Updates, Commands, Searches, Reads, Tools] {
            let mut options = vec![(Merge::Separate as i32, t("Keep separate", "单独显示"))];
            if !matches!(kind, Reasoning | Updates) {
                options.push((Merge::SameType as i32, t("Same type", "同类合并")));
            }
            options.extend(
                groups
                    .iter()
                    .filter(|g| !g.inactive)
                    .map(|g| (g.id, group_name(g))),
            );
            let mut current = merge;
            let selected = *kind.assignment(&mut current);
            let name = options
                .iter()
                .find(|(id, _)| *id == selected)
                .map_or("—", |(_, n)| *n);
            let open = self.work.choosing == Some(kind);
            panel = panel.child(
                row()
                    .py_1()
                    .flex_wrap()
                    .child(title(kind.label()).flex_1())
                    .child(
                        Button::new(format!("merge-{kind:?}"))
                            .small()
                            .max_w_full()
                            .label(format!("{name}  {}", if open { "▴" } else { "▾" }))
                            .on_click(cx.listener(move |d, _, _, cx| {
                                d.work.choosing = (!open).then_some(kind);
                                cx.notify();
                            })),
                    ),
            );
            if open {
                let mut choices = row().flex_wrap().pb_2();
                for (id, label) in options {
                    let mut changed = merge;
                    *kind.assignment(&mut changed) = id;
                    let next = Rows {
                        merging: Some(changed),
                        ..rows
                    };
                    choices = choices.child(self.row_choice(
                        format!("assign-{kind:?}-{id}"),
                        label,
                        rows,
                        next,
                        cx,
                    ));
                }
                panel = panel.child(choices);
            }
        }
        let mut defaults = row()
            .py_1()
            .flex_wrap()
            .child(title(t("Merged groups", "合并后的分组")).flex_1());
        for (expanded, name) in [
            (false, t("Start collapsed", "默认折叠")),
            (true, t("Start expanded", "默认展开")),
        ] {
            let next = Rows {
                merging: Some(app::work_display::Merging { expanded, ..merge }),
                ..rows
            };
            defaults = defaults.child(self.row_choice(
                format!("merged-expanded-{expanded}"),
                name,
                rows,
                next,
                cx,
            ));
        }
        panel.child(defaults)
    }
}
