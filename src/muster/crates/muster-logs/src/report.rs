//! Problem reports (ADR 0022): what the owner chose to publish (the tails of
//! this device's logs and the sessions they picked), redacted on the device,
//! signed with the device key and sent to the collector, which files them as
//! an issue in the owner's private repository.
//!
//! ```text
//! "MRPT" | version u8 | manifest length u32 BE | manifest JSON
//!        | signature length u16 BE | DER signature | payload
//! ```
//!
//! The framing is the log upload's ([`crate::wire`]) under its own magic and
//! signature domain, so a report is never mistaken for an upload or the
//! reverse. The payload is each file's UTF-8 text gzipped, in manifest order.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use flate2::Compression;
use flate2::write::GzEncoder;
use muster_core::identity::{sign_domain, verify_domain};
use muster_core::{DeviceId, PublicKey};
use serde::{Deserialize, Serialize};

use crate::collect::Source;
use crate::redact::Redactor;
use crate::upload::Identity;
use crate::wire::{self, WireError};

pub const DOMAIN: &str = "MUSTER-LOGS-REPORT-V1";
pub const MAGIC: &[u8; 4] = b"MRPT";
pub const CONTENT_TYPE: &str = "application/x-muster-report";
/// Where the collector takes reports.
pub const PATH: &str = "/v1/reports";
/// The production collector's report endpoint (ADR 0022).
pub fn default_url() -> Option<String> {
    crate::collector_url(env!("MUSTER_LOG_HOST"), PATH)
}

/// Files in one report at most: the logs and a handful of sessions.
pub const MAX_FILES: usize = 16;
/// Redacted bytes of one file at most.
pub const MAX_FILE: usize = 2 << 20;
/// The longest report body accepted.
pub const MAX_BODY: usize = 12 << 20;
/// Characters of a title at most.
pub const MAX_TITLE: usize = 120;
/// Characters of a description at most.
pub const MAX_DESCRIPTION: usize = 8000;
/// Bytes read from the end of each log file.
pub const LOG_TAIL: u64 = 1 << 20;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub v: u32,
    /// The device's P-256 public key: hex of the 65-byte uncompressed point.
    pub key: String,
    pub network: Option<String>,
    pub kind: String,
    pub version: String,
    pub commit: String,
    pub os: String,
    pub created_at: u64,
    pub nonce: String,
    pub title: String,
    pub description: String,
    pub files: Vec<File>,
    pub payload_sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct File {
    /// A plain file name such as `musterd.log` or `session-1.md`.
    pub name: String,
    /// Gzipped bytes in the payload.
    pub len: u64,
    /// Redacted text bytes.
    pub raw_len: u64,
}

/// A report before it is signed: every text already redacted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Draft {
    pub title: String,
    pub description: String,
    pub files: Vec<(String, String)>,
}

/// What the collector answers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Filed {
    /// The collector's id for the report.
    pub id: String,
    pub issue_url: String,
}

/// A report whose signature and payload hash have been checked.
#[derive(Debug)]
pub struct Opened {
    pub manifest: Manifest,
    pub device: DeviceId,
    /// Each file's name and text.
    pub files: Vec<(String, String)>,
}

/// A file name the collector stores and links as is.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && !name.contains("..")
}

fn malformed(text: impl Into<String>) -> WireError {
    WireError::Malformed(text.into())
}

/// How many bytes of each source's end a report reads: `max` per stream.
/// A rotated file, listed before its successor, adds only what the files
/// after it lack, so a stream that just rotated still shows its recent
/// history and one that did not shows no more than its current file.
pub fn tail_budgets(sources: &[Source], max: u64) -> Vec<u64> {
    sources
        .iter()
        .enumerate()
        .map(|(at, source)| {
            let later: u64 = sources[at + 1..]
                .iter()
                .filter(|s| s.stream == source.stream)
                .filter_map(|s| std::fs::metadata(&s.path).ok())
                .map(|meta| meta.len())
                .sum();
            max.saturating_sub(later)
        })
        .collect()
}

/// The last `max` bytes of a log file, from its first whole line.
pub fn log_tail(path: &Path, max: u64) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let start = len.saturating_sub(max);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::with_capacity((len - start) as usize);
    file.take(max).read_to_end(&mut bytes)?;
    if start > 0
        && let Some(newline) = bytes.iter().position(|b| *b == b'\n')
    {
        bytes.drain(..=newline);
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// The redactor reports use: the log upload's salt, so pseudonyms match the
/// hourly uploads, and the same names.
pub fn redactor(salt: [u8; 32], names: &[String]) -> Redactor {
    let home = std::env::var_os("HOME").map(|h| h.to_string_lossy().into_owned());
    Redactor::new(salt, home, &crate::upload::names_with_account(names))
}

/// Trims `text` to `max` bytes at a character boundary, saying so.
pub fn bounded(mut text: String, max: usize) -> String {
    if text.len() > max {
        let mut end = max;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push_str("\n… (truncated)\n");
    }
    text
}

fn clip(text: &str, chars: usize) -> String {
    text.trim().chars().take(chars).collect()
}

/// Signs a draft as `identity`'s device.
pub fn seal(draft: &Draft, identity: &Identity, now: u64) -> Result<Vec<u8>, String> {
    if draft.files.is_empty() || draft.files.len() > MAX_FILES {
        return Err(format!("a report holds 1 to {MAX_FILES} files"));
    }
    let mut payload = Vec::new();
    let mut files = Vec::with_capacity(draft.files.len());
    for (name, text) in &draft.files {
        if !valid_name(name) || text.len() > MAX_FILE {
            return Err(format!("file {name:?}"));
        }
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
        let member = gz.finish().map_err(|e| e.to_string())?;
        files.push(File {
            name: name.clone(),
            len: member.len() as u64,
            raw_len: text.len() as u64,
        });
        payload.extend_from_slice(&member);
    }
    let manifest = Manifest {
        v: 1,
        key: hex::encode(identity.signer.public_key().raw()),
        network: identity.network.map(hex::encode),
        kind: identity.kind.clone(),
        version: identity.version.clone(),
        commit: identity.commit.clone(),
        os: std::env::consts::OS.into(),
        created_at: now,
        nonce: hex::encode(rand::random::<[u8; 16]>()),
        title: clip(&draft.title, MAX_TITLE),
        description: clip(&draft.description, MAX_DESCRIPTION),
        files,
        payload_sha256: wire::payload_digest(&payload),
    };
    let json = serde_json::to_vec(&manifest).map_err(|e| e.to_string())?;
    let signature =
        sign_domain(identity.signer.as_ref(), DOMAIN, &json).map_err(|e| e.to_string())?;
    if json.len() > wire::MAX_MANIFEST {
        return Err("report manifest too long".into());
    }
    let body = wire::frame(MAGIC, &json, &signature, &payload);
    if body.len() > MAX_BODY {
        return Err(format!("report larger than {} MiB", MAX_BODY >> 20));
    }
    Ok(body)
}

/// Reads and verifies a report: framing, signature, payload hash, limits.
pub fn open(body: &[u8]) -> Result<Opened, WireError> {
    let (json, signature, payload) = wire::unframe(body, MAGIC, MAX_BODY)?;
    let manifest: Manifest =
        serde_json::from_slice(json).map_err(|e| malformed(format!("manifest: {e}")))?;
    if manifest.v != 1 {
        return Err(malformed(format!("manifest v{}", manifest.v)));
    }
    let key = hex::decode(&manifest.key)
        .ok()
        .and_then(|raw| PublicKey::from_raw(&raw).ok())
        .ok_or_else(|| malformed("key"))?;
    verify_domain(&key, DOMAIN, json, signature)
        .map_err(|e| WireError::Signature(e.to_string()))?;
    if wire::payload_digest(payload) != manifest.payload_sha256 {
        return Err(malformed("payload does not match its digest"));
    }
    if let Some(network) = &manifest.network
        && !wire::is_hex32(network)
    {
        return Err(malformed("network"));
    }
    if manifest.files.is_empty() || manifest.files.len() > MAX_FILES {
        return Err(malformed("file count"));
    }
    if manifest.title.chars().count() > MAX_TITLE
        || manifest.description.chars().count() > MAX_DESCRIPTION
    {
        return Err(malformed("title or description too long"));
    }
    let mut files = Vec::with_capacity(manifest.files.len());
    let mut at = 0usize;
    for file in &manifest.files {
        if !valid_name(&file.name) || file.raw_len > MAX_FILE as u64 {
            return Err(malformed(format!("file {:?}", file.name)));
        }
        let len = usize::try_from(file.len).map_err(|_| malformed("file length"))?;
        let end = at
            .checked_add(len)
            .ok_or_else(|| malformed("file length"))?;
        let member = payload
            .get(at..end)
            .ok_or_else(|| malformed("file past the payload"))?;
        let mut text = String::new();
        flate2::read::GzDecoder::new(member)
            .take(MAX_FILE as u64 + 1)
            .read_to_string(&mut text)
            .map_err(|_| malformed(format!("file {:?} is not gzipped text", file.name)))?;
        if text.len() as u64 != file.raw_len {
            return Err(malformed(format!("file {:?} length", file.name)));
        }
        files.push((file.name.clone(), text));
        at = end;
    }
    if at != payload.len() {
        return Err(malformed("payload longer than its files"));
    }
    Ok(Opened {
        device: key.device_id(),
        manifest,
        files,
    })
}

/// Posts a sealed report and returns where it was filed.
pub async fn submit(url: &str, body: Vec<u8>) -> Result<Filed, String> {
    crate::upload::check_url(url)?;
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(120))
        .user_agent(concat!("muster-logs/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())?;
    let response = client
        .post(url)
        .header(reqwest::header::CONTENT_TYPE, CONTENT_TYPE)
        .body(body)
        .send()
        .await
        .map_err(|e| format!("report: {e}"))?;
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("collector answered {status}: {}", clip(&text, 200)));
    }
    serde_json::from_str(&text).map_err(|e| format!("collector answer: {e}"))
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use muster_core::SharedSigner;

    fn identity() -> Identity {
        let signer: SharedSigner =
            std::sync::Arc::new(muster_core::identity::SoftSigner::generate());
        Identity {
            signer,
            network: Some([7; 32]),
            kind: "desktop".into(),
            version: "1.0.0".into(),
            commit: "abc".into(),
            names: vec![],
        }
    }

    fn draft() -> Draft {
        Draft {
            title: "  Send stalls on the fixture host ".into(),
            description: "Steps: open the fixture session and send.".into(),
            files: vec![
                ("musterd.log".into(), "line one\nline two\n".into()),
                ("session-1.md".into(), "# Fixture session\n\nhello\n".into()),
            ],
        }
    }

    #[test]
    fn a_sealed_report_opens_with_its_files() {
        let identity = identity();
        let body = seal(&draft(), &identity, 1_000).unwrap();
        let opened = open(&body).unwrap();
        assert_eq!(opened.device, identity.signer.public_key().device_id());
        assert_eq!(opened.manifest.title, "Send stalls on the fixture host");
        assert_eq!(opened.files, draft().files);
        assert_eq!(
            opened.manifest.network.as_deref(),
            Some(hex::encode([7u8; 32]).as_str())
        );
    }

    #[test]
    fn tampered_or_foreign_bodies_are_refused() {
        let body = seal(&draft(), &identity(), 1_000).unwrap();
        let mut tampered = body.clone();
        *tampered.last_mut().unwrap() ^= 1;
        assert!(open(&tampered).is_err());
        let mut upload = body.clone();
        upload[..4].copy_from_slice(wire::MAGIC);
        assert!(open(&upload).is_err());
        assert!(wire::open(&body).is_err());
    }

    #[test]
    fn names_and_sizes_are_bounded() {
        let mut bad = draft();
        bad.files.push(("../etc/passwd".into(), "x".into()));
        assert!(seal(&bad, &identity(), 1).is_err());
        let mut empty = draft();
        empty.files.clear();
        assert!(seal(&empty, &identity(), 1).is_err());
        assert!(valid_name("app.log.1") && valid_name("session-2.md"));
        assert!(!valid_name(".hidden") && !valid_name("a/b") && !valid_name("a..b"));
        let long = bounded("é".repeat(10), 5);
        assert!(long.starts_with("éé") && long.ends_with("(truncated)\n"));
    }

    #[test]
    fn log_tails_start_at_a_whole_line() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("musterd.log");
        std::fs::write(&path, "first line\nsecond line\nthird\n").unwrap();
        assert_eq!(
            log_tail(&path, 1 << 20).unwrap(),
            "first line\nsecond line\nthird\n"
        );
        assert_eq!(log_tail(&path, 10).unwrap(), "third\n");
    }

    #[test]
    fn a_rotated_log_fills_only_what_its_successor_lacks() {
        let dir = tempfile::tempdir().unwrap();
        let sources = crate::collect::default_sources(dir.path());
        std::fs::write(dir.path().join("musterd.log.1"), "x".repeat(50)).unwrap();
        std::fs::write(dir.path().join("musterd.log"), "y".repeat(30)).unwrap();
        std::fs::write(dir.path().join("app.log.1"), "z".repeat(50)).unwrap();
        std::fs::write(dir.path().join("app.log"), "w".repeat(150)).unwrap();
        let budgets: Vec<(String, u64)> = sources
            .iter()
            .zip(tail_budgets(&sources, 100))
            .map(|(s, b)| (s.path.file_name().unwrap().to_string_lossy().into(), b))
            .collect();
        let budget = |name: &str| budgets.iter().find(|(n, _)| n == name).unwrap().1;
        assert_eq!(budget("musterd.log.1"), 70);
        assert_eq!(budget("musterd.log"), 100);
        assert_eq!(budget("app.log.1"), 0);
        assert_eq!(budget("app.log"), 100);
        // Absent files take nothing from what comes before them.
        assert_eq!(budget("l4forwarder.log.1"), 100);
    }
}
