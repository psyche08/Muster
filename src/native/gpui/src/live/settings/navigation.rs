//! Keep navigation, search and keyboard selection on one capability-filtered list.
use super::*;

type Names = (&'static str, &'static str);

fn names(section: Section) -> Names {
    match section {
        Section::Members => ("Members", "网络成员"),
        Section::Access => ("Access", "访问权限"),
        Section::ThisDevice => ("This device", "本机信息"),
        Section::Integrations => ("Integrations", "系统集成"),
        Section::Displays => ("Displays", "显示器"),
        Section::SharedMacs => ("Shared Macs", "Mac 共享"),
        Section::FileProtection => ("File protection", "文件保护"),
        Section::LlmApi => ("Models & translation", "模型与翻译"),
        Section::Appearance => ("Conversations", "会话显示"),
        Section::ProviderRoutes => ("Provider routes", "模型路由"),
        _ => ("Overview", "概览"),
    }
}

pub(super) fn label(section: Section) -> &'static str {
    let (en, zh) = names(section);
    t(en, zh)
}

const GROUPS: &[(Names, &[Section])] = &[
    (
        ("Workspace", "工作区"),
        &[
            Section::General,
            Section::Appearance,
            Section::LlmApi,
            Section::ProviderRoutes,
        ],
    ),
    (("Network", "网络"), &[Section::Members, Section::Access]),
    (
        ("System", "系统"),
        &[
            Section::ThisDevice,
            Section::SharedMacs,
            Section::Displays,
            Section::Integrations,
            Section::FileProtection,
        ],
    ),
];

fn available(vm: &app::ViewModel, section: Section) -> bool {
    match section {
        Section::SharedMacs => vm.desk.as_ref().is_some_and(|d| d.supported),
        Section::Displays => vm.monitors.as_ref().is_some_and(|m| m.supported),
        Section::ProviderRoutes => vm.gateway.as_ref().is_some_and(|g| g.supported),
        Section::FileProtection => vm.file_guard.as_ref().is_some_and(|g| g.visible),
        _ => true,
    }
}

fn keywords(section: Section) -> &'static str {
    match section {
        Section::General => "IP report logs support general 反馈 报告 问题 日志 通用",
        Section::Appearance => "appearance chat 对话",
        Section::ProviderRoutes => {
            "API URL keys gateway model provider usage token 网关 模型 服务商 用量 密钥"
        }
        Section::Members => {
            "review invite join pair network mode basic advanced presence locked use 邀请 加入 审批 配对 访问模式 基础 高级 密钥 锁定使用 锁屏"
        }
        Section::Access => "permissions role presence 权限 角色 密钥",
        Section::ThisDevice => "version services key 版本 服务 密钥",
        Section::FileProtection => {
            "MSanta policy rules path import export audit block allow 策略 规则 路径 导入 导出 审计 拦截 允许"
        }
        Section::SharedMacs => {
            "desk keyboard mouse clipboard arrangement layout monitors permissions lock relay 键盘 鼠标 剪贴板 辅助功能 权限 排列 布局 联动锁屏 中继"
        }
        Section::Displays => "monitor brightness dim DDC/CI screen reconnect 显示器 亮度 屏幕 重连",
        _ => "",
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Item {
    group: Names,
    section: Section,
    topic: Option<Topic>,
    name: Names,
    rank: u8,
}

fn results(vm: &app::ViewModel, query: &str, orca: bool) -> Vec<Item> {
    let q = query.trim().to_lowercase();
    let matches = |s: &str| q.split_whitespace().all(|term| s.contains(term));
    let mut items = Vec::new();
    for &(group, sections) in GROUPS {
        for &section in sections {
            if !available(vm, section) {
                continue;
            }
            let name = names(section);
            let page = Item {
                group,
                section,
                name,
                topic: None,
                rank: 0,
            };
            if q.is_empty() || name.0.eq_ignore_ascii_case(&q) || name.1 == q {
                items.push(page);
                continue;
            }
            let scope = format!(
                "{} {} {} {} {}",
                group.0,
                group.1,
                name.0,
                name.1,
                keywords(section)
            )
            .to_lowercase();
            let mut fields = scope.clone();
            let before = items.len();
            for &(topic, name, aliases) in topics::entries(section) {
                if !topic.visible(vm, orca) {
                    continue;
                }
                let label = format!("{} {}", name.0, name.1).to_lowercase();
                let terms = format!("{label} {aliases}").to_lowercase();
                fields.push(' ');
                fields.push_str(&terms);
                // A page name alone shouldn't produce every control in the page.
                if !q.split_whitespace().any(|t| terms.contains(t))
                    || !matches(&format!("{scope} {terms}"))
                {
                    continue;
                }
                let rank = if name.0.eq_ignore_ascii_case(&q) || name.1 == q {
                    0
                } else if matches(&label) {
                    1
                } else if matches(&terms) {
                    2
                } else {
                    3
                };
                items.push(Item {
                    topic: Some(topic),
                    name,
                    rank,
                    ..page
                });
            }
            // Keep mixed queries spanning several cards, e.g. "ASR 翻译".
            if before == items.len() && matches(&fields) {
                items.push(Item {
                    rank: if matches(&format!("{} {}", name.0.to_lowercase(), name.1)) {
                        1
                    } else {
                        4
                    },
                    ..page
                });
            }
        }
    }
    items.sort_by_key(|item| item.rank);
    items
}

#[derive(Default)]
pub(in crate::live) struct Navigation {
    selected: Option<Item>,
    requested: Option<Item>,
    results: ScrollHandle,
    jump: Option<Jump>,
}

struct Jump {
    section: Section,
    topic: Topic,
    scroll: ScrollHandle,
    pending: Rc<std::cell::Cell<bool>>,
}

impl Navigation {
    pub(in crate::live) fn reset_results(&mut self) {
        self.selected = None;
        self.results.set_offset(Default::default());
    }

    pub(super) fn scroll(&self, section: Section) -> Option<&ScrollHandle> {
        self.jump
            .as_ref()
            .filter(|j| j.section == section)
            .map(|j| &j.scroll)
    }

    pub(super) fn mark(&self, topic: Topic, card: Div) -> Div {
        let Some(jump) = self.jump.as_ref().filter(|j| j.topic == topic) else {
            return card;
        };
        let pending = jump.pending.clone();
        let anchor = ScrollAnchor::for_handle(jump.scroll.clone());
        // A gateway card may arrive several projections later. Wait for its own
        // layout and scroll just once, so future daemon updates respect the user.
        col()
            .w_full()
            .flex_none()
            .child(
                card.border_color(rgb(ACCENT))
                    .id("matched-setting")
                    .anchor_scroll(Some(anchor.clone())),
            )
            .on_children_prepainted(move |_, w, cx| {
                if pending.replace(false) {
                    anchor.scroll_to(w, cx);
                    w.on_next_frame(|w, _| w.refresh());
                }
            })
    }
}

impl Desktop {
    // Apply the local destination only to the new SettingsTarget from AppCore,
    // including a second request for the page that is already on screen.
    pub(in crate::live) fn sync_settings_navigation(&mut self, vm: &app::ViewModel) {
        if vm.screen() == self.vm.screen() && vm.settings_section == self.vm.settings_section {
            return;
        }
        self.navigation.jump = None;
        let Some(item) = self.navigation.requested.take() else {
            return;
        };
        if vm.screen() != Screen::Settings
            || vm
                .settings_section
                .is_none_or(|s| s.section() != item.section)
        {
            return;
        }
        if item.section == Section::LlmApi {
            self.translation_settings =
                matches!(item.topic, Some(Topic::Engine | Topic::Directions));
        }
        match item.topic {
            Some(Topic::Work(page)) => self.work.open_page(page),
            Some(topic) => {
                self.navigation.jump = Some(Jump {
                    section: item.section,
                    topic,
                    scroll: ScrollHandle::new(),
                    pending: Rc::new(std::cell::Cell::new(true)),
                })
            }
            None => {}
        }
    }

    fn settings_matches(&self, cx: &App) -> Vec<Item> {
        results(
            &self.vm,
            &self.settings_search.read(cx).value(),
            self.orca_history_available(),
        )
    }

    pub(in crate::live) fn settings_key(
        &mut self,
        event: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.vm.screen(), Screen::Settings | Screen::Device)
            || self.session_menu.is_some()
        {
            return;
        }
        let key = &event.keystroke;
        let field = self.settings_search.read(cx);
        if field.is_composing() {
            return;
        }
        if key.key == "f" && key.modifiers == Modifiers::secondary_key(cx) {
            self.settings_search.update(cx, |field, cx| {
                field.focus(w, cx);
                field.select_all(w, cx);
            });
        } else if !field.focus_handle(cx).is_focused(w) || key.modifiers.modified() {
            return;
        } else if key.key == "escape" {
            if field.value().is_empty() {
                self.review_focus.focus(w, cx);
            } else {
                self.settings_search
                    .update(cx, |i, cx| i.set_value("", w, cx));
            }
        } else if matches!(key.key.as_str(), "up" | "down") && !field.value().trim().is_empty() {
            let items = self.settings_matches(cx);
            if items.is_empty() {
                return;
            }
            let current = items
                .iter()
                .position(|i| Some(*i) == self.navigation.selected)
                .unwrap_or(0);
            let index = if key.key == "up" {
                current.saturating_sub(1)
            } else {
                (current + 1).min(items.len() - 1)
            };
            self.navigation.selected = Some(items[index]);
            self.navigation.results.scroll_to_item(index);
        } else {
            return;
        }
        w.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }

    pub(in crate::live) fn open_settings_match(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.vm.screen(), Screen::Settings | Screen::Device)
            || self.settings_search.read(cx).value().trim().is_empty()
        {
            return;
        }
        let items = self.settings_matches(cx);
        if let Some(item) = self.navigation.selected.or_else(|| items.first().copied())
            && items.contains(&item)
        {
            self.open_section(item, w, cx);
        }
    }

    fn open_section(&mut self, item: Item, w: &mut Window, cx: &mut Context<Self>) {
        if !available(&self.vm, item.section)
            || item
                .topic
                .is_some_and(|topic| !topic.visible(&self.vm, self.orca_history_available()))
        {
            return;
        }
        self.navigation.requested = Some(item);
        self.settings_search
            .update(cx, |i, cx| i.set_value("", w, cx));
        self.review_focus.focus(w, cx);
        self.dispatch(setting(item.section), cx)
    }

    pub(super) fn settings_sidebar(&self, section: Section, cx: &Context<Self>) -> Div {
        let filtering = !self.settings_search.read(cx).value().trim().is_empty();
        let items = self.settings_matches(cx);
        let mut list = col()
            .flex_1()
            .min_h_0()
            .gap_1()
            .id(if filtering {
                "preference-results"
            } else {
                "preferences"
            })
            .when(filtering, |d| d.track_scroll(&self.navigation.results))
            .overflow_y_scroll();
        if items.is_empty() {
            list = list.child(subtle(t("No matching settings", "未找到相关设置")).mt_3());
        }
        let mut previous = None;
        let selected = self.navigation.selected.or_else(|| items.first().copied());
        for item in items {
            let section_id = item.section;
            let group = item.group;
            if !filtering && previous != Some(group) {
                list = list.child(subtle(t(group.0, group.1)).mt_3().mb_1().pl_2());
            }
            previous = Some(group);
            let active = if filtering {
                selected == Some(item)
            } else {
                item.section == section
            };
            let id = match item.topic {
                Some(topic) => format!("settings-{section_id:?}-{topic:?}"),
                None => format!("settings-{section_id:?}"),
            };
            let context = if item.topic.is_some() {
                label(section_id)
            } else {
                t(group.0, group.1)
            };
            list = list.child(
                div()
                    .id(id)
                    .flex_none()
                    .rounded_md()
                    .px_3()
                    .py_2()
                    .cursor_pointer()
                    .when(active, |s| {
                        s.bg(rgb(0xd8eee6))
                            .text_color(rgb(ACCENT))
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(!active, |s| s.hover(|s| s.bg(rgb(0xe5eeec))))
                    .child(
                        row()
                            .child(div().flex_1().min_w_0().child(t(item.name.0, item.name.1)))
                            .when(filtering && active, |r| r.child(subtle("↵"))),
                    )
                    .when(filtering, |s| s.child(subtle(context).text_xs()))
                    .on_click(cx.listener(move |d, _, w, cx| d.open_section(item, w, cx)))
                    .test_support(),
            );
        }
        col()
            .w(px(212.))
            .h_full()
            .flex_none()
            .bg(rgb(0xf1f6f5))
            .border_r_1()
            .border_color(rgb(LINE))
            .p_4()
            .gap_1()
            .child(
                row()
                    .mb_3()
                    .child(title(t("Settings", "设置")).text_xl().flex_1())
                    .when(filtering, |r| {
                        r.child(
                            Button::new("clear-settings-search")
                                .small()
                                .ghost()
                                .label(t("Clear", "清空"))
                                .on_click(cx.listener(|d, _, w, cx| {
                                    d.settings_search.update(cx, |field, cx| {
                                        field.set_value("", w, cx);
                                        field.focus(w, cx);
                                    })
                                })),
                        )
                    }),
            )
            .child(
                Input::new(&self.settings_search)
                    .small()
                    .accessibility_id("settings-query"),
            )
            .child(list)
            .child(
                subtle(if filtering {
                    t(
                        "↑ ↓ Select   ↵ Open   Esc Clear",
                        "↑ ↓ 选择　↵ 打开　Esc 清空",
                    )
                } else if cfg!(target_os = "macos") {
                    t("⌘ F to search", "⌘ F 搜索设置")
                } else {
                    t("Ctrl F to search", "Ctrl F 搜索设置")
                })
                .text_xs()
                .mt_2(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Section, app, results};

    #[test]
    fn settings_search_matches_either_language_and_visible_features_only() {
        let vm = app::ViewModel {
            self_: Some(Default::default()),
            ..Default::default()
        };
        let find = |query, orca| {
            results(&vm, query, orca)
                .into_iter()
                .map(|i| i.section)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            find("工作区  language", false),
            [Section::General, Section::LlmApi]
        );
        for query in ["English", "界面语言", "Overview"] {
            assert_eq!(find(query, false), [Section::General]);
        }
        assert_eq!(find("asr  翻译", false), [Section::LlmApi]);
        assert_eq!(find("草稿 译文", false), [Section::LlmApi]);
        assert_eq!(
            find("Apple translation", false).contains(&Section::LlmApi),
            cfg!(target_os = "macos")
        );
        assert_eq!(find("Access", false)[0], Section::Access);
        assert_eq!(find("系统  hardware", false), [Section::ThisDevice]);
        assert_eq!(find("Orca 历史", true), [Section::Access]);
        assert_eq!(find("翻译模型", false), [Section::LlmApi]);
        assert_eq!(find("语音", false), [Section::LlmApi, Section::LlmApi]);
        for query in [
            "检查更新",
            "屏幕录制",
            "浏览器访问",
            "本机应用控制",
            "本机服务",
            "Multica",
            "Orca",
            "DDC",
            "文件保护",
            "model routes",
            "clipboard",
            "missing",
        ] {
            assert!(find(query, false).is_empty(), "{query}");
        }
    }
}
