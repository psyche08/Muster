//! Local owner settings only. No session or session token enters this editor.
//! The shared core and daemon own admission, route selection and credential storage.
use super::*;
use muster_proto::v1::{
    AxAgentRequest as Request, AxAgentStatus as Status, ax_agent_request::Action,
    ax_agent_status::Settings,
};
use network::input;
use settings::card;

pub(super) enum Panel {
    Confirm(Request, String),
    Add(Entity<InputState>),
    Endpoint {
        url: Entity<InputState>,
        model: Entity<InputState>,
        key: Entity<InputState>,
        auth: String,
    },
}

fn request(action: Action) -> Request {
    Request {
        action: action as i32,
        ..Default::default()
    }
}

fn standalone(vm: &app::ViewModel) -> bool {
    vm.gateway
        .as_ref()
        .is_some_and(|g| !g.supported || g.config.as_ref().is_some_and(|c| c.ax_gateway.is_empty()))
}

fn button(
    id: impl Into<ElementId>,
    label: &'static str,
    req: Request,
    warning: String,
    cx: &Context<Desktop>,
) -> Button {
    Button::new(id)
        .small()
        .label(label)
        .on_click(cx.listener(move |d, _, w, cx| {
            d.review_focus.focus(w, cx);
            d.ax_panel = Some(Panel::Confirm(req.clone(), warning.clone()));
            cx.notify();
        }))
}

impl Desktop {
    pub(super) fn sync_ax(&mut self, vm: &app::ViewModel) {
        if self.ax_panel.is_some()
            && (vm.screen() != Screen::Settings
                || vm.settings_section != self.vm.settings_section
                || vm.ax_agent != self.vm.ax_agent
                || vm.gateway != self.vm.gateway
                || vm.self_.as_ref().map(|m| &m.device_id)
                    != self.vm.self_.as_ref().map(|m| &m.device_id))
        {
            self.ax_panel = None;
        }
    }

    pub(super) fn ax_settings(&self, cx: &Context<Self>) -> Option<Div> {
        let status = self.vm.ax_agent.as_ref()?;
        if !status.supported && status.message.is_empty() && !status.busy {
            return None;
        }
        let mut body = card().gap_2().py_3().child(
            row().child(title("AX Agent").flex_1()).child(
                action(
                    "ax-refresh",
                    t("Refresh", "刷新"),
                    It::AxAgent(request(Action::Get)),
                    cx,
                )
                .small()
                .ghost()
                .disabled(status.busy),
            ),
        );
        if !status.message.is_empty() {
            body = body.child(subtle(status.message.clone()));
        }
        if status.busy {
            return Some(body.child(subtle(t("Updating…", "正在更新…"))));
        }
        if !status.supported {
            return Some(body);
        }
        if status.settings != Settings::Readable as i32 {
            if status.settings == Settings::UnknownForm as i32 {
                body=body.child(button("ax-reset",t("Reset AX settings","重置 AX 设置"),request(Action::ClearKey),
                    t("This version cannot read the saved format. Resetting removes the AX key and settings.",
                      "当前版本无法读取已存储的格式。重置会删除 AX 密钥和配置。").into(),cx));
            }
            return Some(body);
        }
        body=body.child(subtle(t(
            "AX Agent can operate eligible apps. Window titles, labels and field values may reach the selected gateway.",
            "AX Agent 可操作符合条件的应用。窗口标题、标签和字段值可能发送到所选网关。")));
        if self.vm.gateway.as_ref().is_some_and(|g| g.supported) {
            body = body.child(
                row()
                    .child(title(t("Model and gateway", "模型与网关")).flex_1())
                    .when_some(
                        self.vm.gateway.as_ref().and_then(|g| g.config.as_deref()),
                        |r, c| r.child(subtle(settings::ax_route(c)).max_w(px(280.)).truncate()),
                    )
                    .child(action(
                        "ax-models",
                        t("Choose model", "选择模型"),
                        setting(Section::LlmApi),
                        cx,
                    )),
            );
        }
        if standalone(&self.vm) {
            body = body.child(self.ax_endpoint(status, cx));
        }
        let mut apps = row().child(title(t("Allowed apps", "允许的应用")).flex_1());
        if let Some(on) = status.allowlist_enabled {
            let (info, label, detail) = if on {
                (
                    if status.apps.is_empty() {
                        t("No apps allowed", "已阻止所有应用")
                    } else {
                        t("Listed apps only", "仅限列表内的应用")
                    },
                    t("Lift restriction", "取消限制"),
                    t(
                        "Allow AX Agent to operate all eligible apps? The saved list will be kept.",
                        "允许 AX Agent 操作所有符合条件的应用？已保存的列表会保留。",
                    ),
                )
            } else {
                (
                    t("All eligible apps", "所有符合条件的应用"),
                    t("Limit to list", "仅允许列表内应用"),
                    t(
                        "Restrict AX Agent to the listed apps? An empty list blocks all apps.",
                        "仅允许 AX Agent 操作列表内的应用？空列表会阻止所有应用。",
                    ),
                )
            };
            apps = apps.child(subtle(info)).child(button(
                "ax-restrict",
                label,
                Request {
                    allowlist_enabled: Some(!on),
                    ..request(Action::SetAllowlist)
                },
                detail.into(),
                cx,
            ));
        }
        body = body.child(
            apps.child(
                Button::new("ax-add")
                    .small()
                    .label(t("Add app", "添加应用"))
                    .on_click(cx.listener(|d, _, w, cx| {
                        d.ax_panel =
                            Some(Panel::Add(input("", "com.example.Editor", false, w, cx)));
                        cx.notify()
                    })),
            ),
        );
        for (i, id) in status.apps.iter().enumerate() {
            body = body.child(
                row().child(subtle(id.clone()).flex_1().min_w_0()).child(
                    button(
                        ("ax-remove", i),
                        t("Remove", "移除"),
                        Request {
                            apps: vec![id.clone()],
                            ..request(Action::Remove)
                        },
                        format!(
                            "{}  {id}",
                            t("Remove this app from the list?", "从列表移除此应用？")
                        ),
                        cx,
                    )
                    .ghost(),
                ),
            );
        }
        if let Some(on) = status.recovery_images {
            let detail = t(
                "On a foreground AX error, the gateway may receive one window image including visible conversation text.",
                "前台 AX 操作出错时，网关可能收到一张窗口截图，其中可能包含可见的对话。",
            );
            body = body
                .child(
                    row()
                        .child(title(t("Window image on recovery", "出错时附带窗口截图")).flex_1())
                        .child(button(
                            "ax-images",
                            if on {
                                t("Turn off", "关闭")
                            } else {
                                t("Turn on", "开启")
                            },
                            Request {
                                recovery_images: Some(!on),
                                ..request(Action::SetRecoveryImages)
                            },
                            if on {
                                t(
                                    "Stop including window images during recovery?",
                                    "停止在恢复时附带窗口截图？",
                                )
                            } else {
                                detail
                            }
                            .into(),
                            cx,
                        )),
                )
                .child(subtle(detail));
        }
        Some(body)
    }

    fn ax_endpoint(&self, status: &Status, cx: &Context<Self>) -> Div {
        let mut body = col()
            .gap_2()
            .child(
                row()
                    .child(title(t("Custom endpoint", "自定义端点")).flex_1())
                    .child(subtle(if status.key_stored {
                        t("Key saved", "已保存密钥")
                    } else {
                        t("No key saved", "未保存密钥")
                    }))
                    .child(
                        Button::new("ax-edit")
                            .small()
                            .label(t("Edit", "编辑"))
                            .on_click(cx.listener(|d, _, w, cx| {
                                let Some(s) = &d.vm.ax_agent else { return };
                                d.ax_panel = Some(Panel::Endpoint {
                                    url: input(
                                        &s.base_url,
                                        "https://api.anthropic.com",
                                        false,
                                        w,
                                        cx,
                                    ),
                                    model: input(
                                        &s.model,
                                        t("SDK default", "SDK 默认模型"),
                                        false,
                                        w,
                                        cx,
                                    ),
                                    key: input("", t("New API key", "新 API 密钥"), true, w, cx),
                                    auth: s.auth.clone(),
                                });
                                cx.notify();
                            })),
                    ),
            )
            .child(subtle(format!("{}   {}", status.base_url, status.model)));
        let mut tools = row().flex_wrap().child(button(
            "ax-test",
            t("Test saved endpoint", "测试已保存的端点"),
            request(Action::Test),
            t(
                "Send a test request to the saved endpoint? Usage charges may apply.",
                "向已保存的端点发送测试请求？可能产生费用。",
            )
            .into(),
            cx,
        ));
        if status.key_stored {
            tools = tools.child(button(
                "ax-clear",
                t("Clear key", "清除密钥"),
                request(Action::ClearKey),
                t(
                    "Clear the saved AX key and end active proxy sessions?",
                    "清除已保存的 AX 密钥并结束当前代理会话？",
                )
                .into(),
                cx,
            ));
        }
        body = body.child(tools);
        for (i, g) in status.gateways.iter().enumerate() {
            body = body.child(
                row()
                    .child(subtle(format!("{}   {}", g.label, g.base_url)).flex_1())
                    .child(button(
                        ("ax-local", i),
                        t("Use", "使用"),
                        Request {
                            gateway: g.name.clone(),
                            ..request(Action::UseGateway)
                        },
                        format!(
                            "{}  {}   {}",
                            t(
                                "Switching the endpoint replaces the previous key.",
                                "切换端点会替换之前的密钥。"
                            ),
                            g.label,
                            g.base_url
                        ),
                        cx,
                    )),
            );
        }
        body
    }
}

impl Panel {
    fn ready(&self, status: &Status, cx: &App) -> bool {
        if status.busy || !status.supported {
            return false;
        }
        if status.settings != Settings::Readable as i32 {
            return status.settings == Settings::UnknownForm as i32
                && matches!(self,Self::Confirm(req,_) if req.action()==Action::ClearKey);
        }
        match self {
            Self::Confirm(..) => true,
            Self::Add(field) => {
                !field.read(cx).is_composing() && !field.read(cx).value().trim().is_empty()
            }
            Self::Endpoint {
                url,
                model,
                auth,
                key,
            } => {
                [url, model, key].iter().all(|v| !v.read(cx).is_composing())
                    && (url.read(cx).value().trim() != status.base_url
                        || model.read(cx).value().trim() != status.model
                        || auth != &status.auth
                        || !key.read(cx).value().trim().is_empty())
            }
        }
    }
    fn submit(&self, status: &Status, cx: &App) -> Option<Request> {
        if !self.ready(status, cx) {
            return None;
        }
        let value = |input: &Entity<InputState>| input.read(cx).value().trim().to_owned();
        match self {
            Self::Add(app) => Some(Request {
                apps: vec![value(app)],
                ..request(Action::Allow)
            }),
            Self::Endpoint {
                url,
                model,
                key,
                auth,
            } => {
                let url = value(url);
                let model = value(model);
                Some(Request {
                    base_url: (url != status.base_url).then_some(url),
                    model: (model != status.model).then_some(model),
                    auth: (auth != &status.auth).then(|| auth.clone()),
                    api_key: value(key),
                    ..request(Action::Save)
                })
            }
            Self::Confirm(req, _) => Some(req.clone()),
        }
    }

    pub(super) fn render(&self, d: &Desktop, cx: &Context<Desktop>) -> Div {
        let mut body = card().gap_3().py_4().child(title("AX Agent"));
        let label = match self {
            Self::Confirm(req, explanation) => {
                body = body.child(div().child(explanation.clone()));
                match req.action() {
                    Action::SetRecoveryImages if req.recovery_images == Some(true) => {
                        t("Include window images", "开启窗口截图")
                    }
                    Action::SetRecoveryImages => t("Stop including images", "停止附带截图"),
                    Action::SetAllowlist if req.allowlist_enabled == Some(true) => {
                        t("Limit to list", "仅允许列表内应用")
                    }
                    Action::SetAllowlist => t("Lift restriction", "取消限制"),
                    Action::Test => t("Send test", "发送测试请求"),
                    Action::ClearKey
                        if d.vm
                            .ax_agent
                            .as_ref()
                            .is_some_and(|s| s.settings == Settings::UnknownForm as i32) =>
                    {
                        t("Reset AX settings", "重置 AX 设置")
                    }
                    Action::ClearKey => t("Clear key", "清除密钥"),
                    Action::Remove => t("Remove app", "移除应用"),
                    Action::UseGateway => t("Switch gateway", "切换网关"),
                    _ => t("Confirm", "确认"),
                }
            }
            Self::Add(field) => {
                body = body
                    .child(title(t("Application bundle ID", "应用的 Bundle ID")))
                    .child(Input::new(field))
                    .child(subtle(t(
                        "Adding an app does not change whether the list is enforced.",
                        "添加应用不会改变列表限制的开关。",
                    )));
                t("Add app", "添加应用")
            }
            Self::Endpoint {
                url,
                model,
                key,
                auth,
            } => {
                let mut options = row();
                for style in ["x-api-key", "bearer"] {
                    options = options.child(
                        Button::new(style)
                            .small()
                            .label(style)
                            .when(auth == style, |b| b.primary())
                            .on_click(cx.listener(move |d, _, _, cx| {
                                if let Some(Self::Endpoint { auth, .. }) = &mut d.ax_panel {
                                    *auth = style.into();
                                    cx.notify();
                                }
                            })),
                    );
                }
                body=body.child(subtle(t("API root without /v1","API 根地址，无需填写 /v1"))).child(Input::new(url))
                    .child(subtle(t("Model","模型"))).child(Input::new(model))
                    .child(options).child(Input::new(key))
                    .child(subtle(t("Leave the key blank to keep it. Moving to a different root requires a new key if one is stored. Credential changes end proxy sessions.",
                        "留空保留密钥。已有密钥时，改用其他根地址需要提供新密钥。更改凭据会结束代理会话。")));
                t("Save endpoint", "保存端点")
            }
        };
        body.child(
            row()
                .justify_end()
                .child(
                    Button::new("ax-cancel")
                        .label(t("Cancel", "取消"))
                        .on_click(cx.listener(|d, _, _, cx| {
                            d.ax_panel = None;
                            cx.notify()
                        })),
                )
                .child(
                    Button::new("ax-submit")
                        .label(label)
                        .primary()
                        .disabled(!d.vm.ax_agent.as_ref().is_some_and(|s| self.ready(s, cx)))
                        .on_click(cx.listener(|d, _, _, cx| {
                            let (Some(panel), Some(status)) = (&d.ax_panel, &d.vm.ax_agent) else {
                                return;
                            };
                            let Some(req) = panel.submit(status, cx) else {
                                return;
                            };
                            d.ax_panel = None;
                            d.dispatch(It::AxAgent(req), cx);
                        })),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Action, Desktop, It, Panel, Request, Screen, Section, Settings, Status, app, request,
    };
    use gpui_kit::{AppContext, TestAppContext, base, px, size, test::TestWindowExt};
    use muster_proto::v1::LlmConfig;

    fn settings(gateway: &str) -> app::ViewModel {
        app::ViewModel {
            screen: Screen::Settings as i32,
            settings_section: Some(app::SettingsTarget {
                section: Section::Integrations as i32,
                id: 1,
            }),
            ax_agent: Some(Status {
                supported: true,
                allowlist_enabled: Some(false),
                recovery_images: Some(false),
                base_url: "https://example.org".into(),
                auth: "x-api-key".into(),
                apps: vec!["com.example.Editor".into()],
                key_stored: true,
                ..Default::default()
            }),
            gateway: Some(app::GatewayView {
                supported: true,
                config: Some(Box::new(LlmConfig {
                    ax_gateway: gateway.into(),
                    ..Default::default()
                })),
                ..Default::default()
            }),
            ..Default::default()
        }
    }
    fn sent(d: &Desktop) -> &Request {
        let Some(It::AxAgent(r)) = &d.sent.last().unwrap().it else {
            panic!()
        };
        r
    }

    #[gpui_kit::test]
    fn named_route_hides_custom_keys_and_each_ax_operation_stands_alone(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let mut view = None;
        let window = cx.open_window(size(px(1080.), px(880.)), |w, cx| {
            let d = cx.new(|cx| Desktop::empty(w, cx));
            view = Some(d.clone());
            base::Root::new(d, w, cx)
        });
        let root = view.unwrap();
        cx.update_window(window.into(), |_, w, cx| {
            let mut vm = settings("named");
            root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
            w.render_frame(cx);
            assert!(w.try_find("ax-edit").is_none());
            w.click("ax-images", cx);
            assert!(root.read(cx).sent.is_empty());
            w.click("ax-submit", cx);
            assert_eq!(
                sent(root.read(cx)),
                &Request {
                    recovery_images: Some(true),
                    ..request(Action::SetRecoveryImages)
                }
            );
            w.click("ax-restrict", cx);
            w.click("ax-submit", cx);
            assert_eq!(
                sent(root.read(cx)),
                &Request {
                    allowlist_enabled: Some(true),
                    ..request(Action::SetAllowlist)
                }
            );
            w.click("ax-add", cx);
            let Some(Panel::Add(field)) = &root.read(cx).ax_panel else {
                panic!()
            };
            let id = field.entity_id();
            w.click(("input", id), cx);
            w.input(" com.example.Notes ", cx);
            w.click("ax-submit", cx);
            assert_eq!(
                sent(root.read(cx)),
                &Request {
                    apps: vec!["com.example.Notes".into()],
                    ..request(Action::Allow)
                }
            );
            w.click(("ax-remove", 0usize), cx);
            let s = vm.ax_agent.as_mut().unwrap();
            s.apps.clear();
            s.recovery_images = None;
            s.allowlist_enabled = None;
            root.update(cx, |d, cx| d.apply(vm, w, cx));
            w.render_frame(cx);
            for id in ["ax-submit", "ax-images", "ax-restrict"] {
                assert!(w.try_find(id).is_none());
            }
            assert_eq!(root.read(cx).sent.len(), 3);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn endpoint_patch_omits_untouched_values_and_fails_closed_on_unreadable_settings(
        cx: &mut TestAppContext,
    ) {
        cx.update(crate::init);
        let mut view = None;
        let window = cx.open_window(size(px(1120.), px(900.)), |w, cx| {
            let d = cx.new(|cx| Desktop::empty(w, cx));
            view = Some(d.clone());
            base::Root::new(d, w, cx)
        });
        let root = view.unwrap();
        cx.update_window(window.into(), |_, w, cx| {
            let mut vm = settings("");
            root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
            w.render_frame(cx);
            w.click("ax-edit", cx);
            w.click("ax-submit", cx);
            let Some(Panel::Endpoint { key, model, .. }) = &root.read(cx).ax_panel else {
                panic!()
            };
            assert!(key.read(cx).value().is_empty());
            let id = model.entity_id();
            w.click(("input", id), cx);
            w.input("desk", cx);
            w.click("ax-submit", cx);
            assert_eq!(
                sent(root.read(cx)),
                &Request {
                    model: Some("desk".into()),
                    ..request(Action::Save)
                }
            );
            w.click("ax-test", cx);
            w.click("ax-cancel", cx);
            w.click("ax-clear", cx);
            vm.ax_agent.as_mut().unwrap().settings = Settings::StoreFailed as i32;
            root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
            w.render_frame(cx);
            for id in ["ax-submit", "ax-edit", "ax-add", "ax-reset"] {
                assert!(w.try_find(id).is_none());
            }
            assert_eq!(root.read(cx).sent.len(), 1);
            vm.ax_agent.as_mut().unwrap().settings = Settings::UnknownForm as i32;
            root.update(cx, |d, cx| d.apply(vm, w, cx));
            w.render_frame(cx);
            w.click("ax-reset", cx);
            assert_eq!(root.read(cx).sent.len(), 1);
            w.click("ax-submit", cx);
            assert_eq!(sent(root.read(cx)), &request(Action::ClearKey));
        })
        .unwrap();
    }
}
