//! Presentation for the local service editor. Only AppCore owns the draft,
//! eligible members, permitted selectors, confirmation and policy submission.
use super::*;
use app::{
    ReceiverAction, ReceiverAudience as Audience, ReceiverRow, ReceiverService as Service,
    ReceiverView, receiver_action::Kind,
};
use settings::card;

#[cfg(test)]
mod tests;

fn name(service: Service) -> &'static str {
    match service {
        Service::Agents => t("Agent sessions", "智能体会话"),
        Service::Terminals => t("Terminals", "Terminal"),
        Service::Desktop => t("Remote desktop", "远程桌面"),
        Service::Network => t("Network services", "网络服务"),
        Service::Tasks => t("External task runtime", "外部任务运行时"),
        _ => t("Service", "服务"),
    }
}

fn audience(service: Service, choice: Audience) -> &'static str {
    match choice {
        Audience::All if service == Service::Desktop => t(
            "All paired desktops · full control",
            "所有已配对桌面设备 · 可控制",
        ),
        Audience::All => t("All paired devices", "所有已配对设备"),
        Audience::Inherit => t("Member permissions", "按成员权限"),
        Audience::Assigned => t("Selected devices", "指定设备"),
        _ => "",
    }
}

fn summary(r: &ReceiverRow) -> String {
    let status = match r.offered {
        Some(true) => t("On", "已开启"),
        Some(false) => t("Off", "已关闭"),
        None if r.service() == Service::Network => t("Saved port rules", "沿用端口规则"),
        None => "",
    };
    [status, audience(r.service(), r.audience())]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("  ·  ")
}

fn request(v: &ReceiverView, s: Service, kind: Kind) -> ReceiverAction {
    ReceiverAction {
        service: s as i32,
        kind: kind as i32,
        revision: v.revision,
        ..Default::default()
    }
}

struct Editor<'a, 'b> {
    v: &'a ReceiverView,
    r: ReceiverRow,
    cx: &'a Context<'b, Desktop>,
}

impl Editor<'_, '_> {
    fn event(&self, k: Kind) -> ReceiverAction {
        request(self.v, self.r.service(), k)
    }

    fn button(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        a: ReceiverAction,
    ) -> Button {
        action(id, label, It::Receiver(a), self.cx).disabled(!self.v.editable)
    }

    fn input(&self, field: &Entity<InputState>, kind: Kind, id: &'static str) -> Div {
        let scope = field.read(self.cx).value().trim().to_owned();
        let disabled = scope.is_empty() || !self.v.editable;
        row()
            .child(div().flex_1().min_w_0().child(Input::new(field).small()))
            .child(
                self.button(
                    id,
                    t("Add", "添加"),
                    ReceiverAction {
                        scope,
                        ..self.event(kind)
                    },
                )
                .disabled(disabled),
            )
    }

    fn options(&self) -> Div {
        let s = self.r.service();
        let mut panel = card().gap_2().child(
            row()
                .flex_wrap()
                .child(title(name(s)).text_lg().flex_1())
                .child(self.button(
                    "receiver-cancel",
                    t("Cancel", "取消"),
                    self.event(Kind::Cancel),
                )),
        );
        if self.v.reviewing {
            if let Some(before) = self.v.services.iter().find(|r| r.service() == s) {
                panel = panel.child(subtle(format!(
                    "{}  {}",
                    t("Current", "当前设置"),
                    summary(before)
                )));
            }
            panel = panel.child(
                title(format!(
                    "{}  {}",
                    t("After saving", "保存后"),
                    summary(&self.r)
                ))
                .text_color(rgb(ACCENT)),
            );
        } else {
            if self.r.offered.is_some() || s == Service::Network {
                let mut offer = row()
                    .flex_wrap()
                    .child(title(t("Offer this service", "提供此服务")).flex_1());
                if self.r.offered.is_none() {
                    offer = offer.child(subtle(t("Using saved ports", "沿用端口规则")));
                }
                for (enabled, label) in [(true, t("On", "开启")), (false, t("Off", "关闭"))] {
                    offer = offer.child(
                        self.button(
                            format!("receiver-offer-{enabled}"),
                            label,
                            ReceiverAction {
                                enabled,
                                ..self.event(Kind::Offer)
                            },
                        )
                        .when(self.r.offered == Some(enabled), |b| b.primary()),
                    );
                }
                panel = panel.child(offer);
            }
            if self.r.audience() != Audience::Unspecified {
                let mut group = row().flex_wrap();
                for choice in [Audience::Inherit, Audience::Assigned, Audience::All] {
                    let locked = choice == Audience::Inherit && self.v.retained_rules > 0;
                    group = group.child(
                        self.button(
                            format!("receiver-{choice:?}"),
                            audience(s, choice),
                            ReceiverAction {
                                audience: choice as i32,
                                ..self.event(Kind::Audience)
                            },
                        )
                        .when(choice == self.r.audience(), |b| b.primary())
                        .disabled(locked || !self.v.editable),
                    );
                }
                panel = panel
                    .child(title(t("Who can connect", "允许哪些设备访问")).mt_1())
                    .child(group);
            }
        }
        let note = match s {
            Service::Agents => t(
                "Turning this off also stops incoming chat and browser access. Local app control has its own list.",
                "关闭后也将停用传入聊天和浏览器访问。应用控制权限单独设置。",
            ),
            Service::Terminals => t(
                "View lets a device read terminal output. Control lets it send input.",
                "查看权限只允许读取输出，控制权限允许发送输入。",
            ),
            Service::Desktop => t(
                "Control includes mouse and keyboard on the unlocked desktop. Select phones individually.",
                "控制包括在已解锁的桌面上使用鼠标和键盘。手机需要单独指定。",
            ),
            Service::Tasks => t(
                "Allow external tasks to run on this device. Review your task sources before enabling.",
                "允许在本机执行外部任务。开启前请确认任务来源。",
            ),
            Service::Network if self.v.custom_ports => t(
                "Connections need member permission, a matching device rule and an open port on this device.",
                "连接须同时满足成员权限、设备访问规则和本机开放端口。",
            ),
            Service::Network => t(
                "In Basic mode, turning this on allows all ports for eligible members. Detailed rules stay saved for Advanced mode.",
                "在基础模式中，开启服务会向符合条件的成员开放所有端口。详细规则会保留到高级模式。",
            ),
            _ => "",
        };
        panel = panel.child(subtle(note));
        if self.v.retained_rules > 0 {
            panel = panel.child(subtle(format!(
                "{}  ·  {}",
                self.v.retained_rules,
                t(
                    "Detailed rules retained. Switch to Advanced to edit or remove them.",
                    "条详细规则已保留。切换到高级模式后可修改或移除。"
                )
            )));
        }
        if self.r.audience() == Audience::Inherit {
            panel = panel.child(subtle(t(
                "Saving this choice removes local device assignments for this service.",
                "保存此选项会清除此服务的本机设备分配。",
            )));
        }
        panel
    }

    fn ports(&self, d: &Desktop) -> Option<Div> {
        let v = self.v;
        if !v.custom_ports && v.saved_ports == 0 {
            return None;
        }
        let mut panel = card().gap_2();
        if v.custom_ports {
            panel = panel.child(title(t("Open ports on this device", "本机开放的端口")));
            if v.open_ports.is_empty() {
                panel = panel.child(subtle(t("No ports are open.", "当前没有开放端口。")));
            }
            for (i, p) in v.open_ports.iter().enumerate() {
                let line = row().child(div().flex_1().child(p.clone()));
                panel = panel.child(line.when(!v.reviewing, |l| {
                    l.child(self.button(
                        ("receiver-close", i),
                        t("Remove", "移除"),
                        ReceiverAction {
                            scope: p.clone(),
                            ..self.event(Kind::ClosePort)
                        },
                    ))
                }));
            }
            if !v.reviewing
                && let Some(field) = &d.network.port
            {
                panel = panel.child(self.input(field, Kind::OpenPort, "receiver-open"));
            }
        } else {
            panel = panel.child(title(format!(
                "{}  ·  {}",
                t("Saved port rules", "已保存的端口规则"),
                v.saved_ports
            )));
            if v.clearing_saved_ports {
                panel = panel.child(
                    subtle(t(
                        "Saving deletes every saved port rule.",
                        "保存后将删除全部已存端口规则。",
                    ))
                    .text_color(rgb(0xb34b23)),
                );
            }
            if !v.reviewing {
                panel = panel.child(row().child(self.button(
                    "receiver-clear",
                    if v.clearing_saved_ports {
                        t("Keep saved rules", "保留已有规则")
                    } else {
                        t("Clear saved rules", "清空已存规则")
                    },
                    ReceiverAction {
                        enabled: !v.clearing_saved_ports,
                        ..self.event(Kind::ClearSavedPorts)
                    },
                )));
            }
        }
        Some(panel)
    }

    fn assignments(&self, d: &Desktop) -> Div {
        let v = self.v;
        let mut panel = card().gap_2().child(title(t("Device rules", "设备规则")));
        if !v.reviewing {
            let mut choices = row().flex_wrap();
            for (i, item) in v.choices.iter().enumerate() {
                if !item.granted {
                    choices = choices.child(self.button(
                        format!("receiver-add-{i}"),
                        format!("+ {}", item.label),
                        ReceiverAction {
                            scope: item.scope.clone(),
                            ..self.event(Kind::Add)
                        },
                    ));
                }
            }
            panel = panel.child(choices);
            if v.custom_ports
                && let Some(field) = &d.network.selector
            {
                panel = panel.child(self.input(field, Kind::Add, "receiver-add-selector"));
            }
        }
        if v.rules.is_empty() {
            panel=panel.child(subtle(t("No device is selected. Saving blocks this service for all devices in this mode.",
                "当前未指定设备。保存后，此模式下所有设备均无法访问该服务。")).text_color(rgb(0xb34b23)));
        }
        for (i, r) in v.rules.iter().enumerate() {
            let label = v
                .choices
                .iter()
                .find(|c| c.scope == r.scope)
                .map(|c| &c.label)
                .unwrap_or(&r.scope);
            let head = row().child(title(label.clone()).flex_1());
            panel = panel.child(head.border_t_1().border_color(rgb(LINE)).pt_2().when(
                !v.reviewing,
                |h| {
                    h.child(self.button(
                        ("receiver-drop", i),
                        t("Remove rule", "移除规则"),
                        ReceiverAction {
                            scope: r.scope.clone(),
                            ..self.event(Kind::Remove)
                        },
                    ))
                },
            ));
            if v.members.is_empty() && !v.reviewing {
                panel = panel.child(subtle(t(
                    "No eligible paired devices.",
                    "没有可选的已配对设备。",
                )));
            }
            for (j, m) in v.members.iter().enumerate() {
                let selected = r.device_ids.contains(&m.device_id);
                if v.reviewing && !selected {
                    continue;
                }
                let fp = if m.fingerprint.is_empty() {
                    &m.device_id
                } else {
                    &m.fingerprint
                };
                let mut line = row().child(
                    col()
                        .min_w_0()
                        .flex_1()
                        .child(div().truncate().child(m.name.clone()))
                        .child(subtle(fp.clone()).truncate()),
                );
                if !v.reviewing {
                    line = line.child(
                        self.button(
                            format!("receiver-pick-{i}-{j}"),
                            if selected {
                                t("Selected", "已指定")
                            } else {
                                t("Select", "指定")
                            },
                            ReceiverAction {
                                device_id: m.device_id.clone(),
                                scope: r.scope.clone(),
                                enabled: !selected,
                                ..self.event(Kind::Assign)
                            },
                        )
                        .when(selected, |b| b.primary()),
                    );
                }
                panel = panel.child(line);
            }
            for (j, id) in r
                .device_ids
                .iter()
                .enumerate()
                .filter(|(_, id)| !v.members.iter().any(|m| m.device_id == **id))
            {
                let line = row().child(
                    subtle(format!(
                        "{}  ·  {id}",
                        t("Unavailable device", "不可用的设备")
                    ))
                    .flex_1()
                    .min_w_0()
                    .truncate(),
                );
                panel = panel.child(line.when(!v.reviewing, |l| {
                    l.child(self.button(
                        format!("receiver-forget-{i}-{j}"),
                        t("Remove", "移除"),
                        ReceiverAction {
                            device_id: id.clone(),
                            scope: r.scope.clone(),
                            enabled: false,
                            ..self.event(Kind::Assign)
                        },
                    ))
                }));
            }
        }
        panel
    }

    fn footer(&self) -> Div {
        let mut panel = card().gap_2();
        if !self.v.error.is_empty() {
            panel = panel.child(
                div()
                    .text_sm()
                    .text_color(rgb(0xb34b23))
                    .child(self.v.error.clone()),
            );
        }
        let buttons = if self.v.reviewing {
            row()
                .flex_wrap()
                .child(
                    subtle(t(
                        "Changes apply to this device only.",
                        "更改仅对本机生效。",
                    ))
                    .flex_1(),
                )
                .child(self.button(
                    "receiver-edit",
                    t("Back", "返回修改"),
                    self.event(Kind::Edit),
                ))
                .child(
                    self.button(
                        "receiver-save",
                        t("Save changes", "保存更改"),
                        self.event(Kind::Save),
                    )
                    .primary(),
                )
        } else {
            row()
                .flex_wrap()
                .child(
                    subtle(if self.v.changed {
                        t("Unsaved changes", "尚未保存")
                    } else {
                        t("No changes", "暂无变更")
                    })
                    .flex_1(),
                )
                .child(
                    self.button(
                        "receiver-review",
                        t("Review changes", "核对变更"),
                        self.event(Kind::Review),
                    )
                    .primary()
                    .disabled(!self.v.editable || !self.v.changed),
                )
        };
        panel.child(buttons)
    }
}

impl Desktop {
    pub(super) fn receiver_services(&self, cx: &Context<Self>) -> Option<Div> {
        let v = self.vm.receiver.as_ref()?;
        let mut panel = card()
            .gap_2()
            .child(title(t("Services on this device", "本机服务")));
        if self
            .vm
            .application_access
            .as_ref()
            .is_some_and(|a| a.changed)
        {
            panel = panel.child(subtle(t(
                "Finish editing local app access first.",
                "请先保存或取消下方的应用权限修改。",
            )));
        }
        for r in &v.services {
            let s = r.service();
            panel = panel.child(
                row()
                    .py_1()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(title(name(s)))
                            .child(subtle(summary(r))),
                    )
                    .child(
                        action(
                            format!("receiver-{s:?}"),
                            t("Edit", "编辑"),
                            It::Receiver(request(v, s, Kind::Begin)),
                            cx,
                        )
                        .disabled(!v.editable),
                    ),
            );
        }
        Some(panel)
    }

    pub(super) fn receiver_editor(&self, cx: &Context<Self>) -> Option<Div> {
        let v = self.vm.receiver.as_deref()?;
        let e = Editor { v, r: v.draft?, cx };
        let mut body = col().gap_3().flex_none().child(e.options());
        if let Some(ports) = e.ports(self) {
            body = body.child(ports);
        }
        if e.r.audience() == Audience::Assigned {
            body = body.child(e.assignments(self));
        }
        Some(body.child(e.footer()))
    }
}
