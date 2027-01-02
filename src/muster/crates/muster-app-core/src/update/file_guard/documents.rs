//! Standalone policy authoring (ADR 0023). A document never gains
//! extension authority, including after a refresh or a late OS callback.
use super::{Action, FileGuard, POLICY_EXPORT_FILE};
use muster_i18n::t;
use std::{
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

const LIMIT: u64 = 16 * 1024 * 1024;

impl FileGuard {
    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn documents() -> Self {
        Self {
            saved_document: Some(Vec::new()),
            ..Default::default()
        }
    }

    pub(crate) fn has_unsaved_document(&self) -> bool {
        self.saved_document.is_some() && (self.dirty || self.editor.is_some())
    }

    pub(super) fn document_action(&self, action: Action) -> bool {
        match action {
            Action::Refresh => true,
            Action::Edit
            | Action::Import
            | Action::Remove
            | Action::Discard
            | Action::ExportPolicy => self.editor.is_none(),
            Action::SaveRule | Action::CancelEdit => self.editor.is_some(),
            _ => false,
        }
    }
}

/// Empty data means "import the local MSanta file" on the wire. A file
/// picker must never produce it, even after a concurrent truncate.
pub fn read_policy_document(path: &Path) -> io::Result<Vec<u8>> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, t!(file_guard::DOCUMENT_INPUT));
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > LIMIT {
        return Err(invalid());
    }
    let mut data = vec![];
    file.take(LIMIT + 1).read_to_end(&mut data)?;
    if data.is_empty() || data.len() as u64 > LIMIT {
        return Err(invalid());
    }
    Ok(data)
}

fn folder() -> io::Result<PathBuf> {
    std::env::home_dir()
        .map(|home| home.join("Downloads"))
        .ok_or(io::ErrorKind::NotFound.into())
}

/// Only this folder can open in Finder via a viewer OpenUrl effect.
#[cfg(target_os = "macos")]
pub fn is_policy_export_folder(url: &str) -> bool {
    folder().is_ok_and(|p| super::file_url(&p) == url)
}

pub(super) fn export_to_downloads(rules: &[u8]) -> io::Result<PathBuf> {
    export(&folder()?, rules)
}

fn export(folder: &Path, rules: &[u8]) -> io::Result<PathBuf> {
    // Never overwrite a policy the owner exported from the signed app.
    let mut temporary = tempfile::NamedTempFile::new_in(folder)?;
    temporary.write_all(rules)?;
    temporary.as_file().sync_all()?;
    for n in 1..=1000 {
        let path = if n == 1 {
            folder.join(POLICY_EXPORT_FILE)
        } else {
            let stem = POLICY_EXPORT_FILE.trim_end_matches(".json");
            folder.join(format!("{stem} ({n}).json"))
        };
        match temporary.persist_noclobber(&path) {
            Ok(_) => return Ok(path),
            Err(err) if err.error.kind() == io::ErrorKind::AlreadyExists => temporary = err.file,
            Err(err) => return Err(err.error),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_or_special_input_never_selects_the_local_policy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("draft");
        let file = std::fs::File::create(&path).unwrap();
        assert!(read_policy_document(&path).is_err());
        assert!(read_policy_document(dir.path()).is_err());
        file.set_len(LIMIT + 1).unwrap();
        assert!(read_policy_document(&path).is_err());
    }

    #[test]
    fn private_exports_preserve_existing_documents_and_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let first = export(dir.path(), b"initial").unwrap();
        let second = export(dir.path(), b"revised").unwrap();
        assert_eq!(read_policy_document(&first).unwrap(), b"initial");
        assert_eq!(read_policy_document(&second).unwrap(), b"revised");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                second.metadata().unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }
}
