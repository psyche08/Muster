//! Display controls render AppCore's current offers. A retiring slider cannot
//! address a new device, even if it takes the same position in the list.
use super::*;
use app::{MonitorRow, MonitorsView, PanelAction, monitors_intent::Op};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use settings::card;
use std::{collections::HashMap, time::Instant};

#[derive(Default)]
pub(super) struct Displays {
    levels: HashMap<String, Level>,
    pub(super) review: Option<Offer>,
}

#[derive(Clone, PartialEq)]
pub(super) struct Offer {
    key: String,
    uuid: String,
    action: PanelAction,
}

fn page(vm: &app::ViewModel) -> Option<&MonitorsView> {
    if vm.screen() != Screen::Settings
        || vm.settings_section.as_ref()?.section() != Section::Displays
    {
        return None;
    }
    vm.monitors.as_ref().filter(|m| m.supported && !m.loading)
}

fn rows(view: &MonitorsView) -> impl Iterator<Item = &MonitorRow> {
    view.groups
        .iter()
        .filter(|g| g.this_mac && g.expanded)
        .flat_map(|g| &g.rows)
}

impl Offer {
    fn current(&self, view: &MonitorsView) -> bool {
        let listed = |key: &str, uuid: &str, actions: &[PanelAction]| {
            key == self.key
                && uuid == self.uuid
                && self.action.enabled
                && actions.contains(&self.action)
        };
        rows(view).any(|r| listed(&r.key, &r.uuid, &r.actions))
            || view
                .disconnected
                .iter()
                .any(|r| listed(&r.key, &r.uuid, &r.actions))
    }
    fn intent(&self) -> It {
        It::MenuAction(app::MenuAction {
            row_key: self.key.clone(),
            action_id: self.action.id.clone(),
            ..Default::default()
        })
    }
}

struct Level {
    slider: Entity<SliderState>,
    dragging: bool,
    last_preview: Option<Instant>,
    flush: Option<Task<()>>,
}

fn shown(r: &MonitorRow) -> u32 {
    if r.has_target {
        r.target_percent
    } else {
        r.applied_percent
    }
}
fn adjustable(r: &MonitorRow) -> bool {
    r.has_level && r.block == app::DisplayBlock::None as i32
}
fn same_control(r: &MonitorRow, old: &MonitorRow) -> bool {
    r.key == old.key
        && r.uuid == old.uuid
        && r.method == old.method
        && r.apply == old.apply
        && r.block == old.block
        && r.has_level == old.has_level
        && r.preview_interval_ms == old.preview_interval_ms
}

fn monitor(op: Op) -> It {
    It::Monitors(app::MonitorsIntent { op: Some(op) })
}

impl Displays {
    pub(super) fn control(&self, r: &MonitorRow, cx: &App) -> Option<Div> {
        let level = self.levels.get(&r.key)?;
        let percent = if level.dragging {
            level.slider.read(cx).value().start().round() as u32
        } else {
            shown(r)
        };
        Some(
            row()
                .child(
                    div().flex_1().child(
                        Slider::new(&level.slider)
                            .accessibility_label(r.a11y_label.clone())
                            .disabled(!adjustable(r)),
                    ),
                )
                .when(adjustable(r), |d| {
                    d.child(title(format!("{percent}%")).text_right().w(px(55.)))
                }),
        )
    }
}

fn controls(vm: &app::ViewModel) -> Option<&MonitorsView> {
    if vm
        .menu_bar
        .as_ref()
        .is_some_and(|m| m.supported && m.panel_open)
    {
        vm.monitors.as_ref().filter(|m| m.supported && !m.loading)
    } else {
        page(vm)
    }
}

impl Desktop {
    pub(super) fn sync_displays(
        &mut self,
        vm: &app::ViewModel,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = controls(vm) else {
            self.displays = Default::default();
            return;
        };
        if vm.settings_section != self.vm.settings_section
            || vm.self_.as_ref().map(|m| &m.device_id)
                != self.vm.self_.as_ref().map(|m| &m.device_id)
        {
            self.displays = Default::default();
        }
        if self
            .displays
            .review
            .as_ref()
            .is_some_and(|a| !a.current(view))
        {
            self.displays.review = None;
        }
        let mut previous = std::mem::take(&mut self.displays.levels);
        for r in rows(view).filter(|r| r.has_level) {
            let value = shown(r) as f32;
            let level = if let Some(level) = previous.remove(&r.key).filter(|_| {
                controls(&self.vm).is_some_and(|old| rows(old).any(|a| same_control(r, a)))
            }) {
                if !level.dragging && level.slider.read(cx).value().start() != value {
                    level.slider.update(cx, |s, cx| s.set_value(value, w, cx));
                }
                level
            } else {
                let key = r.key.clone();
                let slider = cx.new(|_| {
                    SliderState::new()
                        .min(0.)
                        .max(100.)
                        .step(1.)
                        .default_value(value)
                });
                cx.subscribe(&slider, move |d, entity, e: &SliderEvent, cx| {
                    d.change_level(&key, entity.entity_id(), e, cx);
                })
                .detach();
                Level {
                    slider,
                    dragging: false,
                    last_preview: None,
                    flush: None,
                }
            };
            self.displays.levels.insert(r.key.clone(), level);
        }
    }

    fn change_level(
        &mut self,
        key: &str,
        id: EntityId,
        event: &SliderEvent,
        cx: &mut Context<Self>,
    ) {
        if self.displays.review.is_some() {
            return;
        }
        let Some(r) =
            controls(&self.vm).and_then(|m| rows(m).find(|r| r.key == key && adjustable(r)))
        else {
            return;
        };
        let Some(level) = self
            .displays
            .levels
            .get_mut(key)
            .filter(|l| l.slider.entity_id() == id)
        else {
            return;
        };
        let (value, commit) = match event {
            SliderEvent::Change(value) => (value, false),
            SliderEvent::Release(value) => (value, true),
        };
        level.dragging = !commit;
        cx.notify();
        if commit {
            level.flush = None;
        } else {
            if r.apply != app::ApplyMode::Continuous as i32 {
                return;
            }
            let interval = Duration::from_millis(r.preview_interval_ms.into());
            if let Some(last) = level.last_preview
                && last.elapsed() < interval
            {
                // Keep one timer per slider. Read its newest value on the tick.
                if level.flush.is_none() {
                    let key = key.to_owned();
                    let wait = interval.saturating_sub(last.elapsed());
                    level.flush = Some(cx.spawn(async move |weak, cx| {
                        cx.background_executor().timer(wait).await;
                        let _ = weak.update(cx, |d, cx| {
                            let Some(l) = d
                                .displays
                                .levels
                                .get_mut(&key)
                                .filter(|l| l.dragging && l.slider.entity_id() == id)
                            else {
                                return;
                            };
                            l.flush = None;
                            let latest = l.slider.read(cx).value();
                            d.change_level(&key, id, &SliderEvent::Change(latest), cx)
                        });
                    }));
                }
                return;
            }
            level.flush = None;
            level.last_preview = Some(Instant::now());
        }
        self.dispatch(
            monitor(Op::SetLevel(app::SetLevel {
                key: key.into(),
                percent: value.start().round() as u32,
                commit,
            })),
            cx,
        );
    }

    fn display_actions(
        &self,
        key: &str,
        uuid: &str,
        actions: &[PanelAction],
        cx: &Context<Self>,
    ) -> Div {
        let mut buttons = row().flex_wrap().justify_end();
        for (i, a) in actions.iter().enumerate() {
            let offer = Offer {
                key: key.into(),
                uuid: uuid.into(),
                action: a.clone(),
            };
            buttons = buttons.child(
                Button::new(format!("panel-{key}-{i}"))
                    .small()
                    .label(a.label.clone())
                    .disabled(!a.enabled)
                    .when(a.role() == app::ActionRole::Primary, |b| b.primary())
                    .when(a.role() == app::ActionRole::Destructive, |b| b.danger())
                    .when(!a.disabled_reason.is_empty(), |b| {
                        b.tooltip(a.disabled_reason.clone())
                    })
                    .on_click(cx.listener(move |d, _, w, cx| {
                        if !page(&d.vm).is_some_and(|m| offer.current(m)) {
                            return;
                        }
                        if offer.action.confirm.is_some() {
                            d.review_focus.focus(w, cx);
                            d.displays.review = Some(offer.clone());
                            cx.notify();
                        } else {
                            d.dispatch(offer.intent(), cx)
                        }
                    })),
            );
        }
        buttons
    }

    pub(super) fn display_settings(&self, cx: &Context<Self>) -> Div {
        let mut body = col().gap_3();
        let Some(view) = self.vm.monitors.as_ref().filter(|m| m.supported) else {
            return body.child(subtle(t("Displays unavailable", "显示器服务不可用")));
        };
        if view.loading {
            return body.child(subtle(view.loading_text.clone()));
        }
        if let Some(offer) = &self.displays.review
            && let Some(confirm) = &offer.action.confirm
        {
            let expected = offer.clone();
            return card()
                .py_4()
                .gap_3()
                .child(title(confirm.title.clone()))
                .child(div().child(confirm.message.clone()))
                .child(
                    row()
                        .justify_end()
                        .child(
                            Button::new("display-cancel")
                                .label(confirm.cancel_label.clone())
                                .on_click(cx.listener(|d, _, _, cx| {
                                    d.displays.review = None;
                                    cx.notify()
                                })),
                        )
                        .child(
                            Button::new("display-confirm")
                                .label(confirm.confirm_label.clone())
                                .danger()
                                .on_click(cx.listener(move |d, _, _, cx| {
                                    if d.displays.review.as_ref() == Some(&expected)
                                        && page(&d.vm).is_some_and(|m| expected.current(m))
                                    {
                                        d.dispatch(expected.intent(), cx);
                                    }
                                })),
                        ),
                );
        }
        for text in [&view.notice, &view.empty_text]
            .into_iter()
            .filter(|s| !s.is_empty())
        {
            body = body.child(subtle(text.clone()))
        }
        for group in view.groups.iter().filter(|g| g.this_mac && g.expanded) {
            body = body.child(
                row()
                    .child(title(group.title.clone()))
                    .child(subtle(group.summary.clone())),
            );
            for r in &group.rows {
                let mut item = card().py_3().gap_2().child(title(r.title.clone()));
                if !r.detail.is_empty() {
                    item = item.child(subtle(r.detail.clone()))
                }
                if let Some(slider) = self.displays.control(r, cx) {
                    item = item.child(slider);
                }
                if !r.method_text.is_empty() {
                    item = item.child(
                        row()
                            .child(subtle(t("Control", "控制方式")).flex_1())
                            .child(subtle(r.method_text.clone())),
                    );
                }
                if !r.state_text.is_empty() {
                    item = item.child(subtle(r.state_text.clone()))
                }
                if r.ddc_available {
                    let key = r.key.clone();
                    let uuid = r.uuid.clone();
                    let enabled = r.ddc_enabled;
                    item = item.child(
                        row()
                            .child(
                                subtle(t("Use DDC/CI for this display", "对此显示器使用 DDC/CI"))
                                    .flex_1(),
                            )
                            .child(
                                Button::new(format!("ddc-{key}"))
                                    .small()
                                    .label(if enabled {
                                        t("Turn off", "关闭")
                                    } else {
                                        t("Turn on", "开启")
                                    })
                                    .on_click(cx.listener(move |d, _, _, cx| {
                                        if page(&d.vm).is_some_and(|v| {
                                            rows(v).any(|r| {
                                                r.key == key
                                                    && r.uuid == uuid
                                                    && r.ddc_available
                                                    && r.ddc_enabled == enabled
                                            })
                                        }) {
                                            d.dispatch(
                                                monitor(Op::SetDdc(app::SetDdc {
                                                    key: key.clone(),
                                                    enabled: !enabled,
                                                })),
                                                cx,
                                            );
                                        }
                                    })),
                            ),
                    );
                }
                if !r.actions.is_empty() {
                    item = item.child(self.display_actions(&r.key, &r.uuid, &r.actions, cx))
                }
                body = body.child(item);
            }
        }
        for r in &view.disconnected {
            body = body.child(
                card().child(
                    row()
                        .child(title(r.title.clone()).flex_1())
                        .child(self.display_actions(&r.key, &r.uuid, &r.actions, cx)),
                ),
            );
        }
        if !view.ask_before_dim_label.is_empty() {
            body = body.child(
                card().child(
                    row()
                        .py_2()
                        .child(title(view.ask_before_dim_label.clone()).flex_1())
                        .child(action(
                            "ask-dim",
                            if view.ask_before_dim {
                                t("Turn off", "关闭")
                            } else {
                                t("Turn on", "开启")
                            },
                            monitor(Op::SetAskBeforeDim(!view.ask_before_dim)),
                            cx,
                        )),
                ),
            );
        }
        body
    }
}

#[cfg(test)]
mod tests {
    use super::{Desktop, It, Op, Screen, Section, SliderEvent, app};
    use gpui_kit::{AppContext, TestAppContext, base, px, size, test::TestWindowExt};

    fn settings() -> app::ViewModel {
        app::ViewModel {
            screen: Screen::Settings as i32,
            settings_section: Some(app::SettingsTarget {
                section: Section::Displays as i32,
                id: 1,
            }),
            monitors: Some(app::MonitorsView {
                supported: true,
                ask_before_dim_label: "Ask before dimming".into(),
                groups: vec![app::MonitorGroup {
                    this_mac: true,
                    expanded: true,
                    rows: vec![app::MonitorRow {
                        title: "Studio".into(),
                        uuid: "panel".into(),
                        key: "offered".into(),
                        has_level: true,
                        applied_percent: 45,
                        apply: app::ApplyMode::OnRelease as i32,
                        ddc_available: true,
                        actions: vec![app::PanelAction {
                            id: "opaque".into(),
                            enabled: true,
                            label: "Disconnect".into(),
                            confirm: Some(app::Confirm {
                                title: "Disconnect?".into(),
                                confirm_label: "Yes".into(),
                                cancel_label: "No".into(),
                                ..Default::default()
                            }),
                            ..Default::default()
                        }],
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[gpui_kit::test]
    fn control_obeys_the_projected_drag_mode_and_retires_blocked_sliders(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let mut view = None;
        let window = cx.open_window(size(px(1080.), px(840.)), |w, cx| {
            let d = cx.new(|cx| Desktop::empty(w, cx));
            view = Some(d.clone());
            base::Root::new(d, w, cx)
        });
        let root = view.unwrap();
        cx.update_window(window.into(),|_,w,cx|{
            let mut vm=settings();
            root.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
            w.render_frame(cx);
            let old=root.read(cx).displays.levels["offered"].slider.clone();
            root.update(cx,|d,cx|{
                let id=old.entity_id();
                d.change_level("offered",id,&SliderEvent::Change(68f32.into()),cx);
                assert!(d.sent.is_empty());
                d.change_level("offered",id,&SliderEvent::Release(72f32.into()),cx);
                assert!(matches!(&d.sent[0].it,Some(It::Monitors(m)) if matches!(&m.op,Some(Op::SetLevel(s)) if s.key=="offered" && s.commit && s.percent==72)));
                let row=&mut vm.monitors.as_mut().unwrap().groups[0].rows[0];
                row.apply=app::ApplyMode::Continuous as i32;
                row.preview_interval_ms=10_000;
                d.apply(vm.clone(),w,cx);
                d.change_level("offered",id,&SliderEvent::Release(42f32.into()),cx);
                assert_eq!(d.sent.len(),1);
                let id=d.displays.levels["offered"].slider.entity_id();
                for value in [51f32,55.,70.]{
                    d.change_level("offered",id,&SliderEvent::Change(value.into()),cx);
                }
                assert_eq!(d.sent.len(),2);
                assert!(matches!(&d.sent[1].it,Some(It::Monitors(m)) if matches!(&m.op,Some(Op::SetLevel(s)) if !s.commit && s.percent==51)));
                assert!(d.displays.levels["offered"].flush.is_some());
                d.change_level("offered",id,&SliderEvent::Release(74f32.into()),cx);
                assert!(d.displays.levels["offered"].flush.is_none());
                assert_eq!(d.sent.len(),3);
                vm.monitors.as_mut().unwrap().groups[0].rows[0].block=app::DisplayBlock::Locked as i32;
                d.apply(vm,w,cx);
                let blocked=d.displays.levels["offered"].slider.entity_id();
                for slider in [blocked,id] {
                    d.change_level("offered",slider,&SliderEvent::Release(98f32.into()),cx);
                }
                assert_eq!(d.sent.len(),3);
            });
        }).unwrap()
    }

    #[gpui_kit::test]
    fn display_actions_expire_on_hotplug_and_require_the_current_confirmation(
        cx: &mut TestAppContext,
    ) {
        cx.update(crate::init);
        let mut view = None;
        let window = cx.open_window(size(px(1080.), px(840.)), |w, cx| {
            let d = cx.new(|cx| Desktop::empty(w, cx));
            view = Some(d.clone());
            base::Root::new(d, w, cx)
        });
        let root = view.unwrap();
        cx.update_window(window.into(),|_,w,cx|{
            let mut vm=settings();
            root.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
            w.render_frame(cx);
            for key in ["enter","escape"]{
                w.click("panel-offered-0",cx);
                assert!(root.read(cx).displays.review.is_some());
                w.press(key,cx);
                assert!(root.read(cx).displays.review.is_none());
                assert!(root.read(cx).sent.is_empty());
            }
            w.click("panel-offered-0",cx);
            vm.monitors.as_mut().unwrap().groups[0].rows[0].uuid="replacement".into();
            root.update(cx,|d,cx|d.apply(vm.clone(),w,cx));
            w.render_frame(cx);
            assert!(w.try_find("display-confirm").is_none());
            w.click("panel-offered-0",cx);
            w.click("display-confirm",cx);
            assert!(matches!(&root.read(cx).sent[0].it,Some(It::MenuAction(a)) if a.row_key=="offered" && a.action_id=="opaque"));
            w.click("ddc-offered",cx);
            w.click("ask-dim",cx);
            let d=root.read(cx);
            assert!(matches!(&d.sent[1].it, Some(It::Monitors(m)) if matches!(&m.op, Some(Op::SetDdc(s)) if s.enabled && s.key=="offered")));
            assert!(matches!(&d.sent[2].it, Some(It::Monitors(m)) if m.op==Some(Op::SetAskBeforeDim(true))));
            vm.monitors=None;
            root.update(cx,|d,cx|d.apply(vm,w,cx));
            w.render_frame(cx);
            assert!(w.try_find("settings-Displays").is_none());
            assert!(root.read(cx).displays.levels.is_empty());
        }).unwrap()
    }
}
