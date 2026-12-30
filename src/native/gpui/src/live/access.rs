//! Edit a snapshot of the exact items projected by shared Rust. Never look
//! up a submission by row index or infer administrative rights from a role.
use super::*;
use muster_proto::v1;
use settings::card;
use std::collections::BTreeSet;
mod local;
pub(super) use local::Review;

#[derive(Clone, Copy, PartialEq)]
enum Presence {
    Enroll,
    EnrollAndGrant,
    Revoke,
}
impl Presence {
    fn label(self) -> &'static str {
        match self {
            Self::Enroll => t("Enroll current key", "登记当前密钥"),
            Self::EnrollAndGrant => t("Enroll and grant locked control", "登记并授予锁屏控制权限"),
            Self::Revoke => t("Revoke enrollment", "撤销登记"),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Review,
    Scopes,
    Rename,
    Remove,
    Presence { enrolled: bool, change: Presence },
}

#[derive(Clone, PartialEq)]
struct Subject {
    device: String,
    name: String,
    fingerprint: String,
    role: String,
    scopes: Vec<String>,
    request: Option<v1::PendingJoin>,
}
impl Subject {
    fn member(m: &v1::MemberView) -> Self {
        Self {
            device: m.device_id.clone(),
            name: m.name.clone(),
            fingerprint: m.fingerprint.clone(),
            role: m.role.clone(),
            scopes: m.scopes.clone(),
            request: None,
        }
    }
    fn join(p: &v1::PendingJoin) -> Self {
        Self {
            device: p.device_id.clone(),
            name: p.name.clone(),
            fingerprint: p.fingerprint.clone(),
            role: String::new(),
            scopes: Vec::new(),
            request: Some(p.clone()),
        }
    }
}
pub(super) struct Editor {
    action: Action,
    who: Subject,
    original: Option<app::AccessView>,
    selected: BTreeSet<String>,
    role: String,
    clear_ports: bool,
    name: Option<Entity<InputState>>,
}

fn offered(view: &app::AccessView) -> impl Iterator<Item = &app::AccessItem> {
    view.sections
        .iter()
        .flat_map(|s| s.toggle.iter().chain(&s.items))
}

impl Editor {
    pub(super) fn current(&self, vm: &app::ViewModel) -> bool {
        if let Some(request) = &self.who.request {
            return vm.screen() == Screen::Settings
                && vm
                    .settings_section
                    .as_ref()
                    .is_some_and(|s| s.section() == Section::Members)
                && vm.can_invite
                && vm.pending.contains(request)
                && vm.join_access == self.original;
        }
        vm.screen() == Screen::Device
            && vm.selected_device == self.who.device
            && vm
                .network
                .iter()
                .flat_map(|n| &n.members)
                .any(|m| Subject::member(m) == self.who)
            && vm
                .device_actions
                .as_ref()
                .is_some_and(|a| match self.action {
                    Action::Scopes => a.can_edit_access && vm.device_access == self.original,
                    Action::Remove => a.can_remove,
                    Action::Rename => a.can_rename,
                    Action::Presence { enrolled, change } => {
                        a.presence_enrolled == Some(enrolled)
                            && (change != Presence::Revoke || enrolled)
                    }
                    Action::Review => false,
                })
    }

    fn request(&self, reject: bool, cx: &App) -> Option<It> {
        let device_id = self.who.device.clone();
        let scopes = self.selected.iter().cloned().collect();
        Some(match self.action {
            Action::Presence { change, .. } => It::SetMemberPresence(v1::NetworkPresenceRequest {
                device_id,
                grant_locked_control: change == Presence::EnrollAndGrant,
                revoke: change == Presence::Revoke,
            }),
            Action::Remove => It::RemoveDevice(app::RemoveDevice { device_id }),
            Action::Rename => {
                let input = self.name.as_ref()?.read(cx);
                let name = input.value().trim().to_owned();
                if input.is_composing() || name.is_empty() || name == self.who.name {
                    return None;
                }
                It::RenameDevice(v1::NetworkRenameRequest { device_id, name })
            }
            Action::Review => {
                // In NetworkDecide an empty vector keeps the candidate's
                // requested permissions. It cannot express "approve with none".
                if !reject && (self.original.is_none() || self.selected.is_empty()) {
                    return None;
                }
                It::DecideJoin(app::DecideJoin {
                    device_id,
                    approve: !reject,
                    scopes: if reject { vec![] } else { scopes },
                    reason: String::new(),
                })
            }
            Action::Scopes => It::SetScopes(app::SetScopes {
                device_id,
                scopes,
                clear_saved_port_rules: self.clear_ports,
                role: if self.role == self.who.role {
                    String::new()
                } else {
                    self.role.clone()
                },
            }),
        })
    }

    fn commit(
        &self,
        reject: bool,
        label: &'static str,
        d: &Desktop,
        cx: &Context<Desktop>,
    ) -> Button {
        Button::new(if reject {
            "reject-request"
        } else {
            "confirm-member"
        })
        .small()
        .label(label)
        .disabled(d.vm.busy || self.request(reject, cx).is_none())
        .on_click(cx.listener(move |this, _, _, cx| {
            let Some(e) = &this.network.editor else {
                return;
            };
            if !this.vm.busy
                && e.current(&this.vm)
                && let Some(it) = e.request(reject, cx)
            {
                this.network.editor = None;
                this.dispatch(it, cx);
            }
        }))
    }

    pub(super) fn render(&self, d: &Desktop, cx: &Context<Desktop>) -> Div {
        let mut detail = col().gap_3().child(
            card()
                .gap_2()
                .child(
                    row()
                        .child(title(self.who.name.clone()).flex_1().truncate())
                        .child(
                            Button::new("cancel-member")
                                .label(t("Cancel", "取消"))
                                .small()
                                .ghost()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.network.editor = None;
                                    cx.notify();
                                })),
                        ),
                )
                .child(subtle(self.who.fingerprint.clone())),
        );
        let label = match self.action {
            Action::Presence { change, .. } => {
                detail = detail.child(card().gap_2()
                    .child(title(change.label()))
                    .child(subtle(match change {
                        Presence::Enroll => t(
                            "Check the device fingerprint above. Request enrollment of its current Presence key. Existing grants stay unchanged.",
                            "请核对上方设备指纹。登记这台设备当前的 Presence 密钥，保留原有权限。"),
                        Presence::EnrollAndGrant => t(
                            "Check the device fingerprint above. This also grants locked control. The receiving device must allow it and the relevant service.",
                            "请核对上方设备指纹。这也会授予锁屏控制权限。接收端仍需允许锁屏控制和对应服务。"),
                        Presence::Revoke => t(
                            "Revoke the Presence key enrolled after pairing. This keeps the device paired and leaves other grants, including locked control, unchanged.",
                            "撤销配对后登记的 Presence 密钥。设备保留配对，包括锁屏控制在内的其他权限保持不变。"),
                    })));
                match change {
                    Presence::Enroll => t("Confirm enrollment", "确认登记"),
                    Presence::EnrollAndGrant => t("Confirm enrollment and grant", "确认登记并授权"),
                    Presence::Revoke => t("Confirm revocation", "确认撤销"),
                }
            }
            Action::Remove => {
                detail = detail.child(t("Removing this device revokes its network access. It will need a new invitation to rejoin.",
                    "移除后，这台设备将失去网络访问权限。重新加入需要新邀请。"));
                t("Confirm removal", "确认移除")
            }
            Action::Rename => {
                detail = detail.child(Input::new(self.name.as_ref().unwrap()));
                t("Save name", "保存名称")
            }
            Action::Review => {
                detail = detail.child(t(
                    "Check the fingerprint on the joining device before you approve it.",
                    "批准前，请在申请加入的设备上核对指纹。",
                ));
                t("Approve and add", "批准加入")
            }
            Action::Scopes => {
                let mut choices = row().child(title(t("Network role", "网络角色")).flex_1());
                for (role, label) in [
                    ("member", t("Member", "成员")),
                    ("admin", t("Administrator", "管理员")),
                ] {
                    choices = choices.child(
                        Button::new(role)
                            .label(label)
                            .small()
                            .when(self.role == role, |b| b.primary())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(e) = &mut this.network.editor {
                                    e.role = role.into();
                                    cx.notify();
                                }
                            })),
                    );
                }
                detail = detail.child(card().child(choices));
                t("Save access", "保存权限")
            }
        };
        if let Some(view) = &self.original {
            for (i, s) in view.sections.iter().enumerate() {
                let mut choices = row().flex_wrap().py_1();
                let enabled = s
                    .toggle
                    .as_ref()
                    .is_some_and(|t| self.selected.contains(&t.scope));
                for (j, item) in s.toggle.iter().chain(&s.items).enumerate() {
                    let key = item.scope.clone();
                    let on = self.selected.contains(&key);
                    choices = choices.child(
                        Button::new(format!("grant-{i}-{j}"))
                            .small()
                            .label(format!("{}{}", if on { "✓ " } else { "" }, item.label))
                            .when(on, |b| b.primary())
                            .disabled(item.requires_toggle && !enabled)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(e) = &mut this.network.editor {
                                    if !e.selected.remove(&key) {
                                        e.selected.insert(key.clone());
                                    }
                                    cx.notify();
                                }
                            })),
                    );
                }
                if s.id == "network" && view.has_saved_port_rules {
                    choices = choices.child(
                        Button::new("clear-ports")
                            .small()
                            .label(t("Clear saved port rules", "清除已保存的端口规则"))
                            .when(self.clear_ports, |b| b.primary())
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(e) = &mut this.network.editor {
                                    e.clear_ports = !e.clear_ports;
                                    cx.notify();
                                }
                            })),
                    );
                }
                detail = detail.child(
                    card()
                        .child(title(s.title.clone()))
                        .child(choices)
                        .when(!s.footer.is_empty(), |g| g.child(subtle(s.footer.clone()))),
                );
            }
        }
        let mut buttons = row()
            .flex_wrap()
            .child(self.commit(false, label, d, cx).when(
                !matches!(
                    self.action,
                    Action::Remove
                        | Action::Presence {
                            change: Presence::Revoke,
                            ..
                        }
                ),
                |b| b.primary(),
            ));
        if self.action == Action::Review {
            if self.selected.is_empty() {
                detail = detail.child(subtle(t("An empty list would keep the requested permissions. Select permissions before approving.",
                    "空列表会沿用申请方请求的权限。请选择权限后再批准。")));
            }
            buttons = buttons.child(self.commit(true, t("Reject", "拒绝"), d, cx));
        }
        detail.child(buttons)
    }
}

fn edit(
    id: impl Into<ElementId>,
    label: &'static str,
    who: Subject,
    action: Action,
    cx: &Context<Desktop>,
) -> Button {
    Button::new(id)
        .label(label)
        .small()
        .on_click(cx.listener(move |d, _, w, cx| {
            let original = match action {
                Action::Review => d.vm.join_access.clone(),
                Action::Scopes => d.vm.device_access.clone(),
                _ => None,
            };
            let selected = original
                .iter()
                .flat_map(offered)
                .filter(|i| i.granted)
                .map(|i| i.scope.clone())
                .collect();
            let editor = Editor {
                action,
                who: who.clone(),
                original,
                selected,
                clear_ports: false,
                role: who.role.clone(),
                name: (action == Action::Rename)
                    .then(|| network::input(&who.name, t("Device name", "设备名称"), false, w, cx)),
            };
            if editor.current(&d.vm) && !d.vm.busy {
                d.network.editor = Some(editor);
                cx.notify();
            }
        }))
}

impl Desktop {
    pub(super) fn presence_controls(
        &self,
        member: &v1::MemberView,
        enrolled: bool,
        cx: &Context<Self>,
    ) -> Div {
        let mut choices = row().flex_wrap();
        for (id, change) in [
            ("presence-enroll", Presence::Enroll),
            ("presence-with-control", Presence::EnrollAndGrant),
            ("presence-revoke", Presence::Revoke),
        ] {
            if change != Presence::Revoke || enrolled {
                choices = choices.child(
                    edit(
                        id,
                        change.label(),
                        Subject::member(member),
                        Action::Presence { enrolled, change },
                        cx,
                    )
                    .disabled(self.vm.busy),
                );
            }
        }
        card()
            .gap_2()
            .child(
                row()
                    .child(title(t("Presence key", "Presence 密钥")).flex_1())
                    .child(subtle(if enrolled {
                        t("Enrolled", "已登记")
                    } else {
                        t("Available to enroll", "可登记")
                    })),
            )
            .child(choices)
    }

    pub(super) fn invitations(&self, cx: &Context<Self>) -> Div {
        let mut rows = col().gap_2();
        if !self.vm.can_invite {
            return rows;
        }
        rows = rows.child(
            row().child(
                action(
                    "invite-device",
                    t("Invite device", "邀请设备"),
                    It::ShowInvite(Default::default()),
                    cx,
                )
                .primary(),
            ),
        );
        for (i, p) in self.vm.pending.iter().enumerate() {
            rows = rows.child(
                card().child(
                    row()
                        .child(
                            col()
                                .flex_1()
                                .min_w_0()
                                .child(title(format!("{} · {}", p.name, p.kind)).truncate())
                                .child(subtle(p.fingerprint.clone())),
                        )
                        .child(edit(
                            ("review-join", i),
                            t("Review", "审批"),
                            Subject::join(p),
                            Action::Review,
                            cx,
                        )),
                ),
            );
        }
        rows
    }

    pub(super) fn member_actions(&self, member: &v1::MemberView, cx: &Context<Self>) -> Div {
        let mut choices = row().flex_wrap();
        let Some(a) = &self.vm.device_actions else {
            return choices;
        };
        for (show, id, label, act) in [
            (
                a.can_edit_access && self.vm.device_access.is_some(),
                "edit-grants",
                t("Edit access", "编辑权限"),
                Action::Scopes,
            ),
            (
                a.can_rename,
                "rename-device",
                t("Rename", "重命名"),
                Action::Rename,
            ),
            (
                a.can_remove,
                "remove-device",
                t("Remove…", "移除设备…"),
                Action::Remove,
            ),
        ] {
            if show {
                choices = choices.child(
                    edit(id, label, Subject::member(member), act, cx).disabled(self.vm.busy),
                );
            }
        }
        choices
    }
}
