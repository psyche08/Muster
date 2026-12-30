//! Author a policy in AppCore. This viewer never talks to the system
//! extension or interprets policy JSON, identity strings or permissions.
use super::*;
use app::{FileGuardAction as Request, FileGuardView as View, file_guard_action::Action as Kind};
use editor::Editor;
use settings::card;

mod editor;
mod picker;
#[cfg(target_os = "macos")]
mod program;
use picker::Pick;

#[derive(Default)]
pub(super) struct Ui {
    editor: Option<Editor>,
    review: Option<(String, Request)>,
    picker: Option<uuid::Uuid>,
    error: Option<String>,
}

fn visible(vm: &app::ViewModel) -> bool {
    vm.screen() == Screen::Settings
        && vm
            .settings_section
            .as_ref()
            .is_some_and(|s| s.section() == Section::FileProtection)
        && vm.file_guard.as_ref().is_some_and(|v| v.visible)
}

impl Ui {
    pub(super) fn editing(&self) -> bool {
        self.editor.is_some()
    }
    pub(super) fn pending(&self) -> bool {
        self.editing() || self.picker.is_some() || self.review.is_some()
    }
    pub(super) fn sync(
        &mut self,
        vm: &app::ViewModel,
        old: &app::ViewModel,
        w: &mut Window,
        cx: &mut Context<Desktop>,
    ) {
        if !visible(vm)
            || vm.file_guard != old.file_guard
            || vm.settings_section != old.settings_section
        {
            self.picker = None;
            self.review = None;
            self.error = None;
        }
        let Some(v) = vm.file_guard.as_ref().filter(|v| v.visible) else {
            self.editor = None;
            return;
        };
        // Keep live text, IME state and selection across unrelated snapshots.
        // A failed validation refers to this same editor.
        match v.editor.as_ref() {
            Some(rule) if v.can_edit => {
                if self.editor.as_ref().is_none_or(|e| e.id != rule.id) {
                    self.editor = Some(Editor::new(rule, w, cx));
                }
                if !v.editor_error.is_empty()
                    && old.file_guard.as_ref() != Some(v)
                    && let Some(editor) = &mut self.editor
                {
                    editor.show_error(&v.editor_field);
                }
            }
            _ => self.editor = None,
        }
    }
}

fn request(kind: Kind) -> Request {
    Request {
        action: kind as i32,
        ..Default::default()
    }
}

impl Desktop {
    fn policy_button(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        cx: &Context<Self>,
        click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Button {
        let previous = self.vm.clone();
        Button::new(id)
            .small()
            .label(label)
            .disabled(self.protection.picker.is_some())
            .on_click(cx.listener(move |d, _, w, cx| {
                if visible(&d.vm)
                    && d.vm.settings_section == previous.settings_section
                    && d.vm.file_guard == previous.file_guard
                    && d.ready
                    && d.fault.is_none()
                    && d.protection.picker.is_none()
                {
                    click(d, w, cx);
                    cx.notify();
                }
            }))
    }

    fn policy_action(&mut self, req: Request, cx: &mut Context<Self>) {
        self.protection.error = None;
        self.protection.review = None;
        self.dispatch(It::FileGuard(req), cx);
    }

    pub(super) fn protection_page(&self, v: &View, cx: &Context<Self>) -> Div {
        let mut page = col().gap_3().w_full().flex_none();
        if let Some(editor) = &self.protection.editor {
            return editor.render(self, v, cx);
        }
        let mut header = row().flex_wrap().child(title(v.status.clone()).flex_1());
        if v.dirty {
            header = header.child(subtle(t("Not exported", "尚未导出")).text_color(rgb(0x945513)));
        }
        if v.can_export_policy {
            header = header.child(
                self.policy_button(
                    "policy-export",
                    t("Export policy", "导出策略"),
                    cx,
                    |d, _, cx| d.policy_action(request(Kind::ExportPolicy), cx),
                )
                .primary(),
            );
        }
        page = page.child(
            card()
                .gap_2()
                .py_3()
                .child(header)
                .child(subtle(v.detail.clone()))
                .when(!v.message.is_empty(), |c| {
                    c.child(subtle(v.message.clone()).text_color(rgb(INK)))
                }),
        );
        if !v.shows_rules {
            return page;
        }
        if let Some(error) = &self.protection.error {
            page = page.child(subtle(error.clone()).text_color(rgb(0xa33721)));
        }
        if let Some((summary, _)) = &self.protection.review {
            return page.child(
                card().gap_3().py_3().child(title(summary.clone())).child(
                    row()
                        .child(self.policy_button(
                            "policy-review-cancel",
                            t("Cancel", "取消"),
                            cx,
                            |d, _, _| d.protection.review = None,
                        ))
                        .child(
                            self.policy_button(
                                "policy-review-ok",
                                t("Confirm", "确认"),
                                cx,
                                |d, _, cx| {
                                    if let Some((_, req)) = d.protection.review.take() {
                                        d.policy_action(req, cx);
                                    }
                                },
                            )
                            .primary(),
                        ),
                ),
            );
        }
        let mut tools = row()
            .flex_wrap()
            .child(title(format!("{}  ·  {}", t("Policies", "策略"), v.rules.len())).flex_1());
        if v.can_edit {
            if v.dirty {
                tools = tools.child(self.policy_button("policy-discard",t("Discard changes","放弃更改"),cx, |d,_,_| {
                    let message=t(
                        "Discard changes since the last export? If you have not exported, this clears the draft.",
                        "放弃上次导出后的更改？如果还没有导出，草稿将被清空。",
                    );
                    d.protection.review = Some((message.into(), request(Kind::Discard)));
                }).ghost());
            }
            tools = tools
                .child(self.policy_button(
                    "policy-import",
                    t("Import file…", "导入文件…"),
                    cx,
                    |d, w, cx| d.pick_policy(Pick::Document, w, cx),
                ))
                .child(
                    self.policy_button(
                        "policy-new",
                        t("New policy", "新建策略"),
                        cx,
                        |d, _, cx| d.policy_action(request(Kind::Edit), cx),
                    )
                    .primary(),
                );
        }
        page = page.child(tools);
        if !v.import_local_label.is_empty() {
            page=page.child(self.policy_button("policy-local",v.import_local_label.clone(),cx, |d,_,_| {
                let message = t(
                    "Import local MSanta policies? Matching names in this draft will be replaced.",
                    "导入本机 MSanta 策略？草稿中的同名策略将被替换。",
                );
                d.protection.review = Some((message.into(),request(Kind::Import)));
            }));
        }
        if v.rules.is_empty() {
            page = page.child(
                card()
                    .py_6()
                    .gap_2()
                    .items_center()
                    .child(title(t(
                        "Start with a file or folder",
                        "从一个文件或文件夹开始",
                    )))
                    .child(subtle(t(
                        "Create a policy or import a Muster or MSanta policy file.",
                        "新建策略，或导入 Muster、MSanta 策略文件。",
                    )))
                    .child(subtle(t(
                        "Export to Downloads before closing this window.",
                        "关闭窗口前，请把草稿导出到「下载」文件夹。",
                    ))),
            );
        }
        for (index, rule) in v.rules.iter().enumerate() {
            let mut heading = row().child(title(rule.title.clone()).flex_1().min_w_0());
            if !rule.enabled {
                heading = heading.child(subtle(t("Disabled", "已停用")));
            }
            if v.can_edit {
                let id = rule.id.clone();
                let remove = rule.id.clone();
                let name = rule.title.clone();
                heading = heading
                    .child(self.policy_button(
                        ("policy-edit", index),
                        t("Edit", "编辑"),
                        cx,
                        move |d, _, cx| {
                            d.policy_action(
                                Request {
                                    rule_id: id.clone(),
                                    ..request(Kind::Edit)
                                },
                                cx,
                            )
                        },
                    ))
                    .child(
                        self.policy_button(
                            ("policy-remove", index),
                            t("Remove", "移除"),
                            cx,
                            move |d, _, _| {
                                d.protection.review = Some((
                                    format!(
                                        "{} “{}”?",
                                        t("Remove from this draft", "从草稿中移除"),
                                        name
                                    ),
                                    Request {
                                        rule_id: remove.clone(),
                                        ..request(Kind::Remove)
                                    },
                                ));
                            },
                        )
                        .ghost(),
                    );
            }
            let mut item = card().py_3().gap_2().child(heading);
            if !rule.name.is_empty() || rule.paths.len() > 1 {
                item = item.children(rule.paths.iter().map(|p| subtle(p.path.clone())));
            }
            page = page.child(
                item.child(subtle(rule.summary.clone()).text_color(rgb(INK)))
                    .when(!rule.note.is_empty(), |c| {
                        c.child(subtle(rule.note.clone()))
                    }),
            );
        }
        page
    }
}

#[cfg(test)]
mod tests;
