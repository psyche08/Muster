//! The session list of an app, found on captures (ADR 0343 D2, D3).
//!
//! Two captures, as the live scan made two walks: one of the app's shell,
//! which finds the areas that hold a session list and reads nothing a list
//! cannot be in, and one of each such area, whose rows are matched against
//! the session wanted. Each capture has the node ceiling to itself.
//!
//! Whether a control can be pressed is not in a capture. `rows` returns
//! candidates by name; `list`, the whole look as a flow on a host (D8),
//! keeps those the app says can be pressed.
use std::time::Duration;

use crate::ax_engine::capture::{Capture, Descent, NodeRef};
use crate::ax_engine::failure::AxFailure;
use crate::ax_engine::host::{AxHost, Reading};
use crate::ax_engine::ring::Shot;
use crate::desktop_chat::{AxNode, AxTree};
use crate::native_scan::{ScanStop, descend_web_area};
use crate::native_sidebar::{self, LabelNode};
use crate::profile::{Controls, InWindow, SessionList};

/// How one look at the session list reads the shell.
#[derive(Clone, Copy)]
pub struct Rules<'a> {
    pub controls: &'a Controls,
    /// The look reads one window only: an operation bound to a window, or
    /// an inspection of an app that is not in front. The profile's
    /// `in_window` rule, where the app has one, then says which landmark
    /// is the list.
    pub one_window: bool,
    /// The main landmark is kept and not read (ADR 0307).
    pub skip_main: bool,
}

impl Rules<'_> {
    /// The profile's rule for this look, when it reads one window only.
    fn in_window(&self) -> Option<InWindow> {
        self.one_window.then(|| self.controls.in_window()).flatten()
    }
}

/// The shell plan and its record.
pub struct Shell<'a, R> {
    rules: Rules<'a>,
    resolve: R,
    /// The areas that hold a session list, in document order.
    pub navigation: Vec<usize>,
    /// Conversation views kept without reading them.
    pub conversation_views: usize,
    pub transcripts: usize,
    pub mains: usize,
    /// The app shows the alert its profile names as "unavailable".
    pub provider_unavailable: bool,
}

impl<'a, R: FnMut(&AxNode) -> Option<String>> Shell<'a, R> {
    /// `resolve` maps a web area to the conversation it shows.
    pub fn new(rules: Rules<'a>, resolve: R) -> Self {
        Self {
            rules,
            resolve,
            navigation: Vec::new(),
            conversation_views: 0,
            transcripts: 0,
            mains: 0,
            provider_unavailable: false,
        }
    }

    pub fn descent(&mut self, tree: &AxTree, index: usize) -> Descent {
        let node = &tree.nodes[index];
        // The macOS menu bar never contains the in-window session list, and
        // its offscreen children can fail to read.
        if node.role == "AXMenuBar" {
            return Descent::Keep;
        }
        let SessionList::Sidebar {
            landmarks,
            separate_conversation_views,
            ..
        } = self.rules.controls.sessions
        else {
            // No landmark: rows are found from their title text inside the
            // main window's page.
            let main = node.role == "AXWebArea"
                && crate::catdesk_ui::route(&node.url) == Some(crate::catdesk_ui::Route::Main);
            if main {
                self.navigation.push(index);
                return Descent::Keep;
            }
            return Descent::Enter;
        };
        let in_window = self.rules.in_window();
        // A transcript never holds the session list, and a long one would
        // use up the node ceiling before the list is reached (ADR 0307).
        if self
            .rules
            .controls
            .is_transcript_region(&node.subrole, node)
        {
            self.transcripts += 1;
            return Descent::Keep;
        }
        // The open conversation is the main landmark; the list is beside it.
        if self.rules.skip_main && node.subrole == "AXLandmarkMain" {
            self.mains += 1;
            return Descent::Keep;
        }
        // Only an app whose conversation views are web areas of their own
        // may have them left out: where one web area holds both the list
        // and the conversation, leaving it out hides the list (ADR 0091).
        if separate_conversation_views
            && in_window.is_none()
            && node.role == "AXWebArea"
            && !descend_web_area((self.resolve)(node).is_some())
        {
            self.conversation_views += 1;
            return Descent::Keep;
        }
        let landmark = matches!(
            node.subrole.as_str(),
            "AXLandmarkComplementary" | "AXLandmarkNavigation"
        );
        let shell_sidebar = node.identifier == "app-shell-sidebar";
        if let Some(rule) = in_window {
            if node.role == "AXHeading"
                && rule.unavailable == Some(node.title.as_str())
                && node
                    .parent
                    .is_some_and(|p| tree.nodes[p].subrole == "AXApplicationAlert")
            {
                self.provider_unavailable = true;
                return Descent::Keep;
            }
            // The sidebar sits inside the conversation's web area, beside
            // landmarks that hold tools and approval controls.
            if (shell_sidebar || landmark)
                && rule.lists(&node.identifier, &node.subrole, node.label())
            {
                self.navigation.push(index);
                return Descent::Keep;
            }
            return Descent::Enter;
        }
        if shell_sidebar || (landmarks && landmark) {
            self.navigation.push(index);
            // Without landmarks the shell sidebar is the one list; with
            // them the lists nested inside it are searched too.
            if !landmarks {
                return Descent::Keep;
            }
        }
        Descent::Enter
    }
}

/// Whether the node sits in a page of Claude's Chat mode: its nearest
/// enclosing web area shows one. A Chat sidebar lists other conversations,
/// even where titles collide.
/// The controls of a window that open a page by its URL, for the return
/// of a navigation restore: links, rows and buttons whose node `opens`
/// accepts and which the host says can be pressed. One shell capture of
/// the whole window, which reads no value. Empty when the capture failed
/// or is incomplete: a control it did not reach may be a second match,
/// and the caller presses only a single one.
///
/// The capture is not released: the caller presses a node of it.
pub fn links<H: AxHost + ?Sized>(
    host: &mut H,
    mut opens: impl FnMut(&AxNode) -> bool,
    budget: Duration,
) -> Vec<NodeRef> {
    let Ok(shell) = host.capture(None, Reading::Shell, budget, &mut |_: &AxTree, _: usize| {
        Descent::Enter
    }) else {
        return Vec::new();
    };
    if !shell.complete() {
        host.release(&shell);
        return Vec::new();
    }
    let found: Vec<NodeRef> = (0..shell.tree.nodes.len())
        .filter(|&index| {
            let node = &shell.tree.nodes[index];
            matches!(node.role.as_str(), "AXLink" | "AXRow" | "AXButton")
                && !node.url.is_empty()
                && opens(node)
        })
        .filter_map(|index| shell.node_ref(index))
        .collect();
    found
        .into_iter()
        .filter(|&node| host.pressable(node))
        .collect()
}

/// A text of a page that reads the session's title, and the row it led to.
#[derive(Debug, PartialEq, Eq)]
pub struct PageText {
    /// Its ancestors up to the row, nearest first: role, subrole and
    /// whether it can be pressed. Holds no content.
    pub chain: Vec<String>,
    /// The nearest pressable ancestor that can be a row; `None` when the
    /// six nearest hold none.
    pub row: Option<PageRow>,
}

/// What the label read of a row found (`native_sidebar::read_label`).
#[derive(Debug, PartialEq, Eq)]
pub struct PageRow {
    pub labels: Option<usize>,
    pub nodes: usize,
    pub skipped: usize,
    pub stop: &'static str,
    pub matched: bool,
}

/// The rows of a page without a landmark that name a session by title.
#[derive(Debug)]
pub struct PageRows {
    /// Nodes of `capture`, each once, in document order of their texts.
    pub rows: Vec<NodeRef>,
    pub texts: Vec<PageText>,
    /// The capture of the page; held by the host until released.
    pub capture: Capture,
}

/// Looks for the rows of `page` that name `title` (CatDesk's list: plain
/// pressable groups without a landmark). Each static text that reads the
/// title exactly leads to its nearest pressable ancestor among the six
/// nearest, and that row counts only if its own labels, nested controls
/// left out, are the title and at most a known badge.
///
/// `None`, with nothing read, when the title cannot name a row
/// (`native_sidebar::title_usable`) or the page cannot be captured. The
/// caller treats an incomplete capture as an incomplete look.
pub fn page_rows<H: AxHost + ?Sized>(
    host: &mut H,
    page: NodeRef,
    title: &str,
    unique: bool,
    budget: Duration,
) -> Option<PageRows> {
    if !native_sidebar::title_usable(title, unique) {
        return None;
    }
    let capture = host
        .capture(
            Some(page),
            Reading::List,
            budget,
            &mut |_: &AxTree, _: usize| Descent::Enter,
        )
        .ok()?;
    let tree = &capture.tree;
    let mut rows: Vec<NodeRef> = Vec::new();
    let mut texts = Vec::new();
    for (index, node) in tree.nodes.iter().enumerate() {
        if node.role != "AXStaticText" || node.value != title {
            continue;
        }
        let mut chain = Vec::new();
        let mut row = None;
        // The page itself is never a row.
        for parent in tree.ancestors(index).take(6).take_while(|&a| a != 0) {
            let above = &tree.nodes[parent];
            let Some(reference) = capture.node_ref(parent) else {
                break;
            };
            let press = host.pressable(reference);
            let subrole = if above.subrole.is_empty() {
                String::new()
            } else {
                format!("/{}", above.subrole)
            };
            chain.push(format!(
                "{}{subrole}{}",
                above.role,
                if press { "+press" } else { "" }
            ));
            if press
                && matches!(
                    above.role.as_str(),
                    "AXGroup" | "AXButton" | "AXLink" | "AXRow" | "AXCell"
                )
            {
                let (labels, nodes, skipped, stop) = native_sidebar::read_label(&Label {
                    capture: &capture,
                    index: parent,
                });
                let matched = labels
                    .as_deref()
                    .is_some_and(|labels| crate::catdesk_ui::row_matches(labels, title));
                if matched && !rows.contains(&reference) {
                    rows.push(reference);
                }
                row = Some(PageRow {
                    labels: labels.as_ref().map(Vec::len),
                    nodes,
                    skipped,
                    stop,
                    matched,
                });
                break;
            }
        }
        texts.push(PageText { chain, row });
    }
    Some(PageRows {
        rows,
        texts,
        capture,
    })
}

pub fn in_chat_page(tree: &AxTree, index: usize) -> bool {
    tree.ancestors(index)
        .find(|&a| tree.nodes[a].role == "AXWebArea")
        .is_some_and(|a| native_sidebar::claude_chat_page(&tree.nodes[a].url))
}

/// The session a look at the list is for.
#[derive(Clone, Copy, Debug)]
pub struct Query<'a> {
    pub session: &'a str,
    pub title: &'a str,
    pub title_is_unique: bool,
    /// The app is navigated by exact route: a row that carries a URL is
    /// never matched by its title.
    pub exact_navigation: bool,
}

/// What one list area holds, as node indices of its capture. None of them
/// is known to be pressable yet.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rows {
    /// Buttons, links and rows seen.
    pub rows: usize,
    /// Of those, the rows whose URL names the session they open.
    pub identified: usize,
    /// Rows that name the session, by id or by title.
    pub candidates: Vec<usize>,
    /// Rows named as the control that lists older sessions.
    pub more: Vec<usize>,
    /// In a Chat page: the enabled "Code" choice of the mode switch.
    pub code_mode: Vec<usize>,
}

/// A node of a capture as the label reader sees it.
#[derive(Clone, Copy)]
struct Label<'a> {
    capture: &'a Capture,
    index: usize,
}

impl PartialEq for Label<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index
    }
}

impl LabelNode for Label<'_> {
    fn role(&self) -> String {
        self.capture.tree.nodes[self.index].role.clone()
    }
    fn text(&self) -> Option<String> {
        let node = &self.capture.tree.nodes[self.index];
        if self.capture.facts[self.index].unread_text {
            return None;
        }
        Some(if node.value.is_empty() {
            node.title.clone()
        } else {
            node.value.clone()
        })
    }
    fn children(&self) -> Vec<Self> {
        self.capture.tree.nodes[self.index]
            .children
            .iter()
            .map(|&index| Label {
                capture: self.capture,
                index,
            })
            .collect()
    }
}

/// Reads the rows of one list area. `capture` is rooted at the area;
/// `in_chat` says whether the area sits in a Chat page (`in_chat_page` on
/// the shell capture). `by_url` maps a row's URL to the session it opens.
///
/// A capture that stopped early still yields the rows it holds; the caller
/// reports the look as incomplete.
pub fn rows(
    controls: &Controls,
    capture: &Capture,
    in_chat: bool,
    query: &Query,
    mut by_url: impl FnMut(&str) -> Option<String>,
) -> Rows {
    let mut found = Rows::default();
    let SessionList::Sidebar {
        standalone_title,
        more,
        ..
    } = controls.sessions
    else {
        return found;
    };
    let tree = &capture.tree;
    for (index, node) in tree.nodes.iter().enumerate() {
        if in_chat {
            // The Code choice is a bounded in-app preparation step, never a
            // submit. Nothing else in a Chat sidebar is a candidate.
            if node.role == "AXRadioButton"
                && node.label() == "Code"
                && node.parent.is_some_and(|group| {
                    tree.nodes[group].role == "AXRadioGroup" && tree.nodes[group].label() == "Mode"
                })
                && capture.facts[index].enabled == Some(true)
            {
                found.code_mode.push(index);
            }
            continue;
        }
        if !matches!(node.role.as_str(), "AXButton" | "AXLink" | "AXRow") {
            continue;
        }
        found.rows += 1;
        let row_id = (!node.url.is_empty()).then(|| by_url(&node.url)).flatten();
        found.identified += usize::from(row_id.is_some());
        let by_id = row_id.as_deref() == Some(query.session);
        let standalone = native_sidebar::reads_row_labels(
            standalone_title,
            query.title,
            query.title_is_unique,
            &node.role,
            &node.title,
            &node.description,
            query.exact_navigation,
        )
        .then(|| native_sidebar::read_label(&Label { capture, index }));
        let by_title = row_id.is_none()
            && (!query.exact_navigation || node.url.is_empty())
            && native_sidebar::title_matches(
                standalone_title,
                query.title,
                query.title_is_unique,
                &node.title,
                &node.description,
                standalone.as_ref().and_then(|read| read.0.as_deref()),
            );
        if more.is_some_and(|rule| rule.matches(node.label())) {
            found.more.push(index);
        }
        if by_id || by_title {
            found.candidates.push(index);
        }
    }
    found
}

/// One capture of a look, as a trace describes it.
#[derive(Clone, Copy, Debug)]
pub struct Walk {
    pub epoch: u64,
    pub nodes: usize,
    pub stop: Option<ScanStop>,
}

impl Walk {
    fn of(capture: &Capture) -> Self {
        Self {
            epoch: capture.epoch,
            nodes: capture.tree.nodes.len(),
            stop: capture.stop,
        }
    }
}

/// One reading of the shell and of the areas it found.
#[derive(Clone, Debug)]
pub struct Pass {
    pub shell: Walk,
    /// One per navigation area, in document order.
    pub areas: Vec<Walk>,
    pub navigation: usize,
    pub conversation_views: usize,
    pub transcripts: usize,
    pub mains: usize,
}

/// What one look at the session list found. The nodes are of captures the
/// host still holds.
#[derive(Clone, Debug, Default)]
pub struct Listing {
    /// The rows that name the session and can be pressed, each once.
    pub candidates: Vec<NodeRef>,
    /// The control that lists older sessions; in a Chat page, the Code
    /// choice of the mode switch.
    pub more: Option<NodeRef>,
    pub rows: usize,
    /// Of `rows`, those whose URL names the session they open.
    pub identified: usize,
    /// The areas searched.
    pub navigation: usize,
    /// For an app whose rows sit in a page without a landmark: the pages.
    /// Their rows are not read here.
    pub pages: Vec<NodeRef>,
    pub provider_unavailable: bool,
    /// Every capture of the last pass covered its plan.
    pub complete: bool,
    /// Why an area could not be captured at all: the host no longer held
    /// the shell. The look ended there and is not complete.
    pub failure: Option<AxFailure>,
    /// How many times the host was asked about a node outside a walk
    /// (`pressable`, `same`): only about rows that matched, so few.
    pub asked: usize,
    /// What was read, in order: two passes when the first found no list
    /// beside the main landmark.
    pub passes: Vec<Pass>,
    /// For the diagnostic ring, only when the look ended without a row
    /// and not complete: the shape of the shell and of each list that
    /// stopped early. Empty otherwise, so a look that answers costs
    /// nothing.
    pub evidence: Vec<Shot>,
}

/// One look at the app's session list for the session of `query`: the
/// shell, then each area that holds a list. `resolve` maps a web area to
/// the conversation it shows, `by_url` a row's URL to the session it
/// opens. Each capture has `budget` to itself.
///
/// Fails only when the shell cannot be captured (`AxHost::capture`). A
/// capture that stopped early leaves the listing not `complete`, and so
/// does an area the host could not capture at all (`failure`).
///
/// A host holds the elements of a few captures. A pass needs the shell
/// until its last area is read, and every area it kept a node of: with
/// more such areas than the host holds, the look ends not complete, and a
/// node of a capture the host gave up has no element. Neither says the
/// session is not listed.
pub fn list<H: AxHost + ?Sized>(
    host: &mut H,
    controls: &Controls,
    one_window: bool,
    query: &Query,
    mut resolve: impl FnMut(&AxNode) -> Option<String>,
    mut by_url: impl FnMut(&str) -> Option<String>,
    budget: Duration,
) -> Result<Listing, AxFailure> {
    let outside_main = matches!(
        controls.sessions,
        SessionList::Sidebar {
            outside_main: true,
            ..
        }
    );
    let mut look = |host: &mut H, skip_main: bool| {
        pass(
            host,
            Rules {
                controls,
                one_window,
                skip_main,
            },
            query,
            &mut resolve,
            &mut by_url,
            budget,
        )
    };
    let first = look(&mut *host, outside_main)?;
    if !(outside_main && first.navigation == 0) {
        return Ok(first);
    }
    // No list beside the main landmark: the sidebar is hidden, an alert
    // stands in for it, or the app moved it. The main landmark is read
    // too (ADR 0307).
    let mut second = look(&mut *host, false)?;
    let mut passes = first.passes;
    passes.append(&mut second.passes);
    second.passes = passes;
    // The first pass found no list at all; what it read is evidence only
    // when the second ends without an answer too.
    if !second.evidence.is_empty() {
        let mut evidence = first.evidence;
        evidence.append(&mut second.evidence);
        second.evidence = evidence;
    }
    Ok(second)
}

fn pass<H: AxHost + ?Sized>(
    host: &mut H,
    rules: Rules,
    query: &Query,
    resolve: &mut dyn FnMut(&AxNode) -> Option<String>,
    by_url: &mut dyn FnMut(&str) -> Option<String>,
    budget: Duration,
) -> Result<Listing, AxFailure> {
    let mut plan = Shell::new(rules, resolve);
    let shell = host.capture(
        None,
        Reading::Shell,
        budget,
        &mut |tree: &AxTree, index: usize| plan.descent(tree, index),
    )?;
    let navigation = std::mem::take(&mut plan.navigation);
    let mut listing = Listing {
        navigation: navigation.len(),
        provider_unavailable: plan.provider_unavailable,
        complete: shell.complete(),
        ..Default::default()
    };
    let mut record = Pass {
        shell: Walk::of(&shell),
        areas: Vec::new(),
        navigation: navigation.len(),
        conversation_views: plan.conversation_views,
        transcripts: plan.transcripts,
        mains: plan.mains,
    };
    if rules.controls.sessions == SessionList::PageRows {
        listing.pages = navigation
            .iter()
            .filter_map(|&at| shell.node_ref(at))
            .collect();
        listing.passes.push(record);
        return Ok(listing);
    }
    let mut code_mode: Vec<NodeRef> = Vec::new();
    let mut chat_page = false;
    for &at in &navigation {
        // A Chat sidebar lists different conversations, even when titles
        // collide. Its Code choice is a bounded in-app preparation step,
        // never a submit.
        let in_chat = rules.in_window().is_some() && in_chat_page(&shell.tree, at);
        chat_page |= in_chat;
        let area = match host.capture(
            shell.node_ref(at),
            Reading::List,
            budget,
            &mut |_: &AxTree, _: usize| Descent::Enter,
        ) {
            Ok(area) => area,
            Err(failure) => {
                listing.failure = Some(failure);
                listing.complete = false;
                break;
            }
        };
        if !area.complete() {
            listing.evidence.push(Shot::of(Reading::List, &area));
        }
        let found = rows(rules.controls, &area, in_chat, query, &mut *by_url);
        // A capture does not say what can be pressed; the app is asked
        // about the rows that matched only.
        let mut asked = 0usize;
        let mut pressable = |host: &mut H, index: usize| {
            asked += 1;
            area.node_ref(index).filter(|&node| host.pressable(node))
        };
        let before = (
            listing.candidates.len(),
            code_mode.len(),
            listing.more.is_some(),
        );
        listing.rows += found.rows;
        listing.identified += found.identified;
        for &index in &found.code_mode {
            code_mode.extend(pressable(&mut *host, index));
        }
        if listing.more.is_none() {
            listing.more = found
                .more
                .iter()
                .find_map(|&index| pressable(&mut *host, index));
        }
        for &index in &found.candidates {
            let Some(row) = pressable(&mut *host, index) else {
                continue;
            };
            let mut listed = false;
            for &seen in &listing.candidates {
                listing.asked += 1;
                if host.same(seen, row) {
                    listed = true;
                    break;
                }
            }
            if !listed {
                listing.candidates.push(row);
            }
        }
        listing.asked += asked;
        listing.complete &= area.complete();
        record.areas.push(Walk::of(&area));
        let after = (
            listing.candidates.len(),
            code_mode.len(),
            listing.more.is_some(),
        );
        if after == before {
            host.release(&area);
        }
    }
    if chat_page {
        listing.candidates.clear();
        listing.more = match code_mode.as_slice() {
            [choice] if navigation.len() == 1 => Some(*choice),
            _ => None,
        };
        listing.rows = 0;
        listing.identified = 0;
    }
    if listing.candidates.is_empty() && !listing.complete {
        listing.evidence.insert(0, Shot::of(Reading::Shell, &shell));
    } else {
        listing.evidence.clear();
    }
    // Every node kept is of an area's capture.
    host.release(&shell);
    listing.passes.push(record);
    Ok(listing)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ax_engine::capture::{Facts, replay};
    use crate::ax_engine::failure::Kind;
    use crate::ax_engine::host::replay::{Fault, ReplayHost};
    use crate::ax_engine::plan::NODE_LIMIT;
    use crate::desktop_chat::tests::tree;
    use crate::profile::{CLAUDE, CODEX};

    fn by_url(node: &AxNode) -> Option<String> {
        let (_, id) = node.url.split_once("/epitaxy/")?;
        (!id.is_empty()).then(|| id.to_string())
    }

    struct Look {
        shell: Capture,
        origin: Vec<usize>,
        navigation: Vec<usize>,
        conversation_views: usize,
        transcripts: usize,
        mains: usize,
        unavailable: bool,
    }

    fn shell(source: &Capture, rules: Rules, resolve: fn(&AxNode) -> Option<String>) -> Look {
        let mut plan = Shell::new(rules, resolve);
        let (shell, origin) = replay(source, 0, NODE_LIMIT, 2, |t, i| plan.descent(t, i));
        Look {
            shell,
            origin,
            navigation: plan.navigation,
            conversation_views: plan.conversation_views,
            transcripts: plan.transcripts,
            mains: plan.mains,
            unavailable: plan.provider_unavailable,
        }
    }

    /// The area capture of one navigation node of `look`.
    fn area(source: &Capture, look: &Look, at: usize) -> Capture {
        replay(source, look.origin[at], NODE_LIMIT, 3, |_, _| {
            Descent::Enter
        })
        .0
    }

    fn query<'a>(session: &'a str, title: &'a str) -> Query<'a> {
        Query {
            session,
            title,
            title_is_unique: true,
            exact_navigation: false,
        }
    }

    const CODEX_DUMP: &str = include_str!("../../tests/fixtures/ax/codex-desktop.dump");
    const CLAUDE_DUMP: &str = include_str!("../../tests/fixtures/ax/claude-code.dump");

    #[test]
    fn codex_has_one_list_the_shell_sidebar_kept_whole() {
        let source = Capture::recorded(tree(CODEX_DUMP), 1);
        let look = shell(
            &source,
            Rules {
                controls: &CODEX,
                one_window: false,
                skip_main: false,
            },
            |_| None,
        );
        assert!(look.shell.complete());
        assert_eq!(look.navigation.len(), 1);
        let at = look.navigation[0];
        assert_eq!(look.shell.tree.nodes[at].identifier, "app-shell-sidebar");
        assert!(look.shell.facts[at].kept);
        // One web area holds list and conversation: it is not left out.
        assert_eq!(look.conversation_views, 0);

        let rows = rows(
            &CODEX,
            &area(&source, &look, at),
            false,
            &query("none", "text-1"),
            |_| None,
        );
        assert!(rows.rows > 0);
        assert_eq!(rows.candidates.len(), 1, "{rows:?}");
        assert!(rows.code_mode.is_empty());
    }

    /// Reading one window only changes nothing for an app whose profile
    /// has no `in_window` rule: the rule decides, not the kind of look.
    #[test]
    fn a_look_at_one_window_reads_codex_as_any_other_look() {
        let source = Capture::recorded(tree(CODEX_DUMP), 1);
        let look = |one_window| {
            shell(
                &source,
                Rules {
                    controls: &CODEX,
                    one_window,
                    skip_main: false,
                },
                |_| None,
            )
        };
        let (bound, free) = (look(true), look(false));
        assert_eq!(bound.navigation, free.navigation);
        assert_eq!(bound.origin, free.origin);
        assert!(!bound.unavailable);
    }

    #[test]
    fn claude_reads_the_lists_beside_the_main_landmark_only() {
        let source = Capture::recorded(tree(CLAUDE_DUMP), 1);
        let rules = Rules {
            controls: &CLAUDE,
            one_window: false,
            skip_main: true,
        };
        let look = shell(&source, rules, |_| None);
        assert!(look.shell.complete());
        assert!(!look.navigation.is_empty());
        assert_eq!(look.mains, 1);
        assert!(!look.unavailable);
        // The landmark nested in the main landmark is not reached.
        let all = shell(
            &source,
            Rules {
                skip_main: false,
                ..rules
            },
            |_| None,
        );
        assert!(all.navigation.len() > look.navigation.len());
        assert!(all.origin.len() > look.origin.len());
        assert!(all.transcripts >= look.transcripts);
        // The menu bar is kept, never read.
        let menu = (0..look.shell.tree.nodes.len())
            .find(|&i| look.shell.tree.nodes[i].role == "AXMenuBar")
            .unwrap();
        assert!(look.shell.facts[menu].kept);
    }

    #[test]
    fn a_conversation_view_of_its_own_is_left_out_with_what_it_holds() {
        // This recording nests the lists in the conversation's web area. A
        // look that may leave conversation views out therefore finds none:
        // only a look at one window (`one_window`) reads inside the view.
        let source = Capture::recorded(tree(CLAUDE_DUMP), 1);
        let look = shell(
            &source,
            Rules {
                controls: &CLAUDE,
                one_window: false,
                skip_main: true,
            },
            by_url,
        );
        assert!(look.shell.complete());
        assert_eq!(look.conversation_views, 1);
        assert!(look.navigation.is_empty());
        assert_eq!(look.mains, 0);
    }

    #[test]
    fn the_background_look_reads_the_sidebar_inside_the_conversation_view() {
        // Recorded 2026-11-27: the sidebar is a complementary landmark named
        // "Sidebar" inside the conversation's web area, beside the main
        // landmark; its rows are links named by their passive labels.
        let source = Capture::recorded(
            tree(include_str!(
                "../../tests/fixtures/ax/claude-code-sidebar.dump"
            )),
            1,
        );
        let look = shell(
            &source,
            Rules {
                controls: &CLAUDE,
                one_window: true,
                skip_main: true,
            },
            by_url,
        );
        assert!(look.shell.complete());
        assert_eq!(look.navigation, [21]);
        assert_eq!(look.mains, 1);
        assert_eq!(look.conversation_views, 0);
        assert!(!in_chat_page(&look.shell.tree, 21));
        // The transcript and the panels in the main landmark are not read.
        assert_eq!(look.origin.len(), 40);

        let capture = area(&source, &look, 21);
        assert!(capture.complete());
        let found = rows(&CLAUDE, &capture, false, &query("none", "value-7"), |_| {
            None
        });
        assert_eq!(found.rows, 104);
        // The link whose labels are the title and "Running".
        assert_eq!(found.candidates, [45]);
        assert_eq!(capture.tree.nodes[45].role, "AXLink");
        // This build names the "more" control as a whole (ADR 0343 D12).
        assert_eq!(capture.tree.nodes[738].title, "Show more sessions");
        assert_eq!(found.more, [738]);
    }

    const CHAT: &str = r#"
AXApplication title="Claude"
  AXWindow title="Claude"
    AXWebArea url="file:///shell"
      AXWebArea title="New chat" url="https://claude.ai/new"
        AXGroup/AXLandmarkComplementary desc="Sidebar"
          AXRadioGroup title="Mode" desc="Mode"
            AXRadioButton title="Claude" desc="Claude"
            AXRadioButton title="Code" desc="Code"
          AXButton title="The session"
        AXGroup/AXLandmarkMain
          AXGroup/AXLandmarkComplementary desc="Sidebar"
"#;

    #[test]
    fn a_chat_page_offers_only_its_enabled_code_choice() {
        let mut source = Capture::recorded(tree(CHAT), 1);
        for facts in &mut source.facts {
            facts.enabled = Some(true);
        }
        let look = shell(
            &source,
            Rules {
                controls: &CLAUDE,
                one_window: true,
                skip_main: true,
            },
            by_url,
        );
        // The Chat page resolves to no session and is entered; the landmark
        // named as the sidebar is the list; the one in main is not reached.
        assert_eq!(look.navigation, [4]);
        assert!(in_chat_page(&look.shell.tree, 4));
        let capture = area(&source, &look, 4);
        let found = rows(&CLAUDE, &capture, true, &query("s", "The session"), |_| {
            None
        });
        assert_eq!(found.rows, 0);
        assert!(found.candidates.is_empty());
        assert_eq!(found.code_mode, [3]);

        // Outside a Chat page the same area yields the row, not the choice.
        let found = rows(&CLAUDE, &capture, false, &query("s", "The session"), |_| {
            None
        });
        assert_eq!(found.candidates, [4]);
        assert!(found.code_mode.is_empty());

        // A disabled choice is not offered.
        let mut disabled = capture.clone();
        disabled.facts[3] = Facts {
            enabled: Some(false),
            ..Default::default()
        };
        let found = rows(&CLAUDE, &disabled, true, &query("s", "t"), |_| None);
        assert!(found.code_mode.is_empty());
    }

    const LIST: &str = r#"
AXGroup/AXLandmarkNavigation desc="Sidebar"
  AXLink title="Wanted Idle" url="https://claude.ai/epitaxy/other"
    AXStaticText value="Wanted"
    AXStaticText value="Idle"
  AXLink title="By id" url="https://claude.ai/epitaxy/wanted"
  AXButton title="Wanted Idle"
    AXStaticText value="Wanted"
    AXStaticText value="Idle"
  AXButton title="Show 20 more in Recents"
  AXGroup title="Wanted"
"#;

    #[test]
    fn a_row_is_matched_by_its_id_before_its_title() {
        let capture = Capture::recorded(tree(LIST), 1);
        let ids = |url: &str| url.split_once("/epitaxy/").map(|(_, id)| id.to_string());
        let found = rows(&CLAUDE, &capture, false, &query("wanted", "Wanted"), ids);
        assert_eq!(found.rows, 4);
        // The link that opens another session is not matched by its title;
        // the link with the id is, and so is the button read by its labels.
        assert_eq!(found.candidates, [4, 5]);
        assert_eq!(found.more, [8]);
    }

    #[test]
    fn a_label_the_app_did_not_state_supplies_no_title() {
        let mut capture = Capture::recorded(tree(LIST), 1);
        capture.facts[6].unread_text = true;
        let found = rows(&CLAUDE, &capture, false, &query("none", "Wanted"), |_| None);
        // Without ids the first link now reads by title; the button whose
        // label could not be read does not.
        assert_eq!(found.candidates, [1]);
    }

    /// A window as the background look of Claude reads it: the sidebar
    /// inside the conversation's web area, beside the main landmark.
    const WINDOW: &str = r#"
AXApplication title="Claude"
  AXWindow title="Claude"
    AXWebArea url="file:///shell"
      AXWebArea title="Open" url="https://claude.ai/epitaxy/open"
        AXGroup/AXLandmarkComplementary desc="Sidebar"
          AXLink title="Wanted Idle"
            AXStaticText value="Wanted"
            AXStaticText value="Idle"
          AXLink title="Other Idle"
          AXButton title="Show more sessions"
        AXGroup/AXLandmarkMain
          AXTextArea title="Prompt" value="a draft"
"#;
    const LONG: Duration = Duration::from_secs(2);

    fn listed(host: &mut ReplayHost, one_window: bool, title: &str) -> Listing {
        list(
            host,
            &CLAUDE,
            one_window,
            &query("none", title),
            |_| None,
            |_| None,
            LONG,
        )
        .unwrap()
    }

    fn origins(host: &ReplayHost, nodes: &[NodeRef]) -> Vec<Option<usize>> {
        nodes.iter().map(|&node| host.origin_of(node)).collect()
    }

    #[test]
    fn a_look_reads_the_shell_then_the_list_and_keeps_what_can_be_pressed() {
        let mut host = ReplayHost::new(vec![tree(WINDOW)]);
        let found = listed(&mut host, true, "Wanted");
        assert!(found.complete);
        assert_eq!((found.navigation, found.rows), (1, 3));
        assert_eq!(origins(&host, &found.candidates), [Some(5)]);
        assert_eq!(found.more.and_then(|more| host.origin_of(more)), Some(9));
        assert!(found.pages.is_empty());
        // One pass: the shell without the main landmark's content, then
        // the list. Only the list is read with its values.
        assert_eq!(host.log, [(Reading::Shell, 0), (Reading::List, 4)]);
        let [pass] = found.passes.as_slice() else {
            panic!("{:?}", found.passes);
        };
        assert_eq!((pass.shell.nodes, pass.mains, pass.navigation), (6, 1, 1));
        assert_eq!(pass.areas.len(), 1);
        assert_eq!(pass.areas[0].nodes, 6);

        // What the app does not offer a press on is no candidate.
        let mut host = ReplayHost::new(vec![tree(WINDOW)]);
        host.unpressable = vec![5, 9];
        let found = listed(&mut host, true, "Wanted");
        assert!(found.complete);
        assert_eq!(found.rows, 3);
        assert!(found.candidates.is_empty());
        assert!(found.more.is_none());
    }

    #[test]
    fn a_list_that_stops_early_keeps_its_rows_and_is_not_complete() {
        let mut host = ReplayHost::new(vec![tree(WINDOW)]);
        host.fault(Fault::Read {
            capture: 2,
            node: 8,
            code: -25204,
        });
        let found = listed(&mut host, true, "Wanted");
        assert!(!found.complete);
        assert_eq!(origins(&host, &found.candidates), [Some(5)]);
        assert!(found.more.is_none());
        assert_eq!(
            found.passes[0].areas[0].stop,
            Some(ScanStop::NodeRead(Some(-25204)))
        );
    }

    /// Evidence for the diagnostic ring is kept only by a look that ended
    /// without a row and not complete: the shell and the list that stopped.
    #[test]
    fn only_a_look_without_an_answer_keeps_evidence() {
        let stopped = |title: &str| {
            let mut host = ReplayHost::new(vec![tree(WINDOW)]);
            host.fault(Fault::Read {
                capture: 2,
                node: 8,
                code: -25204,
            });
            listed(&mut host, true, title)
        };
        let found = stopped("Absent");
        assert!(found.candidates.is_empty() && !found.complete);
        let epochs: Vec<u64> = found.evidence.iter().map(|shot| shot.epoch).collect();
        let pass = &found.passes[0];
        assert_eq!(epochs, [pass.shell.epoch, pass.areas[0].epoch]);
        // It stopped early too, but it has its row.
        let found = stopped("Wanted");
        assert!(!found.candidates.is_empty() && !found.complete);
        assert!(found.evidence.is_empty());
        // Read whole and not listed: an answer.
        let mut host = ReplayHost::new(vec![tree(WINDOW)]);
        let found = listed(&mut host, true, "Absent");
        assert!(found.candidates.is_empty() && found.complete);
        assert!(found.evidence.is_empty());
    }

    #[test]
    fn a_list_found_only_in_the_main_landmark_is_read_on_a_second_pass() {
        const INSIDE: &str = r#"
AXApplication title="Claude"
  AXWindow title="Claude"
    AXWebArea url="file:///shell"
      AXGroup/AXLandmarkMain
        AXGroup/AXLandmarkComplementary desc="Sidebar"
          AXLink title="Wanted Idle"
            AXStaticText value="Wanted"
            AXStaticText value="Idle"
"#;
        let mut host = ReplayHost::new(vec![tree(INSIDE)]);
        let found = listed(&mut host, true, "Wanted");
        assert!(found.complete);
        assert_eq!(origins(&host, &found.candidates), [Some(5)]);
        assert_eq!(
            host.log,
            [(Reading::Shell, 0), (Reading::Shell, 0), (Reading::List, 4)]
        );
        let [first, second] = found.passes.as_slice() else {
            panic!("{:?}", found.passes);
        };
        assert_eq!((first.mains, first.navigation), (1, 0));
        assert!(first.areas.is_empty());
        assert_eq!((second.mains, second.navigation), (0, 1));
    }

    #[test]
    fn a_row_two_areas_list_is_one_candidate() {
        const NESTED: &str = r#"
AXApplication title="Claude"
  AXWindow title="Claude"
    AXWebArea url="file:///shell"
      AXGroup/AXLandmarkNavigation desc="Sidebar"
        AXGroup/AXLandmarkNavigation desc="Recents"
          AXLink title="Wanted Idle"
            AXStaticText value="Wanted"
            AXStaticText value="Idle"
"#;
        let mut host = ReplayHost::new(vec![tree(NESTED)]);
        // The look in front reads every landmark, nested ones too.
        let found = listed(&mut host, false, "Wanted");
        assert!(found.complete);
        assert_eq!(found.navigation, 2);
        assert_eq!(
            host.log,
            [(Reading::Shell, 0), (Reading::List, 3), (Reading::List, 4)]
        );
        // Each area counts the row; it is one control.
        assert_eq!(found.rows, 2);
        assert_eq!(origins(&host, &found.candidates), [Some(5)]);
    }

    #[test]
    fn a_host_that_gave_up_the_shell_ends_the_look_incomplete() {
        const THREE: &str = r#"
AXApplication title="Claude"
  AXWindow title="Claude"
    AXWebArea url="file:///shell"
      AXGroup/AXLandmarkNavigation desc="One"
        AXLink title="Wanted Idle"
          AXStaticText value="Wanted"
          AXStaticText value="Idle"
      AXGroup/AXLandmarkNavigation desc="Two"
        AXLink title="Wanted Idle"
          AXStaticText value="Wanted"
          AXStaticText value="Idle"
      AXGroup/AXLandmarkNavigation desc="Three"
        AXLink title="Wanted Idle"
          AXStaticText value="Wanted"
          AXStaticText value="Idle"
"#;
        // Every area keeps a row, so nothing is given back, and the host
        // holds two captures: the second area pushes the shell out.
        let mut host = ReplayHost::new(vec![tree(THREE)]);
        host.hold = 2;
        let found = listed(&mut host, false, "Wanted");
        assert_eq!(found.failure.map(|failure| failure.kind), Some(Kind::Stale));
        assert!(!found.complete);
        assert_eq!(found.navigation, 3);
        assert_eq!(host.log.len(), 3);
        // The rows read before are still held.
        assert_eq!(origins(&host, &found.candidates), [Some(4), Some(8)]);

        // A host that holds enough reads all three.
        let mut host = ReplayHost::new(vec![tree(THREE)]);
        let found = listed(&mut host, false, "Wanted");
        assert!(found.complete && found.failure.is_none());
        assert_eq!(found.candidates.len(), 3);
        // Three rows asked whether they press, and the later two compared
        // with those before them.
        assert_eq!(found.asked, 3 + 1 + 2);
    }

    /// As ChatGPT's list of Codex threads on 2026-11-27: rows are links
    /// that carry no thread id, two of them with one title and one with
    /// none.
    const SHARED: &str = r#"
AXApplication title="ChatGPT"
  AXWindow title="ChatGPT"
    AXWebArea url="app://-/index.html"
      AXGroup id="app-shell-sidebar"
        AXLink title="Fix the build" url="app://-/index.html#_r_1_"
        AXLink title="Fix the build" url="app://-/index.html#_r_2_"
        AXLink url="app://-/index.html#_r_3_"
        AXLink title="Only one" url="app://-/index.html#_r_4_"
"#;

    #[test]
    fn a_title_two_rows_share_or_none_names_no_row() {
        let look = |title: &str, unique: bool| {
            let mut host = ReplayHost::new(vec![tree(SHARED)]);
            let found = list(
                &mut host,
                &CODEX,
                false,
                &Query {
                    session: "thread",
                    title,
                    title_is_unique: unique,
                    exact_navigation: false,
                },
                |_| None,
                |_| None,
                LONG,
            )
            .unwrap();
            assert!(found.complete);
            // No row says which thread it opens.
            assert_eq!((found.navigation, found.rows, found.identified), (1, 4, 0));
            found.candidates.len()
        };
        assert_eq!(look("Only one", true), 1);
        // The catalog knows the title is shared: no row is a candidate.
        assert_eq!(look("Fix the build", false), 0);
        // A catalog that does not know it yet finds both rows, and a
        // navigation presses neither.
        assert_eq!(look("Fix the build", true), 2);
        // No title: the row without a name is not one either.
        assert_eq!(look("", false), 0);
        assert_eq!(look("", true), 0);
    }

    #[test]
    fn a_chat_page_lists_no_session_and_offers_its_code_choice() {
        let mut host = ReplayHost::new(vec![tree(CHAT)]);
        let found = listed(&mut host, true, "The session");
        assert!(found.complete);
        assert_eq!((found.navigation, found.rows), (1, 0));
        assert!(found.candidates.is_empty());
        assert_eq!(found.more.and_then(|more| host.origin_of(more)), Some(7));

        // A choice that cannot be pressed is not offered.
        let mut host = ReplayHost::new(vec![tree(CHAT)]);
        host.unpressable = vec![7];
        assert!(listed(&mut host, true, "The session").more.is_none());
    }
    #[test]
    fn a_return_link_is_a_pressable_control_of_a_whole_window_that_opens_the_page() {
        const WINDOW: &str = r#"
AXWindow title="One"
  AXWebArea url="https://example.invalid/c/p2"
    AXLink title="first" url="https://example.invalid/c/p1"
    AXButton title="second" url="https://example.invalid/c/p1"
    AXStaticText title="third" url="https://example.invalid/c/p1"
    AXLink title="other" url="https://example.invalid/c/p2"
    AXRow title="no url"
"#;
        let opens = |node: &AxNode| node.url.ends_with("/c/p1");
        let budget = Duration::from_secs(2);
        // Two controls open the page; text that carries the URL is none.
        let mut host = ReplayHost::new(vec![tree(WINDOW)]);
        let found = links(&mut host, opens, budget);
        let origins: Vec<_> = found.iter().map(|&n| host.origin_of(n)).collect();
        assert_eq!(origins, [Some(2), Some(3)]);
        assert_eq!(host.log, [(Reading::Shell, 0)]);
        // One of them cannot be pressed: the other is the single link.
        let mut host = ReplayHost::new(vec![tree(WINDOW)]);
        host.unpressable = vec![3];
        let found = links(&mut host, opens, budget);
        assert_eq!(found.len(), 1);
        assert_eq!(host.origin_of(found[0]), Some(2));
        // A window not read to its end names no link.
        let mut host = ReplayHost::new(vec![tree(WINDOW)]);
        host.per_read = Duration::from_millis(500);
        assert!(links(&mut host, opens, budget).is_empty());
    }
    #[test]
    fn a_page_row_is_the_nearest_pressable_ancestor_whose_labels_are_the_title() {
        // Node 2 is a row with a badge, node 7 one with other text, and
        // node 10 a heading whose only ancestors are a wrapper and the page.
        const PAGE: &str = r#"
AXWebArea url="file:///app/index.html"
  AXGroup
    AXGroup
      AXStaticText value="Awaiting Approval"
      AXGroup
        AXStaticText value="Fix the build"
      AXButton title="More"
    AXGroup
      AXStaticText value="Fix the build"
      AXStaticText value="draft"
    AXStaticText value="Fix the build"
"#;
        let budget = Duration::from_secs(2);
        let page = |host: &mut ReplayHost| {
            let frame = host
                .capture(None, Reading::Frame, budget, &mut |_: &AxTree, _: usize| {
                    Descent::Keep
                })
                .unwrap();
            frame.node_ref(0).unwrap()
        };
        let mut host = ReplayHost::new(vec![tree(PAGE)]);
        host.unpressable = vec![1, 4];
        let root = page(&mut host);
        let found = page_rows(&mut host, root, "Fix the build", true, budget).unwrap();
        assert!(found.capture.complete());
        assert_eq!(origins(&host, &found.rows), [Some(2)]);
        assert_eq!(found.texts.len(), 3);
        assert_eq!(found.texts[0].chain, ["AXGroup", "AXGroup+press"]);
        assert_eq!(
            found.texts[0].row,
            Some(PageRow {
                labels: Some(2),
                nodes: 4,
                skipped: 1,
                stop: "complete",
                matched: true
            })
        );
        assert!(found.texts[1].row.as_ref().is_some_and(|row| !row.matched));
        assert_eq!(found.texts[2].chain, ["AXGroup"]);
        assert_eq!(found.texts[2].row, None);

        // A title that is shared or blank reads nothing.
        let mut host = ReplayHost::new(vec![tree(PAGE)]);
        let root = page(&mut host);
        let reads = host.log.len();
        assert!(page_rows(&mut host, root, "Fix the build", false, budget).is_none());
        assert!(page_rows(&mut host, root, " ", true, budget).is_none());
        assert_eq!(host.log.len(), reads);

        // A page not read to its end says so; its rows prove nothing.
        let mut host = ReplayHost::new(vec![tree(PAGE)]);
        let root = page(&mut host);
        host.per_read = Duration::from_millis(500);
        let found = page_rows(&mut host, root, "Fix the build", true, budget).unwrap();
        assert!(!found.capture.complete());
    }
}
