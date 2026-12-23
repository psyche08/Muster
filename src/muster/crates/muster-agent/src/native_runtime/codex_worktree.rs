//! A local Codex project can start the thread in a new managed Git
//! worktree. Its session must keep the real cwd, even after reconciliation.
use crate::codex_global_state::{self as state, Key, Scope};
use std::path::Path;

impl crate::AgentService {
    pub fn codex_project_worktree(&self, project: &Path, thread: &str, cwd: &Path) -> bool {
        self.config
            .codex_home
            .as_deref()
            .is_some_and(|home| matches_project(home, project, thread, cwd) == Some(true))
    }
}

// Read only small, ordinary Git metadata files at the expected locations.
// Never execute Git, follow an external gitdir or inspect repository config.
fn pointer(path: &Path) -> Option<String> {
    let info = path.symlink_metadata().ok()?;
    if !info.is_file() || info.len() > 8192 {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    Some(text.trim_end_matches(['\r', '\n']).to_owned())
}

fn matches_project(home: &Path, project: &Path, thread: &str, cwd: &Path) -> Option<bool> {
    if !crate::viewer::is_uuid(thread)
        || cwd.parent()?.parent()? != home.join("worktrees")
        || !cwd.is_absolute()
        || cwd.canonicalize().ok()? != cwd
        || project.canonicalize().ok()? != project
    {
        return None;
    }
    let link = cwd.join(".git");
    let text = pointer(&link)?;
    let admin = Path::new(text.strip_prefix("gitdir: ")?);
    if admin.parent()? != project.join(".git/worktrees")
        || admin.canonicalize().ok()? != admin
        || pointer(&admin.join("gitdir"))? != link.to_str()?
        || pointer(&admin.join("commondir"))? != "../.."
    {
        return None;
    }
    let state = state::read(
        home,
        Scope::Global,
        &[
            Key::Exact("local-projects"),
            Key::Exact("thread-project-assignments"),
            Key::Exact("thread-project-membership-host-ids"),
            Key::Exact("projectless-thread-ids"),
        ],
    )
    .ok()?;
    let entry = state.get("thread-project-assignments")?.get(thread)?;
    let id = entry["projectId"].as_str()?;
    let registered = state.get("local-projects")?.get(id)?;
    let name = super::codex_sidebar_project(&serde_json::to_vec(&state).ok()?, project)?;
    Some(
        !id.is_empty()
            && registered["id"] == id
            && registered["name"] == name
            && entry["projectKind"] == "local"
            && entry.get("hostId").is_none_or(|host| host == "local")
            && state
                .get("thread-project-membership-host-ids")?
                .get(thread)?
                == "local"
            && !state
                .get("projectless-thread-ids")
                .and_then(|v| v.as_array())
                .is_some_and(|ids| ids.iter().any(|v| v == thread)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codex_global_state::fixture::write_sqlite;
    use serde_json::json;
    use std::fs;

    #[test]
    fn requires_local_thread_assignment_and_reciprocal_git_metadata() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let project = home.join("example");
        let admin = project.join(".git/worktrees/linked");
        let cwd = home.join("worktrees/abcd/example");
        fs::create_dir_all(&admin).unwrap();
        fs::create_dir_all(&cwd).unwrap();
        let link = cwd.join(".git");
        fs::write(&link, format!("gitdir: {}\n", admin.display())).unwrap();
        fs::write(admin.join("gitdir"), format!("{}\n", link.display())).unwrap();
        fs::write(admin.join("commondir"), "../..\n").unwrap();
        let id = "12345678-1234-4567-8901-123456789012";
        let state = json!({
            "local-projects":{"p":{"id":"p","name":"Example","rootPaths":[project]}},
            "thread-project-assignments":{(id):{"projectKind":"local","projectId":"p"}},
            "thread-project-membership-host-ids":{(id):"local"}
        });
        let valid = |data: &serde_json::Value| {
            write_sqlite(&home, data);
            matches_project(&home, &project, id, &cwd) == Some(true)
        };
        assert!(valid(&state));
        let mut other = state.clone();
        other["thread-project-membership-host-ids"][id] = json!("elsewhere");
        assert!(!valid(&other));
        for (key, value) in [
            ("projectKind", "remote"),
            ("hostId", "elsewhere"),
            ("projectId", "other"),
        ] {
            let mut other = state.clone();
            other["thread-project-assignments"][id][key] = json!(value);
            assert!(!valid(&other));
        }
        let mut other = state.clone();
        other["projectless-thread-ids"] = json!([id]);
        assert!(!valid(&other));
        fs::write(admin.join("gitdir"), "another/.git").unwrap();
        assert!(!valid(&state));
        fs::write(link, "gitdir: /some/other/repo").unwrap();
        assert!(!valid(&state));
    }
}
