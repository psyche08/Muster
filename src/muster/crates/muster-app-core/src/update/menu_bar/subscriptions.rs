//! Read bounded local usage observations off the reducer thread, and ask the
//! provider CLIs installed here for their windows (ADR 0513). Never read
//! account credentials or send transcript data over the network.
use super::*;
use muster_agent::provider_quota::{self as quota, Reading, Source};
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};
use std::sync::Mutex;
type Window = app::SubscriptionWindow;

/// The provider CLIs asked, in the menu's order after Claude and Codex, and
/// how long each answer stands: the Claude usage endpoint refuses frequent
/// reads, and each probe starts a CLI.
const SOURCES: [(Source, u64); 3] = [
    (Source::Claude, 10 * 60),
    (Source::Antigravity, 5 * 60),
    (Source::Grok, 5 * 60),
];
/// After a CLI turned out missing or without a usage command.
const UNAVAILABLE_RETRY: u64 = 60 * 60;
/// After a CLI did not answer; what it said before still stands.
const FAILED_RETRY: u64 = 10 * 60;

/// A window and when it was observed, in unix seconds.
#[derive(Clone, Debug)]
struct Observed {
    at: u64,
    window: Window,
}

/// The last answer of one provider CLI, and when to ask it again.
#[derive(Debug)]
struct Probe {
    windows: Vec<Observed>,
    next: u64,
    running: bool,
}

impl Probe {
    const fn new() -> Self {
        Self {
            windows: Vec::new(),
            next: 0,
            running: false,
        }
    }
}

type Probes = [Probe; SOURCES.len()];
/// Shared by every panel opening in this process, so reopening the panel
/// does not start the CLIs again.
static PROBES: Mutex<Probes> = Mutex::new([const { Probe::new() }; SOURCES.len()]);

fn probes() -> std::sync::MutexGuard<'static, Probes> {
    PROBES.lock().unwrap_or_else(|e| e.into_inner())
}

fn now() -> u64 {
    super::super::desk::now_ms() / 1000
}

/// Send what is known at once, then again after any probe that was due.
pub(super) fn refresh(ctx: &Ctx, epoch: u64) {
    if !cfg!(target_os = "macos") || cfg!(test) {
        return;
    }
    let tx = ctx.tx.clone();
    tokio::spawn(async move {
        let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
            return;
        };
        let send = |files: &[Observed]| {
            let windows = merge(&probes(), files, now());
            let _ = tx.send(loop_message(Msg::MenuSubscriptions { epoch, windows }));
        };
        let files = {
            let (home, now) = (home.clone(), now());
            tokio::task::spawn_blocking(move || read(&home, now))
                .await
                .unwrap_or_default()
        };
        send(&files);
        let due = claim(&mut probes(), now());
        if due.is_empty() {
            return;
        }
        let runs: Vec<_> = due
            .into_iter()
            .map(|source| {
                let home = home.clone();
                (
                    source,
                    tokio::spawn(async move { quota::read(source, &home).await }),
                )
            })
            .collect();
        for (source, run) in runs {
            let reading = run.await.unwrap_or(Reading::Failed);
            record(&mut probes(), source, reading, now());
        }
        send(&files);
    });
}

/// The sources due to be asked; each is marked running until recorded.
fn claim(probes: &mut Probes, now: u64) -> Vec<Source> {
    SOURCES
        .iter()
        .zip(probes.iter_mut())
        .filter(|(_, p)| !p.running && p.next <= now)
        .map(|((source, _), p)| {
            p.running = true;
            *source
        })
        .collect()
}

fn record(probes: &mut Probes, source: Source, reading: Reading, now: u64) {
    let Some(i) = SOURCES.iter().position(|(s, _)| *s == source) else {
        return;
    };
    let probe = &mut probes[i];
    probe.running = false;
    probe.next = now
        + match reading {
            Reading::Windows(windows) => {
                probe.windows = windows
                    .into_iter()
                    .filter_map(|w| {
                        let window = window(
                            &w.provider,
                            w.minutes.into(),
                            w.used_percent,
                            w.reset_unix,
                            now,
                        )?;
                        Some(Observed { at: now, window })
                    })
                    .collect();
                SOURCES[i].1
            }
            Reading::Unavailable => {
                probe.windows.clear();
                UNAVAILABLE_RETRY
            }
            Reading::Failed => FAILED_RETRY,
        };
}

/// Claude's probed windows, then the files' (Claude's status line, Codex),
/// then the other probes'. Of two observations of one provider window the
/// later stands; an expired one is dropped.
fn merge(probes: &Probes, files: &[Observed], now: u64) -> Vec<Window> {
    let (claude, others) = probes.split_at(1);
    let observed = claude
        .iter()
        .flat_map(|p| &p.windows)
        .chain(files)
        .chain(others.iter().flat_map(|p| &p.windows));
    let mut kept: Vec<&Observed> = Vec::new();
    for o in observed.filter(|o| o.window.reset_unix > now) {
        let same = kept.iter_mut().find(|k| {
            k.window.provider == o.window.provider && k.window.minutes == o.window.minutes
        });
        match same {
            Some(k) if k.at < o.at => *k = o,
            Some(_) => {}
            None => kept.push(o),
        }
    }
    kept.into_iter().map(|o| o.window.clone()).collect()
}

fn window(provider: &str, minutes: u64, used: f64, reset_unix: u64, now: u64) -> Option<Window> {
    if !(1..=44640).contains(&minutes)
        || !(0.0..=100.0).contains(&used)
        || reset_unix <= now
        || reset_unix > now.saturating_add(minutes * 60 + 300)
    {
        return None;
    }
    Some(Window {
        provider: provider.into(),
        minutes: minutes as u32,
        remaining: 100.0 - used,
        reset_unix,
    })
}

fn json_window(
    provider: &str,
    minutes: u64,
    used: &Value,
    reset: &Value,
    now: u64,
) -> Option<Window> {
    window(provider, minutes, used.as_f64()?, reset.as_u64()?, now)
}

fn codex(line: &[u8], now: u64) -> Option<Vec<Window>> {
    if line.len() > 32 * 1024 || !line.windows(13).any(|s| s == br#""rate_limits""#) {
        return None;
    }
    let v: Value = serde_json::from_slice(line).ok()?;
    let p = &v["payload"];
    let rates = &p["rate_limits"];
    if v["type"] != "event_msg" || p["type"] != "token_count" || rates["limit_id"] != "codex" {
        return None;
    }
    Some(
        ["primary", "secondary"]
            .into_iter()
            .filter_map(|k| {
                let r = &rates[k];
                json_window(
                    "Codex",
                    r["window_minutes"].as_u64()?,
                    &r["used_percent"],
                    &r["resets_at"],
                    now,
                )
            })
            .collect(),
    )
}

fn claude(v: &Value, now: u64) -> Vec<Window> {
    [("five_hour", 300), ("seven_day", 10080)]
        .into_iter()
        .filter_map(|(key, minutes)| {
            let r = &v[key];
            json_window(
                "Claude",
                minutes,
                &r["used_percentage"],
                &r["resets_at"],
                now,
            )
        })
        .collect()
}

fn days(root: &Path) -> Vec<PathBuf> {
    let mut paths = vec![root.to_path_buf()];
    for width in [4, 2, 2] {
        paths = paths
            .iter()
            .filter_map(|p| std::fs::read_dir(p).ok())
            .flatten()
            .flatten()
            .filter(|e| {
                let name = e.file_name();
                name.len() == width
                    && name.as_encoded_bytes().iter().all(u8::is_ascii_digit)
                    && e.file_type().is_ok_and(|t| t.is_dir())
            })
            .map(|e| e.path())
            .collect();
        paths.sort_unstable_by(|a, b| b.cmp(a));
        paths.truncate(if width == 4 { 2 } else { 8 });
    }
    paths
}

fn unix(time: std::time::SystemTime) -> u64 {
    time.duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Windows from Claude's status line file and the latest Codex session,
/// each observed when its file last changed.
fn read(home: &Path, now: u64) -> Vec<Observed> {
    let mut result = Vec::new();
    let status = home.join(".claude/muster-rate-limits.json");
    if let Ok(meta) = status.symlink_metadata()
        && meta.is_file()
        && meta.len() <= 4096
        && let Ok(data) = std::fs::read(status)
        && let Ok(v) = serde_json::from_slice(&data)
    {
        let at = meta.modified().map_or(0, unix);
        result.extend(
            claude(&v, now)
                .into_iter()
                .map(|window| Observed { at, window }),
        );
    }
    let mut sessions = Vec::new();
    for day in days(&home.join(".codex/sessions")) {
        let Ok(entries) = std::fs::read_dir(day) else {
            continue;
        };
        for entry in entries.flatten().take(2048) {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("rollout-")
                && name.ends_with(".jsonl")
                && entry.file_type().is_ok_and(|t| t.is_file())
                && let Ok(time) = entry.metadata().and_then(|m| m.modified())
            {
                sessions.push((time, entry.path()));
            }
        }
    }
    sessions.sort_unstable_by_key(|s| std::cmp::Reverse(s.0));
    for (time, path) in sessions.iter().take(8) {
        let Ok(mut file) = std::fs::File::open(path) else {
            continue;
        };
        let Ok(len) = file.metadata().map(|m| m.len()) else {
            continue;
        };
        let mut data = Vec::new();
        const LIMIT: u64 = 512 * 1024;
        if file
            .seek(SeekFrom::Start(len.saturating_sub(LIMIT)))
            .is_ok()
            && file.take(LIMIT).read_to_end(&mut data).is_ok()
            && let Some(windows) = data
                .rsplit(|&b| b == b'\n')
                .find_map(|line| codex(line, now))
        {
            let at = unix(*time);
            result.extend(windows.into_iter().map(|window| Observed { at, window }));
            break;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_come_from_the_provider_not_position_or_token_cost() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join(".codex/sessions/2026/12/01");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("rollout-example.jsonl"),br#"{"type":"event_msg","payload":{"type":"token_count","rate_limits":{"limit_id":"codex","primary":{"window_minutes":10080,"used_percent":23.5,"resets_at":5555}}}}
{"type":"event_msg","payload":{"type":"token_count","rate_limits":{"limit_id":"other","primary":{"window_minutes":300,"used_percent":3,"resets_at":3333}}}}
"#).unwrap();
        std::fs::create_dir_all(temp.path().join(".claude")).unwrap();
        std::fs::write(temp.path().join(".claude/muster-rate-limits.json"),br#"{"five_hour":{"used_percentage":100,"resets_at":4444},"seven_day":{"used_percentage":104,"resets_at":5555}}"#).unwrap();
        let windows: Vec<_> = read(temp.path(), 2222)
            .into_iter()
            .map(|o| o.window)
            .collect();
        assert_eq!(windows.len(), 2);
        assert_eq!(
            (windows[0].provider.as_str(), windows[0].remaining),
            ("Claude", 0.0)
        );
        assert_eq!((windows[1].minutes, windows[1].remaining), (10080, 76.5));
        assert!(read(temp.path(), 5555).is_empty());
    }
    fn sample(provider: &str, minutes: u32, used: f64, reset_unix: u64) -> quota::QuotaWindow {
        quota::QuotaWindow {
            provider: provider.into(),
            minutes,
            used_percent: used,
            reset_unix,
        }
    }

    /// A probe runs once until it is recorded; its answer stands for its
    /// interval, a failure keeps the last answer, and a missing CLI clears
    /// it and is asked again much later.
    #[test]
    fn probes_are_claimed_once_and_answers_stand_until_due() {
        let mut probes = [const { Probe::new() }; SOURCES.len()];
        let all = [Source::Claude, Source::Antigravity, Source::Grok];
        assert_eq!(claim(&mut probes, 1000), all);
        assert!(claim(&mut probes, 1000).is_empty());
        let gemini = sample("Gemini", 10080, 25.0, 9000);
        record(
            &mut probes,
            Source::Antigravity,
            Reading::Windows(vec![gemini]),
            1000,
        );
        record(&mut probes, Source::Claude, Reading::Failed, 1000);
        record(&mut probes, Source::Grok, Reading::Unavailable, 1000);
        assert!(claim(&mut probes, 1299).is_empty());
        assert_eq!(claim(&mut probes, 1300), [Source::Antigravity]);
        record(&mut probes, Source::Antigravity, Reading::Failed, 1300);
        assert_eq!(probes[1].windows[0].window.remaining, 75.0);
        assert_eq!(claim(&mut probes, 1600), [Source::Claude]);
        assert_eq!(
            claim(&mut probes, 4600),
            [Source::Antigravity, Source::Grok]
        );
    }

    /// A probe window outside its own span or past its reset is not kept,
    /// and of two observations of one window the later one is shown, in
    /// Claude, Codex, then the other providers' order.
    #[test]
    fn merged_windows_keep_the_latest_observation_in_provider_order() {
        let mut probes = [const { Probe::new() }; SOURCES.len()];
        claim(&mut probes, 1000);
        let claude = vec![
            sample("Claude", 10080, 26.0, 5000),
            sample("Claude", 300, 10.0, 1000 + 7 * 24 * 3600),
            sample("Claude Fable", 10080, 0.0, 6000),
        ];
        record(&mut probes, Source::Claude, Reading::Windows(claude), 1000);
        let grok = vec![sample("Grok", 43200, 3.0, 7000)];
        record(&mut probes, Source::Grok, Reading::Windows(grok), 1000);
        let file = |provider: &str, minutes, remaining, at| Observed {
            at,
            window: Window {
                provider: String::from(provider),
                minutes,
                remaining,
                reset_unix: 5000,
            },
        };
        let files = [
            file("Claude", 10080, 50.0, 900),
            file("Codex", 10080, 40.0, 900),
        ];
        let shown = |files: &[Observed], now| -> Vec<(String, u32, f64)> {
            merge(&probes, files, now)
                .into_iter()
                .map(|w| (w.provider, w.minutes, w.remaining))
                .collect()
        };
        let older = shown(&files, 1100);
        let expected = [
            ("Claude", 10080, 74.0),
            ("Claude Fable", 10080, 100.0),
            ("Codex", 10080, 40.0),
            ("Grok", 43200, 97.0),
        ];
        let expected: Vec<_> = expected
            .iter()
            .map(|(p, m, r)| (p.to_string(), *m, *r))
            .collect();
        assert_eq!(older, expected);
        let newer = [file("Claude", 10080, 50.0, 1200)];
        assert_eq!(shown(&newer, 1300)[0], ("Claude".into(), 10080, 50.0));
        assert_eq!(shown(&[], 6500), [("Grok".to_string(), 43200, 97.0)]);
    }
}
