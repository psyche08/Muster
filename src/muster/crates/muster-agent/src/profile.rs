//! Desktop app profiles as data (ARCHITECTURE §3.6.4): how an app's
//! controls are recognized, where its sessions come from and what it
//! offers, written once per app in `profiles/<app>.toml` and compiled by
//! `build.rs` into the statics of this module (`CLAUDE`, `CLAUDE_CHAT`,
//! `CLAUDE_APP`, …). The schema is `docs/APP_PROFILES.md`. One matcher
//! evaluates the selectors over either a live Accessibility element
//! (muster-platform) or a recorded snapshot (tests, and the Chat-mode
//! parser). A profile only says which element is which and which of the
//! engine's strategies apply; the controller keeps every check on process
//! identity, drafts, input, enabled state and presses, and a profile can
//! only narrow what the engine allows.
//!
//! Two surfaces are described: an app's agent conversation ([`Controls`]:
//! Claude Code, Codex, CatDesk) and the Claude and ChatGPT apps' Chat mode
//! ([`ChatControls`]). [`App`] ties them to the app's identity
//! (`muster_core::apps`), its process, its session source and its declared
//! [`Capabilities`]. Selectors are proven against trees recorded from the
//! real apps (`tests/fixtures/ax`, redacted).

use serde_json::Value;

use crate::desktop_chat::AxNode;

/// Where a selector reads a control's label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Attr {
    /// AXTitle.
    Title,
    /// AXDescription (Chromium reports `aria-label` here).
    Description,
    /// AXPlaceholderValue.
    Placeholder,
    /// What the control is called: its title, else its description. A
    /// button labelled only by `aria-label` has an empty title.
    Name,
}

/// What a selector reads from an element. Empty attributes are `None`.
pub trait AxQuery {
    fn role(&self) -> String;
    fn title(&self) -> Option<String>;
    fn description(&self) -> Option<String>;
    fn placeholder(&self) -> Option<String>;
}

impl Attr {
    fn read(self, node: &impl AxQuery) -> Option<String> {
        match self {
            Attr::Title => node.title(),
            Attr::Description => node.description(),
            Attr::Placeholder => node.placeholder(),
            Attr::Name => node.title().or_else(|| node.description()),
        }
    }
}

/// One kind of control: its roles, and the labels it carries in any of the
/// given attributes, matched exactly.
#[derive(Debug)]
pub struct Selector {
    pub roles: &'static [&'static str],
    pub attrs: &'static [Attr],
    pub labels: &'static [&'static str],
}

impl Selector {
    /// Matches nothing: no role.
    pub const NONE: Selector = Selector {
        roles: &[],
        attrs: &[],
        labels: &[],
    };

    pub fn matches(&self, node: &impl AxQuery) -> bool {
        self.roles.contains(&node.role().as_str())
            && self.attrs.iter().any(|&attr| {
                attr.read(node)
                    .is_some_and(|label| self.labels.contains(&label.as_str()))
            })
    }
}

/// How a prompt is put into the composer; the engine implements both and
/// then waits for the exact echo before any press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Draft {
    /// Set the composer's value: Electron editors that re-read their DOM
    /// (ProseMirror).
    Value,
    /// Focus, select the whole draft and replace the selection: editors that
    /// revert DOM edits they did not make (Lexical).
    Selection,
}

/// How the URL of a page names what the page shows. A navigation records
/// the page it leaves and returns to it by this name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pages {
    /// The form of a session page's URL; `None`: no URL names a session.
    pub code: Option<CodePage>,
    /// The app's Chat conversations; `None`: it shows none.
    pub chat: Option<ChatPage>,
}

/// How a session page's URL names its session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodePage {
    /// The app's own id of the conversation, which its registry maps to
    /// the session (Claude: `/epitaxy/<desktop id>`).
    DesktopId,
    /// The session's id itself (Codex: `codex://threads/<id>` and
    /// `app://-/thread/<id>`).
    Thread,
    /// A popout window's route carries the id; the main window shows the
    /// session the app's runtime calls current (CatDesk).
    Route,
}

/// A Chat conversation's page: `https://<host><segment><uuid>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChatPage {
    pub host: &'static str,
    pub segment: &'static str,
}

impl Pages {
    pub const NONE: Pages = Pages {
        code: None,
        chat: None,
    };

    /// The Chat conversation `raw` is the page of.
    pub fn chat_id(&self, raw: &str) -> Option<String> {
        let page = self.chat?;
        let url = url::Url::parse(raw).ok()?;
        if url.scheme() != "https" || url.host_str() != Some(page.host) {
            return None;
        }
        let id = url.path().strip_prefix(page.segment)?;
        crate::viewer::is_uuid(id).then(|| id.to_ascii_lowercase())
    }
}

/// Where the sessions a user can switch to are listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionList {
    /// Rows in the app shell's sidebar (`app-shell-sidebar`).
    Sidebar {
        /// Navigation and complementary landmarks are lists too, also
        /// inside the shell sidebar.
        landmarks: bool,
        /// A row's name can carry its status ("Idle"); its one standalone
        /// text is then its title.
        standalone_title: bool,
        /// Whether a conversation is its own web area beside the app shell,
        /// so the sidebar walk can skip those views (ADR 0080). False for an
        /// app whose one web area holds both the session list and the open
        /// conversation (ADR 0091): skipping it would hide the sidebar too.
        separate_conversation_views: bool,
        /// Whether the list sits outside the main landmark, which holds the
        /// open conversation with its transcript, composer and panels. The
        /// sidebar walk then reads only the window around the main landmark,
        /// and reads the main landmark too only when it finds no list
        /// outside it (ADR 0307).
        outside_main: bool,
        /// The control that lists older sessions, pressed when the session
        /// is not among the rows shown.
        more: Option<More>,
        /// How a look that reads one window only finds the list; `None`:
        /// as any other look does.
        in_window: Option<InWindow>,
    },
    /// Pressable rows of the main window's page, which has no landmark,
    /// found from the text reading the title.
    PageRows,
}

/// How a look that reads one window only finds the session list: an
/// operation bound to a window, or an inspection of an app that is not in
/// front. Such a look reads inside the conversation's web area, where an
/// app may place its sidebar beside landmarks that hold tools and approval
/// controls (Claude, recorded 2026-11-27).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InWindow {
    /// What the sidebar's landmark is named. No other landmark is a list.
    pub sidebars: &'static [&'static str],
    /// Identifiers of a node that is the sidebar whatever it is named or
    /// marked as: the app shell's own.
    pub identifiers: &'static [&'static str],
    /// The heading of the alert the app shows in place of its page while
    /// its service cannot be reached.
    pub unavailable: Option<&'static str>,
    /// The nested-session disclosure labels recorded for this sidebar.
    pub disclosure: Option<Disclosure>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Disclosure {
    pub show: &'static str,
    pub hide: &'static str,
    pub sessions: &'static [&'static str],
    pub pending: &'static [&'static str],
    pub unread: &'static [&'static str],
}

impl InWindow {
    /// Whether a node is the session sidebar: one identified as it, or a
    /// navigation or complementary landmark named as one.
    pub fn lists(&self, identifier: &str, subrole: &str, name: &str) -> bool {
        self.identifiers.contains(&identifier)
            || (matches!(subrole, "AXLandmarkComplementary" | "AXLandmarkNavigation")
                && self.sidebars.contains(&name))
    }
}

/// The control that reveals more of a session list. Builds name it
/// differently: `prefix`, a count, then `suffix` ("Show 20 more in
/// Recents"), or one of `names` as a whole ("Show more sessions").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct More {
    pub prefix: &'static str,
    pub suffix: &'static str,
    pub names: &'static [&'static str],
}

impl More {
    pub fn matches(&self, name: &str) -> bool {
        self.names.contains(&name)
            || name
                .strip_prefix(self.prefix)
                .and_then(|rest| rest.strip_suffix(self.suffix))
                .is_some_and(|count| !count.is_empty() && count.bytes().all(|b| b.is_ascii_digit()))
    }
}

/// An app's own queue of prompts sent while a turn runs.
#[derive(Debug)]
pub struct Queue {
    /// Controls only a queued row carries. A submit control beside them
    /// belongs to the row, never to the composer.
    pub row: Selector,
    /// The row's control that sends it now.
    pub send_now: Selector,
    /// The row's control that deletes it.
    pub delete: Selector,
    /// Deleting may put the message back into the composer (Claude's
    /// "Cancel and edit message"): a delete then needs an empty composer
    /// and empties it again once the returned text arrives.
    pub delete_returns_text: bool,
}

/// The question cards an app shows in its conversation. Labels are matched
/// on a control or the text inside it (Claude's cards).
#[derive(Debug)]
pub struct Questions {
    /// Known empty free-text reply hints; never sufficient without field/card evidence.
    pub editor_placeholders: &'static [&'static str],
    /// Reopen a collapsed optional question reply panel.
    pub open: &'static [&'static str],
    pub submit: &'static [&'static str],
    /// Activate the card's exact Submit, Next and Back buttons by focusing
    /// them and pressing Space: AXPress only focuses them.
    pub commands_via_focused_space: bool,
    pub next: &'static [&'static str],
    pub back: &'static [&'static str],
    /// The option that opens a free-text answer.
    pub other: &'static [&'static str],
    /// One page per question with Back and Next: answering starts from the
    /// first page.
    pub paged: bool,
    /// Polling attributes can return Chromium's stale browser-side cache;
    /// ask the renderer for a fresh read while waiting.
    pub refresh_renderer: bool,
    /// A single-select card of plain buttons answers when one is pressed.
    pub button_choices: bool,
    /// Optional single-select suggestion cards answer on press.
    pub immediate_suggestions: bool,
}

/// Which native surface may offer a permission decision. The platform supplies
/// ancestry evidence; the shared profile owns its interpretation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalScope {
    WebArea,
    MainConversation,
}

impl ApprovalScope {
    pub fn admits(self, ancestry: &[String], reaches_web_area: bool) -> bool {
        if !reaches_web_area {
            return false;
        }
        match self {
            Self::WebArea => true,
            Self::MainConversation => {
                ancestry.iter().any(|s| s == "AXLandmarkMain")
                    && !ancestry.iter().any(|s| {
                        matches!(
                            s.as_str(),
                            "AXLandmarkComplementary" | "AXLandmarkNavigation" | "AXTabPanel"
                        )
                    })
            }
        }
    }
}

/// The controls of an app's agent conversation, and how the engine drives
/// them.
#[derive(Debug)]
pub struct Controls {
    /// The text area a prompt is drafted in.
    pub composer: Selector,
    pub composer_scope: crate::native_scan::ComposerScope,
    /// Names of landmark regions that hold a conversation of their own inside
    /// the session's view, such as Claude's side chat. A composer, submit or
    /// queued-message control inside one is not the session's (ADR 0221).
    pub auxiliary_regions: &'static [&'static str],
    /// Names of application groups that hold the conversation's transcript:
    /// one element per message, never the session list, the composer, or
    /// its Send and Stop. Control and session-list scans do not walk into
    /// one, so a long conversation cannot use up their node budget
    /// (ADR 0307).
    pub transcript_regions: &'static [&'static str],
    /// Whether the panels around the conversation hold none of the
    /// composer, Send or Stop: complementary landmarks (asides), such as
    /// Claude's session sidebar and its activity panel, and landmark regions
    /// inside another landmark region, such as the side panel showing a
    /// file inside Claude's primary pane. The control scan then does not
    /// walk into one, so a long session list or a large panel cannot use up
    /// its node budget (ADR 0307).
    pub skip_panels: bool,
    /// What the composer reports as its value while empty.
    pub placeholders: &'static [&'static str],
    pub draft: Draft,
    /// The control that submits it. It is looked up again when sending: in
    /// the ChatGPT app it exists only once the composer holds text, and it
    /// gives way to Stop while a turn runs.
    pub send: Selector,
    /// The control that stops the running turn. An enabled one means a turn
    /// is running; it is what an interrupt presses.
    pub stop: Selector,
    /// The options of a pending permission prompt.
    pub approve: Selector,
    pub approval_scope: ApprovalScope,
    /// Named permission group, whose text and buttons form one decision.
    pub permission_card_prefix: Option<&'static str>,
    pub sessions: SessionList,
    /// Whether an operation on a session is bound to the one window that
    /// shows it: the app can show a session per window, and nothing is
    /// read or pressed in another (ADR 0296). False: the app as a whole.
    pub bound_window: bool,
    pub pages: Pages,
    /// `None`: the app has no queued send.
    pub queue: Option<Queue>,
    /// `None`: none that Muster reads (CatDesk's store holds no questions).
    pub questions: Option<Questions>,
}

/// The controls of the Claude or ChatGPT app's Chat mode, read from a
/// snapshot by `desktop_chat`.
#[derive(Debug)]
pub struct ChatControls {
    /// The chat provider (`chats:<provider>`), as `muster_core::apps`
    /// names it.
    pub provider: &'static str,
    /// The conversation's send button.
    pub send: Selector,
    /// The control that stops the running reply.
    pub stop: Selector,
    /// What opens the empty new-conversation page.
    pub new_chat: Selector,
    /// What dismisses a dialog without choosing anything; looked for only
    /// inside a dialog. A dialog without one is left alone.
    pub close_dialog: Selector,
    /// What leaves the app's settings page, if it covers the conversation.
    pub leave_settings: Option<Selector>,
    /// Settings navigation landmark; enables the bounded shell-Home fallback.
    pub settings_navigation: Option<Selector>,
    /// Home in the same web area's app-shell-sidebar, outside settings.
    pub settings_home: Option<Selector>,
    /// A plain new-chat control that counts only in the sidebar.
    pub sidebar_new: Option<Selector>,
    pub area: ChatArea,
    pub url: ChatUrl,
    pub modes: Modes,
    pub history: HistoryRows,
}

/// Which web area shows a Chat-mode conversation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatArea {
    /// The one web area whose URL starts with this: the Claude app wraps
    /// the claude.ai page in its own shell page.
    Url(&'static str),
    /// The web area with a main landmark, else the only web area.
    Main,
}

/// How a page URL names a conversation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChatUrl {
    /// The path segment before a conversation's id.
    pub segment: &'static str,
    /// Ids are UUIDs; otherwise at least eight letters, digits, `-` or `_`.
    pub uuid: bool,
    /// The empty new-conversation page.
    pub new: Option<&'static str>,
    /// Only the URL names a conversation; otherwise the sidebar link marked
    /// current or the page title can.
    pub only: bool,
}

/// The app's modes: Chat, and the agent mode beside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Modes {
    /// Names of Chat mode.
    pub chat: &'static [&'static str],
    /// Names of the other mode.
    pub other: &'static [&'static str],
    pub switch: ModeSwitch,
}

/// How the app switches modes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModeSwitch {
    /// A radio group labelled `group`, one radio per mode (a status may
    /// follow its name after a comma), and the same commands in the
    /// menu-bar menu `menu`. The page URL says the mode: a path containing
    /// `other_path` is the other mode, one under `settings` neither.
    Radio {
        group: &'static str,
        menu: &'static str,
        other_path: &'static str,
        settings: &'static str,
    },
    /// A pop-up button titled `prefix` and the current mode opens a menu
    /// whose entries start with a mode's name.
    Menu { prefix: &'static str },
}

/// How the history lists conversations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryRows {
    /// Title buttons in the sidebar, each beside its own `options` + title
    /// menu; navigation buttons have none. The full history is a page at
    /// one of `pages`.
    TitleButtons {
        options: &'static str,
        pages: &'static [&'static str],
    },
    /// Buttons in the lists of the navigation landmark. A conversation row
    /// carries one of `markers`; `actions` are a row's own commands, never
    /// its title; a row with a `project` action is a project.
    Lists {
        actions: &'static [&'static str],
        markers: &'static [&'static str],
        project: &'static str,
    },
}

/// Which of an app's processes shows its windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gui {
    /// Every process running its main executable.
    Executable,
    /// The one its owner-only command socket reports: CatDesk runs node
    /// helpers from its main executable.
    CommandSocket,
}

/// How a web area the app shows is mapped to the session id the service
/// (and the phone) knows. The engine implements each strategy once; the
/// daemon builds the app's resolver from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionKey {
    /// The page URL names the desktop session (the Claude app's
    /// `/epitaxy/<desktop id>`), mapped to the CLI session file it records.
    Url,
    /// The web area's title names the session (a Codex thread); it resolves
    /// only while exactly one session carries that title.
    Title,
    /// A popout names its session in its URL; the main window shows the
    /// session the running app reports as current (CatDesk's command socket).
    Runtime,
}

/// Where an app's sessions and their history are read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// One append-only JSONL transcript per session (Codex rollouts, Claude
    /// projects): file offsets, tails and backwards scans mean something.
    Jsonl,
    /// One append-only JSONL log per session, written as a stream of
    /// Zstandard frames (DeepSeek Harness; a log it keeps uncompressed is
    /// read as is). Offsets are positions in the decoded stream, so the file
    /// itself is never tailed raw or scanned backwards.
    JsonlZstd,
    /// The app's own SQLite store, read only (CatDesk).
    Sqlite,
}

/// What an app offers. Shared Rust rejects an operation the profile does
/// not declare and the ViewModel shows it unavailable; a declared one is
/// still subject to every engine check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    /// Prompts can be sent to a session shown in the app.
    pub send: bool,
    /// Permission prompts can be answered.
    pub respond: bool,
    /// A running turn can be interrupted.
    pub interrupt: bool,
    /// Question cards are read from the session source and answered
    /// through the app (`Controls::questions` is present).
    pub questions: bool,
    /// Prompts the app queued can be sent now or deleted (`Controls::queue`
    /// is present).
    pub queue: bool,
    /// The session's working tree, files and git history can be browsed.
    pub files: bool,
    /// The app has a Chat mode beside its agent (`App::chat` is present).
    pub chat: bool,
    /// Native agent and Chat modes offer model and effort choices.
    pub model_options: bool,
    /// Native organization through AX with file confirmation.
    pub organization: bool,
}

/// A condition on one field of a JSON record, addressed by a dotted path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cond {
    /// The field is this string.
    Is(&'static str),
    /// The field is one of these strings.
    In(&'static [&'static str]),
    /// The field is `true`.
    True,
    /// The field is not one of these strings (an absent field is not).
    Not(&'static [&'static str]),
}

/// One field a record must satisfy.
#[derive(Debug, PartialEq, Eq)]
pub struct Field {
    pub path: &'static str,
    pub cond: Cond,
}

/// A record matches when every field holds (an empty match holds always).
#[derive(Debug, PartialEq, Eq)]
pub struct Match(pub &'static [Field]);

impl Match {
    pub fn matches(&self, record: &Value) -> bool {
        self.0.iter().all(|f| match f.cond {
            Cond::Is(s) => field(record, f.path).as_str() == Some(s),
            Cond::In(list) => field(record, f.path)
                .as_str()
                .is_some_and(|s| list.contains(&s)),
            Cond::True => field(record, f.path).as_bool() == Some(true),
            Cond::Not(list) => field(record, f.path)
                .as_str()
                .is_none_or(|s| !list.contains(&s)),
        })
    }
}

/// The value at a dotted path (`payload.type`); `Null` where the path
/// leaves the object.
pub fn field<'a>(value: &'a Value, path: &str) -> &'a Value {
    path.split('.').fold(value, |v, key| &v[key])
}

/// Where a source keeps its state: an environment override, else a
/// directory under `$HOME`.
#[derive(Debug, PartialEq, Eq)]
pub struct Home {
    pub env: &'static str,
    pub dir: &'static str,
}

/// What a message with a role that is neither `user` nor `assistant` is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OtherRoles {
    /// Not a message.
    Skip,
    /// The assistant's.
    Assistant,
}

/// How the blocks of one message are numbered in message ids
/// (`<offset>:<index>`), which must not change between releases.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockIds {
    /// Text blocks count; tool calls and results are records of their own.
    Text,
    /// Every content block counts, whatever its type.
    All,
}

/// Where a tool call or result is found.
#[derive(Debug, PartialEq, Eq)]
pub enum Where {
    /// A record of its own; its fields are read from the message envelope.
    Record(Match),
    /// A content block of this type inside a message.
    Block(&'static str),
}

/// Which records are messages and where their parts are.
#[derive(Debug, PartialEq, Eq)]
pub struct MessageRule {
    pub when: Match,
    /// The object holding role and content (`payload`, `message`); of
    /// several, the first present (DeepSeek Harness nests an assistant's
    /// message one level deeper than a person's).
    pub envelope: &'static [&'static str],
    /// The role, within the envelope.
    pub role: &'static str,
    /// A record field that names the role when the envelope has none.
    pub role_fallback: Option<&'static str>,
    pub other_roles: OtherRoles,
    /// The content (a string or blocks), within the envelope.
    pub content: &'static str,
    /// Block types whose `text` a person reads.
    pub text_blocks: &'static [&'static str],
    /// Block types that are content without text (images).
    pub media_blocks: &'static [&'static str],
    /// An assistant's block types whose `text` is its recorded reasoning.
    pub reasoning_blocks: &'static [&'static str],
    pub block_ids: BlockIds,
    /// The turn phase of the message, within the envelope (`final_answer`).
    pub phase: Option<&'static str>,
}

impl MessageRule {
    /// The record's message envelope: the first of the paths present.
    pub fn envelope<'a>(&self, record: &'a Value) -> &'a Value {
        self.envelope
            .iter()
            .map(|path| field(record, path))
            .find(|value| !value.is_null())
            .unwrap_or(&Value::Null)
    }
}

/// Where a tool call is and how it is named.
#[derive(Debug, PartialEq, Eq)]
pub struct ToolCallRule {
    pub at: Where,
    pub name: &'static str,
    pub id: &'static str,
    /// The first present of these holds the arguments.
    pub arguments: &'static [&'static str],
}

/// Where a tool result is and what it says.
#[derive(Debug, PartialEq, Eq)]
pub struct ToolResultRule {
    pub at: Where,
    /// The id of the call it answers.
    pub id: &'static str,
    pub output: &'static str,
    /// A field that is `true` when the tool failed.
    pub error: Option<&'static str>,
    /// Tools whose results are the agent asking the person something.
    pub interaction_tools: &'static [&'static str],
}

/// How turns begin and end.
#[derive(Debug, PartialEq, Eq)]
pub struct TurnRule {
    /// A record that starts a turn (the app's own event).
    pub started: Option<Match>,
    /// A record that ends a turn.
    pub ended: Match,
    pub ended_also: &'static [Match],
    /// A user message with text starts a turn.
    pub user_text_starts: bool,
    /// The text of the record that ends a turn is the final answer.
    pub mark_final: bool,
    /// The text of an assistant message without tool calls is the final
    /// answer: the source's turns end on the step that calls no tool.
    pub final_without_calls: bool,
    /// Any message record counts as activity (the source has no events).
    pub activity_on_messages: bool,
    /// A message in this phase ends the turn (recency only).
    pub final_phase: Option<&'static str>,
}

impl TurnRule {
    pub fn ends(&self, record: &Value) -> bool {
        self.ended.matches(record) || self.ended_also.iter().any(|m| m.matches(record))
    }
}

/// The record grammar of a JSONL session source: what the engine
/// (`crate::jsonl`) needs to turn appended records into messages.
#[derive(Debug, PartialEq, Eq)]
pub struct Records {
    pub home: Home,
    /// The record field holding an RFC 3339 time.
    pub timestamp: &'static str,
    /// Record fields that name the working directory, first present wins.
    pub cwd: &'static [&'static str],
    /// Records to ignore entirely.
    pub skip: &'static [Match],
    /// Everything before the first such record is the app's bootstrap.
    pub bootstrap_until: Option<Match>,
    /// A record whose turn summary belongs before its own messages.
    pub summary_before: Option<Match>,
    pub message: MessageRule,
    pub tool_call: ToolCallRule,
    pub tool_result: ToolResultRule,
    pub turn: TurnRule,
}

/// Which cloud API the engine speaks for an app's cloud sessions
/// (`crate::cloud`), named by the profile's `cloud.api`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudApi {
    /// Claude Code on the web: `GET /v1/code/sessions`, `GET
    /// /v1/code/sessions/{id}/events` and `POST /v1/code/sessions/{id}/events`
    /// on the Anthropic API with the CLI's OAuth token. Events are the same
    /// records as the local transcript, read by the one JSONL engine.
    ClaudeCode,
    /// Codex cloud tasks: `GET /wham/tasks/list` and `GET /wham/tasks/{id}`
    /// on the ChatGPT backend with the CLI's ChatGPT token; a task's prompt,
    /// replies and diff are read, nothing is written.
    CodexTasks,
}

/// Where the provider's CLI keeps the credentials the cloud API takes:
/// a JSON file under the source's home, with dotted paths into it.
#[derive(Debug, PartialEq, Eq)]
pub struct CloudCredentials {
    /// The file under the source's home (`.credentials.json`, `auth.json`).
    pub file: &'static str,
    /// The path of the bearer token.
    pub token: &'static str,
    /// The path of the token's expiry, milliseconds since the epoch, if the
    /// file records one; otherwise the token's own `exp` claim counts.
    pub expires_at: Option<&'static str>,
    /// The path of the account id sent beside the token
    /// (`ChatGPT-Account-Id`).
    pub account: Option<&'static str>,
    /// On macOS, the generic password holding the same JSON when the CLI
    /// keeps it in the Keychain instead of the file (`Claude
    /// Code-credentials`). Read with the user's consent prompt, never by
    /// unlocking a keychain.
    pub keychain: Option<&'static str>,
}

/// What a cloud session offers; everything else (approvals, interrupts,
/// files, question cards, queues) stays with the desktop app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CloudCapabilities {
    /// A prompt can be posted into a session.
    pub send: bool,
}

/// The app's cloud sessions: the same account's sessions that run in the
/// provider's cloud, listed, followed and written through its API.
#[derive(Debug)]
pub struct Cloud {
    pub api: CloudApi,
    /// The API origin, no trailing slash.
    pub base_url: &'static str,
    /// How the shells name a cloud session's provider ("Claude Cloud").
    pub label: &'static str,
    /// How often the daemon lists sessions and polls the ones being read
    /// while someone watches; a quarter as often otherwise.
    pub poll_secs: u64,
    pub credentials: CloudCredentials,
    pub capabilities: CloudCapabilities,
}

/// Muster's plugin inside an app: it serves the app's live state and its
/// session operations on an owner-only socket (`deepseek_app`).
#[derive(Debug, PartialEq, Eq)]
pub struct Plugin {
    /// The socket, under the source's home.
    pub socket: &'static str,
    /// The wire protocol the plugin speaks; another is refused.
    pub protocol: u32,
    /// Question cards are answered through it.
    pub questions: bool,
}

/// An app's own local runtime interface: the app serves its sessions on
/// it, and a file in the app's home describes where (`orca_ide::rpc`).
#[derive(Debug, PartialEq, Eq)]
pub struct Runtime {
    /// The descriptor file's name, under the app's home.
    pub descriptor: &'static str,
    /// The service a machine advertises while its owner lets Muster use
    /// the interface. The interface carries a credential the app wrote
    /// for its own clients, so the profile's capabilities hold only on a
    /// machine that advertises it (`route::capabilities_on`). `None`: the
    /// interface needs no such consent.
    pub switch: Option<&'static str>,
}

/// One desktop app, as compiled from `profiles/<provider>.toml`.
#[derive(Debug)]
pub struct App {
    /// Who the app is: provider, labels, bundle id, signing team.
    pub app: &'static muster_core::apps::DesktopApp,
    /// The main executable's path suffix (libproc), e.g.
    /// `Claude.app/Contents/MacOS/Claude`.
    pub executable: &'static str,
    /// Which process shows windows; `None` for an app not driven.
    pub gui: Option<Gui>,
    /// How a window names its session; `None` for an app not driven.
    pub session_key: Option<SessionKey>,
    pub source: Source,
    /// The record grammar of a JSONL source; `None` for a store.
    pub records: Option<&'static Records>,
    /// The name of the cross-process desktop lock every daemon of this user
    /// shares for the app; fixed across releases.
    pub lock: &'static str,
    pub capabilities: Capabilities,
    /// The agent conversation's controls; `None` when the profile records
    /// none (DeepSeek Harness), whose windows are never driven.
    pub controls: Option<&'static Controls>,
    /// Muster's plugin inside the app, through which its sessions are
    /// driven instead (DeepSeek Harness).
    pub plugin: Option<&'static Plugin>,
    /// The app's own runtime interface, through which its sessions are
    /// driven instead (Orca).
    pub runtime: Option<&'static Runtime>,
    /// The Chat mode's controls, if the app has one.
    pub chat: Option<&'static ChatControls>,
    /// The app's cloud sessions, if the profile declares them.
    pub cloud: Option<&'static Cloud>,
}

impl App {
    /// The local owner opts in to a switched runtime by listing its bundle.
    pub fn runtime_control_allowed(&self, allowlist: &[String]) -> bool {
        self.runtime.and_then(|runtime| runtime.switch).is_none()
            || allowlist.iter().any(|id| id == self.app.bundle_id)
    }

    /// The agent provider (`claude`, `codex`, `catdesk`, `deepseek`).
    pub fn provider(&self) -> &'static str {
        self.app.provider
    }

    /// Whether the engine drives the app through Accessibility: its profile
    /// records its controls, its GUI process and its session key. Only such
    /// an app is scanned for windows; the others are viewed, or driven
    /// through their [`Plugin`] or [`Runtime`].
    pub fn driven(&self) -> bool {
        self.controls.is_some()
    }

    /// Whether the app's sessions are driven through a local interface the
    /// app serves, Muster's plugin inside it or a runtime of its own, and
    /// never through its windows.
    pub fn local_interface(&self) -> bool {
        self.plugin.is_some() || self.runtime.is_some()
    }

    /// The agent conversation's controls; [`Controls::UNRECORDED`] for an
    /// app that is not [`driven`](Self::driven), so nothing is ever found
    /// in its windows.
    pub fn controls(&self) -> &'static Controls {
        self.controls.unwrap_or(&Controls::UNRECORDED)
    }

    /// Local Claude identity uncertainty must not fall back to title lookup.
    pub fn requires_exact_navigation(&self) -> bool {
        self.app.provider == "claude"
    }

    /// Whether the composer's value means "nothing typed".
    pub fn is_empty(&self, value: &str) -> bool {
        !self.controls().is_draft(value)
    }
}

include!(concat!(env!("OUT_DIR"), "/profiles.rs"));

/// The app whose agent provider is `provider`.
pub fn app(provider: &str) -> Option<&'static App> {
    APPS.iter().copied().find(|a| a.provider() == provider)
}

/// The app whose Chat mode is `provider` (`chatgpt`, `claude`).
pub fn chat_app(provider: &str) -> Option<&'static App> {
    APPS.iter()
        .copied()
        .find(|a| a.chat.is_some_and(|c| c.provider == provider))
}

/// What `provider` declares, if it is a profiled app.
pub fn capabilities(provider: &str) -> Option<Capabilities> {
    app(provider).map(|a| a.capabilities)
}

/// The cloud sessions of the app whose agent provider is `provider`.
pub fn cloud(provider: &str) -> Option<&'static Cloud> {
    app(provider).and_then(|a| a.cloud)
}

impl Controls {
    /// What an app without recorded controls answers with: no selector
    /// matches anything, there is no queue and no question card.
    pub const UNRECORDED: Controls = Controls {
        composer: Selector::NONE,
        composer_scope: crate::native_scan::ComposerScope::WebArea,
        auxiliary_regions: &[],
        transcript_regions: &[],
        skip_panels: false,
        placeholders: &[],
        draft: Draft::Value,
        send: Selector::NONE,
        stop: Selector::NONE,
        approve: Selector::NONE,
        approval_scope: ApprovalScope::WebArea,
        permission_card_prefix: None,
        sessions: SessionList::PageRows,
        bound_window: false,
        pages: Pages::NONE,
        queue: None,
        questions: None,
    };

    /// Whether the composer's value is a draft: neither blank nor the
    /// placeholder an empty composer reports as its value.
    pub fn is_draft(&self, value: &str) -> bool {
        let trimmed = value.trim();
        !trimmed.is_empty() && !self.placeholders.contains(&trimmed)
    }

    /// Whether `node`, whose subrole is `subrole`, is one of the regions in
    /// `auxiliary_regions`.
    pub fn is_auxiliary_region(&self, subrole: &str, node: &impl AxQuery) -> bool {
        subrole == "AXLandmarkRegion"
            && [node.title(), node.description()]
                .into_iter()
                .flatten()
                .any(|name| self.auxiliary_regions.contains(&name.as_str()))
    }

    /// Whether `node`, whose subrole is `subrole`, is one of the groups in
    /// `transcript_regions`. A scan for controls or session rows keeps the
    /// node itself and skips everything below it.
    /// The rule for a look that reads one window only, if the app has one.
    pub fn in_window(&self) -> Option<InWindow> {
        match self.sessions {
            SessionList::Sidebar { in_window, .. } => in_window,
            SessionList::PageRows => None,
        }
    }

    pub fn is_transcript_region(&self, subrole: &str, node: &impl AxQuery) -> bool {
        subrole == "AXApplicationGroup"
            && [node.title(), node.description()]
                .into_iter()
                .flatten()
                .any(|name| self.transcript_regions.contains(&name.as_str()))
    }

    /// Whether the control scan keeps a node whose subrole is `subrole` but
    /// skips everything below it: a complementary landmark, or a landmark
    /// region whose ancestors include another landmark region
    /// (`in_region`), where the profile says those hold no controls
    /// (`skip_panels`).
    pub fn skips_panel(&self, subrole: &str, in_region: bool) -> bool {
        self.skip_panels
            && (subrole == "AXLandmarkComplementary"
                || (in_region && subrole == "AXLandmarkRegion"))
    }
}

impl AxQuery for AxNode {
    fn role(&self) -> String {
        self.role.clone()
    }
    fn title(&self) -> Option<String> {
        (!self.title.is_empty()).then(|| self.title.clone())
    }
    fn description(&self) -> Option<String> {
        (!self.description.is_empty()).then(|| self.description.clone())
    }
    fn placeholder(&self) -> Option<String> {
        (!self.placeholder.is_empty()).then(|| self.placeholder.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_chat::tests::tree;
    use crate::desktop_chat::{
        AxTree, ChatApp, ChatKey, conversation, history_opener, mode, mode_control,
        new_chat_control, obstruction, sidebar,
    };

    const CODEX_DESKTOP: &str = include_str!("../tests/fixtures/ax/codex-desktop.dump");
    const CLAUDE_CODE: &str = include_str!("../tests/fixtures/ax/claude-code.dump");
    const CATDESK_DUMP: &str = include_str!("../tests/fixtures/ax/catdesk.dump");
    const CLAUDE_CODE_RUNNING: &str = include_str!("../tests/fixtures/ax/claude-code-running.dump");
    const CLAUDE_CODE_QUESTION: &str =
        include_str!("../tests/fixtures/ax/claude-code-question.dump");
    const CODEX_DESKTOP_RUNNING: &str =
        include_str!("../tests/fixtures/ax/codex-desktop-running.dump");
    const CLAUDE_CODE_RUNNING_DRAFT: &str =
        include_str!("../tests/fixtures/ax/claude-code-running-draft.dump");
    const CODEX_DESKTOP_RUNNING_DRAFT: &str =
        include_str!("../tests/fixtures/ax/codex-desktop-running-draft.dump");
    const CHATGPT_NEW_DUMP: &str = include_str!("../tests/fixtures/ax/chatgpt-chat-new.dump");
    const CHATGPT_CHAT_DUMP: &str = include_str!("../tests/fixtures/ax/chatgpt-chat.dump");
    const CLAUDE_CHAT_DUMP: &str = include_str!("../tests/fixtures/ax/claude-chat-new.dump");
    const CLAUDE_CODE_TRANSCRIPT: &str =
        include_str!("../tests/fixtures/ax/claude-code-transcript.dump");
    const CLAUDE_CODE_FILES_PANEL: &str =
        include_str!("../tests/fixtures/ax/claude-code-files-panel.dump");
    const CODEX_DESKTOP_LONG: &str = include_str!("../tests/fixtures/ax/codex-desktop-long.dump");

    fn found(tree: &AxTree, selector: &Selector) -> Vec<usize> {
        (0..tree.nodes.len())
            .filter(|&i| selector.matches(&tree.nodes[i]))
            .collect()
    }

    /// Codex, idle, empty composer (recorded 2026-10-03, Mac-B, ChatGPT app
    /// in Codex mode): one composer showing its placeholder, no send button
    /// until text is typed, and the Markdown editor beside it is not a
    /// composer.
    #[test]
    fn codex_desktop_recording() {
        let tree = tree(CODEX_DESKTOP);
        let composers = found(&tree, &CODEX.composer);
        assert_eq!(composers.len(), 1);
        assert_eq!(tree.nodes[composers[0]].title, "Do anything");
        assert!(found(&tree, &CODEX.send).is_empty());
        idle(&tree, &CODEX);
        let text_areas = tree.nodes.iter().filter(|n| n.role == "AXTextArea").count();
        assert_eq!(text_areas, 2, "the composer and the Markdown editor");
    }

    /// The installed 26.1002.52244 bundle uses Work with Codex for existing
    /// threads (including these zh-CN / zh-HK / zh-TW translations). Apply
    /// those labels to the older recorded layouts: these are regression
    /// variants, not new live AX recordings.
    #[test]
    fn codex_followup_composer_labels_in_recorded_layouts() {
        for label in ["Work with Codex", "与 Codex 协作", "與 Codex 協作"] {
            for recording in [CODEX_DESKTOP, CODEX_DESKTOP_RUNNING] {
                let tree = tree(&recording.replace("Do anything", label));
                let composers = found(&tree, &CODEX.composer);
                assert_eq!(composers.len(), 1, "{label}");
                let value = tree.nodes[composers[0]].value.replace('⏎', "\n");
                assert!(!CODEX.is_draft(&value), "placeholder is not a draft");
                assert!(codex_submits(&tree).is_empty());
            }
            let tree = tree(&CODEX_DESKTOP_RUNNING_DRAFT.replace("Do anything", label));
            let composers = found(&tree, &CODEX.composer);
            assert_eq!(composers.len(), 1, "{label}");
            assert!(CODEX.is_draft(&tree.nodes[composers[0]].value));
            let submits = codex_submits(&tree);
            assert_eq!(submits.len(), 1);
            assert_eq!(tree.nodes[submits[0]].label(), "Queue");
        }
    }

    #[test]
    fn codex_composer_labels_remain_exact_and_role_scoped() {
        for label in [
            "Do anything",
            "Ask anything",
            "Work with Codex",
            "与 Codex 协作",
            "與 Codex 協作",
            "随心输入",
            "輸入任何任務",
            "想做什麼都可以",
        ] {
            for attr in [Attr::Title, Attr::Description, Attr::Placeholder] {
                let mut node = AxNode {
                    role: "AXTextArea".into(),
                    ..Default::default()
                };
                match attr {
                    Attr::Title => node.title = label.into(),
                    Attr::Description => node.description = label.into(),
                    Attr::Placeholder => node.placeholder = label.into(),
                    Attr::Name => unreachable!(),
                }
                assert!(CODEX.composer.matches(&node), "{attr:?}: {label}");
                assert!(!CODEX.is_draft(label));
                node.role = "AXButton".into();
                assert!(!CODEX.composer.matches(&node));
            }
        }
        for label in [
            "Ask ChatGPT",
            "Work with ChatGPT",
            "Work with Codex in a document",
            "Search",
            "",
        ] {
            let node = AxNode {
                role: "AXTextArea".into(),
                title: label.into(),
                ..Default::default()
            };
            assert!(!CODEX.composer.matches(&node), "{label}");
        }
    }

    /// Claude Code, idle (recorded 2026-10-03, Mac-B, Claude app in Code
    /// mode): three web areas each hold a Prompt composer and its Send
    /// button; "Send feedback" and "Run in terminal and send output to
    /// Claude" are not send buttons.
    #[test]
    fn claude_code_recording() {
        let tree = tree(CLAUDE_CODE);
        assert_eq!(found(&tree, &CLAUDE.composer).len(), 3);
        let sends = found(&tree, &CLAUDE.send);
        assert_eq!(sends.len(), 3);
        assert!(sends.iter().all(|&i| tree.nodes[i].description == "Send"));
        idle(&tree, &CLAUDE);
    }

    /// CatDesk, idle (recorded 2026-10-03, Mac-B): the chat input and the
    /// send slot showing its disabled hint.
    #[test]
    fn catdesk_recording() {
        let tree = tree(CATDESK_DUMP);
        let composers = found(&tree, &CATDESK.composer);
        assert_eq!(composers.len(), 1);
        assert_eq!(tree.nodes[composers[0]].description, "聊天输入框");
        let sends = found(&tree, &CATDESK.send);
        assert_eq!(sends.len(), 1);
        assert_eq!(
            tree.nodes[sends[0]].description,
            "Enter a message before sending"
        );
        idle(&tree, &CATDESK);
    }

    /// An idle conversation shows neither Stop nor a permission prompt;
    /// none of the hundreds of recorded controls is mistaken for one.
    fn idle(tree: &AxTree, controls: &Controls) {
        assert!(found(tree, &controls.stop).is_empty());
        assert!(found(tree, &controls.approve).is_empty());
    }

    /// The ChatGPT app's own New chat buttons (recorded in Codex mode, the
    /// same window chrome as Chat mode); no dialog or settings page covers
    /// it.
    #[test]
    fn chatgpt_chat_controls_in_the_recording() {
        let tree = tree(CODEX_DESKTOP);
        let new_chats = found(&tree, &CHATGPT_CHAT.new_chat);
        assert_eq!(new_chats.len(), 2);
        assert!(
            new_chats
                .iter()
                .all(|&i| tree.nodes[i].label() == "New chat")
        );
        assert_eq!(obstruction(ChatApp::ChatGpt, &tree), None);
    }

    /// Claude's sidebar Dismiss button closes a notice, not a dialog: only a
    /// close control inside a dialog is an obstruction.
    #[test]
    fn a_close_control_outside_a_dialog_is_no_obstruction() {
        let tree = tree(CLAUDE_CODE);
        assert_eq!(found(&tree, &CLAUDE_CHAT.close_dialog).len(), 1);
        assert_eq!(obstruction(ChatApp::Claude, &tree), None);
    }

    /// Claude Code with a turn running (recorded 2026-10-03, Mac-C): Send
    /// gives way to Stop, and Stop carries only a description. Live, its
    /// AXTitle is an empty string, not absent: reading the title first and
    /// falling back only when it is missing (Muster up to 1.0.32) never saw
    /// it, so a running Claude turn was neither shown nor interruptible.
    #[test]
    fn claude_code_running_recording() {
        let tree = tree(CLAUDE_CODE_RUNNING);
        assert_eq!(found(&tree, &CLAUDE.composer).len(), 1);
        assert!(found(&tree, &CLAUDE.send).is_empty());
        let stops = found(&tree, &CLAUDE.stop);
        assert_eq!(stops.len(), 1);
        let stop = &tree.nodes[stops[0]];
        assert_eq!(
            (stop.title.as_str(), stop.description.as_str()),
            ("", "Stop")
        );
        assert!(found(&tree, &CLAUDE.approve).is_empty());
    }

    /// Codex with a turn running (recorded 2026-10-03, Mac-C, ChatGPT app):
    /// Stop instead of a send button, and the empty composer reporting its
    /// placeholder as its value. No queued row.
    #[test]
    fn codex_desktop_running_recording() {
        let tree = tree(CODEX_DESKTOP_RUNNING);
        let composers = found(&tree, &CODEX.composer);
        assert_eq!(composers.len(), 1);
        let value = tree.nodes[composers[0]].value.trim_end_matches('⏎');
        assert!(CODEX.placeholders.contains(&value));
        assert!(found(&tree, &CODEX.send).is_empty());
        assert_eq!(found(&tree, &CODEX.stop).len(), 1);
        assert!(found(&tree, &CODEX.queue.as_ref().unwrap().row).is_empty());
        assert!(found(&tree, &CODEX.approve).is_empty());
    }

    /// Codex's submit controls that `composer_submits` keeps: those in the
    /// composer's branch, never a queued row's.
    fn codex_submits(tree: &AxTree) -> Vec<usize> {
        crate::native_send::composer_submits(&control_nodes(&CODEX, tree))
    }
    /// As the platform scan reads them: nothing inside an auxiliary region
    /// is a control of the session.
    fn control_nodes(controls: &Controls, tree: &AxTree) -> Vec<crate::native_send::ControlNode> {
        let queue = controls.queue.as_ref().unwrap();
        let mut aside = Vec::with_capacity(tree.nodes.len());
        tree.nodes
            .iter()
            .map(|n| {
                let inside = n.parent.is_some_and(|p: usize| aside[p])
                    || controls.is_auxiliary_region(&n.subrole, n);
                aside.push(inside);
                let composer = !inside && controls.composer.matches(n);
                crate::native_send::ControlNode {
                    parent: n.parent,
                    composer,
                    submit: !inside && !composer && controls.send.matches(n),
                    queued_delete: !inside && queue.row.matches(n),
                }
            })
            .collect()
    }

    /// Claude's side chat (recorded 2026-11-16, Claude desktop Code tab) is
    /// a "Side chat" region inside the primary pane, with its own Prompt
    /// composer and Send. Neither is the session's: the scan keeps the main
    /// composer and its Send.
    #[test]
    fn a_claude_side_chat_is_not_the_session_composer() {
        let tree = tree(
            r#"
AXWebArea title="Session - Claude Code"
  AXGroup/AXLandmarkMain
    AXGroup/AXLandmarkRegion title="Primary pane" desc="Primary pane"
      AXGroup
        AXTextArea title="Prompt" desc="Prompt"
        AXButton title="Send" desc="Send"
      AXGroup/AXLandmarkRegion title="Side chat" desc="Side chat"
        AXGroup
          AXTextArea title="Prompt" desc="Prompt"
          AXButton title="Send" desc="Send"
"#,
        );
        assert_eq!(found(&tree, &CLAUDE.composer), vec![4, 8]);
        let nodes = control_nodes(&CLAUDE, &tree);
        let subroles: Vec<_> = tree.nodes.iter().map(|n| n.subrole.clone()).collect();
        let chosen = crate::native_scan::choose_composer(CLAUDE.composer_scope, &nodes, &subroles);
        assert_eq!(chosen, Some(4));
        assert_eq!(crate::native_send::composer_submits_for(&nodes, 4), vec![5]);
        // Only a landmark region with that name, and only in Claude's profile.
        let side = &tree.nodes[6];
        assert!(CLAUDE.is_auxiliary_region("AXLandmarkRegion", side));
        assert!(!CLAUDE.is_auxiliary_region("AXGroup", side));
        assert!(!CLAUDE.is_auxiliary_region("AXLandmarkRegion", &tree.nodes[2]));
        assert!(!CODEX.is_auxiliary_region("AXLandmarkRegion", side));
    }

    /// Only an application group named as a transcript is one, and only in
    /// Claude's profile.
    #[test]
    fn claude_transcript_regions_are_named_application_groups() {
        let tree = tree(
            r#"
AXWebArea title="Session - Claude Code"
  AXGroup/AXApplicationGroup title="Chat messages" desc="Chat messages"
  AXGroup/AXApplicationGroup desc="Chat messages"
  AXGroup/AXLandmarkRegion title="Chat messages"
  AXGroup/AXApplicationGroup title="Code" desc="Code"
"#,
        );
        assert!(CLAUDE.is_transcript_region("AXApplicationGroup", &tree.nodes[1]));
        assert!(CLAUDE.is_transcript_region("AXApplicationGroup", &tree.nodes[2]));
        assert!(!CLAUDE.is_transcript_region("AXLandmarkRegion", &tree.nodes[3]));
        assert!(!CLAUDE.is_transcript_region("AXApplicationGroup", &tree.nodes[4]));
        assert!(!CODEX.is_transcript_region("AXApplicationGroup", &tree.nodes[1]));
        assert!(!Controls::UNRECORDED.is_transcript_region("AXApplicationGroup", &tree.nodes[1]));
    }

    /// Claude's control scan skips complementary landmarks and landmark
    /// regions inside another, and its sidebar scan the main landmark; no
    /// other app's scans do.
    #[test]
    fn claude_scans_skip_panels_and_the_main_landmark() {
        for in_region in [false, true] {
            assert!(CLAUDE.skips_panel("AXLandmarkComplementary", in_region));
            for subrole in [
                "AXLandmarkMain",
                "AXLandmarkNavigation",
                "AXApplicationGroup",
                "",
            ] {
                assert!(!CLAUDE.skips_panel(subrole, in_region), "{subrole}");
            }
            assert!(!CODEX.skips_panel("AXLandmarkComplementary", in_region));
            assert!(!CODEX.skips_panel("AXLandmarkRegion", in_region));
            assert!(!Controls::UNRECORDED.skips_panel("AXLandmarkComplementary", in_region));
        }
        // The primary pane is a region; the side panel is a region inside it.
        assert!(!CLAUDE.skips_panel("AXLandmarkRegion", false));
        assert!(CLAUDE.skips_panel("AXLandmarkRegion", true));
        let outside_main = |controls: &Controls| {
            matches!(
                controls.sessions,
                SessionList::Sidebar {
                    outside_main: true,
                    ..
                }
            )
        };
        assert!(outside_main(&CLAUDE));
        assert!(!outside_main(&CODEX));
    }

    /// Which page a URL names is profile data: the form of a session
    /// page, and where the app's Chat conversations live.
    #[test]
    fn a_profile_states_its_page_urls_and_its_window_scope() {
        const ID: &str = "0199A4E7-1D2C-7AB0-8C3D-4E5F60718293";
        let lower = ID.to_ascii_lowercase();
        assert_eq!(CLAUDE.pages.code, Some(CodePage::DesktopId));
        assert_eq!(CODEX.pages.code, Some(CodePage::Thread));
        assert_eq!(CATDESK.pages.code, Some(CodePage::Route));
        assert_eq!(Controls::UNRECORDED.pages, Pages::NONE);
        let claude = |raw: &str| CLAUDE.pages.chat_id(raw);
        assert_eq!(
            claude(&format!("https://claude.ai/chat/{ID}")),
            Some(lower.clone())
        );
        // Another host, another scheme, another path, and no UUID.
        assert_eq!(claude(&format!("https://chatgpt.com/chat/{ID}")), None);
        assert_eq!(claude(&format!("http://claude.ai/chat/{ID}")), None);
        assert_eq!(claude(&format!("https://claude.ai/project/{ID}")), None);
        assert_eq!(claude("https://claude.ai/chat/new"), None);
        assert_eq!(claude("https://claude.ai/new"), None);
        assert_eq!(claude("not a url"), None);
        let codex = |raw: &str| CODEX.pages.chat_id(raw);
        assert_eq!(codex(&format!("https://chatgpt.com/c/{ID}")), Some(lower));
        assert_eq!(codex(&format!("https://claude.ai/chat/{ID}")), None);
        assert_eq!(
            CATDESK
                .pages
                .chat_id(&format!("https://claude.ai/chat/{ID}")),
            None
        );
        // Claude and Codex show a session per window; CatDesk is read whole.
        assert!(CLAUDE.bound_window);
        assert!(CODEX.bound_window);
        assert!(!CATDESK.bound_window);
        let unrecorded = Controls::UNRECORDED;
        assert!(!unrecorded.bound_window);
    }

    /// A look that reads one window only takes Claude's list from the
    /// landmark named as the sidebar, and from no other landmark of the
    /// session page. Codex and CatDesk have no such rule.
    #[test]
    fn only_the_named_sidebar_is_the_list_of_a_look_at_one_window() {
        let rule = CLAUDE.in_window().unwrap();
        assert!(rule.lists("", "AXLandmarkComplementary", "Sidebar"));
        assert!(rule.lists("", "AXLandmarkNavigation", "侧边栏"));
        assert!(rule.lists("app-shell-sidebar", "", ""));
        // Which identifier is the sidebar's is the profile's to say.
        assert_eq!(rule.identifiers, ["app-shell-sidebar"]);
        let disclosure = rule.disclosure.expect("recorded nested session labels");
        assert_eq!(disclosure.show, "Show ");
        assert_eq!(disclosure.hide, "Hide nested sessions ");
        let unidentified = InWindow {
            identifiers: &[],
            ..rule
        };
        assert!(!unidentified.lists("app-shell-sidebar", "", ""));
        assert!(!rule.lists("", "", ""));
        assert!(unidentified.lists("", "AXLandmarkComplementary", "Sidebar"));
        assert!(!rule.lists("", "AXLandmarkComplementary", "Session details"));
        assert!(!rule.lists(
            "",
            "AXLandmarkNavigation",
            "Repository and pull request controls"
        ));
        assert!(!rule.lists("", "AXButton", "Sidebar"));
        assert_eq!(rule.unavailable, Some("Claude is temporarily unavailable"));
        assert_eq!(CODEX.in_window(), None);
        assert_eq!(CATDESK.in_window(), None);
        assert_eq!(Controls::UNRECORDED.in_window(), None);
    }

    /// `muster_platform::macos::ax::MAX_NODES`: what the platform's control
    /// and sidebar walks read at most before reporting an incomplete scan.
    const PLATFORM_NODE_LIMIT: usize = 4096;

    /// `i`'s ancestors, nearest first.
    fn ancestors(tree: &AxTree, i: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(tree.nodes[i].parent, |&p| tree.nodes[p].parent)
    }

    /// The application groups that hold a conversation's messages: the
    /// nearest such group above each message article.
    fn message_lists(tree: &AxTree) -> Vec<usize> {
        let mut lists: Vec<usize> = (0..tree.nodes.len())
            .filter(|&i| tree.nodes[i].subrole == "AXDocumentArticle")
            .filter_map(|i| {
                ancestors(tree, i).find(|&a| tree.nodes[a].subrole == "AXApplicationGroup")
            })
            .collect();
        lists.sort_unstable();
        lists.dedup();
        lists
    }

    /// The Claude Code window of 2026-11-24 (Claude desktop Code tab, one
    /// session open, idle, empty composer; the menu bar left out). The
    /// session sidebar is a complementary landmark beside the main landmark.
    /// The main landmark holds the primary pane, a landmark region, which
    /// holds the message list, which is the group the profile names as a
    /// transcript, the activity panel, a second complementary landmark, and
    /// the composer. The window of 2026-11-25 has a file open in the side
    /// panel instead of the activity panel: a landmark region inside the
    /// primary pane. In these and in every older Claude Code recording
    /// (idle, running, with a draft, with a question card), no composer,
    /// Send or Stop is inside a message list or a panel. Where a recording
    /// still names the session sidebar, it is outside the main landmark. So
    /// the scans that skip those regions miss none of them.
    #[test]
    fn recorded_claude_regions_keep_session_controls_apart() {
        let recorded = tree(CLAUDE_CODE_TRANSCRIPT);
        let named: Vec<_> = (0..recorded.nodes.len())
            .filter(|&i| {
                CLAUDE.is_transcript_region(&recorded.nodes[i].subrole, &recorded.nodes[i])
            })
            .collect();
        assert_eq!(named.len(), 1);
        assert_eq!(message_lists(&recorded), named);
        let names = |tree: &AxTree| -> Vec<String> {
            panels(tree)
                .into_iter()
                .map(|i| tree.nodes[i].subrole.clone())
                .collect()
        };
        assert_eq!(
            names(&recorded),
            ["AXLandmarkComplementary"; 2],
            "the session sidebar and the activity panel"
        );
        assert_eq!(
            names(&tree(CLAUDE_CODE_FILES_PANEL)),
            ["AXLandmarkComplementary", "AXLandmarkRegion"],
            "the session sidebar and the side panel"
        );
        let mut sidebars = 0;
        for dump in [
            CLAUDE_CODE_TRANSCRIPT,
            CLAUDE_CODE_FILES_PANEL,
            CLAUDE_CODE,
            CLAUDE_CODE_RUNNING,
            CLAUDE_CODE_RUNNING_DRAFT,
            CLAUDE_CODE_QUESTION,
        ] {
            let tree = tree(dump);
            let lists = message_lists(&tree);
            assert!(!lists.is_empty());
            let controls: Vec<_> = (0..tree.nodes.len())
                .filter(|&i| {
                    let n = &tree.nodes[i];
                    CLAUDE.composer.matches(n)
                        || CLAUDE.send.matches(n)
                        || (n.role == "AXButton" && CLAUDE.stop.matches(n))
                })
                .collect();
            assert!(!controls.is_empty());
            for i in controls {
                assert!(
                    ancestors(&tree, i).all(|a| !lists.contains(&a) && !is_panel(&tree, a)),
                    "{:?} is inside a message list or a panel",
                    tree.nodes[i]
                );
            }
            for i in session_sidebars(&tree) {
                sidebars += 1;
                assert!(
                    ancestors(&tree, i).all(|a| {
                        !lists.contains(&a) && tree.nodes[a].subrole != "AXLandmarkMain"
                    }),
                    "the session sidebar is inside the main landmark"
                );
            }
        }
        assert_eq!(
            sidebars, 2,
            "older recordings have their sidebar's name redacted"
        );
    }

    /// Whether the Claude control scan keeps `i` but skips everything below
    /// it as a panel (`skips_panel`).
    fn is_panel(tree: &AxTree, i: usize) -> bool {
        let in_region = ancestors(tree, i).any(|a| tree.nodes[a].subrole == "AXLandmarkRegion");
        CLAUDE.skips_panel(&tree.nodes[i].subrole, in_region)
    }

    /// The panels the Claude control scan skips, in tree order: those
    /// inside no other panel.
    fn panels(tree: &AxTree) -> Vec<usize> {
        (0..tree.nodes.len())
            .filter(|&i| is_panel(tree, i) && !ancestors(tree, i).any(|a| is_panel(tree, a)))
            .collect()
    }

    /// The landmarks the Claude profile reads as its session sidebar.
    fn session_sidebars(tree: &AxTree) -> Vec<usize> {
        (0..tree.nodes.len())
            .filter(|&i| {
                let n = &tree.nodes[i];
                CLAUDE
                    .in_window()
                    .unwrap()
                    .lists(&n.identifier, &n.subrole, n.label())
            })
            .collect()
    }

    /// The first message of the recording's transcript.
    fn first_message(tree: &AxTree) -> usize {
        let transcript = (0..tree.nodes.len())
            .find(|&i| CLAUDE.is_transcript_region(&tree.nodes[i].subrole, &tree.nodes[i]))
            .unwrap();
        tree.preorder(transcript)
            .into_iter()
            .find(|&i| tree.nodes[i].subrole == "AXDocumentArticle")
            .unwrap()
    }

    /// The first section of the recording's activity panel: the
    /// complementary landmark inside the main landmark.
    fn first_panel_section(tree: &AxTree) -> usize {
        let panel = (0..tree.nodes.len())
            .find(|&i| {
                tree.nodes[i].subrole == "AXLandmarkComplementary"
                    && ancestors(tree, i).any(|a| tree.nodes[a].subrole == "AXLandmarkMain")
            })
            .unwrap();
        tree.preorder(panel)
            .into_iter()
            .find(|&i| tree.nodes[i].subrole == "AXLandmarkRegion")
            .unwrap()
    }

    /// `tree` with copies of `template` added beside it until their parent
    /// holds more than twice the platform's node limit: the shape of a long
    /// conversation or a large panel, every other node as recorded. Copies
    /// are appended, so every recorded node keeps its index.
    fn grown(mut tree: AxTree, template: usize) -> AxTree {
        let parent = tree.nodes[template].parent.unwrap();
        // Preorder: a parent is copied before its children.
        let original = tree.preorder(template);
        while tree.preorder(parent).len() <= 2 * PLATFORM_NODE_LIMIT {
            let mut copies = std::collections::HashMap::new();
            for &i in &original {
                let at = if i == template {
                    parent
                } else {
                    copies[&tree.nodes[i].parent.unwrap()]
                };
                let mut node = tree.nodes[i].clone();
                node.children.clear();
                node.parent = Some(at);
                let copy = tree.nodes.len();
                tree.nodes.push(node);
                tree.nodes[at].children.push(copy);
                copies.insert(i, copy);
            }
        }
        tree
    }

    /// What a control scan walks past: it keeps such a node but reads
    /// nothing below it.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Prune {
        /// Nothing: the scan before ADR 0307.
        Nothing,
        /// Transcripts and complementary landmarks: the scan before it
        /// skipped landmark regions inside another.
        Asides,
        /// Transcripts and panels (`skips_panel`).
        Panels,
    }

    /// What the platform's control scan (`find_controls`) reads: breadth
    /// first from the conversation's web area, at most the node limit, and
    /// nothing below what `prune` names. `None` when the limit stopped it;
    /// otherwise the tree index of each node read and the composer it chose.
    fn control_scan(tree: &AxTree, prune: Prune) -> Option<(Vec<usize>, Option<usize>)> {
        let queue = CLAUDE.queue.as_ref().unwrap();
        let root = (0..tree.nodes.len())
            .find(|&i| {
                tree.nodes[i].role == "AXWebArea"
                    && tree.nodes[i].url.starts_with("https://claude.ai/")
            })
            .unwrap();
        let (mut order, mut nodes, mut subroles, mut aside, mut regions) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut todo = std::collections::VecDeque::from([(root, None)]);
        while let Some((i, parent)) = todo.pop_front() {
            if order.len() >= PLATFORM_NODE_LIMIT {
                return None;
            }
            let n = &tree.nodes[i];
            let index = order.len();
            let in_region = parent.is_some_and(|p: usize| regions[p]);
            let inside = parent.is_some_and(|p: usize| aside[p])
                || CLAUDE.is_auxiliary_region(&n.subrole, n);
            let composer = !inside && CLAUDE.composer.matches(n);
            let button = n.role == "AXButton";
            nodes.push(crate::native_send::ControlNode {
                parent,
                composer,
                submit: !inside
                    && !composer
                    && (CLAUDE.send.matches(n) || (button && CLAUDE.stop.matches(n))),
                queued_delete: !inside && button && queue.row.matches(n),
            });
            aside.push(inside);
            regions.push(in_region || n.subrole == "AXLandmarkRegion");
            subroles.push(n.subrole.clone());
            order.push(i);
            let transcript = CLAUDE.is_transcript_region(&n.subrole, n);
            let skipped = match prune {
                Prune::Nothing => false,
                Prune::Asides => transcript || n.subrole == "AXLandmarkComplementary",
                Prune::Panels => transcript || CLAUDE.skips_panel(&n.subrole, in_region),
            };
            if !skipped {
                todo.extend(n.children.iter().map(|&child| (child, Some(index))));
            }
        }
        let chosen = crate::native_scan::choose_composer(CLAUDE.composer_scope, &nodes, &subroles)
            .map(|index| order[index]);
        Some((order, chosen))
    }

    /// What the platform's sidebar scan (`scan_sidebar` for Claude) reads
    /// to find the session sidebar: the whole app, stopping at the menu bar
    /// and at each sidebar landmark. With `prune` it also stops at a
    /// transcript and at the main landmark, and reads the main landmark only
    /// when it found no sidebar beside it. How the walk ended, the sidebars
    /// found and the nodes read.
    fn sidebar_scan(tree: &AxTree, prune: bool) -> (&'static str, Vec<usize>, usize) {
        let walk = |skip_main: bool| {
            let mut navigation = Vec::new();
            let (read, stop, _) = crate::native_tree::walk_pruned(
                0usize,
                PLATFORM_NODE_LIMIT,
                std::time::Duration::from_secs(60),
                |&i| Some(tree.nodes[i].children.clone()),
                |&i| {
                    let n = &tree.nodes[i];
                    if n.role == "AXMenuBar"
                        || (prune && CLAUDE.is_transcript_region(&n.subrole, n))
                        || (skip_main && n.subrole == "AXLandmarkMain")
                    {
                        return false;
                    }
                    if CLAUDE
                        .in_window()
                        .unwrap()
                        .lists(&n.identifier, &n.subrole, n.label())
                    {
                        navigation.push(i);
                        return false;
                    }
                    true
                },
            );
            (stop, navigation, read)
        };
        let beside = walk(prune);
        if prune && beside.1.is_empty() {
            return walk(false);
        }
        beside
    }

    /// A long Claude conversation (2026-11-24: a session whose transcript
    /// pushed the window past 4,096 elements) stopped the control scan
    /// before the composer and the sidebar scan before it could prove one
    /// match, so the session could neither be sent to nor be selected. A
    /// large panel beside the conversation does the same. With the
    /// transcript and the panels skipped (control scan) and the main
    /// landmark skipped (sidebar scan), both scans complete and read exactly
    /// what they read in the recording, with the same composer and the same
    /// single sidebar.
    #[test]
    fn long_transcripts_and_large_panels_leave_claude_scans_complete() {
        let recorded = tree(CLAUDE_CODE_TRANSCRIPT);
        let (full, composer) = control_scan(&recorded, Prune::Nothing).unwrap();
        let composer = composer.unwrap();
        assert_eq!(recorded.nodes[composer].description, "Prompt");
        let (read, chosen) = control_scan(&recorded, Prune::Panels).unwrap();
        assert_eq!(chosen, Some(composer));
        assert!(read.len() < full.len());
        let (stop, sidebars, everything) = sidebar_scan(&recorded, false);
        assert_eq!((stop, sidebars.len()), ("complete", 1));
        let beside = sidebar_scan(&recorded, true);
        assert_eq!((beside.0, &beside.1), (stop, &sidebars));
        assert!(beside.2 < everything);

        let (message, section) = (first_message(&recorded), first_panel_section(&recorded));
        let long = grown(recorded.clone(), message);
        let large = grown(recorded.clone(), section);
        let both = grown(long.clone(), section);
        for (name, tree) in [
            ("long transcript", &long),
            ("large panel", &large),
            ("both", &both),
        ] {
            assert_eq!(
                control_scan(tree, Prune::Nothing),
                None,
                "{name}: the limit stops the old scan"
            );
            assert_eq!(sidebar_scan(tree, false).0, "node_limit", "{name}");
            assert_eq!(
                control_scan(tree, Prune::Panels),
                Some((read.clone(), Some(composer))),
                "{name}: the scan reads what it read in the recording"
            );
            assert_eq!(sidebar_scan(tree, true), beside, "{name}");
        }
    }

    /// Claude Code with a Markdown file open in the side panel (recorded
    /// 2026-11-25, Claude desktop Code tab, one session open, idle; the
    /// menu bar left out). The side panel is a landmark region inside the
    /// primary pane, beside the conversation, and holds 4,025 elements for
    /// that one file. So a control scan that skipped only the transcript and
    /// the complementary landmarks still stopped at the node limit before
    /// the composer, and the session could not be sent to, while the
    /// sidebar scan read the whole app and stopped too. Skipping the panel
    /// as well, the control scan completes with the window's one composer
    /// and reads nothing inside the panel; the sidebar scan beside the main
    /// landmark completes with one session sidebar.
    #[test]
    fn a_file_open_beside_a_claude_conversation_leaves_its_scans_complete() {
        let recorded = tree(CLAUDE_CODE_FILES_PANEL);
        assert_eq!(control_scan(&recorded, Prune::Nothing), None);
        assert_eq!(control_scan(&recorded, Prune::Asides), None);
        let (read, chosen) = control_scan(&recorded, Prune::Panels).unwrap();
        assert_eq!(
            chosen.map(|i| recorded.nodes[i].description.as_str()),
            Some("Prompt")
        );
        assert_eq!(found(&recorded, &CLAUDE.composer), Vec::from_iter(chosen));
        let [_, side] = panels(&recorded)[..] else {
            unreachable!()
        };
        assert_eq!(recorded.nodes[side].subrole, "AXLandmarkRegion");
        let inside = recorded.preorder(side);
        assert!(inside.len() > PLATFORM_NODE_LIMIT - read.len());
        assert!(read.contains(&side) && inside[1..].iter().all(|i| !read.contains(i)));

        assert_eq!(sidebar_scan(&recorded, false).0, "node_limit");
        let (stop, sidebars, _) = sidebar_scan(&recorded, true);
        assert_eq!((stop, sidebars), ("complete", session_sidebars(&recorded)));
    }

    /// What the platform's question walk (`Tree::read`, which finds a
    /// question card's form) and queued-message walk read: depth first from
    /// the conversation's web area, at most the node limit, and with
    /// `prune` nothing below a panel (`skips_panel`). Unlike the control
    /// scan they read the transcript, where proposals, wrap-ups and queued
    /// messages are. `None` when the limit stopped the walk; otherwise the
    /// tree index of each node read.
    fn form_walk(tree: &AxTree, prune: bool) -> Option<Vec<usize>> {
        let root = (0..tree.nodes.len())
            .find(|&i| {
                tree.nodes[i].role == "AXWebArea"
                    && tree.nodes[i].url.starts_with("https://claude.ai/")
            })
            .unwrap();
        let mut read = Vec::new();
        let mut todo = vec![(root, false)];
        while let Some((i, in_region)) = todo.pop() {
            if read.len() >= PLATFORM_NODE_LIMIT {
                return None;
            }
            read.push(i);
            let n = &tree.nodes[i];
            if !(prune && CLAUDE.skips_panel(&n.subrole, in_region)) {
                let region = in_region || n.subrole == "AXLandmarkRegion";
                todo.extend(n.children.iter().rev().map(|&child| (child, region)));
            }
        }
        Some(read)
    }

    /// Answering a question card in the session with a file open beside it
    /// still failed once its control scan completed: the question walk read
    /// the whole web area and stopped at the node limit ("The question
    /// accessibility tree is incomplete", 2026-11-25). Skipping the panels
    /// as well, it reads a tenth of the limit there, with every node of the
    /// transcript, the composer and nothing inside the side panel. On the
    /// recording with a question card it still reads the whole card.
    #[test]
    fn a_file_open_beside_a_claude_conversation_leaves_its_form_walks_complete() {
        let recorded = tree(CLAUDE_CODE_FILES_PANEL);
        assert_eq!(form_walk(&recorded, false), None);
        let read = form_walk(&recorded, true).unwrap();
        assert!(read.len() < PLATFORM_NODE_LIMIT / 10);
        let [transcript] = message_lists(&recorded)[..] else {
            unreachable!()
        };
        assert!(
            recorded
                .preorder(transcript)
                .iter()
                .all(|i| read.contains(i))
        );
        let composers = found(&recorded, &CLAUDE.composer);
        assert!(!composers.is_empty() && composers.iter().all(|i| read.contains(i)));
        let [_, side] = panels(&recorded)[..] else {
            unreachable!()
        };
        let inside = recorded.preorder(side);
        assert!(read.contains(&side) && inside[1..].iter().all(|i| !read.contains(i)));

        let card = tree(CLAUDE_CODE_QUESTION);
        let read = form_walk(&card, true).unwrap();
        let cards = CLAUDE.questions.as_ref().unwrap();
        let [next] = (0..card.nodes.len())
            .filter(|&i| {
                card.nodes[i].role == "AXButton" && cards.next.contains(&card.nodes[i].label())
            })
            .collect::<Vec<_>>()[..]
        else {
            unreachable!()
        };
        let form = card.nodes[next].parent.unwrap();
        assert!(card.preorder(form).iter().all(|i| read.contains(i)));
        assert!(
            found(&card, &CLAUDE.composer)
                .iter()
                .all(|i| read.contains(i))
        );
    }

    /// A long Codex conversation in the current ChatGPT app (recorded
    /// 2026-11-25, Codex mode, 38 user messages, idle, empty composer; the
    /// menu bar left out). The app renders only the latest exchange: one
    /// landmark region holds it and the composer, and a navigation landmark
    /// beside it jumps to each user message. The whole web area stays under
    /// a quarter of the node limit, so Codex's control scan, which skips
    /// nothing (ADR 0307), completes, and the profile finds its one
    /// composer in this layout.
    #[test]
    fn a_long_codex_conversation_renders_only_its_latest_exchange() {
        let tree = tree(CODEX_DESKTOP_LONG);
        let web = (0..tree.nodes.len())
            .find(|&i| tree.nodes[i].role == "AXWebArea")
            .unwrap();
        assert!(tree.preorder(web).len() < PLATFORM_NODE_LIMIT / 4);
        let jumps = (0..tree.nodes.len())
            .find(|&i| {
                tree.nodes[i].subrole == "AXLandmarkNavigation"
                    && ancestors(&tree, i).any(|a| tree.nodes[a].subrole == "AXLandmarkMain")
            })
            .unwrap();
        let jumps = &tree.nodes[jumps].children;
        assert_eq!(jumps.len(), 38, "one per user message");
        assert!(jumps.iter().all(|&i| tree.nodes[i].role == "AXButton"));
        let replies = tree
            .nodes
            .iter()
            .filter(|n| n.role == "AXHeading" && n.title == "ChatGPT said:")
            .count();
        assert_eq!(replies, 1, "only the latest exchange is rendered");

        let composers = found(&tree, &CODEX.composer);
        assert_eq!(composers.len(), 1);
        let nodes = control_nodes(&CODEX, &tree);
        let subroles: Vec<_> = tree.nodes.iter().map(|n| n.subrole.clone()).collect();
        let chosen = crate::native_scan::choose_composer(CODEX.composer_scope, &nodes, &subroles);
        assert_eq!(chosen, Some(composers[0]));
        assert!(!CODEX.is_draft(&tree.nodes[composers[0]].value.replace('⏎', "\n")));
        assert!(codex_submits(&tree).is_empty());
        idle(&tree, &CODEX);
    }

    /// With no session sidebar beside the main landmark, because it is
    /// hidden or an app update moved it inside, the sidebar scan reads the
    /// main landmark too, as it did before, and finds a moved sidebar there.
    #[test]
    fn claude_sidebar_scan_reads_the_main_landmark_when_nothing_is_beside_it() {
        let recorded = tree(CLAUDE_CODE_TRANSCRIPT);
        let (_, sidebars, beside) = sidebar_scan(&recorded, true);
        let [sidebar] = sidebars[..] else {
            unreachable!()
        };
        let main = (0..recorded.nodes.len())
            .find(|&i| recorded.nodes[i].subrole == "AXLandmarkMain")
            .unwrap();
        let shell = recorded.nodes[sidebar].parent.unwrap();
        let mut moved = recorded.clone();
        moved.nodes[shell].children.retain(|&c| c != sidebar);
        moved.nodes[main].children.push(sidebar);
        moved.nodes[sidebar].parent = Some(main);
        let (stop, found, read) = sidebar_scan(&moved, true);
        assert_eq!((stop, found), ("complete", sidebars));
        assert!(read > beside, "the second walk read the main landmark");

        let mut hidden = recorded;
        hidden.nodes[shell].children.retain(|&c| c != sidebar);
        let (stop, found, _) = sidebar_scan(&hidden, true);
        assert_eq!((stop, found), ("complete", vec![]));
    }

    /// Claude's queued rows carry their own Send now, so its sends are kept
    /// to the composer's branch too: each recorded composer still reaches
    /// its own Send. (A dump holds every conversation view; a scan holds
    /// one.)
    #[test]
    fn claude_send_stays_in_the_composer_branch() {
        for dump in [CLAUDE_CODE, CLAUDE_CODE_RUNNING_DRAFT] {
            let tree = tree(dump);
            let nodes = control_nodes(&CLAUDE, &tree);
            let sends: Vec<_> = found(&tree, &CLAUDE.composer)
                .into_iter()
                .flat_map(|composer| {
                    let sends = crate::native_send::composer_submits_for(&nodes, composer);
                    assert_eq!(sends.len(), 1);
                    sends
                })
                .collect();
            assert_eq!(sends, found(&tree, &CLAUDE.send));
        }
    }

    /// A running turn with a draft in the composer (recorded 2026-10-03,
    /// Mac-C). Neither app shows Stop then: Claude shows Send, which queues
    /// the prompt into the running turn, and Codex shows Queue in the
    /// composer's branch. So a draft hides a running turn from the Stop
    /// check, and an interrupt finds nothing to press until it is cleared.
    #[test]
    fn running_with_a_draft_recordings() {
        let claude = tree(CLAUDE_CODE_RUNNING_DRAFT);
        assert_eq!(found(&claude, &CLAUDE.composer).len(), 1);
        let sends = found(&claude, &CLAUDE.send);
        assert_eq!(sends.len(), 1);
        assert_eq!(claude.nodes[sends[0]].description, "Send");
        assert!(found(&claude, &CLAUDE.stop).is_empty());

        let codex = tree(CODEX_DESKTOP_RUNNING_DRAFT);
        let composers = found(&codex, &CODEX.composer);
        assert_eq!(composers.len(), 1);
        let draft = codex.nodes[composers[0]].value.trim_end_matches('⏎');
        assert!(!draft.is_empty() && !CODEX.placeholders.contains(&draft));
        assert!(found(&codex, &CODEX.stop).is_empty());
        let submits = codex_submits(&codex);
        assert_eq!(submits.len(), 1);
        assert_eq!(codex.nodes[submits[0]].label(), "Queue");
        // With an empty composer there is nothing to submit.
        assert!(codex_submits(&tree(CODEX_DESKTOP_RUNNING)).is_empty());
    }

    /// What the visible controls say about each recorded turn when the
    /// app's runtime status is missing: Stop means running, an idle page is
    /// idle, and a running turn with a draft, whose Stop is hidden, is
    /// unknown rather than idle. (The dump writes a newline as ⏎.)
    #[test]
    fn observed_states_of_the_recordings() {
        use crate::model::SessionState::{Idle, Running, Unknown};
        let state = |dump: &str, controls: &Controls| {
            let tree = tree(dump);
            let stop = found(&tree, &controls.stop)
                .iter()
                .any(|&i| tree.nodes[i].enabled);
            let draft = found(&tree, &controls.composer)
                .iter()
                .any(|&i| controls.is_draft(&tree.nodes[i].value.replace('⏎', "\n")));
            crate::native_send::observed_state(false, stop, draft)
        };
        assert_eq!(state(CLAUDE_CODE, &CLAUDE), Idle);
        assert_eq!(state(CODEX_DESKTOP, &CODEX), Idle);
        assert_eq!(state(CATDESK_DUMP, &CATDESK), Idle);
        assert_eq!(state(CLAUDE_CODE_RUNNING, &CLAUDE), Running);
        assert_eq!(state(CODEX_DESKTOP_RUNNING, &CODEX), Running);
        assert_eq!(state(CLAUDE_CODE_RUNNING_DRAFT, &CLAUDE), Unknown);
        assert_eq!(state(CODEX_DESKTOP_RUNNING_DRAFT, &CODEX), Unknown);
    }

    /// Claude's Recents list older sessions behind "Show <count> more in
    /// Recents", or behind "Show more sessions" in the build recorded on
    /// 2026-11-24.
    #[test]
    fn more_sessions_control_is_named_with_a_count_or_as_a_whole() {
        let SessionList::Sidebar {
            more: Some(more), ..
        } = CLAUDE.sessions
        else {
            unreachable!()
        };
        assert!(more.matches("Show 20 more in Recents"));
        assert!(more.matches("Show 5 more in Recents"));
        assert!(more.matches("Show more sessions"));
        for name in [
            "Show more",
            "Show more sessions now",
            "Show 20 more sessions",
            "Show  more in Recents",
            "Show twenty more in Recents",
            "Show 20 more in Pinned",
            "Show 20 more in Recents now",
        ] {
            assert!(!more.matches(name), "{name}");
        }
    }

    /// Only an app whose conversation is a separate web area may have that
    /// view skipped while the session list is looked up (ADR 0080/0091).
    #[test]
    fn only_separate_conversation_views_are_pruned() {
        let SessionList::Sidebar {
            separate_conversation_views: claude,
            ..
        } = CLAUDE.sessions
        else {
            unreachable!()
        };
        assert!(
            claude,
            "Claude.app keeps the shell and each conversation apart"
        );
        let SessionList::Sidebar {
            separate_conversation_views: codex,
            ..
        } = CODEX.sessions
        else {
            unreachable!()
        };
        assert!(
            !codex,
            "ChatGPT.app exposes the sidebar inside the conversation's web area"
        );
    }

    /// A placeholder echo or blank value is no draft.
    #[test]
    fn drafts_exclude_blanks_and_placeholders() {
        assert!(!CODEX.is_draft("Do anything\n"));
        assert!(!CLAUDE.is_draft("\n"));
        assert!(!CLAUDE.is_draft("  "));
        assert!(CODEX.is_draft("test"));
        assert!(CLAUDE.is_draft("Do anything"));
    }

    /// A Claude Code question card (recorded 2026-10-03, Mac-C: the first
    /// of two questions, the turn waiting on it). Options carry their label
    /// on a text child, "Other" among them; the card has its own free-text
    /// field, which is not the composer, and a Next command.
    #[test]
    fn claude_code_question_card_recording() {
        let tree = tree(CLAUDE_CODE_QUESTION);
        let cards = CLAUDE.questions.as_ref().unwrap();
        let buttons = |labels: &[&str]| -> Vec<usize> {
            (0..tree.nodes.len())
                .filter(|&i| {
                    tree.nodes[i].role == "AXButton" && labels.contains(&tree.nodes[i].label())
                })
                .collect()
        };
        let next = buttons(cards.next);
        assert_eq!(next.len(), 1);
        let card = tree.nodes[next[0]].parent.unwrap();
        let inside = tree.preorder(card);
        let other: Vec<usize> = inside
            .iter()
            .copied()
            .filter(|&i| {
                tree.nodes[i].role == "AXButton"
                    && tree.nodes[i].children.iter().any(|&c| {
                        tree.nodes[c].role == "AXStaticText"
                            && cards.other.contains(&tree.nodes[c].value.as_str())
                    })
            })
            .collect();
        assert_eq!(other.len(), 1);
        let fields: Vec<usize> = inside
            .iter()
            .copied()
            .filter(|&i| tree.nodes[i].role == "AXTextArea")
            .collect();
        assert_eq!(fields.len(), 1);
        assert!(!CLAUDE.composer.matches(&tree.nodes[fields[0]]));
        assert!(
            buttons(cards.submit).is_empty(),
            "the first page has no Submit"
        );
        assert_eq!(found(&tree, &CLAUDE.composer).len(), 1);
        assert_eq!(found(&tree, &CLAUDE.stop).len(), 1);
    }

    /// The ChatGPT app's Chat mode (recorded 2026-10-03, Mac-C), on its
    /// new-chat page and in a conversation: Chat mode is read from the mode
    /// pop-up, which must be opened before an entry can be chosen; the new
    /// page is the new conversation; a conversation has its composer and
    /// Send, its text and its row in the navigation lists, where project
    /// rows and row actions are never conversations.
    #[test]
    fn chatgpt_chat_recordings() {
        let app = ChatApp::ChatGpt;
        let new = tree(CHATGPT_NEW_DUMP);
        let view = mode(app, &new);
        assert_eq!(view.chat, Some(true));
        assert!(view.opener.is_some() && view.switch.is_none());
        assert_eq!(conversation(app, &new).unwrap().key, ChatKey::New);
        assert!(new_chat_control(app, &new).is_some());
        assert_eq!(obstruction(app, &new), None);

        let tree = tree(CHATGPT_CHAT_DUMP);
        assert_eq!(mode(app, &tree).chat, Some(true));
        let chat = conversation(app, &tree).unwrap();
        assert!(matches!(chat.key, ChatKey::Title(_)));
        assert_eq!(chat.composer.len(), 1);
        assert_eq!(chat.send.len(), 1);
        assert!(chat.stop.is_none());
        assert!(!chat.lines.is_empty());
        let rows = sidebar(app, &tree);
        assert!(rows.iter().any(|row| row.key == chat.key));
        let HistoryRows::Lists {
            actions, project, ..
        } = CHATGPT_CHAT.history
        else {
            unreachable!()
        };
        assert!(rows.iter().all(|row| {
            !actions.contains(&row.title.as_str()) && !row.title.starts_with(project)
        }));
    }

    /// The Claude app's Chat mode on its new-chat page (recorded
    /// 2026-10-03, Mac-C): the page URL says Chat; the Mode radios are
    /// "Claude" and "Code, <status>"; recents are title buttons beside
    /// their "More options for <title>" menus, with View all and New.
    #[test]
    fn claude_chat_recording() {
        let app = ChatApp::Claude;
        let tree = tree(CLAUDE_CHAT_DUMP);
        let view = mode(app, &tree);
        assert_eq!(view.chat, Some(true));
        assert_eq!(tree.nodes[view.switch.unwrap()].label(), "Claude");
        let code = mode_control(app, &tree, false).unwrap();
        assert!(tree.nodes[code].label().starts_with("Code, "));
        assert_eq!(conversation(app, &tree).unwrap().key, ChatKey::New);
        assert_eq!(
            tree.nodes[new_chat_control(app, &tree).unwrap()].label(),
            "New"
        );
        assert_eq!(
            tree.nodes[history_opener(app, &tree).unwrap()].label(),
            "View all"
        );
        let rows = sidebar(app, &tree);
        assert_eq!(rows.len(), 19);
        assert!(rows.iter().all(|row| {
            let menu = format!("More options for {}", row.title);
            tree.nodes.iter().any(|n| n.label() == menu)
        }));
    }

    /// A profile never matches across roles or by a partial label.
    #[test]
    fn labels_match_exactly_and_only_on_their_role() {
        let node = |role: &str, description: &str| AxNode {
            role: role.into(),
            description: description.into(),
            ..Default::default()
        };
        assert!(CLAUDE.send.matches(&node("AXButton", "Send")));
        assert!(!CLAUDE.send.matches(&node("AXButton", "Send feedback")));
        assert!(!CLAUDE.send.matches(&node("AXLink", "Send")));
        assert!(!CLAUDE.composer.matches(&node("AXTextField", "Prompt")));
    }

    /// A control's name is its title when it has one, else its
    /// description.
    #[test]
    fn a_name_is_the_title_else_the_description() {
        let button = |title: &str, description: &str| AxNode {
            role: "AXButton".into(),
            title: title.into(),
            description: description.into(),
            ..Default::default()
        };
        assert!(CODEX.stop.matches(&button("", "Stop")));
        assert!(CODEX.stop.matches(&button("Stop", "")));
        assert!(!CODEX.stop.matches(&button("Pin chat", "Stop")));
        assert!(CLAUDE.approve.matches(&button("Allow once", "")));
        assert!(!CLAUDE.approve.matches(&button("Allow for this chat", "")));
        assert!(CHATGPT_CHAT.leave_settings.is_some() && CLAUDE_CHAT.leave_settings.is_none());
    }

    #[test]
    fn codex_approval_scope_excludes_observed_review_pane_and_sidebar() {
        let chain = |roles: &[&str]| roles.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        // Mac-C's real Computer Use card is beneath the main landmark.
        let card = chain(&["", "", "AXLandmarkMain", ""]);
        assert!(CODEX.approval_scope.admits(&card, true));
        // The adjacent code review Reject is a genuine enabled button too.
        assert!(CODEX.approve.matches(&AxNode {
            role: "AXButton".into(),
            title: "Reject".into(),
            ..Default::default()
        }));
        for chain in [
            chain(&[
                "",
                "AXTabPanel",
                "AXLandmarkComplementary",
                "AXLandmarkMain",
            ]),
            chain(&["", "AXLandmarkComplementary", "AXLandmarkMain"]),
            chain(&["", "AXLandmarkNavigation", "AXLandmarkMain"]),
            chain(&["", "AXLandmarkComplementary"]),
            chain(&["", ""]),
        ] {
            assert!(!CODEX.approval_scope.admits(&chain, true), "{chain:?}");
        }
        // A detached or truncated ancestry must never inherit a stale scope.
        assert!(!CODEX.approval_scope.admits(&card, false));
        assert!(CLAUDE.approval_scope.admits(&[], true));
        assert!(CATDESK.approval_scope.admits(&[], true));
        assert!(!CLAUDE.approval_scope.admits(&[], false));
    }

    #[test]
    fn codex_approval_card_keeps_exact_conversation_and_persistent_labels() {
        let node = |role: &str, title: &str| AxNode {
            role: role.into(),
            title: title.into(),
            ..Default::default()
        };
        for label in [
            "Allow once",
            "Always allow",
            "Allow this conversation",
            "Deny",
        ] {
            assert!(CODEX.approve.matches(&node("AXButton", label)));
            assert!(!CODEX.approve.matches(&node("AXStaticText", label)));
            assert!(
                !CODEX
                    .approve
                    .matches(&node("AXButton", &format!("{label} all apps")))
            );
        }
        assert!(
            !CLAUDE
                .approve
                .matches(&node("AXButton", "Allow this conversation"))
        );
        assert!(
            !CODEX
                .approve
                .matches(&node("AXButton", "Always allow sending to all chats"))
        );
    }

    /// CatDesk's controls are the app's own zh-CN and en strings; its
    /// sending state and other Stop-like buttons are not them.
    #[test]
    fn catdesk_labels_are_the_apps_own_strings() {
        let node = |role: &str, description: &str| AxNode {
            role: role.into(),
            description: description.into(),
            ..Default::default()
        };
        assert!(CATDESK.composer.matches(&node("AXTextArea", "Chat input")));
        assert!(!CATDESK.composer.matches(&node("AXTextArea", "Editor")));
        assert!(
            CATDESK
                .send
                .matches(&node("AXButton", "请输入内容后再发送"))
        );
        assert!(!CATDESK.send.matches(&node("AXButton", "发送中...")));
        assert!(!CATDESK.send.matches(&node("AXButton", "停止")));
        assert!(CATDESK.stop.matches(&node("AXButton", "停止")));
        assert!(!CATDESK.stop.matches(&node("AXButton", "停止录音")));
    }

    /// The compiled profiles agree with the app registry: every registered
    /// app is profiled once, its Chat mode is the registry's, and what it
    /// declares matches the tables it carries.
    #[test]
    fn profiles_cover_the_registry() {
        let mut mine: Vec<&str> = APPS.iter().map(|a| a.provider()).collect();
        let mut registry: Vec<_> = muster_core::apps::APPS.iter().map(|a| a.provider).collect();
        mine.sort_unstable();
        registry.sort_unstable();
        assert_eq!(mine, registry);
        for a in APPS {
            assert!(std::ptr::eq(app(a.provider()).unwrap(), a));
            assert_eq!(
                a.chat.map(|c| c.provider),
                a.app.chat.as_ref().map(|c| c.provider)
            );
            assert_eq!(a.capabilities.chat, a.chat.is_some());
            assert_eq!(
                a.capabilities.questions,
                a.controls().questions.is_some()
                    || a.plugin.is_some_and(|p| p.questions)
                    || (a.runtime.is_some() && a.capabilities.questions)
            );
            assert_eq!(
                a.capabilities.queue,
                a.controls().queue.is_some() || (a.runtime.is_some() && a.capabilities.queue)
            );
            // At most one way to drive an app.
            assert!(
                [
                    a.controls.is_some(),
                    a.plugin.is_some(),
                    a.runtime.is_some()
                ]
                .iter()
                .filter(|way| **way)
                .count()
                    <= 1
            );
            assert!(!a.executable.is_empty() && !a.lock.is_empty());
            // What finds and drives windows comes together, or not at all.
            assert_eq!(a.driven(), a.gui.is_some());
            assert_eq!(a.driven(), a.session_key.is_some());
        }
        assert_eq!(chat_app("chatgpt").map(App::provider), Some("codex"));
        assert_eq!(chat_app("claude").map(App::provider), Some("claude"));
        assert!(chat_app("catdesk").is_none() && app("chatgpt").is_none());
        assert_eq!(capabilities("nobody"), None);
    }

    /// The owner's consent for such an app is an entry in the list of
    /// apps Muster may drive (ADR 0340, section 14). The entry must not
    /// let anything look for the app's windows: what does is chosen by
    /// these fields.
    #[test]
    fn an_app_with_an_owners_switch_is_never_found_by_its_windows() {
        let switched: Vec<_> = APPS
            .iter()
            .filter(|a| a.runtime.is_some_and(|runtime| runtime.switch.is_some()))
            .collect();
        assert_eq!(
            switched.iter().map(|a| a.provider()).collect::<Vec<_>>(),
            ["orca-ide"]
        );
        for a in switched {
            assert!(!a.driven() && a.local_interface(), "{}", a.provider());
            assert!(
                a.gui.is_none() && a.session_key.is_none(),
                "{}",
                a.provider()
            );
        }
    }

    /// The strategies each app was accepted with on devices.
    #[test]
    fn strategies_are_the_accepted_ones() {
        assert_eq!(CLAUDE_APP.session_key, Some(SessionKey::Url));
        assert_eq!(CODEX_APP.session_key, Some(SessionKey::Title));
        assert_eq!(CATDESK_APP.session_key, Some(SessionKey::Runtime));
        assert_eq!(CATDESK_APP.gui, Some(Gui::CommandSocket));
        assert_eq!(CATDESK_APP.source, Source::Sqlite);
        assert_eq!(CATDESK_APP.controls().draft, Draft::Selection);
        assert!(CLAUDE_APP.source == Source::Jsonl && CODEX_APP.source == Source::Jsonl);
        assert!(!CATDESK_APP.capabilities.queue && !CATDESK_APP.capabilities.questions);
        assert!(CODEX_APP.capabilities.queue && CLAUDE_APP.capabilities.questions);
        assert!(!CATDESK_APP.capabilities.model_options && CLAUDE_APP.capabilities.model_options);
    }

    /// DeepSeek Harness is driven through Muster's plugin inside it, never
    /// through Accessibility: its profile records no controls, so every
    /// selector it answers with matches nothing, and what it offers is what
    /// the plugin serves.
    #[test]
    fn deepseek_is_driven_through_its_plugin() {
        let app = &DEEPSEEK_APP;
        assert!(!app.driven() && app.gui.is_none() && app.session_key.is_none());
        assert!(CLAUDE_APP.driven() && CODEX_APP.driven() && CATDESK_APP.driven());
        assert!(APPS.iter().all(|a| !a.local_interface() || !a.driven()));
        assert_eq!(
            app.plugin,
            Some(&Plugin {
                socket: "muster/bridge.sock",
                protocol: 1,
                questions: true,
            })
        );
        let c = app.capabilities;
        assert!(c.send && c.respond && c.interrupt && c.questions && c.files);
        assert!(!c.queue && !c.chat && !c.model_options);
        assert_eq!(app.source, Source::JsonlZstd);
        assert!(app.records.is_some() && app.cloud.is_none());
        for role in ["AXTextArea", "AXButton"] {
            let node = AxNode {
                role: role.into(),
                title: "Send".into(),
                description: "Send".into(),
                ..Default::default()
            };
            let controls = app.controls();
            assert!(!controls.composer.matches(&node) && !controls.send.matches(&node));
            assert!(!controls.stop.matches(&node) && !controls.approve.matches(&node));
        }
        assert!(app.is_empty("  ") && !app.is_empty("draft"));
    }

    /// A record grammar comes with every JSONL source and with no store;
    /// its matcher reads dotted paths and the three conditions.
    #[test]
    fn record_grammars_follow_the_source() {
        assert!(CLAUDE_APP.records.is_some() && CODEX_APP.records.is_some());
        assert!(CATDESK_APP.records.is_none());
        let codex = CODEX_APP.records.unwrap();
        let claude = CLAUDE_APP.records.unwrap();
        let ended = serde_json::json!({"type":"event_msg","payload":{"type":"turn_aborted"}});
        assert!(codex.turn.ended.matches(&ended));
        assert!(!claude.turn.ended.matches(&ended));
        let reply = serde_json::json!({"type":"assistant","message":{"stop_reason":"end_turn"}});
        assert!(claude.turn.ended.matches(&reply));
        let side = serde_json::json!({"type":"user","isSidechain":true});
        assert!(claude.skip.iter().any(|m| m.matches(&side)));
        assert!(!claude.skip.iter().any(|m| m.matches(&reply)));
        assert!(codex.skip.is_empty());
        assert_eq!(field(&ended, "payload.type"), "turn_aborted");
        assert!(field(&ended, "payload.missing.deeper").is_null());
        assert_eq!(codex.home.env, "CODEX_HOME");
        assert_eq!(claude.home.dir, ".claude");
        // A negated field holds for any other string and for an absent one.
        let cond = Match(&[Field {
            path: "data.source.kind",
            cond: Cond::Not(&["user"]),
        }]);
        assert!(!cond.matches(&serde_json::json!({"data":{"source":{"kind":"user"}}})));
        assert!(cond.matches(&serde_json::json!({"data":{"source":{"kind":"runtime-context"}}})));
        assert!(cond.matches(&serde_json::json!({"data":{}})));
    }

    /// Cloud sessions follow the CLI logins: Claude Code's OAuth token (file
    /// or Keychain) with its recorded expiry, Codex's ChatGPT token with its
    /// account id; only Claude's sessions take a prompt.
    #[test]
    fn cloud_sessions_follow_the_cli_logins() {
        let claude = CLAUDE_APP.cloud.expect("claude cloud");
        assert_eq!(claude.api, CloudApi::ClaudeCode);
        assert_eq!(claude.base_url, "https://api.anthropic.com");
        assert_eq!(claude.credentials.file, ".credentials.json");
        assert!(claude.credentials.expires_at.is_some() && claude.credentials.keychain.is_some());
        assert!(claude.credentials.account.is_none());
        assert!(claude.capabilities.send);
        let codex = CODEX_APP.cloud.expect("codex cloud");
        assert_eq!(codex.api, CloudApi::CodexTasks);
        assert_eq!(codex.base_url, "https://chatgpt.com/backend-api");
        assert_eq!(codex.credentials.file, "auth.json");
        assert!(codex.credentials.account.is_some() && codex.credentials.keychain.is_none());
        assert!(!codex.capabilities.send);
        assert!(CATDESK_APP.cloud.is_none());
        assert_eq!(cloud("claude").map(|c| c.label), Some("Claude Cloud"));
        assert!(cloud("catdesk").is_none() && cloud("chatgpt").is_none());
        for app in APPS.iter().filter_map(|a| a.cloud) {
            assert!(app.poll_secs >= 5 && app.base_url.starts_with("https://"));
        }
    }

    /// Desktop locks are keyed by these names across daemon releases.
    #[test]
    fn lock_names_are_stable() {
        assert_eq!(CLAUDE_APP.lock, "Claude");
        assert_eq!(CODEX_APP.lock, "ChatGPT");
        assert_eq!(CATDESK_APP.lock, "CatDesk");
        assert_eq!(DEEPSEEK_APP.lock, "DeepSeek Harness");
    }
}
