use super::*;
use settings::card;

#[derive(Clone, PartialEq)]
pub(super) struct Offer {
    key: String,
    uuid: String,
    pub action: app::PanelAction,
}
impl Offer {
    pub fn new(key: &str, uuid: &str, a: &app::PanelAction) -> Self {
        Self {
            key: key.into(),
            uuid: uuid.into(),
            action: a.clone(),
        }
    }
    pub fn intent(&self) -> It {
        It::MenuAction(app::MenuAction {
            row_key: self.key.clone(),
            action_id: self.action.id.clone(),
            ..Default::default()
        })
    }
    // Recheck the original button, including confirmation text and display
    // identity. A reopened panel must never inherit a pending answer.
    fn current(&self, vm: &app::ViewModel) -> bool {
        let Some(m) = menu(vm) else { return false };
        if !self.action.enabled || !m.panel_open {
            return false;
        }
        let listed = |key: &str, uuid: &str, actions: &[app::PanelAction]| {
            self.key == key && self.uuid == uuid && actions.contains(&self.action)
        };
        if m.attention.iter().any(|r| {
            listed(&r.key, "", &r.actions)
                && (r.kind() != app::AttentionKind::AttentionDeskInvite
                    || self.action.role() != app::ActionRole::Primary
                    || self.action.confirm.is_some())
        }) || m.sessions.iter().any(|r| listed(&r.key, "", &r.actions))
        {
            return true;
        }
        vm.monitors
            .as_ref()
            .filter(|v| v.supported && !v.loading)
            .is_some_and(|v| {
                v.groups
                    .iter()
                    .filter(|g| g.this_mac && g.expanded)
                    .flat_map(|g| &g.rows)
                    .any(|r| listed(&r.key, &r.uuid, &r.actions))
                    || v.disconnected
                        .iter()
                        .any(|r| listed(&r.key, &r.uuid, &r.actions))
            })
    }
}

pub(super) struct Panel {
    owner: Entity<Desktop>,
    main: AnyWindowHandle,
    focus: FocusHandle,
    review: Option<Offer>,
    expanded: Option<(String, String)>,
}

impl Panel {
    pub fn new(
        owner: Entity<Desktop>,
        main: AnyWindowHandle,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        w.set_window_title("Muster GPUI Menu");
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        cx.observe_window_activation(w, |_, w, _| {
            if !w.is_window_active() {
                w.remove_window()
            }
        })
        .detach();
        cx.observe(&owner, |p, d, cx| {
            let vm = &d.read(cx).vm;
            if p.review.as_ref().is_some_and(|r| !r.current(vm)) {
                p.review = None;
            }
            if p.expanded.as_ref().is_some_and(|(key, uuid)| {
                !vm.monitors.as_ref().is_some_and(|v| {
                    v.supported
                        && !v.loading
                        && v.groups
                            .iter()
                            .filter(|g| g.this_mac && g.expanded)
                            .flat_map(|g| &g.rows)
                            .any(|r| &r.key == key && &r.uuid == uuid)
                })
            }) {
                p.expanded = None;
            }
            cx.notify()
        })
        .detach();
        let handle = w.window_handle();
        cx.on_release(move |p, cx| {
            p.owner.update(cx, |d, cx| {
                if d.status.popup == Some(handle) {
                    d.status.popup = None;
                    d.panel_event(false, cx);
                }
            });
        })
        .detach();
        Self {
            owner,
            main,
            focus,
            review: None,
            expanded: None,
        }
    }
    fn send(&self, it: It, cx: &mut Context<Self>) {
        self.owner.update(cx, |d, cx| d.dispatch(it, cx));
    }
    fn raise(&self, w: &mut Window, cx: &mut Context<Self>) {
        self.owner.update(cx, |d, _| d.status.hiding = false);
        w.remove_window();
        let handle = self.main;
        cx.defer(move |cx| {
            cx.activate(true);
            let _ = handle.update(cx, |_, main, _| main.activate_window());
        });
    }
    fn navigate(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        it: Option<It>,
        cx: &Context<Self>,
    ) -> Button {
        Button::new(id)
            .small()
            .ghost()
            .tab_stop(true)
            .label(label)
            .on_click(cx.listener(move |p, _, w, cx| {
                if let Some(i) = it.clone() {
                    p.send(i, cx)
                }
                p.raise(w, cx)
            }))
    }
    fn perform(&mut self, offer: &Offer, w: &mut Window, cx: &mut Context<Self>) {
        if !offer.current(&self.owner.read(cx).vm) {
            return;
        }
        self.review = None;
        self.send(offer.intent(), cx);
        if offer.action.presentation() == app::Presentation::RaiseMainWindow {
            self.raise(w, cx)
        }
        cx.notify();
    }
    fn buttons(
        &self,
        key: &str,
        uuid: &str,
        actions: &[app::PanelAction],
        cx: &Context<Self>,
    ) -> Div {
        let mut buttons = row().justify_end().flex_wrap().gap_1();
        for (i, a) in actions.iter().enumerate() {
            let offer = Offer::new(key, uuid, a);
            buttons = buttons.child(
                Button::new((SharedString::from(key.to_owned()), i))
                    .small()
                    .tab_stop(true)
                    .label(a.label.clone())
                    .disabled(!offer.current(&self.owner.read(cx).vm))
                    .when(a.role() == app::ActionRole::Primary, |b| b.primary())
                    .when(a.role() == app::ActionRole::Destructive, |b| b.danger())
                    .when(!a.disabled_reason.is_empty(), |b| {
                        b.tooltip(a.disabled_reason.clone())
                    })
                    .on_click(cx.listener(move |p, _, w, cx| {
                        if !offer.current(&p.owner.read(cx).vm) {
                            return;
                        }
                        if offer.action.confirm.is_some() {
                            p.review = Some(offer.clone());
                            p.focus.focus(w, cx);
                            cx.notify();
                        } else {
                            p.perform(&offer, w, cx)
                        }
                    })),
            );
        }
        buttons
    }
    fn confirmation(&self, a: &Offer, c: &app::Confirm, cx: &Context<Self>) -> Div {
        let expected = a.clone();
        card()
            .gap_3()
            .py_4()
            .child(title(c.title.clone()))
            .child(div().child(c.message.clone()))
            .child(
                row()
                    .justify_end()
                    .child(
                        Button::new("panel-cancel")
                            .tab_stop(true)
                            .label(c.cancel_label.clone())
                            .on_click(cx.listener(|p, _, _, cx| {
                                p.review = None;
                                cx.notify()
                            })),
                    )
                    .child(
                        Button::new("panel-confirm")
                            .tab_stop(true)
                            .label(c.confirm_label.clone())
                            .when(a.action.role() == app::ActionRole::Destructive, |b| {
                                b.danger()
                            })
                            .when(a.action.role() != app::ActionRole::Destructive, |b| {
                                b.primary()
                            })
                            .on_click(cx.listener(move |p, _, w, cx| {
                                if p.review.as_ref() == Some(&expected) {
                                    p.perform(&expected, w, cx)
                                }
                            })),
                    ),
            )
    }

    fn attention(&self, r: &app::MenuAttentionRow, cx: &Context<Self>) -> Div {
        let mut item = card().px_3().gap_2().child(title(r.title.clone()));
        for text in [&r.detail, &r.scope_label]
            .into_iter()
            .filter(|v| !v.is_empty())
        {
            item = item.child(subtle(text.clone()));
        }
        item.child(self.buttons(&r.key, "", &r.actions, cx))
    }
    fn sessions(&self, m: &app::MenuBarView, cx: &Context<Self>) -> Div {
        let mut list = card().px_3().gap_2().child(title(t("Sessions", "会话")));
        if m.sessions.is_empty() {
            list = list.child(subtle(m.sessions_empty.clone()))
        }
        for (i, r) in m.sessions.iter().enumerate() {
            let key = r.key.clone();
            let mut item = col()
                .gap_1()
                .child(
                    row()
                        .child(div().min_w_0().flex_1().truncate().child(r.title.clone()))
                        .child(
                            Button::new(("panel-session", i))
                                .small()
                                .tab_stop(true)
                                .label(t("Open", "打开"))
                                .on_click(cx.listener(move |p, _, w, cx| {
                                    if menu(&p.owner.read(cx).vm).is_some_and(|m| {
                                        m.panel_open && m.sessions.iter().any(|r| r.key == key)
                                    }) {
                                        p.send(
                                            It::MenuAction(app::MenuAction {
                                                row_key: key.clone(),
                                                action_id: "open".into(),
                                                ..Default::default()
                                            }),
                                            cx,
                                        );
                                        p.raise(w, cx);
                                    }
                                })),
                        ),
                )
                .child(subtle(r.origin_label.clone()));
            if !r.hint.is_empty() {
                item = item.child(subtle(r.hint.clone()))
            }
            if !r.actions.is_empty() {
                item = item.child(self.buttons(&r.key, "", &r.actions, cx))
            }
            list = list.child(item)
        }
        for r in &m.offline_hosts {
            list = list.child(subtle(r.text.clone()))
        }
        if let Some(more) = &m.sessions_more {
            list = list.child(self.navigate(
                "more-sessions",
                more.label.clone(),
                Some(agents("*")),
                cx,
            ))
        }
        list
    }

    fn body(&self, m: &app::MenuBarView, cx: &Context<Self>) -> Div {
        let d = self.owner.read(cx);
        let vm = &d.vm;
        let mut body = col().gap_2();
        if let Some(a) = &self.review
            && let Some(c) = &a.action.confirm
        {
            return body.child(self.confirmation(a, c, cx));
        }
        if !m.panel_open || m.service() == app::ServiceState::ServiceStarting {
            return body.child(subtle(t("Connecting…", "正在连接…")));
        }
        if matches!(
            m.service(),
            app::ServiceState::ServiceNeedsSetup | app::ServiceState::ServiceUnreachable
        ) && let Some(card) = m
            .attention
            .iter()
            .find(|r| r.kind() == app::AttentionKind::AttentionService)
        {
            return body.child(self.attention(card, cx));
        }
        if !m.attention.is_empty() {
            body = body.child(title(t("Needs attention", "需要处理")));
            for r in &m.attention {
                body = body.child(self.attention(r, cx))
            }
        }
        if let Some(more) = &m.attention_more {
            body = body.child(self.navigate(
                "more-attention",
                more.label.clone(),
                Some(agents("*")),
                cx,
            ));
        }
        body = body.child(self.sessions(m, cx));
        if let Some(desk) = vm.desk.as_ref().filter(|v| v.supported) {
            let mut share = card().px_3();
            if desk.loading {
                share = share.child(subtle(desk.loading_text.clone()))
            } else {
                let enabled = desk.enabled;
                share = share
                    .child(
                        row()
                            .child(title(desk.switch_label.clone()).flex_1())
                            .child(
                                Button::new("panel-share")
                                    .small()
                                    .tab_stop(true)
                                    .disabled(!desk.switch_editable)
                                    .label(if enabled {
                                        t("Turn off", "关闭")
                                    } else {
                                        t("Turn on", "开启")
                                    })
                                    .on_click(cx.listener(move |p, _, _, cx| {
                                        if p.owner.read(cx).vm.desk.as_ref().is_some_and(|v| {
                                            v.supported
                                                && !v.loading
                                                && v.switch_editable
                                                && v.enabled == enabled
                                        }) {
                                            p.send(
                                                It::Desk(app::DeskIntent {
                                                    op: Some(app::desk_intent::Op::SetEnabled(
                                                        !enabled,
                                                    )),
                                                }),
                                                cx,
                                            );
                                        }
                                    })),
                            ),
                    )
                    .child(subtle(desk.switch_caption.clone()));
                if !desk.switch_disabled_reason.is_empty() {
                    share = share.child(subtle(desk.switch_disabled_reason.clone()))
                }
            }
            body = body.child(share);
        }
        if let Some(v) = vm.monitors.as_ref().filter(|v| v.supported) {
            let mut monitors = card().px_3().gap_2().child(
                row()
                    .child(title(t("Displays", "显示器")).flex_1())
                    .child(self.navigate(
                        "panel-displays",
                        t("Settings…", "设置…"),
                        Some(setting(Section::Displays)),
                        cx,
                    )),
            );
            if v.loading {
                monitors = monitors.child(subtle(t("Loading…", "正在加载…")))
            } else {
                for g in v.groups.iter().filter(|g| g.this_mac && g.expanded) {
                    for r in &g.rows {
                        let key = (r.key.clone(), r.uuid.clone());
                        let expanded = self.expanded.as_ref() == Some(&key);
                        let primary = r
                            .actions
                            .iter()
                            .all(|a| a.role() == app::ActionRole::Primary);
                        let mut label =
                            row().child(div().min_w_0().truncate().flex_1().child(r.title.clone()));
                        if !primary {
                            label = label.child(
                                Button::new(format!("display-options-{}", r.key))
                                    .small()
                                    .ghost()
                                    .tab_stop(true)
                                    .tooltip(t("Display actions", "显示器操作"))
                                    .label(if expanded {
                                        t("Less", "收起")
                                    } else {
                                        "•••"
                                    })
                                    .on_click(cx.listener(move |p, _, _, cx| {
                                        p.expanded = (!expanded).then(|| key.clone());
                                        cx.notify();
                                    })),
                            );
                        }
                        monitors = monitors.child(label);
                        if let Some(level) = d.displays.control(r, cx) {
                            monitors = monitors.child(level)
                        }
                        if !r.state_text.is_empty() {
                            monitors = monitors.child(subtle(r.state_text.clone()))
                        }
                        let actions = r
                            .actions
                            .iter()
                            .filter(|a| expanded || a.role() == app::ActionRole::Primary)
                            .cloned()
                            .collect::<Vec<_>>();
                        if !actions.is_empty() {
                            monitors = monitors.child(self.buttons(&r.key, &r.uuid, &actions, cx))
                        }
                    }
                }
                for r in &v.disconnected {
                    monitors = monitors
                        .child(div().child(r.title.clone()))
                        .child(self.buttons(&r.key, &r.uuid, &r.actions, cx));
                }
            }
            body = body.child(monitors)
        }
        if !m.subscription_windows.is_empty() {
            let mut usage = card().px_3().child(title(t("Remaining usage", "剩余额度")));
            for r in &m.subscription_windows {
                usage = usage.child(
                    row()
                        .child(subtle(format!("{} · {} min", r.provider, r.minutes)).flex_1())
                        .child(title(format!("{:.0}%", r.remaining))),
                );
            }
            body = body.child(usage)
        }
        body
    }
}
impl Render for Panel {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let d = self.owner.read(cx);
        let mut surface = col()
            .size_full()
            .p_3()
            .gap_2()
            .bg(rgb(0xf2f7f6))
            .text_color(rgb(INK))
            .text_sm()
            .track_focus(&self.focus)
            .on_modifiers_changed(cx.listener(|_, _, _, cx| cx.notify()))
            .capture_key_down(cx.listener(|p, e: &KeyDownEvent, w, cx| {
                match e.keystroke.key.as_str() {
                    "escape" | "enter" if p.review.is_some() => {
                        p.review = None;
                        cx.notify()
                    }
                    "escape" => w.remove_window(),
                    "up" => w.focus_prev(cx),
                    "tab" if e.keystroke.modifiers.shift => w.focus_prev(cx),
                    "down" | "tab" => w.focus_next(cx),
                    _ => return,
                }
                w.prevent_default();
                cx.stop_propagation();
            }));
        if let Some(m) = menu(&d.vm) {
            let pause = w.modifiers().alt && !m.pause_and_quit_label.is_empty();
            let quit_label = if pause {
                m.pause_and_quit_label.clone()
            } else {
                t("Quit", "退出").to_owned()
            };
            surface = surface
                .child(
                    row()
                        .child(title("Muster").text_lg().text_color(rgb(ACCENT)).flex_1())
                        .child(self.navigate(
                            "panel-open",
                            t("Open Muster", "打开 Muster"),
                            None,
                            cx,
                        )),
                )
                .child(subtle(m.summary.clone()))
                .child(
                    div()
                        .id(if self.review.is_some() {
                            "panel-review"
                        } else {
                            "panel-list"
                        })
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(self.body(m, cx)),
                );
            if self.review.is_none() {
                if !m.quit_caption.is_empty() {
                    surface = surface.child(subtle(m.quit_caption.clone()))
                }
                surface = surface.child(
                    row()
                        .justify_between()
                        .child(self.navigate(
                            "panel-settings",
                            t("Settings…", "设置…"),
                            Some(setting(Section::General)),
                            cx,
                        ))
                        .child(
                            Button::new("panel-quit")
                                .small()
                                .ghost()
                                .tab_stop(true)
                                .label(quit_label)
                                .on_click(cx.listener(move |p, _, w, cx| {
                                    if pause {
                                        if w.modifiers().alt {
                                            p.owner.update(cx, |d, cx| d.pause_and_quit(cx))
                                        }
                                    } else {
                                        cx.quit()
                                    }
                                })),
                        ),
                );
            }
        }
        surface
    }
}
