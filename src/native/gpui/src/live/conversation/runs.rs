//! Command handles, the target directory, run state and delivery authority
//! come from AppCore. Neither Markdown nor translated text creates an action.
use super::*;
use app::code_action::Action;

fn code(action: Action, id: &str, auto_return: bool) -> It {
    It::CodeAction(app::CodeAction {
        action: action as i32,
        id: id.into(),
        auto_return,
    })
}
fn literal(text: &str) -> Div {
    div()
        .w_full()
        .min_w_0()
        .flex_none()
        .rounded_md()
        .p_3()
        .bg(rgb(0xf1f5f5))
        .font_family("monospace")
        .text_sm()
        .child(text.to_owned())
}
impl Desktop {
    pub(super) fn code_part(
        &self,
        part: &app::MessagePart,
        key: String,
        cx: &Context<Self>,
    ) -> Div {
        let text = part.text.clone();
        let mut tools = row().child(subtle(part.language.clone()).flex_1()).child(
            Button::new(format!("copy-{key}"))
                .small()
                .ghost()
                .label(t("Copy", "复制"))
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()))
                }),
        );
        if !part.command_id.is_empty() {
            tools = tools.child(action(
                format!("preview-{key}"),
                t("Review command", "预览命令"),
                code(Action::Preview, &part.command_id, false),
                cx,
            ));
        }
        col()
            .w_full()
            .gap_1()
            .child(tools)
            .child(literal(&part.text))
    }
    pub(super) fn review_command(
        &self,
        preview: &app::CodePreview,
        chat: &app::ChatView,
        cx: &Context<Self>,
    ) -> Div {
        let pending = self.submitted_preview.as_ref() == Some(&preview.id);
        let mut buttons = row().flex_wrap().justify_end().child(
            action(
                "cancel-command",
                t("Cancel", "取消"),
                code(Action::Dismiss, "", false),
                cx,
            )
            .disabled(pending),
        );
        for (id, label, send) in [
            ("run-only", t("Run only", "仅运行"), false),
            (
                "run-return",
                t("Run and return result", "运行并回传结果"),
                true,
            ),
        ] {
            let prepared = preview.clone();
            buttons = buttons.child(
                Button::new(id)
                    .label(label)
                    .small()
                    .disabled(pending || preview.id.is_empty() || self.voice.pending())
                    .on_click(cx.listener(move |d, _, _, cx| {
                        if d.vm.chat.as_ref().and_then(|c| c.code_preview.as_ref())
                            == Some(&prepared)
                            && d.submitted_preview.as_ref() != Some(&prepared.id)
                            && !d
                                .composer
                                .as_ref()
                                .is_some_and(|e| e.input.read(cx).is_composing())
                        {
                            d.submitted_preview = Some(prepared.id.clone());
                            d.dispatch(code(Action::Run, &prepared.id, send), cx)
                        }
                    })),
            );
        }
        let host = if preview.device_name.is_empty() {
            &chat.device_id
        } else {
            &preview.device_name
        };
        col().flex_1().min_h_0().p_4().gap_3()
            .child(title(t("Review command", "预览命令")).text_lg())
            .child(col().flex_1().min_h_0().gap_2().id("command-review").overflow_y_scroll()
                .child(title(host.clone())).child(subtle(preview.cwd.clone()))
                .child(subtle(preview.language.clone())).child(literal(&preview.code)))
            .child(subtle(t("Check the host, folder and full command. Returning a result sends output and exit status to this conversation.",
                "请核对设备、工作目录和完整命令。回传会将输出和退出状态发送到当前会话。")))
            .child(buttons)
    }
    pub(super) fn run_history(&self, chat: &app::ChatView, cx: &Context<Self>) -> Div {
        let mut rows = col()
            .gap_2()
            .flex_1()
            .min_h_0()
            .id("recent-commands")
            .overflow_y_scroll();
        if !chat.code_error.is_empty() {
            rows = rows.child(subtle(chat.code_error.clone()).text_color(rgb(0xae4932)))
        }
        for (idx, record) in chat.code_runs.iter().enumerate() {
            let Some(run) = record.run.as_ref() else {
                continue;
            };
            let id = run.id.clone();
            let expanded = self.open_run.as_ref() == Some(&id);
            let status = match run.state.as_str() {
                "completed" => t("Completed", "已完成"),
                "running" => t("Running", "运行中"),
                "unavailable" => t("Unavailable", "不可用"),
                other => other,
            };
            let delivery = match record.delivery.as_str() {
                "ready" => t("Ready", "已就绪"),
                "sending" => t("Returning…", "回传中…"),
                "sent" => t("Returned", "已回传"),
                "unknown" => t("Delivery unknown", "回传状态未知"),
                "rejected" => t("Rejected", "回传被拒绝"),
                other => other,
            };
            let mut item = settings::card().child(
                row()
                    .child(title(status.to_owned()))
                    .child(subtle(delivery.to_owned()))
                    .child(
                        subtle(run.code.lines().next().unwrap_or_default().to_owned())
                            .truncate()
                            .flex_1(),
                    )
                    .child(
                        Button::new(("run-detail", idx))
                            .small()
                            .label(if expanded {
                                t("Collapse", "收起")
                            } else {
                                t("Details", "详细信息")
                            })
                            .on_click(cx.listener(move |d, _, _, cx| {
                                d.open_run = (!expanded).then(|| id.clone());
                                cx.notify()
                            })),
                    ),
            );
            if expanded {
                item = item
                    .child(subtle(run.cwd.clone()))
                    .child(literal(&run.code));
                if run.exit_known {
                    item = item.child(subtle(format!(
                        "{} {}",
                        t("Exit code", "退出码"),
                        run.exit_code
                    )));
                }
                if run.truncated {
                    item = item.child(subtle(t("Output truncated", "输出已截断")))
                }
                if !run.output.is_empty() {
                    item = item.child(literal(&run.output))
                }
                if !record.error.is_empty() {
                    item = item.child(subtle(record.error.clone()).text_color(rgb(0xae4932)))
                }
                if record.can_return {
                    let target = run.id.clone();
                    item = item.child(
                        row().justify_end().child(
                            Button::new(("return-run", idx))
                                .small()
                                .label(t("Return to conversation", "回传到会话"))
                                .on_click(cx.listener(move |d, _, _, cx| {
                                    if d.vm.chat.as_ref().is_some_and(|c| {
                                        c.code_runs.iter().any(|r| {
                                            r.can_return
                                                && r.run.as_ref().is_some_and(|r| r.id == target)
                                        })
                                    }) {
                                        d.dispatch(code(Action::Return, &target, false), cx)
                                    }
                                })),
                        ),
                    );
                }
            }
            rows = rows.child(item);
        }
        col()
            .flex_1()
            .min_h_0()
            .gap_2()
            .p_3()
            .child(
                row()
                    .child(title(t("Recent runs", "运行记录")).flex_1())
                    .child(action(
                        "refresh-runs",
                        t("Refresh", "刷新"),
                        code(Action::Refresh, "", false),
                        cx,
                    )),
            )
            .child(rows)
    }
}
