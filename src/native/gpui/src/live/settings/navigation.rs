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
        Section::General => {
            "IP relay report logs support update version notifications alerts display language English Chinese locale general 中继 反馈 报告 问题 日志 升级 更新 版本 通知 提醒 界面语言 简体中文 英文 跟随系统 通用"
        }
        Section::Appearance => {
            "appearance chat steps replies commands markdown source raw reasoning message types merge messages group headings template collapse expand 过程 命令 步骤 源码 原文 对话 思考 消息类型 合并消息 分组标题 组标题 格式 折叠 展开"
        }
        Section::LlmApi => {
            "AX Agent ASR TTS gateway model voice speech translation preferences engine glossary drafts replies bilingual direction 网关 语音识别 语音朗读 术语表 翻译偏好 翻译引擎 双语 原文 译文 草稿 回复 目标语言 跳过翻译"
        }
        Section::ProviderRoutes => {
            "API URL keys gateway model provider usage token 网关 模型 服务商 用量 密钥"
        }
        Section::Members => {
            "review invite join pair network mode basic advanced presence locked use 邀请 加入 审批 配对 访问模式 基础 高级 密钥 锁定使用 锁屏"
        }
        Section::Access => {
            "permissions role application control presence agent terminal desktop service network port tasks 权限 角色 应用 控制 密钥 智能体 终端 桌面 服务 网络 端口 任务"
        }
        Section::ThisDevice => {
            "version services locked use authentication touch id windows hello presence hardware signing key 版本 服务 锁定使用 锁屏 身份验证 硬件 密钥 签名 公钥"
        }
        Section::FileProtection => {
            "MSanta policy rules path import export audit block allow 策略 规则 路径 导入 导出 审计 拦截 允许"
        }
        Section::SharedMacs => {
            "desk keyboard mouse clipboard arrangement layout monitors permissions lock relay 键盘 鼠标 剪贴板 辅助功能 权限 排列 布局 联动锁屏 中继"
        }
        Section::Displays => "monitor brightness dim DDC/CI screen reconnect 显示器 亮度 屏幕 重连",
        Section::Integrations => {
            "Chrome browser extension AX Agent allowlist recovery apps endpoint accessibility screen Multica 浏览器 扩展 应用 白名单 恢复 截图 辅助功能 屏幕录制 容器"
        }
        _ => "",
    }
}

struct Item {
    group: Names,
    section: Section,
    rank: u8,
}

fn results(vm: &app::ViewModel, query: &str, orca: bool) -> Vec<Item> {
    let normalized = query.trim().to_lowercase();
    let mut items = Vec::new();
    for &(group, sections) in GROUPS {
        for &section in sections {
            if !available(vm, section) {
                continue;
            }
            let rank = if normalized.is_empty() {
                0
            } else {
                let (en, zh) = names(section);
                let name = en.to_lowercase();
                if name == normalized || zh == normalized {
                    0
                } else if name.contains(&normalized) || zh.contains(&normalized) {
                    1
                } else {
                    let extra = if section == Section::Access && orca {
                        "Orca CLI Codex Claude zsh separate history 独立历史 终端历史"
                    } else if section == Section::LlmApi && cfg!(target_os = "macos") {
                        "Apple system on-device 系统翻译 设备端 本机翻译"
                    } else {
                        ""
                    };
                    let fields = format!(
                        "{} {} {name} {zh} {} {extra}",
                        group.0,
                        group.1,
                        keywords(section)
                    )
                    .to_lowercase();
                    if !normalized
                        .split_whitespace()
                        .all(|term| fields.contains(term))
                    {
                        continue;
                    }
                    2
                }
            };
            items.push(Item {
                group,
                section,
                rank,
            });
        }
    }
    items.sort_by_key(|item| item.rank);
    items
}

impl Desktop {
    fn settings_matches(&self, cx: &App) -> Vec<Item> {
        results(
            &self.vm,
            &self.settings_search.read(cx).value(),
            self.orca_history_available(),
        )
    }

    pub(in crate::live) fn open_settings_match(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.vm.screen(), Screen::Settings | Screen::Device)
            || self.settings_search.read(cx).value().trim().is_empty()
        {
            return;
        }
        if let Some(first) = self.settings_matches(cx).first() {
            self.open_section(first.section, w, cx);
        }
    }

    fn open_section(&mut self, item: Section, w: &mut Window, cx: &mut Context<Self>) {
        if !available(&self.vm, item) {
            return;
        }
        if item == Section::Appearance {
            self.work.open_match(&self.settings_search.read(cx).value());
        }
        if item == Section::LlmApi && self.model_editor.is_none() && self.voice.editor.is_none() {
            self.translation_settings =
                super::translation::matches(&self.settings_search.read(cx).value());
        }
        self.settings_search
            .update(cx, |i, cx| i.set_value("", w, cx));
        self.review_focus.focus(w, cx);
        self.dispatch(setting(item), cx)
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
            .overflow_y_scroll();
        if items.is_empty() {
            list = list.child(subtle(t("No matching settings", "未找到相关设置")).mt_3());
        }
        let mut previous = None;
        for (
            index,
            Item {
                group,
                section: item,
                ..
            },
        ) in items.into_iter().enumerate()
        {
            if !filtering && previous != Some(group) {
                list = list.child(subtle(t(group.0, group.1)).mt_3().mb_1().pl_2());
            }
            previous = Some(group);
            let selected = item == section;
            list = list.child(
                div()
                    .id(format!("settings-{item:?}"))
                    .flex_none()
                    .rounded_md()
                    .px_3()
                    .py_2()
                    .cursor_pointer()
                    .when(selected, |s| {
                        s.bg(rgb(0xd8eee6))
                            .text_color(rgb(ACCENT))
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(!selected, |s| s.hover(|s| s.bg(rgb(0xe5eeec))))
                    .child(
                        row()
                            .child(div().flex_1().child(label(item)))
                            .when(filtering && index == 0, |r| r.child(subtle("↵"))),
                    )
                    .when(filtering, |s| {
                        s.child(subtle(t(group.0, group.1)).text_xs())
                    })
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
    }
}

#[cfg(test)]
mod tests {
    use super::{Section, app, results};

    #[test]
    fn settings_search_matches_either_language_and_visible_features_only() {
        let vm = app::ViewModel::default();
        let find = |query, orca| {
            results(&vm, query, orca)
                .into_iter()
                .map(|i| i.section)
                .collect::<Vec<_>>()
        };
        for query in ["工作区  language", "English", "界面语言", "Overview"] {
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
        for query in [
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
