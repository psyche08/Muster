//! Codex desktop can route a local project directly while its old selection
//! stays null or points at the previous local project. The route and live form are still required (ADR 0007).
use super::codex_sidebar_project;
use crate::codex_global_state::{self as state, Key, Scope};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::path::Path;

const SELECTED: &str = "electron-owner-value:selected-project:";
const MAPPING: &str = "app-server-project-id-by-legacy-project-id-by-host";
const COMPUTER: &str = "new-task-project-by-computer";
const EXECUTION: &str = "new-task-execution-by-account-project";

/// Opaque across the AX boundary. A different owner, project or execution
/// context invalidates the route even if the visible name stays unchanged.
#[derive(Clone, PartialEq, Eq)]
pub struct RoutedProject {
    owner: String,
    context: Context,
    legacy: String,
    id: String,
    name: String,
}

#[derive(Clone, PartialEq, Eq)]
struct Context {
    account: [String; 2],
    previous: Option<String>,
    local_execution: bool,
}

impl RoutedProject {
    /// A previous selection or absent preference never proves execution.
    /// Inspect the live location in the routed window before any write.
    pub fn needs_location(&self) -> bool {
        self.context.previous.is_some() || !self.context.local_execution
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn read(home: &Path, cwd: &Path) -> Option<Self> {
        let host = format!("local:{}", home.to_str()?);
        let global = state::read(
            home,
            Scope::Global,
            &[
                Key::Exact("local-projects"),
                Key::Exact(MAPPING),
                Key::Exact("selected-project"),
                Key::Prefix(SELECTED),
                Key::Prefix("electron-owner-value:app-server-projects-migration-by-host:"),
            ],
        )
        .ok()?;
        let mut owners = global
            .iter()
            .filter_map(|(key, value)| Some((key.strip_prefix(SELECTED)?, value)));
        let (owner, selected) = owners.next()?;
        if owners.next().is_some()
            || owner.is_empty()
            || global.get("selected-project").is_some_and(|s| !s.is_null())
        {
            return None;
        }
        let migration =
            format!("electron-owner-value:app-server-projects-migration-by-host:{owner}");
        if global.get(&migration)?[&host]["projectsMigrated"] != true {
            return None;
        }
        let name = codex_sidebar_project(&serde_json::to_vec(&global).ok()?, cwd)?;
        let (legacy, project) = global
            .get("local-projects")?
            .as_object()?
            .iter()
            .find(|(_, p)| p["name"] == name)?;
        if legacy.is_empty() || project["id"] != *legacy {
            return None;
        }
        let mapping = global.get(MAPPING)?.get(&host)?.as_object()?;
        let id = mapping.get(legacy)?.as_str()?;
        if id.is_empty() || mapping.values().filter(|v| v.as_str() == Some(id)).count() != 1 {
            return None;
        }

        let atoms = state::read(
            home,
            Scope::Owner(owner),
            &[Key::Exact(COMPUTER), Key::Exact(EXECUTION)],
        )
        .ok()?;
        let context = local_context(
            selected,
            atoms.get(COMPUTER)?,
            atoms.get(EXECUTION)?,
            legacy,
        )?;
        // The migrated catalog is authoritative. A stale mapping, second
        // root, or another project with this name cannot certify a route.
        let db = Connection::open_with_flags(
            home.join("state_5.sqlite"),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .ok()?;
        db.busy_timeout(std::time::Duration::from_millis(100))
            .ok()?;
        let valid: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM projects p JOIN project_roots r ON p.id=r.project_id
             WHERE p.id=?1 AND p.name=?2 AND r.path=?3
             AND (SELECT count(*) FROM project_roots WHERE project_id=?1)=1
             AND (SELECT count(*) FROM projects WHERE name=?2)=1)",
                (id, &name, cwd.to_str()?),
                |r| r.get(0),
            )
            .ok()?;
        valid.then(|| Self {
            owner: owner.to_owned(),
            context,
            legacy: legacy.to_owned(),
            id: id.to_owned(),
            name,
        })
    }
}

fn local_context(
    selected: &Value,
    computers: &Value,
    execution: &Value,
    legacy: &str,
) -> Option<Context> {
    // Codex remembers a separate selection for each connected computer.
    // Never infer the local entry from map order, project name or project id.
    let mut identity = None;
    let mut local_selection = None;
    for (key, value) in computers.as_object()? {
        let [account, workspace, host]: [String; 3] = serde_json::from_str(key).ok()?;
        if account.is_empty() || workspace.is_empty() || host.trim().is_empty() {
            return None;
        }
        let pair = [account, workspace];
        if identity.as_ref().is_some_and(|first| first != &pair) {
            return None;
        }
        identity = Some(pair);
        if host == "local" && local_selection.replace(value).is_some() {
            return None;
        }
    }
    let [account, workspace] = identity?;
    let selection = local_selection?;
    let execution = execution.as_object()?;
    let local = |project: &str| {
        let key = serde_json::to_string(&[&account, &workspace, project]).ok()?;
        match execution.get(&key) {
            Some(target) if target["kind"] == "local" => Some(true),
            None => Some(false),
            _ => None,
        }
    };
    let previous = if selected.is_null() && selection.is_null() {
        None
    } else {
        let id = selection.as_str()?;
        if id.is_empty()
            || selected["type"] != "local"
            || selected["projectId"] != id
            || !local(id)?
        {
            return None;
        }
        Some(id.to_owned())
    };
    let local_execution = local(legacy)?;
    if previous.is_none() && !local_execution {
        return None;
    }
    Some(Context {
        account: [account, workspace],
        previous,
        local_execution,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codex_global_state::fixture::write_sqlite;
    use crate::local_path::fixture::absolute;
    use serde_json::json;

    fn fixture() -> (tempfile::TempDir, Value) {
        let dir = tempfile::tempdir().unwrap();
        let host = format!("local:{}", dir.path().display());
        let state = json!({
            "local-projects":{"old":{"id":"old","name":"Example","rootPaths":[absolute("/srv/example")]}},
            "electron-owner-value:selected-project:owner":null,
            "electron-owner-value:app-server-projects-migration-by-host:owner":{&host:{"projectsMigrated":true}},
            MAPPING:{&host:{"old":"new"}},
            "electron-owner-atoms:owner":{
                COMPUTER:{r#"["user","space","local"]"#:null},
                EXECUTION:{r#"["user","space","old"]"# :{"kind":"local"}}
            }
        });
        let db = Connection::open(dir.path().join("state_5.sqlite")).unwrap();
        db.execute_batch(&format!(
            "CREATE TABLE projects(id TEXT,name TEXT);
            CREATE TABLE project_roots(project_id TEXT,path TEXT);
            INSERT INTO projects VALUES('new','Example');
            INSERT INTO project_roots VALUES('new','{}');",
            absolute("/srv/example")
        ))
        .unwrap();
        (dir, state)
    }

    #[test]
    fn local_migration_requires_consistent_owner_and_execution() {
        let (home, base) = fixture();
        let read = |s: &Value| {
            write_sqlite(home.path(), s);
            RoutedProject::read(home.path(), Path::new(&absolute("/srv/example")))
        };
        assert_eq!(read(&base).unwrap().name(), "Example");
        assert!(RoutedProject::read(home.path(), Path::new(&absolute("/other"))).is_none());
        for (key, value) in [
            (
                "selected-project",
                json!({"type":"local","projectId":"old"}),
            ),
            ("electron-owner-value:selected-project:other", Value::Null),
            (
                "electron-owner-value:selected-project:owner",
                json!({"type":"remote"}),
            ),
            (MAPPING, json!({"remote":{"old":"new"}})),
            ("electron-owner-atoms:owner", json!({})),
        ] {
            let mut s = base.clone();
            s[key] = value;
            assert!(read(&s).is_none());
        }
        for (field, value) in [
            (COMPUTER, json!({r#"["user","space","remote"]"#:null})),
            (COMPUTER, json!({r#"["user","space","local"]"#:"other"})),
            (
                COMPUTER,
                json!({r#"["user","space","local"]"#:null,"other":null}),
            ),
            (
                EXECUTION,
                json!({r#"["user","space","old"]"#:{"kind":"worktree"}}),
            ),
            (
                EXECUTION,
                json!({r#"["other","space","old"]"#:{"kind":"local"}}),
            ),
        ] {
            let mut s = base.clone();
            s["electron-owner-atoms:owner"][field] = value;
            assert!(read(&s).is_none());
        }
    }

    #[test]
    fn remote_computer_selections_cannot_choose_or_displace_the_local_project() {
        let (home, mut state) = fixture();
        let read = |s: &Value| {
            write_sqlite(home.path(), s);
            RoutedProject::read(home.path(), Path::new(&absolute("/srv/example")))
        };
        let owner = "electron-owner-atoms:owner";
        let selected = "electron-owner-value:selected-project:owner";
        let local = r#"["user","space","local"]"#;
        let remote = r#"["user","space","another"]"#;
        let original = read(&state).unwrap();
        state[owner][COMPUTER][remote] = json!("remote-project");
        state[owner][EXECUTION][r#"["user","space","remote-project"]"#] = json!({"kind":"remote"});
        assert!(read(&state).unwrap() == original);
        state[owner][COMPUTER][local] = json!("old");
        state[selected] = json!({"type":"local","projectId":"old"});
        assert!(read(&state).unwrap().needs_location());
        for key in [
            r#"["other","space","remote"]"#,
            r#"["user","other","remote"]"#,
            r#"["user","space",""]"#,
            r#"["user", "space", "local"]"#,
        ] {
            let mut ambiguous = state.clone();
            ambiguous[owner][COMPUTER][key] = json!("old");
            assert!(read(&ambiguous).is_none());
        }
        state[owner][COMPUTER][remote] = json!("old");
        state[owner][COMPUTER][local] = json!("different");
        assert!(read(&state).is_none());
        state[owner][COMPUTER]
            .as_object_mut()
            .unwrap()
            .remove(local);
        assert!(read(&state).is_none());
    }

    #[test]
    fn previous_local_selection_requires_live_location_and_is_pinned() {
        let (home, mut state) = fixture();
        let read = |s: &Value| {
            write_sqlite(home.path(), s);
            RoutedProject::read(home.path(), Path::new(&absolute("/srv/example")))
        };
        let current = read(&state).unwrap();
        assert!(!current.needs_location());
        let owner = "electron-owner-atoms:owner";
        let selected = "electron-owner-value:selected-project:owner";
        state[selected] = json!({"type":"local","projectId":"previous"});
        assert!(read(&state).is_none());
        state[owner][COMPUTER] = json!({r#"["user","space","local"]"#:"previous"});
        state[owner][EXECUTION] = json!({r#"["user","space","previous"]"#:{"kind":"local"}});
        let stale = read(&state).unwrap();
        assert!(stale.needs_location() && stale != current);
        let key = r#"["user","space","old"]"#;
        state[owner][EXECUTION][key] = json!({"kind":"local"});
        assert!(read(&state).unwrap() != stale);
        for kind in ["ssh", "cloud", "worktree"] {
            state[owner][EXECUTION][key] = json!({"kind":kind});
            assert!(read(&state).is_none());
        }
        state[owner][EXECUTION][key] = json!({"kind":"local"});
        state[selected]["type"] = json!("remote");
        assert!(read(&state).is_none());
    }

    #[test]
    fn migrated_catalog_must_still_bind_one_exact_project_and_root() {
        let (home, state) = fixture();
        write_sqlite(home.path(), &state);
        let db = Connection::open(home.path().join("state_5.sqlite")).unwrap();
        let read = || RoutedProject::read(home.path(), Path::new(&absolute("/srv/example")));
        assert!(read().is_some());
        for mutation in [
            "UPDATE projects SET id='changed'",
            "UPDATE projects SET name='Renamed'",
            "INSERT INTO projects VALUES('duplicate','Example')",
            &format!(
                "INSERT INTO project_roots VALUES('new','{}')",
                absolute("/srv/extra")
            ),
            &format!(
                "UPDATE project_roots SET path='{}'",
                absolute("/srv/example-other")
            ),
        ] {
            db.execute_batch("BEGIN").unwrap();
            db.execute_batch(mutation).unwrap();
            db.execute_batch("COMMIT").unwrap();
            assert!(read().is_none());
            db.execute_batch(&format!(
                "DELETE FROM projects; DELETE FROM project_roots;
                INSERT INTO projects VALUES('new','Example');
                INSERT INTO project_roots VALUES('new','{}');",
                absolute("/srv/example")
            ))
            .unwrap();
        }
    }
}
