//! Per-viewer display language. A system choice follows the current platform
//! locale at launch. It never changes a conversation's translation settings.
use muster_i18n::Locale;
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
};

pub struct Preference {
    dir: PathBuf,
    selected: Option<Locale>,
}

const NAME: &str = "display-language";

impl Preference {
    /// Load after taking the viewer profile lock.
    pub fn load(dir: &Path) -> Self {
        let path = dir.join(NAME);
        let selected = path
            .symlink_metadata()
            .ok()
            .filter(|m| m.is_file() && m.len() <= 16)
            .and_then(|_| std::fs::read_to_string(path).ok())
            .and_then(|tag| Locale::ALL.into_iter().find(|l| l.tag() == tag));
        Self {
            dir: dir.into(),
            selected,
        }
    }

    pub fn selected(&self) -> Option<Locale> {
        self.selected
    }

    pub fn resolve(&self, system: &str) -> Locale {
        self.selected.unwrap_or_else(|| Locale::from_tag(system))
    }

    pub fn save(&mut self, choice: Option<Locale>) -> io::Result<()> {
        let mut temp = tempfile::NamedTempFile::new_in(&self.dir)?;
        temp.write_all(choice.map_or("system", Locale::tag).as_bytes())?;
        temp.persist(self.dir.join(NAME))?;
        self.selected = choice;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_language_round_trips_without_overriding_other_viewers() {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let read = || Preference::load(dir.path());
        let mut pref = read();
        assert_eq!(pref.resolve("zh_CN"), Locale::ZhHans);
        for (choice, system) in [(Locale::En, "zh-Hans"), (Locale::ZhHans, "en-US")] {
            pref.save(Some(choice)).unwrap();
            assert_eq!(read().resolve(system), choice);
            assert_eq!(Preference::load(other.path()).selected(), None);
        }
        pref.save(None).unwrap();
        assert_eq!(read().resolve("fr"), Locale::En);
        assert_eq!(read().resolve("zh-CN"), Locale::ZhHans);
    }

    #[test]
    fn desktop_language_preserves_the_current_choice_on_a_write_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(NAME);
        std::fs::write(&path, "unknown").unwrap();
        let mut pref = Preference::load(dir.path());
        assert_eq!(pref.selected(), None);
        pref.save(Some(Locale::En)).unwrap();
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(pref.save(Some(Locale::ZhHans)).is_err());
        assert_eq!(pref.selected(), Some(Locale::En));
        assert!(path.is_dir());
    }
}
