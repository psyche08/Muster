//! ADR 0498: only fresh, definitely rejected Agent sends reach the automatic
//! report path. No diagnostic collector, session data or error strings.
use crate::{Daemon, Error};
use muster_logs::report;
use muster_store::Store;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

const KEY: &str = "agent.send.report.v1";
const LIMIT: u8 = 3;
// Serialize the small store update across concurrent sends, never the upload.
static WRITE: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Category {
    Unavailable,
    Timeout,
    Busy,
    Access,
    Invalid,
    Missing,
    Conflict,
    Other,
}

pub(crate) fn category(kind: &str, error: Option<&Error>) -> Option<Category> {
    if kind != "agent.send" {
        return None;
    }
    Some(match error? {
        Error::Unavailable(_) => Category::Unavailable,
        Error::Timeout(_) => Category::Timeout,
        Error::Busy(_) => Category::Busy,
        Error::Unauthorized(_) => Category::Access,
        Error::Invalid(_) => Category::Invalid,
        Error::NotFound(_) => Category::Missing,
        Error::Conflict(_) | Error::Unconfirmed { .. } => Category::Conflict,
        _ => Category::Other,
    })
}

#[derive(Default, Serialize, Deserialize, Debug, PartialEq, Eq)]
struct Counts([u64; 8]);

impl Counts {
    fn merge(&mut self, other: &Self) {
        for (total, more) in self.0.iter_mut().zip(other.0) {
            *total = total.saturating_add(more);
        }
    }

    fn draft(&self) -> report::Draft {
        use Category::*;
        let mut lines = Vec::new();
        for category in [
            Unavailable,
            Timeout,
            Busy,
            Access,
            Invalid,
            Missing,
            Conflict,
            Other,
        ] {
            let count = self.0[category as usize];
            if count > 0 {
                lines.push(format!("{category:?}: {count}"));
            }
        }
        let summary = lines.join("\n");
        report::Draft {
            title: "Agent message send failed".into(),
            description: format!("Automatic summary of rejected Agent sends.\n\n{summary}"),
            files: vec![("summary.txt".into(), summary)],
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Budget {
    day: i32,
    attempts: u8,
    pending: Counts,
}

// Reserve before spawning. A restart or a clock adjustment must never create
// extra slots. Unreadable state fails closed. A failed upload returns counts
// for the next failure, without retrying on its own or refunding the slot.
fn update(store: &Store, change: impl FnOnce(&mut Budget) -> Option<Counts>) -> Option<Counts> {
    let _guard = WRITE.lock().ok()?;
    let mut budget = match store.kv_get(KEY).ok()? {
        Some(bytes) => serde_json::from_slice(&bytes).ok()?,
        None => Budget::default(),
    };
    let batch = change(&mut budget);
    store.kv_set(KEY, &serde_json::to_vec(&budget).ok()?).ok()?;
    batch
}

fn reserve(store: &Store, day: i32, category: Category) -> Option<Counts> {
    update(store, |b| {
        let n = &mut b.pending.0[category as usize];
        *n = n.saturating_add(1);
        if day > b.day {
            b.day = day;
            b.attempts = 0;
        }
        if day < b.day || b.attempts >= LIMIT {
            return None;
        }
        b.attempts += 1;
        Some(std::mem::take(&mut b.pending))
    })
}

pub(crate) fn record(daemon: &Daemon, category: Option<Category>) {
    use chrono::Datelike;
    let (Some(category), Some(url)) = (category, daemon.config.report_url.clone()) else {
        return;
    };
    let day = chrono::Local::now().date_naive().num_days_from_ce();
    let Some(batch) = reserve(daemon.store(), day, category) else {
        return;
    };
    let store = daemon.store.clone();
    let identity = muster_logs::upload::Identity {
        signer: daemon.signer().clone(),
        network: None,
        kind: crate::kind_str(daemon.kind()).into(),
        version: daemon.config.version.clone(),
        commit: crate::build_info::COMMIT.into(),
        names: Vec::new(),
    };
    tokio::spawn(async move {
        let draft = batch.draft();
        let sealed = tokio::task::spawn_blocking(move || {
            report::seal(&draft, &identity, report::now_secs())
        })
        .await;
        if let Ok(Ok(body)) = sealed
            && report::submit(&url, body).await.is_ok()
        {
            return;
        }
        update(&store, |b| {
            b.pending.merge(&batch);
            None
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daily_cap_survives_reopen_and_rolls_into_only_the_first_failure() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("quota.db");
        let store = Store::open(&path).unwrap();
        for _ in 0..3 {
            assert!(reserve(&store, 20, Category::Timeout).is_some());
        }
        drop(store);
        let store = Store::open(&path).unwrap();
        assert!(reserve(&store, 20, Category::Timeout).is_none());
        assert!(reserve(&store, 20, Category::Timeout).is_none());
        assert!(reserve(&store, 19, Category::Busy).is_none());
        let batch = reserve(&store, 22, Category::Missing).unwrap();
        assert_eq!(batch.0, [0, 2, 1, 0, 0, 1, 0, 0]);
        assert_eq!(
            reserve(&store, 22, Category::Timeout).unwrap().0,
            [0, 1, 0, 0, 0, 0, 0, 0]
        );
    }

    #[test]
    fn send_only_and_no_raw_text() {
        let error = Error::Busy("private payload".into());
        assert_eq!(category("agent.create", Some(&error)), None);
        assert_eq!(category("agent.send", None), None);
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("quota.db")).unwrap();
        let batch = reserve(&store, 1, category("agent.send", Some(&error)).unwrap()).unwrap();
        let draft = batch.draft();
        assert_eq!(draft.files, [("summary.txt".into(), "Busy: 1".into())]);
        assert!(!draft.description.contains("private"));
        store.kv_set(KEY, b"bad").unwrap();
        assert!(reserve(&store, 2, Category::Other).is_none());
    }

    #[tokio::test]
    async fn only_fresh_rejection_posts_a_signed_content_free_report() {
        use std::sync::Arc;
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
        let dir = tempfile::tempdir().unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut config = crate::DaemonConfig::new(dir.path());
        config.listen = false;
        config.cloud = false;
        config.agent = None;
        config.bind = "127.0.0.1:0".parse().unwrap();
        config.report_url = Some(format!("http://{}/report", listener.local_addr().unwrap()));
        let daemon = Daemon::start_with(
            config,
            Arc::new(crate::DefaultPlatform),
            Some(Arc::new(muster_core::SoftSigner::generate())),
        )
        .await
        .unwrap();
        for (id, result) in [
            ("ok", Ok("receipt".to_owned())),
            ("unknown", Err(Error::UnknownOutcome("sensitive".into()))),
            ("failed", Err(Error::Timeout("sensitive".into()))),
            ("failed", Err(Error::Timeout("sensitive".into()))),
        ] {
            crate::handler::ledgered(
                &daemon,
                id,
                "agent.send",
                "private-session",
                false,
                b"secret",
                async { result },
            )
            .await
            .unwrap();
        }
        let budget: Budget =
            serde_json::from_slice(&daemon.store().kv_get(KEY).unwrap().unwrap()).unwrap();
        assert_eq!(budget.attempts, 1);
        let opened = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            let (stream, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(stream);
            let mut len = 0;
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).await.unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                    len = n.trim().parse::<usize>().unwrap();
                }
            }
            let mut body = vec![0; len];
            reader.read_exact(&mut body).await.unwrap();
            let answer = r#"{"id":"fixture","issue_url":"https://example.com/issue"}"#;
            reader
                .get_mut()
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{answer}",
                        answer.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
            report::open(&body).unwrap()
        })
        .await
        .unwrap();
        assert_eq!(opened.device, daemon.device_id());
        assert_eq!(opened.manifest.network, None);
        assert_eq!(opened.files, [("summary.txt".into(), "Timeout: 1".into())]);
        assert_eq!(
            opened.manifest.description,
            "Automatic summary of rejected Agent sends.\n\nTimeout: 1"
        );
        daemon.shutdown().await;
    }
}
