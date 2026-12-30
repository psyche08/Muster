//! The daemon owns the network mode and AppCore owns the local app draft.
//! Keep only the snapshot the user reviewed, and invalidate it on change.
use super::*;

#[derive(Clone, PartialEq)]
pub(in crate::live) enum Review {
    #[cfg(any(target_os = "macos", windows))]
    LockedUse(locked_use::Review),
    #[cfg(target_os = "macos")]
    OrcaHistory { bundle: String, enabled: bool },
    Network {
        network: String,
        from: &'static str,
        to: &'static str,
    },
    Applications {
        policy: Box<v1::Policy>,
        draft: app::ApplicationAccessView,
    },
}

fn mode_name(mode: &str) -> &'static str {
    match mode {
        "advanced" => t("Advanced", "高级"),
        "basic" => t("Basic", "基础"),
        _ => t("Unknown", "未知"),
    }
}

impl Review {
    pub(in crate::live) fn current(&self, vm: &app::ViewModel) -> bool {
        let section = vm.settings_section.as_ref().map(|s| s.section());
        vm.screen() == Screen::Settings
            && match self {
                #[cfg(any(target_os = "macos", windows))]
                Self::LockedUse(review) => review.current(vm),
                #[cfg(target_os = "macos")]
                Self::OrcaHistory { bundle, enabled } => {
                    section == Some(Section::Access)
                        && !vm.embedded
                        && !bundle.is_empty()
                        && vm.application_access.as_ref().is_some_and(|a| {
                            a.orca_bundle_id == *bundle && a.orca_separate_history == *enabled
                        })
                }
                Self::Network { network, from, .. } => {
                    section == Some(Section::Members)
                        && vm.can_invite
                        && vm
                            .network
                            .as_ref()
                            .is_some_and(|n| n.network_id == *network && n.access_mode == *from)
                }
                Self::Applications { policy, draft } => {
                    section == Some(Section::Access)
                        && draft.changed
                        && vm.application_access.as_ref() == Some(draft)
                        && vm.policy.as_ref() == Some(policy.as_ref())
                }
            }
    }

    fn intent(self) -> It {
        match self {
            #[cfg(any(target_os = "macos", windows))]
            Self::LockedUse(review) => review.intent(),
            #[cfg(target_os = "macos")]
            Self::OrcaHistory { enabled, .. } => It::SetOrcaSeparateHistory(!enabled),
            Self::Network { to, .. } => {
                It::SetNetworkAccessMode(v1::NetworkSetAccessModeRequest { mode: to.into() })
            }
            // Send the unchanged local policy. AppCore merges its own draft.
            Self::Applications { policy, .. } => It::SetPolicy(app::SetPolicy {
                policy: Some(*policy),
            }),
        }
    }

    pub(in crate::live) fn render(&self, d: &Desktop, cx: &Context<Desktop>) -> Div {
        let mut panel = card().gap_3().py_4();
        let save = match self {
            #[cfg(target_os = "macos")]
            Self::OrcaHistory { enabled, .. } => {
                panel = panel.child(title(t(
                    "Orca CLI history on this Mac",
                    "本机 Orca 命令行历史",
                )));
                if *enabled {
                    panel = panel.child(subtle(t(
                        "New Orca terminals will use the usual CLI locations. The startup rule remains inactive in ~/.zshrc. Existing history and open terminals are unchanged.",
                        "新开的 Orca 终端将使用常规历史目录。~/.zshrc 中的规则会保留并停用。已有记录和打开的终端不受影响。",
                    )));
                    t("Turn off separation", "关闭独立历史")
                } else {
                    panel = panel.child(subtle(t(
                        "The first time you enable this, Muster adds a rule to ~/.zshrc for new interactive Orca terminals. Existing sessions, history and credentials stay in place.",
                        "首次启用会在 ~/.zshrc 中添加一段规则，只影响新开的 Orca 交互式终端。已有会话、历史记录和凭据不会迁移。",
                    )))
                    .child("Codex   ·   ~/.orca/codex")
                    .child("Claude Code   ·   ~/.orca/claude");
                    t("Enable separate history", "启用独立历史")
                }
            }
            #[cfg(any(target_os = "macos", windows))]
            Self::LockedUse(review) => {
                panel = panel.child(review.details());
                review.label()
            }
            Self::Network { from, to, .. } => {
                panel = panel.child(title(t("Change access for this network?", "切换整个网络的访问模式？")))
                    .child(format!("{} → {}", mode_name(from), mode_name(to)))
                    .child(subtle(t(
                        "This affects all members. Basic uses one network switch. Advanced applies protocol and port rules. Stored rules are kept when you switch. Every device must support the change.",
                        "这会影响全体成员。基础模式统一开关网络访问，高级模式按协议和端口管理。切换会保留已保存的规则，所有设备都需支持此变更。")));
                t("Change network mode", "确认切换")
            }
            Self::Applications { draft, .. } => {
                panel = panel.child(title(t("Review local app control", "核对本机应用控制权限")))
                    .child(subtle(t("Only the apps listed here will be allowed. Existing device and service permissions still apply.",
                        "仅允许控制列表中的应用。原有的设备和服务权限仍然生效。")));
                if draft.bundles.is_empty() {
                    panel = panel.child(title(t(
                        "Disable control of all desktop apps",
                        "禁止远程控制所有桌面应用",
                    )));
                }
                for id in &draft.bundles {
                    let name = draft.agents.iter().find(|a| a.bundle_id == *id);
                    panel = panel.child(match name {
                        Some(a) => format!("{} · {id}", a.label),
                        None => id.clone(),
                    });
                }
                t("Save on this device", "保存到本机")
            }
        };
        let expected = self.clone();
        panel.child(
            row()
                .child(
                    Button::new("cancel-access-review")
                        .small()
                        .label(t("Cancel", "取消"))
                        .on_click(cx.listener(|d, _, _, cx| {
                            d.network.review = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("confirm-access-review")
                        .small()
                        .primary()
                        .label(save)
                        .disabled(d.vm.busy)
                        .on_click(cx.listener(move |d, _, _, cx| {
                            if !d.vm.busy
                                && d.network.review.as_ref() == Some(&expected)
                                && let Some(review) = d.network.review.take()
                                && review.current(&d.vm)
                            {
                                d.dispatch(review.intent(), cx);
                            }
                        })),
                ),
        )
    }
}

impl Desktop {
    pub(in crate::live) fn orca_history_available(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            !self.vm.embedded
                && self.network.orca_installed
                && self
                    .vm
                    .application_access
                    .as_ref()
                    .is_some_and(|a| !a.orca_bundle_id.is_empty())
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }

    #[cfg(target_os = "macos")]
    pub(in crate::live) fn orca_history_card(&self, cx: &Context<Self>) -> Option<Div> {
        if !self.orca_history_available() {
            return None;
        }
        let apps = self.vm.application_access.as_ref()?;
        let enabled = apps.orca_separate_history;
        let review = Review::OrcaHistory {
            bundle: apps.orca_bundle_id.clone(),
            enabled,
        };
        Some(card().py_3()
            .child(row().child(title(t("Separate Orca CLI history", "Orca 命令行独立历史")).flex_1())
                .child(Button::new("settings-orca-separate-history")
                    .small()
                    .disabled(self.vm.busy)
                    .label(if enabled {t("On", "已开启")} else {t("Off", "已关闭")})
                    .when(enabled, |b| b.primary())
                    .on_click(cx.listener(move |d, _, w, cx| {
                        if !d.vm.busy && d.orca_history_available() && review.current(&d.vm) {
                            d.network.review = Some(review.clone());
                            d.review_focus.focus(w, cx);
                            cx.notify();
                        }
                    }))))
            .child(subtle(t(
                "Keep Codex and Claude Code history in separate folders for new Orca terminals on this Mac.",
                "仅在本机新开的 Orca 终端中，分别存放 Codex 和 Claude Code 的历史记录。",
            ))))
    }

    pub(in crate::live) fn network_mode(
        &self,
        n: &v1::NetworkStatus,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let (from, to) = match n.access_mode.as_str() {
            "basic" => ("basic", "advanced"),
            "advanced" => ("advanced", "basic"),
            _ => return None,
        };
        let network = n.network_id.clone();
        let mut controls = row()
            .py_1()
            .child(title(t("Network access mode", "网络访问模式")).flex_1())
            .child(subtle(mode_name(from)));
        if self.vm.can_invite {
            controls = controls.child(
                Button::new("change-network-mode")
                    .small()
                    .disabled(self.vm.busy)
                    .label(if to == "advanced" {
                        t("Switch to advanced…", "切换到高级…")
                    } else {
                        t("Switch to basic…", "切换到基础…")
                    })
                    .on_click(cx.listener(move |d, _, _, cx| {
                        let review = Review::Network {
                            network: network.clone(),
                            from,
                            to,
                        };
                        if !d.vm.busy && review.current(&d.vm) {
                            d.network.review = Some(review);
                            cx.notify();
                        }
                    })),
            );
        }
        Some(card().child(controls))
    }

    pub(in crate::live) fn application_access(&self, cx: &Context<Self>) -> Option<Div> {
        let apps = self.vm.application_access.as_ref()?;
        self.vm.policy.as_ref()?;
        let mut panel = card().gap_2()
            .child(title(t("Remote control of local apps","远程控制本机应用")))
            .child(subtle(t("Changes take effect after saving. Access to conversation history is managed separately.",
                "保存后生效。会话历史的访问权限单独管理。")));
        for (i, choice) in apps
            .agents
            .iter()
            .enumerate()
            .filter(|(_, a)| !a.bundle_id.is_empty())
        {
            let enabled = choice.enabled;
            let shown = choice.clone();
            panel = panel.child(
                row()
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .child(title(choice.label.clone()).truncate())
                            .child(subtle(choice.bundle_id.clone()).truncate()),
                    )
                    .child(
                        Button::new(("app-control", i))
                            .small()
                            .disabled(self.vm.busy)
                            .label(if enabled {
                                t("Allowed", "已允许")
                            } else {
                                t("Off", "已关闭")
                            })
                            .when(enabled, |b| b.primary())
                            .on_click(cx.listener(move |d, _, _, cx| {
                                if !d.vm.busy
                                    && d.vm
                                        .application_access
                                        .as_ref()
                                        .is_some_and(|a| a.agents.contains(&shown))
                                {
                                    d.dispatch(
                                        It::EditApplicationAccess(app::EditApplicationAccess {
                                            bundle_id: shown.bundle_id.clone(),
                                            enabled: !enabled,
                                        }),
                                        cx,
                                    );
                                }
                            })),
                    ),
            );
        }
        if apps.changed {
            panel = panel.child(
                row()
                    .py_1()
                    .child(subtle(t("Unsaved changes", "尚未保存")).flex_1())
                    .child(
                        Button::new("review-app-access")
                            .small()
                            .primary()
                            .label(t("Review changes…", "核对变更…"))
                            .disabled(self.vm.busy)
                            .on_click(cx.listener(|d, _, _, cx| {
                                if !d.vm.busy
                                    && let (Some(policy), Some(draft)) =
                                        (&d.vm.policy, &d.vm.application_access)
                                {
                                    let review = Review::Applications {
                                        policy: Box::new(policy.clone()),
                                        draft: draft.clone(),
                                    };
                                    if review.current(&d.vm) {
                                        d.network.review = Some(review);
                                        cx.notify();
                                    }
                                }
                            })),
                    ),
            );
        }
        Some(panel)
    }
}
