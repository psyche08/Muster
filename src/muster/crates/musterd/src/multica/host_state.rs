//! Host-only Multica bridge state (ADR 0014). What the host executes or trusts
//! for a task, namely the host Multica CLI, the task launchers that carry
//! Multica credentials, desktop session bindings, task pins and CatBoss
//! profiles, lives beside the daemon's Multica configuration and never in a
//! directory the container can write. The `PATH` a forwarded CLI runs with
//! never searches such a directory, and the container is never created or
//! started while one of its bind-mount sources has been replaced with a link.
use super::*;
use std::ffi::{OsStr, OsString};

/// Whether `path` is inside one of `roots`, by its own spelling or by the
/// file it resolves to.
pub(super) fn inside(path: &Path, roots: &[PathBuf]) -> bool {
    let resolved = path.canonicalize().ok();
    roots.iter().any(|root| {
        let canonical = root.canonicalize().ok();
        [Some(path), resolved.as_deref()]
            .into_iter()
            .flatten()
            .any(|p| p.starts_with(root) || canonical.as_ref().is_some_and(|c| p.starts_with(c)))
    })
}

/// A host-only directory beside the Multica configuration `config`: mode
/// 0700, owned by the daemon user, never a link, and outside every root the
/// container can write (`roots`). A data directory chosen around Muster's own
/// state would put it in the container's reach, so the bridge refuses it.
pub(super) fn private_dir(config: &Path, name: &str, roots: &[PathBuf]) -> Result<PathBuf, Error> {
    let dir = config.with_file_name(name);
    if inside(&dir, roots) || config.parent().is_some_and(|parent| inside(parent, roots)) {
        return Err(Error::Unavailable(muster_agent::display!(
            daemon_errors::HOST_STATE_INSIDE_DATA,
            name = name
        )));
    }
    let refused = || {
        Error::Unavailable(muster_agent::display!(
            daemon_errors::HOST_STATE_NOT_PRIVATE,
            name = name
        ))
    };
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&dir).map_err(io)?;
    let metadata = std::fs::symlink_metadata(&dir).map_err(io)?;
    if !metadata.is_dir() {
        return Err(refused());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        // SAFETY: geteuid has no preconditions and cannot fail.
        if metadata.uid() != unsafe { libc::geteuid() } {
            return Err(refused());
        }
        if metadata.permissions().mode() & 0o077 != 0 {
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).map_err(io)?;
        }
    }
    Ok(dir)
}

/// The directory that holds the host Multica CLI. Forwarded CLIs search it
/// first, so `multica` there is the host copy and nothing the task wrote.
pub(super) fn host_bin(config: &Path, roots: &[PathBuf]) -> Result<PathBuf, Error> {
    private_dir(config, "multica-bin", roots)
}

/// The host Multica CLI that task launchers and forwarded CLIs run.
pub(super) fn host_cli(config: &Path, roots: &[PathBuf]) -> Result<PathBuf, Error> {
    Ok(host_bin(config, roots)?.join("multica"))
}

/// Task launchers: each one exports a task's Multica credentials and runs
/// the host CLI, for as long as the task's turn lasts.
pub(super) fn credentials(config: &Path, roots: &[PathBuf]) -> Result<PathBuf, Error> {
    private_dir(config, "multica-credentials", roots)
}

/// Desktop-routed tasks' session bindings, one directory per task. A binding
/// names the native session a task resumes and the directory a new one opens
/// in, so a task must not be able to rewrite it.
pub(super) fn sessions(config: &Path, roots: &[PathBuf]) -> Result<PathBuf, Error> {
    private_dir(config, "multica-sessions", roots)
}

/// Where the Multica installer is downloaded before the host runs it.
pub(super) fn installer(config: &Path, roots: &[PathBuf]) -> Result<PathBuf, Error> {
    Ok(private_dir(config, "multica-installer", roots)?.join("install.sh"))
}

/// The `PATH` a forwarded CLI runs with: the host-only `bin` first, then each
/// `inherited` entry that is absolute and outside every root the container
/// can write. An empty or relative entry is searched from the task's working
/// directory, which the container writes, so it is dropped as well.
#[cfg_attr(not(unix), allow(dead_code))]
pub(super) fn forwarded_path(bin: &Path, inherited: Option<&OsStr>, roots: &[PathBuf]) -> OsString {
    let inherited = inherited
        .map(std::env::split_paths)
        .into_iter()
        .flatten()
        .filter(|entry| entry.is_absolute() && !inside(entry, roots));
    std::env::join_paths(std::iter::once(bin.to_path_buf()).chain(inherited))
        .unwrap_or_else(|_| bin.as_os_str().to_owned())
}

/// Refuse to create or start the container while a bind-mount source inside
/// its data root is anything but a plain directory. The container writes the
/// data root and can replace `config` or `workspaces` with a link, and Apple
/// `container` mounts whatever a source resolves to when the container is
/// created or started. The data root and its shared path (`roots`) may be
/// links the user made; only what lies below them is checked.
pub(super) fn plain_mount_sources<'a>(
    roots: &[PathBuf],
    sources: impl IntoIterator<Item = &'a Path>,
) -> Result<(), Error> {
    let roots: Vec<PathBuf> = roots
        .iter()
        .flat_map(|root| [Some(root.clone()), root.canonicalize().ok()])
        .flatten()
        .collect();
    for source in sources {
        let Some(root) = roots
            .iter()
            .filter(|root| source.starts_with(root))
            .max_by_key(|root| root.components().count())
        else {
            continue;
        };
        let mut path = root.clone();
        for component in source.strip_prefix(root).unwrap_or(source).components() {
            path.push(component);
            let plain = matches!(component, std::path::Component::Normal(_))
                && std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir());
            if !plain {
                return Err(Error::Unavailable(muster_agent::display!(
                    daemon_errors::NOT_PLAIN_DIRECTORY,
                    path = path.display()
                )));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn host_state_is_private_and_never_inside_a_mounted_root() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state");
        std::fs::create_dir_all(&state).unwrap();
        let config = state.join("multica.json");
        let data = dir.path().join("data");
        let roots = [data.clone()];

        let bin = host_bin(&config, &roots).unwrap();
        assert_eq!(bin, state.join("multica-bin"));
        let mode = std::fs::metadata(&bin).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        assert_eq!(host_cli(&config, &roots).unwrap(), bin.join("multica"));

        // A loosened directory is tightened again.
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        host_bin(&config, &roots).unwrap();
        let mode = std::fs::metadata(&bin).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);

        // A link where the store belongs is refused, even to a private
        // directory, and never followed.
        let elsewhere = dir.path().join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink(&elsewhere, state.join("multica-credentials")).unwrap();
        assert!(credentials(&config, &roots).is_err());
        assert_eq!(
            std::fs::metadata(&elsewhere).unwrap().permissions().mode() & 0o777,
            0o755
        );

        // State whose configuration sits inside a mounted root, directly or
        // through a link, is refused and never created.
        for mounted in [state.clone(), dir.path().to_path_buf()] {
            let fresh = mounted.join("fresh-state/multica.json");
            assert!(host_bin(&fresh, std::slice::from_ref(&mounted)).is_err());
            assert!(!fresh.parent().unwrap().exists());
        }
        let linked = dir.path().join("linked-data");
        std::os::unix::fs::symlink(&state, &linked).unwrap();
        assert!(host_bin(&config, &[linked]).is_err());
        // A data root that is the store itself is refused; a sibling whose
        // name only shares a prefix is not inside it.
        assert!(host_bin(&config, &[state.join("multica-bin")]).is_err());
        assert!(host_bin(&config, &[state.join("multica-bin-other")]).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn mount_sources_below_the_data_root_must_be_plain_directories() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let victim = dir.path().join("victim");
        for path in [data.join("workspaces/task"), victim.clone()] {
            std::fs::create_dir_all(&path).unwrap();
        }
        let roots = [data.clone()];
        let config = data.join("config");
        let workspaces = data.join("workspaces");
        let outside = dir.path().join("elsewhere");
        // Missing, so not yet created by install: refused.
        assert!(plain_mount_sources(&roots, [config.as_path()]).is_err());
        std::fs::create_dir_all(&config).unwrap();
        let sources = [
            data.as_path(),
            config.as_path(),
            workspaces.as_path(),
            outside.as_path(),
        ];
        plain_mount_sources(&roots, sources).unwrap();

        // A task replaces `config` with a link to a host directory.
        std::fs::rename(&config, data.join("config-moved")).unwrap();
        std::os::unix::fs::symlink(&victim, &config).unwrap();
        assert!(plain_mount_sources(&roots, sources).is_err());
        std::fs::remove_file(&config).unwrap();
        std::fs::rename(data.join("config-moved"), &config).unwrap();

        // A link deeper down, and a file where a directory belongs, are
        // refused too; so is a source that climbs out with `..`.
        let task = workspaces.join("task");
        std::fs::remove_dir(&task).unwrap();
        std::os::unix::fs::symlink(&victim, &task).unwrap();
        assert!(plain_mount_sources(&roots, [task.as_path()]).is_err());
        std::fs::remove_file(&task).unwrap();
        std::fs::write(&task, "").unwrap();
        assert!(plain_mount_sources(&roots, [task.as_path()]).is_err());
        let climbing = data.join("../victim");
        assert!(plain_mount_sources(&roots, [climbing.as_path()]).is_err());

        // A data root the user reaches through a link of their own is fine.
        let alias = dir.path().join("alias");
        std::os::unix::fs::symlink(&data, &alias).unwrap();
        plain_mount_sources(
            std::slice::from_ref(&alias),
            [alias.join("config").as_path()],
        )
        .unwrap();
        plain_mount_sources(&[alias], [config.as_path()]).unwrap();
    }

    #[test]
    fn forwarded_path_puts_the_host_bin_first_and_drops_container_writable_entries() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let workspaces = dir.path().join("workspaces");
        std::fs::create_dir_all(data.join("bin")).unwrap();
        std::fs::create_dir_all(workspaces.join("task/bin")).unwrap();
        let roots = [data.clone(), workspaces.clone()];
        let bin = dir.path().join("state/multica-bin");
        let system = |path: &str| {
            PathBuf::from(if cfg!(windows) {
                format!("C:{}", path.replace('/', "\\"))
            } else {
                path.into()
            })
        };
        let inherited = std::env::join_paths([
            data.join("bin"),
            system("/usr/bin"),
            PathBuf::from(""),
            PathBuf::from("."),
            PathBuf::from("relative/bin"),
            workspaces.join("task/bin"),
            system("/bin"),
        ])
        .unwrap();
        let path = forwarded_path(&bin, Some(&inherited), &roots);
        assert_eq!(
            std::env::split_paths(&path).collect::<Vec<_>>(),
            [bin.clone(), system("/usr/bin"), system("/bin")]
        );
        assert_eq!(forwarded_path(&bin, None, &roots), bin.as_os_str());
    }
}
