//! On a Mac, prefer the native CLI shipped with the installed desktop app,
//! which tracks its model support, before potentially stale standalone
//! installations. On Windows a standalone install the user put on PATH or
//! in `~/.local/bin` wins, and the Codex package's copy is the fallback
//! (ADR 0005). Also the PATH a CLI child starts with (ADR 0008).
use std::path::{Path, PathBuf};

pub(crate) fn resolve(agent: &str) -> Option<PathBuf> {
    first_native(candidates(agent, true))
}

/// The standalone CLI in the user's directories, skipping a desktop app's
/// bundled copy: the `codex` a terminal such as Orca's runs (ADR 0014).
pub(crate) fn resolve_standalone(agent: &str) -> Option<PathBuf> {
    first_native(candidates(agent, false))
}

fn candidates(agent: &str, bundled: bool) -> Vec<PathBuf> {
    let home = std::env::home_dir();
    let apps = if bundled {
        app_bundled(agent, home.as_deref())
    } else {
        Vec::new()
    };
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| {
            std::env::split_paths(&p)
                .filter(|p| p.is_absolute())
                .collect()
        })
        .unwrap_or_default();
    dirs.extend(user_dirs(home.as_deref(), None));
    ordered(apps, dirs, &executable(agent), APP_COPY_FIRST)
}

/// Whether the desktop app's own copy outranks the user's directories. A
/// Mac's ChatGPT app ships the CLI that tracks its model support, so it
/// comes first. The Windows package's copy comes last: a `codex.exe` the
/// user installed on PATH or in `~/.local/bin` is their explicit choice,
/// and the package's copy is trusted no more than those (ADR 0005).
const APP_COPY_FIRST: bool = !cfg!(windows);

/// `name` in each directory, in order, with the desktop app's own copies
/// before them when `apps_first`, else after them.
fn ordered(apps: Vec<PathBuf>, dirs: Vec<PathBuf>, name: &str, apps_first: bool) -> Vec<PathBuf> {
    let dirs = dirs.into_iter().map(|dir| dir.join(name));
    if apps_first {
        apps.into_iter().chain(dirs).collect()
    } else {
        dirs.chain(apps).collect()
    }
}

fn executable(agent: &str) -> String {
    if cfg!(windows) {
        format!("{agent}.exe")
    } else {
        agent.into()
    }
}

/// The package family of the official Codex desktop app on Windows, the one
/// muster-platform's provider check accepts for it. The family names a
/// package, not a signature: its publisher id is a hash of the manifest's
/// Publisher string, not of a certificate, so a sideloaded or Developer
/// Mode package registered by the user could carry it. Its install
/// directory is therefore trusted as much as PATH and `~/.local/bin`, which
/// a process running as the user can also change, and no more
/// ([`APP_COPY_FIRST`]).
#[cfg_attr(not(windows), allow(dead_code))]
const CODEX_PACKAGE_FAMILY: &str = "OpenAI.Codex_2p2nqsd0c76g0";

/// The Codex CLI the installed desktop app ships, where this platform has
/// one. On Windows the Codex package carries `codex.exe` but registers no
/// `codex` execution alias, and an alias is a reparse point whose PE header
/// [`native_executable`] cannot read anyway, so the package's own copy is
/// found through the package API (ADR 0005). Every caller of [`resolve`]
/// gets it when no other `codex.exe` is found: Muster-run CLI sessions, side
/// chat and composer predictions.
pub(crate) fn app_bundled(agent: &str, home: Option<&Path>) -> Vec<PathBuf> {
    if agent != "codex" {
        return Vec::new();
    }
    #[cfg(windows)]
    {
        let _ = home;
        packaged_codex(&package::install_dirs(CODEX_PACKAGE_FAMILY))
    }
    #[cfg(not(windows))]
    {
        if !cfg!(target_os = "macos") {
            return Vec::new();
        }
        let mut roots = vec![PathBuf::from("/Applications")];
        roots.extend(home.map(|home| home.join("Applications")));
        roots
            .into_iter()
            .map(|root| {
                root.join(
                    "ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex",
                )
            })
            .collect()
    }
}

/// The CLI inside each of a package's registered install directories:
/// `app\resources\codex.exe`, kept only when it exists and, with links
/// resolved, still lies inside that directory. A directory the package API
/// did not name never yields a candidate, so a copy elsewhere cannot pass
/// for the package's.
#[cfg_attr(not(windows), allow(dead_code))]
fn packaged_codex(install_dirs: &[PathBuf]) -> Vec<PathBuf> {
    install_dirs
        .iter()
        .filter(|dir| dir.is_absolute())
        .map(|dir| {
            (
                dir,
                dir.join("app").join("resources").join(executable("codex")),
            )
        })
        .filter(|(dir, path)| inside(path, dir))
        .map(|(_, path)| path)
        .collect()
}

/// Whether `path`, with links resolved, lies strictly inside `dir`,
/// compared component by component and ignoring ASCII case as Windows
/// paths do. A path or directory that does not resolve is not inside.
#[cfg_attr(not(windows), allow(dead_code))]
fn inside(path: &Path, dir: &Path) -> bool {
    match (path.canonicalize(), dir.canonicalize()) {
        (Ok(path), Ok(dir)) => within(&path, &dir),
        _ => false,
    }
}

/// [`inside`] for paths already resolved.
#[cfg_attr(not(windows), allow(dead_code))]
fn within(path: &Path, dir: &Path) -> bool {
    let parts = |p: &Path| -> Vec<String> {
        p.components()
            .map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase())
            .collect()
    };
    let (path, dir) = (parts(path), parts(dir));
    path.len() > dir.len() && path.starts_with(&dir)
}

/// The registered install directories of a package family for the current
/// user, read through the packaging API, which needs no package identity of
/// the caller's own.
#[cfg(windows)]
mod package {
    use std::os::windows::ffi::OsStringExt;
    use std::path::PathBuf;
    use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS};
    use windows_sys::Win32::Storage::Packaging::Appx::{
        GetPackagePathByFullName, GetPackagesByPackageFamily,
    };

    pub(super) fn install_dirs(family: &str) -> Vec<PathBuf> {
        let family: Vec<u16> = family.encode_utf16().chain([0]).collect();
        let (mut count, mut length) = (0u32, 0u32);
        // The first call sizes the name array and its string buffer.
        let sized = unsafe {
            GetPackagesByPackageFamily(
                family.as_ptr(),
                &mut count,
                std::ptr::null_mut(),
                &mut length,
                std::ptr::null_mut(),
            )
        };
        if sized != ERROR_INSUFFICIENT_BUFFER || count == 0 || length == 0 {
            return Vec::new();
        }
        let mut names = vec![std::ptr::null_mut::<u16>(); count as usize];
        let mut buffer = vec![0u16; length as usize];
        let read = unsafe {
            GetPackagesByPackageFamily(
                family.as_ptr(),
                &mut count,
                names.as_mut_ptr(),
                &mut length,
                buffer.as_mut_ptr(),
            )
        };
        if read != ERROR_SUCCESS {
            return Vec::new();
        }
        names.truncate(count as usize);
        // The names point into `buffer`, which outlives these reads.
        names.into_iter().filter_map(|name| path_of(name)).collect()
    }

    fn path_of(full_name: *const u16) -> Option<PathBuf> {
        let mut length = 0u32;
        let sized =
            unsafe { GetPackagePathByFullName(full_name, &mut length, std::ptr::null_mut()) };
        if sized != ERROR_INSUFFICIENT_BUFFER || length < 2 {
            return None;
        }
        let mut path = vec![0u16; length as usize];
        if unsafe { GetPackagePathByFullName(full_name, &mut length, path.as_mut_ptr()) }
            != ERROR_SUCCESS
        {
            return None;
        }
        // The length counts the terminating NUL.
        path.truncate(length.saturating_sub(1) as usize);
        Some(PathBuf::from(std::ffi::OsString::from_wide(&path)))
    }
}

/// The directories a login shell has and a launchd daemon's PATH
/// (`/usr/bin:/bin:/usr/sbin:/sbin`) lacks, in the order a shell puts them:
/// the current nvm Node, the user's own, then Homebrew's. Windows has no
/// Homebrew or `/usr/local`: there those paths would name folders under the
/// drive root, which any local account may create, so they are no
/// candidates (ADR 0005).
fn user_dirs(home: Option<&Path>, nvm: Option<&str>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = home {
        if let Some(version) = nvm {
            dirs.push(home.join(".nvm/versions/node").join(version).join("bin"));
        }
        dirs.push(home.join(".local/bin"));
    }
    if !cfg!(windows) {
        dirs.extend([
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/usr/local/bin"),
        ]);
    }
    dirs
}

/// The PATH a CLI child starts with, or `None` to leave it the daemon's.
/// [`resolve`] finds the CLI in the user's directories, but the child
/// inherits the daemon's PATH, which under launchd holds only the system
/// directories: the session could not run Homebrew's tools, the user's own
/// or an nvm Node. Those of [`user_dirs`] that exist and are missing from
/// `inherited` go in front, in that order. `inherited` follows unchanged, so
/// a PATH someone set on purpose is only added to, never reordered.
#[cfg(unix)]
pub(crate) fn child_path(
    inherited: Option<&std::ffi::OsStr>,
    home: Option<&Path>,
    nvm: Option<&str>,
) -> Option<std::ffi::OsString> {
    prepend_missing(inherited, user_dirs(home, nvm))
}

#[cfg(unix)]
fn prepend_missing(
    inherited: Option<&std::ffi::OsStr>,
    candidates: Vec<PathBuf>,
) -> Option<std::ffi::OsString> {
    let have: Vec<PathBuf> = inherited
        .map(|p| std::env::split_paths(p).collect())
        .unwrap_or_default();
    let mut dirs: Vec<PathBuf> = candidates
        .into_iter()
        .filter(|dir| dir.is_dir() && !have.contains(dir))
        .collect();
    if dirs.is_empty() {
        return None;
    }
    dirs.extend(have);
    std::env::join_paths(dirs).ok()
}

/// How long `nvm current` may take. Sourcing nvm takes a fraction of a
/// second; a child is not held back longer than this for its Node.
#[cfg(unix)]
const NVM_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// The version `nvm current` names in a fresh shell, such as `v22.11.0`,
/// when nvm is installed at `~/.nvm`. `None` without nvm, when it names no
/// installed version (`none`, `system`), or when it does not answer in time.
/// nvm is a shell function, so this runs a shell: a fixed script with no
/// caller input, in the home directory, with stdin and stderr closed.
#[cfg(unix)]
pub(crate) async fn nvm_current(home: &Path) -> Option<String> {
    use std::process::Stdio;
    let dir = home.join(".nvm");
    if !dir.join("nvm.sh").is_file() {
        return None;
    }
    let mut cmd = tokio::process::Command::new("/bin/bash");
    cmd.args(["-c", r#". "$NVM_DIR/nvm.sh" >/dev/null 2>&1; nvm current"#])
        .env("NVM_DIR", &dir)
        .current_dir(home)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(NVM_TIMEOUT, cmd.output())
        .await
        .ok()?
        .ok()?;
    node_version(&String::from_utf8_lossy(&output.stdout))
}

/// `v` and dot-separated numbers, nothing else: what goes into the path is
/// a version nvm installs under `versions/node/`, never a path of its own.
#[cfg(unix)]
fn node_version(output: &str) -> Option<String> {
    let version = output.trim();
    let numbers = version.strip_prefix('v')?;
    let valid = version.len() <= 32
        && numbers
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()));
    valid.then(|| version.to_owned())
}

/// `agent` in the directories [`resolve_standalone`] searches, as any
/// executable file: a provider CLI that ships as a launcher script, such as
/// Antigravity's Homebrew `agy`, runs only to answer a quota probe
/// (ADR 0013).
pub(crate) fn resolve_executable(agent: &str) -> Option<PathBuf> {
    candidates(agent, false).into_iter().find(|path| {
        path.metadata().is_ok_and(|m| {
            #[cfg(unix)]
            let runnable = {
                use std::os::unix::fs::PermissionsExt;
                m.permissions().mode() & 0o111 != 0
            };
            #[cfg(not(unix))]
            let runnable = true;
            m.is_file() && runnable
        })
    })
}

fn first_native(candidates: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    candidates.into_iter().find(|path| native_executable(path))
}

/// An executable Mach-O, ELF or PE file. Scripts and Node wrappers are not:
/// they need an interpreter the daemon's PATH may not resolve.
pub(crate) fn native_executable(path: &Path) -> bool {
    use std::io::Read;
    let Ok(metadata) = path.metadata() else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 == 0 {
            return false;
        }
    }
    let mut magic = [0; 4];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut magic))
        .is_ok()
        && (magic == *b"\x7fELF"
            || matches!(
                magic,
                [0xcf, 0xfa, 0xed, 0xfe] | [0xfe, 0xed, 0xfa, 0xcf] | [0xca, 0xfe, 0xba, 0xbe]
            )
            || magic[..2] == *b"MZ")
}

#[cfg(test)]
mod candidate_tests {
    use super::*;

    /// On a Mac the desktop app's own copy is tried first, then each PATH
    /// and user directory in order. On Windows the package's copy is tried
    /// last, so a standalone install on PATH or in `~/.local/bin` wins. The
    /// standalone lookup skips the app's copy.
    #[test]
    fn the_desktop_apps_copy_comes_first_on_a_mac_and_last_on_windows() {
        let app = PathBuf::from("/packages/example/app/resources/codex");
        let dirs = vec![PathBuf::from("/first"), PathBuf::from("/second")];
        let (first, second) = (
            PathBuf::from("/first/codex"),
            PathBuf::from("/second/codex"),
        );
        assert_eq!(
            ordered(vec![app.clone()], dirs.clone(), "codex", true),
            [app.clone(), first.clone(), second.clone()]
        );
        assert_eq!(
            ordered(vec![app.clone()], dirs, "codex", false),
            [first, second, app]
        );
        assert_eq!(APP_COPY_FIRST, !cfg!(windows));
        assert!(app_bundled("claude", None).is_empty());
        let home = std::env::home_dir();
        let bundled = app_bundled("codex", home.as_deref());
        let all = candidates("codex", true);
        let standalone = candidates("codex", false);
        if APP_COPY_FIRST {
            assert_eq!(all[..bundled.len()], bundled[..]);
            assert_eq!(all[bundled.len()..], standalone[..]);
        } else {
            assert_eq!(all[..standalone.len()], standalone[..]);
            assert_eq!(all[standalone.len()..], bundled[..]);
        }
        assert!(
            standalone
                .iter()
                .all(|p| p.file_name() == Some(executable("codex").as_ref()))
        );
    }

    /// Only a copy at the fixed place inside a directory the package API
    /// named counts; a relative directory, a missing copy and a sibling
    /// directory whose name merely starts the same do not.
    #[test]
    fn only_a_copy_inside_a_registered_package_directory_is_a_candidate() {
        let root = tempfile::tempdir().unwrap();
        let package = root.path().join("OpenAI.Codex_1.0.0.0_x64__2p2nqsd0c76g0");
        let resources = package.join("app").join("resources");
        std::fs::create_dir_all(&resources).unwrap();
        let copy = resources.join(executable("codex"));
        std::fs::write(&copy, b"MZ\x90\x00").unwrap();
        assert_eq!(
            packaged_codex(std::slice::from_ref(&package)),
            std::slice::from_ref(&copy)
        );
        let empty = root.path().join("OpenAI.Codex_2.0.0.0_x64__2p2nqsd0c76g0");
        std::fs::create_dir_all(&empty).unwrap();
        assert!(packaged_codex(&[empty]).is_empty());
        assert!(packaged_codex(&[PathBuf::from("relative/package")]).is_empty());
        let sibling = root
            .path()
            .join("OpenAI.Codex_1.0.0.0_x64__2p2nqsd0c76g0-copy");
        std::fs::create_dir_all(&sibling).unwrap();
        let elsewhere = sibling.join(executable("codex"));
        std::fs::write(&elsewhere, b"MZ\x90\x00").unwrap();
        assert!(!inside(&elsewhere, &package));
        assert!(inside(&copy, &package));
    }

    #[test]
    fn within_compares_whole_components_ignoring_case() {
        let dir = Path::new("/Program Files/WindowsApps/OpenAI.Codex_1_x64__2p2nqsd0c76g0");
        assert!(within(
            Path::new(
                "/program files/windowsapps/openai.codex_1_x64__2p2nqsd0c76g0/app/resources/codex.exe"
            ),
            dir
        ));
        assert!(!within(dir, dir));
        assert!(!within(Path::new("/Program Files/WindowsApps"), dir));
        assert!(!within(
            Path::new("/Program Files/WindowsApps/OpenAI.Codex_1_x64__2p2nqsd0c76g0x/codex.exe"),
            dir
        ));
        assert!(!within(
            Path::new("/Users/example/.local/bin/codex.exe"),
            dir
        ));
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// The package's copy is still held to the native-executable check: a
    /// script there loses to a native copy on the PATH, and a link out of
    /// the package directory is not the package's copy.
    #[test]
    fn a_packaged_copy_must_be_native_and_stay_inside_its_package() {
        let root = tempfile::tempdir().unwrap();
        let package = root.path().join("package");
        let resources = package.join("app/resources");
        std::fs::create_dir_all(&resources).unwrap();
        let copy = resources.join("codex");
        let standalone = root.path().join("standalone");
        std::fs::write(&standalone, b"\xcf\xfa\xed\xfe").unwrap();
        std::fs::write(&copy, b"MZ\x90\x00").unwrap();
        for p in [&copy, &standalone] {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let packaged = packaged_codex(std::slice::from_ref(&package));
        assert_eq!(
            first_native(packaged.iter().cloned().chain([standalone.clone()])),
            Some(copy.clone())
        );
        std::fs::write(&copy, b"#!/bin/sh\n").unwrap();
        assert_eq!(
            first_native(packaged.into_iter().chain([standalone.clone()])),
            Some(standalone.clone())
        );
        std::fs::remove_file(&copy).unwrap();
        std::os::unix::fs::symlink(&standalone, &copy).unwrap();
        assert!(packaged_codex(&[package]).is_empty());
    }
    #[test]
    fn bundled_native_wins_and_invalid_candidates_fall_back_without_node() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("app");
        let standalone = dir.path().join("standalone");
        let wrapper = dir.path().join("wrapper");
        for p in [&app, &standalone] {
            std::fs::write(p, b"\xcf\xfa\xed\xfe").unwrap();
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::fs::write(&wrapper, b"#!/usr/bin/env node\n").unwrap();
        std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            first_native([app.clone(), standalone.clone()]),
            Some(app.clone())
        );
        std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            first_native([app, wrapper.clone(), standalone.clone()]),
            Some(standalone)
        );
        assert_eq!(first_native([wrapper, dir.path().join("missing")]), None);
    }

    #[test]
    #[cfg(windows)]
    fn windows_has_no_drive_root_fallbacks() {
        let home = Path::new(r"C:\Users\example");
        assert_eq!(user_dirs(Some(home), None), [home.join(".local/bin")]);
    }

    #[test]
    #[cfg(not(windows))]
    fn user_directories_follow_a_login_shells_order() {
        let home = Path::new("/home/example");
        assert_eq!(
            user_dirs(Some(home), Some("v22.11.0")),
            [
                "/home/example/.nvm/versions/node/v22.11.0/bin",
                "/home/example/.local/bin",
                "/opt/homebrew/bin",
                "/usr/local/bin",
            ]
            .map(PathBuf::from)
        );
        assert_eq!(
            user_dirs(Some(home), None),
            [
                "/home/example/.local/bin",
                "/opt/homebrew/bin",
                "/usr/local/bin"
            ]
            .map(PathBuf::from)
        );
    }

    #[test]
    fn missing_directories_go_in_front_and_the_inherited_path_keeps_its_order() {
        let dir = tempfile::tempdir().unwrap();
        let [node, local, brew] = ["node", "local", "brew"].map(|name| {
            let path = dir.path().join(name);
            std::fs::create_dir(&path).unwrap();
            path
        });
        let absent = dir.path().join("absent");
        let inherited = std::env::join_paths([brew.as_path(), Path::new("/usr/bin")]).unwrap();
        let path = prepend_missing(
            Some(&inherited),
            vec![node.clone(), local.clone(), absent, brew.clone()],
        )
        .unwrap();
        // The one already there stays where it was; the absent one is left out.
        assert_eq!(
            std::env::split_paths(&path).collect::<Vec<_>>(),
            vec![node, local, brew.clone(), PathBuf::from("/usr/bin")]
        );
        // Nothing to add leaves the daemon's PATH as it is.
        assert_eq!(prepend_missing(Some(&inherited), vec![brew]), None);
        // A daemon without a PATH still gets the user's directories.
        assert!(prepend_missing(None, vec![dir.path().to_owned()]).is_some());
    }

    #[test]
    fn only_a_plain_node_version_names_a_directory() {
        assert_eq!(node_version("v22.11.0\n").as_deref(), Some("v22.11.0"));
        assert_eq!(node_version("v20").as_deref(), Some("v20"));
        for output in [
            "",
            "none",
            "system",
            "N/A",
            "v",
            "v1..2",
            "22.11.0",
            "v22.11.0/../x",
            "v22 v20",
            "iojs-v3.3.1",
        ] {
            assert_eq!(node_version(output), None, "{output:?}");
        }
    }

    fn nvm_home(script: &str) -> tempfile::TempDir {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir(home.path().join(".nvm")).unwrap();
        std::fs::write(home.path().join(".nvm/nvm.sh"), script).unwrap();
        home
    }

    #[tokio::test]
    async fn nvm_current_is_asked_of_nvm_itself() {
        // nvm.sh defines the function; Muster only sources it and asks. The
        // script also checks it was given its own directory and the home.
        let home = nvm_home(
            r#"nvm() { [ "$1" = current ] && [ -f "$NVM_DIR/nvm.sh" ] && [ -f .nvm/nvm.sh ] && echo v20.11.1; }
echo sourcing prints nothing that counts"#,
        );
        assert_eq!(nvm_current(home.path()).await.as_deref(), Some("v20.11.1"));
        let system = nvm_home("nvm() { echo system; }");
        assert_eq!(nvm_current(system.path()).await, None);
        let without = tempfile::tempdir().unwrap();
        assert_eq!(nvm_current(without.path()).await, None);
    }
}
