//! A transient reader over the page projected by AppCore. The search field
//! never shares its editor, focus or input bindings with the live terminal.
use super::*;
use app::{TerminalHistoryView as View, terminal_history_action::Action as Cmd};
use gpui_kit::component::label::Label;

pub(in crate::live) struct Reader {
    token: u64,
    pub(in crate::live) query: Entity<InputState>,
    scroll: UniformListScrollHandle,
}

fn command(token: u64, cmd: Cmd, query: String) -> It {
    It::TerminalHistory(app::TerminalHistoryAction {
        token,
        action: cmd as i32,
        query,
    })
}
pub(super) fn open(token: u64, cx: &Context<Desktop>) -> Button {
    action(
        "terminal-history",
        t("History", "历史记录"),
        command(token, Cmd::Open, String::new()),
        cx,
    )
}

impl Desktop {
    pub(super) fn sync_history(
        &mut self,
        vm: &app::ViewModel,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((token, h)) = vm
            .terminal
            .as_ref()
            .and_then(|v| Some((v.history_token, v.history.as_ref()?)))
        else {
            self.term.reader = None;
            return;
        };
        if self.term.reader.as_ref().is_none_or(|r| r.token != token) {
            self.term.selection = Default::default();
            self.term.confirm = None;
            let query = cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder(t("Search history", "搜索历史记录"))
                    .default_value(h.query.clone())
            });
            cx.subscribe_in(&query, w, move |d, field, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. })
                    && d.term.reader.as_ref().is_some_and(|r| r.query == *field)
                {
                    d.search_history(token, cx);
                }
            })
            .detach();
            self.term.reader = Some(Reader {
                token,
                query,
                scroll: Default::default(),
            });
        }
        // A live frame must not move the reader while a page is on screen.
        if self
            .vm
            .terminal
            .as_ref()
            .is_none_or(|v| v.history_token != token || v.history.as_ref() != Some(h))
            && let Some(reader) = &mut self.term.reader
        {
            reader.scroll = UniformListScrollHandle::default();
            if !h.can_next && h.query.is_empty() && !h.rows.is_empty() {
                reader
                    .scroll
                    .scroll_to_item(h.rows.len() - 1, ScrollStrategy::Center);
            }
        }
    }

    fn search_history(&mut self, token: u64, cx: &mut Context<Self>) {
        let Some(reader) = self.term.reader.as_ref().filter(|r| r.token == token) else {
            return;
        };
        let field = reader.query.read(cx);
        if !field.is_composing() {
            self.dispatch(command(token, Cmd::Search, field.value().to_string()), cx);
        }
    }

    pub(super) fn history_panel(&self, token: u64, h: &View, cx: &Context<Self>) -> Div {
        let cmd = |a| command(token, a, String::new());
        let header = row()
            .flex_none()
            .flex_wrap()
            .child(title(t("Terminal history", "终端历史记录")))
            .child(subtle(t("Read only", "只读")).flex_1())
            .child(
                action(
                    "history-refresh",
                    t("Refresh", "刷新"),
                    cmd(Cmd::Refresh),
                    cx,
                )
                .disabled(h.loading),
            )
            .child(
                action(
                    "history-close",
                    t("Back to live", "返回实时终端"),
                    cmd(Cmd::Close),
                    cx,
                )
                .primary(),
            );
        let mut panel = col()
            .h_full()
            .min_h_0()
            .flex_1()
            .min_w_0()
            .p_3()
            .gap_3()
            .child(header);
        if h.loading {
            return panel.child(subtle(t("Reading history…", "正在读取历史记录…")));
        }
        if !h.error.is_empty() {
            return panel.child(subtle(h.error.clone()).text_color(rgb(0xa23431)));
        }
        let Some(reader) = &self.term.reader else {
            return panel;
        };
        panel = panel.child(
            row()
                .flex_none()
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .child(Input::new(&reader.query).small()),
                )
                .child(
                    Button::new("history-search")
                        .label(t("Search", "搜索"))
                        .small()
                        .on_click(cx.listener(move |d, _, _, cx| d.search_history(token, cx))),
                )
                .child(
                    Button::new("history-clear")
                        .label(t("Clear", "清空"))
                        .small()
                        .on_click(cx.listener(move |d, _, w, cx| {
                            if let Some(r) = d.term.reader.as_ref().filter(|r| r.token == token) {
                                r.query.update(cx, |i, cx| i.set_value("", w, cx));
                                d.dispatch(command(token, Cmd::Search, String::new()), cx);
                            }
                        })),
                )
                .child(
                    Button::new("history-copy")
                        .label(t("Copy page", "复制本页"))
                        .small()
                        .disabled(h.rows.is_empty())
                        .on_click(cx.listener(move |d, _, _, cx| {
                            if let Some(page) =
                                d.vm.terminal
                                    .as_ref()
                                    .filter(|t| t.history_token == token)
                                    .and_then(|v| v.history.as_ref())
                                    .filter(|v| !v.rows.is_empty())
                            {
                                let text = page
                                    .rows
                                    .iter()
                                    .map(|r| r.text.as_str())
                                    .collect::<Vec<_>>()
                                    .join("\n");
                                cx.write_to_clipboard(ClipboardItem::new_string(text));
                            }
                        })),
                ),
        );
        if h.limited {
            panel = panel.child(subtle(t(
                "History was truncated to fit the snapshot limit.",
                "历史记录超出快照上限，部分内容已截断。",
            )));
        }
        if h.rows.is_empty() {
            return panel.child(subtle(if h.query.is_empty() {
                t("No history available", "暂无历史记录")
            } else {
                t("No matches", "没有匹配的历史记录")
            }));
        }
        let vm = self.vm.clone();
        let widest = h
            .rows
            .iter()
            .enumerate()
            .max_by_key(|(_, r)| r.text.len())
            .map(|(i, _)| i);
        let lines = uniform_list("history-lines", h.rows.len(), move |range, _, _| {
            let Some(page) = vm.terminal.as_ref().and_then(|v| v.history.as_ref()) else {
                return Vec::new();
            };
            range
                .filter_map(|i| {
                    page.rows.get(i).map(|item| {
                        let number = item.number as usize;
                        row()
                            .h(px(26.))
                            .px_2()
                            .font_family("monospace")
                            .text_sm()
                            .hover(|s| s.bg(rgb(0xe6f1ee)))
                            .child(subtle(item.number.to_string()).w(px(44.)).flex_none())
                            .child(
                                div().whitespace_nowrap().child(
                                    Label::new(item.text.clone())
                                        .id(("history-line", number))
                                        .selectable(true),
                                ),
                            )
                    })
                })
                .collect::<Vec<_>>()
        })
        .with_width_from_item(widest)
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .track_scroll(&reader.scroll)
        .flex_1()
        .min_h_0();
        let range = format!(
            "{}–{} / {} {}",
            h.offset + 1,
            h.offset + h.rows.len() as u32,
            h.matches,
            if h.query.is_empty() {
                t("lines", "行")
            } else {
                t("matches", "条匹配")
            }
        );
        let mut pager = row().flex_none().flex_wrap().child(subtle(range).flex_1());
        for (id, label, a, enabled) in [
            (
                "history-first",
                t("First", "首页"),
                Cmd::First,
                h.can_previous,
            ),
            (
                "history-prev",
                t("Previous", "上一页"),
                Cmd::Previous,
                h.can_previous,
            ),
            ("history-next", t("Next", "下一页"), Cmd::Next, h.can_next),
            ("history-last", t("Last", "末页"), Cmd::Last, h.can_next),
        ] {
            pager = pager.child(action(id, label, cmd(a), cx).disabled(!enabled));
        }
        panel
            .child(
                col()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .rounded_md()
                    .bg(rgb(0xf6f9fa))
                    .py_2()
                    .child(lines),
            )
            .child(pager)
    }
}
