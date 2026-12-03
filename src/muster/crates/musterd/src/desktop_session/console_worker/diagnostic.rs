use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

const FILE: &str = "capture-startup-failure.log";

/// A verified request owns one trace until the broker receives the ready reply.
/// Dropping a pending future also records the last operation it reached.
pub(super) struct CaptureStartup {
    directory: Option<PathBuf>,
    started: Instant,
    stage: &'static str,
    status: Option<u16>,
    pub(super) outcome: &'static str,
    ready: bool,
}

impl CaptureStartup {
    pub(super) fn new(directory: Option<PathBuf>) -> Self {
        Self {
            directory,
            started: Instant::now(),
            stage: "broker.request",
            status: None,
            outcome: "incomplete",
            ready: false,
        }
    }

    pub(super) fn stage(&mut self, stage: &'static str, status: Option<u16>) {
        self.stage = stage;
        self.status = status;
    }

    pub(super) fn ready(&mut self) {
        self.ready = true;
    }

    fn write(&self, directory: &Path) -> io::Result<()> {
        std::fs::create_dir_all(directory)?;
        let mut file = tempfile::NamedTempFile::new_in(directory)?;
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        write!(
            file,
            "utc_unix_ms={} elapsed_ms={} worker_pid={} stage={} outcome={}",
            timestamp.as_millis(),
            self.started.elapsed().as_millis(),
            std::process::id(),
            self.stage,
            self.outcome
        )?;
        if let Some(status) = self.status {
            write!(file, " status={status}")?;
        }
        writeln!(file)?;
        file.persist(directory.join(FILE))?;
        Ok(())
    }
}

impl Drop for CaptureStartup {
    fn drop(&mut self) {
        if !self.ready
            && let Some(directory) = &self.directory
        {
            let _ = self.write(directory);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_the_latest_failure_and_preserves_it_after_success() {
        let dir = tempfile::tempdir().unwrap();
        let start = || CaptureStartup::new(Some(dir.path().to_owned()));
        let path = dir.path().join(FILE);
        start().ready();
        assert!(!path.exists());

        let mut attempt = start();
        attempt.stage("launch.response", Some(503));
        attempt.outcome = "failed";
        drop(attempt);
        let failure = std::fs::read_to_string(&path).unwrap();
        assert!(failure.contains("stage=launch.response outcome=failed status=503"));
        start().ready();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), failure);

        drop(start());
        let replacement = std::fs::read_to_string(&path).unwrap();
        assert!(replacement.contains("stage=broker.request outcome=incomplete"));
        assert_eq!(replacement.lines().count(), 1);
        assert!(!replacement.contains("503"));
    }
}
