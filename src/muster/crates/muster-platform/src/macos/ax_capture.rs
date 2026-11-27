//! Reads a capture from a live app (ADR 0343 D2): one bounded walk in
//! document order under a plan from Shared Rust. This file knows how to
//! read elements; which subtrees to read and what the result means are
//! decided in `muster_agent::ax_engine`.
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use core_foundation::base::CFType;
use muster_agent::ax_engine::capture::{self, Capture, Descent, Facts};
use muster_agent::ax_engine::plan::NODE_LIMIT;
use muster_agent::desktop_chat::{AxNode, AxTree};
use muster_agent::native_scan::ScanStop;

use super::ax::{self, Element};
use super::ax_port::Turn;

/// A capture and, per node, the element it was read from. The elements are
/// valid for this capture only (D4).
pub(super) struct Walked {
    pub capture: Capture,
    pub elements: Vec<Element>,
    /// The walk's own time, without its wait for a turn at the app.
    pub elapsed: Duration,
}

/// Every capture of this process gets its own epoch.
fn next_epoch() -> u64 {
    static EPOCH: AtomicU64 = AtomicU64::new(1);
    EPOCH.fetch_add(1, Ordering::Relaxed)
}

/// What a control walk reads of each node, in one request. It never reads
/// AXValue: a transcript's text and a draft are not needed to find controls.
const CONTROL_ATTRIBUTES: [&str; 8] = [
    "AXRole",
    "AXTitle",
    "AXDescription",
    "AXPlaceholderValue",
    "AXChildren",
    "AXEnabled",
    "AXFocused",
    "AXSubrole",
];

/// The node one batched read of `CONTROL_ATTRIBUTES` describes; `None`
/// when it has no role. An attribute the app left out is empty, and never
/// hides one that is present.
pub(super) fn control_node(values: &[Option<CFType>]) -> Option<(AxNode, Facts)> {
    let value = |i: usize| values.get(i).and_then(Option::as_ref);
    let text = |i: usize| value(i).and_then(ax::value_string).unwrap_or_default();
    let flag = |i: usize| value(i).and_then(ax::value_bool);
    let role = text(0);
    if role.is_empty() {
        return None;
    }
    let facts = Facts {
        enabled: flag(5),
        focused: flag(6),
        ..Default::default()
    };
    let node = AxNode {
        role,
        title: text(1),
        description: text(2),
        placeholder: text(3),
        subrole: text(7),
        enabled: facts.enabled.unwrap_or(false),
        ..Default::default()
    };
    Some((node, facts))
}

/// Walks below `root` reading control metadata, at most `NODE_LIMIT` nodes
/// and `budget` of its own time. A node that fails its read stops the walk:
/// its subtree may have held what the caller is looking for, so the capture
/// is not patched around it.
pub(super) fn controls(
    root: &Element,
    budget: Duration,
    descent: impl FnMut(&AxTree, usize) -> Descent,
) -> Walked {
    walk(
        root,
        budget,
        |element| {
            let values = element
                .try_attributes(&CONTROL_ATTRIBUTES)
                .map_err(|code| ScanStop::NodeRead(Some(code)))?;
            // A live element always has a role; one without is going away.
            let (node, facts) = control_node(&values).ok_or(ScanStop::NodeRead(None))?;
            Ok((node, facts, Ok(values.into_iter().nth(4).flatten())))
        },
        descent,
    )
}

/// What a frame walk reads of each node, in one request: enough to tell a
/// web area and the conversation it shows.
const FRAME_ATTRIBUTES: [&str; 5] = ["AXRole", "AXTitle", "AXURL", "AXChildren", "AXSubrole"];

/// Walks below the application reading what surrounds its conversations
/// (D2, the frame plan), at most `NODE_LIMIT` nodes and `ax::WALK_BUDGET`
/// of its own time.
///
/// A node that cannot be read is a node without a role and without
/// children here, as it was to the walk this replaces: the frame only has
/// to find web areas, and the control capture of the one it finds is the
/// strict one.
pub(super) fn frame(root: &Element, descent: impl FnMut(&AxTree, usize) -> Descent) -> Walked {
    walk(
        root,
        ax::WALK_BUDGET,
        |element| {
            let mut values = element.attributes(&FRAME_ATTRIBUTES);
            let text = |i: usize| {
                values
                    .get(i)
                    .and_then(Option::as_ref)
                    .and_then(ax::value_string)
                    .unwrap_or_default()
            };
            let node = AxNode {
                role: text(0),
                title: text(1),
                url: text(2),
                subrole: text(4),
                ..Default::default()
            };
            let children = values.get_mut(3).and_then(Option::take);
            Ok((node, Facts::default(), Ok(children)))
        },
        descent,
    )
}

/// A node as read: what the capture keeps of it, and its `AXChildren`
/// value or why that could not be read. The latter stops the walk only if
/// the plan enters the node.
type Read = capture::Read<CFType>;

/// What a walk of the app's shell reads of each node (see `shell`).
const SHELL_ATTRIBUTES: [&str; 8] = [
    "AXRole",
    "AXSubrole",
    "AXTitle",
    "AXDescription",
    "AXURL",
    "AXIdentifier",
    "AXDOMIdentifier",
    "AXChildren",
];

/// What a walk of a session list reads of each node: the shell's
/// attributes, a row's label texts and whether a choice is enabled.
const LIST_ATTRIBUTES: [&str; 10] = [
    "AXRole",
    "AXSubrole",
    "AXTitle",
    "AXDescription",
    "AXURL",
    "AXIdentifier",
    "AXDOMIdentifier",
    "AXChildren",
    "AXValue",
    "AXEnabled",
];

/// Reads `names`, which begin as `SHELL_ATTRIBUTES` does. An attribute the
/// app does not state is empty; a request the app did not answer, and
/// children it answered with an error, are not an empty node.
fn named(element: &Element, names: &[&str]) -> Result<Read, ScanStop> {
    let mut values = element
        .attributes_checked(names)
        .map_err(|code| ScanStop::NodeRead(Some(code)))?;
    let value = |i: usize| values.get(i).and_then(|v| v.as_ref().ok()?.as_ref());
    let text = |i: usize| value(i).and_then(ax::value_string);
    let role = text(0).unwrap_or_default();
    let title = text(2);
    let stated = text(8);
    let facts = Facts {
        enabled: value(9).and_then(ax::value_bool),
        unread_text: names.len() > 8
            && role == "AXStaticText"
            && title.is_none()
            && stated.is_none(),
        ..Default::default()
    };
    let node = AxNode {
        role,
        subrole: text(1).unwrap_or_default(),
        title: title.unwrap_or_default(),
        description: text(3).unwrap_or_default(),
        url: text(4).unwrap_or_default(),
        identifier: text(5)
            .filter(|id| !id.is_empty())
            .or_else(|| text(6))
            .unwrap_or_default(),
        value: stated.unwrap_or_default(),
        enabled: facts.enabled.unwrap_or(false),
        ..Default::default()
    };
    let children = match values.swap_remove(7) {
        Ok(Some(list)) if Element::is_list(&list) => Ok(Some(list)),
        Ok(Some(_)) => Err(ScanStop::NodeRead(None)),
        Ok(None) => Ok(None),
        Err(code) => Err(ScanStop::NodeRead(Some(code))),
    };
    Ok((node, facts, children))
}

/// Walks the app's shell looking for its session lists, under the plan of
/// `ax_engine::sidebar::Shell`. Never reads a value: a draft or a
/// transcript the plan enters is not copied.
pub(super) fn shell(root: &Element, descent: impl FnMut(&AxTree, usize) -> Descent) -> Walked {
    walk(
        root,
        ax::WALK_BUDGET,
        |element| named(element, &SHELL_ATTRIBUTES),
        descent,
    )
}

/// Walks one session list whole, with the texts its rows are named by.
pub(super) fn list(root: &Element) -> Walked {
    walk(
        root,
        ax::WALK_BUDGET,
        |element| named(element, &LIST_ATTRIBUTES),
        |_, _| Descent::Enter,
    )
}

/// A live app as the source of a walk: `read` reads a node and its
/// `AXChildren` value in one request, or says why the walk must stop.
struct Live<R> {
    turn: Turn,
    started: Instant,
    read: R,
}

impl<R: FnMut(&Element) -> Result<Read, ScanStop>> capture::Source for Live<R> {
    type Node = Element;
    type Children = CFType;

    fn pace(&mut self) -> Duration {
        self.turn.checkpoint();
        self.turn.walked(self.started)
    }
    fn key(&self, node: &Element) -> usize {
        node.cf_hash()
    }
    fn same(&self, a: &Element, b: &Element) -> bool {
        a == b
    }
    fn read(&mut self, node: &Element) -> Result<Read, ScanStop> {
        (self.read)(node)
    }
    fn expand(&mut self, children: CFType) -> Vec<Element> {
        Element::elements_of(&children)
    }
}

/// One bounded walk of a live app in document order: the loop itself is
/// `capture::walk`, the one the recordings replay through.
fn walk(
    root: &Element,
    budget: Duration,
    read: impl FnMut(&Element) -> Result<Read, ScanStop>,
    descent: impl FnMut(&AxTree, usize) -> Descent,
) -> Walked {
    let turn = Turn::take(root);
    let mut live = Live {
        turn,
        started: Instant::now(),
        read,
    };
    let capture::Walked { capture, nodes } = capture::walk(
        &mut live,
        root.clone(),
        next_epoch(),
        NODE_LIMIT,
        budget,
        descent,
    );
    Walked {
        capture,
        elements: nodes,
        elapsed: live.turn.walked(live.started),
    }
}
