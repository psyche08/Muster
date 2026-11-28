//! The Claude nested-session controls recorded for ADR 0343 D12.
use super::*;
use crate::profile::Disclosure;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NestedSession {
    pub child: String,
    pub parent: String,
    pub child_desktop: String,
    pub parent_desktop: String,
    pub child_title: String,
    pub parent_title: String,
    pub provenance: String,
}

/// Keep the observed accessible name so a toggle which changed state
/// before dispatch cannot perform the opposite action.
pub struct Toggle<C> {
    pub control: C,
    pub name: String,
}
pub enum State<C> {
    Collapsed(Toggle<C>),
    Expanded(Toggle<C>, Option<C>),
}

fn collapsed_name(rule: Disclosure, name: &str, parent: &str) -> bool {
    let Some(counts) = name
        .strip_prefix(rule.show)
        .and_then(|s| s.strip_suffix(parent))
        .and_then(|s| s.strip_suffix(' '))
    else {
        return false;
    };
    let mut parts = counts.split(", ");
    fn counted(text: &str, labels: &[&str]) -> bool {
        text.split_once(' ').is_some_and(|(n, label)| {
            !n.is_empty()
                && n.bytes().all(|b| b.is_ascii_digit())
                && n.parse::<u32>().is_ok_and(|n| n > 0)
                && labels.contains(&label)
        })
    }
    if !counted(parts.next().unwrap_or_default(), rule.sessions) {
        return false;
    }
    let mut rest = parts.peekable();
    if rest.peek().is_some_and(|s| counted(s, rule.pending)) {
        rest.next();
    }
    if rest.peek().is_some_and(|s| counted(s, rule.unread)) {
        rest.next();
    }
    rest.next().is_none()
}

fn matches_link(capture: &Capture, index: usize, title: &str, provenance: Option<&str>) -> bool {
    let node = &capture.tree.nodes[index];
    if node.role != "AXLink" || !node.url.is_empty() {
        return false;
    }
    let (Some(labels), ..) = native_sidebar::read_label(&Label { capture, index }) else {
        return false;
    };
    labels.last().is_some_and(|text| text == title)
        && provenance.is_none_or(|p| labels.iter().filter(|s| s.as_str() == p).count() == 1)
        && native_sidebar::title_matches(
            true,
            title,
            true,
            &node.title,
            &node.description,
            Some(&labels),
        )
}

/// In the recording the parent's row and the group containing its child
/// rows are siblings. A passive keyboard hint can sit between them.
fn child_group(tree: &AxTree, parent: usize) -> Option<usize> {
    let row = tree.ancestors(parent).nth(1)?;
    let siblings = &tree.nodes[tree.nodes[row].parent?].children;
    let next = siblings.iter().position(|&i| i == row)? + 1;
    let mut groups = siblings.get(next..)?.iter().copied();
    let mut group = groups.next()?;
    if tree.nodes[group].role == "AXGroup"
        && matches!(tree.nodes[group].children.as_slice(), [i] if tree.nodes[*i].role == "AXStaticText")
    {
        group = groups.next()?;
    }
    (tree.nodes[group].role == "AXGroup").then_some(group)
}

pub fn observe<H: AxHost + ?Sized>(
    host: &mut H,
    controls: &Controls,
    target: &NestedSession,
    is_session_page: impl Fn(&str) -> bool,
    budget: Duration,
) -> Option<State<NodeRef>> {
    let disclosure = controls.in_window()?.disclosure?;
    let started = std::time::Instant::now();
    let mut plan = Shell::new(
        Rules {
            controls,
            one_window: true,
            skip_main: true,
        },
        |_: &AxNode| None,
    );
    let shell = host
        .capture(None, Reading::Shell, budget, &mut |t: &AxTree, i| {
            plan.descent(t, i)
        })
        .ok()?;
    let [region] = plan.navigation.as_slice() else {
        return None;
    };
    if !shell.complete()
        || !shell
            .tree
            .ancestors(*region)
            .find(|&a| shell.tree.nodes[a].role == "AXWebArea")
            .is_some_and(|a| is_session_page(&shell.tree.nodes[a].url))
    {
        return None;
    }
    let area = host
        .capture(
            Some(shell.node_ref(*region)?),
            Reading::List,
            budget.saturating_sub(started.elapsed()),
            &mut |_: &AxTree, _| Descent::Enter,
        )
        .ok()?;
    if !area.complete() {
        return None;
    }
    let tree = &area.tree;
    let mut parents =
        (0..tree.nodes.len()).filter(|&i| matches_link(&area, i, &target.parent_title, None));
    let parent = parents.next()?;
    if parents.next().is_some() {
        return None;
    }
    let hide = format!("{}{}", disclosure.hide, target.parent_title);
    let mut toggles = tree.preorder(parent).into_iter().filter(|&i| {
        let n = &tree.nodes[i];
        n.role == "AXButton"
            && tree.ancestors(i).find(|&a| tree.nodes[a].role == "AXLink") == Some(parent)
            && (n.label() == hide || collapsed_name(disclosure, n.label(), &target.parent_title))
    });
    let index = toggles.next()?;
    let control = area.node_ref(index)?;
    if toggles.next().is_some() || !host.pressable(control) {
        return None;
    }
    let toggle = Toggle {
        control,
        name: tree.nodes[index].label().to_owned(),
    };
    let mut children = (0..tree.nodes.len())
        .filter(|&i| matches_link(&area, i, &target.child_title, Some(&target.provenance)));
    let child = children.next();
    if children.next().is_some() {
        return None;
    }
    if toggle.name != hide {
        return child.is_none().then_some(State::Collapsed(toggle));
    }
    let child = match child {
        Some(i) => {
            if tree.ancestors(i).nth(2) != Some(child_group(tree, parent)?) {
                return None;
            }
            let row = area.node_ref(i)?;
            if !host.pressable(row) {
                return None;
            }
            Some(row)
        }
        None => None,
    };
    Some(State::Expanded(toggle, child))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ax_engine::host::replay::ReplayHost, desktop_chat::tests::tree, profile::CLAUDE};
    const CLOSED: &str = include_str!("../../../tests/fixtures/ax/claude-parent-collapsed.dump");
    const OPEN: &str = include_str!("../../../tests/fixtures/ax/claude-parent-expanded.dump");

    fn state(dump: &str) -> Option<State<NodeRef>> {
        let mut host = ReplayHost::new(vec![tree(dump)]);
        let target = NestedSession {
            child: "child".into(),
            parent: "parent".into(),
            child_desktop: "child-desktop".into(),
            parent_desktop: "parent-desktop".into(),
            child_title: "Child B".into(),
            parent_title: "Example parent".into(),
            provenance: "Started by Claude from Example parent".into(),
        };
        observe(
            &mut host,
            &CLAUDE,
            &target,
            |url| crate::claude_identity::session_from_url(url).is_some(),
            Duration::from_secs(2),
        )
    }

    #[test]
    fn nested_recordings_bind_toggle_and_child() {
        assert!(matches!(state(CLOSED), Some(State::Collapsed(_))));
        assert!(matches!(state(OPEN), Some(State::Expanded(_, Some(_)))));
        assert!(matches!(
            state(&OPEN.replace("Child B", "Absent")),
            Some(State::Expanded(_, None))
        ));
        assert!(state(&OPEN.replace("Child C", "Child B")).is_none());
        assert!(matches!(
            state(&OPEN.replace(
                "Started by Claude from Example parent",
                "Started by Claude from Other"
            )),
            Some(State::Expanded(_, None))
        ));
        assert!(
            state(&CLOSED.replace("Show 4 nested sessions", "Show all nested sessions")).is_none()
        );
        assert!(state(&CLOSED.replace("AXLink title=", "AXGroup title=")).is_none());
        assert!(state(&CLOSED.replace("claude.ai/epitaxy/", "claude.ai/chat/")).is_none());
    }
}
