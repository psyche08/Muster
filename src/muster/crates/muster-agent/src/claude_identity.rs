//! Local desktop/CLI identity mapping. Titles and remote aliases are not keys.
use crate::viewer::is_uuid;
use std::path::Path;

pub fn local_id(id: &str) -> bool {
    is_uuid(id.strip_prefix("local_").unwrap_or(id))
}

pub fn session_from_url(raw: &str) -> Option<String> {
    let url = url::Url::parse(raw).ok()?;
    if url.scheme() != "https" || url.host_str() != Some("claude.ai") {
        return None;
    }
    let id = url.path().strip_prefix("/epitaxy/")?;
    local_id(id).then(|| id.to_ascii_lowercase())
}

/// Why the registry could not prove a mapping this time. None of these
/// says the session does not exist.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unproven {
    /// The read spent its budget. What it parsed is cached, so a later
    /// call goes further.
    Budget,
    /// The registry, a directory or a file in it could not be read.
    Unreadable,
    /// More files than a registry is read for.
    TooMany,
    /// The entry's file is not the JSON object the app writes.
    Malformed,
    /// The entry's file is larger than an entry is read for.
    Oversized,
    /// The entry's file states another session id than its name.
    IdMismatch,
    /// More than one entry carries the id on either side.
    NotUnique,
}

impl Unproven {
    /// The name in log lines, from a fixed vocabulary.
    pub fn name(self) -> &'static str {
        match self {
            Self::Budget => "budget",
            Self::Unreadable => "unreadable",
            Self::TooMany => "too_many",
            Self::Malformed => "malformed",
            Self::Oversized => "oversized",
            Self::IdMismatch => "id_mismatch",
            Self::NotUnique => "not_unique",
        }
    }
}

/// The answer of the registry about one id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lookup {
    /// Exactly one active local entry maps the id, to this one.
    Resolved(String),
    /// The whole registry was read and holds no active local entry for the
    /// id: none at all, an archived one, a remote one or one without a
    /// CLI session.
    Absent,
    Unproven(Unproven),
}

impl Lookup {
    pub fn resolved(self) -> Option<String> {
        match self {
            Self::Resolved(id) => Some(id),
            _ => None,
        }
    }

    /// `resolved`, `absent`, or the reason nothing was proven.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Resolved(_) => "resolved",
            Self::Absent => "absent",
            Self::Unproven(reason) => reason.name(),
        }
    }
}

#[derive(Clone)]
struct Entry {
    desktop: Option<String>,
    cli: Option<String>,
    excluded: bool,
}
type Cached = (std::time::SystemTime, u64, Result<Entry, Unproven>);
static CACHE: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, Cached>>,
> = std::sync::LazyLock::new(Default::default);

/// Whether every write from now on gives a file last written at `modified`
/// another time. Windows stamps files with a clock that moves in ticks of up
/// to 15.6 ms, so an entry read within a tick of its last write may be
/// replaced by one of the same size under the same time.
fn settled(modified: std::time::SystemTime) -> bool {
    !cfg!(windows)
        || modified
            .elapsed()
            .map_or(true, |age| age > std::time::Duration::from_millis(20))
}

/// The fields an entry is read for. Everything else in the file, which
/// runs to hundreds of kilobytes, is skipped without being built.
#[derive(serde::Deserialize)]
struct Raw<'a> {
    #[serde(borrow, default, rename = "sessionId")]
    session: Option<&'a serde_json::value::RawValue>,
    #[serde(borrow, default, rename = "cliSessionId")]
    cli: Option<&'a serde_json::value::RawValue>,
    #[serde(borrow, default, rename = "isArchived")]
    archived: Option<&'a serde_json::value::RawValue>,
    #[serde(borrow, default, rename = "sshConfig")]
    ssh_config: Option<&'a serde_json::value::RawValue>,
    #[serde(borrow, default, rename = "sshRemoteTranscriptPath")]
    ssh_transcript: Option<&'a serde_json::value::RawValue>,
    #[serde(borrow, default, rename = "sshRemoteProcessId")]
    ssh_process: Option<&'a serde_json::value::RawValue>,
}

fn parse(bytes: &[u8]) -> Option<Entry> {
    // A derived struct would also accept an array, field by field.
    if bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
        return None;
    }
    let raw: Raw = serde_json::from_slice(bytes).ok()?;
    let text = |value: Option<&serde_json::value::RawValue>| {
        value.and_then(|v| serde_json::from_str::<String>(v.get()).ok())
    };
    Some(Entry {
        // A session id that is not a string names no file.
        desktop: raw.session.map(|_| text(raw.session).unwrap_or_default()),
        cli: text(raw.cli).filter(|id| is_uuid(id)),
        // A null is skipped as absent.
        excluded: raw.archived.is_some_and(|v| v.get() == "true")
            || raw.ssh_config.is_some()
            || raw.ssh_transcript.is_some()
            || raw.ssh_process.is_some(),
    })
}

/// What one read of the registry established.
pub(crate) struct Registry {
    /// (desktop id, CLI session id) of every active local entry read.
    pub entries: Vec<(String, String)>,
    /// Entries left out because their file proves nothing, by desktop id.
    pub bad: Vec<(String, Unproven)>,
    /// Why the read ended before the whole registry; `entries` and `bad`
    /// are then partial and prove no absence and no uniqueness.
    pub stopped: Option<Unproven>,
}

/// The time one lookup spends on files it has not parsed before. Entries
/// are cached by modification time and size, so only a cold registry or
/// one with many changed files reaches it; that lookup answers
/// `Unproven(Budget)` and the next one continues where it stopped.
fn budget() -> std::time::Duration {
    // A cold registry on a busy desktop can consume the ordinary scan budget
    // before the visible page is mapped. Inspection must finish the same
    // uniqueness proof before falling through to a sidebar press.
    if crate::native_navigation::restore::Navigation::inspection().is_some() {
        std::time::Duration::from_secs(1)
    } else {
        std::time::Duration::from_millis(250)
    }
}

pub(crate) fn registry(root: &Path) -> Registry {
    let started = std::time::Instant::now();
    let budget = budget();
    read(root, &mut || started.elapsed() > budget)
}

/// Reads the registry; `spent` is asked before each file that has to be
/// parsed.
fn read(root: &Path, spent: &mut dyn FnMut() -> bool) -> Registry {
    let mut registry = Registry {
        entries: Vec::new(),
        bad: Vec::new(),
        stopped: None,
    };
    registry.stopped = fill(root, spent, &mut registry).err();
    registry
}

fn fill(
    root: &Path,
    spent: &mut dyn FnMut() -> bool,
    registry: &mut Registry,
) -> Result<(), Unproven> {
    // A directory that cannot be listed may hold any entry.
    fn io<T>(result: std::io::Result<T>) -> Result<T, Unproven> {
        result.map_err(|_| Unproven::Unreadable)
    }
    let mut seen = 0;
    let mut cache = CACHE.lock().unwrap_or_else(|p| p.into_inner());
    let mut present = std::collections::HashSet::new();
    for org in io(std::fs::read_dir(root))? {
        let org = io(org)?;
        if !io(org.file_type())?.is_dir() {
            continue;
        }
        for user in io(std::fs::read_dir(org.path()))? {
            let user = io(user)?;
            if !io(user.file_type())?.is_dir() {
                continue;
            }
            for file in io(std::fs::read_dir(user.path()))? {
                seen += 1;
                if seen > crate::claude::MAX_FILES {
                    return Err(Unproven::TooMany);
                }
                let file = io(file)?;
                let path = file.path();
                if path.extension().is_none_or(|s| s != "json") {
                    continue;
                }
                let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                    continue;
                };
                if !local_id(stem) {
                    continue;
                }
                let id = stem.to_ascii_lowercase();
                // From here a failure is this entry's alone: it is left
                // out and named, and the other sessions keep their proof.
                let entry = (|| {
                    let meta = file.metadata().map_err(|_| Unproven::Unreadable)?;
                    if !meta.is_file() {
                        return Ok(Err(Unproven::Unreadable));
                    }
                    if meta.len() > 4 << 20 {
                        return Ok(Err(Unproven::Oversized));
                    }
                    let Ok(modified) = meta.modified() else {
                        return Ok(Err(Unproven::Unreadable));
                    };
                    let stamp = (modified, meta.len());
                    if let Some((mtime, len, entry)) = cache.get(&path)
                        && (*mtime, *len) == stamp
                    {
                        return Ok(entry.clone());
                    }
                    if spent() {
                        return Err(Unproven::Budget);
                    }
                    let settled = settled(modified);
                    let entry = match std::fs::read(&path) {
                        Ok(bytes) => parse(&bytes).ok_or(Unproven::Malformed),
                        // Not cached: it may be readable a moment later.
                        Err(_) => return Ok(Err(Unproven::Unreadable)),
                    };
                    if settled {
                        cache.insert(path.clone(), (stamp.0, stamp.1, entry.clone()));
                    }
                    Ok(entry)
                })();
                let entry = match entry {
                    Err(Unproven::Unreadable) => Err(Unproven::Unreadable),
                    Err(stop) => return Err(stop),
                    Ok(entry) => entry,
                };
                present.insert(path.clone());
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(reason) => {
                        registry.bad.push((id, reason));
                        continue;
                    }
                };
                if entry.excluded {
                    continue;
                }
                let Some(cli) = entry.cli else {
                    continue;
                };
                if entry
                    .desktop
                    .as_deref()
                    .is_some_and(|stated| stated != stem)
                {
                    registry.bad.push((id, Unproven::IdMismatch));
                    continue;
                }
                registry.entries.push((id, cli.to_ascii_lowercase()));
            }
        }
    }
    cache.retain(|path, _| !path.starts_with(root) || present.contains(path));
    Ok(())
}

/// Every active local entry, when the whole registry was read. Entries
/// whose file proves nothing are left out.
pub(crate) fn mappings(root: &Path) -> Option<Vec<(String, String)>> {
    let registry = registry(root);
    registry.stopped.is_none().then_some(registry.entries)
}

impl Registry {
    /// The CLI session of the desktop session `desktop`.
    ///
    /// A file that proves nothing hides only its own session: the id
    /// asked for is the file's name, so another entry's bad file cannot be
    /// this one's. Uniqueness is proven among the entries that were read.
    fn cli_for(&self, desktop: &str) -> Lookup {
        if !local_id(desktop) {
            return Lookup::Absent;
        }
        if let Some(stop) = self.stopped {
            return Lookup::Unproven(stop);
        }
        if let Some((_, reason)) = self
            .bad
            .iter()
            .find(|(id, _)| id.eq_ignore_ascii_case(desktop))
        {
            return Lookup::Unproven(*reason);
        }
        let mut matches = self
            .entries
            .iter()
            .filter(|(id, _)| id.eq_ignore_ascii_case(desktop));
        let Some((_, cli)) = matches.next() else {
            return Lookup::Absent;
        };
        if matches.next().is_some() || self.entries.iter().filter(|(_, id)| id == cli).count() != 1
        {
            return Lookup::Unproven(Unproven::NotUnique);
        }
        Lookup::Resolved(cli.clone())
    }

    /// The desktop session that runs the CLI session `cli`.
    ///
    /// With no entry for it among those read, a file that proves nothing
    /// may be the one: the answer is then that file's reason, not absence.
    fn desktop_for(&self, cli: &str) -> Lookup {
        if !is_uuid(cli) {
            return Lookup::Absent;
        }
        if let Some(stop) = self.stopped {
            return Lookup::Unproven(stop);
        }
        let mut matches = self
            .entries
            .iter()
            .filter(|(_, id)| id.eq_ignore_ascii_case(cli));
        let Some((desktop, _)) = matches.next() else {
            return match self.bad.first() {
                Some((_, reason)) => Lookup::Unproven(*reason),
                None => Lookup::Absent,
            };
        };
        if matches.next().is_some()
            || self.entries.iter().filter(|(id, _)| id == desktop).count() != 1
        {
            return Lookup::Unproven(Unproven::NotUnique);
        }
        Lookup::Resolved(desktop.clone())
    }
}

/// The CLI session of a desktop session, or why the registry does not
/// prove one.
pub fn lookup_cli(root: &Path, desktop: &str) -> Lookup {
    if !local_id(desktop) {
        return Lookup::Absent;
    }
    registry(root).cli_for(desktop)
}

/// The desktop session of a CLI session, or why the registry does not
/// prove one.
pub fn lookup_desktop(root: &Path, cli: &str) -> Lookup {
    if !is_uuid(cli) {
        return Lookup::Absent;
    }
    registry(root).desktop_for(cli)
}

pub fn desktop_for_cli(root: &Path, cli: &str) -> Option<String> {
    lookup_desktop(root, cli).resolved()
}

pub fn cli_for_desktop(root: &Path, desktop: &str) -> Option<String> {
    lookup_cli(root, desktop).resolved()
}

#[cfg(test)]
mod tests {
    use super::*;
    const CLI: &str = "11111111-1111-4111-8111-111111111111";
    const DESKTOP: &str = "local_22222222-2222-4222-8222-222222222222";
    #[test]
    fn only_local_routes_are_identity_evidence() {
        assert_eq!(
            session_from_url(&format!("https://claude.ai/epitaxy/{DESKTOP}")),
            Some(DESKTOP.into())
        );
        for url in [
            "https://claude.ai/epitaxy/session_example",
            "https://claude.ai/epitaxy/remote_22222222-2222-4222-8222-222222222222",
            "https://example.com/epitaxy/local_22222222-2222-4222-8222-222222222222",
            "https://claude.ai/epitaxy/local_22222222-2222-4222-8222-222222222222/other",
        ] {
            assert_eq!(session_from_url(url), None);
        }
    }
    #[test]
    fn mapping_is_bidirectional_fresh_local_and_unique() {
        let dir = tempfile::tempdir().unwrap();
        let user = dir.path().join("org/user");
        std::fs::create_dir_all(&user).unwrap();
        let file = user.join(format!("{DESKTOP}.json"));
        let mut v =
            serde_json::json!({"sessionId":DESKTOP,"cliSessionId":CLI,"title":"Same title"});
        let write = |v: &serde_json::Value| std::fs::write(&file, v.to_string()).unwrap();
        write(&v);
        assert_eq!(cli_for_desktop(dir.path(), DESKTOP).as_deref(), Some(CLI));
        assert_eq!(desktop_for_cli(dir.path(), CLI).as_deref(), Some(DESKTOP));
        v["title"] = "Renamed".into();
        write(&v);
        assert_eq!(cli_for_desktop(dir.path(), DESKTOP).as_deref(), Some(CLI));
        v["cliSessionId"] = "33333333-3333-4333-8333-333333333333".into();
        write(&v);
        assert_eq!(desktop_for_cli(dir.path(), CLI), None);
        assert_eq!(
            cli_for_desktop(dir.path(), DESKTOP).as_deref(),
            v["cliSessionId"].as_str()
        );
        v["sshConfig"] = serde_json::json!({"host":"example.invalid"});
        write(&v);
        assert_eq!(cli_for_desktop(dir.path(), DESKTOP), None);
        v.as_object_mut().unwrap().remove("sshConfig");
        v["isArchived"] = true.into();
        write(&v);
        assert_eq!(cli_for_desktop(dir.path(), DESKTOP), None);
        v["isArchived"] = false.into();
        write(&v);
        let other = dir.path().join("org/other");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::copy(&file, other.join(format!("{DESKTOP}.json"))).unwrap();
        assert_eq!(cli_for_desktop(dir.path(), DESKTOP), None);
        assert_eq!(
            desktop_for_cli(dir.path(), v["cliSessionId"].as_str().unwrap()),
            None
        );
        assert_eq!(cli_for_desktop(dir.path(), "session_remote"), None);
    }

    const OTHER: &str = "local_44444444-4444-4444-8444-444444444444";
    const OTHER_CLI: &str = "55555555-5555-4555-8555-555555555555";

    fn entry(desktop: &str, cli: &str) -> String {
        // The bulk of a real entry is state this module never reads.
        serde_json::json!({
            "sessionId": desktop,
            "cliSessionId": cli,
            "isArchived": false,
            "sshConfig": null,
            "state": {"messages": [{"text": "x".repeat(4096)}], "nested": {"sessionId": "decoy"}},
        })
        .to_string()
    }

    fn account() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let user = dir.path().join("org/user");
        std::fs::create_dir_all(&user).unwrap();
        (dir, user)
    }

    #[test]
    fn a_file_that_proves_nothing_hides_its_own_session_only() {
        let (dir, user) = account();
        std::fs::write(user.join(format!("{DESKTOP}.json")), entry(DESKTOP, CLI)).unwrap();
        let bad = user.join(format!("{OTHER}.json"));
        let cases: [(Vec<u8>, Unproven); 3] = [
            (b"{\"sessionId\": ".to_vec(), Unproven::Malformed),
            (b"[1, 2]".to_vec(), Unproven::Malformed),
            (entry(DESKTOP, OTHER_CLI).into_bytes(), Unproven::IdMismatch),
        ];
        for (bytes, reason) in cases {
            std::fs::write(&bad, bytes).unwrap();
            assert_eq!(
                lookup_cli(dir.path(), DESKTOP),
                Lookup::Resolved(CLI.into()),
                "{reason:?}"
            );
            assert_eq!(
                lookup_desktop(dir.path(), CLI),
                Lookup::Resolved(DESKTOP.into())
            );
            // The session of the bad file is unproven, never absent.
            assert_eq!(lookup_cli(dir.path(), OTHER), Lookup::Unproven(reason));
            assert_eq!(
                lookup_desktop(dir.path(), OTHER_CLI),
                Lookup::Unproven(reason)
            );
            assert_eq!(cli_for_desktop(dir.path(), OTHER), None);
        }
        let file = std::fs::File::create(&bad).unwrap();
        file.set_len((4 << 20) + 1).unwrap();
        drop(file);
        assert_eq!(
            lookup_cli(dir.path(), DESKTOP),
            Lookup::Resolved(CLI.into())
        );
        assert_eq!(
            lookup_cli(dir.path(), OTHER),
            Lookup::Unproven(Unproven::Oversized)
        );
    }

    #[test]
    fn absence_is_stated_only_by_a_whole_registry() {
        let (dir, user) = account();
        std::fs::write(user.join(format!("{DESKTOP}.json")), entry(DESKTOP, CLI)).unwrap();
        assert_eq!(lookup_cli(dir.path(), OTHER), Lookup::Absent);
        assert_eq!(lookup_desktop(dir.path(), OTHER_CLI), Lookup::Absent);
        assert_eq!(lookup_cli(dir.path(), "session_remote"), Lookup::Absent);
        assert_eq!(
            lookup_cli(&dir.path().join("missing"), DESKTOP),
            Lookup::Unproven(Unproven::Unreadable)
        );
        // Two entries for one CLI session prove neither.
        std::fs::write(user.join(format!("{OTHER}.json")), entry(OTHER, CLI)).unwrap();
        assert_eq!(
            lookup_cli(dir.path(), DESKTOP),
            Lookup::Unproven(Unproven::NotUnique)
        );
        assert_eq!(
            lookup_desktop(dir.path(), CLI),
            Lookup::Unproven(Unproven::NotUnique)
        );
    }

    #[test]
    fn a_registry_larger_than_the_budget_says_so_and_converges() {
        let (dir, user) = account();
        let ids: Vec<(String, String)> = (0..5)
            .map(|n| {
                (
                    format!("local_0000000{n}-0000-4000-8000-000000000000"),
                    format!("0000000{n}-1111-4111-8111-111111111111"),
                )
            })
            .collect();
        for (desktop, cli) in &ids {
            let path = user.join(format!("{desktop}.json"));
            std::fs::write(&path, entry(desktop, cli)).unwrap();
            // Written a moment ago, an entry would not be kept on Windows.
            std::fs::File::options()
                .write(true)
                .open(&path)
                .and_then(|file| {
                    file.set_modified(
                        std::time::SystemTime::now() - std::time::Duration::from_secs(1),
                    )
                })
                .unwrap();
        }
        // A budget that covers two files it has not parsed before.
        let look = || {
            let mut parsed = 0;
            read(dir.path(), &mut || {
                parsed += 1;
                parsed > 2
            })
        };
        let first = look();
        assert_eq!(first.stopped, Some(Unproven::Budget));
        for (desktop, _) in &ids {
            assert_eq!(first.cli_for(desktop), Lookup::Unproven(Unproven::Budget));
        }
        assert_eq!(look().stopped, Some(Unproven::Budget));
        // The third look has one file left and reads the whole registry.
        let third = look();
        assert_eq!(third.stopped, None);
        for (desktop, cli) in &ids {
            assert_eq!(third.cli_for(desktop), Lookup::Resolved(cli.clone()));
            assert_eq!(third.desktop_for(cli), Lookup::Resolved(desktop.clone()));
        }
        // Nothing changed: the next look parses nothing.
        let mut asked = 0;
        let cached = read(dir.path(), &mut || {
            asked += 1;
            true
        });
        assert_eq!((cached.stopped, asked), (None, 0));
    }
}
