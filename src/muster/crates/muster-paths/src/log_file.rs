//! A log file kept to two files of a bounded size (ADR 0022): past its
//! limit `<name>` becomes `<name>.1`, replacing the one before, and a new
//! `<name>` starts. The log uploader and problem reports read the `.1` file
//! before the current one, so nothing is skipped across a rotation.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Appends whole records to `path`, keeping it and `path.1` near `limit`
/// bytes each. Each `write` call is one record and never spans the two
/// files.
pub struct RotatingFile {
    path: PathBuf,
    file: File,
    written: u64,
    limit: u64,
    /// After a rotation failed, the size at which to try again; until then
    /// records go on to the current file.
    retry_at: Option<u64>,
}

impl RotatingFile {
    /// Opens `path` for appending, creating it and its directory. A file
    /// already past `limit` rotates before its next record.
    pub fn open(path: impl Into<PathBuf>, limit: u64) -> io::Result<Self> {
        let path = path.into();
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        let file = append(&path)?;
        let written = file.metadata()?.len();
        Ok(Self {
            path,
            file,
            written,
            limit: limit.max(1),
            retry_at: None,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// `path.1`.
    pub fn previous(path: &Path) -> PathBuf {
        let mut previous = path.as_os_str().to_owned();
        previous.push(".1");
        PathBuf::from(previous)
    }

    fn rotate(&mut self) -> io::Result<()> {
        match std::fs::rename(&self.path, Self::previous(&self.path)) {
            // Removed from outside: start a new one all the same.
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let file = append(&self.path)?;
        fresh_creation_time(&file);
        self.file = file;
        self.written = 0;
        Ok(())
    }

    fn due(&self, record: u64) -> bool {
        if self.written == 0 || self.written + record <= self.limit {
            return false;
        }
        self.retry_at.is_none_or(|at| self.written >= at)
    }
}

fn append(path: &Path) -> io::Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}

/// The uploader tells files apart by inode, or on Windows by creation time.
/// NTFS gives a file created under a name that was just renamed away the old
/// file's creation time ("tunneling"), so the new file says when it was
/// really created. Best effort: a failure leaves the upload a duplicate at
/// worst.
fn fresh_creation_time(file: &File) {
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTimesExt;
        let times = std::fs::FileTimes::new().set_created(std::time::SystemTime::now());
        let _ = file.set_times(times);
    }
    #[cfg(not(windows))]
    let _ = file;
}

impl Write for RotatingFile {
    fn write(&mut self, record: &[u8]) -> io::Result<usize> {
        let len = record.len() as u64;
        if self.due(len) {
            match self.rotate() {
                Ok(()) => self.retry_at = None,
                // Another process holding the file can refuse the rename on
                // Windows. Losing records would be worse than a long file:
                // keep appending and try again after another sixteenth.
                Err(_) => self.retry_at = Some(self.written + self.limit / 16 + 1),
            }
        }
        self.file.write_all(record)?;
        self.written += len;
        Ok(record.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(dir: &Path, name: &str) -> String {
        std::fs::read_to_string(dir.join(name)).unwrap()
    }

    #[test]
    fn keeps_two_files_and_whole_records() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("musterd.log");
        std::fs::write(&path, "from the last launch\n").unwrap();
        let mut log = RotatingFile::open(&path, 64).unwrap();
        for n in 0..10 {
            log.write_all(format!("record {n}: twenty bytes\n").as_bytes())
                .unwrap();
        }
        // Two 23-byte records fit in 64; the third starts a new file.
        assert_eq!(read(dir.path(), "musterd.log"), "record 9: twenty bytes\n");
        assert_eq!(
            read(dir.path(), "musterd.log.1"),
            "record 7: twenty bytes\nrecord 8: twenty bytes\n"
        );
        assert!(!dir.path().join("musterd.log.2").exists());
    }

    #[test]
    fn a_file_already_past_the_limit_rotates_before_its_next_record() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("musterd.log");
        std::fs::write(&path, "x".repeat(100)).unwrap();
        let mut log = RotatingFile::open(&path, 64).unwrap();
        log.write_all(b"first of this run\n").unwrap();
        assert_eq!(read(dir.path(), "musterd.log"), "first of this run\n");
        assert_eq!(read(dir.path(), "musterd.log.1").len(), 100);
    }

    #[test]
    fn a_record_larger_than_the_limit_is_written_whole() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("l4forwarder.log");
        let mut log = RotatingFile::open(&path, 8).unwrap();
        log.write_all(b"one long record\n").unwrap();
        log.write_all(b"next\n").unwrap();
        assert_eq!(read(dir.path(), "l4forwarder.log.1"), "one long record\n");
        assert_eq!(read(dir.path(), "l4forwarder.log"), "next\n");
    }

    #[test]
    fn a_removed_file_is_replaced_at_the_next_rotation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.log");
        let mut log = RotatingFile::open(&path, 64).unwrap();
        for n in 0..3 {
            log.write_all(format!("record {n}: twenty bytes\n").as_bytes())
                .unwrap();
        }
        std::fs::remove_file(&path).unwrap();
        // What is written goes nowhere until the next rotation starts a
        // new file.
        for n in 3..6 {
            log.write_all(format!("record {n}: twenty bytes\n").as_bytes())
                .unwrap();
        }
        assert_eq!(
            read(dir.path(), "app.log"),
            "record 4: twenty bytes\nrecord 5: twenty bytes\n"
        );
        assert_eq!(
            read(dir.path(), "app.log.1"),
            "record 0: twenty bytes\nrecord 1: twenty bytes\n"
        );
    }

    #[test]
    fn the_previous_file_is_named_with_a_suffix() {
        assert_eq!(
            RotatingFile::previous(Path::new("/logs/musterd.log")),
            Path::new("/logs/musterd.log.1")
        );
    }
}
