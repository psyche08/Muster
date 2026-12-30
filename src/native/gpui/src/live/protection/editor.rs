use super::super::network::input;
use super::*;
use app::{
    FileGuardIdentityView as Identity, FileGuardPathView as Path, FileGuardRuleView as Rule,
};

type Field = Entity<InputState>;
type Cx<'a> = Context<'a, Desktop>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Paths,
    Operations,
    Block,
    Allow,
    Others,
}

struct Location {
    path: Field,
    subtree: bool,
}

struct Entry {
    kind: String,
    team: Field,
    value: Field,
    note: Field,
    tree: bool,
}

impl Entry {
    fn new(v: &Identity, w: &mut Window, cx: &mut Cx) -> Self {
        Self {
            kind: v.kind.clone(),
            team: input(
                &v.team,
                t("Team ID or platform", "团队 ID 或 platform"),
                false,
                w,
                cx,
            ),
            value: input(
                &v.value,
                t("Identifier or path", "标识符或路径"),
                false,
                w,
                cx,
            ),
            note: input(
                &v.note,
                t("Description (optional)", "描述（选填）"),
                false,
                w,
                cx,
            ),
            tree: v.tree,
        }
    }

    fn typed(&self, cx: &App) -> Identity {
        Identity {
            kind: self.kind.clone(),
            team: if self.kind == "signing" {
                text(&self.team, cx)
            } else {
                String::new()
            },
            value: text(&self.value, cx),
            note: text(&self.note, cx),
            tree: self.tree,
        }
    }
}

fn text(f: &Field, cx: &App) -> String {
    f.read(cx).value().to_string()
}

fn field(f: &Field, id: impl Into<SharedString>) -> Div {
    let id = id.into();
    div()
        .flex_1()
        .min_w_0()
        .child(Input::new(f).small().id(id.clone()).accessibility_id(id))
}

fn location(v: &str, subtree: bool, w: &mut Window, cx: &mut Cx) -> Location {
    Location {
        path: input(v, "~/Documents/Example", false, w, cx),
        subtree,
    }
}

pub(super) struct Editor {
    pub(super) id: String,
    tab: Tab,
    name: Field,
    note: Field,
    enabled: bool,
    audit: bool,
    paths: Vec<Location>,
    operations: Vec<String>,
    block: Vec<Entry>,
    allow: Vec<Entry>,
    platform: bool,
    others: bool,
}

impl Editor {
    pub(super) fn new(rule: &Rule, w: &mut Window, cx: &mut Cx) -> Self {
        let mut paths: Vec<_> = rule
            .paths
            .iter()
            .map(|p| location(&p.path, p.subtree, w, cx))
            .collect();
        if paths.is_empty() {
            paths.push(location("", true, w, cx));
        }
        Self {
            id: rule.id.clone(),
            tab: Tab::Paths,
            name: input(
                &rule.name,
                t("Policy name (optional)", "策略名称（选填）"),
                false,
                w,
                cx,
            ),
            note: input(
                &rule.note,
                t("What does this policy protect?", "这项策略保护什么？"),
                false,
                w,
                cx,
            ),
            enabled: rule.enabled,
            audit: rule.audit,
            paths,
            operations: rule.operations.clone(),
            block: rule.block.iter().map(|i| Entry::new(i, w, cx)).collect(),
            allow: rule.allow.iter().map(|i| Entry::new(i, w, cx)).collect(),
            platform: rule.allow_platform_binaries,
            others: rule.others_blocked,
        }
    }

    pub(super) fn show_error(&mut self, key: &str) {
        self.tab = match key {
            "block" => Tab::Block,
            "allow" => Tab::Allow,
            "operations" => Tab::Operations,
            _ => Tab::Paths,
        }
    }

    fn typed(&self, v: &View, cx: &App) -> Rule {
        Rule {
            id: self.id.clone(),
            name: text(&self.name, cx),
            note: text(&self.note, cx),
            audit: self.audit,
            enabled: self.enabled,
            paths: self
                .paths
                .iter()
                .map(|p| Path {
                    path: text(&p.path, cx),
                    subtree: p.subtree,
                })
                .collect(),
            operations: v
                .operations
                .iter()
                .filter(|o| self.operations.contains(&o.key))
                .map(|o| o.key.clone())
                .collect(),
            block: self.block.iter().map(|i| i.typed(cx)).collect(),
            allow: self.allow.iter().map(|i| i.typed(cx)).collect(),
            allow_platform_binaries: self.platform,
            others_blocked: self.others,
            ..Default::default()
        }
    }

    fn list(&mut self, allow: bool) -> &mut Vec<Entry> {
        if allow {
            &mut self.allow
        } else {
            &mut self.block
        }
    }

    pub(super) fn render(&self, d: &Desktop, v: &View, cx: &Cx) -> Div {
        let mut content = col().gap_3().flex_none();
        let header = row()
            .child(
                title(if self.id.is_empty() {
                    t("New policy", "新建策略")
                } else {
                    t("Edit policy", "编辑策略")
                })
                .flex_1(),
            )
            .child(
                d.policy_button("policy-cancel", t("Cancel", "取消"), cx, |d, _, cx| {
                    d.policy_action(request(Kind::CancelEdit), cx)
                }),
            )
            .child(
                d.policy_button(
                    "policy-save",
                    t("Save to draft", "保存到草稿"),
                    cx,
                    |d, _, cx| {
                        if let (Some(editor), Some(view)) = (&d.protection.editor, &d.vm.file_guard)
                        {
                            let rule = editor.typed(view, cx);
                            d.policy_action(
                                Request {
                                    rule: Some(rule),
                                    ..request(Kind::SaveRule)
                                },
                                cx,
                            )
                        }
                    },
                )
                .primary(),
            );
        let base = card()
            .py_3()
            .gap_3()
            .child(header)
            .child(
                row()
                    .child(field(&self.name, "policy-name"))
                    .child(d.change(
                        "policy-enabled",
                        if self.enabled {
                            t("Enabled", "已启用")
                        } else {
                            t("Disabled", "已停用")
                        },
                        self.enabled,
                        cx,
                        |e, _, _| e.enabled = !e.enabled,
                    )),
            )
            .child(
                row()
                    .child(subtle(t("Enforcement", "执行方式")))
                    .child(d.change(
                        "policy-blocking",
                        t("Block", "拦截"),
                        !self.audit,
                        cx,
                        |e, _, _| e.audit = false,
                    ))
                    .child(d.change(
                        "policy-audit",
                        t("Log only", "仅记录"),
                        self.audit,
                        cx,
                        |e, _, _| e.audit = true,
                    ))
                    .child(field(&self.note, "policy-note")),
            );
        content = content.child(base);
        for error in [Some(&v.editor_error), d.protection.error.as_ref()]
            .into_iter()
            .flatten()
            .filter(|e| !e.is_empty())
        {
            content = content.child(subtle(error.clone()).text_color(rgb(0xa33721)));
        }
        let mut tabs = row().flex_wrap();
        for (tab, id, label) in [
            (Tab::Paths, "policy-paths", t("Paths", "保护路径")),
            (
                Tab::Operations,
                "policy-operations",
                t("Operations", "文件操作"),
            ),
            (Tab::Block, "policy-block", t("Block list", "拦截列表")),
            (Tab::Allow, "policy-allow", t("Allow list", "允许列表")),
            (
                Tab::Others,
                "policy-others",
                t("Other processes", "其他进程"),
            ),
        ] {
            tabs = tabs.child(d.change(id, label, self.tab == tab, cx, move |e, _, _| e.tab = tab));
        }
        let body = match self.tab {
            Tab::Paths => self.locations(d, cx),
            Tab::Operations => self.operations(d, v, cx),
            Tab::Block | Tab::Allow => self.identities(d, v, cx),
            Tab::Others => card()
                .py_3()
                .gap_2()
                .child(title(t("Unlisted processes", "未列出的进程")))
                .child(subtle(v.others_hint.clone()))
                .child(
                    row()
                        .child(d.change(
                            "policy-others-allow",
                            t("Allow", "允许"),
                            !self.others,
                            cx,
                            |e, _, _| e.others = false,
                        ))
                        .child(d.change(
                            "policy-others-block",
                            t("Block", "拦截"),
                            self.others,
                            cx,
                            |e, _, _| e.others = true,
                        )),
                ),
        };
        content.child(tabs).child(body)
    }

    fn locations(&self, d: &Desktop, cx: &Cx) -> Div {
        let mut panel = card()
            .py_3()
            .gap_3()
            .child(
                row()
                    .child(title(t("Files and folders", "文件与文件夹")).flex_1())
                    .child(d.change(
                        "policy-add-path",
                        t("Add path", "添加路径"),
                        false,
                        cx,
                        |e, w, cx| e.paths.push(location("", true, w, cx)),
                    )),
            )
            .child(subtle(t(
                "Use an absolute path or ~ for your home folder.",
                "输入绝对路径，或使用 ~ 表示个人目录。",
            )));
        for (i, loc) in self.paths.iter().enumerate() {
            let target = loc.path.clone();
            panel = panel.child(
                row()
                    .flex_wrap()
                    .child(field(&loc.path, format!("policy-path-{i}")).min_w(px(145.)))
                    .child(d.policy_button(
                        ("policy-browse", i),
                        t("Choose…", "选择…"),
                        cx,
                        move |d, w, cx| d.pick_policy(Pick::Path(target.clone()), w, cx),
                    ))
                    .child(d.change(
                        ("policy-subtree", i),
                        if loc.subtree {
                            t("Include contents", "包含子项")
                        } else {
                            t("Exact path", "仅此路径")
                        },
                        loc.subtree,
                        cx,
                        move |e, _, _| {
                            if let Some(p) = e.paths.get_mut(i) {
                                p.subtree = !p.subtree;
                            }
                        },
                    ))
                    .child(
                        d.change(
                            ("policy-delete-path", i),
                            t("Remove", "移除"),
                            false,
                            cx,
                            move |e, _, _| {
                                if i < e.paths.len() {
                                    e.paths.remove(i);
                                }
                            },
                        )
                        .ghost(),
                    ),
            );
        }
        panel
    }

    fn operations(&self, d: &Desktop, v: &View, cx: &Cx) -> Div {
        let mut choices = row().flex_wrap();
        for (i, op) in v.operations.iter().enumerate() {
            let key = op.key.clone();
            choices = choices.child(d.change(
                ("policy-operation", i),
                op.label.clone(),
                self.operations.contains(&key),
                cx,
                move |e, _, _| {
                    if e.operations.contains(&key) {
                        e.operations.retain(|k| k != &key)
                    } else {
                        e.operations.push(key.clone())
                    }
                },
            ));
        }
        card()
            .py_3()
            .gap_3()
            .child(title(t("Operations covered", "策略涵盖的操作")))
            .child(subtle(t(
                "Choose one or more operations.",
                "可选择多项操作。",
            )))
            .child(choices)
    }
}

impl Editor {
    fn identities(&self, d: &Desktop, v: &View, cx: &Cx) -> Div {
        let allow = self.tab == Tab::Allow;
        let entries = if allow { &self.allow } else { &self.block };
        let mut panel = col().gap_3().flex_none();
        let mut summary = card().py_3().gap_2().child(
            row()
                .flex_wrap()
                .child(
                    title(if allow {
                        t("Allowed programs", "允许的程序")
                    } else {
                        t("Blocked programs", "拦截的程序")
                    })
                    .flex_1(),
                )
                .child(d.change(
                    "policy-add-entry",
                    t("Add program", "添加程序"),
                    false,
                    cx,
                    move |e, w, cx| {
                        e.list(allow).push(Entry::new(
                            &Identity {
                                kind: "team".into(),
                                tree: true,
                                ..Default::default()
                            },
                            w,
                            cx,
                        ));
                    },
                )),
        );
        if allow {
            summary = summary.child(
                row()
                    .flex_wrap()
                    .child(subtle(t("Apple system programs", "Apple 系统程序")))
                    .child(d.change(
                        "policy-platform",
                        if self.platform {
                            t("Allow", "允许")
                        } else {
                            t("Follow policy", "遵循策略")
                        },
                        self.platform,
                        cx,
                        |e, _, _| e.platform = !e.platform,
                    )),
            );
        }
        summary = summary.child(subtle(if allow {
            v.allowed_hint.clone()
        } else {
            v.refused_hint.clone()
        }));
        panel = panel.child(summary);
        for (i, entry) in entries.iter().enumerate() {
            let mut kinds = row().flex_wrap();
            for (key, label) in [
                ("team", t("Team ID", "团队 ID")),
                ("signing", t("Signing ID", "签名标识")),
                ("path", t("Executable", "可执行文件")),
                ("cdhash", "CDHash"),
            ] {
                kinds = kinds.child(d.change(
                    format!("policy-{key}-{i}"),
                    label,
                    entry.kind == key,
                    cx,
                    move |e, _, _| {
                        if let Some(row) = e.list(allow).get_mut(i) {
                            row.kind = key.into();
                        }
                    },
                ));
            }
            let mut value = row().flex_wrap();
            if entry.kind == "signing" {
                value =
                    value.child(field(&entry.team, format!("policy-team-id-{i}")).min_w(px(140.)));
            }
            value = value.child(field(&entry.value, format!("policy-value-{i}")).min_w(px(170.)));
            #[cfg(target_os = "macos")]
            if matches!(entry.kind.as_str(), "path" | "team") {
                let target = entry.value.clone();
                let note = entry.note.clone();
                let team = entry.kind == "team";
                value = value.child(d.policy_button(
                    ("policy-executable", i),
                    if team {
                        t("Get team from app…", "从应用获取团队…")
                    } else {
                        t("Choose app…", "选择应用…")
                    },
                    cx,
                    move |d, w, cx| {
                        d.pick_policy(
                            Pick::Program {
                                field: target.clone(),
                                note: note.clone(),
                                team,
                            },
                            w,
                            cx,
                        )
                    },
                ));
            }
            let scope = row()
                .flex_wrap()
                .child(field(&entry.note, format!("policy-description-{i}")).min_w(px(120.)))
                .child(d.change(
                    ("policy-tree", i),
                    if entry.tree {
                        t("Anywhere in tree", "进程树中任意位置")
                    } else {
                        t("Direct accessor", "直接访问进程")
                    },
                    entry.tree,
                    cx,
                    move |e, _, _| {
                        if let Some(row) = e.list(allow).get_mut(i) {
                            row.tree = !row.tree;
                        }
                    },
                ))
                .child(
                    d.change(
                        ("policy-delete-entry", i),
                        t("Remove", "移除"),
                        false,
                        cx,
                        move |e, _, _| {
                            let rows = e.list(allow);
                            if i < rows.len() {
                                rows.remove(i);
                            }
                        },
                    )
                    .ghost(),
                );
            panel = panel.child(card().py_3().gap_2().child(kinds).child(value).child(scope));
        }
        panel
    }
}

impl Desktop {
    fn change(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        selected: bool,
        cx: &Cx,
        update: impl Fn(&mut Editor, &mut Window, &mut Cx) + 'static,
    ) -> Button {
        self.policy_button(id, label, cx, move |d, w, cx| {
            if let Some(e) = &mut d.protection.editor {
                update(e, w, cx);
            }
        })
        .when(selected, |b| b.primary())
    }
}
