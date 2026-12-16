//! Subscription quota windows read through each provider's own CLI
//! (ADR 0513). Muster holds no provider credential here: the CLI answers
//! under its own sign-in, and only window percentages and reset times are
//! kept. A probe sends no prompt, starts no saved conversation, and is
//! bounded in time and output.
use crate::cli::runtime::{child_path, program};
use serde_json::{Value, json};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

/// One provider window: the share used and when it resets.
#[derive(Debug, Clone, PartialEq)]
pub struct QuotaWindow {
    /// The name the menu shows, such as `Claude` or `Gemini`.
    pub provider: String,
    pub minutes: u32,
    /// 0–100.
    pub used_percent: f64,
    pub reset_unix: u64,
}

/// A provider CLI with a usage command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    /// Claude Code's `get_usage` control request.
    Claude,
    /// Antigravity's `agy usage`: its Gemini and other model groups.
    Antigravity,
    /// `grok usage --json`.
    Grok,
}

/// What one probe found.
#[derive(Debug, Clone, PartialEq)]
pub enum Reading {
    /// The CLI answered, perhaps with no windows: none apply to its sign-in.
    Windows(Vec<QuotaWindow>),
    /// No such CLI on this machine, or it has no usage command.
    Unavailable,
    /// The CLI did not answer usably in time.
    Failed,
}

const WEEK: u32 = 7 * 24 * 60;
const FIVE_HOURS: u32 = 5 * 60;
const MONTH: u32 = 30 * 24 * 60;
/// Output read from one probe: a usage reply is a few kilobytes.
const OUTPUT_LIMIT: u64 = 1024 * 1024;
const HELP_TIMEOUT: Duration = Duration::from_secs(10);
/// A cold start of Claude Code or Antigravity takes several seconds.
const USAGE_TIMEOUT: Duration = Duration::from_secs(30);
const CLAUDE_REQUEST: &str = "muster-quota";

/// Ask `source`'s CLI for its windows, from `home`.
pub async fn read(source: Source, home: &Path) -> Reading {
    match source {
        Source::Claude => claude(home).await,
        Source::Antigravity => antigravity(home).await,
        Source::Grok => grok(home).await,
    }
}

// ------------------------------------------------------------ probes

async fn command(program: &Path, home: &Path) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(program);
    cmd.current_dir(home)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(path) = child_path().await {
        cmd.env("PATH", path);
    }
    cmd
}

struct Output {
    success: bool,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

/// Run a command with no input; `None` when it does not finish in time.
async fn run(
    program: &Path,
    home: &Path,
    args: &[&str],
    env: &[(&str, &str)],
    timeout: Duration,
) -> Option<Output> {
    let mut cmd = command(program, home).await;
    cmd.args(args)
        .envs(env.iter().copied())
        .stdin(Stdio::null());
    let mut child = cmd.spawn().ok()?;
    let mut out = child.stdout.take()?.take(OUTPUT_LIMIT);
    let mut err = child.stderr.take()?.take(OUTPUT_LIMIT);
    let work = async {
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        let (a, b) = tokio::join!(out.read_to_end(&mut stdout), err.read_to_end(&mut stderr),);
        a.ok()?;
        b.ok()?;
        let status = child.wait().await.ok()?;
        Some(Output {
            success: status.success(),
            stdout,
            stderr,
        })
    };
    // On a timeout the child is dropped, and killed with it.
    tokio::time::timeout(timeout, work).await.ok().flatten()
}

/// Whether the CLI's help lists `name` among its commands. A CLI that
/// lacks one may take an unknown word for a prompt, so none is run blind.
async fn offers(program: &Path, home: &Path, name: &str, env: &[(&str, &str)]) -> Option<bool> {
    let help = run(program, home, &["--help"], env, HELP_TIMEOUT).await?;
    let text = [help.stdout, help.stderr].concat();
    Some(lists_command(&String::from_utf8_lossy(&text), name))
}

/// Claude Code answers `get_usage` on its stdio control channel with the
/// plan windows it reads under its own sign-in, without a model turn. Safe
/// mode keeps hooks, MCP servers and plugins from starting; nothing is
/// saved as a session.
async fn claude(home: &Path) -> Reading {
    let Some(program) = program::resolve("claude") else {
        return Reading::Unavailable;
    };
    let mut cmd = command(&program, home).await;
    cmd.args([
        "--print",
        "--verbose",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--safe-mode",
        "--no-session-persistence",
    ])
    .stdin(Stdio::piped())
    .stderr(Stdio::null());
    let Ok(mut child) = cmd.spawn() else {
        return Reading::Failed;
    };
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Reading::Failed;
    };
    let request = json!({
        "type": "control_request",
        "request_id": CLAUDE_REQUEST,
        "request": {"subtype": "get_usage"},
    });
    let answer = async {
        stdin
            .write_all(format!("{request}\n").as_bytes())
            .await
            .ok()?;
        stdin.flush().await.ok()?;
        let mut lines = BufReader::new(stdout.take(OUTPUT_LIMIT)).lines();
        while let Some(line) = lines.next_line().await.ok()? {
            if let Some(reading) = claude_answer(&line) {
                return Some(reading);
            }
        }
        None
    };
    let reading = tokio::time::timeout(USAGE_TIMEOUT, answer)
        .await
        .ok()
        .flatten()
        .unwrap_or(Reading::Failed);
    let _ = child.start_kill();
    let _ = child.wait().await;
    reading
}

async fn antigravity(home: &Path) -> Reading {
    // Keep a quota probe from updating the CLI underneath it.
    const ENV: &[(&str, &str)] = &[("AGY_CLI_DISABLE_AUTO_UPDATE", "true")];
    let Some(program) = program::resolve_executable("agy") else {
        return Reading::Unavailable;
    };
    match offers(&program, home, "usage", ENV).await {
        Some(true) => {}
        Some(false) => return Reading::Unavailable,
        None => return Reading::Failed,
    }
    let args = ["usage", "--output-format", "json"];
    match run(&program, home, &args, ENV, USAGE_TIMEOUT).await {
        Some(out) if out.success => {
            antigravity_windows(&out.stdout).map_or(Reading::Failed, Reading::Windows)
        }
        _ => Reading::Failed,
    }
}

async fn grok(home: &Path) -> Reading {
    let Some(program) = program::resolve_executable("grok") else {
        return Reading::Unavailable;
    };
    match offers(&program, home, "usage", &[]).await {
        Some(true) => {}
        Some(false) => return Reading::Unavailable,
        None => return Reading::Failed,
    }
    match run(&program, home, &["usage", "--json"], &[], USAGE_TIMEOUT).await {
        Some(out) if out.success => {
            grok_windows(&out.stdout).map_or(Reading::Failed, Reading::Windows)
        }
        _ => Reading::Failed,
    }
}

// ----------------------------------------------------------- parsing

/// Whether a CLI's help text lists `name` as a command: an indented entry
/// under a heading such as `Commands:` or `Available subcommands:`.
pub fn lists_command(help: &str, name: &str) -> bool {
    let mut listing = false;
    for line in help.lines() {
        let indented = line.starts_with([' ', '\t']);
        let trimmed = line.trim();
        if !indented && !trimmed.is_empty() {
            listing = trimmed.ends_with(':') && trimmed.to_ascii_lowercase().contains("command");
        } else if listing && trimmed.split_whitespace().next() == Some(name) {
            return true;
        }
    }
    false
}

/// A share used, 0–100. A window over its limit has none left.
fn used(value: &Value) -> Option<f64> {
    let used = value.as_f64()?;
    (used.is_finite() && used >= 0.0).then(|| used.min(100.0))
}

fn reset(value: &Value) -> Option<u64> {
    Some(crate::model::parse_ts(value.as_str()?)).filter(|&t| t > 0)
}

/// A provider-supplied model or group name, kept only when it is short and
/// plain enough to show as a label.
fn label(value: &str) -> Option<&str> {
    let value = value.trim();
    let plain = value
        .chars()
        .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '.' | '-' | '&' | '/'));
    (!value.is_empty() && value.chars().count() <= 32 && plain).then_some(value)
}

fn push(windows: &mut Vec<QuotaWindow>, provider: String, minutes: u32, used: f64, reset: u64) {
    if !windows
        .iter()
        .any(|w| w.provider == provider && w.minutes == minutes)
    {
        windows.push(QuotaWindow {
            provider,
            minutes,
            used_percent: used,
            reset_unix: reset,
        });
    }
}

/// The reading in a Claude Code `control_response` line for our request.
fn claude_answer(line: &str) -> Option<Reading> {
    if !line.contains(CLAUDE_REQUEST) {
        return None;
    }
    let v: Value = serde_json::from_str(line).ok()?;
    let response = &v["response"];
    if v["type"] != "control_response" || response["request_id"] != CLAUDE_REQUEST {
        return None;
    }
    Some(if response["subtype"] == "success" {
        Reading::Windows(claude_windows(&response["response"]))
    } else {
        Reading::Failed
    })
}

/// Windows of a `get_usage` response: utilization is 0–100 and `resets_at`
/// an RFC 3339 time. None when plan limits do not apply to the sign-in.
pub fn claude_windows(usage: &Value) -> Vec<QuotaWindow> {
    let mut windows = Vec::new();
    if usage["rate_limits_available"] != true {
        return windows;
    }
    let limits = &usage["rate_limits"];
    let fixed = [
        ("five_hour", "Claude", FIVE_HOURS),
        ("seven_day", "Claude", WEEK),
        ("seven_day_opus", "Claude Opus", WEEK),
        ("seven_day_sonnet", "Claude Sonnet", WEEK),
    ];
    for (key, provider, minutes) in fixed {
        let w = &limits[key];
        if let (Some(u), Some(r)) = (used(&w["utilization"]), reset(&w["resets_at"])) {
            push(&mut windows, provider.into(), minutes, u, r);
        }
    }
    // Weekly limits some models have to themselves, such as Fable's.
    for w in limits["model_scoped"]
        .as_array()
        .into_iter()
        .flatten()
        .take(8)
    {
        if let (Some(name), Some(u), Some(r)) = (
            w["display_name"].as_str().and_then(label),
            used(&w["utilization"]),
            reset(&w["resets_at"]),
        ) {
            push(&mut windows, format!("Claude {name}"), WEEK, u, r);
        }
    }
    windows
}

/// Windows of `agy usage --output-format json`: groups of models that share
/// a weekly and a five-hour limit, each bucket with the fraction remaining.
/// `None` when no line is a successful usage reply.
pub fn antigravity_windows(stdout: &[u8]) -> Option<Vec<QuotaWindow>> {
    let data = String::from_utf8_lossy(stdout)
        .lines()
        .filter(|l| l.trim_start().starts_with('{'))
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|v| v["status"] == "SUCCESS" && v["command"]["name"] == "usage")?
        .get("command")?
        .get("data")?
        .clone();
    let mut windows = Vec::new();
    for group in data["groups"].as_array()?.iter().take(16) {
        let Some(name) = group["name"].as_str().and_then(label) else {
            continue;
        };
        let buckets = group["buckets"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let gemini = buckets
            .iter()
            .any(|b| b["id"].as_str().is_some_and(|id| id.starts_with("gemini-")));
        let provider = if gemini {
            "Gemini".to_owned()
        } else {
            let short = name
                .strip_suffix(" models")
                .or_else(|| name.strip_suffix(" Models"))
                .unwrap_or(name);
            format!("Antigravity {short}")
        };
        for bucket in buckets.iter().take(8) {
            // A disabled bucket is unmetered, not unused.
            if bucket["disabled"] == true {
                continue;
            }
            let minutes = match bucket["window"].as_str() {
                Some("weekly") => WEEK,
                Some("5h") => FIVE_HOURS,
                _ => continue,
            };
            let Some(fraction) = bucket["remaining_fraction"].as_f64() else {
                continue;
            };
            if !(0.0..=1.0).contains(&fraction) {
                continue;
            }
            // Unused windows carry no reset time; nothing to count down.
            if let Some(r) = reset(&bucket["reset_time"]) {
                push(
                    &mut windows,
                    provider.clone(),
                    minutes,
                    (1.0 - fraction) * 100.0,
                    r,
                );
            }
        }
    }
    Some(windows)
}

/// The window of `grok usage --json`: one weekly or monthly share used.
/// `None` when the output holds no successful reply.
pub fn grok_windows(stdout: &[u8]) -> Option<Vec<QuotaWindow>> {
    let text = String::from_utf8_lossy(stdout);
    let (start, end) = (text.find('{')?, text.rfind('}')?);
    let v: Value = serde_json::from_str(text.get(start..=end)?).ok()?;
    if v["status"] != "ok" {
        return None;
    }
    let used = used(&v["usedPercent"])?;
    let monthly = v["period"]
        .as_str()
        .is_some_and(|p| p.trim().eq_ignore_ascii_case("monthly"));
    let minutes = if monthly { MONTH } else { WEEK };
    Some(
        reset(&v["resetsAt"])
            .map(|r| QuotaWindow {
                provider: "Grok".into(),
                minutes,
                used_percent: used,
                reset_unix: r,
            })
            .into_iter()
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const RESET: &str = "2026-12-20T20:00:00.294421+00:00";
    const RESET_UNIX: u64 = 1_797_796_800;

    #[test]
    fn claude_windows_come_from_get_usage_and_skip_absent_or_unavailable_ones() {
        let usage = json!({
            "subscription_type": "max",
            "rate_limits_available": true,
            "rate_limits": {
                "five_hour": null,
                "seven_day": {"utilization": 26, "resets_at": RESET},
                "seven_day_opus": {"utilization": 130, "resets_at": RESET},
                "seven_day_sonnet": {"utilization": null, "resets_at": null},
                "model_scoped": [
                    {"display_name": "Fable", "utilization": 0, "resets_at": "2026-12-20T20:00:00Z"},
                    {"display_name": "<script>", "utilization": 3, "resets_at": RESET},
                ],
            },
            "behaviors": {"day": {}},
        });
        let windows = claude_windows(&usage);
        let shown: Vec<_> = windows
            .iter()
            .map(|w| (w.provider.as_str(), w.minutes, w.used_percent, w.reset_unix))
            .collect();
        assert_eq!(
            shown,
            [
                ("Claude", WEEK, 26.0, RESET_UNIX),
                ("Claude Opus", WEEK, 100.0, RESET_UNIX),
                ("Claude Fable", WEEK, 0.0, RESET_UNIX),
            ]
        );
        let api_key = json!({"rate_limits_available": false, "rate_limits": null});
        assert!(claude_windows(&api_key).is_empty());
    }

    #[test]
    fn only_our_successful_control_response_is_a_claude_reading() {
        let other = r#"{"type":"control_response","response":{"subtype":"success","request_id":"other","response":{}}}"#;
        assert_eq!(claude_answer(other), None);
        assert_eq!(claude_answer(r#"{"type":"system","subtype":"init"}"#), None);
        let failed = r#"{"type":"control_response","response":{"subtype":"error","request_id":"muster-quota","error":"x"}}"#;
        assert_eq!(claude_answer(failed), Some(Reading::Failed));
        let ok = r#"{"type":"control_response","response":{"subtype":"success","request_id":"muster-quota","response":{"rate_limits_available":true,"rate_limits":{"five_hour":{"utilization":40.5,"resets_at":"2026-12-16T12:00:00Z"}}}}}"#;
        let Some(Reading::Windows(windows)) = claude_answer(ok) else {
            panic!("no windows");
        };
        assert_eq!(
            (windows[0].minutes, windows[0].used_percent),
            (FIVE_HOURS, 40.5)
        );
    }

    #[test]
    fn antigravity_groups_become_gemini_and_named_windows() {
        let out = br#"warming up
{"conversation_id":"","status":"SUCCESS","response":"text","num_turns":0,"command":{"name":"usage","data":{"groups":[{"name":"Gemini Models","buckets":[{"id":"gemini-weekly","window":"weekly","remaining_fraction":0.75,"reset_time":"2026-12-20T20:00:00Z"},{"id":"gemini-5h","window":"5h","remaining_fraction":1,"reset_time":"2026-12-16T12:00:00Z"},{"id":"gemini-daily","window":"daily","remaining_fraction":0.5,"reset_time":"2026-12-17T00:00:00Z"}]},{"name":"Claude and GPT models","buckets":[{"id":"3p-weekly","window":"weekly","remaining_fraction":1},{"id":"3p-5h","window":"5h","remaining_fraction":0.1,"reset_time":"2026-12-16T12:00:00Z","disabled":true},{"id":"3p-5h","window":"5h","remaining_fraction":0.4,"reset_time":"2026-12-16T12:00:00Z"}]}]}}}
"#;
        let windows = antigravity_windows(out).unwrap();
        let shown: Vec<_> = windows
            .iter()
            .map(|w| (w.provider.as_str(), w.minutes, w.used_percent.round()))
            .collect();
        assert_eq!(
            shown,
            [
                ("Gemini", WEEK, 25.0),
                ("Gemini", FIVE_HOURS, 0.0),
                ("Antigravity Claude and GPT", FIVE_HOURS, 60.0),
            ]
        );
        assert_eq!(antigravity_windows(br#"{"status":"ERROR"}"#), None);
        let print = br#"{"status":"SUCCESS","command":{"name":"chat","data":{"groups":[]}}}"#;
        assert_eq!(antigravity_windows(print), None);
    }

    #[test]
    fn grok_reports_one_weekly_or_monthly_window() {
        let weekly = br#"{"status":"ok","plan":"SuperGrok","period":"weekly","usedPercent":12.5,"resetsAt":"2026-12-20T20:00:00Z"}"#;
        assert_eq!(
            grok_windows(weekly),
            Some(vec![QuotaWindow {
                provider: "Grok".into(),
                minutes: WEEK,
                used_percent: 12.5,
                reset_unix: RESET_UNIX,
            }])
        );
        let monthly = b"\x1b[0m{\"status\":\"ok\",\"period\":\"Monthly\",\"usedPercent\":3,\"resetsAt\":\"2026-12-31T00:00:00Z\"}\n";
        assert_eq!(grok_windows(monthly).unwrap()[0].minutes, MONTH);
        assert_eq!(grok_windows(br#"{"status":"error","usedPercent":3}"#), None);
        assert_eq!(grok_windows(b"Unknown command: usage"), None);
    }

    #[test]
    fn a_usage_command_counts_only_when_its_help_lists_it() {
        let agy = "Usage of antigravity:\n  --print   Run a prompt\n\nAvailable subcommands:\n  acp     Start ACP\n  usage   Show account quota usage\n";
        assert!(lists_command(agy, "usage"));
        let grok = "Usage: grok [options]\n\nOptions:\n  usage   not a command\nCommands:\n  login   Sign in\n";
        assert!(!lists_command(grok, "usage"));
        assert!(lists_command(
            "Commands:\n  usage [options]  Show usage\n",
            "usage"
        ));
    }

    /// Asks the CLIs installed here: `cargo test -p muster-agent --lib
    /// provider_quota::tests::installed -- --ignored --nocapture`. Prints
    /// only provider names, spans and whether a reset is known.
    #[tokio::test]
    #[ignore = "runs the provider CLIs installed on this machine"]
    async fn installed() {
        let home = std::env::home_dir().expect("home");
        for source in [Source::Claude, Source::Antigravity, Source::Grok] {
            let shown = match read(source, &home).await {
                Reading::Windows(windows) => format!(
                    "{:?}",
                    windows
                        .iter()
                        .map(|w| (w.provider.as_str(), w.minutes, w.reset_unix > 0))
                        .collect::<Vec<_>>()
                ),
                other => format!("{other:?}"),
            };
            println!("{source:?}: {shown}");
        }
    }
}
