use super::*;

impl Provider {
    pub(super) fn render(&self, inspection: Option<&LlmInspection>, cx: &Context<Desktop>) -> Div {
        let g = &self.value;
        let mut body = card()
            .gap_3()
            .child(heading(t("Provider", "模型服务商")))
            .child(Input::new(&self.name));
        if g.adapter.is_empty() {
            let mut targets = row().flex_wrap().child(change(
                "use-url",
                "API URL",
                g.device.is_none(),
                |draft, _, _| {
                    if let Draft::Provider(p) = draft {
                        p.value.device = None;
                    }
                },
                cx,
            ));
            for (i, device) in inspection.into_iter().flat_map(|v| &v.devices).enumerate() {
                let target = LlmDeviceTarget {
                    network: device.network.clone(),
                    device: device.device.clone(),
                    ..Default::default()
                };
                let selected = g
                    .device
                    .as_ref()
                    .is_some_and(|v| v.network == target.network && v.device == target.device);
                targets = targets.child(change(
                    ("peer", i),
                    device.label.clone(),
                    selected,
                    move |draft, _, _| {
                        if let Draft::Provider(p) = draft {
                            p.value.device = Some(target.clone());
                            p.value.keyless = false;
                        }
                    },
                    cx,
                ));
            }
            body = body.child(targets);
            if let Some(peer) = &g.device {
                if !inspection
                    .into_iter()
                    .flat_map(|v| &v.devices)
                    .any(|v| v.device == peer.device && v.network == peer.network)
                {
                    body = body.child(subtle(t("Device unavailable", "该设备当前不可用")));
                }
                body = body.child(
                    row()
                        .child(div().w(px(148.)).child(Input::new(&self.port)))
                        .child(div().flex_1().child(Input::new(&self.prefix))),
                );
            } else {
                body = body.child(Input::new(&self.url));
            }
            let mut auth = row().flex_wrap();
            for (i, (label, header, keyless)) in [
                ("Bearer", false, false),
                ("x-api-key", true, false),
                (
                    t("No key · loopback only", "免密钥 · 仅本机回环地址"),
                    false,
                    true,
                ),
            ]
            .into_iter()
            .enumerate()
            {
                if keyless && g.device.is_some() {
                    continue;
                }
                auth = auth.child(change(
                    ("auth", i),
                    label,
                    g.api_key_header == header && g.keyless == keyless,
                    move |draft, _, _| {
                        if let Draft::Provider(p) = draft {
                            p.value.api_key_header = header;
                            p.value.keyless = keyless;
                        }
                    },
                    cx,
                ));
            }
            body = body.child(auth);
            if !g.keyless {
                body=body.child(Input::new(&self.key))
                    .child(subtle(t("Leave blank to keep a key for the same connection. Re-enter it after changing the endpoint or authentication.", "连接信息不变时，留空保留原密钥。更换地址或认证方式后请重新输入。")));
            }
        } else {
            body = body.child(subtle(t(
                "Bound to a local provider adapter.",
                "已绑定本机服务商扩展。",
            )));
        }
        body.child(row().child(change(
            "provider-enabled",
            if g.disabled {
                t("Disabled", "已停用")
            } else {
                t("Enabled", "已启用")
            },
            !g.disabled,
            |draft, _, _| {
                if let Draft::Provider(p) = draft {
                    p.value.disabled = !p.value.disabled;
                }
            },
            cx,
        )))
    }
    pub(super) fn save(
        &self,
        config: &mut LlmConfig,
        request: &mut app::GatewaySettings,
        cx: &App,
    ) -> Option<()> {
        let mut g = self.value.clone();
        g.name = value(&self.name, cx)?;
        if g.adapter.is_empty() {
            if let Some(peer) = &mut g.device {
                g.base_url.clear();
                peer.port = value(&self.port, cx)?.parse().ok()?;
                peer.prefix = value(&self.prefix, cx)?;
            } else {
                g.base_url = value(&self.url, cx)?;
            }
            if !g.keyless {
                let key = value(&self.key, cx)?;
                if !key.is_empty() {
                    request.keys.insert(g.id.clone(), key);
                }
            }
        }
        if let Some(old) = config.gateways.iter_mut().find(|x| x.id == g.id) {
            *old = g;
        } else {
            config.gateways.push(g);
        }
        Some(())
    }
}
