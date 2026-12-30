//! The service owns discovery, scope, request generations, validation and receipts.
mod admin;
mod editor;
use super::*;
use editor::{Edit, Editor, edit};
use muster_proto::v1::{
    self, MulticaBrowseRequest as Query, MulticaPage as Page, multica_issue_action::Kind,
};
use settings::card;

#[derive(Default)]
pub(super) struct Panel {
    editor: Option<Editor>,
    admin: Option<admin::Draft>,
    share: Option<admin::Share>,
    // Keep an immediate double click from crossing the next AppCore snapshot.
    submitted: Option<u64>,
}

fn workspace(vm: &app::ViewModel) -> Option<&app::MulticaWorkspaceView> {
    vm.multica_workspace
        .as_ref()
        .filter(|v| v.visible && vm.screen() == Screen::Multica)
}
fn current(vm: &app::ViewModel) -> Option<(&app::MulticaWorkspaceView, &Page)> {
    let m = workspace(vm)?;
    let page = vm.multica_page.as_ref()?;
    let device = m
        .devices
        .iter()
        .find(|d| d.device_id == m.selected_device && d.connected)?;
    if m.selected_is_local || device.service.as_ref().is_some_and(|s| s.can_view) {
        Some((m, page))
    } else {
        None
    }
}

impl Panel {
    pub(super) fn editing(&self) -> bool {
        self.editor.is_some()
            || self.admin.is_some()
            || self.share.is_some()
            || self.submitted.is_some()
    }
    pub(super) fn sync(&mut self, vm: &app::ViewModel) {
        self.sync_admin(vm);
        if let Some(n) = self.submitted
            && vm
                .multica_workspace
                .as_ref()
                .is_some_and(|m| m.mutation_result != n)
        {
            self.submitted = None;
        }
        if self.editor.as_ref().is_some_and(|e| !e.matches(vm)) {
            self.editor = None
        }
    }
    fn can_edit(&self, vm: &app::ViewModel) -> bool {
        current(vm).is_some_and(|(m, p)| {
            m.selected_is_local
                && !m.mutation_busy
                && !m.mutation_uncertain
                && !p.busy
                && p.error.is_empty()
                && !p.workspace_id.is_empty()
        }) && self.submitted.is_none()
    }
}

fn query(p: &Page) -> Query {
    Query {
        workspace_id: p.workspace_id.clone(),
        offset: p.offset,
        ..Default::default()
    }
}
fn sections(p: &Page, cx: &Context<Desktop>) -> Div {
    let mut side = col().gap_1().child(title(t("Workspaces", "工作区")));
    for (i, w) in p.workspaces.iter().enumerate() {
        side = side.child(
            action(
                ("space", i),
                w.name.clone(),
                It::MulticaBrowse(Query {
                    workspace_id: w.id.clone(),
                    ..Default::default()
                }),
                cx,
            )
            .when(p.workspace_id == w.id, |b| b.primary())
            .disabled(p.busy),
        );
    }
    if !p.agents.is_empty() {
        side = side.child(title(t("Agents", "智能体")).mt_3());
        for (i, a) in p.agents.iter().enumerate() {
            side = side.child(
                action(
                    ("task-agent", i),
                    a.name.clone(),
                    It::MulticaBrowse(Query {
                        agent_id: a.id.clone(),
                        ..query(p)
                    }),
                    cx,
                )
                .disabled(p.busy)
                .when(p.agent.as_ref().is_some_and(|v| v.id == a.id), |b| {
                    b.primary()
                }),
            );
        }
    }
    if !p.runtimes.is_empty() {
        side = side.child(title(t("Runtimes", "运行环境")).mt_3());
        for r in &p.runtimes {
            side = side
                .child(title(r.name.clone()).mt_1())
                .child(subtle(format!(
                    "{} · {}  {}",
                    r.provider, r.status, r.last_seen_at
                )))
                .child(subtle(r.device_info.clone()));
        }
    }
    side
}

fn issues(p: &Page, local: bool, cx: &Context<Desktop>) -> Div {
    let mut list = col().gap_2().child(
        row()
            .child(title(t("Issues", "任务")).text_lg().flex_1())
            .when(local, |r| {
                r.child(edit("new-task", t("New issue", "新建任务"), Edit::New, cx).primary())
            }),
    );
    for (i, x) in p.issues.iter().enumerate() {
        list = list.child(
            card().child(
                row()
                    .child(
                        col()
                            .gap_1()
                            .flex_1()
                            .min_w_0()
                            .child(title(x.title.clone()))
                            .child(subtle(format!(
                                "{}  ·  {}  ·  {}",
                                x.identifier, x.status, x.priority
                            ))),
                    )
                    .child(
                        action(
                            ("issue", i),
                            t("Details", "详情"),
                            It::MulticaBrowse(Query {
                                issue_id: x.id.clone(),
                                ..query(p)
                            }),
                            cx,
                        )
                        .disabled(p.busy),
                    ),
            ),
        );
    }
    if p.issues.is_empty() && !p.busy {
        list = list.child(subtle(t("No issues on this page.", "此页没有任务。")));
    }
    list.child(
        row()
            .justify_end()
            .when(p.offset > 0, |r| {
                r.child(
                    action(
                        "prev-page",
                        t("Previous", "上一页"),
                        It::MulticaBrowse(Query {
                            offset: p.previous_offset,
                            ..query(p)
                        }),
                        cx,
                    )
                    .disabled(p.busy),
                )
            })
            .when(p.has_more, |r| {
                r.child(
                    action(
                        "next-page",
                        t("Next", "下一页"),
                        It::MulticaBrowse(Query {
                            offset: p.next_offset,
                            ..query(p)
                        }),
                        cx,
                    )
                    .disabled(p.busy),
                )
            }),
    )
}

fn details(p: &Page, local: bool, cx: &Context<Desktop>) -> Div {
    let mut list = col().gap_2().child(row().child(action(
        "task-list",
        t("‹ All issues", "‹ 全部任务"),
        It::MulticaBrowse(query(p)),
        cx,
    )));
    if let Some(x) = &p.issue {
        let who = p
            .agents
            .iter()
            .find(|v| v.id == x.assignee_id)
            .map(|a| &a.name)
            .unwrap_or(&x.assignee_id);
        list = list.child(
            card()
                .child(subtle(format!(
                    "{}   ·   {}   ·   {}   {}",
                    x.identifier, x.status, x.priority, x.updated_at
                )))
                .child(title(x.title.clone()).text_lg())
                .child(x.description.clone())
                .when(!who.is_empty(), |c| {
                    c.child(subtle(format!("{}  {}", x.assignee_type, who)))
                }),
        );
        let can = local && !x.revision.is_empty();
        if can {
            let mut controls =
                row()
                    .flex_wrap()
                    .child(edit("task-edit", t("Edit", "编辑任务"), Edit::Issue, cx));
            for (id, label, kind) in [
                ("task-comment", t("Comment", "评论"), Kind::Comment),
                ("task-assign", t("Assign", "分派智能体"), Kind::Assign),
                ("task-status", t("Change status", "修改状态"), Kind::Status),
                (
                    "task-dsh",
                    t("New DSH session", "新建 DSH 会话"),
                    Kind::CreateDshSession,
                ),
                (
                    "task-resume",
                    t("Resume DSH", "恢复 DSH 会话"),
                    Kind::ResumeDshSession,
                ),
            ] {
                controls = controls.child(edit(id, label, Edit::Action(kind, String::new()), cx));
            }
            list = list.child(controls);
        }
        if !p.runs.is_empty() {
            list = list.child(title(t("Runs", "执行记录")).mt_2());
        }
        for (i, r) in p.runs.iter().enumerate() {
            list = list.child(
                card()
                    .child(
                        row()
                            .child(title(r.status.clone()))
                            .child(subtle(r.created_at.clone()).flex_1())
                            .when(can && r.can_cancel, |b| {
                                b.child(edit(
                                    ("stop-run", i),
                                    t("Cancel run", "取消执行"),
                                    Edit::Action(Kind::Cancel, r.id.clone()),
                                    cx,
                                ))
                            }),
                    )
                    .child(subtle(format!("{}  {}", r.id, r.completed_at)))
                    .when(!r.failure_reason.is_empty(), |c| {
                        c.child(r.failure_reason.clone())
                    }),
            );
        }
        if !p.comments.is_empty() {
            list = list.child(title(t("Comments", "评论")).mt_2());
        }
        for r in &p.comments {
            list = list.child(
                card()
                    .child(subtle(format!("{}   {}", r.author_type, r.created_at)))
                    .child(r.content.clone()),
            );
        }
    } else if let Some(a) = &p.agent {
        list = list.child(
            card()
                .child(row().child(title(a.name.clone()).text_lg().flex_1()).when(
                    local && a.editable && !a.revision.is_empty(),
                    |r| {
                        r.child(edit(
                            "edit-agent",
                            t("Edit agent", "编辑智能体"),
                            Edit::Agent,
                            cx,
                        ))
                    },
                ))
                .child(subtle(format!(
                    "{}   ·   {}   ·   {}",
                    a.status, a.model, a.runtime_id
                )))
                .child(a.description.clone())
                .when(local && a.editable, |c| {
                    c.child(subtle(format!(
                        "{}  {}",
                        t("Concurrent tasks", "并发任务"),
                        a.max_concurrent_tasks
                    )))
                    .child(a.instructions.clone())
                }),
        );
    }
    list
}

impl Desktop {
    pub(super) fn multica(&self, cx: &Context<Self>) -> Div {
        let Some(m) = workspace(&self.vm) else {
            return col()
                .p_4()
                .child(subtle(t("Multica is unavailable.", "Multica 不可用。")));
        };
        let mut side = col()
            .gap_2()
            .p_2()
            .child(title("Multica").text_lg())
            .child(subtle(t("Devices", "设备")));
        for (i, d) in m.devices.iter().enumerate() {
            let label = if d.connected {
                d.name.clone()
            } else {
                format!("{} · {}", d.name, t("Offline", "离线"))
            };
            side = side.child(
                action(
                    ("tasks-device", i),
                    label,
                    It::MulticaSelect(app::MulticaSelect {
                        device_id: d.device_id.clone(),
                    }),
                    cx,
                )
                .when(d.device_id == m.selected_device, |b| b.primary())
                .disabled(!d.connected),
            );
        }
        let mut body = col().p_5().gap_3().min_w_0();
        if let Some((_, p)) = current(&self.vm) {
            side = side.child(sections(p, cx));
            let name = p
                .workspaces
                .iter()
                .find(|w| w.id == p.workspace_id)
                .map(|w| &w.name)
                .unwrap_or(&p.workspace_id);
            let mut bar = row().child(title(name.clone()).flex_1().min_w_0().truncate());
            if !m.selected_is_local {
                bar = bar.child(subtle(t("Shared · View only", "共享 · 只读")));
            }
            body = body.child(
                bar.child(
                    action(
                        "reload-tasks",
                        t("Reload", "重新载入"),
                        It::MulticaSelect(app::MulticaSelect {
                            device_id: m.selected_device.clone(),
                        }),
                        cx,
                    )
                    .disabled(p.busy),
                ),
            );
            if m.selected_is_local {
                if let Some(s) = &self.vm.multica {
                    body = body.child(subtle(format!("Multica  {}  {}", s.version, s.message)));
                }
                if !m.mutation_message.is_empty() {
                    body = body.child(card().child(m.mutation_message.clone()).when(
                        m.mutation_uncertain,
                        |c| {
                            c.child(action(
                                "review-task-receipt",
                                t("I checked the result", "已核对执行结果"),
                                It::MulticaMutationAcknowledge(true),
                                cx,
                            ))
                        },
                    ));
                }
            }
            if m.selected_is_local
                && let Some(s) = m.local_service.as_ref().filter(|s| s.can_manage)
            {
                body = body.child(self.sharing(s, p, cx));
            }
            if p.busy {
                body = body.child(subtle(t("Loading…", "载入中…")));
            } else if !p.error.is_empty() {
                body = body.child(p.error.clone());
            } else if let Some(e) = &self.tasks.editor {
                body = body.child(e.render(p, cx));
            } else if p.issue.is_some() || p.agent.is_some() {
                body = body.child(details(p, self.tasks.can_edit(&self.vm), cx));
            } else if !p.workspace_id.is_empty() {
                body = body.child(issues(p, self.tasks.can_edit(&self.vm), cx));
            } else {
                body = body.child(subtle(t("Choose a workspace.", "选择工作区。")));
            }
        } else {
            body = body.child(subtle(t(
                "Select a connected device offering Multica.",
                "请选择已连接并提供 Multica 的设备。",
            )));
        }
        row()
            .gap_0()
            .size_full()
            .child(
                directory::sidebar()
                    .id("tasks-index")
                    .overflow_y_scroll()
                    .child(side.flex_none()),
            )
            .child(
                div()
                    .id("tasks-page")
                    .size_full()
                    .min_w_0()
                    .overflow_y_scroll()
                    .child(body),
            )
    }
}
