mod filter;
mod preview;
use super::*;
pub(super) use filter::Filter;
use gpui_kit::component::{Icon, IconName};
pub(super) use preview::Reader;

fn browse(path: String) -> It {
    It::OpenFiles(app::OpenFiles { path })
}
fn file(path: String) -> It {
    It::OpenFile(app::OpenFile {
        path,
        ..Default::default()
    })
}

fn file_size(bytes: u64) -> String {
    for (unit, step) in [("GiB", 1u64 << 30), ("MiB", 1 << 20), ("KiB", 1 << 10)] {
        if bytes >= step {
            return format!("{:.1} {unit}", bytes as f64 / step as f64);
        }
    }
    format!("{bytes} B")
}

impl Desktop {
    pub(super) fn files(&self, cx: &Context<Self>) -> Div {
        let mut body = col().size_full().p_4().gap_2();
        let loading = t("Loading…", "正在加载…");
        match self.vm.screen() {
            Screen::Files => {
                if let Some(dir) = &self.vm.files {
                    let parent = dir.path.rsplit_once('/').map_or("", |p| p.0);
                    body = body.child(
                        row()
                            .child(
                                Icon::new(IconName::FolderOpen)
                                    .small()
                                    .text_color(rgb(ACCENT)),
                            )
                            .child(action(
                                "root",
                                t("Workspace", "工作区"),
                                browse(String::new()),
                                cx,
                            ))
                            .when(!dir.path.is_empty(), |d| {
                                d.child(action(
                                    "parent",
                                    t("Up", "上一级"),
                                    browse(parent.into()),
                                    cx,
                                ))
                            })
                            .child(title(dir.path.clone()).flex_1().min_w_0().truncate())
                            .child(action(
                                "git",
                                t("Git history", "Git 历史"),
                                It::OpenGit(Default::default()),
                                cx,
                            )),
                    );
                    if dir.loading {
                        return body.child(subtle(loading));
                    }
                    let Some(filter) = &self.workspace_filter else {
                        return body;
                    };
                    body = body.child(filter.bar(dir.entries.len()));
                    if filter.rows.is_empty() {
                        return body.child(filter.empty(dir.entries.is_empty()));
                    }
                    body = body.child(
                        uniform_list(
                            "file-list",
                            filter.rows.len(),
                            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                                let (Some(dir), Some(filter)) =
                                    (&this.vm.files, &this.workspace_filter)
                                else {
                                    return vec![];
                                };
                                range
                                    .filter_map(|row| filter.rows.get(row).copied())
                                    .filter_map(|i| {
                                        dir.entries.get(i).map(|entry| {
                                            let path = if dir.path.is_empty() {
                                                entry.name.clone()
                                            } else {
                                                format!("{}/{}", dir.path, entry.name)
                                            };
                                            let it =
                                                if entry.dir { browse(path) } else { file(path) };
                                            row()
                                                .id(("path", i))
                                                .w_full()
                                                .h(px(36.))
                                                .px_2()
                                                .border_b_1()
                                                .border_color(rgb(LINE))
                                                .cursor_pointer()
                                                .hover(|s| s.bg(rgb(0xe8f5ef)))
                                                .child(if entry.dir {
                                                    Icon::new(IconName::Folder)
                                                        .small()
                                                        .text_color(rgb(ACCENT))
                                                } else {
                                                    Icon::new(IconName::FileText)
                                                        .small()
                                                        .text_color(rgb(MUTED))
                                                })
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .child(entry.name.clone()),
                                                )
                                                .child(
                                                    subtle(if entry.dir {
                                                        t("Folder", "文件夹").to_owned()
                                                    } else {
                                                        file_size(entry.size)
                                                    })
                                                    .flex_none(),
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.dispatch(it.clone(), cx)
                                                }))
                                                .test_support()
                                        })
                                    })
                                    .collect()
                            }),
                        )
                        .track_scroll(&filter.scroll)
                        .flex_1()
                        .min_h_0(),
                    );
                }
            }
            Screen::File => {
                if let Some(f) = &self.vm.file {
                    body = body.child(
                        row()
                            .child(
                                title(if f.transcript_image {
                                    t("Conversation image", "会话图片").to_owned()
                                } else {
                                    f.path.clone()
                                })
                                .truncate()
                                .flex_1(),
                            )
                            .when(!f.current_path.is_empty(), |d| {
                                d.child(action(
                                    "current",
                                    t("Current file", "当前文件"),
                                    file(f.current_path.clone()),
                                    cx,
                                ))
                            }),
                    );
                    if f.loading {
                        return body.child(subtle(loading));
                    }
                    if !f.error.is_empty() {
                        return body.child(subtle(f.error.clone()));
                    }
                    if f.truncated {
                        body = body.child(subtle(t(
                            if f.transcript_image {
                                "Showing the thumbnail. The original is unavailable."
                            } else {
                                "This preview is truncated."
                            },
                            if f.transcript_image {
                                "原图不可用，显示缩略图。"
                            } else {
                                "文件过长，仅显示部分内容。"
                            },
                        )))
                    }
                    body = body.child(self.inspect(cx));
                }
            }
            Screen::Git => {
                if let Some(git) = &self.vm.git {
                    body = body.child(
                        row()
                            .child(
                                Icon::new(IconName::BookOpen)
                                    .small()
                                    .text_color(rgb(ACCENT)),
                            )
                            .child(action(
                                "files",
                                t("Files", "文件"),
                                browse(String::new()),
                                cx,
                            ))
                            .child(action(
                                "commits",
                                t("Git history", "Git 历史"),
                                It::OpenGit(Default::default()),
                                cx,
                            ))
                            .child(
                                subtle(git.diff_commit.clone())
                                    .flex_1()
                                    .min_w_0()
                                    .truncate(),
                            ),
                    );
                    if git.loading {
                        return body.child(subtle(loading));
                    }
                    if !git.diff_commit.is_empty() {
                        return body.child(self.inspect(cx));
                    }
                    let Some(filter) = &self.workspace_filter else {
                        return body;
                    };
                    body = body.child(filter.bar(git.commits.len()));
                    if filter.rows.is_empty() {
                        return body.child(filter.empty(git.commits.is_empty()));
                    }
                    let commits = uniform_list(
                        "commit-list",
                        filter.rows.len(),
                        cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                            let (Some(git), Some(filter)) = (&this.vm.git, &this.workspace_filter)
                            else {
                                return vec![];
                            };
                            range
                                .filter_map(|row| filter.rows.get(row).copied())
                                .filter_map(|i| {
                                    git.commits.get(i).map(|commit| {
                                        row()
                                            .w_full()
                                            .h(px(40.))
                                            .px_2()
                                            .border_b_1()
                                            .border_color(rgb(LINE))
                                            .child(action(
                                                ("commit", i),
                                                commit.hash.chars().take(10).collect::<String>(),
                                                It::OpenGit(app::OpenGit {
                                                    diff_commit: commit.hash.clone(),
                                                }),
                                                cx,
                                            ))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .child(commit.subject.clone()),
                                            )
                                            .child(
                                                subtle(commit.author.clone())
                                                    .max_w(px(180.))
                                                    .truncate(),
                                            )
                                    })
                                })
                                .collect()
                        }),
                    )
                    .track_scroll(&filter.scroll)
                    .flex_1()
                    .min_h_0();
                    body = body.child(commits);
                }
            }
            _ => {}
        }
        body
    }
}
