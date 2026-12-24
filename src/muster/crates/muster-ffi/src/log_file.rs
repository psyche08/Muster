//! The app's log file. A desktop app opened from Finder or the Dock has
//! nowhere for stderr to go, so its log is kept as `app.log` beside the
//! daemon's `musterd.log` (ADR 0022).

use std::io::{self, Write};
use std::path::Path;

use muster_paths::RotatingFile;

/// Past this size `app.log` becomes `app.log.1`, replacing the one before.
pub(crate) const LIMIT: u64 = 8 * 1024 * 1024;

/// `app.log`, appended to and kept to two files of about `limit` bytes.
/// Every record also goes to stderr, which a debugger's console shows.
pub(crate) struct LogFile(RotatingFile);

impl LogFile {
    pub(crate) fn open(dir: &Path, limit: u64) -> io::Result<Self> {
        RotatingFile::open(dir.join("app.log"), limit).map(Self)
    }
}

impl Write for LogFile {
    /// env_logger hands over one whole record per call, so a record is
    /// never split across the two files.
    fn write(&mut self, record: &[u8]) -> io::Result<usize> {
        let _ = io::stderr().write_all(record);
        self.0.write(record)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_app_log_keeps_two_files() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = LogFile::open(dir.path(), 64).unwrap();
        for n in 0..4 {
            log.write_all(format!("record {n}: twenty bytes\n").as_bytes())
                .unwrap();
        }
        let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).unwrap();
        assert_eq!(
            read("app.log"),
            "record 2: twenty bytes\nrecord 3: twenty bytes\n"
        );
        assert_eq!(
            read("app.log.1"),
            "record 0: twenty bytes\nrecord 1: twenty bytes\n"
        );
    }
}
