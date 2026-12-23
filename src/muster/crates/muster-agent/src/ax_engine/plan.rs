//! Capture plans (archived ADR 0343 D2): which subtrees a walk reads.
//!
//! A plan is built here from the profile's region rules and handed to the
//! walk, so the platform adapter holds no profile knowledge. A plan sees a
//! node only after it is in the capture, with its ancestors; it never sees
//! an OS element.
use crate::ax_engine::capture::Descent;
use crate::desktop_chat::AxTree;
use crate::profile::Controls;

/// The most nodes a walk a decision is made on reads. A larger tree is
/// refused as incomplete, never sampled (ADR 0009, ADR 0006).
pub const NODE_LIMIT: usize = 4096;

/// Frame, controls and form remain separate, complete captures. A model
/// turn may spend a larger bounded budget, never sample an incomplete tree.
pub fn capture_budget(budget: std::time::Duration) -> (usize, std::time::Duration) {
    if crate::ax_recovery::expanded() && budget == std::time::Duration::from_secs(2) {
        (NODE_LIMIT * 3, budget * 2)
    } else {
        (NODE_LIMIT, budget)
    }
}

/// Whether `index` sits inside a landmark region, not counting itself.
fn in_region(tree: &AxTree, index: usize) -> bool {
    tree.ancestors(index)
        .any(|a| tree.nodes[a].subrole == "AXLandmarkRegion")
}

/// The controls of one conversation, read from its web area: the composer
/// and the buttons beside it.
///
/// A transcript holds one element per message and none of these controls,
/// and where the profile says so neither do the panels beside the
/// conversation (ADR 0006). Both are kept as single nodes, so the capture
/// still shows that they exist.
pub fn controls(controls: &Controls) -> impl FnMut(&AxTree, usize) -> Descent + '_ {
    move |tree, index| {
        let node = &tree.nodes[index];
        if controls.is_transcript_region(&node.subrole, node)
            || controls.skips_panel(&node.subrole, in_region(tree, index))
        {
            Descent::Keep
        } else {
            Descent::Enter
        }
    }
}

/// A conversation's web area as a question form is looked for in it.
///
/// A form sits in the transcript or beside the composer, so both are read.
/// The panels beside the conversation hold none where the profile says so
/// (ADR 0006) and are kept as single nodes. These are the nodes the walk
/// this replaces read.
pub fn form(controls: &Controls) -> impl FnMut(&AxTree, usize) -> Descent + '_ {
    move |tree, index| {
        if controls.skips_panel(&tree.nodes[index].subrole, in_region(tree, index)) {
            Descent::Keep
        } else {
            Descent::Enter
        }
    }
}

/// The web areas of a window, outermost only: each is kept and nothing
/// below it is read. A renderer is asked to refresh through its outermost
/// area, so the areas nested in one are not wanted.
pub fn outer_web_areas() -> impl FnMut(&AxTree, usize) -> Descent {
    |tree, index| {
        if tree.nodes[index].role == "AXWebArea" {
            Descent::Keep
        } else {
            Descent::Enter
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ax_engine::capture::{Capture, replay};
    use crate::desktop_chat::tests::tree;
    use crate::profile::{CLAUDE, CODEX};

    const DUMP: &str = r#"
AXWebArea title="Session - Claude Code"
  AXGroup/AXLandmarkNavigation
    AXLink title="Other session"
  AXGroup/AXLandmarkMain
    AXGroup/AXLandmarkRegion title="Primary pane"
      AXGroup/AXApplicationGroup title="Chat messages" desc="Chat messages"
        AXStaticText value="a message"
      AXTextArea title="Prompt" desc="Prompt"
      AXGroup/AXLandmarkRegion title="Preview"
        AXTextArea title="Editor"
  AXGroup/AXLandmarkComplementary
    AXButton title="Open"
"#;

    #[test]
    fn claude_keeps_the_transcript_and_the_panels_without_reading_them() {
        let source = Capture::recorded(tree(DUMP), 1);
        let (capture, origin) = replay(&source, 0, NODE_LIMIT, 2, controls(&CLAUDE));
        assert!(capture.complete());
        // Left out: the message, the preview's editor, the panel's button.
        assert_eq!(origin, [0, 1, 2, 3, 4, 5, 7, 8, 10]);
        let kept: Vec<_> = (0..origin.len())
            .filter(|&i| capture.facts[i].kept)
            .map(|i| origin[i])
            .collect();
        assert_eq!(kept, [5, 8, 10]);
    }

    #[test]
    fn a_form_walk_reads_the_transcript_and_keeps_the_panels() {
        let source = Capture::recorded(tree(DUMP), 1);
        let (capture, origin) = replay(&source, 0, NODE_LIMIT, 2, form(&CLAUDE));
        assert!(capture.complete());
        // Left out: the preview's editor and the panel's button. The
        // message is read: a form sits among the messages.
        assert_eq!(origin, [0, 1, 2, 3, 4, 5, 6, 7, 8, 10]);
        let kept: Vec<_> = (0..origin.len())
            .filter(|&i| capture.facts[i].kept)
            .map(|i| origin[i])
            .collect();
        assert_eq!(kept, [8, 10]);
        // An app without panel rules is read whole.
        let (capture, origin) = replay(&source, 0, NODE_LIMIT, 3, form(&CODEX));
        assert_eq!(origin.len(), source.tree.nodes.len());
        assert!(capture.facts.iter().all(|f| !f.kept));
    }

    #[test]
    fn the_outer_web_areas_are_kept_and_nothing_below_them_is_read() {
        // Claude's window: two blank areas, the app shell and the
        // conversation's own area. The recording lists the conversation's
        // area beside the shell's, not below it, so all four are outer.
        let dump = include_str!("../../tests/fixtures/ax/claude-code.dump");
        let source = Capture::recorded(tree(dump), 1);
        let (capture, origin) = replay(&source, 0, NODE_LIMIT, 2, outer_web_areas());
        assert!(capture.complete());
        let areas: Vec<_> = (0..origin.len())
            .filter(|&i| capture.tree.nodes[i].role == "AXWebArea")
            .collect();
        assert_eq!(areas.len(), 4);
        assert!(areas.iter().all(|&i| capture.facts[i].kept));
        assert!(
            areas
                .iter()
                .all(|&i| capture.tree.nodes[i].children.is_empty())
        );
        // The conversation's area holds most of the window and is not
        // entered.
        assert!(capture.tree.nodes.len() < source.tree.nodes.len() / 2);
    }

    #[test]
    fn a_profile_without_region_rules_reads_everything() {
        let source = Capture::recorded(tree(DUMP), 1);
        let (capture, origin) = replay(&source, 0, NODE_LIMIT, 2, controls(&CODEX));
        assert!(capture.complete());
        assert_eq!(origin.len(), source.tree.nodes.len());
        assert!(capture.facts.iter().all(|f| !f.kept));
    }
}
