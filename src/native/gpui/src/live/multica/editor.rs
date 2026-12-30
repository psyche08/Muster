use super::*;
use muster_proto::v1::multica_mutation::Action;

#[derive(Clone)]
pub(super) enum Edit {
    New,
    Issue,
    Agent,
    Action(Kind, String),
}

pub(super) struct Editor {
    device: String,
    workspace: String,
    label: &'static str,
    action: Edit,
    issue: Option<v1::MulticaIssue>,
    agent: Option<v1::MulticaAgent>,
    fields: Vec<(&'static str, Entity<TextareaState>)>,
    picked: Option<String>,
    result: u64,
}

pub(super) fn edit(
    id: impl Into<ElementId>,
    label: &'static str,
    action: Edit,
    cx: &Context<Desktop>,
) -> Button {
    Button::new(id)
        .small()
        .label(label)
        .on_click(cx.listener(move |d, _, w, cx| {
            if d.tasks.can_edit(&d.vm)
                && let Some((m, p)) = current(&d.vm)
            {
                d.tasks.editor = Some(Editor::new(label, action.clone(), m, p, w, cx));
                cx.notify();
            }
        }))
}

impl Editor {
    fn new(
        label: &'static str,
        action: Edit,
        m: &app::MulticaWorkspaceView,
        p: &Page,
        w: &mut Window,
        cx: &mut Context<Desktop>,
    ) -> Self {
        let mut fields = Vec::new();
        let mut add = |caption: &'static str, text: &str| {
            let field = cx.new(|cx| TextareaState::new(w, cx).default_value(text.to_owned()));
            cx.subscribe(&field, |_, _, _: &InputEvent, cx| cx.notify())
                .detach();
            fields.push((caption, field));
        };
        match &action {
            Edit::Issue | Edit::New => {
                let x = p.issue.as_ref();
                add(t("Title", "标题"), x.map_or("", |x| &x.title));
                add(t("Description", "描述"), x.map_or("", |x| &x.description));
            }
            Edit::Agent => {
                if let Some(a) = &p.agent {
                    add(t("Name", "名称"), &a.name);
                    add(t("Description", "描述"), &a.description);
                    add(t("Instructions", "指令"), &a.instructions);
                    add(t("Model", "模型"), &a.model);
                    add(
                        t("Concurrent tasks", "并发任务数"),
                        &a.max_concurrent_tasks.to_string(),
                    );
                }
            }
            Edit::Action(Kind::Comment, _) => {
                add(t("Plain text without mentions", "纯文本，不支持提及"), "")
            }
            Edit::Action(Kind::CreateDshSession, _) => add(
                t("Absolute folder on this host", "本机工作目录的绝对路径"),
                "",
            ),
            _ => (),
        }
        Self {
            device: m.selected_device.clone(),
            workspace: p.workspace_id.clone(),
            issue: p.issue.clone(),
            agent: p.agent.clone(),
            result: m.mutation_result,
            label,
            action,
            fields,
            picked: None,
        }
    }

    pub(super) fn matches(&self, vm: &app::ViewModel) -> bool {
        current(vm).is_some_and(|(m, p)| {
            m.selected_is_local
                && !m.mutation_busy
                && !m.mutation_uncertain
                && self.result == m.mutation_result
                && self.device == m.selected_device
                && self.workspace == p.workspace_id
                && !p.busy
                && p.error.is_empty()
                && self.issue == p.issue
                && self.agent == p.agent
        })
    }
    fn request(&self, p: &Page, cx: &App) -> Option<It> {
        let text = |i: usize| {
            let field = self.fields.get(i)?.1.read(cx);
            (!field.is_composing()).then(|| field.value().to_string())
        };
        let action = match &self.action {
            Edit::New | Edit::Issue => {
                let mut change = v1::MulticaIssueEdit {
                    title: text(0)?,
                    description: text(1)?,
                    ..Default::default()
                };
                if matches!(self.action, Edit::Issue) {
                    let x = p.issue.as_ref()?;
                    change.id = x.id.clone();
                    change.revision = x.revision.clone();
                }
                Action::Issue(change)
            }
            Edit::Agent => {
                let a = p.agent.as_ref().filter(|a| a.editable)?;
                Action::Agent(v1::MulticaAgentEdit {
                    id: a.id.clone(),
                    revision: a.revision.clone(),
                    name: text(0)?,
                    description: text(1)?,
                    instructions: text(2)?,
                    model: text(3)?,
                    max_concurrent_tasks: text(4)?.trim().parse().ok()?,
                })
            }
            Edit::Action(kind, run) => {
                let x = p.issue.as_ref()?;
                let value = match kind {
                    Kind::Status => p
                        .status_choices
                        .iter()
                        .find(|c| Some(&c.key) == self.picked.as_ref())?
                        .key
                        .clone(),
                    Kind::Assign => p
                        .agents
                        .iter()
                        .find(|a| Some(&a.id) == self.picked.as_ref())?
                        .id
                        .clone(),
                    Kind::Cancel => p
                        .runs
                        .iter()
                        .find(|r| r.can_cancel && r.id == *run)?
                        .id
                        .clone(),
                    Kind::Comment | Kind::CreateDshSession => text(0)?,
                    Kind::ResumeDshSession => String::new(),
                    _ => return None,
                };
                Action::IssueAction(v1::MulticaIssueAction {
                    kind: *kind as i32,
                    id: x.id.clone(),
                    revision: x.revision.clone(),
                    value,
                })
            }
        };
        Some(It::MulticaMutation(v1::MulticaMutation {
            workspace_id: self.workspace.clone(),
            action: Some(action),
            ..Default::default()
        }))
    }

    pub(super) fn render(&self, p: &Page, cx: &Context<Desktop>) -> Div {
        let mut body = card().gap_2().child(title(self.label).text_lg());
        if let Some(x) = &self.issue {
            body = body.child(subtle(format!("{}   {}", x.identifier, x.title)));
        }
        if let Some(a) = &self.agent {
            body = body.child(subtle(a.name.clone()));
        }
        for (label, field) in &self.fields {
            body = body
                .child(subtle(*label))
                .child(Textarea::new(field).aria_label(*label).h(px(78.)));
        }
        let mut choices = row().flex_wrap();
        let mut pick = |i: usize, id: &str, label: &str| {
            let value = id.to_owned();
            choices = std::mem::replace(&mut choices, row().flex_wrap()).child(
                Button::new(("task-option", i))
                    .small()
                    .label(label.to_owned())
                    .when(self.picked.as_deref() == Some(id), |b| b.primary())
                    .on_click(cx.listener(move |d, _, _, cx| {
                        if let Some(e) = &mut d.tasks.editor {
                            e.picked = Some(value.clone());
                            cx.notify();
                        }
                    })),
            );
        };
        match &self.action {
            Edit::New => {
                body = body.child(subtle(t(
                    "Creates an unassigned backlog issue.",
                    "新任务进入待办列表，不分派智能体。",
                )))
            }
            Edit::Action(Kind::Assign, _) => {
                for (i, a) in p.agents.iter().enumerate() {
                    pick(i, &a.id, &a.name)
                }
            }
            Edit::Action(Kind::Status, _) => {
                for (i, c) in p.status_choices.iter().enumerate() {
                    pick(i, &c.key, &c.title)
                }
            }
            Edit::Action(Kind::Cancel, id) => body = body.child(title(id.clone())),
            _ => (),
        }
        body.child(choices).child(
            row()
                .justify_end()
                .child(
                    Button::new("dismiss-task")
                        .label(t("Back", "返回"))
                        .small()
                        .on_click(cx.listener(|d, _, _, cx| {
                            d.tasks.editor = None;
                            cx.notify()
                        })),
                )
                .child(
                    Button::new("confirm-task")
                        .small()
                        .primary()
                        .label(format!("{} · {}", t("Confirm", "确认"), self.label))
                        .disabled(self.request(p, cx).is_none())
                        .on_click(cx.listener(|d, _, _, cx| {
                            if d.tasks.can_edit(&d.vm)
                                && d.ready
                                && d.fault.is_none()
                                && !d.connection.as_ref().is_some_and(Connection::closed)
                                && let Some((m, p)) = current(&d.vm)
                                && let Some(e) = &d.tasks.editor
                                && e.matches(&d.vm)
                                && let Some(it) = e.request(p, cx)
                            {
                                d.tasks.submitted = Some(m.mutation_result);
                                d.tasks.editor = None;
                                d.dispatch(it, cx);
                            }
                        })),
                ),
        )
    }
}
