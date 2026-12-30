//! AppCore owns sharing policy, layout, admission and conflicts. The window
//! retains the active confirmation, pointer interaction and coordinate inputs.
mod arrangement;
mod map;
#[cfg(test)]
mod tests;
use super::*;
use app::{DeskView, PanelAction, desk_intent::Op};
use settings::card;

pub(super) struct Ui {
    pub(super) review: Option<Offer>,
    map: map::Surface,
    focus: FocusHandle,
    coords: Option<arrangement::Coords>,
    inspected: Option<String>,
}

impl Ui {
    pub(super) fn new(cx: &Context<Desktop>) -> Self {
        Self {
            review: None,
            map: Default::default(),
            focus: cx.focus_handle(),
            coords: None,
            inspected: None,
        }
    }
}
fn view(vm: &app::ViewModel) -> Option<&DeskView> {
    if vm.screen() != Screen::Settings
        || vm.settings_section.as_ref()?.section() != Section::SharedMacs
    {
        return None;
    }
    vm.desk.as_deref().filter(|d| d.supported && !d.loading)
}
fn intent(op: Op) -> It {
    It::Desk(app::DeskIntent { op: Some(op) })
}

#[derive(Clone, PartialEq)]
pub(super) struct Offer {
    key: String,
    device: String,
    action: PanelAction,
}
impl Offer {
    fn new(key: &str, device: &str, action: &PanelAction) -> Self {
        Self {
            key: key.into(),
            device: device.into(),
            action: action.clone(),
        }
    }
    // Compare the entire offer, including its confirmation text. A stale
    // button must not follow another member with the same display name.
    fn current(&self, d: &DeskView) -> bool {
        let a = &self.action;
        if !a.enabled {
            return false;
        }
        if let Some(draft) = &d.draft {
            return self.key == draft.key
                && [
                    &draft.cancel,
                    &draft.apply,
                    &draft.revert,
                    &draft.auto_arrange,
                    &draft.apply_mine,
                    &draft.load_theirs,
                ]
                .into_iter()
                .any(|item| item.as_ref() == Some(a));
        }
        if self.key == d.key {
            return [
                &d.status_fix,
                &d.take_back,
                &d.resume,
                &d.empty_action,
                &d.switch_action,
            ]
            .into_iter()
            .any(|item| item.as_ref() == Some(a));
        }
        if let Some(m) = d
            .members
            .iter()
            .find(|m| m.key == self.key && m.device_id == self.device)
        {
            if m.share_action.as_ref() == Some(a) {
                return m.share || a.confirm.is_some();
            }
            return m.actions.contains(a) || m.menu_actions.contains(a);
        }
        if let Some(m) = d
            .candidates
            .iter()
            .find(|m| m.key == self.key && m.device_id == self.device)
        {
            return m.add.as_ref() == Some(a) && a.confirm.is_some();
        }
        if d.permissions
            .iter()
            .any(|p| p.key == self.key && p.fixes.contains(a))
        {
            return true;
        }
        d.layout.as_ref().is_some_and(|l| {
            l.key == self.key && l.arrange.as_ref() == Some(a)
                || l.tiles.iter().any(|t| {
                    t.key == self.key && t.device_id == self.device && t.actions.contains(a)
                })
        })
    }
    fn intent(&self) -> It {
        It::MenuAction(app::MenuAction {
            row_key: self.key.clone(),
            action_id: self.action.id.clone(),
            ..Default::default()
        })
    }
    fn button(self, id: impl Into<ElementId>, cx: &Context<Desktop>) -> Button {
        let a = &self.action;
        Button::new(id)
            .small()
            .label(a.label.clone())
            .disabled(!a.enabled)
            .when(a.role() == app::ActionRole::Primary, |b| b.primary())
            .when(a.role() == app::ActionRole::Destructive, |b| b.danger())
            .when(!a.disabled_reason.is_empty(), |b| {
                b.tooltip(a.disabled_reason.clone())
            })
            .on_click(cx.listener(move |d, _, w, cx| d.desk_action(&self, w, cx)))
    }
    fn confirmation(&self, c: &app::Confirm, cx: &Context<Desktop>) -> Div {
        let expected = self.clone();
        card()
            .py_4()
            .gap_3()
            .child(title(c.title.clone()).text_lg())
            .child(div().child(c.message.clone()))
            .child(
                row()
                    .justify_end()
                    .child(
                        Button::new("desk-cancel")
                            .label(c.cancel_label.clone())
                            .on_click(cx.listener(|d, _, _, cx| {
                                d.desk.review = None;
                                cx.notify()
                            })),
                    )
                    .child(
                        Button::new("desk-confirm")
                            .label(c.confirm_label.clone())
                            .when(self.action.role() == app::ActionRole::Destructive, |b| {
                                b.danger()
                            })
                            .when(self.action.role() != app::ActionRole::Destructive, |b| {
                                b.primary()
                            })
                            .on_click(cx.listener(move |d, _, _, cx| {
                                if d.desk.review.as_ref() == Some(&expected)
                                    && view(&d.vm).is_some_and(|v| expected.current(v))
                                {
                                    d.dispatch(expected.intent(), cx);
                                }
                            })),
                    ),
            )
    }
}

fn detail(line: &str, tone: i32) -> Div {
    subtle(line.to_owned()).text_color(rgb(match app::Tone::try_from(tone) {
        Ok(app::Tone::Failed) => 0xad3535,
        Ok(app::Tone::Attention) => 0x905706,
        Ok(app::Tone::Success) => ACCENT,
        _ => MUTED,
    }))
}

fn toggle(id: &'static str, on: bool, op: Op, cx: &Context<Desktop>) -> Button {
    action(
        id,
        if on {
            t("Turn off", "关闭")
        } else {
            t("Turn on", "开启")
        },
        intent(op),
        cx,
    )
    .when(!on, |b| b.primary())
}

fn options(d: &DeskView, cx: &Context<Desktop>) -> Div {
    let mut panel = card()
        .gap_3()
        .py_3()
        .child(title(t("Connection and locking", "连接与锁屏")))
        .child(
            row()
                .child(
                    subtle(t(
                        "Allow sharing over relay connections",
                        "允许通过中继连接共享",
                    ))
                    .flex_1(),
                )
                .child(toggle(
                    "desk-relay",
                    d.allow_relay,
                    Op::SetAllowRelay(!d.allow_relay),
                    cx,
                )),
        );
    for (id, label, values, selected, choose) in [
        (
            "desk-interface",
            t("Connect over", "连接方式"),
            &d.interface_options,
            &d.interface,
            Op::SetInterface as fn(String) -> Op,
        ),
        (
            "desk-lock",
            d.lock_label.as_str(),
            &d.lock_sources,
            &d.lock_source,
            Op::SetLockSource,
        ),
    ] {
        if values.is_empty() {
            continue;
        }
        let mut chips = row().flex_wrap().child(subtle(label.to_owned()).mr_2());
        let mut hint = None;
        for (i, item) in values.iter().enumerate() {
            let active = selected == &item.value;
            if active && !item.detail.is_empty() {
                hint = Some(item.detail.clone())
            }
            let op = choose(item.value.clone());
            chips = chips.child(
                action((id, i), item.label.clone(), intent(op), cx).when(active, |b| {
                    b.bg(rgb(0xdcefe9)).text_color(rgb(ACCENT)).disabled(true)
                }),
            );
        }
        panel = panel
            .child(chips)
            .when_some(hint, |p, s| p.child(subtle(s)));
    }
    panel
}

impl Desktop {
    pub(super) fn sync_desk(
        &mut self,
        vm: &app::ViewModel,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(d) = view(vm) else {
            if view(&self.vm).is_some() {
                self.desk = Ui::new(cx)
            }
            return;
        };
        if vm.settings_section != self.vm.settings_section
            || vm.self_.as_ref().map(|m| &m.device_id)
                != self.vm.self_.as_ref().map(|m| &m.device_id)
            || vm.network.as_ref().map(|n| &n.network_id)
                != self.vm.network.as_ref().map(|n| &n.network_id)
        {
            self.desk = Ui::new(cx);
        }
        if self.desk.review.as_ref().is_some_and(|r| !r.current(d)) {
            self.desk.review = None
        }
        if self.desk.inspected.as_ref().is_some_and(|k| {
            !d.layout
                .as_ref()
                .is_some_and(|l| l.tiles.iter().any(|t| &t.key == k))
        }) {
            self.desk.inspected = None;
        }
        self.sync_arrangement(d, w, cx);
    }

    fn desk_action(&mut self, a: &Offer, w: &mut Window, cx: &mut Context<Self>) {
        if !view(&self.vm).is_some_and(|v| a.current(v)) {
            return;
        }
        if a.action.confirm.is_some() {
            self.desk.review = Some(a.clone());
            self.review_focus.focus(w, cx);
            cx.notify();
        } else {
            self.dispatch(a.intent(), cx);
        }
    }

    pub(super) fn desk_settings(&self, cx: &Context<Self>) -> Div {
        let Some(d) = self.vm.desk.as_ref().filter(|v| v.supported) else {
            return card().child(subtle(t("Sharing unavailable", "共享服务不可用")));
        };
        if d.loading {
            return card()
                .child(title(d.switch_label.clone()))
                .child(subtle(d.loading_text.clone()));
        }
        if let Some(a) = &self.desk.review
            && let Some(c) = &a.action.confirm
        {
            return a.confirmation(c, cx);
        }
        if let Some(draft) = &d.draft {
            return self.arrangement(draft, &d.notice, cx);
        }
        let mut body = col().gap_3();
        let mut top = card().gap_2().py_3().child(
            row()
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(title(d.switch_label.clone()).text_base())
                        .child(subtle(d.switch_caption.clone())),
                )
                .child(
                    toggle("desk-enabled", d.enabled, Op::SetEnabled(!d.enabled), cx)
                        .disabled(!d.switch_editable),
                ),
        );
        let mut status = row().flex_wrap().child(detail(&d.status, d.tone).flex_1());
        for (id, button) in [
            ("desk-fix", &d.status_fix),
            ("desk-reclaim", &d.take_back),
            ("desk-resume", &d.resume),
        ] {
            if let Some(a) = button {
                status = status.child(Offer::new(&d.key, "", a).button(id, cx));
            }
        }
        top = top.child(status);
        for text in [
            &d.switch_disabled_reason,
            &d.detail,
            &d.release_hint,
            &d.concealed_note,
        ]
        .into_iter()
        .filter(|v| !v.is_empty())
        {
            top = top.child(subtle(text.clone()));
        }
        if !d.notice.is_empty() {
            top = top.child(detail(&d.notice, d.notice_tone))
        }
        body = body.child(top);
        if let Some(layout) = &d.layout {
            body = body.child(self.layout_preview(layout, cx));
        }
        if !d.empty_text.is_empty() {
            body = body.child(
                card().child(
                    row()
                        .py_1()
                        .child(subtle(d.empty_text.clone()).flex_1())
                        .when_some(d.empty_action.as_ref(), |r, a| {
                            r.child(Offer::new(&d.key, "", a).button("desk-empty", cx))
                        }),
                ),
            );
        }
        if !d.members.is_empty() {
            body = body.child(title(d.members_tile.clone()).mt_1());
        }
        for (i, m) in d.members.iter().enumerate() {
            let mut heading = row()
                .child(title(m.name.clone()).truncate().min_w_0().flex_1())
                .child(subtle(m.presence_text.clone()))
                .child(subtle(m.path_label.clone()));
            if let Some(a) = &m.share_action {
                heading = heading.child(
                    Offer::new(&m.key, &m.device_id, a)
                        .button(("desk-share", i), cx)
                        .label(if m.share {
                            t("Stop sharing", "停止共享")
                        } else {
                            t("Share…", "共享…")
                        })
                        .tooltip(m.share_label.clone())
                        .disabled(!a.enabled || (!m.share && a.confirm.is_none())),
                );
            }
            let mut item = card().gap_2().py_3().child(heading);
            for line in [&m.inbound, &m.outbound].into_iter().flatten() {
                item = item.child(detail(&line.text, line.tone))
            }
            let mut buttons = row().justify_end().flex_wrap();
            for (j, a) in m.actions.iter().enumerate() {
                buttons = buttons.child(
                    Offer::new(&m.key, &m.device_id, a).button(format!("desk-member-{i}-{j}"), cx),
                );
            }
            if !m.actions.is_empty() {
                item = item.child(buttons)
            }
            body = body.child(item);
        }
        if !d.candidates.is_empty() {
            let mut group = card()
                .gap_2()
                .py_3()
                .child(title(t("Add a Mac", "添加 Mac")));
            for (i, m) in d.candidates.iter().enumerate() {
                group = group.child(
                    row()
                        .child(
                            col()
                                .min_w_0()
                                .flex_1()
                                .gap_1()
                                .child(div().truncate().child(m.name.clone()))
                                .child(subtle(m.detail.clone())),
                        )
                        .when_some(m.add.as_ref(), |r, a| {
                            r.child(
                                Offer::new(&m.key, &m.device_id, a)
                                    .button(("desk-add", i), cx)
                                    .disabled(!a.enabled || a.confirm.is_none()),
                            )
                        }),
                );
            }
            body = body.child(group);
        }
        body = body.child(options(d, cx));
        if !d.release_line.is_empty() {
            body = body.child(
                card()
                    .py_3()
                    .child(title(t("Release control", "释放控制权")))
                    .child(subtle(d.release_line.clone())),
            );
        }
        if !d.permissions.is_empty() {
            body = body.child(title(t("System permissions", "系统权限")).mt_1());
        }
        for (i, p) in d.permissions.iter().enumerate() {
            let mut item = card().gap_2().py_3().child(
                row()
                    .child(title(p.title.clone()).flex_1())
                    .child(detail(&p.state_text, p.tone)),
            );
            for text in [&p.needed_for, &p.instruction, &p.holder_path]
                .into_iter()
                .filter(|v| !v.is_empty())
            {
                item = item.child(subtle(text.clone()))
            }
            for (j, a) in p.fixes.iter().enumerate() {
                item = item.child(row().justify_end().child(
                    Offer::new(&p.key, "", a).button(format!("desk-permission-{i}-{j}"), cx),
                ));
            }
            body = body.child(item);
        }
        body
    }
}
