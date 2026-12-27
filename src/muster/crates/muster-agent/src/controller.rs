//! A controller drives one session: sends prompts, answers approvals,
//! interrupts. Only the NativeApp Accessibility controller is attached by
//! musterd from the platform layer. Provider CLI and terminal control are absent.

use async_trait::async_trait;
use tokio::sync::mpsc;

use crate::Error;
use crate::model::{ControllerKind, PendingInteraction, SessionState};

/// What a controller reports back to the service.
#[derive(Clone, Debug)]
pub enum ControllerEvent {
    State(SessionState),
    Interaction(PendingInteraction),
    Resolved {
        interaction: String,
    },
    /// The controller is gone (process exited, app closed).
    Detached {
        process: ProcessIdentity,
    },
}

/// PID plus launch generation: PID reuse must never keep an old session alive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcessIdentity {
    pub pid: u32,
    pub start: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessState {
    Running,
    Ended,
    Unknown,
}

impl ProcessState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Ended => "ended",
            Self::Unknown => "unknown",
        }
    }
}

impl ProcessIdentity {
    /// OS adapter reports current launch time, confirmed absence, or read failure.
    pub fn observe(self, current: Result<Option<u64>, ()>) -> ProcessState {
        match current {
            Ok(Some(start)) if start == self.start => ProcessState::Running,
            Ok(_) => ProcessState::Ended,
            Err(()) => ProcessState::Unknown,
        }
    }
}

pub type ControllerEvents = mpsc::Sender<(String, ControllerEvent)>;

#[async_trait]
pub trait Controller: Send + Sync {
    fn kind(&self) -> ControllerKind;
    /// An Orca terminal is distinct from a provider's own plugin.
    fn orca_terminal(&self) -> bool {
        false
    }
    fn session_id(&self) -> String;
    fn state(&self) -> SessionState;
    fn process_identity(&self) -> ProcessIdentity;
    fn process_state(&self) -> ProcessState;
    fn pending(&self) -> Vec<PendingInteraction>;
    /// Whether every press that may deliver a mutation is preceded by
    /// `control_guard::delivery_attempt`. Only then can an interrupted
    /// operation be reported as not started instead of unknown.
    fn reports_delivery(&self) -> bool {
        false
    }
    /// Previously attached OS handles, used only as a locator for a fresh read.
    fn inspection_window(&self) -> Option<crate::native_navigation::restore::WindowHint> {
        None
    }
    /// Fresh read-only proof that this exact session is uniquely visible.
    /// This skips navigation only; it never authorizes or skips a write check.
    async fn native_surface_ready(&self) -> Result<bool, Error> {
        Ok(false)
    }
    /// Refresh provider interactions inside the existing authorized inspection.
    /// Never chooses an option, edits a draft or submits anything.
    async fn refresh_interactions(&self) -> Result<(), Error> {
        Ok(())
    }
    /// Read-only check of the native question controls. Never chooses/submits.
    fn question_diagnostic(&self) -> Result<String, Error> {
        Err(Error::Unavailable(crate::display!(
            agent_errors::NATIVE_QUESTION_DIAGNOSTICS_UNAVAILABLE
        )))
    }
    async fn model_options(
        &self,
        _set: Option<(&str, &str)>,
    ) -> Result<muster_proto::v1::AgentChatOptions, Error> {
        Err(Error::Unavailable(crate::display!(
            agent_errors::MODEL_EFFORT_CHOICES_UNAVAILABLE_CONTROLLER
        )))
    }
    async fn organize(&self, _plan: &crate::organization::Plan) -> Result<(), Error> {
        Err(Error::Unavailable(crate::display!(
            agent_errors::NATIVE_ORGANIZATION_UNAVAILABLE_CONTROLLER
        )))
    }
    async fn complete(&self) -> Result<String, Error> {
        Err(Error::Unavailable(crate::display!(
            agent_errors::NATIVE_PROMPT_COMPLETION_UNAVAILABLE
        )))
    }
    async fn send(&self, text: &str) -> Result<(), Error>;
    /// Read-only host evidence for an existing, exactly ledger-bound send.
    /// Never creates a controller, resumes a session or repeats a mutation.
    async fn lookup_send(&self, _operation: &str) -> Result<bool, Error> {
        Ok(false)
    }
    /// Explicitly release the unconfirmed write named by `operation` before
    /// the next send. This is not evidence of delivery or non-delivery.
    /// Controllers without such a latch have nothing to release.
    fn release_unconfirmed(&self, _operation: &str) -> Result<(), Error> {
        Ok(())
    }
    /// Explicit user attestation. Controllers with a latch must persist before release.
    fn confirm_delivered(
        &self,
        _operation: &str,
        persist: &crate::control_guard::Confirmation,
    ) -> Result<(), Error> {
        persist()
    }
    /// Sends, naming the session the text landed in when that is another
    /// one (the first send of a new desktop chat becomes its conversation).
    async fn send_to(&self, text: &str) -> Result<Option<String>, Error> {
        self.send(text).await.map(|()| None)
    }
    /// Runs the provider's own context compaction (`/compact`) only when the
    /// native prompt is empty: an automatic write never replaces a draft.
    async fn compact(&self) -> Result<(), Error> {
        Err(Error::Unavailable(crate::display!(
            agent_errors::COMPACTION_UNAVAILABLE_CONTROLLER
        )))
    }
    /// `option` is one of the interaction's options; `answer` is free text
    /// for questions.
    async fn respond(&self, interaction: &str, option: &str, answer: &str) -> Result<(), Error>;
    async fn answer_questions(
        &self,
        _interaction: &str,
        _answers: &[muster_proto::v1::QuestionAnswer],
    ) -> Result<(), Error> {
        Err(Error::Unavailable(crate::display!(
            agent_errors::QUESTION_FORMS_NOT_SUPPORTED_CONTROLLER
        )))
    }
    /// Sends a queued message now or deletes it, with the app's own row
    /// controls.
    async fn queued_action(
        &self,
        _interaction: &str,
        _action: crate::queue::Action,
    ) -> Result<(), Error> {
        Err(Error::Unavailable(crate::display!(
            agent_errors::QUEUED_MESSAGES_UNAVAILABLE_CONTROLLER
        )))
    }
    async fn interrupt(&self) -> Result<(), Error>;
    async fn stop(&self);
}
