//! The controls of one conversation, decided on a capture of its web area
//! (archived ADR 0343 D3): which text area is the composer, which buttons submit it,
//! and what the button beside it currently is.
//!
//! This is the decision the platform's control scan made while it walked
//! live elements. Here it runs on the capture alone, so the recordings in
//! `tests/fixtures/ax` exercise the code that runs in production.
use crate::ax_engine::capture::{Capture, NodeRef};
use crate::ax_engine::host::Enabled;
use crate::native_scan::choose_composer;
use crate::native_send::{ComposerButton, ControlNode, actionable_submits, composer_submits_for};
use crate::profile::Controls;

/// What a capture of a conversation's web area shows of its controls, as
/// indices into the capture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// The composer when it is exactly one; every candidate when the
    /// choice is ambiguous or the capture stopped early, so the caller
    /// reports ambiguity instead of a miss.
    pub composer: Vec<usize>,
    /// The buttons that submit the composer and can be pressed.
    pub send: Vec<usize>,
    /// What the button beside the composer is. `Other` on a capture that
    /// stopped early: it proves nothing.
    pub button: ComposerButton,
    /// Text areas matching the composer selector outside auxiliary
    /// regions, before the choice among them.
    pub candidates: usize,
}

/// Reads again, with `read`, the state a press depends on: whether each
/// submit and stop candidate of a complete `capture` is enabled. Returns
/// how many of them the app has destroyed since the walk.
///
/// Electron rebuilds the composer and its controls around a write. A
/// candidate destroyed meanwhile can press nothing and must not make the
/// live control ambiguous; `resolve` leaves it out.
pub fn refresh(
    controls: &Controls,
    capture: &mut Capture,
    mut read: impl FnMut(NodeRef) -> Enabled,
) -> usize {
    if !capture.complete() {
        return 0;
    }
    let mut gone = 0;
    for index in 0..capture.tree.nodes.len() {
        let node = &capture.tree.nodes[index];
        let pressable =
            controls.send.matches(node) || (node.role == "AXButton" && controls.stop.matches(node));
        if !pressable {
            continue;
        }
        let Some(at) = capture.node_ref(index) else {
            continue;
        };
        let facts = &mut capture.facts[index];
        match read(at) {
            Enabled::Stated(enabled) => facts.enabled = Some(enabled),
            Enabled::Unstated => facts.enabled = None,
            Enabled::Gone => {
                facts.enabled = None;
                facts.gone = true;
                gone += 1;
            }
        }
    }
    gone
}

/// The tabbed shell exposes its primary conversation as Main > primary tab >
/// Conversation. Only consider this exception inside an identity-resolved web
/// area. A nested tool, sidebar or second panel cannot establish that scope.
fn primary_conversation(tree: &crate::desktop_chat::AxTree, editor: usize) -> Option<usize> {
    let web = tree.nodes.first()?;
    if web.role != "AXWebArea" || web.title.is_empty() {
        return None;
    }
    let mut landmarks = tree.ancestors(editor).filter(|&i| {
        let role = &tree.nodes[i].subrole;
        role.starts_with("AXLandmark") || role == "AXTabPanel"
    });
    let region = landmarks.next()?;
    let panel = &tree.nodes[landmarks.next()?];
    let main = &tree.nodes[landmarks.next()?];
    (tree.nodes[region].subrole == "AXLandmarkRegion"
        && tree.nodes[region].label() == "Conversation"
        && panel.subrole == "AXTabPanel"
        && panel
            .identifier
            .starts_with("app-shell-tab-panel-fullscreen-primary:")
        && panel.title == web.title
        && main.subrole == "AXLandmarkMain"
        && landmarks.next().is_none()
        && tree
            .nodes
            .iter()
            .filter(|n| n.subrole == "AXTabPanel")
            .count()
            == 1)
        .then_some(region)
}

/// Resolves the controls in `capture`, whose node 0 is the conversation's
/// web area, read under `plan::controls`.
pub fn resolve(controls: &Controls, capture: &Capture) -> Found {
    let tree = &capture.tree;
    let mut nodes = Vec::with_capacity(tree.nodes.len());
    let mut subroles = Vec::with_capacity(tree.nodes.len());
    // Per node: inside a region that holds a conversation of its own.
    let mut auxiliary: Vec<bool> = Vec::with_capacity(tree.nodes.len());
    let mut candidates = Vec::new();
    let mut stops = Vec::new();
    for (index, node) in tree.nodes.iter().enumerate() {
        // A side chat's controls are not the session's (ADR 0014).
        let aside = node
            .parent
            .is_some_and(|p| auxiliary.get(p).copied().unwrap_or(true))
            || controls.is_auxiliary_region(&node.subrole, node);
        let composer = !aside && controls.composer.matches(node);
        let send = !aside && !composer && controls.send.matches(node);
        let button = node.role == "AXButton";
        let stop = !aside && button && controls.queue.is_some() && controls.stop.matches(node);
        let queued_delete = !aside
            && button
            && controls
                .queue
                .as_ref()
                .is_some_and(|queue| queue.row.matches(node));
        if composer {
            candidates.push(index);
        }
        if stop {
            stops.push(index);
        }
        auxiliary.push(aside);
        subroles.push(node.subrole.clone());
        nodes.push(ControlNode {
            parent: node.parent,
            composer,
            submit: send || stop,
            queued_delete,
        });
    }
    if !capture.complete() {
        return Found {
            candidates: candidates.len(),
            composer: candidates,
            send: Vec::new(),
            button: ComposerButton::Other,
        };
    }
    let tabbed = if controls.composer_scope == crate::native_scan::ComposerScope::MainConversation {
        candidates
            .iter()
            .find_map(|&i| primary_conversation(tree, i).map(|region| (i, region)))
    } else {
        None
    };
    let selected = match tabbed {
        Some((editor, _)) if candidates.len() == 1 => Some(editor),
        Some(_) => None,
        None => choose_composer(controls.composer_scope, &nodes, &subroles),
    };
    let composer = match selected {
        Some(index) => vec![index],
        // A sole editor inside an auxiliary pane is not the conversation's
        // composer. Several ambiguous candidates stay, to be reported as
        // ambiguity rather than a miss.
        None if candidates.len() == 1 => Vec::new(),
        None => candidates.clone(),
    };
    let enabled = |index: usize| capture.facts.get(index).and_then(|f| f.enabled);
    // Electron rebuilds the composer and its controls around a write. A
    // submit it destroyed can press nothing, so it must not make the live
    // one ambiguous.
    let gone = |index: usize| capture.facts.get(index).is_some_and(|f| f.gone);
    let mut send = Vec::new();
    let mut scoped_stops = Vec::new();
    if controls.queue.is_some() {
        // Queued rows carry their own submit controls: only those in the
        // composer's branch send.
        if let Some(index) = selected {
            for i in composer_submits_for(&nodes, index) {
                if let Some((_, region)) = tabbed {
                    let mut ancestors = tree.ancestors(i);
                    if ancestors.find(|&a| {
                        let role = &tree.nodes[a].subrole;
                        role.starts_with("AXLandmark") || role == "AXTabPanel"
                    }) != Some(region)
                    {
                        continue;
                    }
                }
                if stops.contains(&i) {
                    scoped_stops.push(enabled(i));
                } else {
                    send.push(i);
                }
            }
        }
    } else {
        send = (0..nodes.len()).filter(|&i| nodes[i].submit).collect();
    }
    send.retain(|&i| !gone(i));
    let states: Vec<_> = send.iter().map(|&i| enabled(i)).collect();
    let send = actionable_submits(&states)
        .into_iter()
        .map(|i| send[i])
        .collect();
    Found {
        composer,
        send,
        button: ComposerButton::from_scoped(&states, &scoped_stops),
        candidates: candidates.len(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ax_engine::capture::{Capture, replay};
    use crate::ax_engine::plan;
    use crate::desktop_chat::AxTree;
    use crate::desktop_chat::tests::tree;
    use crate::native_scan::ScanStop;
    use crate::profile::{CLAUDE, CODEX};
    use std::collections::VecDeque;

    #[test]
    fn tabbed_codex_scopes_the_editor_and_submit_to_its_primary_conversation() {
        let layout = r#"AXWebArea title="Sample"
  AXGroup/AXLandmarkMain
    AXGroup/AXTabPanel title="Sample" id="app-shell-tab-panel-fullscreen-primary:sample"
      AXGroup/AXLandmarkRegion title="Conversation"
        AXTextArea title="Work with Codex"
        AXButton title="Send"
      AXButton title="Send"
"#;
        let resolve_dump = |dump: &str| {
            let source = Capture::recorded(tree(dump), 1);
            let (capture, _) = replay(&source, 0, plan::NODE_LIMIT, 2, plan::controls(&CODEX));
            resolve(&CODEX, &capture)
        };
        let found = resolve_dump(layout);
        assert_eq!(found.composer, [4]);
        assert_eq!(found.send, [5]);
        for rejected in [
            layout.replace("fullscreen-primary", "tool"),
            layout.replace("AXTabPanel title=\"Sample\"", "AXTabPanel title=\"Other\""),
            layout.replace("Conversation", "Preview"),
            layout.replace("AXLandmarkMain", "AXLandmarkComplementary"),
            layout.replace(
                "AXTextArea",
                "AXGroup/AXLandmarkNavigation\n          AXTextArea",
            ),
            format!("{layout}    AXGroup/AXTabPanel title=\"Other\"\n"),
        ] {
            let found = resolve_dump(&rejected);
            assert!(found.composer.is_empty());
            assert!(found.send.is_empty());
        }
        let competing = format!("{layout}    AXTextArea title=\"Work with Codex\"\n");
        let found = resolve_dump(&competing);
        assert_eq!(found.composer.len(), 2);
        assert!(found.send.is_empty());
    }

    fn fixtures() -> [(&'static str, &'static Controls, &'static str); 10] {
        [
            (
                "codex-desktop",
                &CODEX,
                include_str!("../../tests/fixtures/ax/codex-desktop.dump"),
            ),
            (
                "codex-desktop-long",
                &CODEX,
                include_str!("../../tests/fixtures/ax/codex-desktop-long.dump"),
            ),
            (
                "codex-desktop-running",
                &CODEX,
                include_str!("../../tests/fixtures/ax/codex-desktop-running.dump"),
            ),
            (
                "codex-desktop-running-draft",
                &CODEX,
                include_str!("../../tests/fixtures/ax/codex-desktop-running-draft.dump"),
            ),
            (
                "claude-code",
                &CLAUDE,
                include_str!("../../tests/fixtures/ax/claude-code.dump"),
            ),
            (
                "claude-code-running",
                &CLAUDE,
                include_str!("../../tests/fixtures/ax/claude-code-running.dump"),
            ),
            (
                "claude-code-running-draft",
                &CLAUDE,
                include_str!("../../tests/fixtures/ax/claude-code-running-draft.dump"),
            ),
            (
                "claude-code-question",
                &CLAUDE,
                include_str!("../../tests/fixtures/ax/claude-code-question.dump"),
            ),
            (
                "claude-code-transcript",
                &CLAUDE,
                include_str!("../../tests/fixtures/ax/claude-code-transcript.dump"),
            ),
            (
                "claude-code-files-panel",
                &CLAUDE,
                include_str!("../../tests/fixtures/ax/claude-code-files-panel.dump"),
            ),
        ]
    }

    /// The web areas of a recording that hold a composer candidate: the
    /// roots the control scan is run from.
    fn conversation_areas(controls: &Controls, tree: &AxTree) -> Vec<usize> {
        (0..tree.nodes.len())
            .filter(|&i| tree.nodes[i].role == "AXWebArea")
            .filter(|&i| {
                tree.preorder(i)
                    .into_iter()
                    .any(|j| controls.composer.matches(&tree.nodes[j]))
            })
            .collect()
    }

    /// The platform's control scan as it ran on live elements before this
    /// module, kept as the reference: breadth first, deciding while it
    /// walks. Returns the composer and the send buttons as indices into
    /// `tree`, and the nodes it read.
    fn reference(
        controls: &Controls,
        tree: &AxTree,
        root: usize,
        limit: usize,
    ) -> Option<(Vec<usize>, Vec<usize>, usize)> {
        let mut nodes = Vec::new();
        let mut origin = Vec::new();
        let mut subroles = Vec::new();
        let mut auxiliary = Vec::new();
        let mut regions = Vec::new();
        let mut stops = Vec::new();
        let mut composer = Vec::new();
        let mut todo = VecDeque::from([(root, None)]);
        while let Some((at, parent)) = todo.pop_front() {
            if origin.len() >= limit {
                return None;
            }
            let index = origin.len();
            let node = &tree.nodes[at];
            let aside = parent.is_some_and(|p: usize| auxiliary[p])
                || controls.is_auxiliary_region(&node.subrole, node);
            let transcript = controls.is_transcript_region(&node.subrole, node);
            let in_region = parent.is_some_and(|p: usize| regions[p]);
            let panel = controls.skips_panel(&node.subrole, in_region);
            let is_composer = !aside && controls.composer.matches(node);
            let is_send = !aside && !is_composer && controls.send.matches(node);
            let is_button = node.role == "AXButton";
            let is_stop =
                !aside && is_button && controls.queue.is_some() && controls.stop.matches(node);
            if is_stop {
                stops.push(index);
            }
            let queued_delete = !aside
                && is_button
                && controls
                    .queue
                    .as_ref()
                    .is_some_and(|queue| queue.row.matches(node));
            regions.push(in_region || node.subrole == "AXLandmarkRegion");
            subroles.push(node.subrole.clone());
            auxiliary.push(aside);
            nodes.push(ControlNode {
                parent,
                composer: is_composer,
                submit: is_send || is_stop,
                queued_delete,
            });
            if is_composer {
                composer.push(index);
            }
            if !transcript && !panel {
                todo.extend(node.children.iter().map(|&c| (c, Some(index))));
            }
            origin.push(at);
        }
        let selected = choose_composer(controls.composer_scope, &nodes, &subroles);
        if let Some(index) = selected {
            composer = vec![index];
        } else if composer.len() == 1 {
            composer.clear();
        }
        let mut send = Vec::new();
        if controls.queue.is_some() {
            if let Some(index) = selected {
                send = composer_submits_for(&nodes, index)
                    .into_iter()
                    .filter(|i| !stops.contains(i))
                    .collect();
            }
        } else {
            send = (0..nodes.len()).filter(|&i| nodes[i].submit).collect();
        }
        let to_tree = |found: Vec<usize>| {
            let mut found: Vec<_> = found.into_iter().map(|i| origin[i]).collect();
            found.sort_unstable();
            found
        };
        Some((to_tree(composer), to_tree(send), origin.len()))
    }

    /// Every conversation of every Code-mode recording resolves to the same
    /// composer and send buttons as the scan it replaces, having read the
    /// same nodes.
    #[test]
    fn every_recording_resolves_as_the_live_scan_did() {
        let mut areas = 0;
        for (name, controls, dump) in fixtures() {
            let source = Capture::recorded(tree(dump), 1);
            for root in conversation_areas(controls, &source.tree) {
                areas += 1;
                let (capture, origin) =
                    replay(&source, root, plan::NODE_LIMIT, 2, plan::controls(controls));
                let found = resolve(controls, &capture);
                let to_tree = |found: &[usize]| {
                    let mut found: Vec<_> = found.iter().map(|&i| origin[i]).collect();
                    found.sort_unstable();
                    found
                };
                match reference(controls, &source.tree, root, plan::NODE_LIMIT) {
                    Some((composer, send, read)) => {
                        assert!(capture.complete(), "{name} area {root}");
                        assert_eq!(origin.len(), read, "{name} area {root}: nodes read");
                        assert_eq!(to_tree(&found.composer), composer, "{name} area {root}");
                        assert_eq!(to_tree(&found.send), send, "{name} area {root}");
                    }
                    None => {
                        assert_eq!(
                            capture.stop,
                            Some(ScanStop::NodeLimit),
                            "{name} area {root}"
                        );
                        assert!(found.send.is_empty(), "{name} area {root}");
                        assert_eq!(found.button, ComposerButton::Other);
                    }
                }
            }
        }
        assert!(
            areas >= fixtures().len(),
            "every recording has a conversation"
        );
    }

    fn resolved(controls: &Controls, dump: &str) -> Vec<(Capture, Found)> {
        let source = Capture::recorded(tree(dump), 1);
        conversation_areas(controls, &source.tree)
            .into_iter()
            .map(|root| {
                let (capture, _) =
                    replay(&source, root, plan::NODE_LIMIT, 2, plan::controls(controls));
                let found = resolve(controls, &capture);
                (capture, found)
            })
            .collect()
    }

    fn fixture(name: &str) -> (&'static Controls, &'static str) {
        let (_, controls, dump) = fixtures().into_iter().find(|f| f.0 == name).unwrap();
        (controls, dump)
    }

    /// Codex with a draft typed while a turn runs: the one composer, and
    /// Queue as its submit.
    #[test]
    fn codex_running_with_a_draft_submits_through_queue() {
        let (controls, dump) = fixture("codex-desktop-running-draft");
        let all = resolved(controls, dump);
        let [(capture, found)] = all.as_slice() else {
            panic!("one conversation, found {}", all.len());
        };
        assert_eq!(found.composer.len(), 1);
        assert!(controls.is_draft(&capture.tree.nodes[found.composer[0]].value));
        let labels: Vec<_> = found
            .send
            .iter()
            .map(|&i| capture.tree.nodes[i].label())
            .collect();
        assert_eq!(labels, ["Queue"]);
    }

    /// Codex while a turn runs can keep a disabled Send beside its live
    /// Steer (with a draft) or Stop (without one). The live control decides
    /// the button; an unknown enabled state still proves nothing.
    #[test]
    fn codex_keeps_a_disabled_send_beside_its_working_controls() {
        fn beside(dump: &str, line: &str, sibling: &str) -> String {
            let at = dump.find(line).unwrap();
            let start = dump[..at].rfind('\n').map_or(0, |i| i + 1);
            let indent = &dump[start..at];
            format!("{}{sibling}\n{indent}{}", &dump[..at], &dump[at..])
        }
        fn index(capture: &Capture, label: &str) -> usize {
            let found: Vec<_> = (0..capture.tree.nodes.len())
                .filter(|&i| capture.tree.nodes[i].role == "AXButton")
                .filter(|&i| capture.tree.nodes[i].title == label)
                .collect();
            assert_eq!(found.len(), 1, "{label}");
            found[0]
        }
        let disabled_send = r#"AXButton title="Send" desc="""#;
        let (controls, draft) = fixture("codex-desktop-running-draft");
        let draft = draft.replacen(
            r#"AXButton title="Queue" desc="Queue""#,
            r#"AXButton title="Steer" desc="Steer""#,
            1,
        );
        let draft = beside(&draft, r#"AXButton title="Steer""#, disabled_send);
        let [(mut capture, _)] = resolved(controls, &draft).try_into().ok().unwrap();
        let (send, steer) = (index(&capture, "Send"), index(&capture, "Steer"));
        capture.facts[send].enabled = Some(false);
        capture.facts[steer].enabled = Some(true);
        let found = resolve(controls, &capture);
        assert_eq!(found.send, [steer]);
        assert_eq!(found.button, ComposerButton::Submit);
        capture.facts[send].enabled = None;
        assert_eq!(resolve(controls, &capture).button, ComposerButton::Other);

        let (_, empty) = fixture("codex-desktop-running");
        let empty = beside(empty, r#"AXButton title="Stop" desc="Stop""#, disabled_send);
        let [(mut capture, _)] = resolved(controls, &empty).try_into().ok().unwrap();
        let (send, stop) = (index(&capture, "Send"), index(&capture, "Stop"));
        capture.facts[send].enabled = Some(false);
        capture.facts[stop].enabled = Some(true);
        assert_eq!(resolve(controls, &capture).button, ComposerButton::Stop);
        capture.facts[send].enabled = Some(true);
        assert_eq!(resolve(controls, &capture).button, ComposerButton::Other);
    }

    /// Codex idle with an empty composer shows no submit at all.
    #[test]
    fn codex_idle_has_a_composer_and_nothing_to_press() {
        let (controls, dump) = fixture("codex-desktop");
        let all = resolved(controls, dump);
        let [(capture, found)] = all.as_slice() else {
            panic!("one conversation, found {}", all.len());
        };
        assert_eq!(found.composer.len(), 1);
        assert_eq!(capture.tree.nodes[found.composer[0]].title, "Do anything");
        assert!(found.send.is_empty());
        assert_eq!(found.button, ComposerButton::Other);
    }

    /// The long Codex conversation fits the ceiling and still resolves.
    #[test]
    fn the_long_codex_conversation_resolves_within_the_ceiling() {
        let (controls, dump) = fixture("codex-desktop-long");
        for (capture, found) in resolved(controls, dump) {
            assert!(capture.complete());
            assert_eq!(found.composer.len(), 1);
        }
    }

    /// Each Claude conversation view resolves to its own Prompt and Send.
    #[test]
    fn each_claude_view_has_its_own_prompt_and_send() {
        let (controls, dump) = fixture("claude-code");
        let all = resolved(controls, dump);
        assert_eq!(all.len(), 3);
        for (capture, found) in all {
            assert_eq!(found.composer.len(), 1);
            assert_eq!(found.send.len(), 1);
            assert_eq!(capture.tree.nodes[found.send[0]].description, "Send");
        }
    }

    /// The enabled state the app states decides what the button is and
    /// which of several submits can be pressed; one that states nothing
    /// proves nothing.
    #[test]
    fn the_stated_enabled_flag_decides_the_button() {
        let dump = r#"
AXWebArea title="Session"
  AXGroup/AXLandmarkMain
    AXGroup
      AXTextArea title="Prompt" desc="Prompt"
      AXButton title="Send" desc="Send"
"#;
        let source = Capture::recorded(tree(dump), 1);
        let (mut capture, _) = replay(&source, 0, 100, 2, plan::controls(&CLAUDE));
        assert_eq!(resolve(&CLAUDE, &capture).button, ComposerButton::Other);
        capture.facts[4].enabled = Some(true);
        let found = resolve(&CLAUDE, &capture);
        assert_eq!(
            (found.composer.as_slice(), found.send.as_slice()),
            (&[3][..], &[4][..])
        );
        assert_eq!(found.button, ComposerButton::Submit);
        capture.facts[4].enabled = Some(false);
        let found = resolve(&CLAUDE, &capture);
        assert_eq!(found.send, [4], "the only submit stays, disabled");
        assert_eq!(found.button, ComposerButton::Other);
    }

    /// A submit the app destroyed around a write does not make the live
    /// one ambiguous.
    #[test]
    fn a_destroyed_submit_is_not_a_candidate() {
        let dump = r#"
AXWebArea title="Session"
  AXGroup/AXLandmarkMain
    AXGroup
      AXTextArea title="Prompt" desc="Prompt"
      AXButton title="Send" desc="Send"
      AXButton title="Send" desc="Send"
"#;
        let source = Capture::recorded(tree(dump), 1);
        let (mut capture, _) = replay(&source, 0, 100, 2, plan::controls(&CLAUDE));
        capture.facts[4].enabled = Some(true);
        capture.facts[5].enabled = Some(true);
        assert_eq!(resolve(&CLAUDE, &capture).send, [4, 5]);
        capture.facts[4] = crate::ax_engine::capture::Facts {
            gone: true,
            ..Default::default()
        };
        let found = resolve(&CLAUDE, &capture);
        assert_eq!(found.send, [5]);
        assert_eq!(found.button, ComposerButton::Submit);
    }

    /// A capture that stopped early names the candidates it saw and
    /// nothing that could be pressed.
    #[test]
    fn a_capture_that_stopped_early_offers_nothing_to_press() {
        let (controls, dump) = fixture("claude-code");
        let source = Capture::recorded(tree(dump), 1);
        let root = conversation_areas(controls, &source.tree)[0];
        let (full, _) = replay(&source, root, plan::NODE_LIMIT, 2, plan::controls(controls));
        let (capture, _) = replay(
            &source,
            root,
            full.tree.nodes.len() - 1,
            3,
            plan::controls(controls),
        );
        assert_eq!(capture.stop, Some(ScanStop::NodeLimit));
        let found = resolve(controls, &capture);
        assert!(found.send.is_empty());
        assert_eq!(found.button, ComposerButton::Other);
        assert_eq!(found.composer.len(), found.candidates);
    }
}
