//! Desktop preview chrome. The conversation text stays in its original language.
use muster_i18n::{Locale, locale};

pub struct Labels {
    pub window: &'static str,
    pub samples: &'static str,
    pub messages: &'static str,
    pub offline: &'static str,
    pub you: &'static str,
    pub first: &'static str,
    pub earlier: &'static str,
    pub newer: &'static str,
    pub latest: &'static str,
    pub draft: &'static str,
    pub placeholder: &'static str,
    pub hint: &'static str,
}

pub fn labels() -> &'static Labels {
    match locale() {
        Locale::En => &Labels {
            window: "Muster — GPUI Preview",
            samples: "SAMPLE SESSIONS",
            messages: " messages",
            offline: "GPUI   /   Offline preview",
            you: "You",
            first: "First",
            earlier: "Earlier",
            newer: "Newer",
            latest: "Latest",
            draft: "Local draft",
            placeholder: "Write a local draft…",
            hint: "Drafts stay in this window. Nothing is sent or saved to disk.",
        },
        Locale::ZhHans => &Labels {
            window: "Muster — GPUI 预览",
            samples: "示例会话",
            messages: " 条消息",
            offline: "GPUI   /   离线预览",
            you: "你",
            first: "最早",
            earlier: "更早",
            newer: "较新",
            latest: "最新",
            draft: "本地草稿",
            placeholder: "输入本地草稿…",
            hint: "草稿只保留在当前窗口，不会发送或写入磁盘。",
        },
    }
}
