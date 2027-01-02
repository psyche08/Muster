//! Host-only configuration, separate from the selected device's task browser.
use super::*;
use network::input;
use std::collections::BTreeSet;
use v1::{
    MulticaRequest as Request, MulticaService as Service, MulticaStatus as Status,
    multica_request::Action, multica_route::Kind as RouteKind,
};
pub(super) struct Share {
    original: Service,
    device: String,
    enabled: bool,
    ids: BTreeSet<String>,
}

pub(super) struct Draft {
    original: Status,
    form: Form,
}
enum Form {
    Config {
        fields: [Entity<InputState>; 5],
        keep: bool,
        confirm: bool,
    },
    Route {
        provider: String,
        kind: i32,
        path: Entity<InputState>,
        gateway: String,
    },
}
fn status(vm: &app::ViewModel) -> Option<&Status> {
    vm.multica.as_ref().filter(|s| {
        s.supported
            && vm.screen() == Screen::Settings
            && vm
                .settings_section
                .as_ref()
                .is_some_and(|v| v.section() == Section::Integrations)
    })
}

fn read(field: &Entity<InputState>, cx: &App) -> Option<String> {
    let v = field.read(cx);
    (!v.is_composing()).then(|| v.value().trim().to_owned())
}

impl Draft {
    fn request(&self, action: Action, cx: &App) -> Option<It> {
        let s = &self.original;
        let mut req = Request {
            action: action as i32,
            ..Default::default()
        };
        match (&self.form, action) {
            (
                Form::Config {
                    fields,
                    keep,
                    confirm,
                },
                Action::Install | Action::Save,
            ) => {
                if action == Action::Install && (!confirm || s.installed || s.migration_required) {
                    return None;
                }
                req.container_name = if s.installed {
                    s.container_name.clone()
                } else {
                    read(&fields[0], cx)?
                };
                req.data_dir = read(&fields[1], cx)?;
                req.installer_url = read(&fields[2], cx)?;
                req.server_url = read(&fields[3], cx)?;
                req.app_url = read(&fields[4], cx)?;
                req.keep_alive = *keep;
            }
            (
                Form::Route {
                    provider,
                    kind,
                    path,
                    gateway,
                },
                Action::Route,
            ) if s.installed => {
                let observed = s.routes.iter().find(|v| v.provider == *provider)?;
                let kind =
                    RouteKind::try_from(observed.choices.iter().find(|c| c.kind == *kind)?.kind)
                        .ok()?;
                let mut route = v1::MulticaRoute {
                    provider: provider.clone(),
                    kind: kind as i32,
                    ..Default::default()
                };
                if kind == RouteKind::Custom {
                    route.custom_path = read(path, cx)?
                }
                if kind == RouteKind::MusterGateway {
                    route.gateway_version = observed
                        .gateways
                        .iter()
                        .find(|g| g.version == *gateway && !g.version.is_empty())?
                        .version
                        .clone();
                }
                req.route = Some(route);
            }
            _ => return None,
        }
        Some(It::Multica(req))
    }
    fn render(&self, cx: &Context<Desktop>) -> Div {
        let s = &self.original;
        let mut body = col().gap_2();
        let mut buttons = row().flex_wrap().child(
            Button::new("leave-config")
                .small()
                .label(t("Cancel", "取消"))
                .on_click(cx.listener(|d, _, _, cx| {
                    d.tasks.admin = None;
                    cx.notify()
                })),
        );
        let commit = |id: &'static str, label: &'static str, op: Action| {
            Button::new(id)
                .label(label)
                .small()
                .primary()
                .disabled(self.request(op, cx).is_none())
                .on_click(cx.listener(move |d, _, _, cx| {
                    if let Some(form) = d.tasks.admin.as_ref()
                        && status(&d.vm) == Some(&form.original)
                        && let Some(intent) = form.request(op, cx)
                    {
                        d.tasks.admin = None;
                        d.dispatch(intent, cx)
                    }
                }))
        };
        match &self.form {
            Form::Config {
                fields,
                keep,
                confirm,
            } => {
                for (i, label) in [
                    t("Container", "容器名称"),
                    t("Data directory", "数据目录"),
                    t("Installer URL", "安装地址"),
                    t("Server URL", "服务端地址"),
                    t("App URL", "应用地址"),
                ]
                .into_iter()
                .enumerate()
                {
                    if i == 0 && s.installed {
                        body = body.child(subtle(s.container_name.clone()));
                        continue;
                    }
                    body = body.child(subtle(label)).child(Input::new(&fields[i]));
                }
                body = body.child(
                    row().child(
                        Button::new("keep-running")
                            .small()
                            .label(if *keep {
                                t("✓ Keep running", "✓ 保持运行")
                            } else {
                                t("Keep running", "保持运行")
                            })
                            .on_click(cx.listener(|d, _, _, cx| {
                                if let Some(Form::Config { keep, .. }) =
                                    d.tasks.admin.as_mut().map(|v| &mut v.form)
                                {
                                    *keep = !*keep;
                                    cx.notify()
                                }
                            })),
                    ),
                );
                buttons = buttons.child(commit(
                    "save-config",
                    t("Save configuration", "保存配置"),
                    Action::Save,
                ));
                if !s.installed && !s.migration_required {
                    if *confirm {
                        body=body.child(subtle(t("Install a local container using the installer above. Closing this page will not stop installation.","将通过上方安装地址在本机安装容器。关闭页面不会中断安装。")));
                        buttons = buttons.child(commit(
                            "install-now",
                            t("Confirm installation", "确认安装"),
                            Action::Install,
                        ));
                    } else {
                        buttons = buttons.child(
                            Button::new("review-install")
                                .small()
                                .label(t("Install…", "安装…"))
                                .on_click(cx.listener(|d, _, _, cx| {
                                    if let Some(Form::Config { confirm, .. }) =
                                        d.tasks.admin.as_mut().map(|v| &mut v.form)
                                    {
                                        *confirm = true;
                                        cx.notify()
                                    }
                                })),
                        );
                    }
                }
            }
            Form::Route {
                provider,
                kind,
                path,
                gateway,
            } => {
                let Some(route) = s.routes.iter().find(|v| v.provider == *provider) else {
                    return body;
                };
                body = body.child(title(route.title.clone())).child(subtle(t(
                    "Changes apply to new tasks only.",
                    "更改仅影响新任务。",
                )));
                let mut options = row().flex_wrap();
                for (i, c) in route.choices.iter().enumerate() {
                    let k = c.kind;
                    options = options.child(
                        Button::new(("route-kind", i))
                            .small()
                            .label(c.title.clone())
                            .when(*kind == k, |b| b.primary())
                            .on_click(cx.listener(move |d, _, _, cx| {
                                if let Some(Form::Route { kind, .. }) =
                                    d.tasks.admin.as_mut().map(|v| &mut v.form)
                                {
                                    *kind = k;
                                    cx.notify()
                                }
                            })),
                    );
                }
                body = body.child(options);
                if let Some(choice) = route.choices.iter().find(|c| c.kind == *kind) {
                    body = body.child(subtle(choice.detail.clone()));
                }
                if *kind == RouteKind::Custom as i32 {
                    body = body.child(Input::new(path));
                }
                if *kind == RouteKind::MusterGateway as i32 {
                    for (i, g) in route.gateways.iter().enumerate() {
                        let version = g.version.clone();
                        let loc = if g.external {
                            t("External", "外部")
                        } else {
                            "LAN / VNet"
                        };
                        body = body.child(
                            Button::new(("task-model", i))
                                .small()
                                .label(format!("{} · {}", g.name, loc))
                                .when(*gateway == version, |b| b.primary())
                                .on_click(cx.listener(move |d, _, _, cx| {
                                    if let Some(Form::Route { gateway, .. }) =
                                        d.tasks.admin.as_mut().map(|v| &mut v.form)
                                    {
                                        gateway.clone_from(&version);
                                        cx.notify()
                                    }
                                })),
                        );
                    }
                }
                buttons = buttons.child(commit(
                    "save-task-route",
                    t("Save route", "保存通道"),
                    Action::Route,
                ));
            }
        }
        body.child(buttons)
    }
}

impl Panel {
    pub(super) fn sync_admin(&mut self, vm: &app::ViewModel) {
        if self
            .admin
            .as_ref()
            .is_some_and(|a| status(vm) != Some(&a.original))
        {
            self.admin = None;
        }
        if self.share.as_ref().is_some_and(|a| {
            !current(vm).is_some_and(|(m, p)| {
                m.selected_is_local
                    && m.selected_device == a.device
                    && m.local_service.as_ref() == Some(&a.original)
                    && !p.busy
                    && p.error.is_empty()
            })
        }) {
            self.share = None;
        }
    }
}

impl Desktop {
    pub(in crate::live) fn task_settings(&self, s: &Status, cx: &Context<Self>) -> Div {
        let mut body = card()
            .gap_2()
            .child(
                row()
                    .child(title(format!("Multica   {}", s.version)).flex_1())
                    .child(
                        action(
                            "check-multica",
                            t("Check", "检查"),
                            It::Multica(Request::default()),
                            cx,
                        )
                        .disabled(s.busy),
                    ),
            )
            .child(subtle(s.message.clone()));
        if s.migration_required {
            body = body.child(subtle(t(
                "Complete the offline data migration before changing the data directory.",
                "更改数据目录前，请先完成离线迁移。",
            )));
        }
        if let Some(progress) = &s.installation {
            body = body.child(title(progress.stage.clone())).child(
                div()
                    .id("installation-log")
                    .max_h(px(200.))
                    .overflow_y_scroll()
                    .child(subtle(progress.log.clone())),
            );
        }
        if let Some(a) = &self.tasks.admin {
            return body.child(a.render(cx));
        }
        let busy = s.busy || s.installation.as_ref().is_some_and(|p| p.busy);
        body = body.child(
            row().child(
                Button::new("multica-config")
                    .small()
                    .label(t("Configure…", "配置…"))
                    .disabled(busy)
                    .on_click(cx.listener(|d, _, w, cx| {
                        if let Some(s) = status(&d.vm).filter(|s| !s.busy) {
                            let fields = [
                                &s.container_name,
                                &s.data_dir,
                                &s.installer_url,
                                &s.server_url,
                                &s.app_url,
                            ]
                            .map(|v| input(v, "", false, w, cx));
                            d.tasks.admin = Some(Draft {
                                original: s.clone(),
                                form: Form::Config {
                                    fields,
                                    keep: s.keep_alive,
                                    confirm: false,
                                },
                            });
                            cx.notify()
                        }
                    })),
            ),
        );
        if !s.login_command.is_empty() {
            let text = s.login_command.clone();
            body = body.child(subtle(text.clone())).child(
                Button::new("copy-login")
                    .small()
                    .label(t("Copy login command", "复制登录命令"))
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()))
                    }),
            );
        }
        for (i, r) in s.routes.iter().enumerate() {
            let provider = r.provider.clone();
            body = body
                .child(
                    row()
                        .child(title(r.title.clone()))
                        .child(subtle(r.effective.clone()).flex_1().min_w_0())
                        .child(
                            Button::new(("task-route", i))
                                .label(t("Route…", "选择通道…"))
                                .small()
                                .disabled(busy || !s.installed)
                                .on_click(cx.listener(move |d, _, w, cx| {
                                    if let Some(s) =
                                        status(&d.vm).filter(|s| !s.busy && s.installed)
                                        && let Some(r) =
                                            s.routes.iter().find(|r| r.provider == provider)
                                    {
                                        let route = r.route.clone().unwrap_or_default();
                                        let path = input(
                                            &route.custom_path,
                                            t(
                                                "Absolute path to executable",
                                                "可执行文件的绝对路径",
                                            ),
                                            false,
                                            w,
                                            cx,
                                        );
                                        d.tasks.admin = Some(Draft {
                                            original: s.clone(),
                                            form: Form::Route {
                                                provider: provider.clone(),
                                                kind: route.kind,
                                                path,
                                                gateway: route.gateway_version,
                                            },
                                        });
                                        cx.notify()
                                    }
                                })),
                        ),
                )
                .when(!r.message.is_empty(), |b| {
                    b.child(subtle(r.message.clone()))
                });
        }
        body
    }

    pub(super) fn sharing(&self, s: &Service, p: &Page, cx: &Context<Self>) -> Div {
        let Some(draft) = &self.tasks.share else {
            return row().child(subtle(s.message.clone()).flex_1()).child(
                Button::new("task-sharing")
                    .small()
                    .label(t("Sharing…", "共享设置…"))
                    .disabled(p.busy || !p.error.is_empty())
                    .on_click(cx.listener(|d, _, _, cx| {
                        if let Some((m, _)) = current(&d.vm)
                            && m.selected_is_local
                            && let Some(s) = m.local_service.as_ref().filter(|s| s.can_manage)
                        {
                            d.tasks.share = Some(Share {
                                original: s.clone(),
                                device: m.selected_device.clone(),
                                enabled: s.offered,
                                ids: s.workspaces.iter().cloned().collect(),
                            });
                            cx.notify()
                        }
                    })),
            );
        };
        let mut body = card()
            .gap_2()
            .child(title(t(
                "Share read-only with permitted devices",
                "向获授权的设备提供只读访问",
            )))
            .child(
                Button::new("offer-tasks")
                    .small()
                    .label(if draft.enabled {
                        t("Enabled", "已启用")
                    } else {
                        t("Off", "已关闭")
                    })
                    .when(draft.enabled, |b| b.primary())
                    .on_click(cx.listener(|d, _, _, cx| {
                        if let Some(a) = &mut d.tasks.share {
                            a.enabled = !a.enabled;
                            cx.notify()
                        }
                    })),
            );
        let mut options = row().flex_wrap();
        let retained = draft
            .original
            .workspaces
            .iter()
            .filter(|id| !p.workspaces.iter().any(|w| w.id == **id))
            .map(|id| (id, id));
        for (i, (id, name)) in p
            .workspaces
            .iter()
            .map(|w| (&w.id, &w.name))
            .chain(retained)
            .enumerate()
        {
            let id = id.clone();
            options = options.child(
                Button::new(("share-space", i))
                    .small()
                    .label(name.clone())
                    .when(draft.ids.contains(&id), |b| b.primary())
                    .on_click(cx.listener(move |d, _, _, cx| {
                        if let Some(a) = &mut d.tasks.share {
                            if !a.ids.remove(&id) {
                                a.ids.insert(id.clone());
                            }
                            cx.notify()
                        }
                    })),
            );
        }
        body = body.child(options);
        body.child(
            row()
                .child(
                    Button::new("cancel-sharing")
                        .small()
                        .label(t("Cancel", "取消"))
                        .on_click(cx.listener(|d, _, _, cx| {
                            d.tasks.share = None;
                            cx.notify()
                        })),
                )
                .child(
                    Button::new("save-sharing")
                        .small()
                        .primary()
                        .label(t("Save sharing", "保存共享设置"))
                        .disabled(draft.enabled && draft.ids.is_empty())
                        .on_click(cx.listener(|d, _, _, cx| {
                            if let Some(a) = d.tasks.share.take()
                                && let Some((m, _)) = current(&d.vm)
                                && m.selected_is_local
                                && m.selected_device == a.device
                                && m.local_service.as_ref() == Some(&a.original)
                                && (!a.enabled || !a.ids.is_empty())
                            {
                                d.dispatch(
                                    It::MulticaService(v1::MulticaServiceRequest {
                                        action: v1::multica_service_request::Action::Save as i32,
                                        offered: a.enabled,
                                        workspaces: a.ids.into_iter().collect(),
                                    }),
                                    cx,
                                );
                            }
                        })),
                ),
        )
    }
}
