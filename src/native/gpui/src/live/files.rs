use super::*;

fn browse(path: String) -> It {
    It::OpenFiles(app::OpenFiles { path })
}
fn file(path: String) -> It {
    It::OpenFile(app::OpenFile {
        path,
        ..Default::default()
    })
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
                            .child(action(
                                "root",
                                t("Files", "文件"),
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
                            .child(title(dir.path.clone()).flex_1().truncate())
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
                    body = body.child(
                        uniform_list(
                            "file-list",
                            dir.entries.len(),
                            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                                let Some(dir) = &this.vm.files else {
                                    return vec![];
                                };
                                range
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
                                                .h(px(36.))
                                                .px_2()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(rgb(0xe8f5ef)))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .truncate()
                                                        .child(entry.name.clone()),
                                                )
                                                .child(subtle(if entry.dir {
                                                    t("Folder", "文件夹").to_owned()
                                                } else {
                                                    format!("{} B", entry.size)
                                                }))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.dispatch(it.clone(), cx)
                                                }))
                                                .test_support()
                                        })
                                    })
                                    .collect()
                            }),
                        )
                        .flex_1()
                        .min_h_0(),
                    );
                }
            }
            Screen::File => {
                if let Some(f) = &self.vm.file {
                    body = body.child(row().child(title(f.path.clone()).truncate().flex_1()).when(
                        !f.current_path.is_empty(),
                        |d| {
                            d.child(action(
                                "current",
                                t("Current file", "当前文件"),
                                file(f.current_path.clone()),
                                cx,
                            ))
                        },
                    ));
                    if f.loading {
                        return body.child(subtle(loading));
                    }
                    if !f.error.is_empty() {
                        return body.child(subtle(f.error.clone()));
                    }
                    if f.truncated {
                        body = body.child(subtle(t(
                            "This preview is truncated.",
                            "文件过长，仅显示部分内容。",
                        )))
                    }
                    if let Ok(text) = std::str::from_utf8(&f.content)
                        && !text.contains('\0')
                    {
                        body = body.child(source(text));
                    } else {
                        body = body.child(subtle(t(
                            "No text preview for this file.",
                            "此文件没有文本预览。",
                        )))
                    }
                }
            }
            Screen::Git => {
                if let Some(git) = &self.vm.git {
                    body = body.child(
                        row()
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
                            .child(subtle(git.diff_commit.clone())),
                    );
                    if git.loading {
                        return body.child(subtle(loading));
                    }
                    if !git.diff_commit.is_empty() {
                        return body.child(source(&git.diff));
                    }
                    let mut commits = col().id("commit-list").overflow_y_scroll().gap_1();
                    for (i, commit) in git.commits.iter().enumerate() {
                        commits = commits.child(
                            row()
                                .h(px(40.))
                                .flex_none()
                                .child(action(
                                    ("commit", i),
                                    commit.hash.chars().take(10).collect::<String>(),
                                    It::OpenGit(app::OpenGit {
                                        diff_commit: commit.hash.clone(),
                                    }),
                                    cx,
                                ))
                                .child(div().flex_1().truncate().child(commit.subject.clone()))
                                .child(subtle(commit.author.clone()).truncate()),
                        );
                    }
                    body = body.child(commits);
                }
            }
            _ => {}
        }
        body
    }
}

fn source(text: &str) -> impl IntoElement {
    let lines: Vec<String> = text.lines().map(str::to_owned).collect();
    uniform_list("source", lines.len(), move |range, _, _| {
        range
            .filter_map(|i| {
                lines.get(i).map(|line| {
                    let color = if line.starts_with('+') {
                        0x146743
                    } else if line.starts_with('-') {
                        0xa23431
                    } else {
                        INK
                    };
                    row()
                        .h(px(22.))
                        .font_family("monospace")
                        .text_xs()
                        .text_color(rgb(color))
                        .child(subtle((i + 1).to_string()).w(px(46.)))
                        .child(div().whitespace_nowrap().child(line.clone()))
                })
            })
            .collect::<Vec<_>>()
    })
    .flex_1()
    .min_h_0()
}
