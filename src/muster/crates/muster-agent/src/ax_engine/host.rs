//! The engine's view of a running app (archived ADR 0343 D8): the reading half.
//!
//! A flow in Shared Rust asks its host for captures and decides on them.
//! The platform adapter answers from the live app; `replay::ReplayHost`
//! answers from recordings, with a script of changes and injected faults,
//! so the same flow runs in unit tests on any system. The acting half
//! (arm, fire, nudge) joins this trait with the state machines that use it.
use std::time::Duration;

use crate::ax_engine::capture::{Capture, Descent, NodeRef};
use crate::ax_engine::failure::AxFailure;
use crate::desktop_chat::{AxNode, AxTree};
use crate::native_scan::ViewPlace;

/// Whether a control is enabled, read again after the walk that found it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Enabled {
    Stated(bool),
    /// The app did not say, or the node's capture is no longer held.
    Unstated,
    /// The app destroyed the control since the walk: it presses nothing.
    Gone,
}

/// Which attributes a walk reads of each node. A walk reads no more than
/// its purpose needs. `List` and `Form` read a value: a session list may
/// be read with `List`, never a subtree that can hold a draft or a
/// transcript; `Form` is for the one walk that must read a conversation's
/// texts, the look for a question form while a question is answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reading {
    /// Role, subrole, title and URL: enough to tell a web area and the
    /// conversation it shows. The one reading that never stops at a node:
    /// one that cannot be read is a node without a role and without
    /// children. A frame only finds web areas, and the capture of the one
    /// it finds is strict.
    Frame,
    /// What names a part of the app's shell: `Frame`, the description and
    /// the identifier.
    Shell,
    /// `Shell`, a row's label texts and whether a choice is enabled.
    List,
    /// What finds a control: role, subrole, title, description,
    /// placeholder and the enabled state.
    Controls,
    /// What finds a question form: `List`, the placeholder a composer may
    /// be told by, and whether a disclosure is collapsed. A form is found
    /// by its prompt and option texts, which an app states as values, so
    /// this reads the texts of the conversation it walks. Nothing of it is
    /// kept after the answer, and none of it enters a log or the
    /// diagnostic ring.
    Form,
}

impl Reading {
    /// The attributes a live walk with this reading asks for, in one
    /// request per node. The adapter reads the answers by position, so the
    /// order is part of the contract; `of` keeps exactly what these name.
    pub fn attributes(self) -> &'static [&'static str] {
        match self {
            Self::Frame => &["AXRole", "AXTitle", "AXURL", "AXChildren", "AXSubrole"],
            Self::Shell => &[
                "AXRole",
                "AXSubrole",
                "AXTitle",
                "AXDescription",
                "AXURL",
                "AXIdentifier",
                "AXDOMIdentifier",
                "AXChildren",
            ],
            // `Shell`, then the two names only a list is read for.
            Self::List => &[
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
            ],
            // `List`, then what only a form is read for.
            Self::Form => &[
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
                "AXPlaceholderValue",
                "AXExpanded",
            ],
            Self::Controls => &[
                "AXRole",
                "AXTitle",
                "AXDescription",
                "AXPlaceholderValue",
                "AXChildren",
                "AXEnabled",
                "AXFocused",
                "AXSubrole",
                "AXIdentifier",
            ],
        }
    }

    /// `node`, a fully recorded node, as a walk with this reading sees it.
    pub fn of(self, node: &AxNode) -> AxNode {
        let mut seen = AxNode {
            role: node.role.clone(),
            subrole: node.subrole.clone(),
            title: node.title.clone(),
            ..Default::default()
        };
        match self {
            Self::Frame => seen.url.clone_from(&node.url),
            Self::Shell | Self::List | Self::Form => {
                seen.url.clone_from(&node.url);
                seen.description.clone_from(&node.description);
                seen.identifier.clone_from(&node.identifier);
                if self != Self::Shell {
                    seen.value.clone_from(&node.value);
                    seen.enabled = node.enabled;
                }
                if self == Self::Form {
                    seen.placeholder.clone_from(&node.placeholder);
                }
            }
            Self::Controls => {
                seen.identifier.clone_from(&node.identifier);
                seen.description.clone_from(&node.description);
                seen.placeholder.clone_from(&node.placeholder);
                seen.enabled = node.enabled;
            }
        }
        seen
    }
}

pub trait AxHost {
    /// One bounded walk in document order below `root`, a node of an
    /// earlier capture of this host, or below the application.
    ///
    /// A walk that stopped early is a capture with its `stop` set. A root
    /// the app has destroyed since fails its read as any node does. The
    /// call fails only when `root` names a node of a capture the host no
    /// longer holds, or of an app state the host knows is gone.
    fn capture(
        &mut self,
        root: Option<NodeRef>,
        reading: Reading,
        budget: Duration,
        descent: &mut dyn FnMut(&AxTree, usize) -> Descent,
    ) -> Result<Capture, AxFailure>;

    /// One read of whether `node` is enabled now. Electron rebuilds a
    /// composer's controls around a write, so the state a press depends
    /// on is read again once the walk is over.
    fn enabled(&mut self, node: NodeRef) -> Enabled;

    /// Where the window of each of `views` sits among the app's windows,
    /// in the order given. Facts only; `native_scan::choose_view` decides.
    fn places(&mut self, views: &[NodeRef]) -> Vec<ViewPlace>;

    /// Whether the app says `node` can be pressed. A capture does not say
    /// it, so a flow asks about the few nodes it would press; a node whose
    /// capture the host no longer holds cannot be.
    fn pressable(&mut self, node: NodeRef) -> bool;

    /// Whether two nodes, of one capture or of two, are the same element
    /// of the app: areas that overlap list one row twice.
    fn same(&mut self, a: NodeRef, b: NodeRef) -> bool;

    /// The flow keeps no node of `capture`. A host holds the elements of a
    /// few captures only, so a flow that reads many gives back those it
    /// found nothing in; their nodes are stale afterwards.
    fn release(&mut self, capture: &Capture);
}

#[cfg(test)]
pub mod replay {
    use std::collections::HashMap;

    use super::*;
    use crate::ax_engine::capture::{Facts, Read, Source, Walked, walk};
    use crate::ax_engine::failure::Kind;
    use crate::ax_engine::plan::NODE_LIMIT;
    use crate::native_scan::ScanStop;

    /// Something the app does wrong during one capture. Captures are
    /// counted from 1; nodes are indices of the scene's recording.
    #[derive(Clone, Copy, Debug)]
    pub enum Fault {
        /// The node cannot be read.
        Read {
            capture: u64,
            node: usize,
            code: i32,
        },
        /// The node is read, its children are answered with an error.
        Children {
            capture: u64,
            node: usize,
            code: i32,
        },
    }

    /// An app played back from recordings: a list of scenes, the app's
    /// whole tree at successive moments.
    ///
    /// Stricter than a live app in one respect: every element is replaced
    /// when the scene changes, so a node of an earlier scene is stale.
    pub struct ReplayHost {
        scenes: Vec<AxTree>,
        scene: usize,
        faults: Vec<Fault>,
        /// The time each node read takes.
        pub per_read: Duration,
        captures: u64,
        /// Per capture: its scene, and the recording's node for each of
        /// its nodes.
        origins: HashMap<u64, (usize, Vec<usize>)>,
        /// Per capture: its reading and the recording's node it began at.
        pub log: Vec<(Reading, usize)>,
        /// Recording nodes the app destroys right after any walk.
        pub gone: Vec<usize>,
        /// Window facts per recording node of a view; a view not named
        /// sits in a window that cannot be placed.
        pub places: HashMap<usize, ViewPlace>,
        /// Recording nodes the app does not offer a press on. A recording
        /// does not state actions, so every other node can be pressed.
        pub unpressable: Vec<usize>,
        /// How many captures the host holds the nodes of; the oldest is
        /// given up first. Unbounded unless a test sets it.
        pub hold: usize,
    }

    impl ReplayHost {
        pub fn new(scenes: Vec<AxTree>) -> Self {
            assert!(!scenes.is_empty());
            Self {
                scenes,
                scene: 0,
                faults: Vec::new(),
                per_read: Duration::ZERO,
                captures: 0,
                origins: HashMap::new(),
                log: Vec::new(),
                gone: Vec::new(),
                places: HashMap::new(),
                unpressable: Vec::new(),
                hold: usize::MAX,
            }
        }

        pub fn fault(&mut self, fault: Fault) {
            self.faults.push(fault);
        }

        /// The app changes to its next scene; the last one stays.
        pub fn advance(&mut self) {
            self.scene = (self.scene + 1).min(self.scenes.len() - 1);
        }

        /// The recording's node that node `index` of `capture` was read
        /// from.
        pub fn origin(&self, capture: &Capture, index: usize) -> Option<usize> {
            self.origins
                .get(&capture.epoch)
                .and_then(|(_, origin)| origin.get(index).copied())
        }

        /// The scene and the recording's node `node` was read from, while
        /// its capture is held.
        fn source(&self, node: NodeRef) -> Option<(usize, usize)> {
            let (scene, origin) = self.origins.get(&node.epoch())?;
            Some((*scene, *origin.get(node.index())?))
        }

        /// The recording's node `node` was read from.
        pub fn origin_of(&self, node: NodeRef) -> Option<usize> {
            self.source(node).map(|(_, at)| at)
        }
    }

    struct Scene<'a> {
        tree: &'a AxTree,
        reading: Reading,
        faults: &'a [Fault],
        capture: u64,
        per_read: Duration,
        clock: Duration,
    }

    impl Source for Scene<'_> {
        type Node = usize;
        type Children = Vec<usize>;

        fn pace(&mut self) -> Duration {
            self.clock
        }
        fn key(&self, node: &usize) -> usize {
            *node
        }
        fn same(&self, a: &usize, b: &usize) -> bool {
            a == b
        }
        fn read(&mut self, node: &usize) -> Result<Read<Vec<usize>>, ScanStop> {
            self.clock += self.per_read;
            let (capture, at) = (self.capture, *node);
            // A frame reads what it can and goes on (`Reading::Frame`).
            let lenient = self.reading == Reading::Frame;
            let mut children = Ok(None);
            for fault in self.faults {
                match *fault {
                    Fault::Read {
                        capture: c,
                        node: n,
                        code,
                    } if c == capture && n == at => {
                        if lenient {
                            return Ok((AxNode::default(), Facts::default(), Ok(None)));
                        }
                        return Err(ScanStop::NodeRead(Some(code)));
                    }
                    Fault::Children {
                        capture: c,
                        node: n,
                        code,
                    } if c == capture && n == at => {
                        if lenient {
                            return Ok((
                                self.reading.of(&self.tree.nodes[at]),
                                Facts::default(),
                                Ok(None),
                            ));
                        }
                        children = Err(ScanStop::NodeRead(Some(code)));
                    }
                    _ => {}
                }
            }
            let recorded = &self.tree.nodes[at];
            if children.is_ok() && !recorded.children.is_empty() {
                children = Ok(Some(recorded.children.clone()));
            }
            // A list walk and a form walk ask whether a choice is
            // enabled, and a recording states it for every node. It does
            // not state whether a disclosure is collapsed.
            let facts = Facts {
                enabled: matches!(self.reading, Reading::List | Reading::Form)
                    .then_some(recorded.enabled),
                ..Default::default()
            };
            Ok((self.reading.of(recorded), facts, children))
        }
        fn expand(&mut self, children: Vec<usize>) -> Vec<usize> {
            children
        }
    }

    impl AxHost for ReplayHost {
        fn capture(
            &mut self,
            root: Option<NodeRef>,
            reading: Reading,
            budget: Duration,
            descent: &mut dyn FnMut(&AxTree, usize) -> Descent,
        ) -> Result<Capture, AxFailure> {
            let stale = AxFailure::new(Kind::Stale, "capture");
            let root = match root {
                None => 0,
                Some(node) => {
                    let (scene, origin) = self.origins.get(&node.epoch()).ok_or(stale)?;
                    if *scene != self.scene {
                        return Err(stale);
                    }
                    *origin.get(node.index()).ok_or(stale)?
                }
            };
            self.captures += 1;
            self.log.push((reading, root));
            let mut scene = Scene {
                tree: &self.scenes[self.scene],
                reading,
                faults: &self.faults,
                capture: self.captures,
                per_read: self.per_read,
                clock: Duration::ZERO,
            };
            let Walked { capture, nodes } = walk(
                &mut scene,
                root,
                self.captures,
                NODE_LIMIT,
                budget,
                |tree, index| descent(tree, index),
            );
            self.origins.insert(capture.epoch, (self.scene, nodes));
            while self.origins.len() > self.hold {
                let oldest = self.origins.keys().copied().min();
                oldest.and_then(|epoch| self.origins.remove(&epoch));
            }
            Ok(capture)
        }

        fn enabled(&mut self, node: NodeRef) -> Enabled {
            let origin = self
                .origins
                .get(&node.epoch())
                .and_then(|(scene, origin)| Some((*scene, *origin.get(node.index())?)));
            match origin {
                None => Enabled::Unstated,
                Some((scene, at)) if scene != self.scene || self.gone.contains(&at) => {
                    Enabled::Gone
                }
                Some((scene, at)) => Enabled::Stated(self.scenes[scene].nodes[at].enabled),
            }
        }

        fn places(&mut self, views: &[NodeRef]) -> Vec<ViewPlace> {
            views
                .iter()
                .map(|view| {
                    self.origins
                        .get(&view.epoch())
                        .and_then(|(_, origin)| origin.get(view.index()))
                        .and_then(|at| self.places.get(at).copied())
                        .unwrap_or(ViewPlace {
                            main_window: false,
                            window_rank: None,
                            minimized: false,
                        })
                })
                .collect()
        }

        fn pressable(&mut self, node: NodeRef) -> bool {
            self.source(node).is_some_and(|(scene, at)| {
                scene == self.scene && !self.gone.contains(&at) && !self.unpressable.contains(&at)
            })
        }

        fn same(&mut self, a: NodeRef, b: NodeRef) -> bool {
            let (a, b) = (self.source(a), self.source(b));
            a.is_some() && a == b
        }

        fn release(&mut self, capture: &Capture) {
            self.origins.remove(&capture.epoch);
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::desktop_chat::tests::tree;

        const APP: &str = r#"
AXApplication title="App"
  AXWindow title="Main"
    AXWebArea title="shell" url="file:///shell"
      AXGroup/AXLandmarkNavigation desc="Sidebar"
        AXLink title="First" url="https://x/s/1"
          AXStaticText value="First"
        AXLink title="Second" url="https://x/s/2"
          AXStaticText value="Second"
      AXGroup/AXLandmarkMain
        AXTextArea title="Prompt" value="a draft"
"#;
        /// The second session is gone from the list.
        const LATER: &str = r#"
AXApplication title="App"
  AXWindow title="Main"
    AXWebArea title="shell" url="file:///shell"
      AXGroup/AXLandmarkNavigation desc="Sidebar"
        AXLink title="First" url="https://x/s/1"
          AXStaticText value="First"
      AXGroup/AXLandmarkMain
        AXTextArea title="Prompt" value="a draft"
"#;
        const LONG: Duration = Duration::from_secs(2);

        fn host() -> ReplayHost {
            ReplayHost::new(vec![tree(APP), tree(LATER)])
        }

        /// The shell plan of these tests: a session list is kept whole.
        fn lists(tree: &AxTree, index: usize) -> Descent {
            if tree.nodes[index].subrole == "AXLandmarkNavigation" {
                Descent::Keep
            } else {
                Descent::Enter
            }
        }

        fn enter(_: &AxTree, _: usize) -> Descent {
            Descent::Enter
        }

        /// The shell, then the list it found: the two captures of a look
        /// at the session list.
        fn look(host: &mut ReplayHost) -> (Capture, Capture) {
            let shell = host
                .capture(None, Reading::Shell, LONG, &mut lists)
                .unwrap();
            let at = (0..shell.tree.nodes.len())
                .find(|&i| shell.facts[i].kept)
                .unwrap();
            let list = host
                .capture(shell.node_ref(at), Reading::List, LONG, &mut enter)
                .unwrap();
            (shell, list)
        }

        #[test]
        fn a_shell_walk_reads_no_value_and_a_list_walk_reads_its_rows() {
            let mut host = host();
            let (shell, list) = look(&mut host);
            assert!(shell.complete() && list.complete());
            // The list is one node of the shell; the draft was not copied.
            assert_eq!(shell.tree.nodes.len(), 6);
            assert!(shell.tree.nodes.iter().all(|node| node.value.is_empty()));
            assert_eq!(shell.tree.nodes[5].title, "Prompt");
            assert_eq!(shell.tree.nodes[3].description, "Sidebar");
            assert_eq!(host.origin(&shell, 4), Some(8));
            // The list capture begins at the list and reads the labels.
            assert_eq!(host.log, [(Reading::Shell, 0), (Reading::List, 3)]);
            assert_eq!(list.tree.nodes.len(), 5);
            assert_eq!(list.tree.nodes[0].subrole, "AXLandmarkNavigation");
            assert_eq!(list.tree.nodes[2].value, "First");
            assert_eq!(list.tree.nodes[3].url, "https://x/s/2");
            assert_ne!(shell.epoch, list.epoch);
        }

        #[test]
        fn a_reading_keeps_of_a_recording_what_its_live_walk_asks_for() {
            let full = AxNode {
                role: "AXLink".into(),
                subrole: "s".into(),
                title: "t".into(),
                description: "d".into(),
                value: "v".into(),
                url: "u".into(),
                identifier: "i".into(),
                placeholder: "p".into(),
                enabled: true,
                ..Default::default()
            };
            for reading in [
                Reading::Frame,
                Reading::Shell,
                Reading::List,
                Reading::Controls,
                Reading::Form,
            ] {
                let seen = reading.of(&full);
                let asks = |name: &str| reading.attributes().contains(&name);
                assert!(asks("AXRole") && asks("AXChildren"), "{reading:?}");
                assert_eq!(seen.role, "AXLink");
                let kept = [
                    ("AXSubrole", !seen.subrole.is_empty()),
                    ("AXTitle", !seen.title.is_empty()),
                    ("AXDescription", !seen.description.is_empty()),
                    ("AXValue", !seen.value.is_empty()),
                    ("AXURL", !seen.url.is_empty()),
                    ("AXIdentifier", !seen.identifier.is_empty()),
                    ("AXPlaceholderValue", !seen.placeholder.is_empty()),
                    ("AXEnabled", seen.enabled),
                ];
                for (name, kept) in kept {
                    assert_eq!(asks(name), kept, "{reading:?} {name}");
                }
            }
            let (shell, list) = (Reading::Shell.attributes(), Reading::List.attributes());
            assert_eq!(shell, &list[..shell.len()]);
            // The adapter reads a form's answers by the positions of a
            // list's, then its own two.
            let form = Reading::Form.attributes();
            assert_eq!(list, &form[..list.len()]);
            assert_eq!(&form[list.len()..], ["AXPlaceholderValue", "AXExpanded"]);
            // Only a session list and a question form copy a value.
            assert!(!Reading::Shell.attributes().contains(&"AXValue"));
            assert!(!Reading::Controls.attributes().contains(&"AXValue"));
        }

        #[test]
        fn a_frame_walk_keeps_only_what_tells_a_web_area() {
            let mut host = host();
            let frame = host
                .capture(None, Reading::Frame, LONG, &mut enter)
                .unwrap();
            assert_eq!(frame.tree.nodes.len(), 10);
            assert_eq!(frame.tree.nodes[2].url, "file:///shell");
            assert!(
                frame
                    .tree
                    .nodes
                    .iter()
                    .all(|node| node.value.is_empty() && node.description.is_empty())
            );
        }

        #[test]
        fn a_node_of_an_earlier_scene_is_stale() {
            let mut host = host();
            let (shell, _) = look(&mut host);
            let list = shell.node_ref(3);
            host.advance();
            let stale = host
                .capture(list, Reading::List, LONG, &mut enter)
                .unwrap_err();
            assert_eq!(stale.kind, Kind::Stale);
            assert_eq!(host.log.len(), 2, "a refused capture reads nothing");
            // A fresh look sees the app as it is now.
            let (_, list) = look(&mut host);
            assert_eq!(list.tree.nodes.len(), 3);
        }

        #[test]
        fn injected_faults_stop_the_capture_they_name_and_no_other() {
            let mut host = host();
            host.fault(Fault::Read {
                capture: 2,
                node: 6,
                code: -25202,
            });
            host.fault(Fault::Children {
                capture: 4,
                node: 4,
                code: -25204,
            });
            let (shell, list) = look(&mut host);
            assert!(shell.complete());
            assert_eq!(list.stop, Some(ScanStop::NodeRead(Some(-25202))));
            assert_eq!(list.tree.nodes.len(), 3);
            let (shell, list) = look(&mut host);
            assert!(shell.complete());
            assert_eq!(list.stop, Some(ScanStop::NodeRead(Some(-25204))));
            assert_eq!(list.tree.nodes.len(), 2);
            let (_, list) = look(&mut host);
            assert!(list.complete());
        }

        #[test]
        fn a_frame_goes_past_a_node_it_cannot_read() {
            let mut host = host();
            host.fault(Fault::Read {
                capture: 1,
                node: 3,
                code: -25202,
            });
            host.fault(Fault::Children {
                capture: 2,
                node: 3,
                code: -25204,
            });
            // Unread: no role and nothing below it; its siblings follow.
            let frame = host
                .capture(None, Reading::Frame, LONG, &mut enter)
                .unwrap();
            assert!(frame.complete());
            assert_eq!(frame.tree.nodes.len(), 6);
            assert_eq!(frame.tree.nodes[3].role, "");
            assert_eq!(frame.tree.nodes[4].subrole, "AXLandmarkMain");
            // Children unread: the node itself is kept as read.
            let frame = host
                .capture(None, Reading::Frame, LONG, &mut enter)
                .unwrap();
            assert!(frame.complete());
            assert_eq!(frame.tree.nodes.len(), 6);
            assert_eq!(frame.tree.nodes[3].subrole, "AXLandmarkNavigation");
        }

        #[test]
        fn a_slow_app_spends_the_budget_of_the_capture() {
            let mut host = host();
            host.per_read = Duration::from_millis(500);
            let frame = host
                .capture(None, Reading::Frame, LONG, &mut enter)
                .unwrap();
            assert_eq!(frame.stop, Some(ScanStop::TimeLimit));
            assert_eq!(frame.tree.nodes.len(), 4);
        }
    }
}
