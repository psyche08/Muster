//! The inputs live in the window. Only AppCore interprets a format.
use super::*;

pub(super) struct Editor {
    original: Group,
    name: Entity<InputState>,
    heading: Entity<InputState>,
    presentation: i32,
    removing: bool,
}

impl Editor {
    pub(super) fn matches(&self, display: &app::WorkDisplay) -> bool {
        display.groups.contains(&self.original)
    }

    fn draft(&self, cx: &App) -> Group {
        Group {
            name: self.name.read(cx).value().to_string(),
            heading: self.heading.read(cx).value().to_string(),
            presentation: self.presentation,
            inactive: false,
            ..self.original.clone()
        }
    }

    fn preview<'a>(&self, vm: &'a app::ViewModel, cx: &App) -> Option<&'a app::GroupPreview> {
        let preview = vm.group_preview.as_ref()?;
        (self.matches(active(vm)?) && preview.draft.as_ref() == Some(&self.draft(cx)))
            .then_some(preview)
    }

    fn valid(&self, vm: &app::ViewModel, cx: &App) -> bool {
        !self.removing
            && !self.name.read(cx).is_composing()
            && !self.heading.read(cx).is_composing()
            && self.preview(vm, cx).is_some_and(|p| p.error.is_empty())
    }

    pub(super) fn render(&self, desktop: &Desktop, cx: &Context<Desktop>) -> Div {
        if self.removing {
            return card()
                .py_4()
                .gap_3()
                .child(title(format!(
                    "{} · {}",
                    t("Delete group", "删除分组"),
                    group_name(&self.original)
                )))
                .child(subtle(t(
                    "Its steps will be shown separately. Conversation history stays intact.",
                    "该组中的步骤会恢复单独显示。已有会话记录将保留。",
                )))
                .child(
                    row()
                        .child(
                            Button::new("keep-group")
                                .small()
                                .label(t("Cancel", "取消"))
                                .on_click(cx.listener(|d, _, _, cx| {
                                    if let Some(e) = &mut d.work.editor {
                                        e.removing = false;
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("confirm-delete-group")
                                .small()
                                .danger()
                                .label(t("Delete group", "删除分组"))
                                .on_click(cx.listener(|d, _, _, cx| d.finish_heading(true, cx))),
                        ),
                );
        }
        let heading = if self.original.inactive {
            t("Add group", "添加分组")
        } else {
            t("Edit group", "编辑分组")
        };
        let mut modes = row().flex_wrap();
        for (mode, label) in [
            (
                Presentation::Unspecified,
                t("Group default", "跟随分组默认值"),
            ),
            (Presentation::Expanded, t("Expanded", "展开")),
            (Presentation::Collapsed, t("Collapsed", "折叠")),
        ] {
            modes = modes.child(
                Button::new(format!("group-{mode:?}"))
                    .small()
                    .label(label)
                    .when(self.presentation == mode as i32, |b| b.primary())
                    .on_click(cx.listener(move |d, _, _, cx| {
                        if let Some(e) = &mut d.work.editor {
                            e.presentation = mode as i32;
                        }
                        d.preview_heading(cx);
                    })),
            );
        }
        let mut presets = row().flex_wrap();
        for (id, label, value) in [
            ("default", t("Name and count", "名称和数量"), ""),
            ("name", t("Name only", "仅名称"), "{name}"),
            ("types", t("Message types", "消息类型"), "{types} · {count}"),
            (
                "condition",
                t("Conditional", "条件格式"),
                "{if commands > 1}{name} × {commands}{else}{types}{end}",
            ),
        ] {
            presets = presets.child(
                Button::new(format!("preset-{id}"))
                    .small()
                    .label(label)
                    .on_click(
                        cx.listener(move |d, _, w, cx| d.set_heading_text(value, false, w, cx)),
                    ),
            );
        }
        let mut variables = row().flex_wrap();
        for key in [
            "name",
            "types",
            "count",
            "reasoning",
            "updates",
            "commands",
            "searches",
            "reads",
            "tools",
            "completed",
        ] {
            let token = format!("{{{key}}}");
            variables = variables.child(
                Button::new(format!("insert-{key}"))
                    .small()
                    .ghost()
                    .label(token.clone())
                    .on_click(
                        cx.listener(move |d, _, w, cx| d.set_heading_text(&token, true, w, cx)),
                    ),
            );
        }
        let preview = match self.preview(&desktop.vm, cx) {
            Some(p) if p.error.is_empty() => title(p.example.clone()).text_color(rgb(ACCENT)),
            Some(p) => title(p.error.clone()).text_color(rgb(0xb83930)),
            None => subtle(t("Checking format…", "正在校验格式…")),
        };
        col().gap_3().child(row().child(title(heading).flex_1())
            .child(Button::new("cancel-heading").small().label(t("Cancel","取消"))
                .on_click(cx.listener(|d,_,_,cx|{d.close_heading();cx.notify()})))
            .child(Button::new("save-heading").small().primary().label(t("Save","保存"))
                .disabled(!self.valid(&desktop.vm,cx))
                .on_click(cx.listener(|d,_,_,cx|d.finish_heading(false,cx)))))
            .child(card().py_3().gap_2()
                .child(title(t("Group name","分组名称")))
                .child(Input::new(&self.name).accessibility_id("group-name"))
                .child(row().flex_wrap().child(subtle(t("Initial display","初始显示")).flex_1()).child(modes))
                .child(title(t("Heading format","标题格式")).mt_1())
                .child(Input::new(&self.heading).accessibility_id("heading-format"))
                .child(presets))
            .child(card().py_3().gap_2()
                .child(subtle(t("Preview · one reasoning step, two commands and one search in a completed turn",
                    "预览 · 已完成的一轮中有一次思考、两条命令、一次搜索")))
                .child(preview))
            .child(card().py_3()
                .child(title(t("Append a variable","追加变量")))
                .child(variables)
                .child(subtle(t("Counts can be compared with a number. Use {completed} for a finished turn and double braces for literal braces.",
                    "可将数量与数字比较。用 {completed} 判断是否完成，双写花括号可显示花括号。"))))
            .when(!self.original.inactive,|panel| panel.child(row()
                .child(Button::new("delete-heading").danger().small().label(t("Delete group…","删除分组…"))
                    .on_click(cx.listener(|d,_,w,cx|{
                        if let Some(e)=&mut d.work.editor { e.removing=true; }
                        d.review_focus.focus(w,cx);
                        cx.notify();
                    })))))
    }
}

impl Desktop {
    pub(super) fn heading_list(&self, groups: &[Group], cx: &Context<Self>) -> Div {
        let mut list = card().py_3().gap_2().child(subtle(t(
            "Name a group here, then assign steps to it in Merge messages.",
            "在这里设置名称和标题，再到「合并消息」将步骤分配到同一组。",
        )));
        for g in groups.iter().filter(|g| !g.inactive) {
            let format = match g.heading.as_str() {
                "" => t("Name and count", "名称和数量"),
                "{name}" => t("Name only", "仅名称"),
                other => other,
            };
            list = list.child(
                row()
                    .py_2()
                    .child(
                        col()
                            .min_w_0()
                            .flex_1()
                            .gap_1()
                            .child(title(group_name(g).to_owned()).truncate())
                            .child(subtle(format.to_owned()).truncate()),
                    )
                    .child(Self::edit_button(g, cx)),
            );
        }
        if let Some(slot) = groups.iter().find(|g| g.inactive) {
            list = list.child(row().child(Self::edit_button(slot, cx)));
        }
        list
    }

    fn edit_button(g: &Group, cx: &Context<Self>) -> Button {
        let original = g.clone();
        let (id, label) = if g.inactive {
            ("add-group".to_owned(), t("Add group", "添加分组"))
        } else {
            (format!("edit-group-{}", g.id), t("Edit", "编辑"))
        };
        Button::new(id)
            .small()
            .label(label)
            .on_click(cx.listener(move |d, _, w, cx| {
                if !active(&d.vm).is_some_and(|v| v.groups.contains(&original)) {
                    return;
                }
                let name = cx.new(|cx| {
                    InputState::new(w, cx)
                        .default_value(original.name.clone())
                        .placeholder(original.default_name.clone())
                });
                let heading = cx.new(|cx| {
                    InputState::new(w, cx)
                        .default_value(original.heading.clone())
                        .placeholder(t("Leave blank for name and count", "留空使用名称和数量"))
                });
                for field in [&name, &heading] {
                    cx.subscribe(field, |d, field, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change)
                            && d.work
                                .editor
                                .as_ref()
                                .is_some_and(|e| e.heading == field || e.name == field)
                        {
                            d.preview_heading(cx);
                        }
                    })
                    .detach();
                }
                d.work.editor = Some(Editor {
                    original: original.clone(),
                    name,
                    heading,
                    presentation: original.presentation,
                    removing: false,
                });
                d.preview_heading(cx);
            }))
    }

    fn set_heading_text(
        &mut self,
        value: &str,
        append: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.work.editor.as_ref() else {
            return;
        };
        if editor.heading.read(cx).is_composing() {
            return;
        }
        let next = if append {
            format!("{}{value}", editor.heading.read(cx).value())
        } else {
            value.to_owned()
        };
        editor
            .heading
            .update(cx, |input, cx| input.replace_all(next, w, cx));
        self.preview_heading(cx);
    }

    fn preview_heading(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = &self.work.editor {
            self.post(work_intent(app::SetWorkDisplay {
                group: Some(editor.draft(cx)),
                preview: true,
                ..Default::default()
            }));
            cx.notify();
        }
    }

    pub(super) fn close_heading(&mut self) {
        self.work.editor = None;
        self.post(work_intent(app::SetWorkDisplay {
            preview: true,
            ..Default::default()
        }));
    }

    fn finish_heading(&mut self, remove: bool, cx: &mut Context<Self>) {
        let Some(e) = self.work.editor.as_ref() else {
            return;
        };
        let group = if remove {
            if !e.removing || e.original.inactive || !active(&self.vm).is_some_and(|v| e.matches(v))
            {
                return;
            }
            Group {
                inactive: true,
                ..e.original.clone()
            }
        } else {
            if !e.valid(&self.vm, cx) {
                return;
            }
            e.draft(cx)
        };
        self.work.editor = None;
        self.post(work_intent(app::SetWorkDisplay {
            group: Some(group),
            ..Default::default()
        }));
        cx.notify();
    }
}
