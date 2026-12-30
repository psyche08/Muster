use super::*;
use muster_i18n::Locale;

impl Desktop {
    pub(in crate::live) fn apply_language(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = &self.connection else {
            return;
        };
        let locale = client
            .language
            .resolve(&sys_locale::get_locale().unwrap_or_default());
        // GPUI Kit uses region tags. AppCore uses the same script tag on every OS.
        gpui_kit::component::set_locale(match locale {
            Locale::En => "en",
            Locale::ZhHans => "zh-CN",
        });
        muster_i18n::set_locale(locale);
        // SetLocale changes presentation only. Do not submit a draft, navigate,
        // or replace an input entity while refreshing its placeholder.
        client.core().intent(app::Intent {
            it: Some(It::SetLocale(locale.tag().into())),
        });
        for (field, hint) in [
            (&self.search, t("Search sessions", "搜索会话")),
            (&self.settings_search, t("Find settings", "搜索设置")),
            (&self.term.input, terminal::Panel::hint()),
        ] {
            field.update(cx, |field, cx| field.set_placeholder(hint, w, cx));
        }
        cx.notify();
    }

    fn choose_language(&mut self, choice: Option<Locale>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.connection.as_mut() else {
            return;
        };
        if client.language.save(choice).is_err() {
            self.notice = Some(
                t(
                    "Could not save the display language. Your previous choice is still in use.",
                    "无法保存界面语言，已保留原来的设置。",
                )
                .into(),
            );
            cx.notify();
            return;
        }
        self.notice = None;
        self.apply_language(w, cx);
    }

    pub(super) fn language_card(&self, cx: &Context<Self>) -> Div {
        let selected = self.connection.as_ref().and_then(|c| c.language.selected());
        let mut options = row().flex_wrap();
        for (id, name, choice) in [
            ("language-system", t("System", "跟随系统"), None),
            ("language-en", "English", Some(Locale::En)),
            ("language-zh", "简体中文", Some(Locale::ZhHans)),
        ] {
            options = options.child(
                Button::new(id)
                    .label(name)
                    .small()
                    .when(choice == selected, |b| b.primary())
                    .disabled(self.connection.is_none())
                    .on_click(cx.listener(move |d, _, w, cx| d.choose_language(choice, w, cx))),
            );
        }
        card()
            .py_3()
            .gap_2()
            .child(
                row()
                    .flex_wrap()
                    .child(title(t("Display language", "界面语言")).flex_1())
                    .child(options),
            )
            .child(subtle(t(
                "Applies to this viewer. Message translation has its own settings.",
                "只更改当前客户端的界面语言。消息翻译可在「模型与翻译」中单独设置。",
            )))
    }
}
