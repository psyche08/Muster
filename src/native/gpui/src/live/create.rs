use super::*;

pub(super) struct Form {
    path: Entity<InputState>,
    prompt: Entity<TextareaState>,
    model: String,
    gateway: String,
    effort: String,
    translate: Option<bool>,
    browsing: bool,
}
impl Form {
    fn new(window: &mut Window, cx: &mut Context<Desktop>) -> Self {
        Self {
            path: cx.new(|cx| {
                InputState::new(window, cx).placeholder(t("Working directory", "工作目录"))
            }),
            prompt: cx.new(|cx| {
                TextareaState::new(window, cx).placeholder(t("First message", "第一条消息"))
            }),
            model: String::new(),
            gateway: String::new(),
            effort: String::new(),
            translate: None,
            browsing: false,
        }
    }
}

fn select(device_id: &str, provider: &str) -> It {
    It::NewSessionSelect(app::NewSessionSelect {
        device_id: device_id.into(),
        provider: provider.into(),
    })
}
fn browse(device_id: &str, path: &str) -> It {
    It::NewSessionBrowse(app::NewSessionBrowse {
        device_id: device_id.into(),
        path: path.into(),
    })
}

impl Desktop {
    pub(super) fn new_button(&self, cx: &Context<Self>) -> Button {
        Button::new("new-session")
            .primary()
            .small()
            .label(t("+ New session", "＋ 新建会话"))
            .on_click(cx.listener(|this, _, window, cx| {
                this.form = Some(Form::new(window, cx));
                this.dispatch(select("", ""), cx);
            }))
    }
    pub(super) fn update_form(
        &mut self,
        next: &app::ViewModel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(form) = &mut self.form else { return };
        let Some(new) = next.agents.as_ref().and_then(|a| a.new_session.as_ref()) else {
            self.form = None;
            return;
        };
        if next.screen() != Screen::Agents {
            self.form = None;
            return;
        }
        if self
            .vm
            .agents
            .as_ref()
            .and_then(|a| a.new_session.as_ref())
            .is_some_and(|old| old.device_id != new.device_id || old.provider != new.provider)
        {
            *form = Form::new(window, cx);
        }
    }
    fn use_folder(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        path: &str,
        cx: &Context<Self>,
    ) -> Button {
        let path = path.to_string();
        Button::new(id)
            .label(label)
            .small()
            .on_click(cx.listener(move |this, _, window, cx| {
                if let Some(form) = &mut this.form {
                    form.path
                        .update(cx, |field, cx| field.set_value(path.clone(), window, cx));
                    form.browsing = false;
                    cx.notify()
                }
            }))
    }
    pub(super) fn create_session(
        &self,
        form: &Form,
        new: &app::NewSessionView,
        cx: &Context<Self>,
    ) -> Div {
        let mut page = col().flex_1().h_full().min_w_0().p_5().gap_3().child(
            row()
                .child(title(t("New session", "新建会话")).text_xl().flex_1())
                .child(
                    Button::new("close-form")
                        .label(t("Cancel", "取消"))
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.form = None;
                            cx.notify()
                        })),
                ),
        );
        let mut fields = col()
            .gap_3()
            .flex_1()
            .min_h_0()
            .id("new-fields")
            .overflow_y_scroll();
        let mut devices = row().flex_wrap();
        for (i, d) in new.devices.iter().enumerate() {
            devices = devices.child(
                action(("target", i), d.name.clone(), select(&d.device_id, ""), cx)
                    .when(d.device_id == new.device_id, |b| b.primary()),
            );
        }
        fields = fields.child(subtle(t("Device", "设备"))).child(devices);
        let Some(device) = new.devices.iter().find(|d| d.device_id == new.device_id) else {
            return page.child(subtle(t("No eligible device", "暂无可创建会话的设备")));
        };
        let mut providers = row().flex_wrap();
        for (i, p) in device.providers.iter().enumerate() {
            providers = providers.child(
                action(
                    ("new-provider", i),
                    p.label.clone(),
                    select(&new.device_id, &p.id),
                    cx,
                )
                .when(p.id == new.provider, |b| b.primary()),
            );
        }
        fields = fields
            .child(subtle(t("Provider", "提供方")))
            .child(providers);
        let Some(provider) = device.providers.iter().find(|p| p.id == new.provider) else {
            return page.child(fields);
        };
        if new.requires_unlocked {
            fields = fields.child(subtle(t(
                "The host needs to be unlocked.",
                "目标设备需要处于解锁状态。",
            )))
        }
        let mut directory = row().child(div().flex_1().child(Input::new(&form.path)));
        if new.can_browse {
            let browse_home = browse(&new.device_id, "");
            directory = directory.child(
                Button::new("browse")
                    .small()
                    .label(t("Browse", "浏览"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(form) = &mut this.form {
                            form.browsing = !form.browsing;
                            if form.browsing {
                                this.dispatch(browse_home.clone(), cx)
                            }
                            cx.notify();
                        }
                    })),
            );
        }
        fields = fields
            .child(subtle(t("Folder on this device", "目标设备上的文件夹")))
            .child(directory);
        if form.browsing
            && let Some(browser) = &new.browser
        {
            let mut dirs = col()
                .id("folders")
                .max_h(px(180.))
                .flex_none()
                .gap_1()
                .overflow_y_scroll();
            if !browser.parent.is_empty() {
                dirs = dirs.child(action(
                    "up",
                    t("Parent directory", "上级目录"),
                    browse(&new.device_id, &browser.parent),
                    cx,
                ))
            }
            if !browser.path.is_empty() && !browser.loading {
                dirs = dirs.child(
                    self.use_folder(
                        "use-current",
                        format!("{}  {}", t("Choose", "选择"), browser.path),
                        &browser.path,
                        cx,
                    )
                    .primary(),
                );
            }
            if browser.loading {
                dirs = dirs.child(subtle(t("Loading…", "正在加载…")))
            }
            if !browser.error.is_empty() {
                dirs = dirs.child(subtle(browser.error.clone()))
            }
            for (i, entry) in browser.entries.iter().enumerate() {
                dirs = dirs.child(
                    action(
                        ("folder", i),
                        entry.name.clone(),
                        browse(&new.device_id, &entry.path),
                        cx,
                    )
                    .ghost(),
                );
            }
            fields = fields.child(dirs);
        }
        if !new.places.is_empty() {
            let mut places = row().flex_wrap();
            for (i, place) in new.places.iter().enumerate() {
                places = places.child(self.use_folder(
                    ("place", i),
                    place.name.clone(),
                    &place.path,
                    cx,
                ));
            }
            fields = fields.child(places);
        }
        for msg in [&new.places_error, &new.gateway_error]
            .into_iter()
            .filter(|m| !m.is_empty())
        {
            fields = fields.child(subtle(msg.clone()))
        }
        let mut models = row().flex_wrap();
        let opts = std::iter::once((
            t("Default", "默认").to_owned(),
            String::new(),
            String::new(),
        ))
        .chain(
            new.models
                .iter()
                .map(|m| (m.clone(), m.clone(), String::new())),
        )
        .chain(new.gateways.iter().map(|g| {
            (
                format!(
                    "{} · {}",
                    g.name,
                    if g.external { "HTTPS" } else { "LAN / VNet" }
                ),
                String::new(),
                g.handle.clone(),
            )
        }));
        for (i, (label, model, gateway)) in opts.enumerate() {
            models = models.child(
                Button::new(("model", i))
                    .label(label)
                    .small()
                    .when(form.model == model && form.gateway == gateway, |b| {
                        b.primary()
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(form) = &mut this.form {
                            form.gateway = gateway.clone();
                            form.model = model.clone();
                            form.effort.clear();
                            cx.notify()
                        }
                    })),
            );
        }
        fields = fields
            .child(subtle(t("Model or gateway", "模型或网关")))
            .child(models);
        let efforts = new
            .model_choices
            .iter()
            .find(|m| m.name == form.model)
            .map(|m| &m.efforts)
            .unwrap_or(&new.efforts);
        if !efforts.is_empty() && form.gateway.is_empty() {
            let mut options = row().flex_wrap();
            for (i, effort) in efforts.iter().enumerate() {
                let effort = effort.clone();
                options = options.child(
                    Button::new(("effort", i))
                        .label(effort.clone())
                        .small()
                        .when(form.effort == effort, |b| b.primary())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(form) = &mut this.form {
                                form.effort = effort.clone();
                                cx.notify()
                            }
                        })),
                );
            }
            fields = fields
                .child(subtle(t("Reasoning effort", "推理强度")))
                .child(options);
        }
        if let Some(pref) = new.auto_translation.as_ref().filter(|v| v.available) {
            let on = form.translate.unwrap_or(pref.enabled);
            fields = fields.child(
                row()
                    .child(subtle(if pref.on_device {
                        t("On-device translation", "本机翻译")
                    } else {
                        t("Automatic translation", "自动翻译")
                    }))
                    .child(
                        Button::new("auto-translate")
                            .label(if on {
                                t("On", "已开启")
                            } else {
                                t("Off", "已关闭")
                            })
                            .small()
                            .disabled(pref.busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(form) = &mut this.form {
                                    form.translate = Some(!on);
                                    cx.notify()
                                }
                            })),
                    ),
            );
        }
        if provider.needs_prompt {
            fields = fields.child(
                Textarea::new(&form.prompt)
                    .aria_label(t("First message", "第一条消息"))
                    .h(px(96.)),
            );
        }
        let required = provider.needs_prompt;
        let target = (new.device_id.clone(), new.provider.clone());
        page = page.child(fields).child(
            row().justify_end().child(
                Button::new("create-session")
                    .label(if required {
                        t("Create and send", "创建并发送")
                    } else {
                        t("Create session", "创建会话")
                    })
                    .primary()
                    .disabled(new.creating || new.auto_translation.as_ref().is_some_and(|p| p.busy))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let Some(new) =
                            this.vm.agents.as_ref().and_then(|a| a.new_session.as_ref())
                        else {
                            return;
                        };
                        let Some(form) = &this.form else { return };
                        if new.creating || new.device_id != target.0 || new.provider != target.1 {
                            return;
                        }
                        if form.path.read(cx).is_composing() || form.prompt.read(cx).is_composing()
                        {
                            return;
                        }
                        let directory = form.path.read(cx).value().trim().to_owned();
                        let prompt = if required {
                            form.prompt.read(cx).value().to_string()
                        } else {
                            String::new()
                        };
                        if directory.is_empty() || required && prompt.trim().is_empty() {
                            this.notice = Some(
                                t(
                                    "Choose a folder and fill in the required fields.",
                                    "请选择文件夹并填写必填项。",
                                )
                                .to_string(),
                            );
                            cx.notify();
                            return;
                        }
                        this.dispatch(
                            It::NewSessionCreate(app::NewSessionCreate {
                                device_id: target.0.clone(),
                                provider: target.1.clone(),
                                directory,
                                prompt,
                                model: form.model.clone(),
                                effort: form.effort.clone(),
                                gateway_handle: form.gateway.clone(),
                                auto_translation: form.translate,
                                ..Default::default()
                            }),
                            cx,
                        );
                    })),
            ),
        );
        page
    }
}
