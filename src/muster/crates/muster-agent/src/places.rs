//! Where a new agent session can run (ADR 0020): the sub-folders of one
//! folder, and the folders the device's own apps already name — Codex
//! projects and Claude environments. Folder names only; nothing inside a
//! folder is read beyond whether it holds `.git`.
use muster_proto::v1;
use std::path::{Path, PathBuf};

/// More sub-folders than any picker needs; the rest is reported as cut off.
pub const MAX_ENTRIES: usize = 500;

/// Whether the device's own file manager leaves the folder out: a leading dot,
/// or on Windows the hidden attribute (`$Recycle.Bin`, `AppData`).
fn hidden(entry: &std::fs::DirEntry, name: &str) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN;
        if entry
            .metadata()
            .is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0)
        {
            return true;
        }
    }
    #[cfg(not(windows))]
    let _ = entry;
    name.starts_with('.')
}

/// The PC's other drives when `folder` is the root of one. Nothing is above a
/// drive, so a picker that starts in the home folder reaches the others here.
/// None is opened: a disconnected network drive would hold up the list.
#[cfg(windows)]
fn other_drives(folder: &Path) -> Vec<v1::DirectoryEntry> {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    if folder.parent().is_some() {
        return Vec::new();
    }
    // DRIVE_REMOVABLE, DRIVE_FIXED, DRIVE_REMOTE and DRIVE_RAMDISK.
    const FOLDERS: [u32; 4] = [2, 3, 4, 6];
    // SAFETY: takes no argument and has no precondition.
    let present = unsafe { GetLogicalDrives() };
    (b'A'..=b'Z')
        .filter(|letter| present & (1 << (letter - b'A')) != 0)
        .map(|letter| format!("{}:\\", char::from(letter)))
        .filter(|root| !folder.as_os_str().eq_ignore_ascii_case(root))
        .filter(|root| {
            let root: Vec<u16> = root.encode_utf16().chain([0]).collect();
            // SAFETY: a NUL-terminated root path that outlives the call.
            FOLDERS.contains(&unsafe { GetDriveTypeW(root.as_ptr()) })
        })
        .map(|root| v1::DirectoryEntry {
            repository: false,
            name: root.clone(),
            path: root,
        })
        .collect()
}

/// The sub-folders of `path` ("" is `home`), sorted by name without regard
/// to case, hidden ones left out. At the root of a Windows drive the other
/// drives follow them.
pub fn list(path: &str, home: Option<&Path>) -> Result<v1::DirectoryList, String> {
    let home_text = home.and_then(Path::to_str).unwrap_or_default().to_owned();
    let requested = if path.trim().is_empty() {
        home.map(Path::to_path_buf)
            .ok_or_else(|| "this device has no home folder".to_owned())?
    } else {
        PathBuf::from(path.trim())
    };
    if !requested.is_absolute() {
        return Err("choose an absolute folder".into());
    }
    let folder =
        crate::local_path::canonicalize(&requested).map_err(|_| "folder unavailable".to_owned())?;
    if !folder.is_dir() {
        return Err("not a folder".into());
    }
    let folder_text = folder
        .to_str()
        .ok_or_else(|| "folder names must be UTF-8".to_owned())?
        .to_owned();
    let mut entries = Vec::new();
    let mut truncated = false;
    let reader = std::fs::read_dir(&folder).map_err(|_| "folder cannot be read".to_owned())?;
    for entry in reader.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if hidden(&entry, &name) {
            continue;
        }
        let child = entry.path();
        // Follows a symbolic link to a folder, as a picker would.
        if !child.is_dir() {
            continue;
        }
        if entries.len() == MAX_ENTRIES {
            truncated = true;
            break;
        }
        let Some(path) = child.to_str().map(str::to_owned) else {
            continue;
        };
        entries.push(v1::DirectoryEntry {
            repository: child.join(".git").exists(),
            name,
            path,
        });
    }
    entries.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    });
    #[cfg(windows)]
    entries.extend(other_drives(&folder));
    Ok(v1::DirectoryList {
        parent: folder
            .parent()
            .and_then(Path::to_str)
            .unwrap_or_default()
            .to_owned(),
        path: folder_text,
        home: home_text,
        entries,
        truncated,
        places: Vec::new(),
        creation_models: Vec::new(),
    })
}

/// Codex projects with one local root, from the app's global state
/// (`local-projects`, as in ADR 0007; read by `codex_global_state`).
pub fn codex_projects(projects: &serde_json::Value) -> Vec<v1::DirectoryPlace> {
    let Some(projects) = projects.as_object() else {
        return Vec::new();
    };
    let mut places: Vec<_> = projects
        .values()
        .filter_map(|project| {
            let name = project["name"].as_str()?.trim();
            let roots = project["rootPaths"].as_array()?;
            let [root] = roots.as_slice() else {
                return None;
            };
            let root = root.as_str()?;
            (!name.is_empty() && Path::new(root).is_absolute()).then(|| v1::DirectoryPlace {
                kind: "project".into(),
                provider: "codex".into(),
                name: name.into(),
                path: crate::local_path::plain_text(root),
            })
        })
        .collect();
    places.sort_by_key(|p| p.name.to_lowercase());
    places
}

/// Local Claude environments, each named for its main folder (ADR 0007),
/// from the app's `ccd-session-presets.json`. "This computer" names none.
pub fn claude_environments(bytes: &[u8]) -> Vec<v1::DirectoryPlace> {
    let Ok(state) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return Vec::new();
    };
    let Some(accounts) = state["byAccount"].as_object() else {
        return Vec::new();
    };
    let mut places: Vec<v1::DirectoryPlace> = Vec::new();
    for preset in accounts
        .values()
        .filter_map(|account| account["presets"].as_array())
        .flatten()
    {
        let target = &preset["target"];
        let (Some(name), Some(cwd)) = (preset["name"].as_str(), target["cwd"].as_str()) else {
            continue;
        };
        let name = name.trim();
        if target["kind"].as_str() != Some("local")
            || name.is_empty()
            || name == "This computer"
            || !Path::new(cwd).is_absolute()
            || places.iter().any(|p| p.name == name && p.path == cwd)
        {
            continue;
        }
        places.push(v1::DirectoryPlace {
            kind: "environment".into(),
            provider: "claude".into(),
            name: name.into(),
            path: cwd.into(),
        });
    }
    places.sort_by_key(|p| p.name.to_lowercase());
    places
}

/// Claude.app's environments, beside its session registry.
const PRESETS: &str = "ccd-session-presets.json";

/// The device's projects and environments, from the apps' own state files.
pub fn known(provider: &str) -> Vec<v1::DirectoryPlace> {
    let mut places = Vec::new();
    if matches!(provider, "" | "codex")
        && let Some(projects) = crate::codex::home()
            .and_then(|home| crate::codex_global_state::global(&home, "local-projects"))
    {
        places.extend(codex_projects(&projects));
    }
    if matches!(provider, "" | "claude")
        && let Some(bytes) = crate::claude::desktop_registry()
            .and_then(|sessions| std::fs::read(sessions.with_file_name(PRESETS)).ok())
    {
        places.extend(claude_environments(&bytes));
    }
    places
}

/// Codex's own local list, projected into the names used by the desktop
/// model submenu. No prompt templates, descriptions or account data leave
/// the device. A missing catalog never prevents a directory refresh.
pub fn creation_models(provider: &str) -> Vec<v1::CreationModel> {
    if provider != "codex" {
        return Vec::new();
    }
    let Some(home) = crate::codex::home() else {
        return Vec::new();
    };
    let path = home.join("models_cache.json");
    if !path
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= 8 << 20)
    {
        return Vec::new();
    }
    use std::io::Read;
    let Ok(file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let mut bytes = Vec::new();
    if file.take(8 << 20).read_to_end(&mut bytes).is_err() {
        return Vec::new();
    }
    codex_models(&bytes)
}

fn codex_models(bytes: &[u8]) -> Vec<v1::CreationModel> {
    let Ok(data) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return Vec::new();
    };
    let mut out = Vec::<v1::CreationModel>::new();
    for item in data["models"].as_array().into_iter().flatten().take(128) {
        let Some(label) = item["display_name"].as_str() else {
            continue;
        };
        let Some(rest) = label.strip_prefix("GPT-") else {
            continue;
        };
        if item["visibility"] != "list"
            || rest.is_empty()
            || label.len() > 80
            || !rest
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b". -".contains(&c))
        {
            continue;
        }
        let name = format!("GPT-{}", rest.replace('-', " "));
        if out.iter().any(|m| m.name == name) {
            continue;
        }
        let mut efforts = Vec::new();
        let levels = item["supported_reasoning_levels"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let ultra = levels.iter().any(|v| v["effort"] == "ultra");
        for level in levels {
            // The desktop Power menu uses different labels from the CLI.
            let text = match level["effort"].as_str() {
                Some("low") => "Light",
                Some("medium") => "Standard",
                Some("high") => "Extended",
                Some("xhigh") => "Extra High",
                Some("ultra") => "Ultra",
                Some("max") if !ultra => "Max",
                _ => continue,
            };
            if !efforts.iter().any(|s| s == text) {
                efforts.push(text.to_owned());
            }
        }
        out.push(v1::CreationModel { name, efforts });
    }
    out
}
#[cfg(test)]
#[test]
fn catalog_contains_only_visible_models_and_desktop_levels() {
    let models=codex_models(br#"{"models":[
      {"display_name":"GPT-8-Example","visibility":"list","supported_reasoning_levels":[{"effort":"medium"},{"effort":"high"},{"effort":"max"},{"effort":"ultra"},{"effort":"persistent"}]},
      {"display_name":"GPT-8 Example","visibility":"list"},
      {"display_name":"GPT-7 Hidden","visibility":"hide"},
      {"display_name":"GPT-7 Other","visibility":"list","supported_reasoning_levels":[{"effort":"low"}]}
    ]}"#);
    assert_eq!(models.len(), 2);
    assert_eq!(models[0].name, "GPT-8 Example");
    assert_eq!(models[0].efforts, ["Standard", "Extended", "Ultra"]);
    assert_eq!(models[1].efforts, ["Light"]);
    assert!(codex_models(b"invalid").is_empty());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listing_names_visible_folders_and_marks_repositories() {
        let root = std::env::temp_dir().join(format!("muster-places-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["beta", "Alpha/.git", ".hidden", "gamma"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        std::fs::write(root.join("file.txt"), b"x").unwrap();
        let listed = list(root.to_str().unwrap(), None).unwrap();
        let names: Vec<_> = listed.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Alpha", "beta", "gamma"]);
        assert!(listed.entries[0].repository && !listed.entries[1].repository);
        assert_eq!(
            listed.entries[1].path,
            crate::local_path::canonicalize(&root)
                .unwrap()
                .join("beta")
                .to_str()
                .unwrap()
        );
        assert!(!listed.truncated);
        assert_eq!(
            listed.path,
            crate::local_path::canonicalize(&root)
                .unwrap()
                .to_str()
                .unwrap()
        );
        assert!(!listed.path.starts_with(r"\\?\"), "{}", listed.path);
        assert!(!listed.parent.is_empty());

        // "" is the home folder; a relative or missing path is refused.
        let home = list(
            "",
            Some(&crate::local_path::canonicalize(root.join("beta")).unwrap()),
        )
        .unwrap();
        assert!(home.path.ends_with("beta") && home.home == home.path);
        assert!(list("relative/path", None).is_err());
        assert!(list(root.join("missing").to_str().unwrap(), None).is_err());
        assert!(list(root.join("file.txt").to_str().unwrap(), None).is_err());
        assert!(list("", None).is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_drive_root_lists_the_other_drives_and_no_hidden_folder() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["shown", "unseen"] {
            std::fs::create_dir(dir.path().join(name)).unwrap();
        }
        let hid = std::process::Command::new("attrib")
            .arg("+h")
            .arg(dir.path().join("unseen"))
            .status()
            .unwrap();
        assert!(hid.success());
        let listed = list(dir.path().to_str().unwrap(), None).unwrap();
        let names: Vec<_> = listed.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["shown"]);

        let system = format!("{}\\", std::env::var("SystemDrive").unwrap());
        let root = list(&system, None).unwrap();
        assert!(root.parent.is_empty());
        assert!(root.entries.iter().any(|e| e.name == "Windows"));
        let drives: Vec<_> = root
            .entries
            .iter()
            .filter(|e| e.name.ends_with('\\'))
            .collect();
        assert!(drives.iter().all(|e| e.name == e.path && e.path != system));
        // Every other letter is a root that a picker can open next.
        assert!(other_drives(Path::new("Z:\\work")).is_empty());
        let free = ('A'..='Z')
            .map(|letter| format!("{letter}:\\"))
            .find(|root| !Path::new(root).exists())
            .unwrap();
        assert!(
            other_drives(Path::new(&free))
                .iter()
                .any(|e| e.path.eq_ignore_ascii_case(&system))
        );
    }

    /// An absolute path where the test runs: `/srv/work` here, `C:\srv\work`
    /// on Windows, where a path without a drive is not absolute.
    fn absolute(path: &str) -> String {
        if cfg!(windows) {
            format!("C:{}", path.replace('/', r"\"))
        } else {
            path.to_owned()
        }
    }

    #[test]
    fn codex_projects_need_one_absolute_root() {
        let (work, alpha) = (absolute("/srv/work"), absolute("/srv/alpha"));
        let state = serde_json::json!({"local-projects":{
            "1":{"name":"Work","rootPaths":[work]},
            "2":{"name":"Two","rootPaths":[absolute("/a"), absolute("/b")]},
            "3":{"name":"rel","rootPaths":["x"]},
            "4":{"name":"alpha","rootPaths":[alpha]}}});
        for backend in crate::codex_global_state::fixture::Backend::ALL {
            let home = tempfile::tempdir().unwrap();
            backend.write(home.path(), &state);
            let projects =
                crate::codex_global_state::global(home.path(), "local-projects").unwrap();
            let places = codex_projects(&projects);
            let names: Vec<_> = places
                .iter()
                .map(|p| (p.name.as_str(), p.path.as_str()))
                .collect();
            assert_eq!(names, [("alpha", alpha.as_str()), ("Work", work.as_str())]);
            assert!(
                places
                    .iter()
                    .all(|p| p.kind == "project" && p.provider == "codex")
            );
        }
        assert!(codex_projects(&serde_json::json!("not projects")).is_empty());
    }

    #[test]
    fn claude_environments_are_local_named_main_folders() {
        let (ws, docs) = (absolute("/srv/ws"), absolute("/srv/docs"));
        let state = serde_json::json!({"byAccount":{"a":{"presets":[
            {"name":"WS","target":{"kind":"local","cwd":ws,"additionalFolders":[absolute("/srv/x")]}},
            {"name":"This computer","target":{"kind":"local","cwd":absolute("/srv/home")}},
            {"name":"Remote","target":{"kind":"ssh","cwd":absolute("/srv/remote")}},
            {"name":"WS","target":{"kind":"local","cwd":ws}}]},
            "b":{"presets":[{"name":"Docs","target":{"kind":"local","cwd":docs}}]}}});
        let places = claude_environments(&serde_json::to_vec(&state).unwrap());
        let names: Vec<_> = places
            .iter()
            .map(|p| (p.name.as_str(), p.path.as_str()))
            .collect();
        assert_eq!(names, [("Docs", docs.as_str()), ("WS", ws.as_str())]);
        assert!(
            places
                .iter()
                .all(|p| p.kind == "environment" && p.provider == "claude")
        );
    }
}
