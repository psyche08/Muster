//! The UI only sends typed actions. Package selection, checks, download,
//! verification, scheduling and installation are owned by AppCore.
use super::*;
use app::{DesktopUpdateView as Update, desktop_update_action::Action};

fn version() -> &'static str {
    #[cfg(any(target_os = "macos", windows))]
    if let Some(version) = muster_app_core::desktop_update::gpui_version() {
        return version;
    }
    env!("CARGO_PKG_VERSION")
}

fn status(v: &Update) -> &'static str {
    match v.status.as_str() {
        "unpackaged" => t(
            "Open the GPUI portable package to get updates.",
            "请使用包含更新器的 GPUI 便携包。",
        ),
        "unconfigured" => t(
            "This build has no update server configured.",
            "这个构建尚未配置更新服务器。",
        ),
        _ if !v.supported => t(
            "Updates are unavailable on this platform.",
            "此平台暂不支持应用内更新。",
        ),
        "checking" => t("Checking for updates…", "正在检查更新…"),
        "current" => t("You’re up to date", "已是最新版本"),
        "available" => t("Update available", "发现新版本"),
        "downloading" => t("Downloading and verifying…", "正在下载并验证…"),
        "ready" => t("Ready to install", "已验证，可以安装"),
        "waiting" => t("Waiting for the desktop service…", "正在等待桌面服务…"),
        "deferred" => t("Waiting for current work to finish", "等待当前任务结束"),
        "installing" => t("Preparing to restart…", "正在准备重启…"),
        "error" => t("Update unsuccessful", "更新未完成"),
        _ => t("Experimental channel", "实验通道"),
    }
}

impl Desktop {
    pub(super) fn prepare_update(&self, active: bool, cx: &App) -> app::EffectResult {
        let editing = self.picking
            || self.form.is_some()
            || self.voice.pending()
            || self.report.is_some()
            || self.network.editor.is_some()
            || self.network.review.is_some()
            || self.gateway_editor.is_some()
            || self.model_editor.is_some()
            || self.ax_panel.is_some()
            || self.protection.pending()
            || self.remote.draft.is_some()
            || self.tasks.editing()
            || self
                .composer
                .iter()
                .chain(&self.recovered)
                .any(|c| c.editing(cx));
        if editing || self.fault.is_some() || !self.ready {
            return app::EffectResult {
                text: "defer".into(),
                error: t(
                    "Finish editing or save your draft before restarting.",
                    "请先完成编辑或保存草稿，再重启。",
                )
                .into(),
                ..Default::default()
            };
        }
        app::EffectResult {
            ok: true,
            text: if active { "foreground" } else { "background" }.into(),
            ..Default::default()
        }
    }

    fn updater_button(
        &self,
        v: &Update,
        kind: Action,
        id: &'static str,
        label: &'static str,
        cx: &Context<Self>,
    ) -> Button {
        let snapshot = v.clone();
        Button::new(id)
            .label(label)
            .small()
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.vm.screen() == Screen::Settings
                    && this.vm.desktop_update.as_ref() == Some(&snapshot)
                {
                    this.dispatch(
                        It::DesktopUpdateAction(app::DesktopUpdateAction {
                            action: kind as i32,
                        }),
                        cx,
                    )
                }
            }))
    }
    pub(super) fn update_card(&self, v: &Update, cx: &Context<Self>) -> Div {
        let mut actions = row().flex_wrap();
        if v.supported {
            if v.can_check {
                actions = actions.child(self.updater_button(
                    v,
                    Action::Check,
                    "update-check",
                    t("Check for updates", "检查更新"),
                    cx,
                ));
            }
            if v.can_download {
                actions = actions.child(
                    self.updater_button(
                        v,
                        Action::Download,
                        "update-download",
                        t("Download", "下载更新"),
                        cx,
                    )
                    .primary(),
                );
            }
            if v.can_install {
                actions = actions.child(
                    self.updater_button(
                        v,
                        Action::Install,
                        "update-install",
                        t("Install and restart GPUI", "安装并重启 GPUI"),
                        cx,
                    )
                    .primary(),
                );
            }
        }
        let mut card = settings::card()
            .gap_2()
            .py_3()
            .child(
                row()
                    .child(title(t("App updates", "应用更新")))
                    .child(subtle(format!("Muster GPUI  {}", version())).flex_1())
                    .child(actions),
            )
            .child(
                row()
                    .child(
                        div()
                            .size_2()
                            .rounded_full()
                            .bg(rgb(if !v.error.is_empty() {
                                0xbf4b29
                            } else if v.supported {
                                ACCENT
                            } else {
                                MUTED
                            })),
                    )
                    .child(status(v))
                    .when(!v.version.is_empty(), |d| d.child(title(v.version.clone()))),
            );
        if !v.error.is_empty() {
            card = card.child(subtle(v.error.clone()).text_color(rgb(0xa33721)));
        }
        if v.supported {
            let (toggle, label) = if v.automatic {
                (Action::AutoOff, t("Turn off", "关闭自动更新"))
            } else {
                (Action::AutoOn, t("Enable", "开启自动更新"))
            };
            card=card.child(row().border_t_1().border_color(rgb(LINE)).pt_2().mt_1()
                .child(col().gap_1().flex_1().min_w_0()
                    .child(t("Automatic updates","自动更新"))
                    .child(subtle(if v.automatic{
                        t("Checks hourly. GPUI restarts when idle. The desktop service keeps running.","每小时检查，空闲时安装并重启 GPUI。桌面服务保持运行。")
                    }else{
                        t("Check, download and restart manually.","由你决定何时检查、下载和重启。")
                    })))
                .child(self.updater_button(v,toggle,"update-auto",label,cx).disabled(matches!(v.status.as_str(),"installing"|"waiting"))));
        }
        card
    }
}

#[cfg(test)]
mod tests;
