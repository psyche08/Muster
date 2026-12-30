//! Only AppCore can request a local check. A UI confirmation is neither
//! authentication nor evidence that the target has started or ended a lease.
use super::*;
use muster_proto::v1;
use settings::card;

#[cfg(target_os = "macos")]
mod apple;
#[cfg(target_os = "macos")]
use apple::Prompt;
#[cfg(windows)]
mod hello;
#[cfg(windows)]
use hello::Prompt;

#[derive(Clone, PartialEq)]
pub(super) enum Review {
    Member {
        network: String,
        name: String,
        fingerprint: String,
        control: app::DeviceLockedUseView,
        verification: bool,
    },
    Preference {
        device: String,
        name: String,
        required: bool,
    },
}

impl Review {
    pub(super) fn current(&self, vm: &app::ViewModel) -> bool {
        if vm.screen() != Screen::Settings {
            return false;
        }
        let section = vm.settings_section.as_ref().map(|s| s.section());
        match self {
            Self::Member {
                network,
                name,
                fingerprint,
                control,
                verification,
            } => {
                section == Some(Section::Members)
                    && control.enabled
                    && *verification == vm.require_locked_use_auth
                    && vm.device_locked_use.contains(control)
                    && vm.network.as_ref().is_some_and(|n| {
                        n.network_id == *network
                            && n.members.iter().any(|m| {
                                m.device_id == control.device_id
                                    && m.name == *name
                                    && m.fingerprint == *fingerprint
                            })
                    })
            }
            Self::Preference {
                device,
                name,
                required,
            } => {
                section == Some(Section::ThisDevice)
                    && *required == vm.require_locked_use_auth
                    && vm
                        .self_
                        .as_ref()
                        .is_some_and(|m| m.device_id == *device && m.name == *name)
            }
        }
    }

    pub(super) fn intent(self) -> It {
        match self {
            Self::Preference { required, .. } => It::SetRequireLockedUseAuth(!required),
            Self::Member { control, .. } => It::SetDeviceLockedUse(app::SetDeviceLockedUse {
                device_id: control.device_id,
                on: !control.on,
            }),
        }
    }

    pub(super) fn label(&self) -> &'static str {
        match self {
            Self::Preference { required: true, .. } => t("Turn off verification", "关闭身份验证"),
            Self::Preference { .. } => t("Require verification", "开启身份验证"),
            Self::Member { control, .. } if control.on => t("End Locked Use", "结束锁定使用"),
            Self::Member { .. } => t("Start Locked Use", "开始锁定使用"),
        }
    }

    pub(super) fn details(&self) -> Div {
        let mut panel = col().gap_2().child(title(self.label()));
        match self {
            Self::Member { name, fingerprint, control, verification, .. } => {
                panel = panel.child(title(name.clone()))
                    .child(subtle(if fingerprint.is_empty() { control.device_id.clone() } else { fingerprint.clone() }))
                    .child(control.status.clone());
                if control.on {
                    panel.child(subtle(t("Ask this Mac to end your session and lock its screen.",
                        "请求这台 Mac 结束你的锁定使用并锁定屏幕。")))
                } else {
                    panel.child(subtle(t("This Mac can unlock behind a black screen. Leaving this page does not end Locked Use. Return here to end it when you finish.",
                        "这台 Mac 可以在黑色遮罩下解锁。离开此页面不会结束锁定使用，请在操作完成后回到这里结束。")))
                        .when(*verification, |view| view.child(subtle(t("Verify your identity on this computer when prompted.",
                            "请根据系统提示在本机验证身份。"))))
                }
            }
            Self::Preference { name, required, .. } => panel.child(title(name.clone()))
                .child(if *required {
                    t("Muster and GPUI on this computer will no longer ask you to verify your identity before a new Locked Use session.",
                        "这台电脑上的 Muster 和 GPUI 在申请新的锁定使用前将不再要求验证本机身份。")
                } else {
                    t("Muster and GPUI on this computer will require a local identity check for each new Locked Use session. If verification is unavailable the session cannot start.",
                        "这台电脑上的 Muster 和 GPUI 每次申请新的锁定使用前都需要验证本机身份。验证不可用时将无法开始。")
                }),
        }
    }

    fn button(
        self,
        id: impl Into<ElementId>,
        label: &'static str,
        cx: &Context<Desktop>,
    ) -> Button {
        Button::new(id)
            .small()
            .label(label)
            .on_click(cx.listener(move |d, _, w, cx| {
                if self.current(&d.vm) {
                    d.review_focus.focus(w, cx);
                    d.network.review = Some(access::Review::LockedUse(self.clone()));
                    cx.notify();
                }
            }))
    }
}

#[cfg(test)]
mod tests;

impl Desktop {
    pub(super) fn lease_control(
        &self,
        n: &v1::NetworkStatus,
        member: &v1::MemberView,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let control = self
            .vm
            .device_locked_use
            .iter()
            .find(|v| v.device_id == member.device_id)?;
        let change = Review::Member {
            network: n.network_id.clone(),
            name: member.name.clone(),
            fingerprint: member.fingerprint.clone(),
            control: control.clone(),
            verification: self.vm.require_locked_use_auth,
        };
        let label = change.label();
        Some(
            row()
                .py_1()
                .border_t_1()
                .border_color(rgb(LINE))
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .child(title(t("Locked Use", "锁定使用")))
                        .child(subtle(control.status.clone())),
                )
                .child(
                    change
                        .button(format!("lease-{}", control.device_id), label, cx)
                        .disabled(!control.enabled),
                ),
        )
    }

    pub(super) fn lease_preference(&self, device: &v1::DeviceInfo, cx: &Context<Self>) -> Div {
        let required = self.vm.require_locked_use_auth;
        let change = Review::Preference {
            device: device.device_id.clone(),
            name: device.name.clone(),
            required,
        };
        card().py_3().child(row()
            .child(col().flex_1().min_w_0()
                .child(title(t("Verify identity before Locked Use", "锁定使用前验证本机身份")))
                .child(subtle(t("Applies to new sessions requested by Muster and GPUI on this computer.",
                    "适用于这台电脑上的 Muster 和 GPUI 发起的每次新申请。"))))
            .child(change.button("lease-verification", if required {t("On","已开启")} else {t("Off","已关闭")}, cx)
                .when(required, |b| b.primary())))
    }

    pub(super) fn verify_owner(
        &mut self,
        id: u64,
        reason: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let prompt = (self.ready
            && self.fault.is_none()
            && window.is_window_active()
            && !reason.trim().is_empty())
        .then(|| Prompt::new(window, &reason))
        .flatten();
        let Some(prompt) = prompt else {
            if let Some(client) = &self.connection {
                client.answer(id, Some(t("Local verification unavailable. Check your system sign-in settings and try again in the foreground.",
                    "本机身份验证不可用。请检查系统登录设置，在窗口前台重试。")));
            }
            return;
        };
        // The task owns the OS prompt. Hiding, disconnecting or replacing
        // this client drops it before another core can reuse the effect ID.
        self.verification = Some(cx.spawn(async move |weak, cx| {
            let until = std::time::Instant::now() + Duration::from_secs(15);
            let verified = loop {
                if let Some(ok) = prompt.poll() {
                    break ok;
                }
                if std::time::Instant::now() >= until {
                    break false;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
            };
            drop(prompt);
            let _ = weak.update(cx, |d, _| {
                if let Some(client) = &d.connection
                    && !client.closed()
                    && d.fault.is_none()
                {
                    client.core().effect_result(
                        id,
                        app::EffectResult {
                            ok: verified,
                            ..Default::default()
                        },
                    );
                }
            });
        }));
    }
}
