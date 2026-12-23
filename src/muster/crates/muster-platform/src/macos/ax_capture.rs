//! Reads a capture from a live app (archived ADR 0343 D2): one bounded walk in
//! document order under a plan from Shared Rust. This file knows how to
//! read elements; which subtrees to read and what the result means are
//! decided in `muster_agent::ax_engine`.
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use core_foundation::base::CFType;
use muster_agent::ax_engine::capture::{self, Capture, Descent, Facts, NodeRef};
use muster_agent::ax_engine::failure::{AxFailure, Kind};
use muster_agent::ax_engine::host::{AxHost, Enabled, Reading};
use muster_agent::ax_engine::plan::capture_budget;
use muster_agent::desktop_chat::{AxNode, AxTree};
use muster_agent::native_scan::{ScanStop, ViewPlace};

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

/// The node one batched read of `Reading::Controls` describes; `None`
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
        identifier: text(8),
        enabled: facts.enabled.unwrap_or(false),
        ..Default::default()
    };
    Some((node, facts))
}

/// A node as read: what the capture keeps of it, and its `AXChildren`
/// value or why that could not be read. The latter stops the walk only if
/// the plan enters the node.
type Read = capture::Read<CFType>;

/// Reads `names`, which begin as `Reading::Shell` does and go on as
/// `Reading::List` and `Reading::Form` do. An attribute the app does not
/// state, or that the reading does not ask for, is empty; a request the
/// app did not answer, and children it answered with an error, are not an
/// empty node.
fn named(element: &Element, names: &[&str]) -> Result<Read, ScanStop> {
    let mut values = element
        .attributes_checked(names)
        .map_err(|code| ScanStop::NodeRead(Some(code)))?;
    let value = |i: usize| values.get(i).and_then(|v| v.as_ref().ok()?.as_ref());
    let text = |i: usize| value(i).and_then(ax::value_string);
    // A form is found by the texts of its nodes, so a form walk takes as a
    // label only what is text: a number, a checkbox's state or a scroll
    // bar's position, would be a label that no node carried before.
    let form = names.len() > 10;
    let label = |i: usize| {
        if form {
            value(i).and_then(ax::value_text)
        } else {
            text(i)
        }
    };
    let role = text(0).unwrap_or_default();
    let title = label(2);
    let stated = label(8);
    let facts = Facts {
        enabled: value(9).and_then(ax::value_bool),
        unread_text: names.len() > 8
            && role == "AXStaticText"
            && title.is_none()
            && stated.is_none(),
        collapsed: value(11).and_then(ax::value_bool) == Some(false),
        ..Default::default()
    };
    let node = AxNode {
        role,
        subrole: text(1).unwrap_or_default(),
        title: title.unwrap_or_default(),
        description: label(3).unwrap_or_default(),
        url: text(4).unwrap_or_default(),
        identifier: text(5)
            .filter(|id| !id.is_empty())
            .or_else(|| text(6))
            .unwrap_or_default(),
        value: stated.unwrap_or_default(),
        placeholder: text(10).unwrap_or_default(),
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

/// One node as a walk with `reading` reads it. How strict a reading is
/// belongs to it: `Frame` never stops a walk, the others stop at a node
/// that cannot be read.
fn read(reading: Reading, element: &Element) -> Result<Read, ScanStop> {
    match reading {
        Reading::Frame => {
            let mut values = element.attributes(reading.attributes());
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
        }
        Reading::Shell | Reading::List | Reading::Form => named(element, reading.attributes()),
        Reading::Controls => {
            let values = element
                .try_attributes(reading.attributes())
                .map_err(|code| ScanStop::NodeRead(Some(code)))?;
            // A live element always has a role; one without is going away.
            let (node, facts) = control_node(&values).ok_or(ScanStop::NodeRead(None))?;
            Ok((node, facts, Ok(values.into_iter().nth(4).flatten())))
        }
    }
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
    let (limit, budget) = capture_budget(budget);
    let capture::Walked { capture, nodes } = capture::walk(
        &mut live,
        root.clone(),
        next_epoch(),
        limit,
        budget,
        descent,
    );
    Walked {
        capture,
        elements: nodes,
        elapsed: live.turn.walked(live.started),
    }
}

/// How many captures a host keeps the elements of. A flow holds a frame or
/// a shell and the captures below it, a few at a time.
const HELD: usize = 8;

/// How many walks a host remembers the time of.
const WALKS: usize = 64;

/// A running app as the engine's host (archived ADR 0343 D8): each capture is one
/// walk of this file, and a node of a capture the host still holds can be
/// walked below or handed to an action.
pub(super) struct LiveHost {
    app: Element,
    /// Per held capture, oldest first: its epoch and its elements.
    held: Vec<(u64, Vec<Element>)>,
    /// Per capture of this host, its epoch and the walk's own time. Kept
    /// after the capture is released, for the traces that report it.
    walks: Vec<(u64, Duration)>,
}

impl LiveHost {
    /// `app` is where a capture without a root begins: the application,
    /// or the window an operation is bound to.
    pub fn new(app: Element) -> Self {
        Self {
            app,
            held: Vec::new(),
            walks: Vec::new(),
        }
    }

    /// The element `node` was read from, while the host holds its capture.
    /// The app may have destroyed it since; the next read of it says so.
    pub fn element(&self, node: NodeRef) -> Option<&Element> {
        self.held
            .iter()
            .find(|(epoch, _)| *epoch == node.epoch())
            .and_then(|(_, elements)| elements.get(node.index()))
    }

    /// The time the walk of `capture` took, without its wait for a turn
    /// at the app; zero for a capture of another host.
    pub fn elapsed_of(&self, capture: &Capture) -> Duration {
        self.elapsed(capture.epoch)
    }

    /// As `elapsed_of`, for a capture known by its epoch only.
    pub fn elapsed(&self, epoch: u64) -> Duration {
        self.walks
            .iter()
            .find(|(walk, _)| *walk == epoch)
            .map_or(Duration::ZERO, |(_, elapsed)| *elapsed)
    }
}

impl AxHost for LiveHost {
    fn capture(
        &mut self,
        root: Option<NodeRef>,
        reading: Reading,
        budget: Duration,
        descent: &mut dyn FnMut(&AxTree, usize) -> Descent,
    ) -> Result<Capture, AxFailure> {
        let root = match root {
            None => self.app.clone(),
            Some(node) => self
                .element(node)
                .ok_or(AxFailure::new(Kind::Stale, "capture"))?
                .clone(),
        };
        // An element the app has replaced fails its read: the capture
        // then holds nothing and says why in `stop`.
        let walked = walk(&root, budget, |element| read(reading, element), descent);
        if self.held.len() == HELD {
            self.held.remove(0);
        }
        if self.walks.len() == WALKS {
            self.walks.remove(0);
        }
        self.walks.push((walked.capture.epoch, walked.elapsed));
        self.held.push((walked.capture.epoch, walked.elements));
        Ok(walked.capture)
    }

    fn enabled(&mut self, node: NodeRef) -> Enabled {
        let Some(element) = self.element(node) else {
            return Enabled::Unstated;
        };
        match element.attribute_result("AXEnabled") {
            Ok(value) => ax::value_bool(&value).map_or(Enabled::Unstated, Enabled::Stated),
            Err(ax::INVALID_ELEMENT) => Enabled::Gone,
            Err(_) => Enabled::Unstated,
        }
    }

    fn places(&mut self, views: &[NodeRef]) -> Vec<ViewPlace> {
        // A view whose capture is gone has an element that answers
        // nothing: its window cannot be placed, and no view is chosen.
        let elements: Vec<Element> = views
            .iter()
            .filter_map(|&view| self.element(view).cloned())
            .collect();
        if elements.len() != views.len() {
            return vec![
                ViewPlace {
                    main_window: false,
                    window_rank: None,
                    minimized: false,
                };
                views.len()
            ];
        }
        super::native_app::view_places(&self.app, &elements)
    }

    fn pressable(&mut self, node: NodeRef) -> bool {
        self.element(node)
            .is_some_and(|element| element.has_action("AXPress"))
    }

    fn same(&mut self, a: NodeRef, b: NodeRef) -> bool {
        match (self.element(a), self.element(b)) {
            (Some(a), Some(b)) => a == b,
            _ => false,
        }
    }

    fn release(&mut self, capture: &Capture) {
        self.held.retain(|(epoch, _)| *epoch != capture.epoch);
    }
}
