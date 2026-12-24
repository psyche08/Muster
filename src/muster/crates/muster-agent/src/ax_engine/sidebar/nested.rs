//! The Claude nested-session controls recorded for archived ADR 0343 D12.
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

/// Content-free evidence from one observation. Stage names and numbers
/// are safe to print even when session titles and registry IDs are private.
#[derive(Default, Debug)]
pub struct Evidence {
    pub stage: &'static str,
    pub registry_ms: u128,
    pub shell_ms: u128,
    pub list_ms: u128,
    pub shell_nodes: usize,
    pub regions: usize,
    pub list_nodes: usize,
    pub stop: Option<ScanStop>,
    pub capture_failure: Option<AxFailure>,
    pub links: usize,
    pub links_with_url: usize,
    pub parent_texts: usize,
    pub parent_rows: usize,
    pub parent_buttons: usize,
    pub disclosures: usize,
    pub child_titles: usize,
    pub child_with_provenance: usize,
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

fn link_labels(capture: &Capture, index: usize, title: &str) -> Option<Vec<String>> {
    let node = &capture.tree.nodes[index];
    if node.role != "AXLink" || !node.url.is_empty() {
        return None;
    }
    let labels = native_sidebar::read_label(&Label { capture, index }).0?;
    (labels.last().is_some_and(|text| text == title)
        && native_sidebar::title_matches(
            true,
            title,
            true,
            &node.title,
            &node.description,
            Some(&labels),
        ))
    .then_some(labels)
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
    evidence: &mut Evidence,
) -> Option<State<NodeRef>> {
    evidence.stage = "profile";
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
    evidence.stage = "shell_capture";
    let shell = host
        .capture(None, Reading::Shell, budget, &mut |t: &AxTree, i| {
            plan.descent(t, i)
        })
        .inspect_err(|failure| evidence.capture_failure = Some(*failure))
        .ok()?;
    evidence.shell_ms = started.elapsed().as_millis();
    evidence.shell_nodes = shell.tree.nodes.len();
    evidence.regions = plan.navigation.len();
    evidence.stop = shell.stop;
    if !shell.complete() {
        return None;
    }
    evidence.stage = "sidebar_regions";
    let [region] = plan.navigation.as_slice() else {
        return None;
    };
    evidence.stage = "sidebar_web_area";
    let web = shell
        .tree
        .ancestors(*region)
        .find(|&a| shell.tree.nodes[a].role == "AXWebArea")?;
    evidence.stage = "session_page";
    if !is_session_page(&shell.tree.nodes[web].url) {
        return None;
    }
    evidence.stage = "list_capture";
    let list_start = std::time::Instant::now();
    let area = host
        .capture(
            Some(shell.node_ref(*region)?),
            Reading::List,
            budget.saturating_sub(started.elapsed()),
            &mut |_: &AxTree, _| Descent::Enter,
        )
        .inspect_err(|failure| evidence.capture_failure = Some(*failure))
        .ok()?;
    evidence.list_ms = list_start.elapsed().as_millis();
    evidence.list_nodes = area.tree.nodes.len();
    evidence.stop = area.stop;
    if !area.complete() {
        return None;
    }
    let tree = &area.tree;
    evidence.stage = "parent_rows";
    let mut parent = None;
    for (i, n) in tree.nodes.iter().enumerate() {
        if n.role == "AXStaticText"
            && (n.value == target.parent_title || n.title == target.parent_title)
        {
            evidence.parent_texts += 1;
        }
        if n.role != "AXLink" {
            continue;
        }
        evidence.links += 1;
        evidence.links_with_url += usize::from(!n.url.is_empty());
        if link_labels(&area, i, &target.parent_title).is_some() {
            evidence.parent_rows += 1;
            parent = Some(i);
        }
    }
    if evidence.parent_rows != 1 {
        return None;
    }
    let parent = parent?;
    let hide = format!("{}{}", disclosure.hide, target.parent_title);
    evidence.stage = "disclosure_names";
    let mut index = None;
    for i in tree.preorder(parent) {
        let n = &tree.nodes[i];
        if n.role == "AXButton"
            && tree.ancestors(i).find(|&a| tree.nodes[a].role == "AXLink") == Some(parent)
        {
            evidence.parent_buttons += 1;
            if n.label() == hide || collapsed_name(disclosure, n.label(), &target.parent_title) {
                evidence.disclosures += 1;
                index = Some(i);
            }
        }
    }
    if evidence.disclosures != 1 {
        return None;
    }
    evidence.stage = "disclosure_pressable";
    let index = index?;
    let control = area.node_ref(index)?;
    if !host.pressable(control) {
        return None;
    }
    let toggle = Toggle {
        control,
        name: tree.nodes[index].label().to_owned(),
    };
    evidence.stage = "child_rows";
    let mut child = None;
    for i in 0..tree.nodes.len() {
        if let Some(labels) = link_labels(&area, i, &target.child_title) {
            evidence.child_titles += 1;
            if labels
                .iter()
                .filter(|text| text.as_str() == target.provenance)
                .count()
                == 1
            {
                evidence.child_with_provenance += 1;
                child = Some(i);
            }
        }
    }
    if evidence.child_with_provenance > 1 {
        return None;
    }
    if toggle.name != hide {
        evidence.stage = if child.is_some() {
            "collapsed_with_child"
        } else {
            "collapsed"
        };
        return child.is_none().then_some(State::Collapsed(toggle));
    }
    let child = match child {
        Some(i) => {
            evidence.stage = "child_group";
            if tree.ancestors(i).nth(2) != Some(child_group(tree, parent)?) {
                return None;
            }
            evidence.stage = "child_pressable";
            let row = area.node_ref(i)?;
            if !host.pressable(row) {
                return None;
            }
            evidence.stage = "expanded";
            Some(row)
        }
        None => {
            evidence.stage = if evidence.child_titles == 0 {
                "child_title_absent"
            } else {
                "child_provenance_absent"
            };
            None
        }
    };
    Some(State::Expanded(toggle, child))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ax_engine::host::replay::ReplayHost, desktop_chat::tests::tree, profile::CLAUDE};
    const CLOSED: &str = include_str!("../../../tests/fixtures/ax/claude-parent-collapsed.dump");
    const OPEN: &str = include_str!("../../../tests/fixtures/ax/claude-parent-expanded.dump");

    fn inspect(dump: &str, evidence: &mut Evidence) -> Option<State<NodeRef>> {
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
            evidence,
        )
    }

    fn state(dump: &str) -> Option<State<NodeRef>> {
        inspect(dump, &mut Evidence::default())
    }

    #[test]
    fn nested_evidence_distinguishes_capture_identity_and_row_failures() {
        for (dump, stage) in [
            (
                CLOSED.replace("claude.ai/epitaxy/", "claude.ai/chat/"),
                "session_page",
            ),
            (CLOSED.replace("Example parent", "Other"), "parent_rows"),
            (
                CLOSED.replace("Show 4 nested sessions", "Show all nested sessions"),
                "disclosure_names",
            ),
            (
                OPEN.replace(
                    "Started by Claude from Example parent",
                    "Started by Claude from Other",
                ),
                "child_provenance_absent",
            ),
            (OPEN.replace("Child C", "Child B"), "child_rows"),
        ] {
            let mut evidence = Evidence::default();
            let _ = inspect(&dump, &mut evidence);
            assert_eq!(evidence.stage, stage);
        }
    }

    #[test]
    fn nested_recordings_bind_toggle_and_child() {
        assert!(matches!(state(CLOSED), Some(State::Collapsed(_))));
        assert!(matches!(state(OPEN), Some(State::Expanded(_, Some(_)))));
        let idle = include_str!("../../../tests/fixtures/ax/claude-parent-expanded-idle.dump");
        assert!(matches!(state(idle), Some(State::Expanded(_, Some(_)))));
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
