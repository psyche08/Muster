use super::*;

pub(super) enum Pick {
    Document,
    Path(Entity<InputState>),
    #[cfg(target_os = "macos")]
    Program {
        field: Entity<InputState>,
        note: Entity<InputState>,
        team: bool,
    },
}

enum Selection {
    Document(String, Vec<u8>),
    Text(String),
    #[cfg(target_os = "macos")]
    Program(String, String),
}

fn read(path: std::path::PathBuf, document: bool, team: Option<bool>) -> Result<Selection, String> {
    if document {
        let bytes = muster_app_core::read_policy_document(&path).map_err(|e| e.to_string())?;
        return Ok(Selection::Document(path.display().to_string(), bytes));
    }
    let path = path.into_os_string().into_string().map_err(|_| {
        t(
            "This path is not valid UTF-8.",
            "所选路径不是有效的 UTF-8。",
        )
        .to_owned()
    })?;
    #[cfg(target_os = "macos")]
    if let Some(team) = team {
        let (value, name) = program::choose(&path, team)?;
        return Ok(Selection::Program(value, name));
    }
    #[cfg(not(target_os = "macos"))]
    let _ = team;
    Ok(Selection::Text(path))
}

/// A picker belongs to one page and one editor. Navigation or a newer
/// projection invalidates its token before the native reply can be used.
impl Desktop {
    pub(super) fn pick_policy(&mut self, target: Pick, w: &mut Window, cx: &mut Context<Self>) {
        let token = uuid::Uuid::new_v4();
        self.protection.picker = Some(token);
        self.protection.error = None;
        let document = matches!(target, Pick::Document);
        let team = match &target {
            #[cfg(target_os = "macos")]
            Pick::Program { team, .. } => Some(*team),
            _ => None,
        };
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: matches!(target, Pick::Path(_)),
            multiple: false,
            prompt: Some(t("Choose", "选择").into()),
        });
        cx.spawn_in(w, async move |weak, cx| {
            let result = match picker.await {
                Ok(Ok(None)) => Ok(None),
                Ok(Ok(Some(paths))) if paths.is_empty() => Ok(None),
                Ok(Ok(Some(mut paths))) if paths.len() == 1 => cx
                    .background_executor()
                    .spawn(async move { read(paths.remove(0), document, team) })
                    .await
                    .map(Some),
                _ => Err(t("Unable to select a file.", "无法选择文件。").to_owned()),
            };
            Self::in_main(&weak, cx, |d, w, cx| {
                d.accept_selection(token, target, result, w, cx)
            });
        })
        .detach();
    }

    fn accept_selection(
        &mut self,
        token: uuid::Uuid,
        target: Pick,
        result: Result<Option<Selection>, String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.protection.picker != Some(token) {
            return;
        }
        self.protection.picker = None;
        if !visible(&self.vm) || self.fault.is_some() {
            return;
        }
        match (target, result) {
            (_, Err(error)) => self.protection.error = Some(error),
            (Pick::Path(field), Ok(Some(Selection::Text(path)))) => {
                field.update(cx, |s, cx| s.set_value(path, w, cx))
            }
            #[cfg(target_os = "macos")]
            (Pick::Program { field, note, .. }, Ok(Some(Selection::Program(value, name)))) => {
                field.update(cx, |s, cx| s.set_value(value, w, cx));
                if note.read(cx).value().is_empty() {
                    note.update(cx, |s, cx| s.set_value(name, w, cx));
                }
            }
            (Pick::Document, Ok(Some(Selection::Document(path, data)))) if !data.is_empty() => {
                let message = t(
                    "Import this file? Policies with matching names in the draft will be replaced.",
                    "导入这个文件？草稿里的同名策略将被替换。",
                );
                self.protection.review = Some((
                    format!("{path}\n{message}"),
                    Request {
                        data,
                        ..request(Kind::Import)
                    },
                ));
            }
            _ => {}
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Desktop, Pick, Selection, View, app, visible};
    use gpui_kit::{AppContext, TestAppContext, base, px, size, test::TestWindowExt};
    #[gpui_kit::test]
    fn file_import_requires_a_current_selection_and_confirmation(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let mut view = None;
        let window = cx.open_window(size(px(1080.), px(780.)), |w, cx| {
            let d = cx.new(|cx| Desktop::empty(w, cx));
            view = Some(d.clone());
            base::Root::new(d, w, cx)
        });
        let root = view.unwrap();
        cx.update_window(window.into(), |_, w, cx| {
            let page = View {
                visible: true,
                can_edit: true,
                shows_rules: true,
                ..Default::default()
            };
            let token = uuid::Uuid::new_v4();
            root.update(cx, |d, cx| {
                d.apply(super::super::tests::vm(&page), w, cx);
                assert!(visible(&d.vm));
                d.protection.picker = Some(token);
                let result = || {
                    Ok(Some(Selection::Document(
                        "sample.json".into(),
                        vec![1, 2, 3],
                    )))
                };
                d.accept_selection(uuid::Uuid::new_v4(), Pick::Document, result(), w, cx);
                assert!(d.protection.review.is_none());
                d.accept_selection(token, Pick::Document, result(), w, cx);
            });
            w.render_frame(cx);
            assert_eq!(root.read(cx).sent.len(), 1);
            w.click("policy-review-ok", cx);
            let Some(app::intent::It::FileGuard(a)) = &root.read(cx).sent[1].it else {
                panic!()
            };
            assert_eq!(a.action(), app::file_guard_action::Action::Import);
            assert_eq!(a.data, [1, 2, 3]);
        })
        .unwrap();
    }
}
