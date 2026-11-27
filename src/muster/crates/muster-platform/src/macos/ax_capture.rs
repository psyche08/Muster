//! Reads a capture from a live app (ADR 0343 D2): one bounded walk in
//! document order under a plan from Shared Rust. This file knows how to
//! read elements; which subtrees to read and what the result means are
//! decided in `muster_agent::ax_engine`.
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use core_foundation::base::CFType;
use muster_agent::ax_engine::capture::{Builder, Capture, Descent, Facts};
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
    mut descent: impl FnMut(&AxTree, usize) -> Descent,
) -> Walked {
    let mut turn = Turn::take(root);
    let started = Instant::now();
    let mut builder = Builder::new(next_epoch(), NODE_LIMIT);
    let mut elements: Vec<Element> = Vec::new();
    let mut stack = vec![(root.clone(), None)];
    while let Some((element, parent)) = stack.pop() {
        if elements.len() >= NODE_LIMIT {
            builder.stop(ScanStop::NodeLimit);
            break;
        }
        turn.checkpoint();
        if turn.walked(started) >= budget {
            builder.stop(ScanStop::TimeLimit);
            break;
        }
        if elements.contains(&element) {
            continue;
        }
        let values = match element.try_attributes(&CONTROL_ATTRIBUTES) {
            Ok(values) => values,
            Err(code) => {
                builder.stop(ScanStop::NodeRead(Some(code)));
                break;
            }
        };
        let Some((node, facts)) = control_node(&values) else {
            // A live element always has a role; one without is going away.
            builder.stop(ScanStop::NodeRead(None));
            break;
        };
        let Some(index) = builder.push(parent, node, facts) else {
            break;
        };
        elements.push(element);
        match descent(builder.tree(), index) {
            Descent::Keep => builder.keep(index),
            Descent::Enter => {
                if let Some(children) = values[4].as_ref() {
                    stack.extend(
                        Element::elements_of(children)
                            .into_iter()
                            .rev()
                            .map(|child| (child, Some(index))),
                    );
                }
            }
        }
    }
    Walked {
        capture: builder.finish(),
        elements,
        elapsed: turn.walked(started),
    }
}
