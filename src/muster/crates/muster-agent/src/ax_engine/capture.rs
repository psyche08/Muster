//! One capture format for every Accessibility read (archived ADR 0343 D2).
//!
//! A capture is a bounded copy of part of an app's element tree, taken in
//! one walk, with the reason the walk stopped early when it did. Every
//! decision is made on a capture; a capture that stopped early proves
//! nothing about what it did not reach, so its resolvers refuse.
//!
//! `AxNode` is also built by the Windows adapter and is left as it is. The
//! facts only this engine reads sit beside it, one entry per node.
use std::collections::HashMap;
use std::time::Duration;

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
    /// AXExpanded stated as false: a disclosure that is closed. Only a
    /// form walk asks.
    pub collapsed: bool,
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

    /// The capture this node belongs to.
    pub fn epoch(self) -> u64 {
        self.epoch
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

/// What a walk reads from: a live app, or a recording standing in for it.
/// The walk itself (`walk`) is the same for both, so what the recordings
/// prove about order, limits and failures holds for the app.
pub trait Source {
    /// A handle to one element.
    type Node: Clone;
    /// A node's children as read with it, not yet made into handles: most
    /// nodes a plan keeps have children nobody needs.
    type Children;

    /// Called before each node. May wait for the walk's turn at the app,
    /// and returns the walk's own time so far, without such waits.
    fn pace(&mut self) -> Duration;
    /// Equal handles have equal keys.
    fn key(&self, node: &Self::Node) -> usize;
    fn same(&self, a: &Self::Node, b: &Self::Node) -> bool;
    /// Reads one node, or says why the walk cannot go on.
    fn read(&mut self, node: &Self::Node) -> Result<Read<Self::Children>, ScanStop>;
    fn expand(&mut self, children: Self::Children) -> Vec<Self::Node>;
}

/// A node as read: what the capture keeps of it, and its children or why
/// they could not be read. The latter stops the walk only if the plan
/// enters the node.
pub type Read<C> = (AxNode, Facts, Result<Option<C>, ScanStop>);

/// A capture and, per node, the handle it was read from. The handles are
/// valid for this capture only (D4).
pub struct Walked<N> {
    pub capture: Capture,
    pub nodes: Vec<N>,
}

/// One bounded walk below `root` in document order: parents before
/// children, siblings in the order the app lists them. `descent` is asked
/// about each node once it is in the capture. The walk reads at most
/// `limit` nodes within `budget` of its own time, and reads an element
/// that is listed twice once.
pub fn walk<S: Source>(
    source: &mut S,
    root: S::Node,
    epoch: u64,
    limit: usize,
    budget: Duration,
    mut descent: impl FnMut(&AxTree, usize) -> Descent,
) -> Walked<S::Node> {
    let mut builder = Builder::new(epoch, limit);
    let mut nodes: Vec<S::Node> = Vec::new();
    // Nodes already read, by key: an app may list one element under two
    // parents, and a capture is a tree.
    let mut seen: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut stack = vec![(root, None)];
    while let Some((node, parent)) = stack.pop() {
        if nodes.len() >= limit {
            builder.stop(ScanStop::NodeLimit);
            break;
        }
        if source.pace() >= budget {
            builder.stop(ScanStop::TimeLimit);
            break;
        }
        let key = source.key(&node);
        if seen
            .get(&key)
            .is_some_and(|same| same.iter().any(|&at| source.same(&nodes[at], &node)))
        {
            continue;
        }
        let (read, mut facts, children) = match source.read(&node) {
            Ok(read) => read,
            Err(stop) => {
                builder.stop(stop);
                break;
            }
        };
        // Only a recording states this: it has nothing below such a node.
        let kept_at_source = std::mem::take(&mut facts.kept);
        let Some(index) = builder.push(parent, read, facts) else {
            break;
        };
        seen.entry(key).or_default().push(index);
        nodes.push(node);
        match descent(builder.tree(), index) {
            Descent::Keep => builder.keep(index),
            Descent::Enter if kept_at_source => builder.keep(index),
            Descent::Enter => match children {
                Ok(Some(children)) => stack.extend(
                    source
                        .expand(children)
                        .into_iter()
                        .rev()
                        .map(|child| (child, Some(index))),
                ),
                Ok(None) => {}
                // What lies below a node the plan enters is unknown.
                Err(stop) => {
                    builder.stop(stop);
                    break;
                }
            },
        }
    }
    Walked {
        capture: builder.finish(),
        nodes,
    }
}

/// A capture read as an app.
struct Recorded<'a>(&'a Capture);

impl Source for Recorded<'_> {
    type Node = usize;
    type Children = Vec<usize>;

    fn pace(&mut self) -> Duration {
        Duration::ZERO
    }
    fn key(&self, node: &usize) -> usize {
        *node
    }
    fn same(&self, a: &usize, b: &usize) -> bool {
        a == b
    }
    fn read(&mut self, at: &usize) -> Result<Read<Vec<usize>>, ScanStop> {
        let node = self.0.tree.nodes.get(*at).ok_or(ScanStop::NodeRead(None))?;
        let facts = self.0.facts.get(*at).copied().unwrap_or_default();
        Ok((node.clone(), facts, Ok(Some(node.children.clone()))))
    }
    fn expand(&mut self, children: Vec<usize>) -> Vec<usize> {
        children
    }
}

/// Walks `source` below `root` as the platform walks an app, up to `limit`
/// nodes. Returns the capture and, per node, its index in `source`.
///
/// This is how a recording stands in for the app in tests, so the plans and
/// resolvers that run in production are the ones the recordings exercise.
pub fn replay(
    source: &Capture,
    root: usize,
    limit: usize,
    epoch: u64,
    descent: impl FnMut(&AxTree, usize) -> Descent,
) -> (Capture, Vec<usize>) {
    let Walked { mut capture, nodes } = walk(
        &mut Recorded(source),
        root,
        epoch,
        limit,
        Duration::MAX,
        descent,
    );
    // A recording that stopped early proves no more replayed than it did.
    if let Some(stop) = source.stop {
        if capture.stop.is_none() {
            capture.stop = Some(stop);
        }
        capture.tree.complete = false;
    }
    (capture, nodes)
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

    /// An app scripted from `DUMP`: handles are distinct values that can
    /// name the same element, reads can fail, and each read takes time.
    struct Script {
        tree: AxTree,
        /// Nodes whose read fails, with the status.
        unreadable: Vec<(usize, i32)>,
        /// Nodes whose children the app answers with an error.
        childless: Vec<(usize, i32)>,
        /// A node listed a second time, under another parent.
        also_under: Option<(usize, usize)>,
        per_read: Duration,
        clock: Duration,
        reads: Vec<usize>,
        expanded: Vec<usize>,
    }

    /// (element, the handle's own serial): two handles to one element.
    type Handle = (usize, usize);

    impl Script {
        fn new() -> Self {
            Self {
                tree: tree(DUMP),
                unreadable: Vec::new(),
                childless: Vec::new(),
                also_under: None,
                per_read: Duration::ZERO,
                clock: Duration::ZERO,
                reads: Vec::new(),
                expanded: Vec::new(),
            }
        }

        fn run(&mut self, limit: usize, budget: Duration, keep: &[usize]) -> Walked<Handle> {
            let titles: Vec<String> = keep
                .iter()
                .map(|&at| self.tree.nodes[at].title.clone())
                .collect();
            walk(self, (0, 0), 7, limit, budget, |tree, index| {
                let title = &tree.nodes[index].title;
                if !title.is_empty() && titles.contains(title) {
                    Descent::Keep
                } else {
                    Descent::Enter
                }
            })
        }
    }

    impl Source for Script {
        type Node = Handle;
        type Children = (usize, Vec<usize>);

        fn pace(&mut self) -> Duration {
            self.clock
        }
        fn key(&self, node: &Handle) -> usize {
            node.0 % 3
        }
        fn same(&self, a: &Handle, b: &Handle) -> bool {
            a.0 == b.0
        }
        fn read(&mut self, node: &Handle) -> Result<Read<Self::Children>, ScanStop> {
            self.clock += self.per_read;
            self.reads.push(node.0);
            if let Some((_, code)) = self.unreadable.iter().find(|(at, _)| *at == node.0) {
                return Err(ScanStop::NodeRead(Some(*code)));
            }
            let read = self.tree.nodes[node.0].clone();
            let mut children = read.children.clone();
            if let Some((child, _)) = self.also_under.filter(|(_, parent)| *parent == node.0) {
                children.push(child);
            }
            let children = match self.childless.iter().find(|(at, _)| *at == node.0) {
                Some((_, code)) => Err(ScanStop::NodeRead(Some(*code))),
                None if children.is_empty() => Ok(None),
                None => Ok(Some((node.0, children))),
            };
            Ok((read, Facts::default(), children))
        }
        fn expand(&mut self, (parent, children): Self::Children) -> Vec<Handle> {
            self.expanded.push(parent);
            children
                .into_iter()
                .map(|child| (child, parent * 100 + child))
                .collect()
        }
    }

    const NO_LIMIT: Duration = Duration::MAX;

    #[test]
    fn a_walk_reads_in_document_order_and_keeps_each_handle_beside_its_node() {
        let mut app = Script::new();
        let walked = app.run(100, NO_LIMIT, &[]);
        assert!(walked.capture.complete());
        assert_eq!(app.reads, (0..8).collect::<Vec<_>>());
        assert_eq!(walked.capture.tree.nodes, tree(DUMP).nodes);
        // Handle i is the element node i was read from.
        for (index, handle) in walked.nodes.iter().enumerate() {
            assert_eq!(handle.0, index);
        }
        assert_eq!(walked.capture.epoch, 7);
    }

    #[test]
    fn the_children_of_a_kept_node_are_never_made_into_handles() {
        let mut app = Script::new();
        // "Chat messages" is node 2 with two children.
        let walked = app.run(100, NO_LIMIT, &[2]);
        assert!(walked.capture.complete());
        assert_eq!(app.reads, [0, 1, 2, 5, 6, 7]);
        assert!(!app.expanded.contains(&2));
        assert!(walked.capture.facts[2].kept);
        let elements: Vec<usize> = walked.nodes.iter().map(|h| h.0).collect();
        assert_eq!(elements, [0, 1, 2, 5, 6, 7]);
        assert_eq!(walked.capture.tree.nodes[3].title, "Prompt");
    }

    #[test]
    fn a_node_that_cannot_be_read_stops_the_walk_with_its_status() {
        let mut app = Script::new();
        app.unreadable.push((5, -25202));
        let walked = app.run(100, NO_LIMIT, &[]);
        assert_eq!(walked.capture.stop, Some(ScanStop::NodeRead(Some(-25202))));
        // What was read before it stands; nothing after it is read.
        assert_eq!(app.reads, [0, 1, 2, 3, 4, 5]);
        assert_eq!(walked.nodes.len(), 5);
        assert_eq!(walked.capture.tree.nodes.len(), 5);
    }

    #[test]
    fn unreadable_children_stop_the_walk_only_under_a_node_the_plan_enters() {
        let mut app = Script::new();
        app.childless.push((2, -25204));
        let walked = app.run(100, NO_LIMIT, &[2]);
        assert!(walked.capture.complete(), "{:?}", walked.capture.stop);
        assert_eq!(walked.nodes.len(), 6);

        let mut app = Script::new();
        app.childless.push((2, -25204));
        let walked = app.run(100, NO_LIMIT, &[]);
        assert_eq!(walked.capture.stop, Some(ScanStop::NodeRead(Some(-25204))));
        // The node itself is in the capture; its siblings were not reached.
        assert_eq!(walked.nodes.len(), 3);
    }

    #[test]
    fn an_element_listed_twice_is_read_once() {
        let mut app = Script::new();
        // The prompt (5) is also listed under the complementary landmark (6),
        // through a different handle that shares its key with other nodes.
        app.also_under = Some((5, 6));
        let walked = app.run(100, NO_LIMIT, &[]);
        assert!(walked.capture.complete());
        assert_eq!(app.reads, (0..8).collect::<Vec<_>>());
        assert_eq!(walked.capture.tree.nodes[5].parent, Some(1));
        assert_eq!(walked.capture.tree.nodes[6].children, [7]);
    }

    #[test]
    fn the_time_budget_counts_the_walks_own_time_and_stops_it() {
        let mut app = Script::new();
        app.per_read = Duration::from_millis(10);
        let walked = app.run(100, Duration::from_millis(30), &[]);
        assert_eq!(walked.capture.stop, Some(ScanStop::TimeLimit));
        assert_eq!(app.reads, [0, 1, 2]);
        assert_eq!(walked.nodes.len(), 3);
        // Enough time for every node is a complete walk.
        let mut app = Script::new();
        app.per_read = Duration::from_millis(10);
        assert!(
            app.run(100, Duration::from_millis(81), &[])
                .capture
                .complete()
        );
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
