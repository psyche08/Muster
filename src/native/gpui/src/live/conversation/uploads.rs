//! Local file selection is separate from submission. Only the base name,
//! MIME hint and bounded file bytes leave the client on explicit send.
use super::*;
use muster_proto::{
    attachments::{MAX_BYTES, MAX_COUNT},
    v1::AgentAttachment,
};
use std::{io::Read, path::PathBuf};

#[derive(Clone, Copy)]
struct Budget {
    count: usize,
    bytes: usize,
}

impl Budget {
    fn remaining(chat: &app::ChatView, files: &[AgentAttachment]) -> Option<Self> {
        let count = MAX_COUNT
            .min(chat.attachment_count_limit as usize)
            .checked_sub(files.len())?;
        let bytes = (chat.attachment_bytes_limit.min(MAX_BYTES as u64) as usize)
            .checked_sub(files.iter().map(|a| a.data.len()).sum())?;
        Some(Self { count, bytes })
    }
}

fn read_files(
    paths: Vec<PathBuf>,
    mut budget: Budget,
) -> Result<Vec<AgentAttachment>, &'static str> {
    let limit = t(
        "The selected files exceed this session’s attachment limits.",
        "所选文件超出当前会话的数量或大小限制。",
    );
    let error = t(
        "Could not read a selected file. Choose regular files only.",
        "无法读取所选文件，请选择普通文件。",
    );
    if paths.len() > budget.count {
        return Err(limit);
    }
    let mut files = vec![];
    for path in paths {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or(error)?
            .to_owned();
        if !path.symlink_metadata().map_err(|_| error)?.is_file() {
            return Err(error);
        }
        let file = std::fs::File::open(&path).map_err(|_| error)?;
        let info = file.metadata().map_err(|_| error)?;
        if !info.is_file() {
            return Err(error);
        }
        if info.len() > budget.bytes as u64 {
            return Err(limit);
        }
        let mut data = Vec::new();
        file.take(budget.bytes as u64 + 1)
            .read_to_end(&mut data)
            .map_err(|_| error)?;
        budget.bytes = budget.bytes.checked_sub(data.len()).ok_or(limit)?;
        files.push(AgentAttachment {
            name,
            media_type: mime_guess::from_path(&path)
                .first_or_octet_stream()
                .to_string(),
            data,
        });
    }
    muster_proto::attachments::validate("", &files).map_err(|_| error)?;
    Ok(files)
}

impl Composer {
    pub(super) fn fits(&self, chat: &app::ChatView) -> bool {
        Budget::remaining(chat, &self.files).is_some()
    }
    fn add(&mut self, chat: &app::ChatView, files: Vec<AgentAttachment>) -> bool {
        if !can_send(chat)
            || !Budget::remaining(chat, &self.files).is_some_and(|b| {
                files.len() <= b.count
                    && files.iter().map(|a| a.data.len()).sum::<usize>() <= b.bytes
            })
        {
            return false;
        }
        self.files.extend(files);
        self.draft.revision = nonce();
        true
    }
}

impl Desktop {
    pub(super) fn pick_files(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = self.vm.chat.as_ref().filter(|c| can_send(c)) else {
            return;
        };
        let Some(editor) = self.composer.as_mut().filter(|e| e.importing.is_none()) else {
            return;
        };
        let Some(budget) = Budget::remaining(chat, &editor.files).filter(|b| b.count > 0) else {
            self.notice = Some(
                t(
                    "Remove a file before adding more.",
                    "已达到附件上限，请先移除文件。",
                )
                .into(),
            );
            cx.notify();
            return;
        };
        let entity = editor.input.entity_id();
        let selection = uuid::Uuid::new_v4();
        editor.importing = Some(selection);
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(t("Attach", "添加附件").into()),
        });
        cx.spawn(async move |weak, cx| {
            let result = match picker.await {
                Ok(Ok(None)) => Ok(vec![]),
                Ok(Ok(Some(paths))) if paths.is_empty() => Ok(vec![]),
                Ok(Ok(Some(paths))) => {
                    cx.background_executor()
                        .spawn(async move { read_files(paths, budget) })
                        .await
                }
                _ => Err(t("Cannot open the file picker.", "无法打开文件选择器。")),
            };
            let _ =
                weak.update(cx, |this, cx| {
                    let Some(editor) = this.composer.as_mut().filter(|e| {
                        e.input.entity_id() == entity && e.importing == Some(selection)
                    }) else {
                        return;
                    };
                    editor.importing = None;
                    if this.fault.is_some() {
                        return;
                    }
                    match result {
                        Ok(files) if files.is_empty() => {}
                        Ok(files) => {
                            if !this
                                .vm
                                .chat
                                .as_ref()
                                .is_some_and(|chat| editor.add(chat, files))
                            {
                                this.notice = Some(
                                    t(
                                        "The session changed. Select the files again.",
                                        "会话已发生变化，请重新选择附件。",
                                    )
                                    .into(),
                                );
                            }
                        }
                        Err(msg) => this.notice = Some(msg.to_owned()),
                    }
                    cx.notify();
                });
        })
        .detach();
        cx.notify()
    }
    pub(super) fn uploads(
        &self,
        chat: &app::ChatView,
        editor: &Composer,
        cx: &Context<Self>,
    ) -> Div {
        let mut group = col().gap_1().flex_none();
        if !editor.fits(chat) {
            group = group.child(subtle(t(
                "Attachment limits changed. Remove files to continue.",
                "附件限制已变化，请移除文件后再发送。",
            )));
        }
        for (i, file) in editor.files.iter().enumerate() {
            let entity = editor.input.entity_id();
            group =
                group.child(
                    row()
                        .child(
                            subtle(format!("{}   {} B", file.name, file.data.len()))
                                .flex_1()
                                .truncate(),
                        )
                        .child(
                            Button::new(("detach-file", i))
                                .small()
                                .ghost()
                                .label(t("Remove", "移除"))
                                .disabled(
                                    chat.sending || chat.handoff_busy || editor.importing.is_some(),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(editor) = this.composer.as_mut().filter(|e| {
                                        e.input.entity_id() == entity && i < e.files.len()
                                    }) {
                                        editor.files.remove(i);
                                        editor.confirm_retry = None;
                                        editor.draft.revision = nonce();
                                        cx.notify();
                                    }
                                })),
                        ),
                );
        }
        group
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::{Budget, read_files};
    #[test]
    fn only_named_regular_files_within_the_total_budget_are_loaded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.txt");
        std::fs::write(&path, b"test").unwrap();
        let budget = Budget { count: 2, bytes: 7 };
        let files = read_files(vec![path.clone()], budget).unwrap();
        assert_eq!(files[0].name, "notes.txt");
        assert_eq!(files[0].data, b"test");
        assert_eq!(files[0].media_type, "text/plain");
        assert!(read_files(vec![path.clone(), path.clone()], budget).is_err());
        assert!(read_files(vec![path.clone()], Budget { count: 0, bytes: 8 }).is_err());
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(path, &link).unwrap();
        assert!(read_files(vec![link], budget).is_err());
        assert!(read_files(vec![dir.path().into()], budget).is_err());
    }
}
