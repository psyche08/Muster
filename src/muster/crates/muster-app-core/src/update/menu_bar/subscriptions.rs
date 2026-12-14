//! Read bounded local usage observations off the reducer thread. Never query
//! account credentials or send transcript data over the network.
use super::*;
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};
type Window = app::SubscriptionWindow;

pub(super) fn refresh(ctx: &Ctx, epoch: u64) {
    if !cfg!(target_os = "macos") || cfg!(test) {
        return;
    }
    let tx = ctx.tx.clone();
    tokio::task::spawn_blocking(move || {
        let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
            return;
        };
        let windows = read(&home, super::super::desk::now_ms() / 1000);
        let _ = tx.send(loop_message(Msg::MenuSubscriptions { epoch, windows }));
    });
}

fn window(provider: &str, minutes: u64, used: &Value, reset: &Value, now: u64) -> Option<Window> {
    let used = used.as_f64()?;
    let reset_unix = reset.as_u64()?;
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
                window(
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
            window(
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

fn read(home: &Path, now: u64) -> Vec<Window> {
    let mut result = Vec::new();
    let status = home.join(".claude/muster-rate-limits.json");
    if status
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= 4096)
        && let Ok(data) = std::fs::read(status)
        && let Ok(v) = serde_json::from_slice(&data)
    {
        result.extend(claude(&v, now));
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
    sessions.sort_unstable_by(|a, b| b.0.cmp(&a.0));
    for (_, path) in sessions.iter().take(8) {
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
            result.extend(windows);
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
        let windows = read(temp.path(), 2222);
        assert_eq!(windows.len(), 2);
        assert_eq!(
            (windows[0].provider.as_str(), windows[0].remaining),
            ("Claude", 0.0)
        );
        assert_eq!((windows[1].minutes, windows[1].remaining), (10080, 76.5));
        assert!(read(temp.path(), 5555).is_empty());
    }
}
