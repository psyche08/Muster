//! Host-only Multica bridge state (ADR 0379). What the host executes or trusts
//! for a task, namely the host Multica CLI, the task launchers that carry
//! Multica credentials, task pins and CatBoss profiles, lives beside the
//! daemon's Multica configuration and never in a directory the container can
//! write. The `PATH` a forwarded CLI runs with never searches such a directory.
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
        return Err(Error::Unavailable(format!(
            "Multica host state {name} would be inside the container's data directory; choose a data directory outside Muster's own"
        )));
    }
    let refused = || {
        Error::Unavailable(format!(
            "Multica host state {name} is not a private directory"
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

/// Where the Multica installer is downloaded before the host runs it.
pub(super) fn installer(config: &Path, roots: &[PathBuf]) -> Result<PathBuf, Error> {
    Ok(private_dir(config, "multica-installer", roots)?.join("install.sh"))
}

/// The `PATH` a forwarded CLI runs with: the host-only `bin` first, then each
/// `inherited` entry that is absolute and outside every root the container
/// can write. An empty or relative entry is searched from the task's working
/// directory, which the container writes, so it is dropped as well.
pub(super) fn forwarded_path(bin: &Path, inherited: Option<&OsStr>, roots: &[PathBuf]) -> OsString {
    let inherited = inherited
        .map(std::env::split_paths)
        .into_iter()
        .flatten()
        .filter(|entry| entry.is_absolute() && !inside(entry, roots));
    std::env::join_paths(std::iter::once(bin.to_path_buf()).chain(inherited))
        .unwrap_or_else(|_| bin.as_os_str().to_owned())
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

    #[test]
    fn forwarded_path_puts_the_host_bin_first_and_drops_container_writable_entries() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let workspaces = dir.path().join("workspaces");
        std::fs::create_dir_all(data.join("bin")).unwrap();
        std::fs::create_dir_all(workspaces.join("task/bin")).unwrap();
        let roots = [data.clone(), workspaces.clone()];
        let bin = dir.path().join("state/multica-bin");
        let inherited = std::env::join_paths([
            data.join("bin"),
            PathBuf::from("/usr/bin"),
            PathBuf::from(""),
            PathBuf::from("."),
            PathBuf::from("relative/bin"),
            workspaces.join("task/bin"),
            PathBuf::from("/bin"),
        ])
        .unwrap();
        let path = forwarded_path(&bin, Some(&inherited), &roots);
        assert_eq!(
            std::env::split_paths(&path).collect::<Vec<_>>(),
            [bin.clone(), "/usr/bin".into(), "/bin".into()]
        );
        assert_eq!(forwarded_path(&bin, None, &roots), bin.as_os_str());
    }
}
