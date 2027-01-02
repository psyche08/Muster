use super::*;
use app::agent_catalog_action::Kind;
mod actions;
pub(super) use actions::{Menu, chat_button};

pub(super) struct Entry {
    label: String,
    detail: String,
    depth: u32,
    action: It,
    toggle: Option<(bool, It)>,
    heading: bool,
    menu: Option<actions::Target>,
}

fn catalog_action(kind: Kind, value: &str) -> It {
    It::AgentCatalogAction(app::AgentCatalogAction {
        kind: kind as i32,
        value: value.into(),
    })
}
impl Entry {
    fn heading(label: String, action: It) -> Self {
        Self {
            label,
            detail: String::new(),
            depth: 0,
            action,
            toggle: None,
            heading: true,
            menu: None,
        }
    }
}

pub(super) fn entries(agents: Option<&app::AgentsView>) -> Vec<Entry> {
    let mut out = vec![];
    let Some(agents) = agents else { return out };
    for section in &agents.sections {
        out.push(Entry::heading(
            format!(
                "{}  {}   {}",
                if section.expanded { "▾" } else { "▸" },
                section.title,
                section.count
            ),
            catalog_action(Kind::ToggleSection, &section.key),
        ));
        if !section.expanded {
            continue;
        }
        for item in &section.rows {
            let Some(session) = &item.session else {
                continue;
            };
            let detail = [
                &session.device_name,
                &item.source_label,
                &item.launch_label,
                &item.activity_hint,
            ]
            .into_iter()
            .filter(|s| !s.is_empty())
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" · ");
            out.push(Entry {
                label: session.title.clone(),
                detail: if !agents.query.is_empty() && !session.search_snippet.is_empty() {
                    format!("{} · {}", session.search_snippet, detail)
                } else {
                    detail
                },
                menu: actions::Target::row(item),
                depth: item.depth,
                heading: false,
                action: It::OpenAgent(app::OpenAgent {
                    session: session.id.clone(),
                    device_id: session.device_id.clone(),
                }),
                toggle: item
                    .expandable
                    .then(|| (item.expanded, catalog_action(Kind::ToggleFamily, &item.key))),
            });
        }
        if section.has_more && !section.loading_more {
            out.push(Entry::heading(
                t("Load more", "加载更多").into(),
                catalog_action(Kind::LoadMore, &section.key),
            ));
        }
    }
    if agents.search_has_more {
        out.push(Entry::heading(
            t("More results", "更多搜索结果").into(),
            catalog_action(Kind::SearchMore, &agents.query),
        ));
    }
    out
}

pub(super) fn sidebar() -> Div {
    col()
        .w(px(288.))
        .h_full()
        .flex_none()
        .bg(rgb(0xf6f9f9))
        .border_r_1()
        .border_color(rgb(LINE))
        .p_2()
        .gap_2()
}

impl Desktop {
    pub(super) fn search_sessions(&mut self, cx: &mut Context<Self>) {
        if !self.search.read(cx).is_composing() {
            self.dispatch(
                catalog_action(Kind::Search, &self.search.read(cx).value()),
                cx,
            )
        }
    }
    pub(super) fn device_filter(&self, id: &str, term: bool, cx: &Context<Self>) -> Div {
        let pick = |id: &str| if term { terminals(id) } else { agents(id) };
        let picker = self.vm.device_picker.as_ref();
        let label = picker
            .and_then(|p| p.devices.iter().find(|d| d.device_id == id))
            .map(|d| d.name.as_str())
            .unwrap_or(t("All devices", "全部设备"));
        let mut filter = col().gap_1().flex_none().child(
            Button::new("devices")
                .label(format!("{label}   ▾"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.picking = !this.picking;
                    cx.notify()
                })),
        );
        if self.picking {
            let mut devices = col()
                .id("picker")
                .max_h(px(175.))
                .overflow_y_scroll()
                .gap_1()
                .child(action(
                    "all-devices",
                    t("All devices", "全部设备"),
                    pick("*"),
                    cx,
                ));
            if let Some(p) = picker {
                for (i, d) in p.devices.iter().enumerate() {
                    devices = devices.child(
                        action(("device", i), d.name.clone(), pick(&d.device_id), cx)
                            .when(id == d.device_id, |b| b.primary()),
                    );
                }
            }
            filter = filter.child(devices);
        }
        filter
    }

    pub(super) fn directory(&self, cx: &Context<Self>) -> Div {
        let vm = &self.vm;
        if vm.workspace() == Screen::DesktopChats || vm.screen() == Screen::DesktopChats {
            let mut panel = sidebar().child(title(t("Chats", "聊天")));
            if let Some(chats) = &vm.desktop_chats {
                let mut choices = row().flex_wrap();
                for (i, choice) in chats.choices.iter().enumerate() {
                    choices = choices.child(
                        action(
                            ("provider", i),
                            choice.label.clone(),
                            It::OpenDesktopChats(app::OpenDesktopChats {
                                provider: choice.id.clone(),
                            }),
                            cx,
                        )
                        .when(choice.id == chats.provider, |b| b.primary()),
                    );
                }
                panel = panel
                    .child(choices)
                    .child(subtle(chats.device_name.clone()));
                if chats.loading {
                    panel = panel.child(subtle(t("Loading…", "正在加载…")))
                }
                if !chats.error.is_empty() {
                    panel = panel.child(subtle(chats.error.clone()))
                }
                if let Some(c) = &chats.catalog {
                    let mut list = col().id("chat-list").overflow_y_scroll().gap_1();
                    for (i, chat) in c.chats.iter().enumerate() {
                        list = list.child(
                            action(
                                ("chat", i),
                                chat.title.clone(),
                                It::DesktopChatOpen(app::DesktopChatOpen {
                                    chat: chat.id.clone(),
                                    desktop: false,
                                }),
                                cx,
                            )
                            .ghost(),
                        );
                    }
                    panel = panel.child(list)
                }
            }
            return panel;
        }
        let Some(a) = &vm.agents else {
            return sidebar().child(subtle(t("Loading…", "正在加载…")));
        };
        let mut panel = sidebar()
            .child(self.device_filter(&a.device_id, false, cx))
            .child(
                row()
                    .child(div().min_w_0().flex_1().child(Input::new(&self.search)))
                    .child(
                        Button::new("search")
                            .label(t("Find", "搜索"))
                            .small()
                            .on_click(cx.listener(|this, _, _, cx| this.search_sessions(cx))),
                    ),
            );
        if vm.screen() == Screen::Agents && a.new_session.is_some() && self.form.is_none() {
            panel = panel.child(self.new_button(cx));
        }
        if a.loading || a.searching {
            panel = panel.child(subtle(t("Loading…", "正在加载…")))
        }
        for text in a.errors.iter().chain(&a.search_notices) {
            panel = panel.child(subtle(text.clone()))
        }
        if self.catalog.is_empty() && !a.loading && !a.searching {
            panel = panel.child(subtle(t("No sessions found", "没有找到会话")));
        }
        panel.child(uniform_list("catalog",self.catalog.len(),cx.processor(|this,range:std::ops::Range<usize>,_,cx|{
            range.filter_map(|i|this.catalog.get(i).map(|entry|{
                let active=matches!(&entry.action,It::OpenAgent(open) if this.vm.chat.as_ref().is_some_and(|c|
                    c.device_id==open.device_id&&c.session.as_ref().is_some_and(|s|s.id==open.session)));
                let mut line=row().h(px(51.)).w_full().rounded_md().pl(px(8.+entry.depth.min(4) as f32*10.)).pr_2()
                    .when(active,|d|d.bg(rgb(0xdcefe9)));
                if let Some((expanded,it))=&entry.toggle{
                    line=line.child(action(("family",i),if *expanded{"▾"}else{"▸"},it.clone(),cx).ghost())
                }
                let intent=entry.action.clone();
                line.child(col().id(("entry",i)).flex_1().min_w_0().h_full().justify_center().cursor_pointer()
                    .hover(|s|s.bg(rgb(0xe6f1ee)))
                    .child(div().truncate().when(entry.heading,|s|s.font_weight(FontWeight::SEMIBOLD).text_color(rgb(ACCENT))).child(entry.label.clone()))
                    .when(!entry.detail.is_empty(),|s|s.child(subtle(entry.detail.clone()).truncate()))
                    .on_click(cx.listener(move|this,_,_,cx|this.dispatch(intent.clone(),cx))).test_support())
                    .when_some(entry.menu.as_ref(),|d,m|d.child(m.button(("row-actions",i),cx)))
            })).collect::<Vec<_>>()
        })).flex_1().min_h_0())
    }
}
