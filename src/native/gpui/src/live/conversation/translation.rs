//! Ask for older translated prose only after the measured row is on screen.
//! AppCore resolves message IDs and owns language selection, retry and persistence.
use super::*;
use app::translation_action::Action;
use content::Scope;
use std::collections::HashSet;

struct Correction {
    id: String,
    original: String,
    source: Entity<InputState>,
    target: Entity<InputState>,
}

#[derive(Default)]
pub(in crate::live) struct TranslationUi {
    announced: HashSet<String>,
    correction: Option<Correction>,
}

fn request(chat: &app::ChatView, message: &str, action: Action) -> Option<app::TranslationAction> {
    Some(app::TranslationAction {
        action: action as i32,
        message_id: message.into(),
        device: chat.device_id.clone(),
        session: chat.session.as_ref()?.id.clone(),
        ..Default::default()
    })
}

fn editable<'a>(chat: &'a app::ChatView, id: &str) -> Option<&'a str> {
    chat.timeline
        .iter()
        .filter(|b| b.can_edit_terms)
        .filter_map(|b| b.message.as_ref())
        .find(|m| m.id == id)
        .map(|m| m.text.as_str())
}

impl TranslationUi {
    pub(super) fn reconcile(&mut self, chat: &app::ChatView) {
        if let Some(c) = &self.correction
            && editable(chat, &c.id) != Some(&c.original)
        {
            self.correction = None;
        }
        if !self.announced.is_empty() {
            fn retain(
                rows: &[app::ChatBlock],
                seen: &mut HashSet<String>,
                pending: &mut HashSet<String>,
            ) {
                for row in rows {
                    if row.translation_pending
                        && let Some(m) = &row.message
                        && let Some(id) = seen.take(&m.id)
                    {
                        pending.insert(id);
                    }
                    retain(&row.children, seen, pending)
                }
            }
            let mut pending = HashSet::new();
            retain(&chat.timeline, &mut self.announced, &mut pending);
            self.announced = pending;
        }
    }
}

impl Desktop {
    pub(super) fn pending_prose(
        &self,
        index: usize,
        block: &app::ChatBlock,
        w: &mut Window,
        cx: &Context<Self>,
    ) {
        let Some(m) = block.message.as_ref().filter(|m| {
            block.translation_pending
                && !m.id.is_empty()
                && !self.translation.announced.contains(&m.id)
        }) else {
            return;
        };
        let Some(scope) = Scope::of(&self.vm) else {
            return;
        };
        let id = m.id.clone();
        let weak = cx.weak_entity();
        w.on_next_frame(move |_, cx| {
            let _ = weak.update(cx, |d, _| {
                if let Some(intent) = d.visible_prose(index, &scope, &id) {
                    d.post(app::Intent {
                        it: Some(It::TranslationAction(intent)),
                    });
                }
            });
        });
    }

    fn visible_prose(
        &mut self,
        index: usize,
        scope: &Scope,
        id: &str,
    ) -> Option<app::TranslationAction> {
        if !self.ready
            || self.fault.is_some()
            || self.vm.screen() != Screen::Chat
            || self.connection.as_ref().is_some_and(Connection::closed)
            || self.show_runs
            || !self.inspection.conversation()
            || Scope::of(&self.vm).as_ref() != Some(scope)
            || self.transcript.viewport_bounds().size.height <= px(0.)
            || self.transcript.item_is_above_viewport(index) != Some(false)
            || self.transcript.item_is_below_viewport(index) != Some(false)
        {
            return None;
        }
        let chat = self.vm.chat.as_ref()?;
        if chat.code_preview.is_some() || chat.terminal.as_ref().is_some_and(|t| t.attached) {
            return None;
        }
        fn pending(
            block: &app::ChatBlock,
            id: &str,
            disclosed: &std::collections::HashMap<String, bool>,
        ) -> bool {
            if !step_open(block, disclosed)
                || disclosure(block)
                    && (!disclosed
                        .get(&block.id)
                        .copied()
                        .unwrap_or(block.default_expanded)
                        || matches!(block.details.as_str(), "unloaded" | "failed"))
            {
                return false;
            }
            block.translation_pending && block.message.as_ref().is_some_and(|m| m.id == id)
                || block.children.iter().any(|c| pending(c, id, disclosed))
        }
        if !pending(chat.timeline.get(index)?, id, &self.disclosures)
            || !self.translation.announced.insert(id.to_owned())
        {
            return None;
        }
        request(chat, id, Action::Visible)
    }

    pub(super) fn translated_actions(
        &self,
        block: &app::ChatBlock,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let chat = self.vm.chat.as_ref()?;
        let message = block.message.as_ref()?;
        let mut controls = row().flex_wrap();
        if !block.can_adjust && !block.can_edit_terms && !block.can_speak {
            return None;
        }
        if block.can_adjust {
            controls = controls.child(
                action(
                    format!("retry-translation-{}", block.id),
                    t("Translate again", "重新翻译"),
                    It::TranslationAction(request(chat, &message.id, Action::Retry)?),
                    cx,
                )
                .ghost(),
            );
        }
        if block.can_edit_terms {
            let id = message.id.clone();
            let scope = Scope::of(&self.vm)?;
            controls = controls.child(
                Button::new(format!("edit-term-{}", block.id))
                    .small()
                    .ghost()
                    .label(t("Adjust term", "调整术语"))
                    .on_click(cx.listener(move |d, _, w, cx| {
                        if Scope::of(&d.vm).as_ref() != Some(&scope) {
                            return;
                        }
                        let Some(text) = d.vm.chat.as_ref().and_then(|c| editable(c, &id)) else {
                            return;
                        };
                        d.translation.correction = Some(Correction {
                            id: id.clone(),
                            original: text.into(),
                            source: network::input(
                                "",
                                t("Original term", "原文术语"),
                                false,
                                w,
                                cx,
                            ),
                            target: network::input(
                                "",
                                t("Preferred translation", "首选译法"),
                                false,
                                w,
                                cx,
                            ),
                        });
                        cx.notify()
                    })),
            );
        }
        if let Some(speak) = self.speak_action(block, cx) {
            controls = controls.child(speak)
        }
        Some(controls)
    }

    pub(super) fn translation_panel(
        &self,
        chat: &app::ChatView,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let mut panel = col().gap_2().flex_none();
        let error = chat
            .auto_translation
            .as_ref()
            .filter(|a| !a.error.is_empty());
        if let Some(a) = error {
            let mut warning = row().child(subtle(a.error.clone()).flex_1());
            if !a.on_device {
                warning = warning.child(
                    action(
                        "translation-reconnect",
                        t("Reconnect", "重新连接"),
                        It::TranslationAction(request(chat, "", Action::Reconnect)?),
                        cx,
                    )
                    .disabled(a.busy),
                );
            }
            panel = panel.child(warning);
        }
        if let Some(c) = &self.translation.correction {
            let field =
                |v: &Entity<InputState>| div().flex_1().min_w_0().child(Input::new(v).small());
            let ready = [&c.source, &c.target]
                .iter()
                .all(|f| !f.read(cx).value().trim().is_empty() && !f.read(cx).is_composing());
            let expected = c.source.entity_id();
            panel=panel.child(subtle(t("Local changes update the glossary. On another host the correction stays in this conversation.",
                "本机会更新术语表。其他设备上的会话仅在当前会话内使用此修正。")))
                .child(row().child(field(&c.source)).child(field(&c.target))
                .child(Button::new("cancel-adjust").small().label(t("Cancel","取消")).on_click(cx.listener(|d,_,_,cx|{
                    d.translation.correction=None;cx.notify()
                })))
                .child(Button::new("apply-term").small().primary().disabled(!ready).label(t("Apply","应用"))
                    .on_click(cx.listener(move|d,_,_,cx|{
                        let Some(c)=&d.translation.correction else{return};
                        let Some(chat)=d.vm.chat.as_ref() else{return};
                        if expected!=c.source.entity_id() || editable(chat,&c.id)!=Some(c.original.as_str())
                            || c.source.read(cx).is_composing() || c.target.read(cx).is_composing(){return}
                        let Some(mut req)=request(chat,&c.id,Action::AddTerm) else{return};
                        req.source=c.source.read(cx).value().trim().into();
                        req.chinese=c.target.read(cx).value().trim().into();
                        if req.source.is_empty()||req.chinese.is_empty(){return}
                        d.translation.correction=None;
                        d.dispatch(It::TranslationAction(req),cx);
                    }))));
        } else if error.is_none() {
            return None;
        }
        Some(panel)
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, Desktop, It, Scope, Screen, app};
    use gpui_kit::{AppContext, TestAppContext, base, px, size, test::TestWindowExt};
    use muster_proto::v1;

    fn timeline(count: usize) -> app::ViewModel {
        app::ViewModel {
            screen: Screen::Chat as i32,
            workspace: Screen::Agents as i32,
            agents: Some(Default::default()),
            chat: Some(app::ChatView {
                device_id: "host".into(),
                session: Some(v1::AgentSession {
                    id: "original".into(),
                    ..Default::default()
                }),
                timeline: (0..count)
                    .map(|i| app::ChatBlock {
                        id: format!("row-{i}"),
                        message: Some(v1::AgentMessage {
                            id: format!("msg-{i}"),
                            text: "Open the branch".into(),
                            role: "assistant".into(),
                            ..Default::default()
                        }),
                        translation_pending: count > 1,
                        can_adjust: count == 1,
                        can_edit_terms: count == 1,
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[gpui_kit::test]
    fn step_group_disclosure_guards_all_members_and_translation_visibility(
        cx: &mut TestAppContext,
    ) {
        use app::work_display::Presentation;
        cx.update(crate::init);
        let mut view = None;
        let window = cx.open_window(size(px(1150.), px(850.)), |w, cx| {
            let d = cx.new(|cx| Desktop::empty(w, cx));
            view = Some(d.clone());
            base::Root::new(d, w, cx)
        });
        let root = view.unwrap();
        cx.update_window(window.into(), |_, w, cx| {
            let mut vm = timeline(3);
            let scope = Scope::of(&vm).unwrap();
            let timeline = &mut vm.chat.as_mut().unwrap().timeline;
            let mut reply = timeline.pop().unwrap();
            reply.kind = "message".into();
            reply.set_presentation(Presentation::Collapsed);
            for (i, step) in timeline.iter_mut().enumerate() {
                step.kind = "reasoning".into();
                step.set_presentation(Presentation::Direct);
                step.step_group = Some(app::chat_block::StepGroup {
                    id: "shared".into(),
                    title: if i == 0 {
                        "Checks".into()
                    } else {
                        String::new()
                    },
                    expanded: false,
                });
            }
            let children = std::mem::take(timeline);
            timeline.push(app::ChatBlock {
                id: "work".into(),
                kind: "working".into(),
                default_expanded: true,
                children,
                ..Default::default()
            });
            timeline.push(reply);
            root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
            w.render_frame(cx);
            let visible = |index, id: &str, cx: &mut gpui_kit::App| {
                root.update(cx, |d, _| {
                    d.translation.announced.clear();
                    d.visible_prose(index, &scope, id).is_some()
                })
            };
            assert!(!visible(0, "msg-0", cx));
            assert!(!visible(0, "msg-1", cx));
            assert!(!visible(1, "msg-2", cx));
            w.click("expand-shared", cx);
            w.render_frame(cx);
            assert!(w.try_find("expand-row-0").is_none());
            assert!(visible(0, "msg-0", cx) && visible(0, "msg-1", cx));
            w.click("expand-row-2", cx);
            w.render_frame(cx);
            assert!(visible(1, "msg-2", cx));
            vm.chat.as_mut().unwrap().timeline[0].children[0]
                .step_group
                .as_mut()
                .unwrap()
                .title = "New name".into();
            root.update(cx, |d, cx| d.apply(vm, w, cx));
            w.render_frame(cx);
            assert!(visible(0, "msg-1", cx));
            w.click("expand-work", cx);
            w.render_frame(cx);
            assert!(!visible(0, "msg-1", cx));
            assert!(visible(1, "msg-2", cx));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn backfill_requires_a_visible_pending_message_in_the_same_conversation(
        cx: &mut TestAppContext,
    ) {
        cx.update(crate::init);
        let mut view = None;
        let window = cx.open_window(size(px(1100.), px(760.)), |w, cx| {
            let d = cx.new(|cx| Desktop::empty(w, cx));
            view = Some(d.clone());
            base::Root::new(d, w, cx)
        });
        let root = view.unwrap();
        cx.update_window(window.into(), |_, w, cx| {
            let mut vm = timeline(100);
            let scope = Scope::of(&vm).unwrap();
            root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
            w.render_frame(cx);
            root.update(cx, |d, _| {
                d.translation.announced.clear();
                assert!(d.visible_prose(0, &scope, "msg-0").is_none());
                assert!(d.visible_prose(99, &scope, "msg-0").is_none());
                let req = d.visible_prose(99, &scope, "msg-99").unwrap();
                assert_eq!(req.action(), Action::Visible);
                assert_eq!(req.message_id, "msg-99");
                assert_eq!(req.session, "original");
                assert!(d.visible_prose(99, &scope, "msg-99").is_none());
            });
            w.click("tab-trace", cx);
            root.update(cx, |d, _| {
                d.translation.announced.clear();
                assert!(d.visible_prose(99, &scope, "msg-99").is_none());
            });
            w.click("tab-chat", cx);
            vm.chat.as_mut().unwrap().device_id = "other".into();
            root.update(cx, |d, cx| d.apply(vm, w, cx));
            w.render_frame(cx);
            root.update(cx, |d, _| {
                assert!(d.visible_prose(99, &scope, "msg-99").is_none())
            });
        })
        .unwrap()
    }

    #[gpui_kit::test]
    fn term_is_bound_to_the_original_text_and_session(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let mut view = None;
        let window = cx.open_window(size(px(1100.), px(760.)), |w, cx| {
            let d = cx.new(|cx| Desktop::empty(w, cx));
            view = Some(d.clone());
            base::Root::new(d, w, cx)
        });
        let root = view.unwrap();
        cx.update_window(window.into(), |_, w, cx| {
            let mut vm = timeline(1);
            root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
            w.render_frame(cx);
            w.click("retry-translation-row-0",cx);
            assert!(matches!(&root.read(cx).sent[0].it, Some(It::TranslationAction(a)) if a.action()==Action::Retry));
            w.click("edit-term-row-0",cx);
            let c = root.read(cx).translation.correction.as_ref().unwrap();
            let (source, target) = (c.source.entity_id(), c.target.entity_id());
            w.click(("input",source),cx);
            w.input(" branch ",cx);
            w.click("apply-term",cx);
            assert_eq!(root.read(cx).sent.len(),1);
            w.click(("input",target),cx);
            w.input("分支",cx);
            w.click("apply-term",cx);
            let Some(It::TranslationAction(a))=&root.read(cx).sent[1].it else {panic!()};
            assert_eq!(a.action(),Action::AddTerm);
            assert_eq!((&*a.source,&*a.chinese),("branch","分支"));
            assert_eq!((&*a.device,&*a.session,&*a.message_id),("host","original","msg-0"));
            w.click("edit-term-row-0",cx);
            vm.chat.as_mut().unwrap().timeline[0].message.as_mut().unwrap().text = "Changed".into();
            root.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
            assert!(root.read(cx).translation.correction.is_none());
            w.render_frame(cx);
            w.click("edit-term-row-0",cx);
            vm.chat.as_mut().unwrap().session.as_mut().unwrap().id = "new".into();
            root.update(cx, |d, cx| d.apply(vm, w, cx));
            assert!(root.read(cx).translation.correction.is_none());
            assert_eq!(root.read(cx).sent.len(),2);
        }).unwrap()
    }
}
