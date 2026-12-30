//! Problem reports (ADR 0022). The form holds only unsent input. AppCore
//! chooses eligible devices, prepares files and retains the submission handle.
use super::*;
use app::{ReportAction, ReportView, report_action::Kind};
use settings::card;
use std::collections::BTreeSet;

#[cfg(test)]
mod tests;

fn intent(kind: Kind) -> ReportAction {
    ReportAction {
        kind: kind as i32,
        ..Default::default()
    }
}

fn heading() -> &'static str {
    t("Report a problem", "报告问题")
}

pub(super) fn entry(cx: &Context<Desktop>) -> Button {
    action("report-open", heading(), It::Report(intent(Kind::Open)), cx)
}

pub(super) struct Form {
    device: String,
    selected: BTreeSet<String>,
    logs: bool,
    description: Entity<TextareaState>,
    title: Entity<InputState>,
}

impl Desktop {
    pub(super) fn sync_report(
        &mut self,
        view: Option<&ReportView>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(v) = view else {
            self.report = None;
            return;
        };
        if let Some(form) = &mut self.report
            && form.device == v.device_id
        {
            form.selected
                .retain(|id| v.sessions.iter().any(|s| s.id == *id));
            return;
        }
        self.report = Some(Form {
            device: v.device_id.clone(),
            selected: v
                .sessions
                .iter()
                .filter(|s| v.selected.contains(&s.id))
                .take(8)
                .map(|s| s.id.clone())
                .collect(),
            logs: false,
            description: cx.new(|cx| {
                TextareaState::new(w, cx).placeholder(t(
                    "Steps, expected behavior and what you saw",
                    "操作步骤、预期结果和实际情况",
                ))
            }),
            title: network::input("", t("Short issue title", "简短的问题标题"), false, w, cx),
        });
    }
}

impl Form {
    pub(super) fn render(&self, v: &ReportView, cx: &Context<Desktop>) -> Div {
        let filed = !v.issue_url.is_empty();
        let review = !v.files.is_empty();
        let busy = v.preparing || v.submitting;
        let mut head = row().child(title(heading()).text_2xl().flex_1()).child(
            action(
                "report-close",
                if filed {
                    t("Done", "完成")
                } else {
                    t("Cancel", "取消")
                },
                It::Report(intent(Kind::Close)),
                cx,
            )
            .disabled(v.submitting),
        );
        if busy {
            head = head.child(subtle(if v.preparing {
                t("Preparing…", "正在准备…")
            } else {
                t("Publishing…", "正在提交…")
            }));
        }
        let mut body = col()
            .w_full()
            .max_w(px(760.))
            .flex_none()
            .gap_3()
            .pb_6()
            .child(head);
        if !v.error.is_empty() {
            body = body.child(div().text_color(rgb(0xb34b23)).child(v.error.clone()));
        }
        if filed {
            let url = v.issue_url.clone();
            body = body.child(
                card()
                    .gap_2()
                    .child(title(t("Issue created", "已创建问题")))
                    .child(div().child(url.clone()))
                    .child(
                        row().child(
                            Button::new("report-copy")
                                .small()
                                .label(t("Copy link", "复制链接"))
                                .on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(url.clone()))
                                }),
                        ),
                    ),
            );
        } else if review {
            body = self.review(v, body, cx);
        } else if v.devices.is_empty() {
            body=body.child(card().child(subtle(t("No connected desktop accepts reports. Check the device connection and report configuration.",
                "目前没有可接收报告的桌面设备，请检查设备连接和报告配置。"))));
        } else {
            body = self.choose(v, body, cx);
        }
        col()
            .size_full()
            .items_center()
            .bg(rgb(0xf1f6f5))
            .p_6()
            .child(
                div()
                    .id(format!("report-{}-{review}-{filed}", v.device_id))
                    .flex()
                    .w_full()
                    .h_full()
                    .justify_center()
                    .overflow_y_scroll()
                    .child(body),
            )
    }

    fn choose(&self, v: &ReportView, mut body: Div, cx: &Context<Desktop>) -> Div {
        let busy = v.preparing || v.submitting;
        let mut devices = row().flex_wrap();
        for (i, d) in v.devices.iter().enumerate() {
            let here = d.device_id == self.device;
            devices = devices.child(
                action(
                    ("report-device", i),
                    d.name.clone(),
                    It::Report(ReportAction {
                        device_id: d.device_id.clone(),
                        ..intent(Kind::Open)
                    }),
                    cx,
                )
                .disabled(here || busy)
                .when(here, |b| b.primary()),
            );
        }
        body=body.child(card().gap_2().child(title(t("Source device","报告来源"))).child(devices)
            .child(subtle(t("Switching devices clears this form. The chosen device prepares the files and redacts their contents.",
                "切换设备将清空表单。所选设备负责生成文件并脱敏。"))));
        if !v.devices.iter().any(|d| d.device_id == self.device) {
            return body.child(subtle(t("Choose an available device.", "请选择在线设备。")));
        }
        body = body.child(
            card()
                .gap_2()
                .child(title(t("What went wrong?", "发生了什么？")))
                .child(Textarea::new(&self.description).h(px(82.)).disabled(busy))
                .child(
                    row()
                        .child(
                            subtle(t(
                                "Include the last 1 MiB of each Muster log",
                                "附上每份 Muster 日志的最后 1 MiB",
                            ))
                            .flex_1(),
                        )
                        .child(
                            Button::new("report-logs")
                                .small()
                                .disabled(busy)
                                .label(if self.logs {
                                    t("Included", "已勾选")
                                } else {
                                    t("Include logs", "附上日志")
                                })
                                .when(self.logs, |b| b.primary())
                                .on_click(cx.listener(|d, _, _, cx| {
                                    if let Some(form) = &mut d.report {
                                        form.logs = !form.logs;
                                        cx.notify();
                                    }
                                })),
                        ),
                ),
        );
        let mut sessions=card().gap_2().child(row().child(title(t("Affected sessions","相关会话")).flex_1())
            .child(subtle(format!("{} / 8",self.selected.len()))))
            .child(subtle(t("Each selection includes up to 500 recent messages, with shortened tool calls and results.",
                "每个会话最多包含最近 500 条消息，以及截短的工具调用和结果。")));
        if v.sessions.is_empty() {
            sessions = sessions.child(subtle(t(
                "Open this device’s agent sessions first to load the list.",
                "请先在智能体页面打开这台设备，加载会话列表。",
            )));
        }
        for (i, s) in v.sessions.iter().enumerate() {
            let id = s.id.clone();
            let device = v.device_id.clone();
            let selected = self.selected.contains(&id);
            let label = if s.title.is_empty() {
                t("Untitled session", "未命名会话").to_owned()
            } else {
                s.title.clone()
            };
            sessions = sessions.child(
                row()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .pt_2()
                    .child(
                        col()
                            .min_w_0()
                            .flex_1()
                            .child(div().truncate().child(label))
                            .child(subtle(s.provider.clone())),
                    )
                    .child(
                        Button::new(("report-session", i))
                            .small()
                            .disabled(busy || !selected && self.selected.len() >= 8)
                            .label(if selected {
                                t("Included", "已勾选")
                            } else {
                                t("Include", "勾选")
                            })
                            .when(selected, |b| b.primary())
                            .on_click(cx.listener(move |d, _, _, cx| {
                                if let Some(f) = d.report.as_mut().filter(|f| f.device == device) {
                                    if !f.selected.remove(&id) && f.selected.len() < 8 {
                                        f.selected.insert(id.clone());
                                    }
                                    cx.notify();
                                }
                            })),
                    ),
            );
        }
        let prepare = Button::new("report-prepare")
            .primary()
            .label(t("Prepare preview", "生成预览"))
            .disabled(busy || self.selected.is_empty() && !self.logs)
            .on_click(cx.listener(|d, _, _, cx| {
                let (Some(form), Some(v)) = (&d.report, &d.vm.report) else {
                    return;
                };
                let input = form.description.read(cx);
                if input.is_composing() || v.preparing || v.submitting || !v.files.is_empty() {
                    return;
                }
                let a = ReportAction {
                    device_id: form.device.clone(),
                    description: input.value().to_string(),
                    logs: form.logs,
                    sessions: v
                        .sessions
                        .iter()
                        .filter(|s| form.selected.contains(&s.id))
                        .map(|s| s.id.clone())
                        .collect(),
                    ..intent(Kind::Prepare)
                };
                d.dispatch(It::Report(a), cx);
            }));
        body.child(
            row()
                .child(
                    subtle(t(
                        "You can review each file before publishing.",
                        "预览后可逐个检查文件，再决定是否提交。",
                    ))
                    .flex_1(),
                )
                .child(prepare),
        )
        .child(sessions)
    }

    fn review(&self, v: &ReportView, mut body: Div, cx: &Context<Desktop>) -> Div {
        let device = v.devices.iter().find(|d| d.device_id == v.device_id);
        let source = device
            .map(|d| d.name.clone())
            .unwrap_or_else(|| t("Device unavailable", "设备暂不可用").to_owned());
        body=body.child(card().gap_2().child(title(source))
            .child(subtle(t("Each preview shows up to 4,000 characters. Publishing sends the complete redacted files to the collector and creates a private issue. Check for sensitive details first.",
                "每份文件最多预览 4,000 个字符。提交会将完整的脱敏文件发送到收集服务，并创建私有工单。请先检查敏感信息。"))));
        for file in &v.files {
            body = body.child(
                card()
                    .gap_2()
                    .child(
                        row()
                            .child(title(file.name.clone()).flex_1())
                            .child(subtle(format!("{} B", file.bytes))),
                    )
                    .child(div().text_xs().child(file.excerpt.clone())),
            );
        }
        let edit = ReportAction {
            device_id: self.device.clone(),
            sessions: self.selected.iter().cloned().collect(),
            ..intent(Kind::Open)
        };
        let busy = v.preparing || v.submitting;
        let submit = Button::new("report-publish")
            .primary()
            .label(t("Publish private issue", "提交私有工单"))
            .disabled(busy || device.is_none() || self.title.read(cx).value().trim().is_empty())
            .on_click(cx.listener(|d, _, _, cx| {
                let (Some(form), Some(v)) = (&d.report, &d.vm.report) else {
                    return;
                };
                let input = form.title.read(cx);
                let title = input.value().trim().to_owned();
                if title.is_empty()
                    || input.is_composing()
                    || v.files.is_empty()
                    || v.submitting
                    || v.preparing
                {
                    return;
                }
                d.dispatch(
                    It::Report(ReportAction {
                        title,
                        ..intent(Kind::Submit)
                    }),
                    cx,
                );
            }));
        body.child(
            card()
                .gap_2()
                .child(title(t("Issue title", "问题标题")))
                .child(Input::new(&self.title).disabled(busy))
                .child(
                    row()
                        .justify_end()
                        .child(
                            action("report-edit", t("Edit", "返回修改"), It::Report(edit), cx)
                                .disabled(busy),
                        )
                        .child(submit),
                ),
        )
    }
}
