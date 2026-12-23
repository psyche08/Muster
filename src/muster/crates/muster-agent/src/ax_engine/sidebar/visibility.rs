//! Claude leaves the same "Show sidebar" button in both states. The
//! controls around it, not the name alone, prove which state we observed.
use super::*;
use nested::Toggle;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Visibility {
    Collapsed,
    Expanded,
}

pub fn observe<H: AxHost + ?Sized>(
    host: &mut H,
    controls: &Controls,
    budget: Duration,
) -> Option<(Visibility, Toggle<NodeRef>)> {
    controls.in_window()?.disclosure?;
    let start = std::time::Instant::now();
    let mut plan = Shell::new(
        Rules {
            controls,
            one_window: true,
            skip_main: true,
        },
        |_: &AxNode| None,
    );
    let shell = host
        .capture(None, Reading::Shell, budget, &mut |tree: &AxTree, i| {
            plan.descent(tree, i)
        })
        .ok()?;
    let [region] = plan.navigation.as_slice() else {
        return None;
    };
    if !shell.complete() || plan.provider_unavailable {
        return None;
    }
    let web = shell
        .tree
        .ancestors(*region)
        .find(|&a| shell.tree.nodes[a].role == "AXWebArea")?;
    crate::claude_identity::session_from_url(&shell.tree.nodes[web].url)?;
    let area = host
        .capture(
            Some(shell.node_ref(*region)?),
            Reading::List,
            budget.saturating_sub(start.elapsed()),
            &mut |_: &AxTree, _| Descent::Enter,
        )
        .ok()?;
    if !area.complete() {
        return None;
    }
    let nodes = &area.tree.nodes;
    let mut buttons = nodes.iter().enumerate().filter(|(_, n)| {
        n.role == "AXButton" && matches!(n.label(), "Show sidebar" | "Hide sidebar")
    });
    let (i, button) = buttons.next()?;
    if buttons.next().is_some()
        || button.description != button.title
        || !button.url.is_empty()
        || area.facts[i].enabled != Some(true)
    {
        return None;
    }
    let mut rows = nodes
        .iter()
        .filter(|n| matches!(n.role.as_str(), "AXButton" | "AXRow" | "AXLink"));
    if !std::ptr::eq(rows.next()?, button)
        || !["Back", "Forward"].into_iter().all(|name| {
            rows.next()
                .is_some_and(|n| n.role == "AXButton" && n.label() == name)
        })
    {
        return None;
    }
    let mode = nodes
        .iter()
        .any(|n| n.role == "AXRadioGroup" && n.label() == "Mode");
    let state = match (rows.next(), mode) {
        (None, false)
            if button.title == "Show sidebar"
                && nodes
                    .iter()
                    .all(|n| matches!(n.role.as_str(), "AXGroup" | "AXButton")) =>
        {
            Visibility::Collapsed
        }
        (Some(_), true) => Visibility::Expanded,
        _ => return None,
    };
    let control = area.node_ref(i)?;
    host.pressable(control).then(|| {
        (
            state,
            Toggle {
                control,
                name: button.title.clone(),
            },
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ax_engine::host::replay::ReplayHost, desktop_chat::tests::tree, profile::CLAUDE};
    const RAIL: &str = r#"AXWindow/AXStandardWindow
  AXWebArea url="https://claude.ai/epitaxy/local_00000000-0000-4000-8000-000000000001"
    AXGroup/AXLandmarkComplementary title="Sidebar"
      AXGroup
        AXButton title="Show sidebar" desc="Show sidebar"
      AXGroup
        AXButton title="Back"
        AXButton title="Forward""#;
    fn state(dump: &str) -> Option<Visibility> {
        let mut host = ReplayHost::new(vec![tree(dump)]);
        observe(&mut host, &CLAUDE, Duration::from_secs(1)).map(|(s, _)| s)
    }
    #[test]
    fn one_label_two_layouts() {
        assert_eq!(state(RAIL), Some(Visibility::Collapsed));
        let full =
            format!("{RAIL}\n      AXRadioGroup title=\"Mode\"\n      AXLink title=\"Example\"");
        assert_eq!(state(&full), Some(Visibility::Expanded));
        assert_eq!(
            state(&full.replace("Show sidebar", "Hide sidebar")),
            Some(Visibility::Expanded)
        );
        assert_eq!(state(&RAIL.replace("Show sidebar", "Hide sidebar")), None);
        assert_eq!(state(&full.replace("Mode", "Other")), None);
        assert_eq!(
            state(&full.replace(
                "AXLink title=\"Example\"",
                "AXButton title=\"Show sidebar\""
            )),
            None
        );
        assert_eq!(state(&RAIL.replace("Forward", "Reload")), None);
        assert_eq!(state(&RAIL.replace("epitaxy/", "chat/")), None);
        assert_eq!(state(&RAIL.replace("Sidebar", "Other")), None);
        assert_eq!(
            state(&format!(
                "{RAIL}\n    AXGroup/AXLandmarkNavigation title=\"Sidebar\""
            )),
            None
        );
    }
}
