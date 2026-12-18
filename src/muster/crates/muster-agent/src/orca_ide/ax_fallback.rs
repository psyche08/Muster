//! The Accessibility fallback of a prompt to an Orca terminal (ADR 0011).
//!
//! A message for a Codex or Claude Code session that an Orca terminal runs
//! goes through Orca's runtime (ADR 0011). When that runtime cannot be
//! reached before anything was dispatched, the message may be typed into
//! the same terminal through Accessibility, once. Everything here decides;
//! the platform reads Orca's window and performs the few actions asked for
//! ([`Window`]).
//!
//! What identifies the terminal, since Orca does not expose its pane ids to
//! Accessibility (Orca 1.4.310, read from its renderer, not recorded):
//!
//! - the [`Mark`] Muster took at the last successful read of Orca's
//!   runtime: the worktree, the pane, the agent's state, the Orca process;
//! - the sidebar row of the worktree, whose DOM id embeds the worktree's id
//!   ([`ROW_PREFIX`]), and whether it is the one selected;
//! - the terminal tabs of the window (class names, [`TAB_CLASSES`]) and,
//!   where Orca states it, which one is selected;
//! - the terminals mounted in the window: each `xterm` root, its input and
//!   whether it has the focus (`focus` class).
//!
//! Every part must be unique and agree with the mark, or nothing is typed.
//! Orca 1.4.310 states no selected tab, so a worktree with more than one
//! tab, and a tab with more than one pane, are refused. Its terminal text
//! is not readable (the DOM renderer's rows are `aria-hidden`; the default
//! WebGL renderer draws on a canvas; screen-reader mode is off), so the
//! typed draft cannot be checked before Return: delivery is confirmed
//! afterwards from the provider's own transcript ([`receipt`]), and a
//! message the transcript does not show is reported unconfirmed, never
//! typed again.
use std::collections::HashSet;
use std::time::{Duration, Instant};

use crate::controller::ProcessIdentity;
use crate::desktop_chat::AxTree;
use crate::model::SessionState;
use crate::orca_ide::identity::Agent;
use crate::{Error, display};

/// How old a mark may be. Orca is read every few seconds while it serves
/// its runtime; an older mark predates the failure by too much to be the
/// terminal the session still runs in.
pub const MARK_TTL: Duration = Duration::from_secs(5 * 60);
/// How long after a send found Orca's runtime unreachable the fallback may
/// run for it.
pub const UNREACHABLE_TTL: Duration = Duration::from_secs(60);
/// How long the provider's transcript is watched for the message.
pub const RECEIPT_WAIT: Duration = Duration::from_secs(12);
/// The sidebar row of a worktree: `worktree-list-option-` and the row key,
/// percent-encoded.
pub const ROW_PREFIX: &str = "worktree-list-option-";
/// The class names every terminal tab of Orca's tab strip carries.
pub const TAB_CLASSES: [&str; 3] = ["h-pill", "cursor-pointer", "select-none"];
/// The class of a terminal's root, and of its input.
const XTERM: &str = "xterm";
const XTERM_INPUT: &str = "xterm-helper-textarea";
/// Longest message typed: an insertion of this size is one input event.
const MAX_TEXT: usize = 8_000;
/// Presses one fallback may make: the worktree, then the tab.
const MAX_PRESSES: usize = 2;

/// What the last successful read of Orca's runtime said about one session's
/// terminal.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub(crate) agent: Agent,
    /// Orca's worktree id of the pane.
    pub(crate) worktree: String,
    /// Orca's pane key, `<tab>:<leaf>`.
    pub(crate) pane: String,
    /// The title Orca gave the agent.
    pub(crate) title: String,
    /// Other agent panes in the same tab.
    pub(crate) siblings: usize,
    pub(crate) state: SessionState,
    pub(crate) process: ProcessIdentity,
    pub(crate) read_at: Instant,
    /// The same moment as Unix seconds, to compare with transcript times.
    pub(crate) read_unix: u64,
}

impl Mark {
    /// The Orca process this mark was read from, `(pid, start)`.
    pub fn process(&self) -> (u32, u64) {
        (self.process.pid, self.process.start)
    }

    /// When Orca was read, in Unix seconds.
    pub fn read_unix(&self) -> u64 {
        self.read_unix
    }
}

fn refuse(why: &str) -> Error {
    Error::Unavailable(display!(agent_errors::NOT_SENT_BECAUSE, why = why))
}

/// The message was typed but Return was not pressed: a known outcome, never
/// reported as a pressed Return (ADR 0006). `why` goes in as its English, so
/// the whole text can still nest in the caller's error text.
fn not_submitted(why: &dyn std::fmt::Display) -> Error {
    Error::Conflict(display!(agent_errors::ORCA_AX_NOT_SUBMITTED, why = why))
}

/// Whether `mark` still describes the terminal a fallback may type into,
/// at `now`.
pub fn eligible(mark: Option<&Mark>, now: Instant) -> Result<Mark, Error> {
    let mark = mark.ok_or_else(|| {
        refuse("Muster has not read this session's Orca terminal recently, so it cannot find it")
    })?;
    if now.saturating_duration_since(mark.read_at) > MARK_TTL {
        return Err(refuse(
            "Muster last read this session's Orca terminal too long ago to find it",
        ));
    }
    if mark.siblings > 0 {
        return Err(refuse(
            "The session's Orca tab holds more than one agent; send from Orca",
        ));
    }
    if mark.state != SessionState::Idle {
        return Err(refuse(
            "The agent in the Orca terminal was not waiting for a message",
        ));
    }
    Ok(mark.clone())
}

/// Whether the transcript has changed since the mark: its newest message,
/// in Unix seconds, is later than Orca's report that the agent was idle.
pub fn quiet_since(mark: &Mark, newest_message: Option<u64>) -> Result<(), Error> {
    match newest_message {
        Some(time) if time > mark.read_unix + 1 => Err(refuse(
            "The session changed after Orca last reported it idle",
        )),
        _ => Ok(()),
    }
}

/// Whether `text` can be typed as one terminal line: no line break, tab or
/// other control character, which a terminal agent would act on.
pub fn typable(text: &str) -> Result<(), Error> {
    if text.trim().is_empty() {
        return Err(Error::Invalid(display!(agent_errors::EMPTY_MESSAGE)));
    }
    if text.chars().any(char::is_control) {
        return Err(refuse(
            "Through Accessibility Muster types a single line into an Orca terminal; this message has a line break",
        ));
    }
    if text.chars().count() > MAX_TEXT {
        return Err(refuse(
            "The message is too long to type into an Orca terminal through Accessibility",
        ));
    }
    Ok(())
}

/// A worktree's row in Orca's sidebar.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub node: usize,
    /// The row key, decoded.
    pub key: String,
    pub selected: bool,
}

/// A tab of Orca's tab strip.
#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    pub node: usize,
    pub label: String,
    pub selected: bool,
}

/// A terminal mounted in Orca's window.
#[derive(Clone, Debug, PartialEq)]
pub struct Pane {
    pub node: usize,
    pub input: Option<usize>,
    pub focused: bool,
}

/// What one capture of Orca's windows shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    pub windows: usize,
    pub complete: bool,
    pub rows: Vec<Row>,
    pub tabs: Vec<Tab>,
    pub panes: Vec<Pane>,
}

fn classes(tree: &AxTree, node: usize) -> impl Iterator<Item = &str> {
    tree.nodes[node].classes.split_whitespace()
}

fn has_class(tree: &AxTree, node: usize, class: &str) -> bool {
    classes(tree, node).any(|c| c == class)
}

/// `%XX` sequences decoded; `None` for a malformed one or text that is not
/// UTF-8.
fn percent_decoded(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = text.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Reads one capture of Orca's application element.
pub fn scene(tree: &AxTree) -> Scene {
    let mut scene = Scene {
        complete: tree.complete,
        ..Default::default()
    };
    for (i, node) in tree.nodes.iter().enumerate() {
        if node.role == "AXWindow" {
            scene.windows += 1;
        }
        if let Some(key) = node.identifier.strip_prefix(ROW_PREFIX) {
            scene.rows.push(Row {
                node: i,
                key: percent_decoded(key).unwrap_or_default(),
                selected: node.selected,
            });
        }
        if TAB_CLASSES.iter().all(|c| has_class(tree, i, c)) {
            scene.tabs.push(Tab {
                node: i,
                label: tree.text_of(i),
                selected: node.selected,
            });
        }
        if has_class(tree, i, XTERM) {
            let input = tree
                .preorder(i)
                .into_iter()
                .find(|&j| j != i && has_class(tree, j, XTERM_INPUT));
            scene.panes.push(Pane {
                node: i,
                input,
                focused: has_class(tree, i, "focus"),
            });
        }
    }
    scene
}

/// Whether a sidebar row key names `worktree`: the key itself, or the key
/// with a host or occurrence part before or after it.
fn row_is(key: &str, worktree: &str) -> bool {
    !worktree.is_empty()
        && (key == worktree
            || key
                .strip_suffix(worktree)
                .is_some_and(|rest| rest.ends_with(':'))
            || key
                .strip_prefix(worktree)
                .is_some_and(|rest| rest.starts_with(':')))
}

/// Whether a tab's label is the agent's title: the title alone, or with
/// the activity Orca appends after a comma.
fn tab_is(label: &str, title: &str) -> bool {
    let label = label.trim();
    !title.trim().is_empty()
        && (label == title.trim()
            || label
                .strip_prefix(title.trim())
                .is_some_and(|rest| rest.starts_with(',')))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pressed {
    Worktree,
    Tab,
}

/// The next step of a fallback on what a capture shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Press `node` and capture again.
    Press { node: usize, what: Pressed },
    /// The terminal is identified: `pane` is its root, `input` its input.
    Type { pane: usize, input: usize },
}

/// Where the terminal of `mark` is in `scene`, after the presses already
/// made. Refuses whatever is not unique or does not agree with the mark.
pub fn plan(mark: &Mark, scene: &Scene, pressed: &[Pressed]) -> Result<Step, Error> {
    if !scene.complete {
        return Err(refuse("Orca's window could not be read whole"));
    }
    if scene.windows == 0 {
        return Err(refuse("Orca's window is closed"));
    }
    let rows: Vec<&Row> = scene
        .rows
        .iter()
        .filter(|row| row_is(&row.key, &mark.worktree))
        .collect();
    let row = match rows.as_slice() {
        [row] => *row,
        [] => {
            return Err(refuse(
                "Orca's sidebar does not show the session's worktree",
            ));
        }
        _ => {
            return Err(refuse(
                "Orca's sidebar shows the session's worktree more than once",
            ));
        }
    };
    let selected = scene.rows.iter().filter(|row| row.selected).count();
    if !row.selected || selected > 1 {
        if selected > 1 {
            return Err(refuse("More than one worktree is selected in Orca"));
        }
        if pressed.contains(&Pressed::Worktree) {
            return Err(refuse(
                "Orca did not open the session's worktree when asked",
            ));
        }
        return Ok(Step::Press {
            node: row.node,
            what: Pressed::Worktree,
        });
    }
    match scene.tabs.as_slice() {
        [] => {
            return Err(refuse(
                "Orca shows no terminal tab for the session's worktree",
            ));
        }
        [_] => {}
        tabs => {
            let named: Vec<&Tab> = tabs
                .iter()
                .filter(|tab| tab_is(&tab.label, &mark.title))
                .collect();
            let [tab] = named.as_slice() else {
                return Err(refuse(
                    "Orca's tabs do not tell the session's terminal apart; send from Orca",
                ));
            };
            let selected = tabs.iter().filter(|tab| tab.selected).count();
            if selected == 0 {
                return Err(refuse(
                    "Orca does not say which of its tabs is open; send from Orca",
                ));
            }
            if !tab.selected || selected > 1 {
                if pressed.contains(&Pressed::Tab) || selected > 1 {
                    return Err(refuse(
                        "Orca did not open the session's terminal tab when asked",
                    ));
                }
                return Ok(Step::Press {
                    node: tab.node,
                    what: Pressed::Tab,
                });
            }
        }
    }
    match scene.panes.as_slice() {
        [
            Pane {
                node,
                input: Some(input),
                ..
            },
        ] => Ok(Step::Type {
            pane: *node,
            input: *input,
        }),
        [_] => Err(refuse("Orca's terminal has no input Muster can type into")),
        [] => Err(refuse("Orca shows no terminal for the session")),
        _ => Err(refuse("Orca shows more than one terminal; send from Orca")),
    }
}

/// What the platform does in Orca's window. Every call is bounded.
pub trait Window {
    /// One capture of Orca's application element with class names.
    fn capture(&mut self) -> Result<AxTree, Error>;
    /// Presses `node` of the last capture.
    fn press(&mut self, node: usize) -> Result<(), Error>;
    /// Gives `node` of the last capture the keyboard focus.
    fn focus(&mut self, node: usize) -> Result<(), Error>;
    /// Inserts `text` at the focused input `node` of the last capture, as
    /// typing does. Nothing else is written; the clipboard is not used.
    fn insert(&mut self, node: usize, text: &str) -> Result<(), Error>;
    /// Presses Return in the app, whose focus is `node` of the last capture.
    /// `Error::Conflict` says Return was not posted, so the text waits in
    /// the terminal; any other error says it may have been (ADR 0006).
    fn submit(&mut self, node: usize) -> Result<(), Error>;
    /// Whether a modifier key is held now. The key Return would take would
    /// be refused (ADR 0006), so nothing is typed while one is.
    fn modifier_held(&self) -> bool;
    /// Waits for the window to follow a press or a focus change.
    fn settle(&mut self);
}

/// Finds the terminal of `mark`, types `text` into it and presses Return.
/// An error before the insertion means nothing was typed.
pub fn deliver(window: &mut dyn Window, mark: &Mark, text: &str) -> Result<(), Error> {
    typable(text)?;
    let mut pressed = Vec::new();
    let input = loop {
        let scene = scene(&window.capture()?);
        match plan(mark, &scene, &pressed)? {
            Step::Press { node, what } => {
                if pressed.len() >= MAX_PRESSES {
                    return Err(refuse("Orca's window kept changing"));
                }
                crate::control_guard::check()?;
                window.press(node)?;
                pressed.push(what);
                window.settle();
            }
            Step::Type { input, .. } => break input,
        }
    };
    crate::control_guard::check()?;
    window.focus(input)?;
    window.settle();
    // The same terminal, read again, now has the focus.
    let scene = scene(&window.capture()?);
    let Step::Type { pane, input } = plan(mark, &scene, &pressed)? else {
        return Err(refuse(
            "Orca's window changed while Muster looked for the terminal",
        ));
    };
    if !scene.panes.iter().any(|p| p.node == pane && p.focused) {
        return Err(refuse("Orca's terminal did not take the keyboard focus"));
    }
    crate::control_guard::check()?;
    if window.modifier_held() {
        return Err(refuse("a modifier key is held"));
    }
    // From here something may reach the terminal.
    crate::control_guard::delivery_attempt();
    window
        .insert(input, text)
        .map_err(|_| Error::UnknownOutcome(display!(agent_errors::ORCA_AX_TYPING_FAILED)))?;
    // Return is not pressed after this refusal, so the text waits.
    crate::control_guard::check().map_err(|error| match error {
        Error::Unavailable(why) => not_submitted(&why),
        other => not_submitted(&other),
    })?;
    window.submit(input).map_err(|error| match error {
        Error::Conflict(why) => not_submitted(&why),
        _ => Error::UnknownOutcome(display!(agent_errors::ORCA_AX_RETURN_UNKNOWN)),
    })
}

/// What the provider's transcript shows after the message was submitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Receipt {
    /// A new user message with exactly the text.
    Seen,
    /// New user messages, none of them the text.
    Different,
    /// No new user message.
    Unseen,
}

/// Compares the transcript's messages, `(id, role, text)`, with the ids it
/// had before the message was typed.
pub fn receipt(
    before: &HashSet<String>,
    after: &[(String, String, String)],
    text: &str,
) -> Receipt {
    let mut new = after
        .iter()
        .filter(|(id, role, _)| role == "user" && !before.contains(id))
        .peekable();
    if new.peek().is_none() {
        return Receipt::Unseen;
    }
    if new.any(|(_, _, said)| said.trim() == text.trim()) {
        Receipt::Seen
    } else {
        Receipt::Different
    }
}

/// The outcome of a fallback whose Return was pressed.
pub fn settled(receipt: Receipt) -> Result<(), Error> {
    match receipt {
        Receipt::Seen => Ok(()),
        Receipt::Different => Err(Error::UnknownOutcome(display!(
            agent_errors::ORCA_AX_DIFFERENT
        ))),
        Receipt::Unseen => Err(Error::UnknownOutcome(display!(
            agent_errors::ORCA_AX_UNCONFIRMED
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_chat::AxNode;

    const WORKTREE: &str = "repo-1::/work/example";
    const OTHER: &str = "repo-1::/work/other";

    fn mark() -> Mark {
        Mark {
            agent: Agent::Codex,
            worktree: WORKTREE.into(),
            pane: "tab-1:leaf-1".into(),
            title: "codex".into(),
            siblings: 0,
            state: SessionState::Idle,
            process: ProcessIdentity { pid: 41, start: 7 },
            read_at: Instant::now(),
            read_unix: 1_000,
        }
    }

    fn encode(key: &str) -> String {
        key.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => {
                    (b as char).to_string()
                }
                _ => format!("%{b:02X}"),
            })
            .collect()
    }

    /// Builds a capture: an application, one window, and below it what
    /// Orca 1.4.310's renderer would mount.
    struct Build {
        tree: AxTree,
    }

    impl Build {
        fn new() -> Self {
            let mut tree = AxTree {
                nodes: vec![AxNode {
                    role: "AXApplication".into(),
                    ..Default::default()
                }],
                complete: true,
            };
            tree.nodes.push(AxNode {
                role: "AXWindow".into(),
                parent: Some(0),
                ..Default::default()
            });
            tree.nodes[0].children.push(1);
            Self { tree }
        }

        fn add(&mut self, parent: usize, node: AxNode) -> usize {
            let i = self.tree.nodes.len();
            self.tree.nodes.push(AxNode {
                parent: Some(parent),
                ..node
            });
            self.tree.nodes[parent].children.push(i);
            i
        }

        fn row(&mut self, key: &str, selected: bool) -> &mut Self {
            self.add(
                1,
                AxNode {
                    role: "AXGroup".into(),
                    identifier: format!("{ROW_PREFIX}{}", encode(key)),
                    selected,
                    ..Default::default()
                },
            );
            self
        }

        fn tab(&mut self, label: &str, selected: bool) -> &mut Self {
            let tab = self.add(
                1,
                AxNode {
                    role: "AXButton".into(),
                    classes: "w-full group relative flex items-center h-pill px-2 text-xs cursor-pointer select-none".into(),
                    selected,
                    ..Default::default()
                },
            );
            self.add(
                tab,
                AxNode {
                    role: "AXStaticText".into(),
                    value: label.into(),
                    ..Default::default()
                },
            );
            self
        }

        fn pane(&mut self, focused: bool) -> &mut Self {
            let root = self.add(
                1,
                AxNode {
                    role: "AXGroup".into(),
                    classes: if focused { "xterm focus" } else { "xterm" }.into(),
                    ..Default::default()
                },
            );
            self.add(
                root,
                AxNode {
                    role: "AXTextArea".into(),
                    description: "Terminal input".into(),
                    classes: "xterm-helper-textarea".into(),
                    ..Default::default()
                },
            );
            self
        }

        fn done(&self) -> AxTree {
            self.tree.clone()
        }
    }

    fn reason(error: Error) -> String {
        error.to_string()
    }

    #[test]
    fn a_unique_selected_worktree_with_one_tab_and_one_terminal_is_typed_into() {
        let tree = Build::new()
            .row(&format!("local:{WORKTREE}"), true)
            .row(OTHER, false)
            .tab("codex, working", false)
            .pane(false)
            .done();
        let step = plan(&mark(), &scene(&tree), &[]).unwrap();
        let Step::Type { pane, input } = step else {
            panic!("{step:?}")
        };
        assert!(tree.nodes[pane].classes.contains("xterm"));
        assert_eq!(tree.nodes[input].description, "Terminal input");
    }

    #[test]
    fn an_unselected_worktree_is_pressed_then_matched_again() {
        let before = Build::new()
            .row(WORKTREE, false)
            .row(OTHER, true)
            .tab("zsh", false)
            .pane(false)
            .done();
        let step = plan(&mark(), &scene(&before), &[]).unwrap();
        let Step::Press { node, what } = step else {
            panic!("{step:?}")
        };
        assert_eq!(what, Pressed::Worktree);
        assert!(before.nodes[node].identifier.ends_with("example"));
        // The press took: the row is selected and its one terminal shows.
        let after = Build::new()
            .row(WORKTREE, true)
            .row(OTHER, false)
            .tab("codex", false)
            .pane(false)
            .done();
        assert!(matches!(
            plan(&mark(), &scene(&after), &[Pressed::Worktree]),
            Ok(Step::Type { .. })
        ));
        // A press that did not take is not repeated.
        let error = plan(&mark(), &scene(&before), &[Pressed::Worktree]).unwrap_err();
        assert!(reason(error).contains("did not open"));
    }

    #[test]
    fn a_tab_is_pressed_only_where_orca_says_which_tab_is_open() {
        // Orca 1.4.310 states no selected tab: two tabs are refused.
        let unstated = Build::new()
            .row(WORKTREE, true)
            .tab("codex", false)
            .tab("zsh", false)
            .pane(false)
            .done();
        let error = plan(&mark(), &scene(&unstated), &[]).unwrap_err();
        assert!(reason(error).contains("which of its tabs"));
        // Where it states one, the agent's tab is pressed, then matched.
        let other_open = Build::new()
            .row(WORKTREE, true)
            .tab("codex, idle", false)
            .tab("zsh", true)
            .pane(false)
            .done();
        let step = plan(&mark(), &scene(&other_open), &[]).unwrap();
        assert!(matches!(
            step,
            Step::Press {
                what: Pressed::Tab,
                ..
            }
        ));
        let open = Build::new()
            .row(WORKTREE, true)
            .tab("codex, idle", true)
            .tab("zsh", false)
            .pane(false)
            .done();
        assert!(matches!(
            plan(&mark(), &scene(&open), &[Pressed::Worktree, Pressed::Tab]),
            Ok(Step::Type { .. })
        ));
        assert!(
            plan(&mark(), &scene(&other_open), &[Pressed::Tab]).is_err(),
            "a press that did not take is not repeated"
        );
        // Two tabs with the agent's title are not told apart.
        let twins = Build::new()
            .row(WORKTREE, true)
            .tab("codex", true)
            .tab("codex", false)
            .pane(false)
            .done();
        assert!(plan(&mark(), &scene(&twins), &[]).is_err());
    }

    #[test]
    fn anything_ambiguous_or_missing_is_refused() {
        let cases: Vec<(AxTree, &str)> = vec![
            (
                Build::new()
                    .row(WORKTREE, true)
                    .tab("codex", false)
                    .pane(false)
                    .pane(false)
                    .done(),
                "more than one terminal",
            ),
            (
                Build::new().row(WORKTREE, true).tab("codex", false).done(),
                "no terminal",
            ),
            (
                Build::new()
                    .row(OTHER, true)
                    .tab("codex", false)
                    .pane(false)
                    .done(),
                "does not show",
            ),
            (
                Build::new()
                    .row(WORKTREE, true)
                    .row(&format!("ssh:{WORKTREE}"), false)
                    .tab("codex", false)
                    .pane(false)
                    .done(),
                "more than once",
            ),
            (
                Build::new()
                    .row(WORKTREE, true)
                    .row(OTHER, true)
                    .tab("codex", false)
                    .pane(false)
                    .done(),
                "More than one worktree",
            ),
            (
                Build::new().row(WORKTREE, true).pane(false).done(),
                "no terminal tab",
            ),
        ];
        for (tree, expected) in cases {
            let error = plan(&mark(), &scene(&tree), &[]).unwrap_err();
            assert!(reason(error).contains(expected), "{expected}");
        }
        // A closed window, or one that could not be read whole.
        let mut closed = Build::new().done();
        closed.nodes.truncate(1);
        closed.nodes[0].children.clear();
        assert!(reason(plan(&mark(), &scene(&closed), &[]).unwrap_err()).contains("closed"));
        let mut partial = Build::new()
            .row(WORKTREE, true)
            .tab("codex", false)
            .pane(false)
            .done();
        partial.complete = false;
        assert!(plan(&mark(), &scene(&partial), &[]).is_err());
        // A worktree id that only shares a prefix is another worktree.
        let prefix = Build::new()
            .row("repo-1::/work/example-2", true)
            .tab("codex", false)
            .pane(false)
            .done();
        assert!(plan(&mark(), &scene(&prefix), &[]).is_err());
    }

    #[test]
    fn a_mark_must_be_recent_alone_in_its_tab_and_idle() {
        let now = Instant::now();
        assert!(eligible(None, now).is_err());
        assert!(eligible(Some(&mark()), now).is_ok());
        let old = Mark {
            read_at: now - MARK_TTL - Duration::from_secs(1),
            ..mark()
        };
        assert!(eligible(Some(&old), now).is_err());
        let shared = Mark {
            siblings: 1,
            ..mark()
        };
        assert!(eligible(Some(&shared), now).is_err());
        for state in [
            SessionState::Running,
            SessionState::WaitingApproval,
            SessionState::Unknown,
        ] {
            let busy = Mark { state, ..mark() };
            assert!(eligible(Some(&busy), now).is_err(), "{state:?}");
        }
        assert!(quiet_since(&mark(), None).is_ok());
        assert!(quiet_since(&mark(), Some(1_000)).is_ok());
        assert!(quiet_since(&mark(), Some(1_005)).is_err());
    }

    #[test]
    fn only_one_line_of_plain_text_is_typed() {
        assert!(typable("Summarize the change").is_ok());
        for text in ["", "  ", "two\nlines", "a\rb", "tab\there", "esc\u{1b}[A"] {
            assert!(typable(text).is_err(), "{text:?}");
        }
        assert!(typable(&"x".repeat(MAX_TEXT + 1)).is_err());
    }

    /// A window played back from captures, recording what was done.
    struct Played {
        captures: Vec<AxTree>,
        next: usize,
        log: Vec<String>,
        fail_insert: bool,
        modifier: bool,
        /// What Return fails with, when it does.
        return_error: Option<fn() -> Error>,
    }

    impl Window for Played {
        fn capture(&mut self) -> Result<AxTree, Error> {
            let tree = self.captures[self.next.min(self.captures.len() - 1)].clone();
            self.next += 1;
            Ok(tree)
        }
        fn press(&mut self, node: usize) -> Result<(), Error> {
            self.log.push(format!("press {node}"));
            Ok(())
        }
        fn focus(&mut self, node: usize) -> Result<(), Error> {
            self.log.push(format!("focus {node}"));
            Ok(())
        }
        fn insert(&mut self, _node: usize, text: &str) -> Result<(), Error> {
            if self.fail_insert {
                return Err(refuse("AX refused the write"));
            }
            self.log.push(format!("insert {text}"));
            Ok(())
        }
        fn submit(&mut self, _node: usize) -> Result<(), Error> {
            if let Some(error) = self.return_error {
                return Err(error());
            }
            self.log.push("return".into());
            Ok(())
        }
        fn settle(&mut self) {}
        fn modifier_held(&self) -> bool {
            self.modifier
        }
    }

    #[test]
    fn delivery_presses_focuses_checks_the_focus_then_types_and_submits() {
        let unselected = Build::new()
            .row(WORKTREE, false)
            .row(OTHER, true)
            .tab("zsh", false)
            .pane(false)
            .done();
        let shown = Build::new()
            .row(WORKTREE, true)
            .tab("codex", false)
            .pane(false)
            .done();
        let focused = Build::new()
            .row(WORKTREE, true)
            .tab("codex", false)
            .pane(true)
            .done();
        let mut window = Played {
            captures: vec![unselected, shown, focused],
            next: 0,
            log: Vec::new(),
            fail_insert: false,
            modifier: false,
            return_error: None,
        };
        deliver(&mut window, &mark(), "Run the tests").unwrap();
        assert_eq!(window.log.len(), 4, "{:?}", window.log);
        assert!(window.log[0].starts_with("press"));
        assert!(window.log[1].starts_with("focus"));
        assert_eq!(window.log[2..], ["insert Run the tests", "return"]);
    }

    #[test]
    fn nothing_is_typed_unless_the_terminal_takes_the_focus() {
        let shown = Build::new()
            .row(WORKTREE, true)
            .tab("codex", false)
            .pane(false)
            .done();
        let mut window = Played {
            captures: vec![shown.clone(), shown],
            next: 0,
            log: Vec::new(),
            fail_insert: false,
            modifier: false,
            return_error: None,
        };
        let error = deliver(&mut window, &mark(), "Run the tests").unwrap_err();
        assert!(reason(error).contains("focus"));
        assert!(window.log.iter().all(|step| !step.starts_with("insert")));
        assert!(!window.log.contains(&"return".to_string()));
    }

    #[test]
    fn a_held_modifier_types_nothing_and_says_nothing_was_sent() {
        let shown = Build::new()
            .row(WORKTREE, true)
            .tab("codex", false)
            .pane(false)
            .done();
        let focused = Build::new()
            .row(WORKTREE, true)
            .tab("codex", false)
            .pane(true)
            .done();
        let mut window = Played {
            captures: vec![shown, focused],
            next: 0,
            log: Vec::new(),
            fail_insert: false,
            modifier: true,
            return_error: None,
        };
        let error = deliver(&mut window, &mark(), "Run the tests").unwrap_err();
        assert!(matches!(error, Error::Unavailable(_)), "{error}");
        assert!(reason(error).contains("modifier"));
        assert!(window.log.iter().all(|step| !step.starts_with("insert")));
        assert!(!window.log.contains(&"return".to_string()));
    }

    #[test]
    fn a_return_refused_after_typing_says_the_text_waits_unsubmitted() {
        let shown = Build::new()
            .row(WORKTREE, true)
            .tab("codex", false)
            .pane(false)
            .done();
        let focused = Build::new()
            .row(WORKTREE, true)
            .tab("codex", false)
            .pane(true)
            .done();
        let mut window = Played {
            captures: vec![shown, focused],
            next: 0,
            log: Vec::new(),
            fail_insert: false,
            modifier: false,
            return_error: Some(|| {
                // Not posted, as when a modifier is pressed after the text.
                Error::Conflict("a modifier key is held; no key was sent".into())
            }),
        };
        let error = deliver(&mut window, &mark(), "Run the tests").unwrap_err();
        let Error::Conflict(text) = error else {
            panic!("not a conflict: {error}");
        };
        assert!(text.english.contains("did not press Return"), "{text}");
        assert!(text.english.contains("modifier"), "{text}");
        let named = text.named.expect("catalog text");
        assert_eq!(named.key, "agent_errors.orca_ax_not_submitted");
        // It nests whole in the handler's error text, which nests one level.
        assert!(named.nested.is_empty(), "{named:?}");
        assert!(window.log.contains(&"insert Run the tests".to_string()));
        assert!(!window.log.contains(&"return".to_string()));
    }

    #[test]
    fn a_failed_insertion_is_an_unknown_outcome_and_never_submitted() {
        let shown = Build::new()
            .row(WORKTREE, true)
            .tab("codex", false)
            .pane(false)
            .done();
        let focused = Build::new()
            .row(WORKTREE, true)
            .tab("codex", false)
            .pane(true)
            .done();
        let mut window = Played {
            captures: vec![shown, focused],
            next: 0,
            log: Vec::new(),
            fail_insert: true,
            modifier: false,
            return_error: None,
        };
        let error = deliver(&mut window, &mark(), "Run the tests").unwrap_err();
        let Error::UnknownOutcome(text) = error else {
            panic!("not an unknown outcome: {error}");
        };
        assert_eq!(
            text.named.unwrap().key,
            "agent_errors.orca_ax_typing_failed"
        );
        assert!(!window.log.contains(&"return".to_string()));
    }

    #[test]
    fn a_return_that_may_have_been_pressed_is_an_unknown_outcome_that_says_so() {
        let shown = Build::new()
            .row(WORKTREE, true)
            .tab("codex", false)
            .pane(false)
            .done();
        let focused = Build::new()
            .row(WORKTREE, true)
            .tab("codex", false)
            .pane(true)
            .done();
        let mut window = Played {
            captures: vec![shown, focused],
            next: 0,
            log: Vec::new(),
            fail_insert: false,
            modifier: false,
            return_error: Some(|| {
                Error::Unavailable("the Accessibility key call returned error -25204".into())
            }),
        };
        let error = deliver(&mut window, &mark(), "Run the tests").unwrap_err();
        let Error::UnknownOutcome(text) = error else {
            panic!("not an unknown outcome: {error}");
        };
        assert_eq!(
            text.named.unwrap().key,
            "agent_errors.orca_ax_return_unknown"
        );
    }

    #[test]
    fn the_transcript_confirms_only_the_exact_message() {
        let before: HashSet<String> = ["m1".to_string()].into();
        let row =
            |id: &str, role: &str, text: &str| (id.to_string(), role.to_string(), text.to_string());
        let old = row("m1", "user", "Run the tests");
        assert_eq!(
            receipt(&before, std::slice::from_ref(&old), "Run the tests"),
            Receipt::Unseen
        );
        assert_eq!(
            receipt(
                &before,
                &[old.clone(), row("m2", "assistant", "Run the tests")],
                "Run the tests"
            ),
            Receipt::Unseen
        );
        assert_eq!(
            receipt(
                &before,
                &[old.clone(), row("m2", "user", " Run the tests ")],
                "Run the tests"
            ),
            Receipt::Seen
        );
        assert_eq!(
            receipt(
                &before,
                &[old, row("m2", "user", "draft Run the tests")],
                "Run the tests"
            ),
            Receipt::Different
        );
        assert!(settled(Receipt::Seen).is_ok());
        assert!(matches!(
            settled(Receipt::Unseen),
            Err(Error::UnknownOutcome(_))
        ));
        assert!(matches!(
            settled(Receipt::Different),
            Err(Error::UnknownOutcome(_))
        ));
    }
}
