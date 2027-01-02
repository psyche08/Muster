//! Pairing and roster controls. The daemon owns invitations and membership.
//! Drafts are bound to the projection that opened them and stay in this window.
use super::*;
use qrcode::{Color, QrCode};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Default)]
pub(super) struct NetworkUi {
    pub(super) setup: Option<Setup>,
    relay: Option<Entity<InputState>>,
    invite: Option<Invite>,
    pub(super) editor: Option<super::access::Editor>,
    pub(super) review: Option<super::access::Review>,
    #[cfg(target_os = "macos")]
    pub(super) orca_installed: bool,
    pub(super) port: Option<Entity<InputState>>,
    pub(super) selector: Option<Entity<InputState>>,
}
pub(super) struct Setup {
    pub(super) invite: Entity<InputState>,
    pub(super) name: Entity<InputState>,
    create: bool,
}
struct Invite {
    code: Option<Rc<QrCode>>,
    copied: bool,
    _clock: Task<()>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub(super) fn input(
    value: &str,
    placeholder: &'static str,
    sensitive: bool,
    w: &mut Window,
    cx: &mut Context<Desktop>,
) -> Entity<InputState> {
    let field = cx.new(|cx| {
        InputState::new(w, cx)
            .placeholder(placeholder)
            .default_value(value.to_owned())
            .masked(sensitive)
    });
    cx.subscribe(&field, |_, _, e: &InputEvent, cx| {
        if matches!(e, InputEvent::Change) {
            cx.notify()
        }
    })
    .detach();
    field
}

fn panel() -> Div {
    col()
        .flex_none()
        .w_full()
        .max_w(px(510.))
        .p_6()
        .gap_3()
        .bg(rgb(0xffffff))
        .border_1()
        .border_color(rgb(LINE))
        .rounded_xl()
}

fn qr(code: Rc<QrCode>) -> impl IntoElement {
    // Draw runs of black modules at integral sizes with a four-module quiet zone.
    let width = code.width();
    let step = (340 / (width + 8)).max(1) as f32;
    let side = px((width + 8) as f32 * step);
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            window.paint_quad(fill(bounds, rgb(0xffffff)));
            for y in 0..width {
                let mut x = 0;
                while x < width {
                    if code[(x, y)] == Color::Light {
                        x += 1;
                        continue;
                    }
                    let start = x;
                    while x < width && code[(x, y)] == Color::Dark {
                        x += 1;
                    }
                    let pos = bounds.origin
                        + point(px((start + 4) as f32 * step), px((y + 4) as f32 * step));
                    window.paint_quad(fill(
                        Bounds::new(pos, size(px((x - start) as f32 * step), px(step))),
                        rgb(0x000000),
                    ));
                }
            }
        },
    )
    .size(side)
    .flex_none()
}

impl Desktop {
    pub(super) fn sync_network(
        &mut self,
        vm: &app::ViewModel,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let old = &self.vm;
        fn identity(v: &app::ViewModel) -> (Option<&str>, Option<&str>) {
            (
                v.self_.as_ref().map(|d| d.device_id.as_str()),
                v.network.as_ref().map(|n| n.network_id.as_str()),
            )
        }
        let ui = &mut self.network;
        if identity(vm) != identity(old) {
            *ui = NetworkUi::default();
        }
        #[cfg(target_os = "macos")]
        {
            fn bundle(v: &app::ViewModel) -> Option<&str> {
                v.application_access
                    .as_ref()
                    .map(|a| a.orca_bundle_id.as_str())
            }
            if identity(vm) != identity(old) || bundle(vm) != bundle(old) {
                // One Launch Services lookup per settings visit. Never launch an app.
                ui.orca_installed = vm.application_access.as_ref().is_some_and(|a| {
                    !a.orca_bundle_id.is_empty()
                        && muster_platform::macos::automation::installed(&a.orca_bundle_id)
                            == Some(true)
                });
            }
        }
        let previous = old.receiver.as_deref();
        if let Some(v) = vm.receiver.as_deref().filter(|v| v.custom_ports) {
            if ui.port.is_none()
                || previous.is_some_and(|p| p.open_ports.len() < v.open_ports.len())
            {
                ui.port = Some(input("", "tcp/443", false, w, cx));
            }
            if ui.selector.is_none() || previous.is_some_and(|p| p.rules.len() < v.rules.len()) {
                ui.selector = Some(input("", "net:tcp/443", false, w, cx));
            }
        } else {
            ui.port = None;
            ui.selector = None;
        }
        if vm.screen() == Screen::Onboarding && vm.network.is_some() && vm.self_.is_some() {
            ui.setup.get_or_insert_with(|| Setup {
                invite: input("", t("Paste invitation", "粘贴邀请内容"), true, w, cx),
                name: input("", t("Network name", "网络名称"), false, w, cx),
                create: false,
            });
        } else {
            ui.setup = None;
        }
        if matches!(vm.screen(), Screen::Onboarding | Screen::Settings)
            && let Some(d) = &vm.self_
        {
            if ui.relay.is_none() || old.self_.as_ref().is_none_or(|prev| d.relay != prev.relay) {
                ui.relay = Some(input(&d.relay, "relay.example.com:9443", false, w, cx));
            }
        } else {
            ui.relay = None;
        }
        if vm.screen() != Screen::Invite || !vm.can_invite || vm.invite.is_none() {
            ui.invite = None;
        } else if (vm.invite != old.invite || ui.invite.is_none())
            && let Some(invite) = &vm.invite
        {
            let end = invite.expires_unix;
            ui.invite = Some(Invite {
                code: QrCode::new(invite.text.as_bytes()).ok().map(Rc::new),
                copied: false,
                _clock: cx.spawn(async move |weak, cx| {
                    while now() < end {
                        cx.background_executor().timer(Duration::from_secs(1)).await;
                        if weak.update(cx, |_, cx| cx.notify()).is_err() {
                            break;
                        }
                    }
                }),
            });
        }
        if ui.editor.as_ref().is_some_and(|e| !e.current(vm))
            || ui.review.as_ref().is_some_and(|r| !r.current(vm))
        {
            ui.editor = None;
            ui.review = None;
            if vm.screen() == old.screen()
                && vm.selected_device == old.selected_device
                && vm.settings_section == old.settings_section
            {
                self.notice = Some(
                    t(
                        "Access changed. Review the current details before editing.",
                        "权限或设备信息已变更，请核对后重新编辑。",
                    )
                    .into(),
                );
            }
        }
    }

    pub(super) fn relay(&self, cx: &Context<Self>) -> Div {
        let mut group = col()
            .gap_2()
            .py_2()
            .child(title(t("Relay server", "中继服务器")));
        let Some(relay) = &self.network.relay else {
            return group;
        };
        let current = self.vm.self_.as_ref().map_or("", |d| d.relay.as_str());
        let text = relay.read(cx).value();
        group = group.child(subtle(t("Changing this address reconnects this device. Joining a network uses the relay in the invite.", "修改地址会重新连接本机。加入网络时将使用邀请中的中继服务器。")));
        group.child(
            row()
                .child(div().flex_1().min_w_0().child(Input::new(relay)))
                .child(
                    Button::new("apply-relay")
                        .small()
                        .label(t("Apply", "应用"))
                        .disabled(self.vm.busy || text.trim().is_empty() || text.trim() == current)
                        .on_click(cx.listener(|this, _, _, cx| {
                            let Some(field) = &this.network.relay else {
                                return;
                            };
                            let field = field.read(cx);
                            if this.vm.busy || field.is_composing() {
                                return;
                            }
                            this.dispatch(
                                It::SetRelay(app::SetRelay {
                                    relay: field.value().trim().into(),
                                }),
                                cx,
                            )
                        })),
                ),
        )
    }

    pub(super) fn network_screen(&self, cx: &Context<Self>) -> impl IntoElement {
        let vm = &self.vm;
        let wrapper = col()
            .size_full()
            .items_center()
            .p_6()
            .bg(rgb(0xf4f8f7))
            .id("pairing")
            .overflow_y_scroll();
        let mut form = panel();
        match vm.screen() {
            Screen::Invite => {
                form = form.child(title(t("Invite a device", "邀请新设备")).text_xl());
                if !vm.can_invite {
                    return wrapper.child(
                        form.child(subtle(t("Invitation unavailable", "当前无法邀请设备"))),
                    );
                }
                let (Some(invite), Some(view)) = (&vm.invite, &self.network.invite) else {
                    return wrapper.child(form.child(subtle(t(
                        "Creating a single-use invite…",
                        "正在生成一次性邀请…",
                    ))));
                };
                let secs = invite.expires_unix.saturating_sub(now());
                if secs > 0 {
                    form = form.child(subtle(t("Scan with Muster or copy the invite to another desktop. Verify the device fingerprint before approval.", "用 Muster 扫码，或复制邀请到另一台电脑。批准前请核对设备指纹。")));
                    if let Some(code) = &view.code {
                        form = form.child(col().items_center().child(qr(code.clone())));
                    }
                    form = form.child(subtle(format!(
                        "{}  {}:{:02}",
                        t("Expires in", "剩余时间"),
                        secs / 60,
                        secs % 60
                    )));
                } else {
                    form = form.child(subtle(t("Invite expired", "邀请已过期")));
                }
                form = form.child(
                    row()
                        .when(secs > 0, |r| {
                            r.child(
                                Button::new("copy-invite")
                                    .primary()
                                    .label(if view.copied {
                                        t("Copied", "已复制")
                                    } else {
                                        t("Copy invite", "复制邀请")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.vm.can_invite
                                            && let Some(invite) = &this.vm.invite
                                            && let Some(view) = &mut this.network.invite
                                            && now() < invite.expires_unix
                                        {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                invite.text.clone(),
                                            ));
                                            view.copied = true;
                                            cx.notify();
                                        }
                                    })),
                            )
                        })
                        .child(action(
                            "renew-invite",
                            t("New invite", "重新生成"),
                            It::ShowInvite(Default::default()),
                            cx,
                        ))
                        .child(action(
                            "review-joins",
                            t("Members", "网络成员"),
                            setting(Section::Members),
                            cx,
                        )),
                );
            }
            Screen::Join => {
                form = form.child(title(t("Join network", "加入网络")).text_xl());
                if let Some(join) = &vm.join {
                    form = form.child(join.message.clone());
                }
                if let Some(device) = &vm.self_ {
                    form = form.child(subtle(device.fingerprint.clone()));
                }
            }
            _ => {
                let (Some(device), Some(setup)) = (&vm.self_, &self.network.setup) else {
                    return wrapper
                        .child(form.child(subtle(t("Loading devices…", "正在加载设备…"))));
                };
                let joining = vm
                    .join
                    .as_ref()
                    .is_some_and(|j| matches!(j.phase.as_str(), "connecting" | "waiting_approval"));
                form = form
                    .child(title(t("Welcome to Muster", "欢迎使用 Muster")).text_2xl())
                    .child(title(device.name.clone()))
                    .child(subtle(device.fingerprint.clone()));
                if let Some(join) = &vm.join
                    && !join.message.is_empty()
                {
                    form = form.child(join.message.clone());
                }
                if joining {
                    return wrapper.child(form);
                }
                let mut tabs = row().mt_3();
                for (create, label) in [
                    (false, t("Join network", "加入网络")),
                    (true, t("Create network", "创建网络")),
                ] {
                    tabs = tabs.child(
                        Button::new(if create { "setup-create" } else { "setup-join" })
                            .small()
                            .label(label)
                            .when(setup.create == create, |b| b.primary())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(s) = &mut this.network.setup {
                                    s.create = create;
                                    cx.notify();
                                }
                            })),
                    );
                }
                let create = setup.create;
                let field = if create { &setup.name } else { &setup.invite };
                form = form.child(tabs).child(subtle(if create {
                    t("Choose a name and check the relay below. This device will administer the new network.", "输入名称并确认下方中继服务器。本机将成为新网络的管理员。")
                } else {
                    t("Use the one-time invitation from the network administrator.", "粘贴网络管理员发来的一次性邀请。")
                })).child(Input::new(field))
                  .child(Button::new("setup-submit").primary().label(if create { t("Create", "创建") } else { t("Request to join", "申请加入") })
                    .disabled(vm.busy || field.read(cx).value().trim().is_empty())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let (Some(s), Some(device)) = (&this.network.setup, &this.vm.self_) else { return; };
                        if this.vm.busy || s.create != create { return; }
                        let field = if create { &s.name } else { &s.invite }.read(cx);
                        let value = field.value().trim().to_owned();
                        if field.is_composing() || value.is_empty() { return; }
                        let it = if create {
                            It::CreateNetwork(app::CreateNetwork { name: value, ..Default::default() })
                        } else {
                            It::JoinNetwork(app::JoinNetwork { invite_text: value, device_name: device.name.clone(), device_kind: device.kind.clone() })
                        };
                        this.dispatch(it, cx);
                    })));
                if create {
                    form = form.child(self.relay(cx));
                }
            }
        }
        wrapper.child(form)
    }
}
