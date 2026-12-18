//! Which web area of an app shows a conversation (archived ADR 0343 D2 frame plan,
//! D3).
//!
//! The frame walk starts at the application and reads what lies around the
//! conversations: windows, the app's shell and the web areas with their
//! keys. A web area that names a conversation is kept and not read below;
//! its controls are a region capture of their own. The walk therefore never
//! pays for a transcript it does not need.
use std::time::Duration;

use crate::ax_engine::capture::{Capture, Descent, NodeRef};
use crate::ax_engine::controls::{self, Found};
use crate::ax_engine::failure::AxFailure;
use crate::ax_engine::host::{AxHost, Reading};
use crate::ax_engine::plan;
use crate::ax_engine::port::Priority;
use crate::desktop_chat::{AxNode, AxTree};
use crate::native_scan::{ScanStop, ViewPlace, choose_view, descend_web_area};
use crate::profile::Controls;

/// What a web area's own key, its URL and title, says it shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    /// No conversation: the app's shell, a home page.
    None,
    /// This session's conversation.
    Session(String),
    /// A conversation that is no session of the service.
    Other,
    /// A conversation whose session could not be proven this time, with
    /// the reason's name from a fixed vocabulary. It may be any session:
    /// nothing is "not open" while such an area is on screen.
    Unproven(&'static str),
}

impl From<Option<String>> for Key {
    /// For a key that either names a session or is not a conversation's.
    fn from(session: Option<String>) -> Self {
        session.map_or(Self::None, Self::Session)
    }
}

/// One web area the frame walk met.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Area {
    /// Its node in the capture.
    pub index: usize,
    /// The conversation its key resolved to, if any.
    pub session: Option<String>,
    /// Why its conversation's session is not known, when that is so.
    pub unproven: Option<&'static str>,
}

/// The frame plan and its record: asks the resolver about each web area
/// once, while the walk passes it, and keeps the answers for the decision.
pub struct Areas<R> {
    resolve: R,
    seen: Vec<Area>,
}

impl<R: FnMut(&AxNode) -> Key> Areas<R> {
    /// `resolve` says what a web area shows, by its URL and title.
    pub fn new(resolve: R) -> Self {
        Self {
            resolve,
            seen: Vec::new(),
        }
    }

    /// The plan: every node is entered except a web area that shows a
    /// conversation (see `descend_web_area`), whether or not its session
    /// is known: a transcript is never read to find a view.
    pub fn descent(&mut self, tree: &AxTree, index: usize) -> Descent {
        let node = &tree.nodes[index];
        if node.role != "AXWebArea" {
            return Descent::Enter;
        }
        let key = (self.resolve)(node);
        let enter = descend_web_area(key != Key::None);
        let (session, unproven) = match key {
            Key::Session(session) => (Some(session), None),
            Key::Unproven(reason) => (None, Some(reason)),
            Key::None | Key::Other => (None, None),
        };
        self.seen.push(Area {
            index,
            session,
            unproven,
        });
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
    /// No web area shows the conversation, and what each one shows is
    /// known.
    NotOpen,
    /// No web area is known to show the conversation, and one shows a
    /// conversation whose session could not be proven, for this reason. It
    /// is not "not open", and no reason to navigate or to press.
    Unproven(&'static str),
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
        0 => areas
            .iter()
            .find_map(|area| area.unproven)
            .map_or(Views::NotOpen, Views::Unproven),
        1 => Views::One(found.remove(0)),
        _ => Views::Several(found),
    }
}

/// How a look that proved nothing is followed up (archived ADR 0343 D5, D13).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// An operation or an attach: somebody waits for the answer, so the
    /// readiness step runs with its pauses.
    Settle,
    /// A caller that polls within a budget of its own: it never sleeps
    /// here, its next poll is the further look.
    Poll,
    /// The periodic look at an attached session: one look, and the next
    /// period is the retry.
    Once,
}

impl Look {
    /// The look of a walk with this priority at the app.
    pub fn of(priority: Priority) -> Self {
        match priority {
            Priority::Operation | Priority::Refresh => Self::Settle,
            Priority::Observation | Priority::Discovery => Self::Once,
        }
    }

    /// Whether to look once more, at once, after `looks` looks that could
    /// not prove which session a conversation on screen is.
    ///
    /// Only a lookup that ran out of time is repeated: what it read is
    /// cached, so the next one finishes it, and an operation must not fail
    /// because the service has just started. Any other reason is a fact
    /// about the registry that a second look finds again.
    pub fn identity_again(self, looks: usize, out_of_time: bool) -> bool {
        out_of_time && looks < 2 && self != Self::Once
    }
}

/// The pauses of the readiness step, one before each further look.
pub const READINESS_PAUSES: [Duration; 2] =
    [Duration::from_millis(100), Duration::from_millis(250)];

/// Whether the app's Accessibility tree was built when a frame capture was
/// taken (archived ADR 0343 D5). Chromium builds a window's tree on demand: until it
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
            // A kept area was not read below; a conversation's is built.
            !capture.facts[area.index].kept && capture.tree.nodes[area.index].children.is_empty()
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

    /// The pause before looking again, after `looks` looks that each found
    /// a state that may pass and this one last. `None` when another look
    /// cannot help, the readiness step is spent, or the caller does not
    /// wait: the step is short, since a window that really holds no
    /// conversation looks the same.
    pub fn look_again(self, looks: usize, look: Look) -> Option<Duration> {
        if !self.may_pass() || look != Look::Settle {
            return None;
        }
        READINESS_PAUSES.get(looks.checked_sub(1)?).copied()
    }
}

/// The one view that shows a session, and its controls.
#[derive(Debug)]
pub struct Seen {
    /// The view's web area, a node of the frame.
    pub view: NodeRef,
    /// How many views show the session; above one, the window facts chose
    /// this one.
    pub views: usize,
    /// Which of those views this is, in document order.
    pub index: usize,
    /// The window facts the choice was made on; empty for a single view.
    pub places: Vec<ViewPlace>,
    /// The capture of the web area. Its `stop` says whether it is whole;
    /// one that is not proves no control absent.
    pub controls: Capture,
    pub found: Found,
    /// Submit candidates the app destroyed between the walk and the
    /// second read of their state.
    pub gone: usize,
}

/// What one look at an app says about a session.
#[derive(Debug)]
pub enum Sight {
    Seen(Box<Seen>),
    /// The frame stopped early: it proves neither presence nor absence.
    Incomplete(ScanStop),
    /// No view shows the session, and what each one shows is known.
    NotOpen,
    /// No view shows the session and the app has not built its tree, so
    /// that proves nothing yet (D5). With the web areas met, eight at
    /// most, for the caller to nudge.
    NotReady(TreeState, Vec<NodeRef>),
    /// A conversation is on screen whose session could not be proven, for
    /// this reason (D13).
    Unproven(&'static str),
    /// Several views show the session and none is chosen: the look is
    /// bound to one window, where the facts are not asked for, or the
    /// facts given name no single view.
    Several(usize, Vec<ViewPlace>),
}

/// One look, with the frame it rests on.
#[derive(Debug)]
pub struct Sighting {
    pub frame: Capture,
    /// The web areas of the frame.
    pub areas: Vec<Area>,
    pub sight: Sight,
}

/// One look at the app for `session`: a frame capture, and where exactly
/// one view shows the session, a capture of that view's controls with the
/// state of its submit candidates read again. Reads only.
///
/// `resolve` says what a web area shows. `one_window` is set when the
/// host begins at a single window: two views there are a conflict that no
/// window fact settles. Each capture has `budget` to itself.
///
/// Fails only as a capture fails (`AxHost::capture`); everything a look
/// can find, a frame that stopped early included, is a `Sight`.
pub fn sight<H: AxHost + ?Sized>(
    host: &mut H,
    rules: &Controls,
    resolve: impl FnMut(&AxNode) -> Key,
    session: &str,
    one_window: bool,
    budget: Duration,
) -> Result<Sighting, AxFailure> {
    let mut areas = Areas::new(resolve);
    let frame = host.capture(
        None,
        Reading::Frame,
        budget,
        &mut |tree: &AxTree, index: usize| areas.descent(tree, index),
    )?;
    let areas = areas.seen().to_vec();
    let found = views(&frame, &areas, session);
    // The views, and the one to read when it is decided.
    let (count, view, places) = match found {
        Views::Incomplete(stop) => return Ok(sighting(frame, areas, Sight::Incomplete(stop))),
        Views::Unproven(reason) => return Ok(sighting(frame, areas, Sight::Unproven(reason))),
        Views::NotOpen => {
            let state = TreeState::of(&frame, &areas);
            let sight = if state.may_pass() {
                let met = areas
                    .iter()
                    .take(8)
                    .filter_map(|area| frame.node_ref(area.index))
                    .collect();
                Sight::NotReady(state, met)
            } else {
                Sight::NotOpen
            };
            return Ok(sighting(frame, areas, sight));
        }
        Views::One(view) => (1, frame.node_ref(view).map(|node| (0, node)), Vec::new()),
        Views::Several(views) if one_window => (views.len(), None, Vec::new()),
        Views::Several(views) => {
            let nodes: Vec<NodeRef> = views
                .iter()
                .filter_map(|&view| frame.node_ref(view))
                .collect();
            let places = host.places(&nodes);
            let chosen =
                choose_view(&places).and_then(|index| nodes.get(index).map(|&node| (index, node)));
            (views.len(), chosen, places)
        }
    };
    let Some((index, view)) = view else {
        return Ok(sighting(frame, areas, Sight::Several(count, places)));
    };
    let mut descent = plan::controls(rules);
    let mut capture = host.capture(Some(view), Reading::Controls, budget, &mut descent)?;
    let gone = controls::refresh(rules, &mut capture, |node| host.enabled(node));
    let seen = Seen {
        view,
        views: count,
        index,
        places,
        found: controls::resolve(rules, &capture),
        controls: capture,
        gone,
    };
    Ok(sighting(frame, areas, Sight::Seen(Box::new(seen))))
}

/// The sessions an app shows, for discovery.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    /// Each session a web area shows, once, in document order.
    pub sessions: Vec<String>,
    /// The web areas met.
    pub areas: usize,
    /// The nodes read.
    pub nodes: usize,
    /// Why the walk stopped early, when it did: more may be shown.
    pub stop: Option<ScanStop>,
}

/// One look at what an app shows: a frame capture, which reads no
/// conversation's content, and the session of each web area it met.
/// Nothing of the capture is kept, so the look costs the host no hold.
///
/// Fails only as a capture fails (`AxHost::capture`).
pub fn shown<H: AxHost + ?Sized>(
    host: &mut H,
    resolve: impl FnMut(&AxNode) -> Key,
    budget: Duration,
) -> Result<Shown, AxFailure> {
    let mut areas = Areas::new(resolve);
    let frame = host.capture(
        None,
        Reading::Frame,
        budget,
        &mut |tree: &AxTree, index: usize| areas.descent(tree, index),
    )?;
    host.release(&frame);
    let mut sessions: Vec<String> = Vec::new();
    for session in areas.seen().iter().filter_map(|area| area.session.as_ref()) {
        if !sessions.contains(session) {
            sessions.push(session.clone());
        }
    }
    Ok(Shown {
        sessions,
        areas: areas.seen().len(),
        nodes: frame.tree.nodes.len(),
        stop: frame.stop,
    })
}

/// The one page a window shows, for the restoration of a navigation:
/// `resolve` names the page of a web area, and nothing below such an
/// area is read. `None` when the capture is incomplete or failed, and
/// when the window shows no page or two different ones: a page that was
/// not seen whole is not a page to return to.
pub fn page<H: AxHost + ?Sized, P: PartialEq>(
    host: &mut H,
    mut resolve: impl FnMut(&AxNode) -> Option<P>,
    budget: Duration,
) -> Option<P> {
    let mut pages: Vec<P> = Vec::new();
    let frame = host
        .capture(
            None,
            Reading::Frame,
            budget,
            &mut |tree: &AxTree, index: usize| {
                let node = &tree.nodes[index];
                if node.role != "AXWebArea" {
                    return Descent::Enter;
                }
                let Some(page) = resolve(node) else {
                    return Descent::Enter;
                };
                if !pages.contains(&page) {
                    pages.push(page);
                }
                Descent::Keep
            },
        )
        .ok()?;
    host.release(&frame);
    if frame.complete() && pages.len() == 1 {
        pages.pop()
    } else {
        None
    }
}

fn sighting(frame: Capture, areas: Vec<Area>, sight: Sight) -> Sighting {
    Sighting {
        frame,
        areas,
        sight,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ax_engine::capture::replay;
    use crate::ax_engine::host::replay::ReplayHost;
    use crate::ax_engine::host::{AxHost, Reading};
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
        let mut areas = Areas::new(|node: &AxNode| Key::from(resolve(node)));
        let (capture, origin) = replay(&source, 0, limit, 2, |t, i| areas.descent(t, i));
        (capture, origin, areas.seen().to_vec())
    }

    const CLAUDE: &str = include_str!("../../tests/fixtures/ax/claude-code.dump");
    const CLAUDE_LONG: &str = include_str!("../../tests/fixtures/ax/claude-code-transcript.dump");
    const CODEX: &str = include_str!("../../tests/fixtures/ax/codex-desktop-long.dump");
    const SESSION: &str = "id0000000000000000000000000000000000000022";

    #[test]
    fn a_conversation_beside_the_app_shell_is_found_and_not_read() {
        let (capture, origin, areas) = frame(CLAUDE, NODE_LIMIT, by_url);
        assert!(capture.complete());
        // Two blank areas, the shell, and the conversation beside the shell.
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

    /// The readiness step as the adapter runs it, on a replayed app: looks
    /// until a view is found, the state cannot pass or the step is spent.
    fn settle(host: &mut ReplayHost, session: &str) -> (Views, TreeState, Vec<Duration>) {
        let mut pauses = Vec::new();
        loop {
            let mut areas = Areas::new(|node: &AxNode| Key::from(by_url(node)));
            let capture = host
                .capture(
                    None,
                    Reading::Frame,
                    Duration::from_secs(2),
                    &mut |t: &AxTree, i: usize| areas.descent(t, i),
                )
                .unwrap();
            let found = views(&capture, areas.seen(), session);
            let state = TreeState::of(&capture, areas.seen());
            let pause = (found == Views::NotOpen)
                .then(|| state.look_again(pauses.len() + 1, Look::Settle))
                .flatten();
            let Some(pause) = pause else {
                return (found, state, pauses);
            };
            pauses.push(pause);
            // The app builds its tree while the step waits.
            host.advance();
        }
    }

    const SKELETON: &str = "AXApplication title=\"App\"\n  AXWindow title=\"One\"\n    AXGroup\n";
    const HOLLOW: &str = "AXApplication title=\"App\"\n  AXWindow title=\"One\"\n    AXWebArea url=\"file:///shell\"\n";

    #[test]
    fn a_tree_built_during_the_readiness_step_resolves_inside_it() {
        let mut host = ReplayHost::new(vec![tree(SKELETON), tree(HOLLOW), tree(CLAUDE)]);
        let (found, state, pauses) = settle(&mut host, SESSION);
        assert!(matches!(found, Views::One(_)), "{found:?}");
        assert_eq!(state, TreeState::Ready);
        assert_eq!(pauses, READINESS_PAUSES);
        assert_eq!(host.log.len(), 3);
    }

    #[test]
    fn a_tree_that_stays_unbuilt_ends_the_step_with_its_state() {
        let mut host = ReplayHost::new(vec![tree(SKELETON), tree(HOLLOW)]);
        let (found, state, pauses) = settle(&mut host, SESSION);
        assert_eq!(found, Views::NotOpen);
        assert_eq!(state, TreeState::WebAreaEmpty);
        assert_eq!(pauses, READINESS_PAUSES);
        // The first look and one after each pause, and no more.
        assert_eq!(host.log.len(), 3);
    }

    #[test]
    fn a_built_tree_without_the_session_is_not_looked_at_again() {
        let mut host = ReplayHost::new(vec![tree(CLAUDE)]);
        let (found, state, pauses) = settle(&mut host, "id-of-another");
        assert_eq!((found, state), (Views::NotOpen, TreeState::Ready));
        assert!(pauses.is_empty());
        assert_eq!(host.log.len(), 1);
        assert_eq!(TreeState::NoWebArea.look_again(0, Look::Settle), None);
        assert_eq!(TreeState::Unknown.look_again(1, Look::Settle), None);
    }

    /// A registry that proves nothing this time: every conversation's
    /// session is unproven.
    fn unproven(node: &AxNode) -> Key {
        match by_url(node) {
            Some(_) => Key::Unproven("budget"),
            None => Key::None,
        }
    }

    fn keyed(dump: &str, resolve: fn(&AxNode) -> Key) -> (Capture, Vec<usize>, Vec<Area>) {
        let source = Capture::recorded(tree(dump), 1);
        let mut areas = Areas::new(resolve);
        let (capture, origin) = replay(&source, 0, NODE_LIMIT, 2, |t, i| areas.descent(t, i));
        (capture, origin, areas.seen().to_vec())
    }

    #[test]
    fn a_conversation_whose_session_is_unproven_is_kept_and_never_not_open() {
        let (proven, proven_origin, _) = frame(CLAUDE_LONG, NODE_LIMIT, by_url);
        let (capture, origin, areas) = keyed(CLAUDE_LONG, unproven);
        // The walk is the one of a proven lookup: the transcript stays shut.
        assert_eq!(origin, proven_origin);
        assert_eq!(capture.tree.nodes, proven.tree.nodes);
        let kept: Vec<&Area> = areas.iter().filter(|a| a.unproven.is_some()).collect();
        assert!(!kept.is_empty());
        assert!(kept.iter().all(|area| capture.facts[area.index].kept));
        for session in ["id0000000000000000000000000000000000000002", "another"] {
            assert_eq!(views(&capture, &areas, session), Views::Unproven("budget"));
        }
        assert_eq!(TreeState::of(&capture, &areas), TreeState::Ready);
        assert_eq!(
            TreeState::of(&capture, &areas).look_again(1, Look::Settle),
            None
        );
    }

    #[test]
    fn a_conversation_of_no_session_is_kept_and_leaves_the_others_decided() {
        let (capture, _, areas) = keyed(CLAUDE, |node| match by_url(node) {
            Some(_) => Key::Other,
            None => Key::None,
        });
        assert!(
            areas
                .iter()
                .all(|a| a.session.is_none() && a.unproven.is_none())
        );
        assert_eq!(capture.facts.iter().filter(|f| f.kept).count(), 1);
        assert_eq!(views(&capture, &areas, SESSION), Views::NotOpen);
        assert_eq!(TreeState::of(&capture, &areas), TreeState::Ready);
    }

    #[test]
    fn a_proven_view_stands_beside_an_unproven_one() {
        const TWO: &str = r#"
AXApplication title="App"
  AXWindow title="One"
    AXWebArea title="a" url="https://claude.ai/epitaxy/s1"
    AXWebArea title="b" url="https://claude.ai/epitaxy/s2"
"#;
        let (capture, _, areas) = keyed(TWO, |node| match by_url(node).as_deref() {
            Some("s1") => Key::Session("s1".into()),
            Some(_) => Key::Unproven("malformed"),
            None => Key::None,
        });
        assert_eq!(views(&capture, &areas, "s1"), Views::One(2));
        assert_eq!(views(&capture, &areas, "s2"), Views::Unproven("malformed"));
    }

    /// Two windows that show one conversation; the second one's submit is
    /// disabled. In a capture of either view the composer is node 3 and
    /// the submit node 4.
    #[test]
    fn discovery_names_each_session_shown_once_and_reads_no_conversation() {
        const APP: &str = r#"
AXApplication title="App"
  AXWindow title="One"
    AXWebArea url="file:///shell"
      AXWebArea title="A" url="https://claude.ai/epitaxy/s1"
        AXGroup
          AXStaticText value="a transcript"
      AXWebArea title="Home" url="https://claude.ai/new"
        AXGroup
  AXWindow title="Two"
    AXWebArea title="A" url="https://claude.ai/epitaxy/s1"
    AXWebArea title="B" url="https://claude.ai/epitaxy/s2"
"#;
        let resolve = |node: &AxNode| Key::from(by_url(node));
        let mut host = ReplayHost::new(vec![tree(APP)]);
        let found = shown(&mut host, resolve, Duration::from_secs(2)).unwrap();
        assert_eq!(found.sessions, ["s1", "s2"]);
        // Five web areas; the content of the one that shows a
        // conversation is not read, the home page's is.
        assert_eq!((found.areas, found.nodes, found.stop), (5, 9, None));
        assert_eq!(host.log, [(Reading::Frame, 0)]);

        // A walk out of time says so: what it named is shown, more may be.
        let mut host = ReplayHost::new(vec![tree(APP)]);
        host.per_read = Duration::from_secs(1);
        let found = shown(&mut host, resolve, Duration::from_secs(2)).unwrap();
        assert_eq!(found.stop, Some(ScanStop::TimeLimit));
        assert!(found.sessions.is_empty());
        assert_eq!(found.nodes, 2);
    }

    #[test]
    fn a_window_names_its_page_only_when_it_shows_exactly_one_whole() {
        const ONE: &str = r#"
AXWindow title="One"
  AXWebArea url="file:///shell"
    AXWebArea title="A" url="https://claude.ai/epitaxy/s1"
      AXGroup
        AXStaticText value="a transcript"
    AXWebArea title="A" url="https://claude.ai/epitaxy/s1"
"#;
        const TWO: &str = r#"
AXWindow title="One"
  AXWebArea title="A" url="https://claude.ai/epitaxy/s1"
  AXWebArea title="B" url="https://claude.ai/epitaxy/s2"
"#;
        const NONE: &str = r#"
AXWindow title="One"
  AXWebArea title="Home" url="https://claude.ai/new"
    AXGroup
"#;
        let budget = Duration::from_secs(2);
        // One page, shown by two areas; the transcript is not read.
        let mut host = ReplayHost::new(vec![tree(ONE)]);
        assert_eq!(page(&mut host, by_url, budget).as_deref(), Some("s1"));
        assert_eq!(host.log, [(Reading::Frame, 0)]);
        for dump in [TWO, NONE] {
            let mut host = ReplayHost::new(vec![tree(dump)]);
            assert_eq!(page(&mut host, by_url, budget), None);
        }
        // A capture out of time names no page, whatever it met.
        let mut host = ReplayHost::new(vec![tree(ONE)]);
        host.per_read = Duration::from_millis(700);
        assert_eq!(page(&mut host, by_url, budget), None);
    }

    const TWO_WINDOWS: &str = r#"
AXApplication title="App"
  AXWindow title="One"
    AXWebArea title="Session" url="https://claude.ai/epitaxy/s1"
      AXGroup/AXLandmarkMain
        AXGroup
          AXTextArea title="Prompt" desc="Prompt"
          AXButton title="Send" desc="Send"
  AXWindow title="Two"
    AXWebArea title="Session" url="https://claude.ai/epitaxy/s1"
      AXGroup/AXLandmarkMain
        AXGroup
          AXTextArea title="Prompt" desc="Prompt"
          AXButton title="Send" desc="Send" enabled="0"
"#;

    /// The first window of `TWO_WINDOWS` alone.
    fn one_window() -> AxTree {
        let lines: Vec<&str> = TWO_WINDOWS.lines().take(8).collect();
        tree(&lines.join("\n"))
    }

    fn look(host: &mut ReplayHost, session: &str, one_window: bool) -> Sighting {
        sight(
            host,
            &crate::profile::CLAUDE,
            |node: &AxNode| Key::from(by_url(node)),
            session,
            one_window,
            Duration::from_secs(2),
        )
        .unwrap()
    }

    #[test]
    fn one_look_reads_the_frame_and_the_controls_of_the_view() {
        use crate::native_send::ComposerButton;
        let mut host = ReplayHost::new(vec![one_window()]);
        let seen = look(&mut host, "s1", false);
        // The frame keeps the conversation's web area and reads no control.
        assert_eq!(seen.frame.tree.nodes.len(), 3);
        assert_eq!(seen.areas.len(), 1);
        let Sight::Seen(seen) = seen.sight else {
            panic!("the view is not seen")
        };
        assert_eq!(host.log, [(Reading::Frame, 0), (Reading::Controls, 2)]);
        assert_eq!(seen.views, 1);
        assert!(seen.controls.complete());
        assert_eq!(host.origin(&seen.controls, 0), Some(2));
        assert_eq!((seen.found.composer.as_slice(), seen.gone), (&[3][..], 0));
        // The submit's state was read again after the walk.
        assert_eq!(seen.controls.facts[4].enabled, Some(true));
        assert_eq!(seen.found.send, [4]);
        assert_eq!(seen.found.button, ComposerButton::Submit);
    }

    #[test]
    fn a_submit_destroyed_after_the_walk_is_not_a_submit() {
        let mut host = ReplayHost::new(vec![one_window()]);
        host.gone = vec![6];
        let Sight::Seen(seen) = look(&mut host, "s1", false).sight else {
            panic!("not seen")
        };
        assert_eq!(seen.gone, 1);
        assert!(seen.controls.facts[4].gone);
        assert_eq!(seen.found.composer, [3]);
        assert!(seen.found.send.is_empty());
    }

    #[test]
    fn a_look_that_finds_no_view_reads_no_controls() {
        let mut host = ReplayHost::new(vec![one_window()]);
        assert!(matches!(look(&mut host, "s2", false).sight, Sight::NotOpen));
        let unproven = sight(
            &mut host,
            &crate::profile::CLAUDE,
            |node: &AxNode| match by_url(node) {
                Some(_) => Key::Unproven("budget"),
                None => Key::None,
            },
            "s1",
            false,
            Duration::from_secs(2),
        )
        .unwrap();
        assert!(matches!(unproven.sight, Sight::Unproven("budget")));
        // A tree the app has not built is told from "not open", with the
        // web areas there are to nudge.
        let mut unbuilt = ReplayHost::new(vec![tree(SKELETON), tree(HOLLOW)]);
        let Sight::NotReady(state, met) = look(&mut unbuilt, "s1", false).sight else {
            panic!("a skeleton is not ready")
        };
        assert_eq!((state, met.len()), (TreeState::NoWebArea, 0));
        unbuilt.advance();
        let hollow = look(&mut unbuilt, "s1", false);
        let Sight::NotReady(state, met) = hollow.sight else {
            panic!("an empty web area is not ready")
        };
        assert_eq!(state, TreeState::WebAreaEmpty);
        assert_eq!(met, [hollow.frame.node_ref(2).unwrap()]);
        for host in [&host, &unbuilt] {
            assert!(
                host.log
                    .iter()
                    .all(|(reading, _)| *reading == Reading::Frame)
            );
        }
    }

    #[test]
    fn a_capture_that_stopped_early_is_shown_as_one() {
        // The frame runs out of time: nothing is known.
        let mut host = ReplayHost::new(vec![one_window()]);
        host.per_read = Duration::from_secs(3);
        assert!(matches!(
            look(&mut host, "s1", false).sight,
            Sight::Incomplete(ScanStop::TimeLimit)
        ));
        assert_eq!(host.log.len(), 1);
        // The frame fits and the controls do not: the view is seen, and
        // its capture says that it proves no control.
        let mut host = ReplayHost::new(vec![one_window()]);
        host.per_read = Duration::from_millis(900);
        let Sight::Seen(seen) = look(&mut host, "s1", false).sight else {
            panic!("the frame fits its budget")
        };
        assert_eq!(seen.controls.stop, Some(ScanStop::TimeLimit));
        assert!(seen.found.send.is_empty());
        assert_eq!(seen.gone, 0);
    }

    #[test]
    fn several_views_are_settled_by_the_window_facts_or_not_at_all() {
        use crate::native_scan::ViewPlace;
        use crate::native_send::ComposerButton;
        let place = |main_window, rank| ViewPlace {
            main_window,
            window_rank: Some(rank),
            minimized: false,
        };
        // Bound to one window: a conflict, and no fact is asked for.
        let mut host = ReplayHost::new(vec![tree(TWO_WINDOWS)]);
        let Sight::Several(views, places) = look(&mut host, "s1", true).sight else {
            panic!("two views in one window")
        };
        assert_eq!((views, places.len()), (2, 0));
        // Windows that cannot be placed choose no view.
        let Sight::Several(views, places) = look(&mut host, "s1", false).sight else {
            panic!("no window is placed")
        };
        assert_eq!((views, places.len()), (2, 2));
        assert!(
            host.log
                .iter()
                .all(|(reading, _)| *reading == Reading::Frame)
        );
        // The view in the main window is read, and only that one.
        host.places.insert(2, place(false, 0));
        host.places.insert(8, place(true, 1));
        let Sight::Seen(seen) = look(&mut host, "s1", false).sight else {
            panic!("the main window's view is chosen")
        };
        assert_eq!((seen.views, seen.index, seen.places.len()), (2, 1, 2));
        assert_eq!(host.origin(&seen.controls, 0), Some(8));
        assert_eq!(host.log.last(), Some(&(Reading::Controls, 8)));
        // Its only submit is disabled.
        assert_eq!(seen.found.send, [4]);
        assert_eq!(seen.found.button, ComposerButton::Other);
    }

    /// The session scan's follow-up as the adapter runs it, on a replayed
    /// app whose registry answers `keys[n]` at look n (the last one from
    /// then on). Returns what the last look found and how many there were.
    fn identify(look: Look, keys: &[Key]) -> (Views, usize) {
        let mut host = ReplayHost::new(vec![tree(CLAUDE)]);
        let mut unproven = 0;
        loop {
            let key = keys[host.log.len().min(keys.len() - 1)].clone();
            let mut areas = Areas::new(|node: &AxNode| match by_url(node) {
                Some(_) => key.clone(),
                None => Key::None,
            });
            let capture = host
                .capture(
                    None,
                    Reading::Frame,
                    Duration::from_secs(2),
                    &mut |t: &AxTree, i: usize| areas.descent(t, i),
                )
                .unwrap();
            let found = views(&capture, areas.seen(), SESSION);
            if let Views::Unproven(reason) = found {
                unproven += 1;
                if look.identity_again(unproven, reason == "budget") {
                    continue;
                }
            }
            return (found, host.log.len());
        }
    }

    #[test]
    fn a_lookup_that_ran_out_of_time_gets_one_more_look_where_somebody_waits() {
        let cold = [Key::Unproven("budget"), Key::Session(SESSION.into())];
        for look in [Look::Settle, Look::Poll] {
            let (found, looks) = identify(look, &cold);
            assert!(matches!(found, Views::One(_)), "{look:?} {found:?}");
            assert_eq!(looks, 2);
        }
        // The periodic look does not repeat: its next period does.
        assert_eq!(identify(Look::Once, &cold), (Views::Unproven("budget"), 1));
        // A registry that stays out of time fails after the second look.
        assert_eq!(
            identify(Look::Settle, &[Key::Unproven("budget")]),
            (Views::Unproven("budget"), 2)
        );
    }

    #[test]
    fn a_fact_about_the_registry_is_not_looked_at_again() {
        for reason in [
            "malformed",
            "oversized",
            "id_mismatch",
            "not_unique",
            "unreadable",
            "too_many",
        ] {
            let keys = [Key::Unproven(reason), Key::Session(SESSION.into())];
            assert_eq!(identify(Look::Settle, &keys), (Views::Unproven(reason), 1));
        }
    }

    #[test]
    fn only_a_caller_that_waits_runs_the_pauses_of_the_readiness_step() {
        for state in [TreeState::NoWebArea, TreeState::WebAreaEmpty] {
            assert_eq!(state.look_again(1, Look::Settle), Some(READINESS_PAUSES[0]));
            assert_eq!(state.look_again(1, Look::Poll), None);
            assert_eq!(state.look_again(1, Look::Once), None);
        }
        assert_eq!(Look::of(Priority::Operation), Look::Settle);
        assert_eq!(Look::of(Priority::Refresh), Look::Settle);
        assert_eq!(Look::of(Priority::Observation), Look::Once);
        assert_eq!(Look::of(Priority::Discovery), Look::Once);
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
