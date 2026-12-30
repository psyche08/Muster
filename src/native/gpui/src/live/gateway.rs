//! Local forms for GatewaySettings. Fetches, account login, tests and saves
//! always go through AppCore. No endpoint is contacted by the viewer.
mod provider;
mod route;
#[cfg(test)]
mod tests;
use super::*;
use muster_proto::v1::{
    LlmConfig, LlmDeviceTarget, LlmGateway, LlmInspection, LlmMember, LlmRoute,
};
use network::input;
use settings::card;

pub(super) struct Editor {
    revision: String,
    draft: Draft,
    saving: bool,
}

enum Draft {
    Provider(Provider),
    Route(Route),
    Confirm(Confirmation),
}

enum Confirmation {
    DeleteProvider(String),
    DeleteRoute(String),
    Test(String),
    Login(String),
    ClearDiagnostics,
}

struct Provider {
    value: LlmGateway,
    name: Entity<InputState>,
    url: Entity<InputState>,
    prefix: Entity<InputState>,
    port: Entity<InputState>,
    key: Entity<InputState>,
}

struct Route {
    value: LlmRoute,
    name: Entity<InputState>,
    seconds: Entity<InputState>,
    members: Vec<Member>,
}

struct Member {
    value: LlmMember,
    model: Entity<InputState>,
}

impl Member {
    fn new(value: LlmMember, w: &mut Window, cx: &mut Context<Desktop>) -> Self {
        Self {
            model: input(&value.model, t("Model ID", "模型 ID"), false, w, cx),
            value,
        }
    }
}

fn value(field: &Entity<InputState>, cx: &App) -> Option<String> {
    let field = field.read(cx);
    (!field.is_composing()).then(|| field.value().trim().to_owned())
}

fn intent(request: app::GatewaySettings) -> It {
    It::GatewaySettings(request)
}
fn heading(text: &'static str) -> Div {
    title(text).text_base().mt_2().flex_1()
}

fn begin(d: &mut Desktop, make: impl FnOnce() -> Draft, cx: &mut Context<Desktop>) {
    if let Some(c) =
        d.vm.gateway
            .as_ref()
            .filter(|g| g.supported && !g.busy)
            .and_then(|g| g.config.as_ref())
    {
        d.gateway_editor = Some(Editor {
            revision: c.revision.clone(),
            draft: make(),
            saving: false,
        });
        cx.notify();
    }
}

fn confirm(
    id: impl Into<ElementId>,
    label: &'static str,
    task: impl Fn() -> Confirmation + 'static,
    cx: &Context<Desktop>,
) -> Button {
    Button::new(id)
        .small()
        .label(label)
        .on_click(cx.listener(move |d, _, _, cx| {
            begin(d, || Draft::Confirm(task()), cx);
        }))
}

fn change(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
    f: impl Fn(&mut Draft, &mut Window, &mut Context<Desktop>) + 'static,
    cx: &Context<Desktop>,
) -> Button {
    Button::new(id)
        .small()
        .label(label)
        .when(selected, |b| b.primary())
        .on_click(cx.listener(move |d, _, w, cx| {
            if let Some(e) = &mut d.gateway_editor {
                f(&mut e.draft, w, cx);
                cx.notify();
            }
        }))
}

fn provider_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    item: Option<LlmGateway>,
    cx: &Context<Desktop>,
) -> Button {
    Button::new(id)
        .small()
        .label(label)
        .on_click(cx.listener(move |d, _, w, cx| {
            let mut g = item.clone().unwrap_or_default();
            if g.id.is_empty() {
                g.id = uuid::Uuid::new_v4().to_string();
            }
            let device = g.device.as_ref();
            let p = Provider {
                name: input(&g.name, t("Provider name", "服务商名称"), false, w, cx),
                url: input(&g.base_url, "API URL", false, w, cx),
                key: input("", t("New API key", "新 API 密钥"), true, w, cx),
                prefix: input(
                    device.map_or("", |d| d.prefix.as_str()),
                    t("API prefix", "API 前缀"),
                    false,
                    w,
                    cx,
                ),
                port: input(
                    &device.map_or(8000, |d| d.port).to_string(),
                    t("VNet port", "虚拟网端口"),
                    false,
                    w,
                    cx,
                ),
                value: g,
            };
            begin(d, || Draft::Provider(p), cx);
        }))
}

fn route_button(
    id: impl Into<ElementId>,
    label: &'static str,
    route: Option<LlmRoute>,
    cx: &Context<Desktop>,
) -> Button {
    Button::new(id)
        .small()
        .label(label)
        .on_click(cx.listener(move |d, _, w, cx| {
            let mut value = route.clone().unwrap_or_else(|| LlmRoute {
                id: uuid::Uuid::new_v4().to_string(),
                first_content_seconds: 120,
                ..Default::default()
            });
            let r = Route {
                name: input(&value.name, t("Route name", "路由名称"), false, w, cx),
                seconds: input(
                    &value.first_content_seconds.to_string(),
                    t("Seconds", "秒"),
                    false,
                    w,
                    cx,
                ),
                members: value
                    .members
                    .drain(..)
                    .map(|m| Member::new(m, w, cx))
                    .collect(),
                value,
            };
            begin(d, || Draft::Route(r), cx);
        }))
}

impl Editor {
    fn request(&self, c: &LlmConfig, cx: &App) -> Option<app::GatewaySettings> {
        use Confirmation::*;
        if self.revision != c.revision {
            return None;
        }
        let mut req = app::GatewaySettings::default();
        let mut next = c.clone();
        match &self.draft {
            Draft::Provider(p) => p.save(&mut next, &mut req, cx)?,
            Draft::Route(r) => r.save(&mut next, cx)?,
            Draft::Confirm(DeleteProvider(id)) => next.gateways.retain(|g| &g.id != id),
            Draft::Confirm(DeleteRoute(id)) => next.routes.retain(|r| &r.id != id),
            Draft::Confirm(action) => {
                match action {
                    Login(revision) => req.provider_login = revision.clone(),
                    Test(id) => req.test_route = id.clone(),
                    ClearDiagnostics => req.clear_diagnostics = true,
                    _ => unreachable!(),
                }
                return Some(req);
            }
        }
        req.config = Some(Box::new(next));
        Some(req)
    }

    fn render(&self, g: &app::GatewayView, c: &LlmConfig, cx: &Context<Desktop>) -> Div {
        use Confirmation::*;
        let mut content = col().gap_3();
        let mut label = t("Save changes", "保存更改");
        if self.saving {
            return content.child(subtle(t("Saving…", "正在保存…")));
        }
        match &self.draft {
            Draft::Provider(provider) => {
                content = content.child(provider.render(g.inspection.as_deref(), cx))
            }
            Draft::Route(route) => content = content.child(route.render(c, cx)),
            Draft::Confirm(task) => {
                let (question, confirm) = match task {
                    DeleteProvider(id) => (
                        format!(
                            "{} {}",
                            t(
                                "Delete this provider and its saved key?",
                                "删除此服务商及其已保存的密钥？"
                            ),
                            c.gateways
                                .iter()
                                .find(|p| &p.id == id)
                                .map_or("", |p| &p.name)
                        ),
                        t("Delete", "确认删除"),
                    ),
                    DeleteRoute(id) => (
                        format!(
                            "{} {}",
                            t("Remove this route?", "移除此路由？"),
                            c.routes
                                .iter()
                                .find(|r| &r.id == id)
                                .map_or("", |r| &r.name)
                        ),
                        t("Remove", "确认移除"),
                    ),
                    Test(id) => (
                        format!(
                            "{} · {}",
                            c.routes
                                .iter()
                                .find(|r| &r.id == id)
                                .map_or("", |r| &r.name),
                            t(
                                "Send a fixed test prompt? Usage charges may apply.",
                                "发送固定的测试提示词？可能产生模型费用。"
                            )
                        ),
                        t("Run test", "开始测试"),
                    ),
                    Login(revision) => (
                        format!(
                            "{} {}",
                            t(
                                "Open the installed adapter to sign in?",
                                "打开本机扩展登录？"
                            ),
                            g.inspection
                                .iter()
                                .flat_map(|v| &v.adapters)
                                .find(|a| &a.revision == revision)
                                .map_or("", |a| &a.name)
                        ),
                        t("Continue", "继续"),
                    ),
                    ClearDiagnostics => (
                        t(
                            "Clear all recent attempts and usage totals?",
                            "清除近期调用记录和用量统计？",
                        )
                        .to_owned(),
                        t("Clear", "确认清除"),
                    ),
                };
                label = confirm;
                content = content.child(card().child(title(question)));
            }
        }
        content.child(
            row()
                .justify_end()
                .child(
                    Button::new("cancel-provider")
                        .label(t("Cancel", "取消"))
                        .small()
                        .on_click(cx.listener(|d, _, _, cx| {
                            d.gateway_editor = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("save-provider")
                        .primary()
                        .small()
                        .label(label)
                        .disabled(self.saving || g.busy || self.revision != c.revision)
                        .on_click(cx.listener(|d, _, w, cx| {
                            let Some(e) = &d.gateway_editor else {
                                return;
                            };
                            let Some(config) =
                                d.vm.gateway
                                    .as_ref()
                                    .filter(|v| v.supported && !v.busy)
                                    .and_then(|v| v.config.as_ref())
                            else {
                                return;
                            };
                            if e.saving {
                                return;
                            }
                            if let Some(req) = e.request(config, cx) {
                                if matches!(e.draft, Draft::Confirm(_)) {
                                    d.gateway_editor = None;
                                } else if let Some(editor) = &mut d.gateway_editor {
                                    // The secret only participates in this submission. A rejected
                                    // save keeps the other fields editable without retaining it.
                                    if let Draft::Provider(p) = &mut editor.draft {
                                        p.key =
                                            input("", t("New API key", "新 API 密钥"), true, w, cx);
                                    }
                                    editor.saving = true;
                                }
                                d.dispatch(intent(req), cx);
                            } else {
                                d.notice = Some(
                                    t(
                                        "Finish typing and check the numeric fields.",
                                        "请完成输入并检查数字字段。",
                                    )
                                    .into(),
                                );
                                cx.notify();
                            }
                        })),
                ),
        )
    }
}

impl Desktop {
    pub(super) fn sync_gateway(&mut self, vm: &app::ViewModel) {
        if vm.screen() != Screen::Settings
            || vm
                .settings_section
                .as_ref()
                .is_none_or(|s| s.section() != Section::LlmApi)
        {
            self.translation_settings = false;
        }
        if vm.screen() != Screen::Settings || vm.settings_section != self.vm.settings_section {
            self.gateway_editor = None;
            self.model_editor = None;
            self.reset_voice_editor();
        } else if self.gateway_editor.as_ref().is_some_and(|e| e.saving)
            && let Some(g) = vm
                .gateway
                .as_ref()
                .filter(|g| g.supported && !g.busy && g.config.is_some())
        {
            if let Some(e) = &mut self.gateway_editor
                && !g.error.is_empty()
                && g.config.as_ref().is_some_and(|c| c.revision == e.revision)
            {
                e.saving = false;
            } else {
                self.gateway_editor = None;
            }
        } else if let Some(e) = &self.gateway_editor
            && vm
                .gateway
                .as_ref()
                .filter(|g| g.supported)
                .and_then(|g| g.config.as_ref())
                .is_none_or(|c| c.revision != e.revision)
        {
            self.gateway_editor = None;
            self.notice = Some(
                t(
                    "Provider settings changed. Review the current version before editing.",
                    "服务商配置发生变化，请核对后重新编辑。",
                )
                .into(),
            );
        }
    }
    pub(super) fn gateways(&self, cx: &Context<Self>) -> Div {
        let mut content = col().gap_3();
        let Some(g) = &self.vm.gateway else {
            return content;
        };
        if !g.error.is_empty() {
            content = content.child(subtle(g.error.clone()).text_color(rgb(0xab3c2d)));
        }
        let reload = action(
            "refresh-gateways",
            t("Refresh", "刷新"),
            intent(Default::default()),
            cx,
        )
        .disabled(g.busy);
        let Some(c) = g.config.as_deref() else {
            return content.child(reload);
        };
        if let Some(editor) = &self.gateway_editor {
            return content.child(editor.render(g, c, cx));
        }
        let edit = t("Edit", "编辑");
        let remove = t("Delete…", "删除…");
        content = content.child(
            row()
                .child(heading(t("Providers", "服务商")))
                .child(reload)
                .child(
                    provider_button("add-provider", t("Add provider", "添加服务商"), None, cx)
                        .primary()
                        .disabled(g.busy),
                ),
        );
        for (i, p) in c.gateways.iter().enumerate() {
            let id = p.id.clone();
            let mut provider = card().child(
                row()
                    .child(title(p.name.clone()).truncate().flex_1())
                    .when(p.disabled, |v| v.child(subtle(t("Disabled", "已停用"))))
                    .child(
                        action(
                            ("discover", i),
                            t("Fetch models", "获取模型"),
                            intent(app::GatewaySettings {
                                discover: p.id.clone(),
                                ..Default::default()
                            }),
                            cx,
                        )
                        .disabled(g.busy),
                    )
                    .child(
                        provider_button(("provider", i), edit, Some(p.clone()), cx)
                            .disabled(g.busy),
                    )
                    .child(
                        confirm(
                            ("delete-provider", i),
                            remove,
                            move || Confirmation::DeleteProvider(id.clone()),
                            cx,
                        )
                        .ghost()
                        .disabled(g.busy),
                    ),
            );
            if let Some(data) = &g.inspection
                && data.provider == p.id
                && !data.models.is_empty()
            {
                provider = provider.child(subtle(data.models.join(" · ")));
            }
            content = content.child(provider);
        }
        if let Some(info) = &g.inspection {
            for (i, a) in info.adapters.iter().enumerate() {
                let rev = a.revision.clone();
                let mut line = row().child(title(a.name.clone()).flex_1().truncate());
                if a.sso || a.binding.is_empty() {
                    line = line.child(
                        confirm(
                            ("adapter-login", i),
                            t("Sign in…", "登录…"),
                            move || Confirmation::Login(rev.clone()),
                            cx,
                        )
                        .disabled(g.busy),
                    );
                }
                if !a.binding.is_empty() && !c.gateways.iter().any(|p| p.adapter == a.binding) {
                    line = line.child(
                        provider_button(
                            ("adapter", i),
                            t("Add", "添加"),
                            Some(LlmGateway {
                                name: a.name.clone(),
                                adapter: a.binding.clone(),
                                ..Default::default()
                            }),
                            cx,
                        )
                        .disabled(g.busy),
                    );
                }
                content = content.child(card().child(line));
            }
        }
        content = content.child(
            row().child(heading(t("Model routes", "模型路由"))).child(
                route_button("add-route", t("Add route", "添加路由"), None, cx)
                    .disabled(g.busy || c.gateways.is_empty()),
            ),
        );
        if c.routes.is_empty() {
            content = content.child(subtle(t(
                "Add a provider, then arrange models in priority order.",
                "先添加服务商，再按优先顺序设置模型。",
            )));
        }
        for (i, r) in c.routes.iter().enumerate() {
            let id = r.id.clone();
            let test = id.clone();
            let mut detail = card().gap_2().child(
                row()
                    .child(title(r.name.clone()).truncate().flex_1())
                    .when(r.paused, |v| v.child(subtle(t("Paused", "已暂停"))))
                    .child(
                        confirm(
                            ("test-route", i),
                            t("Test…", "测试…"),
                            move || Confirmation::Test(test.clone()),
                            cx,
                        )
                        .disabled(g.busy),
                    )
                    .child(route_button(("route", i), edit, Some(r.clone()), cx).disabled(g.busy))
                    .child(
                        confirm(
                            ("delete-route", i),
                            remove,
                            move || Confirmation::DeleteRoute(id.clone()),
                            cx,
                        )
                        .ghost()
                        .disabled(g.busy),
                    ),
            );
            for (j, m) in r.members.iter().enumerate() {
                let provider = c
                    .gateways
                    .iter()
                    .find(|p| p.id == m.gateway)
                    .map_or("—", |p| &p.name);
                detail = detail.child(subtle(format!(
                    "{}   {}   /   {}   ·   {}",
                    j + 1,
                    provider,
                    m.model,
                    m.protocol
                )));
            }
            content = content.child(detail);
        }
        if let Some(data) = &g.inspection {
            if data.tested {
                content = content
                    .child(subtle(t("Route test passed", "路由测试通过")).text_color(rgb(ACCENT)));
            }
            let mut detail = card().gap_2().child(
                row()
                    .child(heading(t("Recent activity", "近期调用")))
                    .child(
                        confirm(
                            "clear-history",
                            t("Clear…", "清除…"),
                            || Confirmation::ClearDiagnostics,
                            cx,
                        )
                        .ghost()
                        .disabled(g.busy),
                    ),
            );
            for entry in &data.preview {
                detail = detail.child(subtle(entry.clone()));
            }
            for day in &data.usage {
                detail = detail.child(subtle(format!(
                    "{} UTC   ·   {} {}   ·   ↑ {}   ↓ {}   ·   {} {}",
                    day.date,
                    day.requests,
                    t("requests", "次请求"),
                    day.input,
                    day.output,
                    day.unreported,
                    t("unreported", "次未上报")
                )));
            }
            for a in data.attempts.iter().take(50) {
                detail = detail.child(subtle(format!(
                    "{}  ·  {}  /  {}  ·  {} ms  ·  {}",
                    a.route, a.provider, a.model, a.elapsed_ms, a.result
                )));
            }
            content = content.child(detail);
        }
        content
    }
}
