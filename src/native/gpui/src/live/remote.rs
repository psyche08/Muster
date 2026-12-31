//! Remote desktop is projected by AppCore. The only platform-specific objects
//! here are the display surface, decoder and window input adapters.
use super::*;
use app::RemoteWorkspaceView as Workspace;
use muster_proto::v1::{self, DesktopStreamSettings as Profile, desktop_session_request::Action};

#[cfg(target_os = "macos")]
mod apple;
#[cfg(any(target_os = "linux", all(test, target_os = "macos")))]
mod linux;
#[cfg(windows)]
mod windows;

pub(super) fn open(id: &str) -> It {
    It::OpenRemote(app::SelectDevice {
        device_id: id.into(),
    })
}

fn page(vm: &app::ViewModel) -> Option<&Workspace> {
    vm.remote_workspace
        .as_ref()
        .filter(|_| vm.screen() == Screen::Remote && vm.report.is_none())
}

#[derive(Default)]
pub(super) struct Ui {
    pub(super) draft: Option<Profile>,
    #[cfg(target_os = "macos")]
    surface: Option<Rc<apple::Surface>>,
    #[cfg(windows)]
    surface: Option<Rc<windows::Surface>>,
    #[cfg(target_os = "linux")]
    surface: Option<linux::Surface>,
}

impl Desktop {
    #[cfg(target_os = "linux")]
    pub(super) fn release_remote(&self) {
        if let Some(s) = &self.remote.surface {
            s.release();
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn drop_remote(&mut self, window: &mut Window) {
        if let Some(s) = self.remote.surface.take() {
            s.close(window);
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn present_remote(&mut self, window: &mut Window) {
        if let (Some(s), Some(c)) = (&mut self.remote.surface, &self.connection)
            && let Some(frame) = c.take_frame(s.session)
        {
            s.present(frame, window);
        }
    }

    pub(super) fn sync_remote(
        &mut self,
        vm: &app::ViewModel,
        _w: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        let v = page(vm).filter(|_| self.fault.is_none());
        if !matches!((page(&self.vm),v), (Some(old), Some(new)) if !new.session_open && old.settings == new.settings && old.selected_device == new.selected_device)
        {
            self.remote.draft = None;
        }
        #[cfg(target_os = "macos")]
        {
            let stream =
                v.filter(|v| v.session_open && v.native_session != 0 && v.takeover.is_none());
            if let (Some(stream), Some(client)) = (stream, &self.connection) {
                if self
                    .remote
                    .surface
                    .as_ref()
                    .is_none_or(|s| s.session != stream.native_session)
                {
                    self.remote.surface = Some(Rc::new(apple::Surface::new(
                        client,
                        stream.selected_device.clone(),
                        stream.native_session,
                    )));
                }
            } else {
                self.remote.surface = None;
            }
        }
        #[cfg(windows)]
        if let Some(s) = &self.remote.surface {
            s.visible(v.is_some_and(|v| v.session_open && v.takeover.is_none()));
        }
        #[cfg(target_os = "linux")]
        {
            let stream =
                v.filter(|v| v.session_open && v.native_session != 0 && v.takeover.is_none());
            if self
                .remote
                .surface
                .as_ref()
                .is_some_and(|s| stream.is_none_or(|v| v.native_session != s.session))
            {
                self.drop_remote(_w);
            }
            if let (Some(v), Some(client)) = (stream, &self.connection) {
                let s = self.remote.surface.get_or_insert_with(|| {
                    let send = client
                        .core()
                        .desktop_input_sink(v.selected_device.clone(), v.native_session);
                    linux::Surface::new(v.native_session, send, _w, _cx)
                });
                s.grant(v.mouse, v.keyboard);
                self.present_remote(_w);
            }
        }
    }

    fn connect_remote(&mut self, expected: &Workspace, _window: &Window, cx: &mut Context<Self>) {
        if page(&self.vm) != Some(expected)
            || !expected.can_connect
            || expected.session_open
            || self.remote.draft.is_some()
            || expected.selected_device.is_empty()
        {
            return;
        }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        let action = Some(Action::ViewNative(1));
        #[cfg(windows)]
        let action = {
            if self.remote.surface.is_none() {
                self.remote.surface = windows::Surface::new(_window).map(Rc::new);
            }
            self.remote
                .surface
                .as_ref()
                .map(|s| Action::ViewInWindow(s.id()))
        };
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        let action = None;
        if let Some(action) = action {
            self.session_action(expected, action, cx);
        } else {
            self.notice = Some(t("Desktop viewer unavailable", "本机无法打开桌面查看器").into());
            cx.notify();
        }
    }

    fn session_action(&mut self, expected: &Workspace, action: Action, cx: &mut Context<Self>) {
        if page(&self.vm) != Some(expected) {
            return;
        }
        self.dispatch(
            It::DesktopSession(v1::DesktopSessionRequest {
                device: expected.selected_device.clone(),
                action: Some(action),
            }),
            cx,
        );
    }

    fn video_stage(&self, _v: &Workspace) -> Div {
        let stage = col()
            .flex_1()
            .min_h_0()
            .w_full()
            .bg(rgb(0x112329))
            .relative()
            .overflow_hidden();
        #[cfg(target_os = "linux")]
        if let Some(surface) = self.remote.surface.as_ref()
            && let Some(view) = surface.element()
        {
            return stage.child(view);
        }
        #[cfg(any(target_os = "macos", windows))]
        if let Some(surface) = self.remote.surface.as_ref() {
            let surface = Rc::downgrade(surface);
            #[cfg(target_os = "macos")]
            let (mouse, keyboard) = (_v.mouse, _v.keyboard);
            return stage.child(
                canvas(
                    |_, _, _| (),
                    move |b, _, w, _| {
                        if let Some(s) = surface.upgrade() {
                            #[cfg(target_os = "macos")]
                            s.place(w, b, mouse, keyboard);
                            #[cfg(windows)]
                            s.place(w, b);
                        }
                    },
                )
                .size_full(),
            );
        }
        stage
            .items_center()
            .justify_center()
            .text_color(rgb(0xeaf2f1))
            .child(_v.status.clone())
    }

    fn active_remote(&self, v: &Workspace, name: &str, cx: &Context<Self>) -> Div {
        let current = v.clone();
        let end = Button::new("remote-end")
            .label(if v.takeover.is_some() {
                t("Cancel", "取消")
            } else {
                t("Disconnect", "断开")
            })
            .small()
            .on_click(cx.listener(move |this, _, _, cx| {
                if page(&this.vm) == Some(&current) {
                    this.dispatch(It::EndDesktopSession(current.selected_device.clone()), cx);
                }
            }));
        let header = row()
            .w_full()
            .px_4()
            .py_2()
            .child(title(name.to_owned()).truncate())
            .child(subtle(v.status.clone()).flex_1())
            .when(v.keyboard, |d| {
                d.child(subtle(if cfg!(target_os = "linux") {
                    t(
                        "Click to type · Ctrl+Alt+Shift+X to release",
                        "点击画面输入 · Ctrl+Alt+Shift+X 释放键鼠",
                    )
                } else {
                    t(
                        "Release input · Control+Option+Shift+X",
                        "释放键鼠 · Control+Option+Shift+X",
                    )
                }))
            });
        let body = col().size_full();
        if let Some(prompt) = &v.takeover {
            let current = v.clone();
            let token = prompt.confirmation;
            return body.child(header).child(
                col().flex_1().justify_center().items_center().child(
                    settings::card()
                        .max_w(px(450.))
                        .gap_3()
                        .p_5()
                        .child(title(t("Desktop in use", "桌面正在使用中")))
                        .child(format!(
                            "{} {}",
                            prompt.controller,
                            t(
                                "is controlling this desktop. Taking over will disconnect them.",
                                "正在控制此桌面。接管会断开对方的连接。"
                            )
                        ))
                        .child(
                            row().justify_end().child(end).child(
                                Button::new("remote-takeover")
                                    .small()
                                    .label(t("Take over", "确认接管"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.session_action(
                                            &current,
                                            Action::ConfirmTakeover(token),
                                            cx,
                                        )
                                    })),
                            ),
                        ),
                ),
            );
        }
        body.child(header.child(end)).child(self.video_stage(v))
    }

    pub(super) fn remote_panel(&self, cx: &Context<Self>) -> Div {
        let Some(v) = page(&self.vm) else {
            return col().size_full();
        };
        let selected = v.devices.iter().find(|p| p.device_id == v.selected_device);
        if v.session_open {
            return self.active_remote(
                v,
                selected.map_or(v.selected_device.as_str(), |p| p.name.as_str()),
                cx,
            );
        }
        let mut list = col()
            .gap_2()
            .p_3()
            .w(px(248.))
            .h_full()
            .flex_none()
            .border_r_1()
            .border_color(rgb(LINE))
            .bg(rgb(0xf5f8f8))
            .child(title(t("Remote desktop", "远程桌面")).my_2())
            .id("remote-list")
            .overflow_y_scroll();
        for (i, d) in v.devices.iter().enumerate() {
            let id = d.device_id.clone();
            list = list.child(
                col()
                    .flex_none()
                    .p_3()
                    .gap_1()
                    .rounded_lg()
                    .cursor_pointer()
                    .hover(|b| b.bg(rgb(0xe7f1ef)))
                    .when(id == v.selected_device, |b| b.bg(rgb(0xdceee9)))
                    .id(SharedString::from(format!("remote-device-{i}")))
                    .child(
                        row()
                            .child(
                                div()
                                    .size_2()
                                    .flex_none()
                                    .rounded_full()
                                    .bg(rgb(if d.connected { ACCENT } else { 0x9da9ac })),
                            )
                            .child(title(d.name.clone()).truncate()),
                    )
                    .child(
                        subtle(if d.connected {
                            t("Online", "在线")
                        } else {
                            t("Offline", "离线")
                        })
                        .pl_4(),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.dispatch(open(&id), cx)))
                    .test_support(),
            );
        }
        if v.devices.is_empty() {
            list = list.child(subtle(t(
                "No other desktops in this network.",
                "网络中暂无其他桌面设备。",
            )));
        }
        let mut content = col()
            .gap_4()
            .flex_1()
            .min_w_0()
            .h_full()
            .p_5()
            .id("remote-profile")
            .overflow_y_scroll();
        if let Some(device) = selected {
            let current = v.clone();
            let available =
                cfg!(any(windows, target_os = "macos", target_os = "linux")) && v.can_connect;
            let detail = if !device.connected {
                t("This desktop is offline.", "设备离线，重新上线后可连接。")
            } else if !available {
                t(
                    "Desktop viewing is unavailable on this device.",
                    "本机暂不支持查看远程桌面。",
                )
            } else {
                t(
                    "The host sets your viewing and control permissions.",
                    "查看和控制权限由对方设备决定。",
                )
            };
            content = content.child(
                settings::card().py_4().child(
                    row()
                        .child(
                            col()
                                .flex_1()
                                .gap_1()
                                .child(title(device.name.clone()).text_lg())
                                .child(subtle(detail)),
                        )
                        .child(
                            Button::new("remote-connect")
                                .label(t("Connect", "连接"))
                                .primary()
                                .disabled(!available || self.remote.draft.is_some())
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.connect_remote(&current, w, cx)
                                })),
                        ),
                ),
            );
        } else {
            content = content.child(
                col()
                    .gap_2()
                    .py_4()
                    .child(title(t("Choose a desktop", "选择桌面设备")).text_lg())
                    .child(subtle(t(
                        "Select a paired computer, then choose Connect.",
                        "从左侧选择已配对的电脑，再点击连接。",
                    ))),
            );
        }
        if let Some(settings) = v.settings {
            content = content.child(self.stream_profile(settings, cx));
        }
        row().size_full().gap_0().child(list).child(content)
    }
}
#[derive(Clone, Copy)]
enum Field {
    Size,
    Fps,
    Rate,
    Quality,
    Cursor,
}
impl Field {
    fn choices(self) -> (&'static str, &'static str, &'static [u32]) {
        match self {
            Self::Size => (
                "edge",
                t("Long edge · px", "长边 · 像素"),
                &[640, 1280, 1920, 2560],
            ),
            Self::Fps => (
                "fps",
                t("Frames per second", "每秒帧数"),
                &[5, 10, 15, 30, 60],
            ),
            Self::Rate => (
                "rate",
                t("Bitrate · Mbps", "码率 · Mbps"),
                &[0, 1, 3, 5, 10, 20, 50],
            ),
            Self::Quality => ("jpeg", t("JPEG quality", "JPEG 画质"), &[45, 65, 85]),
            Self::Cursor => ("cursor", t("Host pointer", "主机光标"), &[1, 0]),
        }
    }
    fn set(self, mut settings: Profile, value: u32) -> Profile {
        match self {
            Self::Size => settings.long_edge = value,
            Self::Fps => settings.fps = value,
            Self::Rate => settings.bitrate_kbps = value * 1000,
            Self::Quality => settings.jpeg_quality = value,
            Self::Cursor => settings.show_cursor = value == 1,
        }
        settings
    }
    fn label(self, value: u32) -> String {
        match (self, value) {
            (Self::Rate, 0) => t("Auto", "自动").into(),
            (Self::Cursor, 1) => t("Show", "显示").into(),
            (Self::Cursor, _) => t("Hide", "隐藏").into(),
            _ => value.to_string(),
        }
    }
}
impl Desktop {
    fn stream_profile(&self, saved: Profile, cx: &Context<Self>) -> Div {
        let header = title(t("Stream settings", "画面设置")).flex_1();
        let mut card = settings::card().gap_3().py_4();
        let Some(draft) = self.remote.draft else {
            let rate = if saved.bitrate_kbps == 0 {
                t("Auto bitrate", "自动码率").to_string()
            } else {
                format!("{} Mbps", saved.bitrate_kbps / 1000)
            };
            return card
                .child(
                    row().child(header).child(
                        Button::new("remote-edit")
                            .small()
                            .label(t("Edit", "调整"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if page(&this.vm)
                                    .is_some_and(|v| !v.session_open && v.settings == Some(saved))
                                {
                                    this.remote.draft = Some(saved);
                                    cx.notify();
                                }
                            })),
                    ),
                )
                .child(
                    row()
                        .gap_4()
                        .child(format!("{} px", saved.long_edge))
                        .child(format!("{} fps", saved.fps))
                        .child(rate),
                )
                .child(subtle(t(
                    "Used for the next connection from this device.",
                    "下次从本机连接时生效。",
                )));
        };
        card = card.child(header);
        for field in [
            Field::Size,
            Field::Fps,
            Field::Rate,
            Field::Quality,
            Field::Cursor,
        ] {
            let (key, label, values) = field.choices();
            let mut options = row().flex_1().min_w_0().flex_wrap();
            for &value in values {
                let changed = field.set(draft, value);
                options = options.child(
                    Button::new(SharedString::from(format!("remote-{key}-{value}")))
                        .small()
                        .label(field.label(value))
                        .when(changed == draft, |b| b.primary())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.remote.draft == Some(draft) {
                                this.remote.draft = Some(changed);
                                cx.notify();
                            }
                        })),
                );
            }
            card = card.child(row().child(subtle(label).w(px(112.))).child(options));
        }
        card.child(subtle(t("Higher resolution and frame rates require more bandwidth. JPEG quality applies to JPEG streams only.","分辨率和帧率越高，占用的带宽越多。JPEG 画质仅影响 JPEG 连接。")))
        .child(row().justify_end()
            .child(Button::new("remote-cancel").small().label(t("Cancel","取消")).on_click(cx.listener(|this,_,_,cx|{this.remote.draft=None;cx.notify();})))
            .child(Button::new("remote-save").small().primary().disabled(draft==saved).label(t("Save","保存"))
                .on_click(cx.listener(move|this,_,_,cx|{
                    if this.remote.draft==Some(draft) && page(&this.vm).is_some_and(|v|!v.session_open && v.settings==Some(saved)){
                        this.dispatch(It::SetDesktopStreamSettings(draft),cx)
                    }
                }))))
    }
}
#[cfg(test)]
mod tests;
