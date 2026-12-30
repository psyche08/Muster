//! Only the tab and search navigation live here. Every button edits one
//! field so a stale display projection can never choose a gateway.
use super::*;
use app::{translation_preference_change::Setting, translation_preferences::ExcludedLanguage};

pub(super) fn matches(query: &str) -> bool {
    let q = query.trim().to_lowercase();
    matches!(q.as_str(), "translation" | "翻译")
        || [
            "preferences",
            "apple",
            "system",
            "on-device",
            "engine",
            "draft",
            "replies",
            "bilingual",
            "direction",
            "翻译偏好",
            "本机翻译",
            "系统翻译",
            "设备端",
            "引擎",
            "双语",
            "原文",
            "译文",
            "草稿",
            "回复",
            "目标语言",
            "跳过翻译",
        ]
        .iter()
        .any(|term| q.contains(term))
}

fn local_supported() -> bool {
    #[cfg(target_os = "macos")]
    {
        device_translation::available()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

fn choice(
    id: impl Into<ElementId>,
    label: &'static str,
    selected: bool,
    setting: Setting,
    cx: &Context<Desktop>,
) -> Button {
    action(
        id,
        label,
        It::TranslationPreferenceChange(app::TranslationPreferenceChange {
            setting: Some(setting),
        }),
        cx,
    )
    .when(selected, |button| button.primary())
}

fn options(name: &'static str) -> Div {
    row()
        .py_1()
        .flex_wrap()
        .child(title(name).text_sm().min_w(px(124.)).flex_1())
}

impl Desktop {
    pub(super) fn models_and_translation(&self, cx: &Context<Self>) -> Div {
        let Some(prefs) = self.vm.translation_preferences else {
            return self.models(cx);
        };
        let editing = self.model_editor.is_some() || self.voice.editor.is_some();
        let selected = self.translation_settings && !editing;
        let mut tabs = row().flex_none().flex_wrap();
        for (id, label, translation) in [
            ("models-tab", t("Models & voice", "模型与语音"), false),
            (
                "translation-tab",
                t("Translation preferences", "翻译偏好"),
                true,
            ),
        ] {
            tabs = tabs.child(
                Button::new(id)
                    .small()
                    .label(label)
                    .when(translation == selected, |b| b.primary())
                    .disabled(editing)
                    .on_click(cx.listener(move |d, _, _, cx| {
                        if d.model_editor.is_none() && d.voice.editor.is_none() {
                            d.translation_settings = translation;
                            cx.notify()
                        }
                    })),
            );
        }
        let mut body = col().gap_3().child(tabs);
        if !selected {
            if prefs.on_device && !editing {
                body=body.child(subtle(t("On-device translation is selected. The translation model below is used only in gateway mode.",
                    "当前使用本机翻译。下方的翻译模型仅在选择网关翻译时生效。")));
            }
            return body.child(self.models(cx));
        }
        body.child(preferences(prefs, local_supported(), cx))
    }
}

fn preferences(p: app::TranslationPreferences, local: bool, cx: &Context<Desktop>) -> Div {
    let mut engines = options(t("Translation engine", "翻译引擎")).child(choice(
        "translation-gateway",
        t("Host gateway", "主机网关"),
        !p.on_device,
        Setting::OnDevice(false),
        cx,
    ));
    if local || p.on_device || cfg!(target_os = "macos") {
        engines = engines.child(
            choice(
                "translation-device",
                t("Apple on device", "Apple 本机翻译"),
                p.on_device,
                Setting::OnDevice(true),
                cx,
            )
            .disabled(!local),
        );
    }
    let note = if p.on_device && local {
        t(
            "Translates English and Simplified Chinese on this Mac. Apple may ask to download language packs. No gateway, glossary or translation cache is used.",
            "在这台 Mac 上进行中英互译。系统可能提示下载语言包。不会使用网关、术语表或翻译缓存。",
        )
    } else if p.on_device {
        t(
            "On-device translation is unavailable. No translation will be sent to a gateway unless you choose it.",
            "当前设备无法使用本机翻译。只有主动选择主机网关后，才会向网关发送翻译请求。",
        )
    } else {
        t(
            "The session host sends text to its configured translation service. Choose the gateway and model under Models & voice.",
            "会话所在的主机会把待翻译的文字发送给配置的翻译服务。可在「模型与语音」中选择网关和模型。",
        )
    };
    let engine = card().py_3().child(engines).child(subtle(note)).when(
        cfg!(target_os = "macos") && !local,
        |d| {
            d.child(subtle(t(
                "Apple translation requires macOS 15 or later.",
                "Apple 本机翻译需要 macOS 15 或更高版本。",
            )))
        },
    );
    let directions=card().py_3()
        .child(options(t("Translate drafts to","草稿译成"))
            .child(choice("draft-en","English",!p.draft_to_chinese,Setting::DraftToChinese(false),cx))
            .child(choice("draft-zh","简体中文",p.draft_to_chinese,Setting::DraftToChinese(true),cx)))
        .child(subtle(t("Applies before sending a first message or a reply. A failed translation keeps the draft unsent.",
            "适用于首条消息和后续输入。翻译失败时保留草稿，暂停发送。")))
        .child(div().h(px(1.)).bg(rgb(LINE)).my_2())
        .child(options(t("Translate replies to","回复译成"))
            .child(choice("reply-en","English",p.reply_to_english,Setting::ReplyToEnglish(true),cx))
            .child(choice("reply-zh","简体中文",!p.reply_to_english,Setting::ReplyToEnglish(false),cx)))
        .child(options(t("Show","显示内容"))
            .child(choice("translation-pair",t("Original and translation","原文与译文"),!p.translation_only,Setting::TranslationOnly(false),cx))
            .child(choice("translation-only",t("Translation only","仅译文"),p.translation_only,Setting::TranslationOnly(true),cx)));
    let mut exclude = options(t("Skip replies in", "跳过此语言的回复"));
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
        exclude = exclude.child(choice(
            ("exclude-language", i),
            label,
            p.excluded_language() == value,
            Setting::ExcludedLanguage(value as i32),
            cx,
        ));
    }
    col().gap_3().child(engine).child(directions.child(exclude))
        .child(subtle(t("These settings apply on this viewer. Turn automatic translation on or off in each conversation.",
            "这些偏好保存在当前客户端。可在每个会话中单独开关自动翻译。")))
}
