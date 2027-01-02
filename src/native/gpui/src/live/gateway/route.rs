use super::*;

impl Route {
    pub(super) fn render(&self, config: &LlmConfig, cx: &Context<Desktop>) -> Div {
        let r = &self.value;
        let mut rules = row().flex_wrap();
        for (i, (label, enabled)) in [
            (
                t("Allow external providers", "允许外部服务商"),
                r.allow_external,
            ),
            ("Codex", r.codex),
            ("Claude", r.claude),
            (t("Remote CLI", "远程 CLI"), r.remote_cli),
            ("Multica", r.multica),
            (t("Pause new sessions", "暂停新会话"), r.paused),
        ]
        .into_iter()
        .enumerate()
        {
            rules = rules.child(change(
                ("rule", i),
                label,
                enabled,
                move |d, _, _| {
                    if let Draft::Route(r) = d {
                        let flag = match i {
                            0 => &mut r.value.allow_external,
                            1 => &mut r.value.codex,
                            2 => &mut r.value.claude,
                            3 => &mut r.value.remote_cli,
                            4 => &mut r.value.multica,
                            _ => &mut r.value.paused,
                        };
                        *flag = !*flag;
                    }
                },
                cx,
            ));
        }
        let mut body=col().gap_3().child(card().gap_2().child(Input::new(&self.name))
            .child(row().child(subtle(t("First content timeout in seconds","首段内容超时秒数"))).child(div().w(px(110.)).child(Input::new(&self.seconds))))
            .child(rules).child(subtle(t("External access may send prompts and files outside the network. Review the providers before enabling it.",
                "允许外部访问可能将提示词和文件发往网络之外。开启前请检查服务商。"))));
        for (i, member) in self.members.iter().enumerate() {
            let m = &member.value;
            let mut controls =
                row().child(title(format!("{} {}", t("Priority", "优先级"), i + 1)).flex_1());
            for (j, (label, disabled)) in [
                (t("Up", "上移"), i == 0),
                (t("Down", "下移"), i + 1 == self.members.len()),
                (t("Remove", "移除"), false),
            ]
            .into_iter()
            .enumerate()
            {
                controls = controls.child(
                    change(
                        format!("order-{i}-{j}"),
                        label,
                        false,
                        move |d, _, _| {
                            if let Draft::Route(r) = d
                                && i < r.members.len()
                            {
                                match j {
                                    0 if i > 0 => r.members.swap(i, i - 1),
                                    1 if i + 1 < r.members.len() => r.members.swap(i, i + 1),
                                    2 => {
                                        r.members.remove(i);
                                    }
                                    _ => {}
                                }
                            }
                        },
                        cx,
                    )
                    .disabled(disabled),
                );
            }
            let mut providers = row().flex_wrap();
            for (j, g) in config.gateways.iter().enumerate() {
                let id = g.id.clone();
                providers = providers.child(change(
                    format!("provider-{i}-{j}"),
                    g.name.clone(),
                    id == m.gateway,
                    move |d, _, _| {
                        if let Draft::Route(r) = d
                            && let Some(member) = r.members.get_mut(i)
                        {
                            member.value.gateway = id.clone();
                        }
                    },
                    cx,
                ));
            }
            let mut options = row().flex_wrap();
            for protocol in ["chat", "messages", "responses"] {
                options = options.child(change(
                    format!("protocol-{i}-{protocol}"),
                    protocol,
                    m.protocol == protocol,
                    move |d, _, _| {
                        if let Draft::Route(r) = d
                            && let Some(member) = r.members.get_mut(i)
                        {
                            member.value.protocol = protocol.into();
                        }
                    },
                    cx,
                ));
            }
            for (j, (label, on)) in [
                (t("Tools", "工具"), m.tools),
                (t("Images", "图像"), m.images),
                (t("Reasoning", "推理"), m.reasoning_content),
            ]
            .into_iter()
            .enumerate()
            {
                options = options.child(change(
                    format!("feature-{i}-{j}"),
                    label,
                    on,
                    move |d, _, _| {
                        if let Draft::Route(r) = d
                            && let Some(member) = r.members.get_mut(i)
                        {
                            let v = &mut member.value;
                            let flag = match j {
                                0 => &mut v.tools,
                                1 => &mut v.images,
                                _ => &mut v.reasoning_content,
                            };
                            *flag = !*flag;
                        }
                    },
                    cx,
                ));
            }
            body = body.child(
                card()
                    .gap_2()
                    .child(controls)
                    .child(providers)
                    .child(Input::new(&member.model))
                    .child(options),
            );
        }
        body.child(row().child(change(
            "add-route-member",
            t("Add model", "添加模型"),
            false,
            |d, w, cx| {
                if let Draft::Route(r) = d {
                    r.members.push(Member::new(
                        LlmMember {
                            protocol: "chat".into(),
                            ..Default::default()
                        },
                        w,
                        cx,
                    ));
                }
            },
            cx,
        )))
    }

    pub(super) fn save(&self, c: &mut LlmConfig, cx: &App) -> Option<()> {
        let mut route = self.value.clone();
        route.name = value(&self.name, cx)?;
        route.first_content_seconds = value(&self.seconds, cx)?.parse().ok()?;
        for member in &self.members {
            route.members.push(LlmMember {
                model: value(&member.model, cx)?,
                ..member.value.clone()
            });
        }
        if let Some(old) = c.routes.iter_mut().find(|r| r.id == route.id) {
            *old = route;
        } else {
            c.routes.push(route);
        }
        Some(())
    }
}
