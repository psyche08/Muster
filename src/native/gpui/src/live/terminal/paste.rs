//! Display the snapshot from AppCore as plain text. A decision only returns
//! its revision and the selected button. Never re-read the clipboard here.
use super::*;
use app::terminal_paste_action::{Decision, Edit};

fn intent(token: u64, edit: Edit) -> It {
    It::TerminalPasteAction(app::TerminalPasteAction {
        token,
        edit: Some(edit),
    })
}

impl Desktop {
    pub(super) fn paste_terminal(&mut self, cx: &mut Context<Self>) {
        if let Some(v) = &self.vm.terminal
            && v.can_paste
            && v.history_token != 0
            && !v.ended
            && v.history.is_none()
            && v.paste_review.is_none()
            && let Some(text) = cx.read_from_clipboard().and_then(|c| c.text())
            && !text.is_empty()
        {
            self.dispatch(intent(v.history_token, Edit::Prepare(text)), cx);
        }
    }
}

// Show invisible keystrokes explicitly, including a final newline. Virtualize
// rows so a clipboard containing many blank lines stays cheap to display.
fn preview(review: &app::TerminalPasteReview) -> impl IntoElement {
    let rows: Vec<_> = review
        .text
        .split_inclusive('\n')
        .map(|s| s.replace('\t', " ⇥ ").replace('\n', " ↵"))
        .collect();
    let widest = rows
        .iter()
        .enumerate()
        .max_by_key(|(_, s)| s.len())
        .map(|(i, _)| i);
    uniform_list(
        ("paste-lines", review.token as usize),
        rows.len(),
        move |range, _, _| {
            range
                .map(|i| {
                    row()
                        .h(px(27.))
                        .px_3()
                        .font_family("monospace")
                        .text_sm()
                        .child(subtle((i + 1).to_string()).w(px(54.)).flex_none())
                        .child(div().whitespace_nowrap().child(rows[i].clone()))
                })
                .collect::<Vec<_>>()
        },
    )
    .with_width_from_item(widest)
    .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
    .flex_1()
    .min_h_0()
}

pub(super) fn panel(
    term: &app::TerminalView,
    review: &app::TerminalPasteReview,
    cx: &Context<Desktop>,
) -> Div {
    let decide = |d: Decision| intent(review.token, Edit::Decide(d as i32));
    let note = if review.bracketed_paste {
        t(
            "The program requested bracketed paste. Check the text before sending.",
            "程序已请求括号粘贴。请核对下方内容再发送。",
        )
    } else {
        t(
            "Line breaks send Enter and can run commands. Tabs may trigger completion.",
            "换行会发送回车，可能直接执行命令。制表符可能触发自动补全。",
        )
    };
    let mut actions = row()
        .flex_wrap()
        .flex_none()
        .child(action(
            "paste-cancel",
            t("Cancel", "取消"),
            decide(Decision::Cancel),
            cx,
        ))
        .child(div().flex_1());
    if review.trailing_return {
        actions = actions.child(action(
            "paste-trim",
            t("Omit trailing returns", "去掉末尾回车并粘贴"),
            decide(Decision::OmitTrailingReturns),
            cx,
        ));
    }
    actions = actions.child(action(
        "paste-confirm",
        t("Paste as shown", "按预览粘贴"),
        decide(Decision::Paste),
        cx,
    ));
    col()
        .h_full()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .p_4()
        .gap_3()
        .child(title(t("Review terminal paste", "确认粘贴到终端")))
        .child(subtle(format!("{}   ·   {}", term.device_id, term.session)).truncate())
        .when(review.mode_changed, |p| {
            p.child(
                title(t(
                    "Paste mode changed. Review again.",
                    "粘贴模式已改变，请重新核对。",
                ))
                .text_color(rgb(0xa23431)),
            )
        })
        .child(
            div()
                .rounded_md()
                .p_3()
                .text_sm()
                .bg(rgb(if review.bracketed_paste {
                    0xe6f1ee
                } else {
                    0xfff3df
                }))
                .child(note),
        )
        .child(subtle(format!(
            "↵  {}  {}     ⇥  {}  {}",
            review.returns,
            t("returns", "个回车"),
            review.tabs,
            t("tabs", "个制表符")
        )))
        .child(
            col()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .rounded_md()
                .bg(rgb(0xf6f9fa))
                .py_2()
                .child(preview(review)),
        )
        .child(actions)
}
