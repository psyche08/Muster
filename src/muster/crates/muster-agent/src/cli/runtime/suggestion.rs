//! The CLI's own suggested next prompt for sessions Muster runs (ADR 0413).
//!
//! Codex: after a completed turn of a watched session, one `thread/sample`
//! on the thread the child already has loaded, as the desktop app asks for
//! its composer prediction; it adds no turn or item to the thread. Claude
//! Code: `--prompt-suggestions` sends a `prompt_suggestion` after each turn,
//! paused while no client watches the session.
use super::*;
use crate::prediction::Failure;

/// The first app-server with `thread/sample` (the version the Codex desktop
/// app gates it on).
const THREAD_SAMPLE: &str = "0.164.0-alpha.11";
/// The longest a sample may take.
const SAMPLE_DEADLINE: Duration = Duration::from_secs(60);
/// The longest Claude may take to confirm a pause.
const PAUSE_DEADLINE: Duration = Duration::from_secs(5);

/// The version in an app-server `userAgent` (`<client>/<version> (<os>) …`).
pub(super) fn codex_version(user_agent: &str) -> String {
    user_agent
        .split_once('/')
        .and_then(|(_, rest)| rest.split_whitespace().next())
        .unwrap_or_default()
        .to_owned()
}

/// `major.minor.patch` and an optional `-<label>.<n>` prerelease number.
fn parts(version: &str) -> Option<([u64; 3], Option<u64>)> {
    let (core, pre) = match version.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (version, None),
    };
    let mut numbers = core.split('.').map(|n| n.parse::<u64>().ok());
    let core = [numbers.next()??, numbers.next()??, numbers.next()??];
    let pre = match pre {
        Some(pre) => Some(pre.rsplit('.').next()?.parse().ok()?),
        None => None,
    };
    Some((core, pre))
}

/// Whether `version` is `minimum` or later; an unreadable version is tried.
fn at_least(version: &str, minimum: &str) -> bool {
    use std::cmp::Ordering::*;
    let (Some((a, a_pre)), Some((b, b_pre))) = (parts(version), parts(minimum)) else {
        return true;
    };
    a.cmp(&b).then(match (a_pre, b_pre) {
        (None, None) => Equal,
        (None, Some(_)) => Greater,
        (Some(_), None) => Less,
        (Some(x), Some(y)) => x.cmp(&y),
    }) != Less
}

impl NativeRuntime {
    fn is_watched(&self, id: &str) -> bool {
        self.watched.lock().unwrap().contains(id)
    }

    /// The sessions clients watch now. Claude children of sessions that
    /// gained or lost their last watcher resume or pause their suggestions.
    pub(in crate::cli) fn watch(&self, sessions: HashSet<String>) {
        let changed: Vec<(String, bool)> = {
            let mut watched = self.watched.lock().unwrap();
            let changed = watched
                .symmetric_difference(&sessions)
                .map(|id| (id.clone(), sessions.contains(id)))
                .collect();
            *watched = sessions;
            changed
        };
        let Some(runtime) = self.owner.upgrade().filter(|_| !changed.is_empty()) else {
            return;
        };
        tokio::spawn(async move {
            for (id, watched) in changed {
                let process = runtime.running.lock().await.get(&id).cloned();
                if let Some(process) = process.filter(|p| p.suggestions.load(Ordering::Acquire)) {
                    pause(&process, !watched).await;
                }
            }
        });
    }

    /// A Claude child started with suggestions for a session nobody
    /// watches pauses them: each costs a request on the person's account.
    pub(super) async fn pause_unwatched(&self, id: &str, process: &Process) {
        if !self.is_watched(id) {
            pause(process, true).await;
        }
    }

    /// Codex: asks for the suggestion after `turn` completed, when a client
    /// watches the session and the app-server can sample.
    pub(super) fn want_sample(&self, id: &str, turn: &str) {
        let Ok(s) = self.session(id) else {
            return;
        };
        // Not on the CatBoss route until it is checked there.
        if turn.is_empty() || !s.catboss_model.is_empty() || !self.is_watched(id) {
            return;
        }
        let Some(runtime) = self.owner.upgrade() else {
            return;
        };
        let (id, turn) = (id.to_owned(), turn.to_owned());
        let _ = self.update(&id, |s| {
            s.clear_suggestion();
            s.suggestion_turn = turn.clone();
            s.suggestion_state = "pending".into();
            s.sampling = true;
        });
        tokio::spawn(async move {
            let process = runtime.running.lock().await.get(&id).cloned();
            let outcome = match process {
                Some(process) => runtime.sample(&id, &turn, &process).await,
                None => Err("exited"),
            };
            if let Err(class) = outcome {
                // Once per turn, never with any text.
                log::info!(
                    "composer suggestion unavailable for CLI session {id} turn {turn}: {class}"
                );
            }
            let _ = runtime.update(&id, |s| {
                s.sampling = false;
                // A newer turn, or a send, made it stale.
                if s.suggestion_turn != turn || !s.turn.is_empty() || s.state == "running" {
                    return;
                }
                (s.suggestion, s.suggestion_state) = match outcome {
                    Ok(Some(text)) => (text, "ready".into()),
                    Ok(None) => (String::new(), "empty".into()),
                    Err(class) => (String::new(), format!("unavailable:{class}")),
                };
            });
        });
    }

    async fn sample(
        &self,
        id: &str,
        turn: &str,
        process: &Process,
    ) -> Result<Option<String>, Failure> {
        let version = process.version.lock().unwrap().clone();
        if !version.is_empty() && !at_least(&version, THREAD_SAMPLE) {
            return Err("unsupported");
        }
        let thread = self.session(id).map_err(|_| "exited")?.provider_id;
        let reply = process
            .request_within(
                "thread/sample",
                json!({
                    "threadId": thread, "expectedTurnId": turn,
                    "prompt": crate::prediction::PROMPT, "effort": "low",
                    "threadSource": "composer_predictions", "turnTrigger": "composer_predictions",
                    "disableMcp": true,
                    "responsesapiClientMetadata": {
                        "prediction_source_thread_id": thread,
                        "prediction_source_turn_id": turn,
                        "prediction_trigger": "live",
                    },
                }),
                SAMPLE_DEADLINE,
            )
            .await
            .map_err(|_| "sample")?;
        match reply["text"].as_str() {
            Some(text) => crate::prediction::parse_answer(text),
            None => Ok(None),
        }
    }
}

async fn pause(process: &Process, paused: bool) {
    let _ = process
        .request_within(
            "",
            json!({"subtype":"set_prompt_suggestions_paused","paused":paused}),
            PAUSE_DEADLINE,
        )
        .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thread_sample_is_gated_on_the_app_server_version() {
        assert_eq!(
            codex_version("muster/0.174.0-alpha.17 (Mac OS 27.2.1; arm64) unknown"),
            "0.174.0-alpha.17"
        );
        assert_eq!(codex_version(""), "");
        for (version, samples) in [
            ("0.174.0-alpha.17", true),
            ("0.174.0", true),
            ("0.164.0-alpha.11", true),
            ("0.164.0", true),
            ("0.164.0-alpha.10", false),
            ("0.163.2", false),
            ("1.0.0", true),
            ("unknown", true),
        ] {
            assert_eq!(at_least(version, THREAD_SAMPLE), samples, "{version}");
        }
    }
}
