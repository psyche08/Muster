//! Which web area of an app shows a conversation (ADR 0343 D2 frame plan,
//! D3).
//!
//! The frame walk starts at the application and reads what lies around the
//! conversations: windows, the app's shell and the web areas with their
//! keys. A web area that names a conversation is kept and not read below;
//! its controls are a region capture of their own. The walk therefore never
//! pays for a transcript it does not need.
use crate::ax_engine::capture::{Capture, Descent};
use crate::desktop_chat::{AxNode, AxTree};
use crate::native_scan::{ScanStop, descend_web_area};

/// One web area the frame walk met.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Area {
    /// Its node in the capture.
    pub index: usize,
    /// The conversation its key resolved to, if any.
    pub session: Option<String>,
}

/// The frame plan and its record: asks the resolver about each web area
/// once, while the walk passes it, and keeps the answers for the decision.
pub struct Areas<R> {
    resolve: R,
    seen: Vec<Area>,
}

impl<R: FnMut(&AxNode) -> Option<String>> Areas<R> {
    /// `resolve` maps a web area, by its URL and title, to the conversation
    /// it shows.
    pub fn new(resolve: R) -> Self {
        Self {
            resolve,
            seen: Vec::new(),
        }
    }

    /// The plan: every node is entered except a web area that shows a
    /// conversation (see `descend_web_area`).
    pub fn descent(&mut self, tree: &AxTree, index: usize) -> Descent {
        let node = &tree.nodes[index];
        if node.role != "AXWebArea" {
            return Descent::Enter;
        }
        let session = (self.resolve)(node);
        let enter = descend_web_area(session.is_some());
        self.seen.push(Area { index, session });
        if enter { Descent::Enter } else { Descent::Keep }
    }

    /// The web areas met, in document order.
    pub fn seen(&self) -> &[Area] {
        &self.seen
    }
}

/// What a frame capture says about the views of one conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Views {
    /// The walk stopped early: a view it did not reach may exist, so
    /// neither "not open" nor "exactly one" is proven.
    Incomplete(ScanStop),
    /// No web area shows the conversation.
    NotOpen,
    /// Exactly one does: its node.
    One(usize),
    /// Several do; window facts decide (`native_scan::choose_view`).
    Several(Vec<usize>),
}

/// The views of `session` among `areas`, the record of the walk that made
/// `capture`.
pub fn views(capture: &Capture, areas: &[Area], session: &str) -> Views {
    if let Some(stop) = capture.stop {
        return Views::Incomplete(stop);
    }
    let mut found: Vec<usize> = areas
        .iter()
        .filter(|area| area.session.as_deref() == Some(session))
        .map(|area| area.index)
        .collect();
    match found.len() {
        0 => Views::NotOpen,
        1 => Views::One(found.remove(0)),
        _ => Views::Several(found),
    }
}

/// Whether the app's Accessibility tree was built when a frame capture was
/// taken (ADR 0343 D5). Chromium builds a window's tree on demand: until it
/// has, a window holds no web area, or web areas without content, and
/// every session reads as "not open".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeState {
    /// The walk stopped early; nothing is known.
    Unknown,
    /// No web area at all.
    NoWebArea,
    /// Web areas, none showing a conversation and none with anything in it.
    WebAreaEmpty,
    Ready,
}

impl TreeState {
    pub fn of(capture: &Capture, areas: &[Area]) -> Self {
        if !capture.complete() {
            Self::Unknown
        } else if areas.is_empty() {
            Self::NoWebArea
        } else if areas.iter().all(|area| {
            // A kept area was not read below; one that resolved is built.
            area.session.is_none() && capture.tree.nodes[area.index].children.is_empty()
        }) {
            Self::WebAreaEmpty
        } else {
            Self::Ready
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::NoWebArea => "no_web_area",
            Self::WebAreaEmpty => "web_area_empty",
            Self::Ready => "ready",
        }
    }

    /// Whether asking the app to build its tree and looking again can
    /// change what a look found.
    pub fn may_pass(self) -> bool {
        matches!(self, Self::NoWebArea | Self::WebAreaEmpty)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ax_engine::capture::replay;
    use crate::ax_engine::plan::NODE_LIMIT;
    use crate::desktop_chat::tests::tree;

    /// As the Claude desktop app's key: the id after `/epitaxy/`.
    fn by_url(node: &AxNode) -> Option<String> {
        let (_, id) = node.url.split_once("/epitaxy/")?;
        (!id.is_empty()).then(|| id.to_string())
    }

    /// As a title-keyed app: every titled web area is one conversation.
    fn by_title(node: &AxNode) -> Option<String> {
        (!node.title.is_empty()).then(|| node.title.clone())
    }

    fn frame(
        dump: &str,
        limit: usize,
        resolve: fn(&AxNode) -> Option<String>,
    ) -> (Capture, Vec<usize>, Vec<Area>) {
        let source = Capture::recorded(tree(dump), 1);
        let mut areas = Areas::new(resolve);
        let (capture, origin) = replay(&source, 0, limit, 2, |t, i| areas.descent(t, i));
        (capture, origin, areas.seen().to_vec())
    }

    const CLAUDE: &str = include_str!("../../tests/fixtures/ax/claude-code.dump");
    const CLAUDE_LONG: &str = include_str!("../../tests/fixtures/ax/claude-code-transcript.dump");
    const CODEX: &str = include_str!("../../tests/fixtures/ax/codex-desktop-long.dump");
    const SESSION: &str = "id0000000000000000000000000000000000000022";

    #[test]
    fn a_conversation_nested_in_the_app_shell_is_found_and_not_read() {
        let (capture, origin, areas) = frame(CLAUDE, NODE_LIMIT, by_url);
        assert!(capture.complete());
        // Two blank areas, the shell, and the conversation inside the shell.
        assert_eq!(areas.len(), 4);
        assert_eq!(
            areas.iter().filter(|a| a.session.is_some()).count(),
            1,
            "{areas:?}"
        );
        let Views::One(view) = views(&capture, &areas, SESSION) else {
            panic!("{:?}", views(&capture, &areas, SESSION));
        };
        assert_eq!(capture.tree.nodes[view].role, "AXWebArea");
        assert!(capture.facts[view].kept);
        assert!(capture.tree.nodes[view].children.is_empty());
        // The areas that name no conversation were entered.
        for area in areas.iter().filter(|a| a.session.is_none()) {
            assert!(!capture.facts[area.index].kept);
        }
        assert!(origin.len() < Capture::recorded(tree(CLAUDE), 1).tree.nodes.len());
    }

    #[test]
    fn a_long_transcript_costs_the_frame_nothing() {
        let source = tree(CLAUDE_LONG).nodes.len();
        let (capture, origin, areas) = frame(CLAUDE_LONG, NODE_LIMIT, by_url);
        assert!(capture.complete());
        assert!(matches!(
            views(
                &capture,
                &areas,
                "id0000000000000000000000000000000000000002"
            ),
            Views::One(_)
        ));
        assert!(origin.len() * 4 < source, "{} of {source}", origin.len());
    }

    #[test]
    fn a_title_keyed_app_resolves_its_only_area() {
        let (capture, _, areas) = frame(CODEX, NODE_LIMIT, by_title);
        assert_eq!(areas.len(), 1);
        assert!(matches!(views(&capture, &areas, "text-1"), Views::One(_)));
        assert_eq!(views(&capture, &areas, "another"), Views::NotOpen);
    }

    #[test]
    fn a_conversation_that_no_area_shows_is_not_open() {
        let (capture, _, areas) = frame(CLAUDE, NODE_LIMIT, by_url);
        assert_eq!(views(&capture, &areas, "id-of-another"), Views::NotOpen);
        // An app that names no conversation enters everything and finds none.
        let (capture, origin, areas) = frame(CLAUDE, usize::MAX, |_| None);
        assert_eq!(origin.len(), tree(CLAUDE).nodes.len());
        assert_eq!(views(&capture, &areas, SESSION), Views::NotOpen);
    }

    #[test]
    fn a_walk_that_stopped_early_proves_neither_presence_nor_absence() {
        // Stopped after the conversation's area was already met.
        let (complete, _, areas) = frame(CLAUDE, NODE_LIMIT, by_url);
        let Views::One(view) = views(&complete, &areas, SESSION) else {
            panic!();
        };
        let (capture, _, areas) = frame(CLAUDE, view + 1, by_url);
        assert!(areas.iter().any(|a| a.session.as_deref() == Some(SESSION)));
        assert_eq!(
            views(&capture, &areas, SESSION),
            Views::Incomplete(ScanStop::NodeLimit)
        );
        assert_eq!(
            views(&capture, &areas, "id-of-another"),
            Views::Incomplete(ScanStop::NodeLimit)
        );
    }

    #[test]
    fn a_tree_the_app_has_not_built_is_told_from_a_session_that_is_not_open() {
        let state = |dump: &str, limit: usize| {
            let (capture, _, areas) = frame(dump, limit, by_url);
            TreeState::of(&capture, &areas)
        };
        assert_eq!(state(CLAUDE, NODE_LIMIT), TreeState::Ready);
        assert_eq!(state(CLAUDE, 3), TreeState::Unknown);
        let skeleton = "AXApplication title=\"App\"\n  AXWindow title=\"One\"\n    AXGroup\n";
        assert_eq!(state(skeleton, NODE_LIMIT), TreeState::NoWebArea);
        let empty = "AXApplication title=\"App\"\n  AXWindow title=\"One\"\n    AXWebArea url=\"file:///shell\"\n";
        assert_eq!(state(empty, NODE_LIMIT), TreeState::WebAreaEmpty);
        // An area that names a conversation is kept unread, and is built.
        let named =
            "AXApplication title=\"App\"\n  AXWebArea url=\"https://claude.ai/epitaxy/s1\"\n";
        assert_eq!(state(named, NODE_LIMIT), TreeState::Ready);
        assert!(TreeState::NoWebArea.may_pass() && TreeState::WebAreaEmpty.may_pass());
        assert!(!TreeState::Ready.may_pass() && !TreeState::Unknown.may_pass());
    }

    #[test]
    fn two_views_of_one_conversation_are_left_to_the_window_facts() {
        const TWO: &str = r#"
AXApplication title="App"
  AXWindow title="One"
    AXWebArea title="shell" url="file:///shell"
      AXWebArea title="a" url="https://claude.ai/epitaxy/s1"
        AXTextArea title="Prompt"
  AXWindow title="Two"
    AXWebArea title="b" url="https://claude.ai/epitaxy/s1"
      AXTextArea title="Prompt"
    AXWebArea title="c" url="https://claude.ai/epitaxy/s2"
"#;
        let (capture, origin, areas) = frame(TWO, NODE_LIMIT, by_url);
        assert_eq!(views(&capture, &areas, "s1"), Views::Several(vec![3, 5]));
        assert_eq!(views(&capture, &areas, "s2"), Views::One(6));
        // Neither prompt was read.
        assert_eq!(origin, [0, 1, 2, 3, 5, 6, 8]);
    }
}
