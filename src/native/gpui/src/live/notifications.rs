//! Only category labels cross the OS boundary. A notification can raise
//! the existing window, never navigate, respond, pair or submit a draft.
use super::*;
use muster_app_core::desktop_alerts::{Event as Alert, Kind};

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct Banners {
    shown: Vec<(Kind, SharedString)>,
    listening: bool,
}

impl Banners {
    fn dismiss(&mut self, kind: Kind, cx: &App) {
        if let Some(index) = self.shown.iter().position(|(k, _)| *k == kind) {
            let (_, tag) = self.shown.swap_remove(index);
            cx.dismiss_system_notification(&tag).detach();
        }
    }

    pub(super) fn clear(&mut self, cx: &App) {
        for (_, tag) in self.shown.drain(..) {
            cx.dismiss_system_notification(&tag).detach();
        }
    }

    fn accepts(&self, response: &SystemNotificationResponse) -> bool {
        response.action_id.is_none() && self.shown.iter().any(|(_, tag)| tag == &response.tag)
    }
}

impl Desktop {
    pub(super) fn desktop_alert(
        &mut self,
        event: Alert,
        enabled: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !enabled || w.is_window_active() {
            self.alerts.clear(cx);
            return;
        }
        let kind = match event {
            Alert::Withdraw(kind) => return self.alerts.dismiss(kind, cx),
            Alert::Show(kind) => kind,
        };
        if !self.alerts.listening {
            let main = w.window_handle();
            let owner = cx.weak_entity();
            cx.on_system_notification_response(move |response, cx| {
                let _ = main.update(cx, |_, w, cx| {
                    let _ = owner.update(cx, |d, cx| {
                        if !d.alerts.accepts(&response)
                            || d.fault.is_some()
                            || d.connection.as_ref().is_some_and(Connection::closed)
                        {
                            return;
                        }
                        d.alerts.clear(cx);
                        #[cfg(target_os = "macos")]
                        {
                            d.status.hiding = false;
                        }
                        cx.activate(true);
                        w.activate_window();
                    });
                });
            });
            self.alerts.listening = true;
        }
        self.alerts.dismiss(kind, cx);
        let tag: SharedString = uuid::Uuid::new_v4().to_string().into();
        let body = match kind {
            Kind::Question => t("A conversation needs your input.", "有会话需要你回复。"),
            Kind::Join => t(
                "A device is waiting to join your network.",
                "有设备申请加入你的网络。",
            ),
        };
        self.alerts.shown.push((kind, tag.clone()));
        cx.show_system_notification(SystemNotification {
            tag,
            title: "Muster".into(),
            body: body.into(),
            actions: vec![],
        });
    }

    pub(super) fn notification_card(&self, cx: &Context<Self>) -> Div {
        let enabled = self.connection.as_ref().is_some_and(|c| c.alerts.enabled());
        settings::card()
            .child(row().py_1()
                .child(title(t("Background notifications","后台提醒")).flex_1())
                .child(Button::new("toggle-alerts")
                    .label(if enabled {t("Turn off","关闭提醒")} else {t("Turn on","开启提醒")})
                    .disabled(self.connection.is_none() || self.fault.is_some())
                    .when(!enabled, |b| b.outline())
                    .on_click(cx.listener(move |d, _, _, cx| {
                        let Some(client) = &mut d.connection else {return};
                        if client.alerts.set(!enabled).is_err() {
                            d.notice = Some(t("Could not save the notification preference.", "无法保存提醒设置。").into());
                        } else if enabled {
                            d.alerts.clear(cx);
                        }
                        cx.notify();
                    }))))
            .child(subtle(t("When this window is inactive, notify me about questions and join requests. Details stay in Muster.",
                "窗口在后台时，提醒我处理会话提问和入网申请。具体内容只在应用内显示。")))
            .child(subtle(if enabled {
                t("On · Delivery depends on your system notification settings.", "已开启 · 能否收到提醒取决于系统通知权限。")
            } else {
                t("Off · The system may ask for permission on the first notification.", "已关闭 · 首次发送提醒时，系统可能会请求通知权限。")
            }))
    }
}
