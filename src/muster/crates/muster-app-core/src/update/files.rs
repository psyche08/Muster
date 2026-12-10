//! A session's files and git history.

use super::*;
use crate::daemon_text::Shown;
use muster_i18n::{k, t, text};

pub(super) fn open_files(state: &mut State, ctx: &Ctx, path: String) {
    let Some((device, session)) = chat_target(state) else {
        return;
    };
    state.files_revision += 1;
    let revision = state.files_revision;
    state.files = Some(app::FilesView {
        device_id: device.clone(),
        session: session.clone(),
        path: path.clone(),
        entries: Vec::new(),
        loading: true,
    });
    state.go(Screen::Files);
    let self_id = state.self_id.clone();
    let backend = ctx.backend.clone();
    spawn(ctx, async move {
        let result = async {
            let client = backend.client_for(&device, &self_id).await?;
            match unary(
                &client,
                Req::AgentFiles(v1::AgentFilesRequest {
                    session: session.clone(),
                    path,
                }),
            )
            .await?
            {
                Resp::FileList(list) => Ok(list),
                _ => Err(unexpected()),
            }
        }
        .await;
        Msg::Files {
            revision,
            device,
            session,
            result,
        }
    });
}

/// Bytes of a file the core fetches for the shell to show.
pub(super) const FILE_VIEW_MAX: u64 = 512 * 1024;

pub(super) fn session_file_link(cwd: &str, link: &str) -> Result<String, &'static str> {
    if link.starts_with("muster-delivered:") {
        return muster_agent::claude_cards::delivered_key(link)
            .map(|_| link.to_owned())
            .ok_or(text(k::files::INVALID_DELIVERED_LINK));
    }
    // The session can live on a different OS. Work with its path components
    // without converting through the viewing machine's filesystem.
    let drive_path = |p: &str| {
        let b = p.as_bytes();
        b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'/' | b'\\')
    };
    let verbatim = cwd.strip_prefix(r"\\?\");
    let cwd = verbatim.unwrap_or(cwd);
    let unc = verbatim
        .and_then(|p| p.strip_prefix(r"UNC\"))
        .or_else(|| cwd.strip_prefix(r"\\"))
        .or_else(|| cwd.strip_prefix("//"));
    let windows = unc.is_some() || drive_path(cwd);
    let mut base = url::Url::parse("file:///").expect("static file URL");
    let directory = if let Some(unc) = unc {
        let (host, rest) = unc
            .split_once(['/', '\\'])
            .ok_or(text(k::files::DIRECTORY_UNAVAILABLE))?;
        if host.is_empty()
            || rest
                .split(['/', '\\'])
                .next()
                .unwrap_or_default()
                .is_empty()
        {
            return Err(text(k::files::DIRECTORY_UNAVAILABLE));
        }
        base.set_host(Some(host))
            .map_err(|_| text(k::files::INVALID_HOST))?;
        rest.replace('\\', "/")
    } else if windows {
        cwd.replace('\\', "/")
    } else if cwd.starts_with('/') {
        cwd.to_owned()
    } else {
        return Err(text(k::files::DIRECTORY_UNAVAILABLE));
    };
    let mut root = Vec::new();
    for part in directory.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if root.len() <= usize::from(windows) {
                    return Err(text(k::files::INVALID_DIRECTORY));
                }
                root.pop();
            }
            _ => root.push(part),
        }
    }
    base.path_segments_mut()
        .expect("file URL has a path")
        .clear()
        .extend(&root)
        .push("");
    let url = if windows && drive_path(link) {
        base.join(&format!("file:///{}", link.replace('\\', "/")))
    } else {
        base.join(link)
    }
    .map_err(|_| text(k::files::INVALID_LINK))?;
    if url.scheme() != "file" || url.host_str() != base.host_str() {
        return Err(text(k::files::UNSUPPORTED_LINK));
    }
    let parts: Vec<_> = url
        .path_segments()
        .ok_or(text(k::files::INVALID_LINK))?
        .filter(|part| !part.is_empty())
        .map(|part| {
            percent_encoding::percent_decode_str(part)
                .decode_utf8()
                .map_err(|_| text(k::files::INVALID_LINK))
        })
        .collect::<Result<_, _>>()?;
    if parts.len() < root.len()
        || !root.iter().zip(&parts).enumerate().all(|(i, (a, b))| {
            if windows && unc.is_none() && i == 0 {
                a.eq_ignore_ascii_case(b)
            } else {
                *a == b.as_ref()
            }
        })
    {
        return Err(text(k::files::OUTSIDE_DIRECTORY));
    }
    let rel = &parts[root.len()..];
    if rel.is_empty() {
        return Err(text(k::files::SELECT_FILE));
    }
    if rel.iter().any(|p| {
        p == "." || p == ".." || p.contains(['/', '\0']) || (windows && p.contains(['\\', ':']))
    }) {
        return Err(text(k::files::INVALID_LINK));
    }
    Ok(rel.join("/"))
}

pub(super) fn open_change(state: &mut State, request: app::OpenChange) {
    let Some(chat) = &state.chat else {
        return;
    };
    let Some(change) = chat
        .messages
        .iter()
        .find(|m| m.id == request.summary_id && m.kind == "turn_summary")
        .and_then(|m| m.usage.as_ref())
        .and_then(|u| u.changes.iter().find(|c| c.path == request.path))
    else {
        state.toast(t!(files::CHANGE_NOT_LOADED), true);
        return;
    };
    state.file = Some(app::FileView {
        device_id: chat.device.clone(),
        session: chat.session.id.clone(),
        path: change.path.clone(),
        content: change.diff.as_bytes().to_vec(),
        truncated: change.truncated,
        is_diff: true,
        current_path: change.open_path.clone(),
        error: if change.diff.is_empty() {
            t!(files::NO_DIFF)
        } else {
            String::new()
        },
        ..Default::default()
    });
    state.go(Screen::File);
}

pub(super) fn open_file(state: &mut State, ctx: &Ctx, path: String) {
    let Some((device, session)) = chat_target(state) else {
        return;
    };
    state.file_revision += 1;
    let revision = state.file_revision;
    state.file = Some(app::FileView {
        device_id: device.clone(),
        session: session.clone(),
        path: path.clone(),
        content: Vec::new(),
        truncated: false,
        loading: true,
        ..Default::default()
    });
    state.go(Screen::File);
    let self_id = state.self_id.clone();
    let backend = ctx.backend.clone();
    spawn(ctx, async move {
        let result = async {
            let client = backend.client_for(&device, &self_id).await?;
            match unary(
                &client,
                Req::AgentFile(v1::AgentFileRequest {
                    session: session.clone(),
                    path: path.clone(),
                    max_bytes: FILE_VIEW_MAX,
                }),
            )
            .await?
            {
                Resp::FileContent(content) => Ok(content),
                _ => Err(unexpected()),
            }
        }
        .await;
        Msg::File {
            revision,
            device,
            session,
            path,
            result,
        }
    });
}

pub(super) fn open_git(state: &mut State, ctx: &Ctx, diff_commit: String) {
    let Some((device, session)) = chat_target(state) else {
        return;
    };
    state.git_revision += 1;
    let revision = state.git_revision;
    state.git = Some(app::GitView {
        device_id: device.clone(),
        session: session.clone(),
        commits: Vec::new(),
        diff_commit: diff_commit.clone(),
        diff: String::new(),
        loading: true,
    });
    state.go(Screen::Git);
    let self_id = state.self_id.clone();
    let backend = ctx.backend.clone();
    spawn(ctx, async move {
        let result = async {
            let client = backend.client_for(&device, &self_id).await?;
            match unary(
                &client,
                Req::AgentGit(v1::AgentGitRequest {
                    session: session.clone(),
                    limit: 50,
                    diff_commit,
                }),
            )
            .await?
            {
                Resp::GitLog(log) => Ok(log),
                _ => Err(unexpected()),
            }
        }
        .await;
        Msg::Git {
            revision,
            device,
            session,
            result,
        }
    });
}

pub(super) fn intent_open_file_link(state: &mut State, ctx: &Ctx, o: app::OpenFileLink) {
    let Some(chat) = &state.chat else {
        return;
    };
    match session_file_link(&chat.session.cwd, &o.url) {
        Ok(path) => open_file(state, ctx, path),
        Err(error) => state.toast(error, true),
    }
}

pub(super) fn msg_files(
    state: &mut State,
    revision: u64,
    device: String,
    session: String,
    result: Result<v1::FileList, Error>,
) {
    let Some(files) = &mut state.files else {
        return;
    };
    if files.device_id != device || files.session != session || revision != state.files_revision {
        return;
    }
    files.loading = false;
    match result {
        Ok(list) => {
            files.path = list.path;
            files.entries = list.entries;
        }
        Err(error) => state.toast(format!("files: {error}"), true),
    }
}

pub(super) fn msg_file(
    state: &mut State,
    revision: u64,
    device: String,
    session: String,
    path: String,
    result: Result<v1::FileContent, Error>,
) {
    let Some(file) = &mut state.file else { return };
    if file.device_id != device
        || file.session != session
        || revision != state.file_revision
        || file.path != path
        || file.is_diff
    {
        return;
    }
    file.loading = false;
    match result {
        Ok(content) => {
            file.path = content.path;
            file.content = content.content;
            file.truncated = content.truncated;
        }
        Err(error) => file.error = error.shown(),
    }
}

pub(super) fn msg_git(
    state: &mut State,
    revision: u64,
    device: String,
    session: String,
    result: Result<v1::GitLog, Error>,
) {
    let Some(git) = &mut state.git else { return };
    if git.device_id != device || git.session != session || revision != state.git_revision {
        return;
    }
    git.loading = false;
    match result {
        Ok(log) => {
            git.commits = log.commits;
            git.diff = log.diff;
        }
        Err(error) => state.toast(format!("git: {error}"), true),
    }
}
