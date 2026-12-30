//! Requester-local desktop preference. A marker outside the evictable view cache
//! records opt-in. If storage cannot be inspected, keep the prompt enabled.
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub(crate) struct Preference {
    path: PathBuf,
    required: bool,
    pub(crate) local_prompt: bool,
}

impl Preference {
    pub(crate) fn load(dir: &Path) -> Self {
        let path = dir.join("require-locked-use-auth");
        let mut preference = Self {
            path,
            required: true,
            local_prompt: false,
        };
        if fs::create_dir_all(dir).is_ok() {
            preference.refresh();
        }
        preference
    }

    pub(crate) fn local(dir: &Path) -> Self {
        Self {
            local_prompt: true,
            ..Self::load(dir)
        }
    }

    /// A second desktop shell can change the preference while this one
    /// is running. Never decide a new lease from the last rendered view.
    pub(crate) fn refresh(&mut self) -> bool {
        // On Windows a non-directory parent can also yield NotFound.
        self.required = !self.path.parent().is_some_and(Path::is_dir)
            || !matches!(fs::symlink_metadata(&self.path), Err(e) if e.kind() == io::ErrorKind::NotFound);
        self.required
    }

    pub(crate) fn required(&self) -> bool {
        self.required
    }

    pub(crate) fn set(&mut self, required: bool) -> io::Result<()> {
        fs::create_dir_all(self.path.parent().expect("preference directory"))?;
        if required {
            match fs::File::create_new(&self.path) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                result => {
                    result?;
                }
            }
        } else {
            match fs::remove_file(&self.path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                result => result?,
            }
        }
        self.required = required;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_viewers_recheck_the_same_marker_and_fail_closed_if_the_directory_disappears() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("desktop");
        let mut signed = Preference::load(&dir);
        let mut viewer = Preference::local(&dir);
        assert!(!viewer.refresh());
        signed.set(true).unwrap();
        assert!(viewer.refresh());
        viewer.set(false).unwrap();
        assert!(!signed.refresh());
        fs::remove_dir(&dir).unwrap();
        assert!(viewer.refresh());
        assert!(!dir.exists());
    }

    #[test]
    fn unreadable_preference_requires_authentication_even_after_a_failed_change() {
        let dir = tempfile::tempdir().unwrap();
        let invalid_parent = dir.path().join("not-a-directory");
        fs::write(&invalid_parent, []).unwrap();
        let mut preference = Preference::load(&invalid_parent);
        assert!(preference.required());
        assert!(preference.set(false).is_err());
        assert!(preference.required());
    }
}
