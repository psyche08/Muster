//! One capture format for every Accessibility read (ADR 0343 D2).
//!
//! A capture is a bounded copy of part of an app's element tree, taken in
//! one walk, with the reason the walk stopped early when it did. Every
//! decision is made on a capture; a capture that stopped early proves
//! nothing about what it did not reach, so its resolvers refuse.
//!
//! `AxNode` is also built by the Windows adapter and is left as it is. The
//! facts only this engine reads sit beside it, one entry per node.
use crate::desktop_chat::{AxNode, AxTree};
use crate::native_scan::ScanStop;

/// What a plan says about a node the walk has just read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Descent {
    /// Read its children.
    Enter,
    /// Keep the node, read nothing below it.
    Keep,
}

/// What a walk reads of a node beyond `AxNode`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    /// AXEnabled as the app stated it; `None` when it stated nothing.
    /// `AxNode::enabled` folds that into a default and cannot tell.
    pub enabled: Option<bool>,
    /// AXFocused as the app stated it.
    pub focused: Option<bool>,
    /// The plan kept this node without reading below it.
    pub kept: bool,
    /// The element answered "invalid" when it was read again after the
    /// walk: the app destroyed it. It can be pressed no longer.
    pub gone: bool,
    /// A static text whose text the app did not state: neither a value nor
    /// a title could be read. It is not an empty label.
    pub unread_text: bool,
}

/// A node of one capture. It names nothing in any other capture (D4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeRef {
    epoch: u64,
    index: usize,
}

impl NodeRef {
    pub fn index(self) -> usize {
        self.index
    }
}

/// A bounded copy of a subtree in document order: parents precede their
/// children and node 0 is the root the walk started from.
#[derive(Clone, Debug)]
pub struct Capture {
    pub tree: AxTree,
    /// One entry per node of `tree`.
    pub facts: Vec<Facts>,
    /// Why the walk stopped before covering its plan; `None` when it did
    /// not.
    pub stop: Option<ScanStop>,
    /// Distinguishes this capture from every other one of its port.
    pub epoch: u64,
}

impl Capture {
    /// A recording used as a capture: complete, with nothing stated beyond
    /// the tree itself.
    pub fn recorded(tree: AxTree, epoch: u64) -> Self {
        let stop = (!tree.complete).then_some(ScanStop::NodeLimit);
        Self {
            facts: vec![Facts::default(); tree.nodes.len()],
            tree,
            stop,
            epoch,
        }
    }

    pub fn complete(&self) -> bool {
        self.stop.is_none()
    }

    pub fn node_ref(&self, index: usize) -> Option<NodeRef> {
        (index < self.tree.nodes.len()).then_some(NodeRef {
            epoch: self.epoch,
            index,
        })
    }

    /// The node `node` names, when it names one of this capture.
    pub fn node(&self, node: NodeRef) -> Option<&AxNode> {
        (node.epoch == self.epoch)
            .then(|| self.tree.nodes.get(node.index))
            .flatten()
    }
}

/// Assembles a capture node by node. The platform's walk and the replay of
/// a recording both build through this, so they cannot disagree on shape.
pub struct Builder {
    capture: Capture,
    limit: usize,
}

impl Builder {
    pub fn new(epoch: u64, limit: usize) -> Self {
        Self {
            capture: Capture {
                tree: AxTree {
                    nodes: Vec::new(),
                    complete: true,
                },
                facts: Vec::new(),
                stop: None,
                epoch,
            },
            limit,
        }
    }

    pub fn tree(&self) -> &AxTree {
        &self.capture.tree
    }

    /// Adds `node` below `parent`, which must already be in the capture,
    /// and returns its index. `None` once the walk has stopped or the node
    /// ceiling is reached, which stops it.
    pub fn push(&mut self, parent: Option<usize>, mut node: AxNode, facts: Facts) -> Option<usize> {
        if self.capture.stop.is_some() {
            return None;
        }
        let index = self.capture.tree.nodes.len();
        if index >= self.limit {
            self.stop(ScanStop::NodeLimit);
            return None;
        }
        if parent.is_some_and(|p| p >= index) || (parent.is_none() && index != 0) {
            // Not a tree in document order: nothing can be decided on it.
            self.stop(ScanStop::NodeRead(None));
            return None;
        }
        node.parent = parent;
        node.children.clear();
        if let Some(parent) = parent {
            self.capture.tree.nodes[parent].children.push(index);
        }
        self.capture.tree.nodes.push(node);
        self.capture.facts.push(facts);
        Some(index)
    }

    /// Records that the plan kept `index` without reading below it.
    pub fn keep(&mut self, index: usize) {
        if let Some(facts) = self.capture.facts.get_mut(index) {
            facts.kept = true;
        }
    }

    /// Ends the walk early. The first reason stands.
    pub fn stop(&mut self, stop: ScanStop) {
        if self.capture.stop.is_none() {
            self.capture.stop = Some(stop);
        }
        self.capture.tree.complete = false;
    }

    pub fn stopped(&self) -> bool {
        self.capture.stop.is_some()
    }

    pub fn finish(self) -> Capture {
        self.capture
    }
}

/// Walks `source` below `root` as the platform walks an app: in document
/// order, asking `descent` about each node once it is in the capture, up to
/// `limit` nodes. Returns the capture and, per node, its index in `source`.
///
/// This is how a recording stands in for the app in tests, so the plans and
/// resolvers that run in production are the ones the recordings exercise.
pub fn replay(
    source: &Capture,
    root: usize,
    limit: usize,
    epoch: u64,
    mut descent: impl FnMut(&AxTree, usize) -> Descent,
) -> (Capture, Vec<usize>) {
    let mut builder = Builder::new(epoch, limit);
    let mut origin = Vec::new();
    let mut stack = vec![(root, None)];
    while let Some((at, parent)) = stack.pop() {
        let Some(node) = source.tree.nodes.get(at) else {
            builder.stop(ScanStop::NodeRead(None));
            break;
        };
        let facts = source.facts.get(at).copied().unwrap_or_default();
        let Some(index) = builder.push(
            parent,
            node.clone(),
            Facts {
                kept: false,
                ..facts
            },
        ) else {
            break;
        };
        origin.push(at);
        match descent(builder.tree(), index) {
            Descent::Keep => builder.keep(index),
            // A node the recording itself kept has nothing below it there.
            Descent::Enter if facts.kept => builder.keep(index),
            Descent::Enter => stack.extend(node.children.iter().rev().map(|&c| (c, Some(index)))),
        }
    }
    // A recording that stopped early proves no more replayed than it did.
    if let Some(stop) = source.stop {
        builder.stop(stop);
    }
    (builder.finish(), origin)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_chat::tests::tree;

    const DUMP: &str = r#"
AXWebArea title="Session"
  AXGroup/AXLandmarkMain
    AXGroup/AXApplicationGroup title="Chat messages"
      AXStaticText value="one"
      AXStaticText value="two"
    AXTextArea title="Prompt"
  AXGroup/AXLandmarkComplementary
    AXButton title="Open"
"#;

    fn source() -> Capture {
        Capture::recorded(tree(DUMP), 1)
    }

    #[test]
    fn a_replay_keeps_document_order_and_maps_back_to_the_recording() {
        let (capture, origin) = replay(&source(), 0, 100, 2, |_, _| Descent::Enter);
        assert!(capture.complete() && capture.tree.complete);
        assert_eq!(origin, (0..8).collect::<Vec<_>>());
        assert_eq!(capture.tree.nodes, source().tree.nodes);
        assert_eq!(capture.facts.len(), 8);
    }

    #[test]
    fn a_kept_node_is_recorded_and_nothing_below_it_is_read() {
        let (capture, origin) = replay(&source(), 0, 100, 2, |tree, i| {
            if tree.nodes[i].subrole == "AXApplicationGroup" {
                Descent::Keep
            } else {
                Descent::Enter
            }
        });
        assert!(capture.complete());
        assert_eq!(origin, [0, 1, 2, 5, 6, 7]);
        assert!(capture.facts[2].kept);
        assert!(capture.tree.nodes[2].children.is_empty());
        assert_eq!(capture.tree.nodes[1].children, [2, 3]);
        assert_eq!(capture.tree.nodes[3].parent, Some(1));
        assert_eq!(capture.tree.nodes[3].title, "Prompt");
        assert_eq!(capture.facts.iter().filter(|f| f.kept).count(), 1);
    }

    #[test]
    fn a_subtree_replays_from_its_own_root() {
        let (capture, origin) = replay(&source(), 6, 100, 2, |_, _| Descent::Enter);
        assert_eq!(origin, [6, 7]);
        assert_eq!(capture.tree.nodes[0].parent, None);
        assert_eq!(capture.tree.nodes[1].parent, Some(0));
    }

    #[test]
    fn the_node_ceiling_stops_the_walk_and_says_so() {
        let (capture, origin) = replay(&source(), 0, 3, 2, |_, _| Descent::Enter);
        assert_eq!(capture.stop, Some(ScanStop::NodeLimit));
        assert!(!capture.complete() && !capture.tree.complete);
        assert_eq!(origin.len(), 3);
        // Exactly at the ceiling with nothing left to read is complete.
        let (capture, _) = replay(&source(), 6, 2, 2, |_, _| Descent::Enter);
        assert!(capture.complete());
    }

    #[test]
    fn a_recording_that_stopped_early_replays_as_stopped() {
        let mut stopped = source();
        stopped.stop = Some(ScanStop::TimeLimit);
        let (capture, _) = replay(&stopped, 6, 100, 2, |_, _| Descent::Enter);
        assert_eq!(capture.stop, Some(ScanStop::TimeLimit));
        let (capture, _) = replay(&source(), 99, 100, 2, |_, _| Descent::Enter);
        assert_eq!(capture.stop, Some(ScanStop::NodeRead(None)));
    }

    #[test]
    fn a_node_reference_names_one_capture_only() {
        let (first, _) = replay(&source(), 0, 100, 2, |_, _| Descent::Enter);
        let (second, _) = replay(&source(), 0, 100, 3, |_, _| Descent::Enter);
        let prompt = first.node_ref(5).unwrap();
        assert_eq!(first.node(prompt).unwrap().title, "Prompt");
        assert_eq!(prompt.index(), 5);
        assert!(second.node(prompt).is_none());
        assert!(first.node_ref(8).is_none());
    }

    #[test]
    fn a_builder_refuses_a_node_out_of_document_order() {
        let mut builder = Builder::new(1, 10);
        assert_eq!(
            builder.push(None, AxNode::default(), Facts::default()),
            Some(0)
        );
        assert_eq!(
            builder.push(Some(3), AxNode::default(), Facts::default()),
            None
        );
        assert!(builder.stopped());
        assert_eq!(
            builder.push(Some(0), AxNode::default(), Facts::default()),
            None
        );
        assert_eq!(builder.finish().stop, Some(ScanStop::NodeRead(None)));
    }
}
