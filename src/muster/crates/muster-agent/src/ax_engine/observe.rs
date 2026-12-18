//! What the periodic observation of an attached session reads from one
//! capture of its conversation (archived ADR 0343 D2, D3): whether a turn can be
//! stopped, whether the composer holds a draft, and the permission card.
//!
//! The capture must hold every node the three answers are read from, with
//! values. Which plan gives that with the fewest nodes is not decided
//! here: no recording shows where a permission card sits, so the live
//! observation still reads the whole web area.
use crate::ax_engine::capture::Capture;
use crate::native_approval::{self, Card};
use crate::profile::App;

/// The answers of one observation. `card` indexes the capture's tree.
#[derive(Debug, PartialEq)]
pub struct Observed {
    /// An enabled control that stops the running turn is shown.
    pub stop: bool,
    /// The composer holds text that is not its placeholder.
    pub draft: bool,
    pub card: Option<Card>,
}

/// Reads `capture`; `None` when it is incomplete. A partial tree answers
/// none of the three: a control it did not reach is not an absent one.
pub fn observed(profile: &App, capture: &Capture) -> Option<Observed> {
    if !capture.complete() || !capture.tree.complete {
        return None;
    }
    let controls = profile.controls();
    let nodes = &capture.tree.nodes;
    Some(Observed {
        stop: nodes
            .iter()
            .any(|node| node.enabled && controls.stop.matches(node)),
        draft: nodes
            .iter()
            .any(|node| controls.composer.matches(node) && controls.is_draft(&node.value)),
        card: native_approval::observe(profile, &capture.tree),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_chat::tests::tree;
    use crate::native_scan::ScanStop;
    use crate::profile::{CLAUDE_APP, CODEX_APP};

    fn recorded(dump: &str) -> Capture {
        Capture::recorded(tree(dump), 1)
    }

    #[test]
    fn a_running_turn_shows_its_stop_and_a_typed_draft_is_seen() {
        for (profile, running, draft) in [
            (
                &CLAUDE_APP,
                include_str!("../../tests/fixtures/ax/claude-code-running.dump"),
                include_str!("../../tests/fixtures/ax/claude-code-running-draft.dump"),
            ),
            (
                &CODEX_APP,
                include_str!("../../tests/fixtures/ax/codex-desktop-running.dump"),
                include_str!("../../tests/fixtures/ax/codex-desktop-running-draft.dump"),
            ),
        ] {
            let seen = observed(profile, &recorded(running)).unwrap();
            assert!(seen.stop && seen.card.is_none());
            assert!(observed(profile, &recorded(draft)).unwrap().draft);
        }
        let idle = include_str!("../../tests/fixtures/ax/claude-code.dump");
        assert!(!observed(&CLAUDE_APP, &recorded(idle)).unwrap().stop);
    }

    const CARD: &str = r#"
AXWebArea title="Session"
  AXGroup title="Permission request: run this command"
    AXStaticText value="wc -l example.rs"
    AXButton title="Deny"
    AXButton title="Allow once"
  AXTextArea title="Prompt" desc="Prompt"
"#;

    #[test]
    fn a_card_is_read_with_its_options_and_an_incomplete_capture_answers_nothing() {
        let mut capture = recorded(CARD);
        let seen = observed(&CLAUDE_APP, &capture).unwrap();
        let card = seen.card.unwrap();
        assert_eq!(card.options, [3, 4]);
        assert!(card.prompt.contains("wc -l example.rs"));
        assert!(!seen.stop);
        capture.stop = Some(ScanStop::NodeLimit);
        assert_eq!(observed(&CLAUDE_APP, &capture), None);
    }
}
