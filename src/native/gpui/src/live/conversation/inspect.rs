//! Session-local tabs. Group membership, turn boundaries and durations come
//! directly from the current shared projection.
use super::*;
use gpui_kit::component::label::Label;
use muster_proto::v1::AgentSession;
use std::collections::HashMap;

#[derive(Clone, Copy, Default, PartialEq)]
enum Page {
    #[default]
    Conversation,
    Trace,
    Agents,
    Sessions,
}

#[derive(Default)]
pub(in crate::live) struct Inspection {
    page: Page,
    filter: Option<&'static str>,
    selected: Option<String>,
}
impl Inspection {
    pub(super) fn conversation(&self) -> bool {
        self.page == Page::Conversation
    }
    pub(super) fn update(&mut self, chat: &app::ChatView) {
        if self
            .selected
            .as_ref()
            .is_some_and(|id| !chat.trace.iter().any(|s| &s.id == id))
        {
            self.selected = None
        }
    }
}

impl Desktop {
    pub(super) fn tabs(&self, chat: &app::ChatView, cx: &Context<Self>) -> impl IntoElement {
        let mut tabs = row()
            .gap_1()
            .flex_none()
            .w_full()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(rgb(LINE));
        let session = chat.session.as_ref();
        for (id, page, label, count) in [
            ("tab-chat", Page::Conversation, t("Conversation", "会话"), 0),
            (
                "tab-trace",
                Page::Trace,
                t("Trace", "执行轨迹"),
                chat.trace.len(),
            ),
            (
                "tab-agents",
                Page::Agents,
                t("Subagents", "子智能体"),
                session.map_or(0, |s| s.subagents.len()),
            ),
            (
                "tab-sessions",
                Page::Sessions,
                t("Sessions", "关联会话"),
                session.map_or(0, |s| s.subsessions.len()),
            ),
        ] {
            let active = self.inspection.page == page && !self.show_runs;
            tabs = tabs.child(
                Button::new(id)
                    .small()
                    .ghost()
                    .label(if count == 0 {
                        label.to_owned()
                    } else {
                        format!("{label}  {count}")
                    })
                    .when(active, |b| b.bg(rgb(0xdcefe9)).text_color(rgb(ACCENT)))
                    .on_click(cx.listener(move |d, _, _, cx| {
                        d.inspection.page = page;
                        d.show_runs = false;
                        d.session_menu = None;
                        if page != Page::Conversation {
                            d.voice.blur()
                        }
                        cx.notify();
                    })),
            );
        }
        tabs.child(
            action(
                "session-shell",
                t("Terminal", "终端"),
                terminal::managed(app::session_terminal_action::Action::Start),
                cx,
            )
            .ghost()
            .disabled(
                !chat
                    .terminal
                    .as_ref()
                    .is_some_and(|t| t.available && !t.busy),
            ),
        )
        .child(div().flex_1())
        .child(self.rendering_toggle(cx))
        .id("session-tabs")
        .overflow_x_scroll()
    }

    pub(super) fn session_page(&self, chat: &app::ChatView, cx: &Context<Self>) -> Option<Div> {
        match self.inspection.page {
            Page::Conversation => None,
            Page::Trace => Some(self.trace(chat, cx)),
            Page::Agents | Page::Sessions => Some(self.related(chat, cx)),
        }
    }

    fn related(&self, chat: &app::ChatView, cx: &Context<Self>) -> Div {
        let mut list = col().gap_3().p_4().id("related-list").overflow_y_scroll();
        let mut index = 0usize;
        let mut add = |children: Vec<&AgentSession>, caption: &str| {
            if children.is_empty() {
                return None;
            }
            let mut group = col().gap_1().flex_none();
            if !caption.is_empty() {
                group = group.child(title(caption.to_owned()))
            }
            for child in children {
                let label = if child.title.is_empty() {
                    &child.id
                } else {
                    &child.title
                };
                let info = [
                    child.provider.as_str(),
                    child.relationship.as_str(),
                    status_label(&child.state),
                ]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
                let intent = It::OpenAgent(app::OpenAgent {
                    device_id: chat.device_id.clone(),
                    session: child.id.clone(),
                });
                group = group.child(
                    row()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(rgb(0xf4f8f7))
                        .child(
                            col()
                                .flex_1()
                                .min_w_0()
                                .child(title(label.clone()).truncate())
                                .child(subtle(info).truncate()),
                        )
                        .when(child.read_only, |r| r.child(subtle(t("Read only", "只读"))))
                        .child(action(
                            ("open-related", index),
                            t("Open", "打开"),
                            intent,
                            cx,
                        )),
                );
                index += 1;
            }
            Some(group)
        };
        let mut groups = Vec::new();
        if let Some(s) = &chat.session {
            if self.inspection.page == Page::Sessions {
                groups.push(add(s.subsessions.iter().collect(), ""));
            } else if chat.subagent_groups.is_empty() {
                groups.push(add(s.subagents.iter().collect(), ""));
            } else {
                let by_id: HashMap<_, _> = s.subagents.iter().map(|a| (&a.id, a)).collect();
                for group in &chat.subagent_groups {
                    let members = group
                        .session_ids
                        .iter()
                        .filter_map(|id| by_id.get(id).copied())
                        .collect();
                    groups.push(add(members, &group.title));
                }
            }
        }
        if index == 0 {
            list = list.child(subtle(if self.inspection.page == Page::Sessions {
                t("No related sessions", "暂无关联会话")
            } else {
                t("No subagents", "暂无子智能体")
            }));
        }
        col()
            .flex_1()
            .min_h_0()
            .child(list.children(groups.into_iter().flatten()))
    }

    fn trace(&self, chat: &app::ChatView, cx: &Context<Self>) -> Div {
        let mut panel = col().flex_1().min_h_0().gap_2().p_3();
        if chat.trace.is_empty() {
            return panel.child(subtle(t(
                "No execution records in this history.",
                "这段历史中没有执行记录。",
            )));
        }
        let mut filters = row().flex_wrap().flex_none();
        for (id, filter, label) in [
            ("all-spans", None, t("All", "全部")),
            ("turn-spans", Some("turn"), t("Turns", "轮次")),
            ("tool-spans", Some("tool"), t("Tools", "工具")),
            ("reasoning-spans", Some("reasoning"), t("Reasoning", "推理")),
            ("status-spans", Some("status"), t("Status", "状态")),
        ] {
            filters = filters.child(
                Button::new(id)
                    .small()
                    .label(label)
                    .when(self.inspection.filter == filter, |b| b.primary())
                    .on_click(cx.listener(move |d, _, _, cx| {
                        d.inspection.filter = filter;
                        d.inspection.selected = None;
                        cx.notify();
                    })),
            );
        }
        let mut turn = 0usize;
        let mut rows = Vec::new();
        for (i, s) in chat.trace.iter().enumerate() {
            if s.user_message {
                turn += 1
            }
            if self.inspection.filter.is_none_or(|f| f == s.kind) {
                rows.push((i, turn));
            }
        }
        panel =
            panel.child(filters.child(subtle(format!("{} / {}", rows.len(), chat.trace.len()))));
        if rows.is_empty() {
            return panel.child(subtle(t(
                "No records match this filter.",
                "没有符合筛选条件的记录。",
            )));
        }
        let selected = self.inspection.selected.as_deref();
        let focus = rows
            .iter()
            .find(|(i, _)| Some(chat.trace[*i].id.as_str()) == selected)
            .unwrap_or(&rows[0])
            .0;
        let active = &chat.trace[focus];
        let id = self.inspection.filter.unwrap_or("all");
        let ledger = uniform_list(
            format!("trace-{id}"),
            rows.len(),
            cx.processor(move |d, range: std::ops::Range<usize>, _, cx| {
                let Some(chat) = &d.vm.chat else {
                    return vec![];
                };
                range
                    .filter_map(|ix| {
                        let (i, turn) = *rows.get(ix)?;
                        let s = chat.trace.get(i)?;
                        let key = s.id.clone();
                        let label = if turn > 0 {
                            format!("#{turn}")
                        } else {
                            String::new()
                        };
                        Some(
                            row()
                                .w_full()
                                .h(px(38.))
                                .rounded_md()
                                .px_2()
                                .id(("span", ix))
                                .cursor_pointer()
                                .when(i == focus, |r| r.bg(rgb(0xdcefe9)))
                                .hover(|r| r.bg(rgb(0xe7f1ef)))
                                .child(subtle(label).w(px(42.)).flex_none())
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .when(s.user_message, |r| {
                                            r.font_weight(FontWeight::SEMIBOLD)
                                        })
                                        .child(s.title.clone()),
                                )
                                .child(
                                    subtle(status_label(&s.status).to_owned())
                                        .w(px(104.))
                                        .truncate()
                                        .flex_none(),
                                )
                                .child(subtle(duration(s)).w(px(76.)).flex_none().text_right())
                                .on_click(cx.listener(move |d, _, _, cx| {
                                    d.inspection.selected = Some(key.clone());
                                    cx.notify();
                                }))
                                .test_support(),
                        )
                    })
                    .collect()
            }),
        )
        .w_full()
        .flex_1()
        .min_h_0();
        let mut detail = col()
            .p_3()
            .gap_2()
            .rounded_lg()
            .bg(rgb(0xf3f7f7))
            .max_h(px(205.))
            .flex_none()
            .child(
                row()
                    .child(title(active.title.clone()).truncate().flex_1())
                    .child(subtle(status_label(&active.status).to_owned()))
                    .child(subtle(duration(active))),
            );
        if !active.detail.is_empty() {
            detail = detail.child(
                div()
                    .id(format!("span-detail-{}", active.id))
                    .overflow_y_scroll()
                    .child(
                        Label::new(active.detail.clone())
                            .id("trace-detail")
                            .selectable(true),
                    ),
            );
        }
        panel.child(ledger).child(detail)
    }
}

fn duration(s: &app::TraceSpan) -> String {
    if s.duration_known {
        format!("≈ {} {}", s.duration_seconds, t("s", "秒"))
    } else {
        String::new()
    }
}

pub(super) fn status_label(value: &str) -> &str {
    match value {
        "unknown" => "",
        "idle" => t("Idle", "空闲"),
        "running" => t("Running", "进行中"),
        "waiting_approval" => t("Awaiting approval", "等待批准"),
        "completed" => t("Completed", "已完成"),
        "ended" => t("Ended", "已结束"),
        "failed" => t("Failed", "失败"),
        "interrupted" => t("Interrupted", "已中断"),
        _ => value,
    }
}
