//! Search terms describe UI destinations, never device names, credentials or draft values.
use super::{work::Page, *};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Topic {
    Language,
    Notifications,
    Updates,
    Network,
    Work(Page),
    Engine,
    Directions,
    AxModel,
    TranslationModel,
    Recognition,
    ReadAloud,
    Services,
    LocalApps,
    Orca,
    Presence,
    LockedUse,
    Browser,
    Ax,
    Multica,
    Permissions,
}

const ENGINE_TERMS: &str = if cfg!(target_os = "macos") {
    "engine glossary Apple system on-device 术语表 翻译引擎 系统翻译 设备端 本机翻译"
} else {
    "engine glossary 术语表 翻译引擎"
};

type Entry = (Topic, (&'static str, &'static str), &'static str);

pub(super) fn entries(section: Section) -> &'static [Entry] {
    use Topic::*;
    match section {
        Section::General => &[
            (
                Language,
                ("Display language", "界面语言"),
                "English Chinese locale system 简体中文 英文 跟随系统",
            ),
            (
                Notifications,
                ("Background notifications", "后台提醒"),
                "alerts notify 通知 后台通知",
            ),
            (
                Updates,
                ("App updates", "应用更新"),
                "version upgrade download install restart 版本 升级 下载更新 检查更新 安装 重启",
            ),
            (
                Network,
                ("Network & relay", "网络与中继"),
                "range address 网段 虚拟网段",
            ),
        ],
        Section::Appearance => &[
            (
                Work(Page::Turns),
                ("Turn display", "工作过程"),
                "steps replies commands markdown source raw reasoning collapse expand 命令 步骤 源码 原文 思考 折叠 展开",
            ),
            (
                Work(Page::Types),
                ("Message types", "消息类型"),
                "rows 消息样式",
            ),
            (
                Work(Page::Merge),
                ("Merge messages", "合并消息"),
                "group 工作分组 消息分组",
            ),
            (
                Work(Page::Headings),
                ("Group headings", "分组标题"),
                "template 格式 组标题",
            ),
        ],
        Section::LlmApi => &[
            (
                Engine,
                ("Translation preferences", "翻译偏好"),
                ENGINE_TERMS,
            ),
            (
                Directions,
                ("Translation languages", "翻译语言与显示"),
                "drafts replies bilingual direction skip original target 草稿 译文 双语 原文 回复 目标语言 跳过翻译 仅译文",
            ),
            (AxModel, ("AX Agent model", "AX Agent 模型"), "gateway 网关"),
            (
                TranslationModel,
                ("Translation model", "翻译模型"),
                "gateway 网关",
            ),
            (
                Recognition,
                ("Speech recognition", "语音识别"),
                "ASR voice record microphone 录音 麦克风",
            ),
            (
                ReadAloud,
                ("Read aloud", "语音朗读"),
                "TTS speech voice 音色 朗读",
            ),
        ],
        Section::Access => &[
            (
                Services,
                ("Services on this device", "本机服务"),
                "agent terminal desktop network port tasks 智能体 终端 桌面 网络 端口 任务",
            ),
            (
                LocalApps,
                ("Local app control", "本机应用控制"),
                "application 远程控制",
            ),
            (
                Orca,
                ("Separate Orca CLI history", "Orca 独立历史"),
                "Codex Claude zsh 终端历史",
            ),
        ],
        Section::ThisDevice => &[
            (
                Presence,
                ("Hardware verification", "硬件身份验证"),
                "presence authentication signing public key touch id windows hello 签名 公钥 密钥",
            ),
            (
                LockedUse,
                ("Locked Use verification", "锁定使用验证"),
                "identity 锁屏",
            ),
        ],
        Section::Integrations => &[
            (
                Browser,
                ("Browser access", "浏览器访问"),
                "Chrome extension 扩展",
            ),
            (
                Ax,
                ("AX Agent", "AX Agent"),
                "allowlist recovery apps endpoint 应用 白名单 恢复 截图 端点",
            ),
            (Multica, ("Multica", "Multica"), "container 容器"),
            (
                Permissions,
                ("System permissions", "系统权限"),
                "accessibility screen recording capture plugin 辅助功能 屏幕录制 插件",
            ),
        ],
        _ => &[],
    }
}

impl Topic {
    pub(super) fn visible(self, vm: &app::ViewModel, orca: bool) -> bool {
        match self {
            Self::Updates => vm.desktop_update.is_some(),
            Self::Network => vm.network.is_some(),
            Self::Services => vm.receiver.is_some(),
            Self::LocalApps => vm.application_access.is_some() && vm.policy.is_some(),
            Self::Orca => orca,
            Self::Presence => vm.self_.is_some(),
            Self::LockedUse => cfg!(any(target_os = "macos", windows)) && vm.self_.is_some(),
            Self::Browser => vm.local_device_has_services && vm.self_.is_some(),
            Self::Ax => vm.ax_agent.as_ref().is_some_and(|a| a.supported),
            Self::Multica => vm.multica.as_ref().is_some_and(|m| m.supported),
            Self::Permissions => vm.desktop_setup.is_some(),
            // Some pages load their content in response to OpenSettings.
            _ => true,
        }
    }
}
