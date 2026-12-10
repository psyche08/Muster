//! The actor's side of reconnecting a display when none is left active
//! (ADR 0448). The rule is [`muster_monitors::recover`]; this module feeds
//! it the display lists, the session, the covers, the settle time and the
//! HID idle time, queues the reconnect it asks for as one more display
//! configuration (one at a time with a person's, §7.6), and logs what it
//! does under [`RECOVERY_LOG_TARGET`]. `muster debug monitors-recovery`
//! prints the state and the latest events.

use std::collections::VecDeque;
use std::fmt::Write as _;

use muster_monitors::Mono;
use muster_monitors::recover::{self, Answer, Closed, Gates, Hold, Note, Recovery, Seen, Step};
use muster_platform::monitors_wire::{ConfigureError, Display, Refusal};
use tokio::sync::oneshot;

use super::{Actor, ConfigRequest, HelperState};
use crate::Error;

/// Where musterd logs what the recovery does.
pub(crate) const RECOVERY_LOG_TARGET: &str = "musterd::monitors::recovery";
/// Recovery events kept for `muster debug monitors-recovery`.
const EVENTS_LEN: usize = 32;

/// The recovery's state in the actor. In memory only: the per-display
/// counts are kept with the disconnected list.
#[derive(Default)]
pub(super) struct Recovering {
    rule: Recovery,
    /// The session signals have reported the session once.
    pub(super) session_known: bool,
    /// The helper generation that listed the displays last.
    listed_by: u64,
    /// When the rule asked to run again.
    pub(super) wake: Option<Mono>,
    events: VecDeque<String>,
}

impl Actor {
    fn recovery_gates(&self) -> Gates {
        Gates {
            configuring: self.config.is_some() || !self.configs.is_empty(),
            helper: matches!(self.helper, HelperState::Running { .. })
                && self.recovering.listed_by == self.generation,
            call: self.can_configure,
            session_known: self.recovering.session_known,
            on_console: self.session.on_console,
            login_done: self.session.login_done,
            system_asleep: self.session.system_asleep,
            covered: self.quiet.frozen().is_some(),
        }
    }

    /// Runs the rule; queues the reconnect or the list it asks for.
    pub(super) fn recover(&mut self, now: Mono) {
        let gates = self.recovery_gates();
        let env = self.env.clone();
        let step = self.recovering.rule.step(
            &gates,
            &self.disconnected,
            self.quiet.steady_at(),
            || env.input_idle(),
            now,
        );
        self.recovering.wake = None;
        match step {
            Step::Idle | Step::Hold(_) => {}
            Step::Wait(at) => self.recovering.wake = Some(at),
            Step::Confirm => self.lists.wanted = true,
            Step::Reconnect { episode, uuid } => {
                // Nobody waits for a recovery's answer.
                let (reply, _) = oneshot::channel();
                self.configs.push_back((
                    ConfigRequest {
                        uuid,
                        enabled: true,
                        recover: Some(episode),
                    },
                    reply,
                ));
                self.sync_configuring(now);
            }
        }
        self.recovery_notes(now);
    }

    /// A successful list, before the displays this Mac disconnected are
    /// left out, after the disconnected list was reconciled with it. `true`
    /// when the disconnected list changed and must be saved.
    pub(super) fn recovery_listed(&mut self, displays: &[Display], now: Mono) -> bool {
        self.recovering.listed_by = self.generation;
        let seen: Vec<Seen> = displays
            .iter()
            .map(|display| Seen {
                uuid: display.uuid.clone(),
                active: display.active,
                asleep: display.asleep,
            })
            .collect();
        let changed = self
            .recovering
            .rule
            .listed(&seen, &mut self.disconnected, now);
        self.recovery_notes(now);
        changed
    }

    pub(super) fn recovery_list_failed(&mut self, now: Mono) {
        self.recovering.rule.list_failed(now);
        self.recovery_notes(now);
    }

    /// A wake, a return to the console, a finished login or a cover's
    /// release: only input after it counts.
    pub(super) fn recovery_woke(&mut self, now: Mono) {
        self.recovering.rule.woke(now);
        self.recovery_notes(now);
    }

    /// Counts a recovery's reconnect against its entry and saves it before
    /// the helper is asked, so a musterd that restarts in a loop stays
    /// bounded. Refused when its episode has ended. A count that cannot be
    /// saved is logged, and the display is reconnected anyway.
    pub(super) fn recovery_sending(&mut self, episode: u64, uuid: &str) -> Result<(), Error> {
        if !self.recovering.rule.current(episode) {
            return Err(Error::Conflict(muster_agent::display!(
                daemon_errors::DISPLAY_RECOVERY_ENDED,
                uuid = uuid
            )));
        }
        if recover::spend(&mut self.disconnected, uuid) {
            if let Err(error) = self.records.save_disconnected(&self.disconnected) {
                log::warn!(
                    target: RECOVERY_LOG_TARGET,
                    "monitors: cannot save the recovery count of display {uuid}: {error}; reconnecting it anyway"
                );
            }
        }
        Ok(())
    }

    /// The helper's answer to a recovery's reconnect.
    pub(super) fn recovery_answered(
        &mut self,
        episode: u64,
        uuid: &str,
        answer: Result<u32, &ConfigureError>,
        now: Mono,
    ) {
        let answer = match answer {
            Ok(_) => Answer::Configured,
            Err(ConfigureError::Refused(Refusal::DisplayActive)) => Answer::DisplayActive,
            Err(ConfigureError::Refused(Refusal::UnknownDisplay)) => Answer::UnknownDisplay,
            Err(ConfigureError::Refused(_)) => Answer::Refused,
            Err(_) => Answer::Failed,
        };
        if self
            .recovering
            .rule
            .answered(episode, uuid, answer, &mut self.disconnected, now)
        {
            self.save_disconnected();
        }
        self.recovery_notes(now);
    }

    /// Logs what the rule noted and keeps it for diagnostics.
    fn recovery_notes(&mut self, now: Mono) {
        for note in self.recovering.rule.take_notes() {
            let line = describe(&note);
            let warn = matches!(
                note,
                Note::GaveUp { .. }
                    | Note::Answered {
                        answer: Answer::Failed,
                        ..
                    }
            );
            if warn {
                log::warn!(target: RECOVERY_LOG_TARGET, "monitors: {line}");
            } else {
                log::info!(target: RECOVERY_LOG_TARGET, "monitors: {line}");
            }
            if self.recovering.events.len() == EVENTS_LEN {
                self.recovering.events.pop_front();
            }
            self.recovering
                .events
                .push_back(format!("mono_ms={} {line}", now.0));
        }
    }

    /// What `muster debug monitors-recovery` prints.
    pub(super) fn recovery_text(&self, now: Mono) -> String {
        let mut text = String::new();
        let _ = writeln!(text, "now mono_ms={}", now.0);
        match self.recovering.rule.episode() {
            None => text.push_str("no episode: a display is active or nothing is disconnected\n"),
            Some(episode) => {
                let _ = writeln!(
                    text,
                    "episode {} opened mono_ms={} anchor mono_ms={} listed {:?} at {:?}",
                    episode.id,
                    episode.opened.0,
                    episode.anchor.0,
                    episode.listed,
                    episode.listed_at
                );
                let _ = writeln!(
                    text,
                    "input {:?} due {:?} attempts {}/{} next {:?} hold {:?} target {:?}",
                    episode.input,
                    episode.due,
                    episode.attempts,
                    recover::MAX_ATTEMPTS,
                    episode.next_at,
                    episode.hold,
                    episode.target
                );
                let _ = writeln!(
                    text,
                    "skipped {:?} tried {:?} refused-active {} confirming {}",
                    episode.skip, episode.tried, episode.blocked, episode.confirming
                );
            }
        }
        let _ = writeln!(text, "gates {:?}", self.recovery_gates());
        let _ = writeln!(text, "input idle {:?}", self.env.input_idle());
        for entry in &self.disconnected {
            let _ = writeln!(
                text,
                "disconnected {} built_in={} seen_gone={} recoveries {}/{}",
                entry.uuid,
                entry.built_in,
                entry.seen_gone,
                entry.recoveries,
                recover::MAX_RECOVERIES
            );
        }
        for event in &self.recovering.events {
            let _ = writeln!(text, "{event}");
        }
        text
    }
}

fn describe(note: &Note) -> String {
    match note {
        Note::Opened { episode } => format!(
            "recovery {episode}: no display is active and a disconnected display could come back; waiting for someone at this Mac"
        ),
        Note::Closed { episode, why } => match why {
            Closed::Recovered(uuid) => {
                format!("recovery {episode}: display {uuid} is active again; done")
            }
            Closed::Active => format!("recovery {episode}: a display is active; done"),
            Closed::Asleep(uuid) => {
                format!("recovery {episode}: display {uuid} is asleep and wakes by itself; done")
            }
            Closed::NothingDisconnected => {
                format!("recovery {episode}: nothing is disconnected any more; done")
            }
        },
        Note::Changed { episode } => {
            format!("recovery {episode}: the displays listed changed; waiting for input again")
        }
        Note::Woke { episode } => format!(
            "recovery {episode}: a wake, return to the console, login or cover release; waiting for input again"
        ),
        Note::CameOnline { episode, uuid } => {
            format!("recovery {episode}: display {uuid} came online; its attempts start over")
        }
        Note::CountsCleared => "a display is active: recovery counts cleared".to_owned(),
        Note::Held { episode, hold } => {
            format!("recovery {episode}: held: {}", hold_text(*hold))
        }
        Note::Input { episode, at } => format!(
            "recovery {episode}: input at mono_ms={}; reconnecting after {:?} if nothing changes",
            at.0,
            recover::GRACE
        ),
        Note::Away { episode } => {
            format!("recovery {episode}: nobody at this Mac now; waiting for the next touch")
        }
        Note::Confirming { episode } => {
            format!("recovery {episode}: reading the displays again before reconnecting")
        }
        Note::ListFailed { episode } => format!(
            "recovery {episode}: the display list failed; trying again in {:?}",
            recover::RELIST
        ),
        Note::Reconnecting {
            episode,
            uuid,
            built_in,
            attempt,
            count,
        } => format!(
            "recovery {episode}: reconnecting {} display {uuid} (attempt {attempt}/{}, call {count}/{} for it)",
            if *built_in { "the built-in" } else { "the" },
            recover::MAX_ATTEMPTS,
            recover::MAX_RECOVERIES
        ),
        Note::Answered {
            episode,
            current,
            uuid,
            answer,
        } => format!(
            "recovery {episode}: display {uuid}: {}{}",
            match answer {
                Answer::Configured => "reconnected; the next list says whether it is back",
                Answer::Failed => "the reconnect failed or its outcome is unknown",
                Answer::DisplayActive => "not reconnected: the helper found a display active",
                Answer::UnknownDisplay => "not reconnected: the helper cannot find it",
                Answer::Refused => "not reconnected: refused",
            },
            if *current {
                ""
            } else {
                " (after the recovery ended)"
            }
        ),
        Note::GaveUp { episode, attempts } => format!(
            "recovery {episode}: giving up after {attempts} attempt(s); reconnect from Settings or another Mac, or log out"
        ),
    }
}

fn hold_text(hold: Hold) -> &'static str {
    match hold {
        Hold::Configuring => "a display configuration is queued or running",
        Hold::Helper => "the monitors helper is not running or has not listed the displays",
        Hold::NoCall => "macOS offers no display configuration call",
        Hold::SessionUnknown => "the session has not been reported yet",
        Hold::OffConsole => "the session is not on the console",
        Hold::LoggingOut => "the session is logging out",
        Hold::SystemAsleep => "the system is asleep",
        Hold::Covered => "a cover is up",
        Hold::DisplayActive => {
            "the helper found a display active; waiting for the displays to change"
        }
        Hold::GaveUp => "no attempt or display is left",
        Hold::Listing => "reading the displays",
    }
}
