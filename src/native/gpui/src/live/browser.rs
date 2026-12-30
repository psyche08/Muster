//! Chrome is an external integration. Status, setup and requests go through
//! AppCore. Requests and results are plain text and never become web content.
use super::*;
use settings::card;

#[cfg(test)]
mod tests;

fn identity<'a>(vm: &'a app::ViewModel, id: &str) -> Option<(&'a str, &'a str, &'a str)> {
    let net = vm.network.as_ref()?;
    let member = net.members.iter().find(|m| m.device_id == id)?;
    Some((&net.network_id, &member.name, &member.fingerprint))
}

pub(super) fn entry(device: &str, cx: &Context<Desktop>) -> Button {
    action(
        "browser-open",
        t("Chrome extension", "Chrome 扩展"),
        It::OpenBrowser(app::OpenBrowser {
            device: device.into(),
            ..Default::default()
        }),
        cx,
    )
    .disabled(device.is_empty())
}

pub(super) fn settings(device: &str, cx: &Context<Desktop>) -> Div {
    card().child(
        row()
            .flex_wrap()
            .child(
                col()
                    .flex_1()
                    .gap_1()
                    .child(title(t("Browser access", "浏览器访问")))
                    .child(subtle(t(
                        "Set up the native host and check the connection to Chrome.",
                        "配置本机通信程序，检查与 Chrome 的连接。",
                    ))),
            )
            .child(entry(device, cx)),
    )
}

enum Review {
    Setup,
    Request(String),
}
pub(super) struct Panel {
    input: Entity<TextareaState>,
    review: Option<Review>,
}

impl Desktop {
    pub(super) fn sync_browser(
        &mut self,
        vm: &app::ViewModel,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(v) = vm
            .browser
            .as_ref()
            .filter(|_| vm.screen() == Screen::Browser)
        else {
            self.browser = None;
            return;
        };
        if let (Some(old), Some(panel)) = (&self.vm.browser, &mut self.browser)
            && old.device == v.device
            && old.local == v.local
            && old.draft == v.draft
        {
            if old != v || identity(&self.vm, &v.device) != identity(vm, &v.device) {
                panel.review = None;
            }
            return;
        }
        self.browser = Some(Panel {
            input: cx.new(|cx| TextareaState::new(w, cx).default_value(v.draft.clone())),
            review: None,
        });
    }

    pub(super) fn browser_panel(&self, cx: &Context<Self>) -> Div {
        let (Some(v), Some(p)) = (&self.vm.browser, &self.browser) else {
            return col();
        };
        let host = self
            .vm
            .network
            .iter()
            .flat_map(|n| &n.members)
            .find(|m| m.device_id == v.device);
        let label = host
            .map(|m| format!("{}  ·  {}", m.name, m.fingerprint))
            .unwrap_or_else(|| v.device.clone());
        let mut body = col()
            .w_full()
            .max_w(px(790.))
            .gap_3()
            .pb_6()
            .flex_none()
            .child(title(t("Chrome extension", "Chrome 扩展")).text_2xl())
            .child(subtle(label));
        if let Some(review) = &p.review {
            let (note, accept, it) = match review {
                Review::Setup => (
                    t(
                        "The local service will configure the Chrome native messaging host. Chrome will still ask you to load and approve the extension.",
                        "本机服务将配置 Chrome 原生消息通信程序。仍需在 Chrome 中加载扩展并确认权限。",
                    ),
                    t("Set up host", "配置本机程序"),
                    It::BrowserSetup(app::BrowserSetup { install: true }),
                ),
                Review::Request(json) => {
                    body = body.child(
                        card()
                            .gap_2()
                            .child(title(t("Review request", "核对请求")))
                            .child(div().text_sm().child(json.clone())),
                    );
                    (
                        t(
                            "The request will run on the device above. Check the operation and its target before continuing.",
                            "请求将在上方设备执行。请核对操作和目标后再继续。",
                        ),
                        if v.local {
                            t("Run", "执行")
                        } else {
                            t("Authenticate and run", "认证并执行")
                        },
                        It::BrowserRun(app::BrowserRun { json: json.clone() }),
                    )
                }
            };
            body = body.child(
                card().gap_2().child(subtle(note)).child(
                    row()
                        .justify_end()
                        .child(
                            Button::new("browser-cancel")
                                .small()
                                .label(t("Cancel", "取消"))
                                .on_click(cx.listener(|d, _, _, cx| {
                                    if let Some(p) = &mut d.browser {
                                        p.review = None;
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("browser-confirm")
                                .small()
                                .label(accept)
                                .on_click(cx.listener(move |d, _, _, cx| {
                                    if d.browser.as_mut().and_then(|p| p.review.take()).is_some() {
                                        d.dispatch(it.clone(), cx);
                                    }
                                }))
                                .primary()
                                .disabled(v.busy || host.is_none()),
                        ),
                ),
            );
        } else {
            let mut status = card().gap_2().child(
                row()
                    .child(
                        title(if v.busy {
                            t("Waiting for Chrome…", "正在等待 Chrome…")
                        } else if v.status.as_ref().is_some_and(|s| s.connected) {
                            t("Connected", "已连接")
                        } else {
                            t("Check connection", "检查连接")
                        })
                        .flex_1(),
                    )
                    .child(
                        action(
                            "browser-check",
                            t("Check again", "重新检查"),
                            It::BrowserSetup(app::BrowserSetup { install: false }),
                            cx,
                        )
                        .disabled(v.busy),
                    ),
            );
            if let Some(s) = &v.status {
                status = status.child(subtle(s.message.clone()));
            }
            if v.local {
                let path = v
                    .status
                    .as_ref()
                    .map(|s| s.extension_path.clone())
                    .unwrap_or_default();
                status=status.child(subtle(t("Copy the extensions address into Chrome. Enable Developer mode, choose Load unpacked, then select the extension folder. Chrome asks for debugging permission.",
                        "将扩展程序地址粘贴到 Chrome，打开开发者模式，选择“加载已解压的扩展程序”并选中扩展目录。Chrome 会请求调试权限。")))
                    .child(row().flex_wrap()
                        .child(Button::new("browser-setup").small().label(t("Set up native host…","配置本机程序…")).disabled(v.busy)
                            .on_click(cx.listener(|d,_,_,cx|{
                                if let Some(p)=&mut d.browser {p.review=Some(Review::Setup);}
                                cx.notify();
                            })))
                        .child(Button::new("browser-reveal").small().label(t("Show extension folder","显示扩展目录"))
                            .disabled(path.is_empty()).on_click(move|_,_,cx|cx.reveal_path(std::path::Path::new(&path))))
                        .child(Button::new("browser-copy").small().label(t("Copy extensions address","复制扩展程序地址"))
                            .on_click(|_,_,cx|cx.write_to_clipboard(ClipboardItem::new_string("chrome://extensions/".into())))));
            } else {
                status=status.child(subtle(t("Complete setup on the target desktop. Remote requests need browser permissions and hardware-backed authentication in a supported client.",
                    "请在目标电脑完成设置。远程请求需要浏览器访问权限，并在支持硬件认证的客户端确认。")));
            }
            body = body.child(status);
            let mut actions = row().flex_wrap();
            for (id, label, json) in [
                (
                    "browser-ping",
                    t("Connection test", "连接测试"),
                    r#"{"op":"ping"}"#,
                ),
                (
                    "browser-tabs",
                    t("List tabs", "列出标签页"),
                    r#"{"op":"tabs"}"#,
                ),
            ] {
                actions = actions.child(
                    Button::new(id)
                        .small()
                        .label(label)
                        .disabled(v.busy)
                        .on_click(cx.listener(move |d, _, w, cx| {
                            if let Some(p) = &d.browser {
                                p.input
                                    .update(cx, |f, cx| f.set_value(json.to_string(), w, cx));
                            }
                        })),
                );
            }
            body = body.child(
                card()
                    .gap_2()
                    .child(title(t("Browser request", "浏览器请求")))
                    .child(actions)
                    .child(Textarea::new(&p.input).h(px(98.)).disabled(v.busy))
                    .child(
                        row()
                            .child(
                                subtle(t(
                                    "Presets only fill the editor.",
                                    "选择预设只会填入请求内容。",
                                ))
                                .flex_1(),
                            )
                            .child(
                                Button::new("browser-review")
                                    .small()
                                    .primary()
                                    .disabled(v.busy || host.is_none())
                                    .label(t("Review request", "核对请求"))
                                    .on_click(cx.listener(|d, _, _, cx| {
                                        if let Some(p) = &mut d.browser {
                                            let input = p.input.read(cx);
                                            if !input.is_composing()
                                                && !input.value().trim().is_empty()
                                            {
                                                p.review = Some(Review::Request(
                                                    input.value().to_string(),
                                                ));
                                                cx.notify();
                                            }
                                        }
                                    })),
                            ),
                    ),
            );
            if !v.result.is_empty() {
                let result = v.result.clone();
                body = body.child(
                    card()
                        .gap_2()
                        .child(
                            row().child(title(t("Result", "结果")).flex_1()).child(
                                Button::new("browser-result-copy")
                                    .small()
                                    .label(t("Copy", "复制"))
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            result.clone(),
                                        ))
                                    }),
                            ),
                        )
                        .child(div().text_sm().child(v.result.clone())),
                );
            }
        }
        col().size_full().bg(rgb(0xfafcfb)).p_6().child(
            div()
                .id(("browser", usize::from(p.review.is_some())))
                .size_full()
                .flex()
                .justify_center()
                .overflow_y_scroll()
                .child(body),
        )
    }
}
