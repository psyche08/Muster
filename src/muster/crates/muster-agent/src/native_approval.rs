//! Permission-card interpretation over bounded OS facts, never label-only grants.
use crate::{desktop_chat::AxTree, profile::App};

#[derive(Debug, PartialEq, Eq)]
pub struct Card {
    pub prompt: String,
    pub options: Vec<usize>,
    pub menu: Option<OnceMenu>,
    pub named: bool,
}

/// Native identities are part of the offer. Opening a menu must not
/// rebind an existing interaction to a replacement card or button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target<E> {
    Button(E),
    Once { card: E, primary: E, trigger: E },
}

#[derive(Debug, PartialEq, Eq)]
pub struct OnceMenu {
    card: usize,
    primary: usize,
    trigger: usize,
    spec: &'static crate::profile::ApprovalMenu,
}

impl Card {
    pub fn targets<E: Clone>(&self, tree: &AxTree, elements: &[E]) -> Vec<(String, Target<E>)> {
        let mut targets: Vec<_> = self
            .options
            .iter()
            .map(|&i| {
                (
                    tree.nodes[i].label().to_owned(),
                    Target::Button(elements[i].clone()),
                )
            })
            .collect();
        if let Some(menu) = &self.menu {
            targets.push((
                menu.spec.once.to_owned(),
                Target::Once {
                    card: elements[menu.card].clone(),
                    primary: elements[menu.primary].clone(),
                    trigger: elements[menu.trigger].clone(),
                },
            ));
        }
        targets
    }
}

fn unique(mut iter: impl Iterator<Item = usize>) -> Option<usize> {
    let first = iter.next()?;
    iter.next().is_none().then_some(first)
}

impl OnceMenu {
    fn detect(profile: &App, tree: &AxTree, card: usize) -> Option<Self> {
        let spec = profile.controls().approval_menu.as_ref()?;
        let in_card = |i| path(tree, i).is_some_and(|p| p.contains(&card));
        // Even a disabled direct choice is not an invitation to bypass it.
        if tree
            .nodes
            .iter()
            .enumerate()
            .any(|(i, n)| n.role == "AXButton" && n.label() == spec.once && in_card(i))
        {
            return None;
        }
        let trigger = unique(tree.nodes.iter().enumerate().filter_map(|(i, n)| {
            (n.role == "AXPopUpButton" && n.label() == spec.trigger && in_card(i)).then_some(i)
        }))?;
        let group = tree.nodes[trigger].parent?;
        if group == card || tree.nodes[group].role != "AXGroup" || !tree.nodes[trigger].enabled {
            return None;
        }
        let primary =
            unique(tree.nodes.iter().enumerate().filter_map(|(i, n)| {
                (n.parent == Some(group) && n.role == "AXButton").then_some(i)
            }))?;
        let button = &tree.nodes[primary];
        (button.enabled && button.label() == spec.primary).then_some(Self {
            card,
            primary,
            trigger,
            spec,
        })
    }

    /// Resolve only on the fresh tree that produced this offer. A menu in
    /// another row, or a second match (even disabled), cannot be selected.
    pub fn item(&self, tree: &AxTree, linked: usize) -> Option<usize> {
        let group = tree.nodes.get(self.trigger)?.parent?;
        let menu = tree.nodes.get(linked)?;
        if !tree.complete
            || menu.role != "AXGroup"
            || menu.label() != self.spec.trigger
            || !path(tree, linked)?.contains(&group)
        {
            return None;
        }
        let item = unique(tree.nodes.iter().enumerate().filter_map(|(i, n)| {
            (n.role == "AXMenuItem"
                && n.label() == self.spec.once
                && path(tree, i)?.contains(&linked))
            .then_some(i)
        }))?;
        tree.nodes[item].enabled.then_some(item)
    }
}

/// Retention is presentation only. A response must observe the complete card
/// again, including its current native elements, before using its old ID.
pub fn retain_while_locked(
    profile: &App,
    interaction: Option<&crate::model::PendingInteraction>,
    locked: bool,
    process: crate::controller::ProcessState,
    accessibility: bool,
) -> bool {
    locked
        && process == crate::controller::ProcessState::Running
        && accessibility
        && !profile.controls().permission_card_prefixes.is_empty()
        && interaction.is_some_and(|i| i.kind == "approval")
}

fn path(tree: &AxTree, mut index: usize) -> Option<Vec<usize>> {
    let mut result = Vec::new();
    for _ in 0..64 {
        if result.contains(&index) {
            return None;
        }
        let node = tree.nodes.get(index)?;
        result.push(index);
        if index == 0 {
            return (node.role == "AXWebArea").then_some(result);
        }
        index = node.parent?;
    }
    None
}

const COMMAND_HEADING: &str = "Allow Claude to run this command?";

/// Some Claude versions name only the heading. Bind the smallest shared
/// container with both decisions, never the entire web area. A heading in
/// ordinary transcript prose is not a source of buttons or menu authority.
fn command_group(tree: &AxTree, heading: usize, split: &str) -> Option<usize> {
    let button = |titles: &[&str]| {
        let index = unique(tree.nodes.iter().enumerate().filter_map(|(i, node)| {
            (node.role == "AXButton" && titles.contains(&node.label())).then_some(i)
        }))?;
        path(tree, index)
    };
    let deny = button(&["Deny"])?;
    let allow = button(&["Always allow", "Allow once", split])?;
    path(tree, heading)?.into_iter().find(|&i| {
        matches!(
            tree.nodes[i].role.as_str(),
            "AXGroup" | "AXDialog" | "AXUnknown"
        ) && deny.contains(&i)
            && allow.contains(&i)
    })
}

pub fn observe(profile: &App, tree: &AxTree) -> Option<Card> {
    if !tree.complete {
        return None;
    }
    let controls = profile.controls();
    let cards: Vec<_> = tree
        .nodes
        .iter()
        .enumerate()
        .filter_map(|(i, node)| {
            (controls
                .permission_card_prefixes
                .iter()
                .any(|prefix| node.label().starts_with(prefix))
                && matches!(node.role.as_str(), "AXGroup" | "AXUnknown" | "AXDialog")
                && path(tree, i).is_some())
            .then_some(i)
        })
        .collect();
    // A named group inside a card is part of that card, not a second one.
    let cards: Vec<_> = cards
        .iter()
        .copied()
        .filter(|&card| {
            path(tree, card)
                .is_some_and(|ancestry| !ancestry[1..].iter().any(|outer| cards.contains(outer)))
        })
        .collect();
    // Never combine decisions from two commands or a sidebar quick-action copy.
    if cards.len() > 1 {
        return None;
    }
    let mut card = cards.first().copied();
    let mut heading_only = false;
    if card.is_none() && profile.app.provider == "claude" {
        let mut headings = tree.nodes.iter().enumerate().filter_map(|(i, node)| {
            let heading = match node.role.as_str() {
                "AXStaticText" => node.value == COMMAND_HEADING || node.label() == COMMAND_HEADING,
                "AXDialog" | "AXGroup" | "AXUnknown" | "AXHeading" => {
                    node.label() == COMMAND_HEADING
                }
                _ => false,
            };
            heading.then_some(i)
        });
        if let Some(first) = headings.next() {
            let group = command_group(tree, first, controls.approval_menu.as_ref()?.primary)?;
            for index in headings {
                if !path(tree, index)?.contains(&group) {
                    return None;
                }
            }
            card = Some(group);
            heading_only = true;
        }
    }
    let options: Vec<_> = tree
        .nodes
        .iter()
        .enumerate()
        .filter_map(|(i, node)| {
            if !node.enabled
                || !controls.approve.matches(node)
                || (heading_only && !matches!(node.label(), "Deny" | "Always allow" | "Allow once"))
            {
                return None;
            }
            let ancestry = path(tree, i)?;
            if card.is_some_and(|card| !ancestry.contains(&card)) {
                return None;
            }
            let subroles: Vec<_> = ancestry
                .iter()
                .take(ancestry.len() - 1)
                .map(|&j| tree.nodes[j].subrole.clone())
                .collect();
            controls.approval_scope.admits(&subroles, true).then_some(i)
        })
        .collect();
    if options.is_empty() {
        return None;
    }
    let mut labels = std::collections::HashSet::new();
    if options
        .iter()
        .any(|&i| !labels.insert(tree.nodes[i].label()))
    {
        return None;
    }
    let prompt = if let Some(card) = card {
        let mut parts = Vec::new();
        for (i, node) in tree.nodes.iter().enumerate() {
            if node.role != "AXStaticText" {
                continue;
            }
            let Some(ancestry) = path(tree, i) else {
                continue;
            };
            if !ancestry.contains(&card)
                || ancestry.iter().any(|&j| {
                    matches!(
                        tree.nodes[j].role.as_str(),
                        "AXButton" | "AXPopUpButton" | "AXMenuItem"
                    )
                })
            {
                continue;
            }
            let text = if node.value.is_empty() {
                node.label()
            } else {
                &node.value
            };
            if !text.trim().is_empty() {
                parts.push(text);
            }
        }
        if heading_only {
            if parts.iter().all(|&text| text == COMMAND_HEADING) {
                return None;
            }
            if !parts.contains(&COMMAND_HEADING) {
                parts.insert(0, COMMAND_HEADING);
            }
        }
        let text = parts.join("\n");
        // Truncation could conceal the command being authorized.
        if text.len() > 64 * 1024 {
            return None;
        }
        if text.is_empty() {
            tree.nodes[card].label().to_owned()
        } else {
            text
        }
    } else {
        format!("{} asks for permission", profile.app.provider)
    };
    Some(Card {
        prompt,
        options,
        named: card.is_some(),
        menu: card
            .filter(|_| !heading_only)
            .and_then(|i| OnceMenu::detect(profile, tree, i)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{desktop_chat::AxNode, profile::CLAUDE_APP};
    #[test]
    fn locked_display_retention_never_survives_process_or_permission_loss() {
        use crate::{controller::ProcessState, model::PendingInteraction};
        let card = PendingInteraction {
            kind: "approval".into(),
            ..Default::default()
        };
        assert!(retain_while_locked(
            &CLAUDE_APP,
            Some(&card),
            true,
            ProcessState::Running,
            true
        ));
        for (locked, process, ax) in [
            (false, ProcessState::Running, true),
            (true, ProcessState::Unknown, true),
            (true, ProcessState::Ended, true),
            (true, ProcessState::Running, false),
        ] {
            assert!(!retain_while_locked(
                &CLAUDE_APP,
                Some(&card),
                locked,
                process,
                ax
            ));
        }
        assert!(!retain_while_locked(
            &CLAUDE_APP,
            None,
            true,
            ProcessState::Running,
            true
        ));
        assert!(!retain_while_locked(
            &crate::profile::CODEX_APP,
            Some(&card),
            true,
            ProcessState::Running,
            true
        ));
    }

    fn fixture() -> AxTree {
        let mut tree = AxTree {
            complete: true,
            nodes: vec![AxNode {
                role: "AXWebArea".into(),
                ..Default::default()
            }],
        };
        for (role, label, parent, enabled) in [
            ("AXGroup", "Permission request: run this command", 0, true),
            ("AXStaticText", "Allow Claude to run this command?", 1, true),
            ("AXStaticText", "Inspect example source files", 1, true),
            (
                "AXStaticText",
                "A nested command cannot be checked before it runs",
                1,
                true,
            ),
            ("AXStaticText", "wc -l example.rs", 1, true),
            ("AXButton", "Deny", 1, true),
            ("AXButton", "Allow once", 1, true),
            ("AXButton", "Yes", 0, true),
        ] {
            tree.nodes.push(AxNode {
                role: role.into(),
                title: label.into(),
                parent: Some(parent),
                enabled,
                ..Default::default()
            });
        }
        tree
    }
    fn split() -> AxTree {
        let mut tree = fixture();
        tree.nodes[7].parent = Some(9);
        tree.nodes[7].title = "Always allow , Switches this session to Accept edits".into();
        for (role, title, parent) in [
            ("AXGroup", "", 1), // 9
            ("AXPopUpButton", "More allow options", 9),
            ("AXGroup", "", 9),
            ("AXGroup", "More allow options", 11), // 12, AXLinkedUIElements
            ("AXGroup", "", 12),
            ("AXMenuItem", "Allow once", 13),
        ] {
            tree.nodes.push(AxNode {
                role: role.into(),
                title: title.into(),
                parent: Some(parent),
                enabled: true,
                ..Default::default()
            });
        }
        tree
    }

    #[test]
    fn closed_split_offers_once_without_opening_and_binds_original_elements() {
        let mut tree = split();
        let elements: Vec<_> = (0..tree.nodes.len()).collect();
        let open = observe(&CLAUDE_APP, &tree).unwrap();
        let targets = open.targets(&tree, &elements);
        assert_eq!(
            targets,
            vec![
                ("Deny".into(), Target::Button(6)),
                (
                    "Allow once".into(),
                    Target::Once {
                        card: 1,
                        primary: 7,
                        trigger: 10
                    }
                ),
            ]
        );
        tree.nodes.truncate(11);
        let closed = observe(&CLAUDE_APP, &tree).unwrap();
        assert_eq!(open, closed);
        for index in [1, 6, 7, 10] {
            let mut changed = elements.clone();
            changed[index] = 100;
            assert_ne!(closed.targets(&tree, &changed), targets);
        }
        tree.nodes[5].title = "a different operation".into();
        assert_ne!(observe(&CLAUDE_APP, &tree).unwrap().prompt, open.prompt);
    }

    #[test]
    fn direct_once_wins_and_unknown_or_ambiguous_splits_never_offer_once() {
        let mut tree = split();
        tree.nodes[7].title = "Allow once".into();
        tree.nodes[14].title = "Always allow Switches this session to Accept edits".into();
        let card = observe(&CLAUDE_APP, &tree).unwrap();
        assert_eq!(card.options, vec![6, 7]);
        assert!(card.menu.is_none());
        for change in 0..9 {
            let mut tree = split();
            match change {
                0 => tree.nodes[1].title.clear(),
                1 => tree.nodes[7].title = "Unknown".into(),
                2 => tree.nodes[7].parent = Some(1),
                3 => tree.nodes[10].enabled = false,
                4 => tree.nodes[10].parent = Some(0),
                5 => tree.nodes.push(tree.nodes[10].clone()),
                6 => tree.nodes.push(tree.nodes[7].clone()),
                7 => tree.nodes[10].title.push('!'),
                _ => {
                    tree.nodes[7].title = "Allow once".into();
                    tree.nodes[7].enabled = false;
                }
            }
            assert!(
                observe(&CLAUDE_APP, &tree).unwrap().menu.is_none(),
                "{change}"
            );
        }
    }

    #[test]
    fn only_the_enabled_once_item_in_the_linked_group_can_be_pressed() {
        let mut tree = split();
        let menu = observe(&CLAUDE_APP, &tree).unwrap().menu.unwrap();
        assert_eq!(menu.item(&tree, 12), Some(14));
        assert_eq!(menu.item(&tree, 11), None);
        tree.nodes[14].title = "Always allow".into();
        assert_eq!(menu.item(&tree, 12), None);
        tree.nodes[14].title = "Allow once".into();
        tree.nodes[14].enabled = false;
        assert_eq!(menu.item(&tree, 12), None);
        tree.nodes.push(tree.nodes[14].clone());
        tree.nodes[14].enabled = true;
        assert_eq!(menu.item(&tree, 12), None);
        tree.nodes.pop();
        tree.nodes[12].parent = Some(1);
        assert_eq!(menu.item(&tree, 12), None);
        tree.nodes[12].parent = Some(11);
        tree.nodes[14].parent = Some(9);
        assert_eq!(menu.item(&tree, 12), None);
        tree.nodes[14].parent = Some(14);
        assert_eq!(menu.item(&tree, 12), None);
    }

    #[test]
    fn command_card_projects_context_and_only_its_enabled_decisions() {
        let mut tree = fixture();
        let card = observe(&CLAUDE_APP, &tree).unwrap();
        assert_eq!(card.options, vec![6, 7]);
        assert!(card.prompt.contains("wc -l example.rs"));
        assert!(card.prompt.contains("nested command"));
        assert!(!card.prompt.contains("Allow once"));
        tree.nodes[7].enabled = false;
        assert_eq!(observe(&CLAUDE_APP, &tree).unwrap().options, vec![6]);
        tree.nodes[6].enabled = false;
        assert!(observe(&CLAUDE_APP, &tree).is_none());
    }
    #[test]
    fn unnamed_command_group_keeps_scope_and_only_its_visible_choices() {
        let mut tree = fixture();
        tree.nodes[1].title.clear();
        tree.nodes[2].value = std::mem::take(&mut tree.nodes[2].title);
        tree.nodes[4].title = "Session only: Bash(wc *)".into();
        // A separate Yes button in the same wrapper is not a command decision.
        tree.nodes[8].parent = Some(1);
        tree.nodes[7].title = "Always allow".into();
        for (role, title, parent) in [
            ("AXButton", "Add note", 1),
            ("AXStaticText", "Add note", 9),
            ("AXPopUpButton", "More allow options", 1),
        ] {
            tree.nodes.push(AxNode {
                role: role.into(),
                title: title.into(),
                parent: Some(parent),
                enabled: true,
                ..Default::default()
            });
        }
        let card = observe(&CLAUDE_APP, &tree).unwrap();
        assert!(card.named && card.menu.is_none());
        assert_eq!(
            card.prompt,
            "Allow Claude to run this command?\nInspect example source files\nSession only: Bash(wc *)\nwc -l example.rs"
        );
        assert_eq!(card.options, vec![6, 7]);
        tree.nodes[7].enabled = false;
        assert_eq!(observe(&CLAUDE_APP, &tree).unwrap().options, vec![6]);
        tree.nodes[7].parent = Some(0);
        assert!(observe(&CLAUDE_APP, &tree).is_none());
        tree.nodes[7].parent = Some(1);
        tree.nodes.push(tree.nodes[6].clone());
        assert!(observe(&CLAUDE_APP, &tree).is_none());
    }

    #[test]
    fn changed_command_is_a_different_decision_even_with_identical_buttons() {
        let mut tree = fixture();
        let first = observe(&CLAUDE_APP, &tree).unwrap();
        tree.nodes[5].title = "wc -l other.rs".into();
        assert_ne!(observe(&CLAUDE_APP, &tree).unwrap(), first);
        tree.complete = false;
        assert!(observe(&CLAUDE_APP, &tree).is_none());
    }
    #[test]
    fn legacy_cards_keep_exact_vocabulary_and_scope() {
        let mut tree = fixture();
        tree.nodes[1].title.clear();
        tree.nodes[8].title = "Allow once for everything".into();
        assert_eq!(observe(&CLAUDE_APP, &tree).unwrap().options, vec![6, 7]);
        assert!(observe(&crate::profile::CODEX_APP, &tree).is_none());
        tree.nodes[1].subrole = "AXLandmarkMain".into();
        assert_eq!(
            observe(&crate::profile::CODEX_APP, &tree).unwrap().options,
            vec![6, 7]
        );
        tree.nodes[1].subrole = "AXLandmarkComplementary".into();
        assert!(observe(&crate::profile::CODEX_APP, &tree).is_none());
    }

    /// Claude's computer-use access card (ADR 0020) is a group named for
    /// the request, with an inner group for its heading; its allow buttons
    /// carry scope words rather than "Allow once".
    fn computer_use_fixture(allow: &str) -> AxTree {
        let mut tree = AxTree {
            complete: true,
            nodes: vec![AxNode {
                role: "AXWebArea".into(),
                ..Default::default()
            }],
        };
        for (role, label, parent) in [
            ("AXGroup", "Claude wants to use Example on your computer", 0),
            ("AXGroup", "Claude wants to use Example on your computer", 1),
            ("AXStaticText", "Claude wants to use Example", 2),
            ("AXStaticText", "To open the example window", 2),
            ("AXButton", "Deny", 1),
            ("AXButton", allow, 1),
        ] {
            tree.nodes.push(AxNode {
                role: role.into(),
                title: label.into(),
                parent: Some(parent),
                enabled: true,
                ..Default::default()
            });
        }
        tree
    }

    #[test]
    fn computer_use_access_card_is_named_and_offers_its_allow_buttons() {
        for allow in [
            "Allow for this session",
            "Allow session",
            "Always allow",
            "Allow for all tasks",
        ] {
            let card = observe(&CLAUDE_APP, &computer_use_fixture(allow)).unwrap();
            assert!(card.named, "{allow}");
            assert_eq!(card.options, vec![5, 6], "{allow}");
            assert!(card.prompt.contains("Claude wants to use Example"));
            assert!(card.prompt.contains("To open the example window"));
            assert!(!card.prompt.contains(allow));
        }
        // Codex never shows this card; its profile does not name it.
        assert!(
            !observe(&crate::profile::CODEX_APP, &computer_use_fixture("Deny"))
                .is_some_and(|card| card.named)
        );
    }

    #[test]
    fn two_sibling_cards_stay_ambiguous_even_with_nested_names() {
        let mut tree = computer_use_fixture("Allow for this session");
        let copy: Vec<_> = tree.nodes[1..].to_vec();
        let base = tree.nodes.len();
        for mut node in copy {
            node.parent = node.parent.map(|p| if p == 0 { 0 } else { p - 1 + base });
            tree.nodes.push(node);
        }
        assert!(observe(&CLAUDE_APP, &tree).is_none());
    }

    #[test]
    fn ambiguity_and_detached_or_cyclic_controls_never_offer_a_grant() {
        let mut tree = fixture();
        tree.nodes.push(tree.nodes[1].clone());
        assert!(observe(&CLAUDE_APP, &tree).is_none());
        tree.nodes.pop();
        tree.nodes[6].parent = Some(6);
        tree.nodes[7].parent = None;
        assert!(observe(&CLAUDE_APP, &tree).is_none());
    }
}
