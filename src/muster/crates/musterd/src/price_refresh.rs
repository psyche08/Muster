//! Daily price catalog refresh (ADR 0013). A desktop or server daemon fetches
//! the CC Switch model price table once a day and
//! installs them when they are valid and newer than the bundled snapshot.
//! The last download is kept beside the store, so a restart prices with it
//! at once and offline history never waits for the network.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use muster_agent::price_catalog;
use muster_core::DeviceKind;
use rand::Rng;

use crate::Daemon;

/// The last download, beside the store.
pub const CACHE: &str = "usage-prices.json";
/// One check a day.
const INTERVAL: Duration = Duration::from_secs(24 * 3600);
/// After a failed check, try again this much later.
const RETRY: Duration = Duration::from_secs(3600);
/// Sleeps are at most this long, so a Mac that slept through the due time
/// checks soon after it wakes.
const NAP: Duration = Duration::from_secs(3600);
/// The first check after start waits at least this long (a random point in
/// the range), so devices that start together do not fetch together.
const FIRST_DELAY: (u64, u64) = (60, 600);
/// Bound the upstream source and decline oversized responses.
const MAX_BYTES: usize = 4 * 1024 * 1024;

#[derive(serde::Serialize, serde::Deserialize)]
struct Cached {
    /// When the tables were last checked, in Unix seconds.
    checked: u64,
    prices: String,
    tiers: String,
}

/// Starts the refresh for a desktop or server daemon; a phone prices nothing.
pub(crate) fn spawn(daemon: &Arc<Daemon>) -> Option<tokio::task::JoinHandle<()>> {
    if daemon.kind() == DeviceKind::Phone {
        return None;
    }
    Some(tokio::spawn(run(daemon.config.dir.join(CACHE))))
}

async fn run(path: PathBuf) {
    let mut checked = load(&path);
    let first = rand::thread_rng().gen_range(FIRST_DELAY.0..=FIRST_DELAY.1);
    tokio::time::sleep(Duration::from_secs(first)).await;
    loop {
        let wait = due_in(checked, now());
        if !wait.is_zero() {
            tokio::time::sleep(wait.min(NAP)).await;
            continue;
        }
        match fetch().await {
            Ok((prices, tiers)) => {
                match price_catalog::install(&prices, &tiers) {
                    Ok(true) => log::info!("price catalog {}", price_catalog::date()),
                    Ok(false) => log::debug!("price catalog unchanged"),
                    Err(error) => {
                        log::warn!("price catalog refused: {error}");
                        checked = now().saturating_sub(INTERVAL.saturating_sub(RETRY).as_secs());
                        continue;
                    }
                }
                checked = now();
                save(&path, checked, prices, tiers);
            }
            Err(error) => {
                log::warn!("price catalog check: {error:#}");
                // Retry after `RETRY` rather than a whole day.
                checked = now().saturating_sub(INTERVAL.saturating_sub(RETRY).as_secs());
            }
        }
    }
}

/// How long until the next check, given the last one.
fn due_in(checked: u64, now: u64) -> Duration {
    let due = checked.saturating_add(INTERVAL.as_secs());
    Duration::from_secs(due.saturating_sub(now))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Installs the last download and returns when it was checked; 0 when there
/// is none or it no longer validates.
fn load(path: &Path) -> u64 {
    let Ok(bytes) = std::fs::read(path) else {
        return 0;
    };
    let Ok(cached) = serde_json::from_slice::<Cached>(&bytes) else {
        log::warn!("price catalog cache unreadable; checking again");
        return 0;
    };
    match price_catalog::install(&cached.prices, &cached.tiers) {
        Ok(_) if price_catalog::revision().starts_with("cc-switch-") => cached.checked,
        Ok(_) => 0,
        Err(error) => {
            log::warn!("price catalog cache refused: {error}");
            0
        }
    }
}

fn save(path: &Path, checked: u64, prices: String, tiers: String) {
    let cached = Cached {
        checked,
        prices,
        tiers,
    };
    let result = serde_json::to_vec(&cached)
        .map_err(std::io::Error::other)
        .and_then(|bytes| {
            let partial = path.with_extension("json.partial");
            std::fs::write(&partial, bytes)?;
            std::fs::rename(&partial, path)
        });
    if let Err(error) = result {
        log::warn!("price catalog cache: {error}");
    }
}

async fn fetch() -> anyhow::Result<(String, String)> {
    let client = crate::cloud_http::with_platform_trust(
        reqwest::Client::builder()
            .timeout(Duration::from_secs(120))
            .user_agent(concat!("musterd/", env!("CARGO_PKG_VERSION"))),
    )?
    .build()?;
    let source = text(&client, price_catalog::CC_SWITCH_URL).await?;
    let date = chrono::Utc::now().format("%Y-%m-%d").to_string();
    price_catalog::cc_switch(&source, &date).map_err(anyhow::Error::msg)
}

async fn text(client: &reqwest::Client, url: &str) -> anyhow::Result<String> {
    let mut response = client.get(url).send().await?.error_for_status()?;
    if response
        .content_length()
        .is_some_and(|n| n > MAX_BYTES as u64)
    {
        anyhow::bail!("{url}: larger than {MAX_BYTES} bytes");
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if bytes.len() + chunk.len() > MAX_BYTES {
            anyhow::bail!("CC Switch catalog too large");
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8(bytes)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_are_a_day_apart() {
        let day = INTERVAL.as_secs();
        assert_eq!(due_in(0, 1_000_000), Duration::ZERO);
        assert_eq!(due_in(1_000, 1_000), INTERVAL);
        assert_eq!(due_in(1_000, 1_000 + day - 5), Duration::from_secs(5));
        assert_eq!(due_in(1_000, 1_000 + 2 * day), Duration::ZERO);
    }

    #[test]
    fn a_missing_or_corrupt_cache_checks_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CACHE);
        assert_eq!(load(&path), 0);
        std::fs::write(&path, b"not json").unwrap();
        assert_eq!(load(&path), 0);
        // Implausible tables are refused, so the next check is not deferred.
        save(&path, 42, "{}".into(), "{}".into());
        assert_eq!(load(&path), 0);
    }

    /// Reaches the network: `cargo test -p musterd price_refresh -- --ignored`.
    #[tokio::test]
    #[ignore]
    async fn the_published_tables_download_and_validate() {
        let (prices, tiers) = fetch().await.unwrap();
        price_catalog::install(&prices, &tiers).unwrap();
    }
}
