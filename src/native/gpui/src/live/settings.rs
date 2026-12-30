use super::*;
use app::work_display::Style;
use muster_proto::v1::LlmConfig;

pub(super) fn card() -> Div {
    col()
        .w_full()
        .flex_none()
        .bg(rgb(0xffffff))
        .border_1()
        .border_color(rgb(LINE))
        .rounded_lg()
        .px_4()
        .py_2()
        .gap_1()
}
fn field(label: &str, value: &str) -> Div {
    row()
        .w_full()
        .py_2()
        .child(subtle(label.to_owned()).w(px(115.)).flex_none())
        .child(div().min_w_0().flex_1().child(if value.is_empty() {
            "—".to_string()
        } else {
            value.to_owned()
        }))
}
fn label(section: Section) -> &'static str {
    match section {
        Section::Members => t("Members", "网络成员"),
        Section::Access => t("Access", "访问权限"),
        Section::ThisDevice => t("This device", "本机信息"),
        Section::Integrations => t("Integrations", "系统集成"),
        Section::Displays => t("Displays", "显示器"),
        Section::SharedMacs => t("Shared Macs", "Mac 共享"),
        Section::FileProtection => t("File protection", "文件保护"),
        Section::LlmApi => t("Models & translation", "模型与翻译"),
        Section::Appearance => t("Conversations", "会话显示"),
        Section::ProviderRoutes => t("Provider routes", "模型路由"),
        _ => t("Overview", "概览"),
    }
}
fn description(section: Section) -> &'static str {
    match section {
        Section::Members => t(
            "Select a member to see its services and access.",
            "选择成员，查看它提供的服务和访问权限。",
        ),
        Section::ThisDevice => t(
            "Device and service information from musterd.",
            "由本机 musterd 提供的设备和服务信息。",
        ),
        Section::Access => t(
            "Choose what this device shares and review individual members’ permissions.",
            "设置本机对外提供的服务，或选择成员核对权限。",
        ),
        Section::Integrations => t(
            "Manage local integrations and system permissions.",
            "管理本机集成服务，检查系统权限并按需授权。",
        ),
        Section::Displays => t(
            "Adjust brightness and manage displays connected to this Mac.",
            "调节亮度，管理连接到这台 Mac 的显示器。",
        ),
        Section::SharedMacs => t(
            "Share your keyboard, mouse and clipboard with selected Macs.",
            "在选定的 Mac 之间共享键盘、鼠标和剪贴板。",
        ),
        Section::ProviderRoutes => t(
            "Manage providers, route priority and recent usage.",
            "管理模型服务商、路由顺序和近期用量。",
        ),
        Section::FileProtection => t(
            "Choose the paths, operations and programs a policy covers.",
            "设置策略适用的文件路径、操作和程序。",
        ),
        Section::LlmApi => t(
            "Choose a gateway and a model for each task.",
            "每项任务可以独立选择网关和模型。",
        ),
        Section::Appearance => t(
            "Choose how much activity to show during and after a reply.",
            "分别设置回复过程中和完成后显示哪些步骤。",
        ),
        _ => t(
            "Your device, network and frequently used settings.",
            "查看本机与网络状态，快速进入常用设置。",
        ),
    }
}

#[derive(Clone, Copy)]
enum Purpose {
    Ax,
    Translate,
    Listen,
    Speak,
}
impl Purpose {
    fn fields(self, c: &LlmConfig) -> (&String, &String) {
        match self {
            Self::Ax => (&c.ax_gateway, &c.ax_model),
            Self::Translate => (&c.translation_gateway, &c.translation_model),
            Self::Listen => (&c.asr_gateway, &c.asr_model),
            Self::Speak => (&c.tts_gateway, &c.tts_model),
        }
    }
    fn change(self, c: &mut LlmConfig, gateway: String, model: String) {
        let (g, m) = match self {
            Self::Ax => (&mut c.ax_gateway, &mut c.ax_model),
            Self::Translate => (&mut c.translation_gateway, &mut c.translation_model),
            Self::Listen => (&mut c.asr_gateway, &mut c.asr_model),
            Self::Speak => (&mut c.tts_gateway, &mut c.tts_model),
        };
        *g = gateway;
        *m = model;
    }
}
const PURPOSES: [Purpose; 4] = [
    Purpose::Ax,
    Purpose::Translate,
    Purpose::Listen,
    Purpose::Speak,
];
fn purpose_label(p: Purpose) -> &'static str {
    match p {
        Purpose::Ax => "AX Agent",
        Purpose::Translate => t("Translation", "翻译"),
        Purpose::Listen => t("Speech recognition", "语音识别"),
        Purpose::Speak => t("Read aloud", "语音朗读"),
    }
}

pub(super) struct ModelEditor {
    revision: String,
    ax_api_key_header: bool,
    purpose: Purpose,
    gateway: String,
    model: Entity<InputState>,
    voice: Option<Entity<InputState>>,
}

fn gateway_label(c: &LlmConfig, purpose: Purpose) -> &str {
    let (gateway, _) = purpose.fields(c);
    c.gateways
        .iter()
        .find(|g| g.id == *gateway)
        .map(|g| g.name.as_str())
        .or_else(|| {
            c.routes
                .iter()
                .find(|r| r.id == *gateway)
                .map(|r| r.name.as_str())
        })
        .unwrap_or_else(|| {
            if !gateway.is_empty() {
                gateway.as_str()
            } else if matches!(purpose, Purpose::Ax) {
                t("Custom endpoint", "自定义端点")
            } else {
                t("Default", "默认")
            }
        })
}

pub(super) fn ax_route(c: &LlmConfig) -> String {
    let name = gateway_label(c, Purpose::Ax);
    if c.ax_gateway.is_empty() || c.ax_model.is_empty() {
        name.to_owned()
    } else {
        format!("{name}  ·  {}", c.ax_model)
    }
}

impl Desktop {
    pub(super) fn settings(&self, cx: &Context<Self>) -> Div {
        let vm = &self.vm;
        let section = if vm.screen() == Screen::Device {
            Section::Access
        } else {
            vm.settings_section
                .as_ref()
                .map(|s| s.section())
                .filter(|s| *s != Section::Unspecified)
                .unwrap_or(Section::General)
        };
        let query = self.settings_search.read(cx).value().trim().to_lowercase();
        let mut found = false;
        let mut nav = col()
            .w(px(212.))
            .h_full()
            .flex_none()
            .bg(rgb(0xf1f6f5))
            .border_r_1()
            .border_color(rgb(LINE))
            .p_4()
            .gap_1()
            .child(title(t("Settings", "设置")).text_xl().mb_3())
            .child(Input::new(&self.settings_search).small())
            .id("preferences")
            .overflow_y_scroll();
        for (group, sections) in [
            (
                t("Workspace", "工作区"),
                &[
                    Section::General,
                    Section::Appearance,
                    Section::LlmApi,
                    Section::ProviderRoutes,
                ][..],
            ),
            (
                t("Network", "网络"),
                &[Section::Members, Section::Access][..],
            ),
            (
                t("System", "系统"),
                &[
                    Section::ThisDevice,
                    Section::SharedMacs,
                    Section::Displays,
                    Section::Integrations,
                    Section::FileProtection,
                ][..],
            ),
        ] {
            let mut first = true;
            for &item in sections {
                if item == Section::SharedMacs && !vm.desk.as_ref().is_some_and(|d| d.supported) {
                    continue;
                }
                if item == Section::Displays && !vm.monitors.as_ref().is_some_and(|m| m.supported) {
                    continue;
                }
                if item == Section::ProviderRoutes
                    && !vm.gateway.as_ref().is_some_and(|g| g.supported)
                {
                    continue;
                }
                if item == Section::FileProtection
                    && !vm.file_guard.as_ref().is_some_and(|g| g.visible)
                {
                    continue;
                }
                if !query.is_empty() {
                    let extra = match item {
                        Section::LlmApi => {
                            "AX Agent ASR TTS gateway voice translation 网关 语音 朗读 翻译"
                        }
                        Section::Appearance => {
                            "steps replies commands markdown source raw 过程 命令 步骤 源码 原文"
                        }
                        Section::General => {
                            "IP relay report logs support updates version notifications alerts 中继 反馈 报告 问题 日志 升级 更新 版本 通知 提醒"
                        }
                        Section::ProviderRoutes => {
                            "API URL keys gateway provider usage token 网关 模型 服务商 用量 密钥"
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
                        Section::Displays => {
                            "monitor brightness dim DDC/CI screen reconnect 显示器 亮度 屏幕 重连"
                        }
                        Section::Integrations => {
                            "Chrome browser extension AX Agent allowlist recovery apps endpoint accessibility screen Multica 浏览器 扩展 应用 白名单 恢复 截图 辅助功能 屏幕录制 容器"
                        }
                        _ => "",
                    };
                    if !format!("{} {} {extra}", group, label(item))
                        .to_lowercase()
                        .contains(&query)
                    {
                        continue;
                    }
                }
                if first {
                    nav = nav.child(subtle(group).mt_3().mb_1().pl_2());
                    found = true;
                    first = false;
                }
                let selected = item == section;
                nav = nav.child(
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
                        .child(label(item))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.dispatch(setting(item), cx)),
                        )
                        .test_support(),
                );
            }
        }
        if !found {
            nav = nav.child(subtle(t("No matching settings", "未找到相关设置")).mt_3());
        }
        let mut content = col()
            .w_full()
            .max_w(px(790.))
            .gap_3()
            .pb_6()
            .child(
                row()
                    .child(title(label(section)).text_2xl().flex_1())
                    .when(section == Section::General, |r| {
                        r.child(super::report::entry(cx))
                    }),
            )
            .child(subtle(description(section)).mb_2());
        let readonly = t("No information available", "暂无信息");
        if let Some(editor) = self.receiver_editor(cx) {
            content = content.child(editor);
        } else if let Some(editor) = &self.network.editor {
            content = content.child(editor.render(self, cx));
        } else if let Some(review) = &self.network.review {
            content = content.child(review.render(self, cx));
        } else if let Some(panel) = &self.ax_panel {
            content = content.child(panel.render(self, cx));
        } else {
            match section {
                Section::Appearance => content = content.child(self.appearance(cx)),
                Section::Displays => content = content.child(self.display_settings(cx)),
                Section::SharedMacs => content = content.child(self.desk_settings(cx)),
                Section::Members => {
                    if let Some(view) = vm.desk.as_ref().filter(|d| d.supported)
                        && let Some(manage) = &view.manage
                    {
                        content = content.child(
                            card().child(
                                row()
                                    .child(
                                        title(if view.members_tile.is_empty() {
                                            label(Section::SharedMacs).to_owned()
                                        } else {
                                            view.members_tile.clone()
                                        })
                                        .flex_1(),
                                    )
                                    .child(
                                        action(
                                            "manage-shared-macs",
                                            manage.label.clone(),
                                            It::MenuAction(app::MenuAction {
                                                row_key: view.key.clone(),
                                                action_id: manage.id.clone(),
                                                ..Default::default()
                                            }),
                                            cx,
                                        )
                                        .disabled(!manage.enabled),
                                    ),
                            ),
                        );
                    }
                    if let Some(mode) = vm.network.as_ref().and_then(|n| self.network_mode(n, cx)) {
                        content = content.child(mode);
                    }
                    content = content.child(self.invitations(cx));
                    if let Some(network) = &vm.network {
                        for (i, m) in network.members.iter().enumerate() {
                            let member = card().child(
                                row()
                                    .py_1()
                                    .child(
                                        col()
                                            .flex_1()
                                            .min_w_0()
                                            .child(title(m.name.clone()).truncate())
                                            .child(subtle(format!(
                                                "{}   {}   {}",
                                                m.role, m.vip, m.link
                                            ))),
                                    )
                                    .child(action(
                                        ("member", i),
                                        t("Details", "详情"),
                                        It::SelectDevice(app::SelectDevice {
                                            device_id: m.device_id.clone(),
                                        }),
                                        cx,
                                    )),
                            );
                            #[cfg(any(target_os = "macos", windows))]
                            let member = member.children(self.lease_control(network, m, cx));
                            content = content.child(member);
                        }
                    }
                }
                Section::Access => {
                    if vm.screen() != Screen::Device {
                        if let Some(services) = self.receiver_services(cx) {
                            content = content.child(services);
                        }
                        if let Some(apps) = self.application_access(cx) {
                            content = content.child(apps);
                        }
                        content = content.child(
                            card().child(
                                row()
                                    .py_2()
                                    .child(title(t("Device access", "设备访问")).flex_1())
                                    .child(action(
                                        "view-members",
                                        t("Choose member", "选择成员"),
                                        setting(Section::Members),
                                        cx,
                                    )),
                            ),
                        );
                    } else {
                        let device = &vm.selected_device;
                        if let Some(m) = vm
                            .network
                            .iter()
                            .flat_map(|n| &n.members)
                            .find(|m| m.device_id == *device || device.is_empty() && m.is_self)
                        {
                            content = content.child(
                                card()
                                    .child(title(m.name.clone()))
                                    .child(field(t("Connection", "连接"), &m.link))
                                    .child(field(t("Address", "地址"), &m.vip))
                                    .child(field(t("Version", "版本"), &m.version))
                                    .child(field(t("Fingerprint", "设备指纹"), &m.fingerprint))
                                    .when(
                                        vm.device_actions
                                            .as_ref()
                                            .is_some_and(|a| a.can_view_desktop),
                                        |c| {
                                            c.child(action(
                                                "member-remote",
                                                t("Remote desktop", "远程桌面"),
                                                super::remote::open(&m.device_id),
                                                cx,
                                            ))
                                        },
                                    )
                                    .child(self.member_actions(m, cx)),
                            );
                            if let Some(enrolled) =
                                vm.device_actions.as_ref().and_then(|a| a.presence_enrolled)
                            {
                                content = content.child(self.presence_controls(m, enrolled, cx));
                            }
                        }
                        if vm.selected_device_has_services {
                            content = content.child(
                                row()
                                    .child(action(
                                        "member-agents",
                                        t("Agents", "智能体"),
                                        agents(device),
                                        cx,
                                    ))
                                    .child(action(
                                        "member-terminals",
                                        t("Terminals", "Terminal"),
                                        terminals(device),
                                        cx,
                                    ))
                                    .child(super::browser::entry(device, cx)),
                            );
                        }
                    }
                    if vm.screen() == Screen::Device
                        && vm.device_actions.as_ref().is_some_and(|a| a.show_access)
                        && let Some(access) = &vm.device_access
                    {
                        for item in &access.sections {
                            content = content.child(
                                card()
                                    .child(title(item.title.clone()))
                                    .child(subtle(item.summary.clone()))
                                    .child(subtle(item.footer.clone())),
                            );
                        }
                    }
                }
                Section::Integrations => {
                    if let Some(local) = vm.self_.as_ref().filter(|_| vm.local_device_has_services)
                    {
                        content = content.child(super::browser::settings(&local.device_id, cx));
                    }
                    if let Some(ax) = self.ax_settings(cx) {
                        content = content.child(ax);
                    }
                    if let Some(m) = vm.multica.as_ref().filter(|m| m.supported) {
                        content = content.child(self.task_settings(m, cx));
                    }
                    if let Some(setup) = &vm.desktop_setup {
                        let state = |ready| {
                            if ready {
                                t("Ready", "已就绪")
                            } else {
                                t("Not ready", "未就绪")
                            }
                        };
                        content = content.child(
                            card()
                                .child(field(
                                    t("Accessibility", "辅助功能"),
                                    state(setup.accessibility_ready),
                                ))
                                .child(field(
                                    t("Screen capture", "屏幕录制"),
                                    state(setup.screen_recording_ready),
                                ))
                                .child(field(t("Plugin", "插件"), &setup.plugin_message))
                                .child(subtle(setup.screen_recording_message.clone()))
                                .child(subtle(setup.error.clone()))
                                .child(
                                    row()
                                        .flex_wrap()
                                        .when(!setup.accessibility_ready, |r| {
                                            r.child(action(
                                                "request-accessibility",
                                                t("Request Accessibility", "申请辅助功能权限"),
                                                It::RequestAccessibility(Default::default()),
                                                cx,
                                            ))
                                        })
                                        .when(!setup.screen_recording_ready, |r| {
                                            r.child(action(
                                                "request-screen",
                                                t("Request Screen Recording", "申请屏幕录制权限"),
                                                It::RequestScreenRecording(Default::default()),
                                                cx,
                                            ))
                                        })
                                        .child(
                                            action(
                                                "setup-check",
                                                t("Check again", "重新检查"),
                                                It::DesktopSetupAction(app::DesktopSetupAction {
                                                    action: app::desktop_setup_action::Action::Check
                                                        as i32,
                                                }),
                                                cx,
                                            )
                                            .disabled(setup.checking),
                                        ),
                                ),
                        );
                    } else {
                        content = content.child(subtle(readonly))
                    }
                }
                Section::FileProtection => {
                    if let Some(guard) = vm.file_guard.as_ref().filter(|g| g.visible) {
                        content = content.child(self.protection_page(guard, cx));
                    }
                }
                Section::ProviderRoutes => content = content.child(self.gateways(cx)),
                Section::LlmApi => content = content.child(self.models(cx)),
                _ => {
                    if let Some(device) = &vm.self_ {
                        let mut info = card().child(
                            row()
                                .py_2()
                                .child(
                                    col()
                                        .flex_1()
                                        .min_w_0()
                                        .child(title(device.name.clone()).text_lg().truncate())
                                        .child(subtle(format!(
                                            "{}  ·  musterd {}",
                                            device.platform, device.version
                                        ))),
                                )
                                .when(section == Section::General, |s| {
                                    s.child(action(
                                        "about",
                                        t("Details", "详情"),
                                        setting(Section::ThisDevice),
                                        cx,
                                    ))
                                }),
                        );
                        if let Some(state) = &device.state {
                            info = info
                                .child(field(t("Virtual address", "虚拟地址"), &state.vip))
                                .child(field(
                                    t("Relay", "中继状态"),
                                    match state.relay.as_str() {
                                        "registered" => t("Registered", "已注册"),
                                        "connecting" => t("Connecting…", "连接中…"),
                                        "unconfigured" => t("Not configured", "未配置"),
                                        _ => &state.relay,
                                    },
                                ));
                        }
                        if section == Section::ThisDevice {
                            info = info
                                .child(field(t("Build", "构建版本"), &device.commit))
                                .child(field(t("Key storage", "密钥存储"), &device.key_label))
                                .child(field(t("Services", "服务"), &device.services.join(" · ")));
                        }
                        content = content.child(info);
                        if section == Section::ThisDevice {
                            content = content.child(self.presence_card(cx));
                        }
                        #[cfg(any(target_os = "macos", windows))]
                        if section == Section::ThisDevice {
                            content = content.child(self.lease_preference(device, cx));
                        }
                    }
                    if section == Section::General {
                        content = content.child(self.notification_card(cx));
                        if let Some(updates) = &vm.desktop_update {
                            content = content.child(self.update_card(updates, cx));
                        }
                        if let Some(net) = &vm.network {
                            content = content.child(
                                card()
                                    .child(
                                        row()
                                            .py_2()
                                            .child(title(net.name.clone()).flex_1().truncate())
                                            .child(action(
                                                "network-members",
                                                format!(
                                                    "{} ({})",
                                                    label(Section::Members),
                                                    net.members.len()
                                                ),
                                                setting(Section::Members),
                                                cx,
                                            )),
                                    )
                                    .child(field(t("Network range", "虚拟网段"), &net.vnet_cidr))
                                    .child(self.relay(cx)),
                            );
                        }
                        for item in [Section::Appearance, Section::LlmApi] {
                            content = content.child(
                                card().child(
                                    row()
                                        .py_2()
                                        .child(
                                            col()
                                                .flex_1()
                                                .gap_1()
                                                .child(title(label(item)))
                                                .child(subtle(description(item))),
                                        )
                                        .child(
                                            action(
                                                format!("go-{item:?}"),
                                                t("Configure", "配置"),
                                                setting(item),
                                                cx,
                                            )
                                            .ghost(),
                                        ),
                                ),
                            );
                        }
                    }
                }
            }
        }
        row().gap_0().size_full().child(nav).child(
            div()
                .id(format!(
                    "section-{section:?}-{:?}-{}",
                    vm.receiver
                        .as_ref()
                        .and_then(|v| v.draft.map(|_| v.reviewing)),
                    self.network.editor.is_some()
                        || self.network.review.is_some()
                        || self.gateway_editor.is_some()
                        || self.ax_panel.is_some()
                        || self.displays.review.is_some()
                        || self.desk.review.is_some()
                        || (section == Section::SharedMacs
                            && vm.desk.as_ref().is_some_and(|d| d.draft.is_some()))
                        || self.voice.editor.is_some()
                        || (section == Section::FileProtection && self.protection.editing())
                ))
                .flex()
                .justify_center()
                .h_full()
                .flex_1()
                .min_w_0()
                .overflow_y_scroll()
                .bg(rgb(0xfafcfb))
                .p_6()
                .child(content.flex_none().max_w_full()),
        )
    }
    fn appearance(&self, cx: &Context<Self>) -> Div {
        let mut group = col().gap_3().child(card().child(row().py_1()
            .child(col().gap_1().flex_1()
                .child(title(t("Message source","查看消息源码")))
                .child(subtle(t("Show selectable Markdown in this window. Turn off to restore formatting.",
                    "在当前窗口显示可选中的 Markdown 源码，关闭后恢复排版。"))))
            .child(self.rendering_toggle(cx))));
        if let Some(view) = &self.vm.work_display {
            for (completed, current, heading) in [
                (false, view.working(), t("While working", "进行中")),
                (true, view.worked(), t("When complete", "完成后")),
            ] {
                let mut choices = row().flex_wrap().py_2();
                for (style, text) in [
                    (Style::CollapseCommands, t("Compact commands", "折叠命令")),
                    (Style::ShowAll, t("All steps", "全部步骤")),
                    (Style::FinalOnly, t("Final reply", "仅最终回复")),
                    (Style::Issues, t("Issues", "问题")),
                    (
                        if completed {
                            Style::OneLine
                        } else {
                            Style::LatestStep
                        },
                        if completed {
                            t("One line", "一行摘要")
                        } else {
                            t("Latest step", "最新步骤")
                        },
                    ),
                    (
                        if completed {
                            Style::ChangesAndChecks
                        } else {
                            Style::StepList
                        },
                        if completed {
                            t("Changes & checks", "更改与检查")
                        } else {
                            t("Step list", "步骤列表")
                        },
                    ),
                ] {
                    choices = choices.child(
                        action(
                            format!("style-{completed}-{style:?}"),
                            text,
                            It::SetWorkDisplay(app::SetWorkDisplay {
                                completed,
                                style: style as i32,
                                ..Default::default()
                            }),
                            cx,
                        )
                        .when(current == style, |b| b.primary()),
                    );
                }
                group = group.child(card().child(title(heading).mt_2()).child(choices));
            }
        }
        group
    }

    fn models(&self, cx: &Context<Self>) -> Div {
        let mut body = col().gap_3();
        let local = self.vm.voice_input.as_ref().filter(|s| s.supported);
        if let Some(s) = local
            && (self.vm.gateway.as_ref().is_none_or(|g| g.config.is_none())
                || self.voice.editor.is_some())
        {
            body = body.child(self.asr_card(s, cx));
            if self.voice.editor.is_some() {
                return body;
            }
        }
        if let Some(g) = &self.vm.gateway {
            if !g.error.is_empty() {
                body = body.child(subtle(g.error.clone()))
            }
            if let Some(c) = &g.config {
                if g.supported {
                    body = body.child(
                        row()
                            .justify_end()
                            .when(
                                self.vm.ax_agent.as_ref().is_some_and(|a| a.supported),
                                |r| {
                                    r.child(
                                        action(
                                            "ax-permissions",
                                            t("AX Agent access", "AX Agent 访问范围"),
                                            setting(Section::Integrations),
                                            cx,
                                        )
                                        .disabled(self.model_editor.is_some()),
                                    )
                                },
                            )
                            .child(
                                action(
                                    "open-providers",
                                    t("Manage providers", "管理服务商与路由"),
                                    setting(Section::ProviderRoutes),
                                    cx,
                                )
                                .disabled(self.model_editor.is_some()),
                            ),
                    );
                }
                for (i, purpose) in PURPOSES.into_iter().enumerate() {
                    if matches!(purpose, Purpose::Listen)
                        && let Some(s) = local
                    {
                        body = body.child(self.asr_card(s, cx));
                        continue;
                    }
                    let (gateway, model) = purpose.fields(c);
                    let name = gateway_label(c, purpose);
                    let mut entry = card().child(
                        row()
                            .py_1()
                            .child(
                                col()
                                    .flex_1()
                                    .min_w_0()
                                    .child(title(purpose_label(purpose)))
                                    .child(
                                        subtle(
                                            if matches!(purpose, Purpose::Ax) && gateway.is_empty()
                                            {
                                                ax_route(c)
                                            } else {
                                                format!(
                                                    "{}  ·  {}",
                                                    name,
                                                    if model.is_empty() {
                                                        t("No model", "未设置模型")
                                                    } else {
                                                        model
                                                    }
                                                )
                                            },
                                        )
                                        .truncate(),
                                    ),
                            )
                            .child(
                                Button::new(("edit-model", i))
                                    .label(t("Edit", "编辑"))
                                    .small()
                                    .disabled(g.busy || self.model_editor.is_some())
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let Some(c) = this
                                            .vm
                                            .gateway
                                            .as_ref()
                                            .and_then(|g| g.config.as_ref())
                                        else {
                                            return;
                                        };
                                        let (gateway, model) = purpose.fields(c);
                                        this.model_editor = Some(ModelEditor {
                                            purpose,
                                            ax_api_key_header: c.ax_api_key_header,
                                            revision: c.revision.clone(),
                                            gateway: gateway.clone(),
                                            voice: matches!(purpose, Purpose::Speak).then(|| {
                                                network::input(
                                                    &c.voice,
                                                    t("Voice ID (optional)", "音色名称（可选）"),
                                                    false,
                                                    window,
                                                    cx,
                                                )
                                            }),
                                            model: cx.new(|cx| {
                                                InputState::new(window, cx)
                                                    .default_value(model.clone())
                                                    .placeholder(t("Model ID", "模型名称"))
                                            }),
                                        });
                                        cx.notify();
                                    })),
                            ),
                    );
                    if let Some(edit) = self
                        .model_editor
                        .as_ref()
                        .filter(|e| e.purpose as usize == i)
                    {
                        let mut choices = row().flex_wrap().child(
                            Button::new("default-gateway")
                                .small()
                                .label(if matches!(purpose, Purpose::Ax) {
                                    t("Custom endpoint", "自定义端点")
                                } else {
                                    t("Default", "默认")
                                })
                                .when(edit.gateway.is_empty(), |b| b.primary())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(e) = &mut this.model_editor {
                                        e.gateway.clear();
                                        cx.notify();
                                    }
                                })),
                        );

                        for (j, (id, label)) in c
                            .gateways
                            .iter()
                            .map(|g| (&g.id, &g.name))
                            .chain(
                                c.routes
                                    .iter()
                                    .filter(|_| matches!(purpose, Purpose::Ax | Purpose::Translate))
                                    .map(|r| (&r.id, &r.name)),
                            )
                            .enumerate()
                        {
                            let id = id.clone();
                            choices = choices.child(
                                Button::new(("gateway", j))
                                    .label(label.clone())
                                    .small()
                                    .when(edit.gateway == id, |b| b.primary())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(e) = &mut this.model_editor {
                                            e.gateway = id.clone();
                                            cx.notify()
                                        }
                                    })),
                            );
                        }
                        let conflict = edit.revision != c.revision;
                        let custom = matches!(purpose, Purpose::Ax) && edit.gateway.is_empty();
                        let header = matches!(purpose, Purpose::Ax)
                            && !custom
                            && c.gateways.iter().any(|g| g.id == edit.gateway);
                        entry = entry
                            .child(choices)
                            .when(custom, |d|d.child(subtle(t(
                                "After saving, edit the standalone model and key under Integrations.",
                                "保存后，在「系统集成」中编辑自定义端点的模型与密钥。"))))
                            .when(!custom,|d|d.child(Input::new(&edit.model)))
                            .when(header, |d| {
                                let mut auth=row().child(subtle(t("Authentication","认证方式")));
                                for (use_key,label) in [(false,"Bearer"),(true,"x-api-key")] {
                                    auth=auth.child(Button::new(label).small().label(label)
                                        .when(use_key==edit.ax_api_key_header, |b|b.primary())
                                        .on_click(cx.listener(move|d,_,_,cx|{
                                            if let Some(editor)=&mut d.model_editor {
                                                editor.ax_api_key_header=use_key;
                                                cx.notify();
                                            }
                                        })));
                                }
                                d.child(auth)
                            })
                            .when_some(edit.voice.as_ref(), |d, v| {
                                d.child(subtle(t("Voice", "音色"))).child(Input::new(v))
                            })
                            .when(conflict, |d| {
                                d.child(subtle(t(
                                    "Settings changed. Reopen the editor.",
                                    "配置已更新，请重新编辑。",
                                )))
                            })
                            .child(
                                row()
                                    .justify_end()
                                    .child(
                                        Button::new("cancel-model")
                                            .label(t("Cancel", "取消"))
                                            .small()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.model_editor = None;
                                                cx.notify()
                                            })),
                                    )
                                    .child(
                                        Button::new("save-model")
                                            .label(t("Save", "保存"))
                                            .small()
                                            .primary()
                                            .disabled(conflict || g.busy)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let Some(editor) = &this.model_editor else {
                                                    return;
                                                };
                                                let Some(mut c) = this
                                                    .vm
                                                    .gateway
                                                    .as_ref()
                                                    .filter(|g| !g.busy)
                                                    .and_then(|g| g.config.clone())
                                                else {
                                                    return;
                                                };
                                                if c.revision != editor.revision
                                                    || editor.model.read(cx).is_composing()
                                                {
                                                    return;
                                                }
                                                if let Some(v) = &editor.voice {
                                                    if v.read(cx).is_composing() {
                                                        return;
                                                    }
                                                    c.voice = v.read(cx).value().trim().into();
                                                }
                                                if matches!(editor.purpose,Purpose::Ax) && editor.gateway.is_empty(){
                                                    c.ax_gateway.clear();
                                                } else {
                                                    if matches!(editor.purpose,Purpose::Ax)
                                                        && c.gateways.iter().any(|g|g.id==editor.gateway) {
                                                        c.ax_api_key_header=editor.ax_api_key_header;
                                                    }
                                                    editor.purpose.change(
                                                        &mut c,
                                                        editor.gateway.clone(),
                                                        editor.model.read(cx).value().trim().to_owned(),
                                                    );
                                                }
                                                this.dispatch(
                                                    It::GatewaySettings(app::GatewaySettings {
                                                        config: Some(c),
                                                        ..Default::default()
                                                    }),
                                                    cx,
                                                );
                                                this.model_editor = None;
                                            })),
                                    ),
                            );
                    }
                    body = body.child(entry);
                }
            } else {
                body = body.child(
                    action(
                        "read-gateways",
                        t("Load models", "加载模型"),
                        It::GatewaySettings(Default::default()),
                        cx,
                    )
                    .disabled(g.busy),
                )
            }
        }
        if let Some(prefs) = self.vm.translation_preferences {
            let mut options = card().child(title(t("Translation preferences", "翻译偏好")).mt_1());
            for (i, (name, enabled)) in [
                (
                    t("Show only translations", "只显示译文"),
                    prefs.translation_only,
                ),
                (
                    t("Translate replies to English", "回复译成英文"),
                    prefs.reply_to_english,
                ),
                (
                    t("Translate drafts to Chinese", "草稿译成中文"),
                    prefs.draft_to_chinese,
                ),
            ]
            .into_iter()
            .enumerate()
            {
                let mut changed = prefs;
                match i {
                    0 => changed.translation_only = !enabled,
                    1 => changed.reply_to_english = !enabled,
                    _ => changed.draft_to_chinese = !enabled,
                }
                options = options.child(
                    row().py_1().child(div().flex_1().child(name)).child(
                        action(
                            ("translation-pref", i),
                            if enabled {
                                t("On", "已开启")
                            } else {
                                t("Off", "已关闭")
                            },
                            It::TranslationPreferences(changed),
                            cx,
                        )
                        .when(enabled, |b| b.primary()),
                    ),
                );
            }
            use app::translation_preferences::ExcludedLanguage;
            let mut exclude = row()
                .flex_wrap()
                .child(subtle(t("Skip translation for", "跳过翻译的语言")));
            for (i, (value, label)) in [
                (
                    ExcludedLanguage::SameAsTarget,
                    t("Target language", "目标语言"),
                ),
                (ExcludedLanguage::Chinese, t("Chinese", "中文")),
                (ExcludedLanguage::English, t("English", "英文")),
                (ExcludedLanguage::Japanese, t("Japanese", "日文")),
                (ExcludedLanguage::Korean, t("Korean", "韩文")),
            ]
            .into_iter()
            .enumerate()
            {
                exclude = exclude.child(
                    action(
                        ("exclude-language", i),
                        label,
                        It::TranslationPreferences(app::TranslationPreferences {
                            excluded_language: value as i32,
                            ..prefs
                        }),
                        cx,
                    )
                    .when(prefs.excluded_language() == value, |b| b.primary()),
                );
            }
            body = body.child(options.child(exclude.py_2()));
        }
        body
    }
}
