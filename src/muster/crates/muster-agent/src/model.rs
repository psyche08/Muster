//! Provider-neutral session model. The proto types are the wire form; the
//! service keeps these and projects them when asked.

use std::path::PathBuf;

pub use muster_proto::v1::{AgentMessage, AgentSession, PendingInteraction};

/// A desktop app whose sessions the service reads: a handle to its profile
/// (ADR 0013). The registry (`muster_core::apps`) and `profiles/*.toml` say
/// which apps exist; code that means one particular app names the constant
/// its module defines (`codex::PROVIDER`).
#[derive(Clone, Copy)]
pub struct Provider(&'static crate::profile::App);

impl Provider {
    /// The provider whose profile is `app`.
    pub const fn of(app: &'static crate::profile::App) -> Self {
        Self(app)
    }

    /// Every provider, in the registry's list order.
    pub fn all() -> impl Iterator<Item = Provider> {
        muster_core::apps::APPS
            .iter()
            .filter_map(|app| crate::profile::app(app.provider))
            .map(Provider)
    }

    pub fn as_str(self) -> &'static str {
        self.0.provider()
    }

    pub fn parse(s: &str) -> Option<Self> {
        crate::profile::app(s).map(Provider)
    }

    /// Whether each session is one append-only JSONL transcript file, so
    /// file offsets, tails and backwards scans mean something (the
    /// profile's [`crate::profile::Source`]).
    pub fn file_transcripts(self) -> bool {
        self.0.source == crate::profile::Source::Jsonl
    }

    /// The record grammar and the hooks of a JSONL source; `None` for a
    /// store-backed provider.
    pub fn jsonl(
        self,
    ) -> Option<(
        &'static crate::profile::Records,
        &'static dyn crate::jsonl::Hooks,
    )> {
        Some((self.profile().records?, self.driver().hooks()?))
    }

    /// The app's profile (every provider has one).
    pub fn profile(self) -> &'static crate::profile::App {
        self.0
    }
}

impl PartialEq for Provider {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl Eq for Provider {}

impl std::hash::Hash for Provider {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.as_str().hash(state);
    }
}

impl std::fmt::Debug for Provider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SessionState {
    #[default]
    Idle,
    Running,
    WaitingApproval,
    Ended,
    Unknown,
}

impl SessionState {
    pub fn as_str(self) -> &'static str {
        match self {
            SessionState::Idle => "idle",
            SessionState::Running => "running",
            SessionState::WaitingApproval => "waiting_approval",
            SessionState::Ended => "ended",
            SessionState::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ControllerKind {
    #[default]
    None,
    NativeApp,
    /// The provider's cloud API drives the session (`crate::cloud`).
    Cloud,
    /// Muster's plugin inside the desktop app drives the session
    /// (`crate::deepseek_app`).
    Plugin,
}

impl ControllerKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ControllerKind::None => "none",
            ControllerKind::NativeApp => "native_app",
            ControllerKind::Cloud => "cloud",
            ControllerKind::Plugin => "plugin",
        }
    }
}

/// What a transcript reader knows about its session.
#[derive(Clone, Debug, Default)]
pub struct SessionMeta {
    pub title: String,
    pub cwd: PathBuf,
    pub updated_unix: u64,
    pub archived: bool,
    /// The provider's own view of activity, derived from the transcript.
    pub state: SessionState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
    Tool,
    System,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::User => "user",
            Role::Assistant => "assistant",
            Role::Tool => "tool",
            Role::System => "system",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageKind {
    Text,
    ToolCall,
    ToolResult,
    Interaction,
    TurnSummary,
    /// How a turn ended, when it did not simply complete.
    TurnStatus,
    ProviderCard,
}

impl MessageKind {
    pub fn as_str(self) -> &'static str {
        match self {
            MessageKind::ProviderCard => "provider_card",
            MessageKind::Text => "text",
            MessageKind::ToolCall => "tool_call",
            MessageKind::ToolResult => "tool_result",
            MessageKind::Interaction => "interaction",
            MessageKind::TurnSummary => "turn_summary",
            MessageKind::TurnStatus => "turn_status",
        }
    }
}

/// Only the small projection travels in a normal history page.
#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    pub jpeg: Vec<u8>,
    pub sha256: [u8; 32],
}

/// One transcript message. `id` is stable across reads: the byte offset of
/// the record in its file, so paging by id survives restarts.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub id: String,
    pub role: Role,
    pub kind: MessageKind,
    pub text: String,
    pub ts_unix: u64,
    pub usage: Option<muster_proto::v1::TurnUsage>,
    pub phase: String,
    pub tool_name: String,
    pub tool_call_id: String,
    /// `completed`, `failed`, `interrupted`, `running`, or empty when the
    /// record does not say.
    pub tool_status: String,
    pub questions: Vec<muster_proto::v1::InteractionQuestion>,
    pub preview_jpegs: Vec<Preview>,
    /// `text` as catalog text, when Muster wrote it (a Claude card body):
    /// the client renders it in its own language (ADR 0018).
    pub text_text: Option<muster_proto::v1::DisplayText>,
}

impl Message {
    pub fn to_proto(&self) -> AgentMessage {
        AgentMessage {
            id: self.id.clone(),
            role: self.role.as_str().into(),
            text: self.text.clone(),
            ts_unix: self.ts_unix,
            kind: self.kind.as_str().into(),
            usage: self.usage.clone(),
            phase: self.phase.clone(),
            tool_name: self.tool_name.clone(),
            tool_call_id: self.tool_call_id.clone(),
            tool_status: self.tool_status.clone(),
            questions: self.questions.clone(),
            preview_jpegs: self.preview_jpegs.iter().map(|p| p.jpeg.clone()).collect(),
            image_sha256: self
                .preview_jpegs
                .iter()
                .map(|p| p.sha256.to_vec())
                .collect(),
            work: None,
            text_text: self.text_text.clone(),
        }
    }
}

impl muster_proto::outline::Record for Message {
    fn id(&self) -> &str {
        &self.id
    }
    fn role(&self) -> &str {
        self.role.as_str()
    }
    fn kind(&self) -> &str {
        self.kind.as_str()
    }
    fn phase(&self) -> &str {
        &self.phase
    }
    fn text(&self) -> &str {
        &self.text
    }
    fn tool_name(&self) -> &str {
        &self.tool_name
    }
    fn tool_call_id(&self) -> &str {
        &self.tool_call_id
    }
    fn tool_status(&self) -> &str {
        &self.tool_status
    }
    fn ts_unix(&self) -> u64 {
        self.ts_unix
    }
}

/// RFC 3339 → unix seconds; 0 when unparsable.
pub fn parse_ts(s: &str) -> u64 {
    time::OffsetDateTime::parse(s, &time::format_description::well_known::Rfc3339)
        .map(|t| t.unix_timestamp().max(0) as u64)
        .unwrap_or(0)
}

pub fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Clips a title to one line of bounded length.
pub fn title_from(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let mut out: String = line.chars().take(80).collect();
    if line.chars().count() > 80 {
        out.push('…');
    }
    out
}
