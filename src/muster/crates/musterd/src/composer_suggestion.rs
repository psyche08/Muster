//! Claude Desktop's own composer suggestion, read before forking (ADR 0007).
//!
//! Claude Desktop shows a predicted next prompt as ghost text in an empty
//! composer and keeps it only in its page. When the session is already the
//! one on screen, the Mac is unlocked and nobody has used it for a while,
//! Muster reads that text with the same one-Tab probe as **Read suggestion**
//! (`AgentComplete`): focus the empty composer, post one application-directed
//! Tab, read the value and restore the empty draft. It never navigates,
//! never unlocks the Mac, never waits behind a person's operation and never
//! sends Return. In every other case, or when the app has no suggestion, the
//! temporary fork of ADR 0010 answers instead.

use std::sync::{Arc, OnceLock, Weak};
#[cfg(any(test, target_os = "macos"))]
use std::time::Duration;

use muster_agent::prediction::{Failure, Predictor, Request};

use crate::Daemon;

/// Why the desktop read gave nothing: a fixed word, logged at debug level
/// and never with any text.
pub(crate) type Skip = &'static str;

/// Reads the suggestion the desktop app itself shows for a completed turn.
#[async_trait::async_trait]
pub(crate) trait DesktopRead: Send + Sync {
    /// The app's own suggestion, or why there is none to read.
    async fn read(&self, request: &Request) -> Result<String, Skip>;
}

/// The desktop app's own suggestion first, then the wrapped predictor.
pub(crate) struct DesktopFirst {
    desktop: OnceLock<Arc<dyn DesktopRead>>,
    fallback: Arc<dyn Predictor>,
}

impl DesktopFirst {
    pub(crate) fn new(fallback: Arc<dyn Predictor>) -> Self {
        Self {
            desktop: OnceLock::new(),
            fallback,
        }
    }

    /// The reader needs the daemon, which is built after the agent service
    /// this predictor configures; until then every request is forked.
    pub(crate) fn attach(&self, desktop: Arc<dyn DesktopRead>) {
        let _ = self.desktop.set(desktop);
    }
}

/// Providers whose desktop app's own suggestion is read first. Codex keeps
/// its fork (ADR 0010): it is cheap, and Codex's Tab path is not verified
/// on a device.
fn reads_desktop(provider: &str) -> bool {
    provider == "claude"
}

#[async_trait::async_trait]
impl Predictor for DesktopFirst {
    async fn predict(&self, request: Request) -> Result<Option<String>, Failure> {
        if reads_desktop(&request.provider)
            && let Some(desktop) = self.desktop.get()
        {
            match desktop.read(&request).await {
                Ok(text) => {
                    if let Some(text) = muster_agent::prediction::one_line(&text) {
                        log::info!(
                            "composer suggestion for {} session {} turn {}: read from the desktop app",
                            request.provider,
                            request.thread,
                            request.turn
                        );
                        return Ok(Some(text));
                    }
                }
                Err(skip) => log::debug!(
                    "composer suggestion for {} session {} turn {}: desktop read skipped ({skip})",
                    request.provider,
                    request.thread,
                    request.turn
                ),
            }
        }
        self.fallback.predict(request).await
    }
}

/// The daemon's reader: this Mac's desktop app through Accessibility.
pub(crate) struct DaemonRead(pub(crate) Weak<Daemon>);

#[async_trait::async_trait]
impl DesktopRead for DaemonRead {
    async fn read(&self, request: &Request) -> Result<String, Skip> {
        let Some(daemon) = self.0.upgrade() else {
            return Err("stopped");
        };
        platform_read(daemon, request.thread.clone()).await
    }
}

#[cfg(target_os = "macos")]
use macos::read as platform_read;

/// Only macOS reads a desktop app's composer through Accessibility.
#[cfg(not(target_os = "macos"))]
async fn platform_read(_: Arc<Daemon>, _: String) -> Result<String, Skip> {
    Err("platform")
}

/// Nobody has used this Mac's keyboard or pointer for this long, so nobody
/// is looking at the desktop app's ghost text, which the read consumes.
#[cfg(any(test, target_os = "macos"))]
pub(crate) const AWAY: Duration = Duration::from_secs(30);
/// The app writes its suggestion a moment after the turn ends.
#[cfg(target_os = "macos")]
pub(crate) const SETTLE: Duration = Duration::from_secs(3);
/// One more look when the first found no suggestion yet.
#[cfg(target_os = "macos")]
pub(crate) const RETRY: Duration = Duration::from_secs(5);

/// What the desktop read depends on, sampled before every step.
#[cfg(any(test, target_os = "macos"))]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Facts {
    /// A desktop app's agent session (not CLI, cloud, chat or side chat).
    pub(crate) app_session: bool,
    pub(crate) accessibility: Option<bool>,
    pub(crate) locked: bool,
    /// An Accessibility controller is attached to the session.
    pub(crate) controller: bool,
    /// The session's turn is idle (not running or waiting for approval).
    pub(crate) idle_turn: bool,
    /// Since the last local keyboard or pointer input.
    pub(crate) away: Duration,
}

/// Whether the read may start. The first failing condition names the skip.
#[cfg(any(test, target_os = "macos"))]
pub(crate) fn gate(facts: &Facts) -> Result<(), Skip> {
    if !facts.app_session {
        return Err("not-desktop");
    }
    if facts.accessibility != Some(true) {
        return Err("accessibility");
    }
    // Never a Locked Use lease for a suggestion.
    if facts.locked {
        return Err("locked");
    }
    if !facts.controller {
        return Err("no-controller");
    }
    if !facts.idle_turn {
        return Err("turn");
    }
    if facts.away < AWAY {
        return Err("in-use");
    }
    Ok(())
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;
    use muster_agent::AgentService;
    use muster_agent::session_ref::Domain;

    fn facts(daemon: &Daemon, agent: &AgentService, id: &str) -> Facts {
        Facts {
            app_session: Domain::of(id) == Domain::App,
            accessibility: daemon.platform().accessibility(),
            locked: daemon.platform().locked(),
            controller: agent.has_controller(id),
            idle_turn: agent.session(id).is_some_and(|s| s.state == "idle"),
            away: muster_platform::macos::input::user_input_idle(),
        }
    }

    pub(super) async fn read(daemon: Arc<Daemon>, id: String) -> Result<String, Skip> {
        let Some(agent) = daemon.agent().cloned() else {
            return Err("agent-off");
        };
        gate(&facts(&daemon, &agent, &id))?;
        tokio::time::sleep(SETTLE).await;
        match once(daemon.clone(), agent.clone(), id.clone()).await {
            Err("none") => {}
            other => return other,
        }
        tokio::time::sleep(RETRY).await;
        once(daemon, agent, id).await
    }

    /// One probe, only when nothing else holds the desktop.
    async fn once(
        daemon: Arc<Daemon>,
        agent: Arc<AgentService>,
        id: String,
    ) -> Result<String, Skip> {
        gate(&facts(&daemon, &agent, &id))?;
        // A person's queued or running operation goes first; so does a
        // Locked Use transaction, which owns the console.
        let Some(turn) = daemon.desktop_tasks.try_enter() else {
            return Err("busy");
        };
        let Ok(_console) = daemon.locked_use.writes.clone().try_read_owned() else {
            return Err("console");
        };
        let checked = daemon.clone();
        let check = Arc::new(move || {
            !checked.platform().locked() && checked.platform().accessibility() == Some(true)
        });
        // Held, not entered with `Turn::run`: that generic wrapper makes the
        // probe's future fail the `Send` check of the `async_trait` reader,
        // and nothing in the probe takes the turn again.
        let _turn = turn;
        muster_agent::control_guard::scope(check, probe(daemon, agent, id)).await
    }

    /// The probe itself, under the caller's turn and console checks.
    async fn probe(
        daemon: Arc<Daemon>,
        agent: Arc<AgentService>,
        id: String,
    ) -> Result<String, Skip> {
        let _app = match crate::agent_bridge::hold_session(&daemon, &agent, &id, "suggest").await {
            Ok(guard) => guard,
            Err(_) => return Err("busy"),
        };
        // Only the session already on screen: never navigate for this.
        let visible = {
            let agent = agent.clone();
            let id = id.clone();
            muster_agent::control_guard::spawn_blocking_async(async move {
                agent.native_surface_ready(&id).await
            })
            .await
        };
        if !matches!(visible, Ok(Ok(true))) {
            return Err("not-visible");
        }
        gate(&facts(&daemon, &agent, &id))?;
        let probe = agent.complete(&id);
        #[cfg(target_os = "macos")]
        let result = match crate::agent_bridge::session_app(&agent, &id) {
            Some((app, _)) => {
                crate::ax_recovery::guarded(&daemon, app.provider(), &id, "suggest", probe).await
            }
            None => probe.await,
        };
        #[cfg(not(target_os = "macos"))]
        let result = probe.await;
        match result {
            Ok(text) if !text.trim().is_empty() => Ok(text),
            Ok(_) => Err("none"),
            Err(_) => Err("probe"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Stands in for the ADR 0010 fork and records who reached it.
    #[derive(Default)]
    struct Fork(Mutex<Vec<String>>);

    #[async_trait::async_trait]
    impl Predictor for Fork {
        async fn predict(&self, request: Request) -> Result<Option<String>, Failure> {
            self.0.lock().unwrap().push(request.provider);
            Ok(Some("from the fork".into()))
        }
    }

    struct Desk {
        answer: Result<&'static str, Skip>,
        reads: Mutex<usize>,
    }

    #[async_trait::async_trait]
    impl DesktopRead for Desk {
        async fn read(&self, _: &Request) -> Result<String, Skip> {
            *self.reads.lock().unwrap() += 1;
            self.answer.map(str::to_owned)
        }
    }

    fn request(provider: &str) -> Request {
        Request {
            provider: provider.into(),
            thread: "00000000-0000-4000-8000-000000000001".into(),
            turn: "turn-1".into(),
            rollout: None,
            cwd: "/tmp/example-project".into(),
            transcript_bytes: 0,
        }
    }

    fn first(answer: Result<&'static str, Skip>) -> (DesktopFirst, Arc<Fork>, Arc<Desk>) {
        let fork = Arc::new(Fork::default());
        let desk = Arc::new(Desk {
            answer,
            reads: Mutex::new(0),
        });
        let first = DesktopFirst::new(fork.clone());
        first.attach(desk.clone());
        (first, fork, desk)
    }

    #[tokio::test]
    async fn claude_uses_the_desktop_text_without_forking() {
        let (first, fork, desk) = first(Ok("  Run the tests\nagain  "));
        let answer = first.predict(request("claude")).await;
        assert_eq!(answer, Ok(Some("Run the tests again".into())));
        assert_eq!(*desk.reads.lock().unwrap(), 1);
        assert!(fork.0.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_skipped_or_blank_read_falls_back_to_the_fork() {
        for answer in [Err("in-use"), Err("none"), Ok("   ")] {
            let (first, fork, desk) = first(answer);
            let predicted = first.predict(request("claude")).await;
            assert_eq!(predicted, Ok(Some("from the fork".into())), "{answer:?}");
            assert_eq!(*desk.reads.lock().unwrap(), 1);
            assert_eq!(*fork.0.lock().unwrap(), ["claude"]);
        }
    }

    #[tokio::test]
    async fn codex_and_an_unattached_reader_go_straight_to_the_fork() {
        let (first, fork, desk) = first(Ok("never read"));
        assert_eq!(
            first.predict(request("codex")).await,
            Ok(Some("from the fork".into()))
        );
        assert_eq!(*desk.reads.lock().unwrap(), 0);
        assert_eq!(*fork.0.lock().unwrap(), ["codex"]);

        let fork = Arc::new(Fork::default());
        let unattached = DesktopFirst::new(fork.clone());
        assert_eq!(
            unattached.predict(request("claude")).await,
            Ok(Some("from the fork".into()))
        );
        assert_eq!(*fork.0.lock().unwrap(), ["claude"]);
    }

    #[test]
    fn the_gate_reads_only_an_idle_visible_session_on_an_unattended_mac() {
        let ready = Facts {
            app_session: true,
            accessibility: Some(true),
            locked: false,
            controller: true,
            idle_turn: true,
            away: AWAY,
        };
        assert_eq!(gate(&ready), Ok(()));
        let cases: [(Facts, Skip); 7] = [
            (
                Facts {
                    app_session: false,
                    ..ready
                },
                "not-desktop",
            ),
            (
                Facts {
                    accessibility: None,
                    ..ready
                },
                "accessibility",
            ),
            (
                Facts {
                    accessibility: Some(false),
                    ..ready
                },
                "accessibility",
            ),
            (
                Facts {
                    locked: true,
                    ..ready
                },
                "locked",
            ),
            (
                Facts {
                    controller: false,
                    ..ready
                },
                "no-controller",
            ),
            (
                Facts {
                    idle_turn: false,
                    ..ready
                },
                "turn",
            ),
            (
                Facts {
                    away: AWAY - Duration::from_millis(1),
                    ..ready
                },
                "in-use",
            ),
        ];
        for (facts, skip) in cases {
            assert_eq!(gate(&facts), Err(skip), "{facts:?}");
        }
    }
}
