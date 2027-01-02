//! A menu follows the issued key, never the recycled list position.
use super::*;
use muster_proto::v1::agent_organize_request::Action;

#[derive(Clone, Eq, PartialEq)]
pub(super) struct Target {
    key: String,
    session: String,
    device: String,
    label: String,
    host: String,
    parent: String,
    pin: Option<bool>,
    archive: bool,
    end: bool,
    from_chat: bool,
}

impl Target {
    pub(super) fn row(row: &app::AgentCatalogRow) -> Option<Self> {
        let session = row.session.as_ref()?;
        let named = !row.key.is_empty();
        let value = Self {
            key: row.key.clone(),
            session: session.id.clone(),
            label: session.title.clone(),
            device: session.device_id.clone(),
            host: session.device_name.clone(),
            parent: session.parent_session_id.clone(),
            pin: (named && row.can_organize && !row.organizing).then_some(!session.pinned),
            archive: named && row.can_archive && !row.organizing,
            end: named && row.can_end_process,
            from_chat: false,
        };
        (value.pin.is_some() || value.archive || value.end || !value.parent.is_empty())
            .then_some(value)
    }

    fn chat(chat: &app::ChatView) -> Option<Self> {
        let session = chat.session.as_ref()?;
        (!chat.end_process_key.is_empty() || !session.parent_session_id.is_empty()).then(|| Self {
            key: chat.end_process_key.clone(),
            session: session.id.clone(),
            label: session.title.clone(),
            device: chat.device_id.clone(),
            host: session.device_name.clone(),
            parent: session.parent_session_id.clone(),
            pin: None,
            archive: false,
            end: !chat.end_process_key.is_empty(),
            from_chat: true,
        })
    }

    fn offered(&self, vm: &app::ViewModel) -> bool {
        if self.from_chat {
            vm.screen() == Screen::Chat
                && vm.chat.as_ref().and_then(Self::chat).as_ref() == Some(self)
        } else {
            matches!(vm.screen(), Screen::Agents | Screen::Chat)
                && vm.workspace() != Screen::DesktopChats
                && vm
                    .agents
                    .iter()
                    .flat_map(|a| &a.sections)
                    .filter(|s| s.expanded)
                    .flat_map(|s| &s.rows)
                    .any(|r| r.key == self.key && Self::row(r).as_ref() == Some(self))
        }
    }
    fn organize(&self, action: Action) -> It {
        It::AgentOrganize(app::AgentOrganize {
            row_key: self.key.clone(),
            action: action as i32,
            ..Default::default()
        })
    }
    pub(super) fn button(&self, id: impl Into<ElementId>, cx: &Context<Desktop>) -> Button {
        let target = self.clone();
        Button::new(id)
            .ghost()
            .small()
            .label("⋯")
            .tooltip(t("Session actions", "会话操作"))
            .on_click(cx.listener(move |d, _, w, cx| {
                if target.offered(&d.vm) {
                    d.review_focus.focus(w, cx);
                    d.session_menu = Some(Menu {
                        target: target.clone(),
                        confirm: None,
                    });
                    cx.notify()
                }
            }))
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Change {
    Archive,
    End,
}
#[derive(Clone, Eq, PartialEq)]
pub(in crate::live) struct Menu {
    target: Target,
    confirm: Option<Change>,
}

impl Menu {
    pub(in crate::live) fn persists(&self, old: &app::ViewModel, next: &app::ViewModel) -> bool {
        type Pair<'a> = Option<(&'a str, &'a str)>;
        fn scope(vm: &app::ViewModel) -> (Screen, Screen, Pair<'_>, Pair<'_>) {
            (
                vm.screen(),
                vm.workspace(),
                vm.chat
                    .as_ref()
                    .and_then(|c| Some((c.device_id.as_str(), c.session.as_ref()?.id.as_str()))),
                vm.agents
                    .as_ref()
                    .map(|a| (a.device_id.as_str(), a.query.as_str())),
            )
        }
        scope(old) == scope(next) && self.target.offered(next)
    }

    fn choose(
        &self,
        id: &'static str,
        label: &'static str,
        change: Change,
        cx: &Context<Desktop>,
    ) -> Button {
        let expected = self.clone();
        Button::new(id)
            .small()
            .label(label)
            .on_click(cx.listener(move |d, _, _, cx| {
                if d.session_menu.as_ref() != Some(&expected) || !expected.target.offered(&d.vm) {
                    return;
                }
                if expected.confirm == Some(change) {
                    let it = match change {
                        Change::Archive => expected.target.organize(Action::Archive),
                        Change::End => It::AgentEndProcess(app::AgentEndProcess {
                            row_key: expected.target.key.clone(),
                        }),
                    };
                    d.dispatch(it, cx);
                } else if let Some(menu) = d.session_menu.as_mut() {
                    menu.confirm = Some(change);
                    cx.notify();
                }
            }))
    }

    pub(in crate::live) fn panel(&self, cx: &Context<Desktop>) -> Div {
        let target = &self.target;
        let mut actions = row().flex_wrap().child(
            Button::new("close-session-menu")
                .small()
                .label(t("Cancel", "取消"))
                .on_click(cx.listener(|d, _, _, cx| {
                    d.session_menu = None;
                    cx.notify()
                })),
        );
        let hint = match self.confirm {
            Some(Change::End) => {
                actions = actions.child(
                    self.choose(
                        "confirm-process",
                        t("End process", "结束进程"),
                        Change::End,
                        cx,
                    )
                    .danger(),
                );
                t(
                    "Keep the conversation and stop its process, loops and scheduled tasks. Sending another message starts the process again.",
                    "保留会话，停止进程以及其中的循环和定时任务。下次发消息时会重新启动进程。",
                )
            }
            Some(Change::Archive) => {
                actions = actions.child(
                    self.choose(
                        "confirm-archive",
                        t("Archive session", "归档会话"),
                        Change::Archive,
                        cx,
                    )
                    .danger(),
                );
                t(
                    "Remove this session from the active list. Archiving an idle CLI session also stops its process, loops and scheduled tasks.",
                    "会话将从活动列表移除。归档空闲的 CLI 会话也会停止其进程、循环和定时任务。",
                )
            }
            None => {
                if let Some(pin) = target.pin {
                    let expected = self.clone();
                    actions = actions.child(
                        Button::new("pin-session")
                            .small()
                            .label(if pin {
                                t("Pin", "置顶")
                            } else {
                                t("Unpin", "取消置顶")
                            })
                            .on_click(cx.listener(move |d, _, _, cx| {
                                if d.session_menu.as_ref() == Some(&expected)
                                    && expected.target.offered(&d.vm)
                                {
                                    d.dispatch(
                                        expected.target.organize(if pin {
                                            Action::Pin
                                        } else {
                                            Action::Unpin
                                        }),
                                        cx,
                                    )
                                }
                            })),
                    );
                }
                if !target.parent.is_empty() {
                    actions = actions.child(action(
                        "parent-session",
                        t("Open parent", "打开父会话"),
                        It::OpenAgent(app::OpenAgent {
                            session: target.parent.clone(),
                            device_id: target.device.clone(),
                        }),
                        cx,
                    ));
                }
                if target.archive {
                    actions = actions.child(self.choose(
                        "archive-session",
                        t("Archive…", "归档…"),
                        Change::Archive,
                        cx,
                    ));
                }
                if target.end {
                    actions = actions.child(self.choose(
                        "end-process",
                        t("End process…", "结束进程…"),
                        Change::End,
                        cx,
                    ));
                }
                ""
            }
        };
        let destination = if target.host.is_empty() {
            &target.device
        } else {
            &target.host
        };
        col()
            .gap_2()
            .px_4()
            .py_3()
            .flex_none()
            .bg(rgb(if self.confirm.is_some() {
                0xfff5e1
            } else {
                0xeaf4f1
            }))
            .child(
                row()
                    .child(title(target.label.clone()).flex_1().min_w_0().truncate())
                    .child(subtle(destination.clone()).truncate()),
            )
            .when(!hint.is_empty(), |p| p.child(subtle(hint)))
            .child(actions)
    }
}

pub(in crate::live) fn chat_button(chat: &app::ChatView, cx: &Context<Desktop>) -> Option<Button> {
    Some(Target::chat(chat)?.button("chat-actions", cx))
}
