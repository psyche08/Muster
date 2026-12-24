//! The diagnostic ring (archived ADR 0343 D9): what a look that ended without an
//! answer had read, kept on this device so the failure can be told from
//! others afterwards.
//!
//! An entry holds no content of the app. Of a capture it keeps the shape:
//! per node its depth, its role and its subrole, and of the walk its
//! reading, its node count, why it stopped and how long it took. A role or
//! subrole is kept only when it is a name of the Accessibility vocabulary
//! (`AX` and letters or digits); anything else is written as `other`. No
//! title, description, value, URL, identifier or session id is written.
//!
//! The ring is a directory of numbered text files, bounded in entries and
//! in bytes per entry, and it takes one entry a minute at most. Nothing is
//! written before the daemon names the directory (`open`), and nothing
//! leaves the device.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::ax_engine::capture::Capture;
use crate::ax_engine::host::Reading;
use crate::native_scan::ScanStop;

/// Entries the ring keeps; the oldest is removed for a new one.
pub const MAX_ENTRIES: usize = 16;
/// The size of one entry. A larger one ends at the last whole line that
/// fits, and says so.
pub const MAX_ENTRY_BYTES: usize = 512 * 1024;
/// The least time between two entries.
pub const MIN_INTERVAL: Duration = Duration::from_secs(60);

/// What a role or subrole outside the vocabulary is written as.
const OTHER: &str = "other";

/// The name as the ring writes it: itself when it is of the Accessibility
/// vocabulary, nothing when empty, else `other`.
fn name(raw: &str) -> &str {
    let vocabulary = raw.len() <= 48
        && raw.strip_prefix("AX").is_some_and(|rest| {
            !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_alphanumeric())
        });
    match (raw.is_empty(), vocabulary) {
        (true, _) => "",
        (false, true) => raw,
        (false, false) => OTHER,
    }
}

/// The shape of one capture: nothing of what its nodes say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shot {
    /// The capture's epoch, by which its host knows the walk's time.
    pub epoch: u64,
    reading: &'static str,
    stop: Option<ScanStop>,
    /// Per node in document order: depth below the capture's root, role,
    /// subrole.
    nodes: Vec<(u16, String, String)>,
}

impl Shot {
    pub fn of(reading: Reading, capture: &Capture) -> Self {
        let tree = &capture.tree;
        let mut depths: Vec<u16> = Vec::with_capacity(tree.nodes.len());
        let mut nodes = Vec::with_capacity(tree.nodes.len());
        for node in &tree.nodes {
            // Parents precede their children.
            let depth = node
                .parent
                .and_then(|parent| depths.get(parent))
                .map_or(0, |depth| depth.saturating_add(1));
            depths.push(depth);
            nodes.push((
                depth,
                name(&node.role).to_owned(),
                name(&node.subrole).to_owned(),
            ));
        }
        Self {
            epoch: capture.epoch,
            reading: match reading {
                Reading::Frame => "frame",
                Reading::Shell => "shell",
                Reading::List => "list",
                Reading::Controls => "controls",
                Reading::Form => "form",
            },
            stop: capture.stop,
            nodes,
        }
    }
}

/// One entry as text. `operation` and `outcome` are names from the code,
/// `provider` is a profile's; `elapsed` gives a walk's time by its epoch.
pub fn render(
    operation: &'static str,
    provider: &'static str,
    outcome: &'static str,
    shots: &[Shot],
    mut elapsed: impl FnMut(u64) -> Duration,
) -> String {
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let mut text = format!(
        "muster ax ring 1\nat={at} operation={operation} provider={provider} outcome={outcome} captures={}\n",
        shots.len()
    );
    for shot in shots {
        let stop = shot
            .stop
            .map_or_else(|| "complete".to_owned(), ScanStop::describe);
        let _ = writeln!(
            text,
            "capture reading={} nodes={} stop={stop:?} ms={}",
            shot.reading,
            shot.nodes.len(),
            elapsed(shot.epoch).as_millis()
        );
        for (depth, role, subrole) in &shot.nodes {
            let _ = if subrole.is_empty() {
                writeln!(text, "{depth} {role}")
            } else {
                writeln!(text, "{depth} {role}/{subrole}")
            };
        }
    }
    if text.len() > MAX_ENTRY_BYTES {
        // Every byte is ASCII, so any index is a character boundary.
        let end = text[..MAX_ENTRY_BYTES].rfind('\n').map_or(0, |at| at + 1);
        text.truncate(end);
        text.push_str("truncated\n");
    }
    text
}

/// A ring directory.
pub struct Ring {
    dir: PathBuf,
    last: Mutex<Option<Instant>>,
}

impl Ring {
    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            last: Mutex::new(None),
        }
    }

    /// The entries on disk, oldest first, by their number.
    fn entries(&self) -> Vec<(u64, PathBuf)> {
        let mut entries: Vec<(u64, PathBuf)> = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                let number = path
                    .file_name()?
                    .to_str()?
                    .strip_suffix(".txt")?
                    .parse()
                    .ok()?;
                Some((number, path))
            })
            .collect();
        entries.sort();
        entries
    }

    /// Whether an entry written at `now` would be taken: the last one is
    /// `MIN_INTERVAL` old or there is none. Asked before an entry is
    /// rendered, so one that would be refused costs nothing.
    pub fn due(&self, now: Instant) -> bool {
        Self::apart(*self.last.lock().unwrap(), now)
    }

    fn apart(last: Option<Instant>, now: Instant) -> bool {
        last.is_none_or(|last| now.saturating_duration_since(last) >= MIN_INTERVAL)
    }

    /// Writes `text` as the newest entry unless the last one is younger
    /// than `MIN_INTERVAL` at `now`, then removes the oldest beyond
    /// `MAX_ENTRIES`. Answers whether an entry was written.
    pub fn write(&self, now: Instant, text: &str) -> std::io::Result<bool> {
        let mut last = self.last.lock().unwrap();
        if !Self::apart(*last, now) {
            return Ok(false);
        }
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&self.dir)?;
        let entries = self.entries();
        let number = entries.last().map_or(1, |(number, _)| number + 1);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(self.dir.join(format!("{number:08}.txt")))?;
        let text = &text.as_bytes()[..text.len().min(MAX_ENTRY_BYTES + 16)];
        std::io::Write::write_all(&mut file, text)?;
        *last = Some(now);
        let excess = (entries.len() + 1).saturating_sub(MAX_ENTRIES);
        for (_, path) in entries.into_iter().take(excess) {
            let _ = std::fs::remove_file(path);
        }
        Ok(true)
    }
}

static RING: OnceLock<Ring> = OnceLock::new();

/// Names the ring's directory, once per process: the daemon does, with a
/// directory of its own data. Without it nothing is ever written.
pub fn open(dir: &Path) {
    let _ = RING.set(Ring::at(dir));
}

/// Keeps what a look that ended without an answer had read. Does nothing
/// when no directory was named, and at most one entry a minute is taken.
/// A failure to write is logged and changes nothing else.
pub fn record(
    operation: &'static str,
    provider: &'static str,
    outcome: &'static str,
    shots: &[Shot],
    elapsed: impl FnMut(u64) -> Duration,
) {
    let Some(ring) = RING.get() else {
        return;
    };
    let now = Instant::now();
    if !ring.due(now) {
        return;
    }
    let text = render(operation, provider, outcome, shots, elapsed);
    match ring.write(now, &text) {
        Ok(true) => log::info!(
            "AX ring: kept operation={operation} provider={provider} outcome={outcome} captures={}",
            shots.len()
        ),
        Ok(false) => {}
        Err(error) => log::warn!("AX ring: not written ({})", error.kind()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_chat::tests::tree;

    const SECRETS: [&str; 6] = [
        "Quarterly plan",
        "the described thing",
        "typed draft text",
        "https://example.org/secret/path",
        "dom-identifier-7",
        "placeholder words",
    ];

    /// A capture whose every text names something a ring must not hold.
    fn capture() -> Capture {
        let mut tree = tree(
            r#"
AXWindow title="Quarterly plan"
  AXGroup/AXLandmarkNavigation desc="the described thing" id="dom-identifier-7"
    AXLink title="Quarterly plan" url="https://example.org/secret/path"
  AXGroup/AXLandmarkMain
    AXTextArea title="Quarterly plan" value="typed draft text"
"#,
        );
        tree.nodes[4].placeholder = "placeholder words".into();
        // An app that names a role or a subrole in its own words.
        tree.nodes[2].subrole = "Quarterly plan".into();
        tree.nodes[3].role = "AX Quarterly".into();
        let mut capture = Capture::recorded(tree, 7);
        capture.stop = Some(ScanStop::NodeRead(Some(-25202)));
        capture
    }

    #[test]
    fn an_entry_holds_shape_names_counts_stops_and_times_only() {
        let shot = Shot::of(Reading::List, &capture());
        let text = render("session_list", "claude", "incomplete", &[shot], |epoch| {
            assert_eq!(epoch, 7);
            Duration::from_millis(41)
        });
        for secret in SECRETS {
            assert!(!text.contains(secret), "{secret}");
        }
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("muster ax ring 1"));
        let head = lines.next().unwrap();
        assert!(head.starts_with("at="), "{head}");
        assert!(
            head.ends_with(" operation=session_list provider=claude outcome=incomplete captures=1"),
            "{head}"
        );
        assert_eq!(
            lines.collect::<Vec<_>>(),
            [
                "capture reading=list nodes=5 stop=\"node read failed (-25202)\" ms=41",
                "0 AXWindow",
                "1 AXGroup/AXLandmarkNavigation",
                "2 AXLink/other",
                "1 other/AXLandmarkMain",
                "2 AXTextArea",
            ]
        );
        // Everything written is of this alphabet: no text of the app can
        // be spelled with it by accident of a separator.
        assert!(text.bytes().all(|b| b.is_ascii_alphanumeric()
            || matches!(
                b,
                b' ' | b'\n' | b'=' | b'/' | b'_' | b'"' | b'(' | b')' | b'-'
            )));
    }

    #[test]
    fn a_name_outside_the_vocabulary_is_not_written() {
        assert_eq!(name("AXButton"), "AXButton");
        assert_eq!(name("AXLandmarkMain"), "AXLandmarkMain");
        assert_eq!(name(""), "");
        let long = "AX".repeat(40);
        for raw in [
            "AX",
            "Button",
            "AX Button",
            "AXBüro",
            "AX/Group",
            long.as_str(),
        ] {
            assert_eq!(name(raw), OTHER, "{raw}");
        }
    }

    #[test]
    fn an_entry_over_the_size_ends_at_a_whole_line_and_says_so() {
        let mut tree = tree("AXWindow\n");
        for _ in 0..60_000 {
            let index = tree.nodes.len();
            tree.nodes.push(crate::desktop_chat::AxNode {
                role: "AXStaticText".into(),
                parent: Some(0),
                ..Default::default()
            });
            tree.nodes[0].children.push(index);
        }
        let shot = Shot::of(Reading::Shell, &Capture::recorded(tree, 1));
        let text = render("session_list", "codex", "incomplete", &[shot], |_| {
            Duration::ZERO
        });
        assert!(text.len() <= MAX_ENTRY_BYTES + 16, "{}", text.len());
        assert!(text.ends_with("1 AXStaticText\ntruncated\n"));
    }

    #[test]
    fn the_ring_is_bounded_private_and_takes_one_entry_a_minute() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("ax-ring");
        let ring = Ring::at(&dir);
        // Nothing exists before the first entry.
        assert!(!dir.exists());
        let start = Instant::now();
        assert!(ring.due(start));
        assert!(ring.write(start, "one\n").unwrap());
        // A second entry within the minute is not taken, and is known not
        // to be before it is rendered.
        assert!(!ring.due(start + MIN_INTERVAL / 2));
        assert!(!ring.write(start + MIN_INTERVAL / 2, "two\n").unwrap());
        assert!(ring.due(start + MIN_INTERVAL));
        assert_eq!(ring.entries().len(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&dir), 0o700);
            assert_eq!(mode(&ring.entries()[0].1), 0o600);
        }
        for turn in 1..=(MAX_ENTRIES as u32 + 3) {
            assert!(
                ring.write(start + MIN_INTERVAL * turn, &format!("entry {turn}\n"))
                    .unwrap()
            );
        }
        let entries = ring.entries();
        assert_eq!(entries.len(), MAX_ENTRIES);
        // The oldest went; the numbers keep counting.
        assert_eq!(entries[0].0, 5);
        assert_eq!(entries.last().unwrap().0, MAX_ENTRIES as u64 + 4);
        assert_eq!(
            std::fs::read_to_string(&entries.last().unwrap().1).unwrap(),
            format!("entry {}\n", MAX_ENTRIES + 3)
        );
        // Another file in the directory is not an entry and is left alone.
        std::fs::write(dir.join("note"), "kept").unwrap();
        assert!(ring.write(start + MIN_INTERVAL * 100, "later\n").unwrap());
        assert!(dir.join("note").exists());
        assert_eq!(ring.entries().len(), MAX_ENTRIES);
    }
}
