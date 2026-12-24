//! Read-only worker registry checks for End Process.
use serde_json::Value;
use std::{
    fs::{self, OpenOptions},
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

fn uid() -> u32 {
    // SAFETY: no parameters or pointers.
    unsafe { libc::geteuid() }
}

fn private_dir(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|m| m.is_dir() && m.uid() == uid() && m.mode() & 0o077 == 0)
}

fn read_owned(path: &Path) -> Option<Vec<u8>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let m = file.metadata().ok()?;

    if !m.is_file() || m.uid() != uid() || m.mode() & 0o022 != 0 || m.nlink() != 1 {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(65537).read_to_end(&mut bytes).ok()?;
    (bytes.len() <= 65536).then_some(bytes)
}

/// What [`scan_registry`] found in Claude Code's worker registry.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Scan {
    /// No registry folder: no worker is registered.
    Missing,
    /// The folder is not this user's private folder, could not be listed,
    /// or holds more entries than a registry would.
    Untrusted,
    /// The folder was read in full.
    Read {
        /// Each owned `<pid>.json` whose `sessionId` is the session (any
        /// case), with its bytes. Nothing else about it is checked here.
        found: Vec<(u32, Vec<u8>)>,
        /// How many `<pid>.json` files could not be read as this user's
        /// JSON: any of them might also be the session's.
        unreadable: usize,
    },
}

/// Walks the registry folder `dir` (`<claude home>/sessions`) for `session`'s
/// registrations: only in this user's private folder, at most 4096 entries,
/// the pid from each file's name and only files [`read_owned`] accepts.
pub(crate) fn scan_registry(dir: &Path, session: &str) -> Scan {
    match dir.try_exists() {
        Ok(true) => {}
        Ok(false) => return Scan::Missing,
        Err(_) => return Scan::Untrusted,
    }
    if !private_dir(dir) {
        return Scan::Untrusted;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return Scan::Untrusted;
    };
    let (mut found, mut unreadable) = (Vec::new(), 0);
    for (i, entry) in entries.enumerate() {
        if i >= 4096 {
            return Scan::Untrusted;
        }
        let Ok(entry) = entry else {
            return Scan::Untrusted;
        };
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let Some(pid) = path
            .file_stem()
            .and_then(|s| s.to_str()?.parse::<u32>().ok())
        else {
            continue;
        };
        let Some(bytes) = read_owned(&path) else {
            unreadable += 1;
            continue;
        };
        let Ok(record) = serde_json::from_slice::<Value>(&bytes) else {
            unreadable += 1;
            continue;
        };
        if record["sessionId"]
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case(session))
        {
            found.push((pid, bytes));
        }
    }
    Scan::Read { found, unreadable }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn registry_scan_reads_only_owned_registrations_of_the_session() {
        let id = "11111111-1111-4111-8111-111111111111";
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("sessions");
        assert_eq!(scan_registry(&dir, id), Scan::Missing);
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let write = |name: &str, body: &str, mode: u32| {
            let path = dir.join(name);
            fs::write(&path, body).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        };
        let mine = json!({"sessionId": id.to_ascii_uppercase(), "pid": 42}).to_string();
        write("42.json", &mine, 0o644);
        write("43.json", &json!({"sessionId": "other"}).to_string(), 0o600);
        write("44.txt", &mine, 0o600);
        write("worker.json", &mine, 0o600);
        write("45.json", &mine, 0o666);
        write("46.json", "{not json", 0o600);
        std::os::unix::fs::symlink(dir.join("42.json"), dir.join("47.json")).unwrap();
        assert_eq!(
            scan_registry(&dir, id),
            Scan::Read {
                found: vec![(42, mine.into_bytes())],
                unreadable: 3,
            }
        );
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o750)).unwrap();
        assert_eq!(scan_registry(&dir, id), Scan::Untrusted);
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let link = temp.path().join("linked");
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        assert_eq!(scan_registry(&link, id), Scan::Untrusted);
    }
}
