//! Exact title matching for native Agent sidebar controls. A match only
//! selects a candidate; the controller must still verify the opened session ID.

/// A local Code request may change modes through the session sidebar only
/// when the enclosing Claude page is positively identified as Chat.
pub fn claude_chat_page(raw: &str) -> bool {
    url::Url::parse(raw).is_ok_and(|u| {
        u.scheme() == "https"
            && u.host_str() == Some("claude.ai")
            && (matches!(u.path(), "/new" | "/recents" | "/chats")
                || ["/chat/", "/project/"]
                    .iter()
                    .any(|prefix| u.path().starts_with(prefix)))
    })
}

/// Native session IDs avoid sidebar pagination and generated titles. This route
/// only requests navigation: callers must guard the OS action and resolve the
/// resulting surface to the exact catalog ID before any mutation.
pub fn exact_session_route(provider: &str, session: &str) -> Option<String> {
    let uuid = match provider {
        "claude" => session.strip_prefix("local_")?,
        "codex" => session,
        _ => return None,
    };
    let canonical_uuid = uuid.len() == 36
        && uuid.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
            }
        });
    canonical_uuid.then(|| match provider {
        "claude" => format!("claude://code/continue?session={session}"),
        _ => format!("codex://threads/{session}"),
    })
}

/// Resolve provider-native App identity without starting or resuming a CLI.
/// A missing/ambiguous Claude registry mapping withholds the exact route.
pub fn catalog_session_route(provider: &str, session: &str) -> Option<String> {
    let native = match provider {
        "claude" => {
            crate::claude::desktop_navigation_id(&crate::claude::desktop_registry()?, session)?
        }
        "codex" => session.to_owned(),
        _ => return None,
    };
    exact_session_route(provider, &native)
}

/// Exact thread URLs exposed by the Codex app shell and session links.
pub fn codex_thread_id(raw: &str) -> Option<String> {
    let url = url::Url::parse(raw).ok()?;
    let id = match (url.scheme(), url.host_str()) {
        ("codex", Some("threads")) => url.path().strip_prefix('/')?,
        ("app", Some("-")) => {
            let path = url.fragment().unwrap_or(url.path());
            path.strip_prefix("/thread/")
                .or_else(|| path.strip_prefix("/threads/"))?
        }
        _ => return None,
    };
    crate::viewer::is_uuid(id).then(|| id.to_ascii_lowercase())
}

/// OS adapters expose only the attributes needed to read a button's label.
/// AXPress is deliberately not a boundary: Electron exposes it on groups
/// that merely wrap a static title. Nested controls remain boundaries by role.
pub trait LabelNode: Clone + PartialEq {
    fn role(&self) -> String;
    fn text(&self) -> Option<String>;
    fn children(&self) -> Vec<Self>;
}

pub fn read_label<N: LabelNode>(control: &N) -> (Option<Vec<String>>, usize, usize, &'static str) {
    let started = std::time::Instant::now();
    let mut pending = control.children();
    let mut seen = Vec::new();
    let mut labels = Vec::new();
    let mut skipped = 0;
    while let Some(node) = pending.pop() {
        if seen.len() >= 64 || started.elapsed() >= std::time::Duration::from_millis(100) {
            return (None, seen.len(), skipped, "budget");
        }
        if seen.contains(&node) {
            continue;
        }
        seen.push(node.clone());
        match node.role().as_str() {
            "AXStaticText" => {
                let Some(value) = node.text() else {
                    return (None, seen.len(), skipped, "unreadable_text");
                };
                if !value.trim().is_empty() {
                    labels.push(value);
                }
            }
            "AXGroup" => pending.extend(node.children()),
            "AXButton" | "AXLink" | "AXRow" | "AXPopUpButton" | "AXMenu" => skipped += 1,
            _ => {}
        }
    }
    (Some(labels), seen.len(), skipped, "complete")
}

/// Whether a row's passive child labels are read to find its exact title.
/// A row already named exactly `expected` needs no read. A session row is a
/// button or, since Claude 6.28899, a link whose name joins the title with
/// its status and pull-request labels (ADR 0006); a link was once never
/// read, so such a row could not match. With `exact_navigation` a named row
/// is read only when its name contains the title.
pub fn reads_row_labels(
    standalone_title: bool,
    expected: &str,
    unique: bool,
    role: &str,
    title: &str,
    description: &str,
    exact_navigation: bool,
) -> bool {
    standalone_title
        && unique
        && matches!(role, "AXButton" | "AXLink")
        && title != expected
        && description != expected
        && (!exact_navigation || title.is_empty() || title.contains(expected))
}

/// Whether a title can find a session's row at all: it is stated, and no
/// other session of the app carries it. A title that fails this matches
/// no row, however many rows read the same.
pub fn title_usable(title: &str, unique: bool) -> bool {
    unique && !title.trim().is_empty()
}

/// Whether a sidebar row names `expected`. With `standalone_title` (see
/// [`crate::profile::SessionList`]), a row whose name carries a status also
/// matches through one exact title plus recognized status/provenance text.
/// A row with metadata must be named either the title followed by its
/// metadata, or the visual-order join of all its labels, status included.
pub fn title_matches(
    standalone_title: bool,
    expected: &str,
    unique: bool,
    title: &str,
    description: &str,
    standalone_text: Option<&[String]>,
) -> bool {
    if !title_usable(expected, unique) {
        return false;
    }
    if title == expected || description == expected {
        return true;
    }
    // Only passive children of this row may supply the exact title. A
    // recognized badge is not authority: the catalog must be unique and the
    // controller still resolves the opened session ID before any mutation.
    if !standalone_title {
        return false;
    }
    let Some(labels) = standalone_text else {
        return false;
    };
    if labels
        .iter()
        .filter(|label| label.as_str() == expected)
        .count()
        != 1
    {
        return false;
    }
    let mut composite = expected.to_owned();
    let mut has_metadata = false;
    // read_label traverses siblings in reverse visual order. Reconstruct
    // the complete name, not a prefix/suffix guess, for rows with metadata.
    for label in labels
        .iter()
        .rev()
        .filter(|label| label.as_str() != expected)
    {
        if status_label(label) {
            continue;
        }
        if !metadata_label(label) {
            return false;
        }
        has_metadata = true;
        composite.push(' ');
        composite.push_str(label);
    }
    // Claude may instead name the row with every passive label, status
    // included, joined in visual order (ADR 0006). Each label passed the
    // checks above; this is the same exact comparison against that join.
    !has_metadata
        || title == composite
        || title
            == labels
                .iter()
                .rev()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(" ")
}

/// Claude can append the registered working folder after the status.
/// Passive labels arrive in reverse visual order. Require the exact full
/// accessible name and never infer a folder from the row itself.
pub(crate) fn workspace_row(
    expected: &str,
    unique: bool,
    workspace: &str,
    title: &str,
    labels: Option<&[String]>,
) -> bool {
    let Some(labels) = labels else { return false };
    if !title_usable(expected, unique) || workspace.is_empty() || workspace == expected {
        return false;
    }
    match labels {
        [folder, name] if name == expected && folder == workspace => {
            title == format!("{expected} {workspace}")
        }
        [folder, status, name]
            if name == expected
                && folder == workspace
                && status != expected
                && status_label(status) =>
        {
            title == format!("{expected} {status} {workspace}")
        }
        _ => false,
    }
}

fn status_label(label: &str) -> bool {
    matches!(
        label,
        "Idle" | "Working" | "Running" | "Awaiting input" | "Unread response"
    )
}

fn metadata_label(label: &str) -> bool {
    if label.chars().any(char::is_control) {
        return false;
    }
    // A row with a single pull request names its state without a count
    // (ADR 0006); the counted forms are checked below.
    if matches!(label, "SSH" | "Open" | "Merged" | "Merge conflicts")
        || ["Started by Claude from ", "Forked from "]
            .iter()
            .any(|prefix| {
                label
                    .strip_prefix(prefix)
                    .is_some_and(|origin| !origin.trim().is_empty())
            })
        || label
            .strip_suffix(" · Offline")
            .is_some_and(|workspace| !workspace.trim().is_empty())
    {
        return true;
    }
    let Some(count) = label
        .strip_prefix("Open · ")
        .or_else(|| label.strip_prefix("Merged · "))
        .or_else(|| label.strip_prefix("Merge conflicts · "))
    else {
        return false;
    };
    let Some((number, noun)) = count.split_once(' ') else {
        return false;
    };
    let Ok(number) = number.parse::<u32>() else {
        return false;
    };
    number > 0
        && count == format!("{number} {noun}")
        && noun
            == if number == 1 {
                "pull request"
            } else {
                "pull requests"
            }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TITLE: &str = "示例应用导航任务续";

    #[test]
    fn a_link_row_named_with_its_status_and_badge_is_read_and_matches() {
        // Recorded shape, Claude 6.28899.6: AXLink > AXGroup > three texts.
        let name = format!("{TITLE} Unread response Merged · 2 pull requests");
        let labels: Vec<String> = [
            "Merged · 2 pull requests".into(),
            "Unread response".into(),
            TITLE.into(),
        ]
        .into();
        for role in ["AXLink", "AXButton"] {
            assert!(reads_row_labels(
                true, TITLE, true, role, &name, &name, true
            ));
        }
        assert!(title_matches(
            true,
            TITLE,
            true,
            &name,
            &name,
            Some(&labels)
        ));
        // Without the read the same row cannot match: the old behaviour.
        assert!(!title_matches(true, TITLE, true, &name, &name, None));
        // Rows that need no read, or must not be read.
        assert!(!reads_row_labels(
            true, TITLE, true, "AXLink", TITLE, "", true
        ));
        assert!(!reads_row_labels(
            true, TITLE, true, "AXRow", &name, "", true
        ));
        assert!(!reads_row_labels(
            true, TITLE, false, "AXLink", &name, "", true
        ));
        assert!(!reads_row_labels(
            false, TITLE, true, "AXLink", &name, "", true
        ));
        let other = "另一个任务 Running";
        assert!(!reads_row_labels(
            true, TITLE, true, "AXLink", other, "", true
        ));
        assert!(reads_row_labels(
            true, TITLE, true, "AXLink", other, "", false
        ));
        // An unknown label beside the title still refuses the row.
        let unknown: Vec<String> = ["Beta".into(), TITLE.into()].into();
        let named = format!("{TITLE} Beta");
        assert!(!title_matches(
            true,
            TITLE,
            true,
            &named,
            "",
            Some(&unknown)
        ));
    }

    #[test]
    fn delegated_claude_row_retains_its_exact_title_with_status_and_provenance() {
        let title = "mac-c 配置示例服务并连接 model.example";
        let origin = "Started by Claude from 示例应用功能改进方案";
        let name = format!("{title} {origin}");
        let labels = ["Awaiting input".into(), origin.into(), title.into()];
        assert!(title_matches(true, title, true, &name, "", Some(&labels)));
        assert!(!title_matches(true, title, false, &name, "", Some(&labels)));
        assert!(!title_matches(
            true,
            title,
            true,
            "Another task",
            "",
            Some(&labels)
        ));
        assert!(!title_matches(true, title, true, &name, "", None));
        assert!(title_matches(
            true,
            title,
            true,
            &format!("Unread response {title}"),
            "",
            Some(&["Unread response".into(), title.into()])
        ));
        assert!(!title_matches(
            true,
            title,
            true,
            &name,
            "",
            Some(&[title.into(), title.into(), origin.into()])
        ));
    }

    #[derive(Clone, PartialEq)]
    struct Node(&'static str, Option<&'static str>, bool, Vec<Node>);
    impl LabelNode for Node {
        fn role(&self) -> String {
            self.0.into()
        }
        fn text(&self) -> Option<String> {
            self.1.map(str::to_owned)
        }
        fn children(&self) -> Vec<Self> {
            self.3.clone()
        }
    }

    #[test]
    fn captured_pr_row_is_selected_without_substring_matching() {
        let title = "Muster 团队协作集成";
        let row = Node(
            "AXButton",
            None,
            true,
            vec![Node(
                "AXGroup",
                None,
                true,
                vec![
                    Node("AXStaticText", Some(title), false, vec![]),
                    Node("AXStaticText", Some("Awaiting input"), false, vec![]),
                    Node(
                        "AXStaticText",
                        Some("Open · 3 pull requests"),
                        false,
                        vec![],
                    ),
                ],
            )],
        );
        let (labels, _, _, stop) = read_label(&row);
        assert_eq!(stop, "complete");
        let name = format!("{title} Open · 3 pull requests");
        assert!(title_matches(
            true,
            title,
            true,
            &name,
            "",
            labels.as_deref()
        ));
        assert!(!title_matches(
            true,
            title,
            false,
            &name,
            "",
            labels.as_deref()
        ));
        assert!(!title_matches(
            false,
            title,
            true,
            &name,
            "",
            labels.as_deref()
        ));
        assert!(!title_matches(
            true,
            "Muster",
            true,
            &name,
            "",
            labels.as_deref()
        ));
    }

    /// Captured from Claude's Code sidebar on 2026-11-15: a merged single-PR
    /// row and a forked row. Both failed a background permission-card read
    /// with "did not expose this session in its sidebar".
    #[test]
    fn captured_bare_pr_state_and_fork_rows_are_selected() {
        let fork = "Forked from 示例服务：设备转发";
        let cases = [
            (
                "示例遮罩任务",
                vec![
                    Node("AXStaticText", Some("示例遮罩任务"), false, vec![]),
                    Node(
                        "AXGroup",
                        None,
                        false,
                        vec![Node("AXStaticText", Some("Running"), false, vec![])],
                    ),
                    Node("AXStaticText", Some("Merged"), false, vec![]),
                ],
                "示例遮罩任务 Merged",
            ),
            (
                "示例服务：设备转发 (fork)",
                vec![
                    Node(
                        "AXStaticText",
                        Some("示例服务：设备转发 (fork)"),
                        false,
                        vec![],
                    ),
                    Node("AXStaticText", Some(fork), false, vec![]),
                    Node("AXGroup", None, false, vec![]),
                ],
                "示例服务：设备转发 (fork) Forked from 示例服务：设备转发",
            ),
        ];
        for (title, children, name) in cases {
            let row = Node(
                "AXButton",
                None,
                true,
                vec![Node("AXGroup", None, true, children)],
            );
            let (labels, _, _, stop) = read_label(&row);
            assert_eq!(stop, "complete");
            assert!(
                title_matches(true, title, true, name, "", labels.as_deref()),
                "{name}"
            );
            assert!(!title_matches(
                true,
                title,
                false,
                name,
                "",
                labels.as_deref()
            ));
            assert!(!title_matches(
                false,
                title,
                true,
                name,
                "",
                labels.as_deref()
            ));
            assert!(!title_matches(
                true,
                title,
                true,
                &format!("{name} extra"),
                "",
                labels.as_deref()
            ));
        }
        for badge in ["Open", "Merge conflicts"] {
            let labels = [badge.into(), TITLE.into()];
            let name = format!("{TITLE} {badge}");
            assert!(title_matches(true, TITLE, true, &name, "", Some(&labels)));
        }
        for badge in [
            "Closed",
            "merged",
            "Merged ",
            "Forked from ",
            "Forked from  ",
        ] {
            let labels = [badge.into(), TITLE.into()];
            let name = format!("{TITLE} {badge}");
            assert!(
                !title_matches(true, TITLE, true, &name, "", Some(&labels)),
                "{badge:?} is not a recognized badge"
            );
        }
    }

    #[test]
    fn merge_conflict_capture_retains_exact_identity() {
        for badge in [
            "Merge conflicts · 1 pull request",
            "Merge conflicts · 7 pull requests",
        ] {
            let row = Node(
                "AXButton",
                None,
                true,
                vec![
                    Node("AXStaticText", Some(TITLE), false, vec![]),
                    Node("AXStaticText", Some(badge), false, vec![]),
                ],
            );
            let (labels, _, _, stop) = read_label(&row);
            assert_eq!(stop, "complete");
            let name = format!("{TITLE} {badge}");
            assert!(title_matches(
                true,
                TITLE,
                true,
                &name,
                "",
                labels.as_deref()
            ));
            assert!(!title_matches(
                true,
                TITLE,
                false,
                &name,
                "",
                labels.as_deref()
            ));
            assert!(!title_matches(
                false,
                TITLE,
                true,
                &name,
                "",
                labels.as_deref()
            ));
            assert!(!title_matches(
                true,
                TITLE,
                true,
                "Unrelated row",
                "",
                labels.as_deref()
            ));
            assert!(!title_matches(
                true,
                "示例应用",
                true,
                &name,
                "",
                labels.as_deref()
            ));
        }
        for badge in [
            "Merge conflicts · 0 pull requests",
            "Merge conflicts · 01 pull request",
            "Merge conflicts · +1 pull request",
            "Merge conflicts · -1 pull request",
            "Merge conflicts · 1 pull requests",
            "Merge conflicts · 2 pull request",
            "Merge conflicts · 4294967296 pull requests",
            "Merge conflicts · 7 pull requests extra",
            "Merge conflicts · 7 pull requests\n",
            "Merge conflict · 7 pull requests",
        ] {
            assert!(
                !title_matches(
                    true,
                    TITLE,
                    true,
                    &format!("{TITLE} {badge}"),
                    "",
                    Some(&[badge.into(), TITLE.into()])
                ),
                "{badge}"
            );
        }
    }

    #[test]
    fn merged_pr_row_retains_exact_identity_after_provider_status_changes() {
        for badge in ["Merged · 1 pull request", "Merged · 5 pull requests"] {
            let row = Node(
                "AXButton",
                None,
                true,
                vec![Node(
                    "AXGroup",
                    None,
                    true,
                    vec![
                        Node("AXStaticText", Some(TITLE), false, vec![]),
                        Node("AXStaticText", Some("Awaiting input"), false, vec![]),
                        Node("AXStaticText", Some(badge), false, vec![]),
                    ],
                )],
            );
            let (labels, _, _, stop) = read_label(&row);
            assert_eq!(stop, "complete");
            let name = format!("{TITLE} {badge}");
            assert!(title_matches(
                true,
                TITLE,
                true,
                &name,
                "",
                labels.as_deref()
            ));
            assert!(!title_matches(
                true,
                TITLE,
                false,
                &name,
                "",
                labels.as_deref()
            ));
            assert!(!title_matches(
                false,
                TITLE,
                true,
                &name,
                "",
                labels.as_deref()
            ));
            assert!(!title_matches(
                true,
                "示例应用",
                true,
                &name,
                "",
                labels.as_deref()
            ));
            assert!(!title_matches(
                true,
                TITLE,
                true,
                "Unrelated row",
                "",
                labels.as_deref()
            ));
        }
        for badge in [
            "Merged · 0 pull requests",
            "Merged · 01 pull request",
            "Merged · +1 pull request",
            "Merged · 1 pull requests",
            "Merged · 2 pull request",
            "Merged · -1 pull request",
            "Merged · 4294967296 pull requests",
            "Merged · 1 pull request extra",
            "Merged · 1 pull request\n",
            "Unrecognized · 5 pull requests",
        ] {
            let name = format!("{TITLE} {badge}");
            assert!(
                !title_matches(
                    true,
                    TITLE,
                    true,
                    &name,
                    "",
                    Some(&[badge.into(), "Awaiting input".into(), TITLE.into()])
                ),
                "{badge}"
            );
        }
    }

    #[test]
    fn metadata_combinations_require_the_exact_composite_name() {
        for (suffix, reverse_labels) in [
            (
                "Open · 1 pull request",
                vec!["Open · 1 pull request", "Awaiting input"],
            ),
            ("Open · 12 pull requests", vec!["Open · 12 pull requests"]),
            ("workspace · Offline", vec!["workspace · Offline"]),
            (
                "Started by Claude from Parent SSH",
                vec!["SSH", "Running", "Started by Claude from Parent"],
            ),
            (
                "Started by Claude from Parent",
                vec!["Running", "Started by Claude from Parent"],
            ),
        ] {
            let name = format!("{TITLE} {suffix}");
            let mut labels: Vec<String> = reverse_labels.into_iter().map(str::to_owned).collect();
            labels.push(TITLE.into());
            assert!(
                title_matches(true, TITLE, true, &name, "", Some(&labels)),
                "{name}"
            );
            assert!(!title_matches(
                true,
                TITLE,
                true,
                "Other row",
                "",
                Some(&labels)
            ));
            labels.push(TITLE.into());
            assert!(!title_matches(true, TITLE, true, &name, "", Some(&labels)));
        }
    }

    /// Claude's Code sidebar on 2026-11-17 named a row with its status word
    /// and its pull-request badge, the visual-order join of every passive
    /// label. The status-free composite missed it, and every Agent request
    /// to the session failed with "did not expose this session in its
    /// sidebar".
    #[test]
    fn row_named_with_status_and_metadata_matches_the_visual_join() {
        for (status, badge) in [
            ("Running", "Merged · 2 pull requests"),
            ("Awaiting input", "Open · 1 pull request"),
            ("Idle", "Merge conflicts · 3 pull requests"),
            ("Unread response", "Merged"),
            ("Working", "Forked from 示例父任务"),
        ] {
            let row = Node(
                "AXButton",
                None,
                true,
                vec![Node(
                    "AXGroup",
                    None,
                    true,
                    vec![
                        Node("AXStaticText", Some(TITLE), false, vec![]),
                        Node("AXStaticText", Some(status), false, vec![]),
                        Node("AXStaticText", Some(badge), false, vec![]),
                    ],
                )],
            );
            let (labels, _, _, stop) = read_label(&row);
            assert_eq!(stop, "complete");
            let labels = labels.as_deref();
            let name = format!("{TITLE} {status} {badge}");
            assert!(
                title_matches(true, TITLE, true, &name, "", labels),
                "{name}"
            );
            let bare = format!("{TITLE} {badge}");
            assert!(
                title_matches(true, TITLE, true, &bare, "", labels),
                "{bare}"
            );
            assert!(!title_matches(true, TITLE, false, &name, "", labels));
            assert!(!title_matches(false, TITLE, true, &name, "", labels));
            assert!(!title_matches(true, "示例应用", true, &name, "", labels));
            for other in [
                format!("{TITLE} {badge} {status}"),
                format!("{status} {TITLE} {badge}"),
                format!("{TITLE}  {status} {badge}"),
                format!("{TITLE} {status}"),
                format!("{name} extra"),
                "Unrelated row".to_owned(),
            ] {
                assert!(
                    !title_matches(true, TITLE, true, &other, "", labels),
                    "{other:?} is not this row's name"
                );
            }
            // A status word in the name must be one of the row's labels.
            let without_status = [badge.into(), TITLE.into()];
            assert!(!title_matches(
                true,
                TITLE,
                true,
                &name,
                "",
                Some(&without_status)
            ));
            let doubled = [badge.into(), status.into(), TITLE.into(), TITLE.into()];
            assert!(!title_matches(
                true,
                TITLE,
                true,
                &format!("{TITLE} {TITLE} {status} {badge}"),
                "",
                Some(&doubled)
            ));
        }
    }

    /// Read from the same sidebar on 2026-11-17: a delegated, running row
    /// puts its status after the provenance, not after the title.
    #[test]
    fn captured_delegated_running_row_matches_in_its_own_visual_order() {
        let origin = "Started by Claude from 示例父任务";
        let row = Node(
            "AXButton",
            None,
            true,
            vec![Node(
                "AXGroup",
                None,
                true,
                vec![
                    Node("AXStaticText", Some(TITLE), false, vec![]),
                    Node("AXStaticText", Some(origin), false, vec![]),
                    Node("AXStaticText", Some("Running"), false, vec![]),
                ],
            )],
        );
        let (labels, _, _, stop) = read_label(&row);
        assert_eq!(stop, "complete");
        let labels = labels.as_deref();
        let name = format!("{TITLE} {origin} Running");
        assert!(title_matches(true, TITLE, true, &name, "", labels));
        assert!(!title_matches(true, TITLE, false, &name, "", labels));
        assert!(!title_matches(
            true,
            TITLE,
            true,
            &format!("{TITLE} Running {origin}"),
            "",
            labels
        ));
    }

    #[test]
    fn visual_join_still_rejects_unknown_labels() {
        for (extra, badge) in [
            ("Paused", "Merged · 2 pull requests"),
            ("running", "Open · 1 pull request"),
            ("Running", "Closed"),
            ("Running", "Merged · 0 pull requests"),
            ("Running", "Other session"),
        ] {
            let labels = [badge.into(), extra.into(), TITLE.into()];
            let name = format!("{TITLE} {extra} {badge}");
            assert!(
                !title_matches(true, TITLE, true, &name, "", Some(&labels)),
                "{name}"
            );
        }
        let labels = [
            "Merged · 2 pull requests".into(),
            "Running".into(),
            "Other session".into(),
            TITLE.into(),
        ];
        assert!(!title_matches(
            true,
            TITLE,
            true,
            &format!("{TITLE} Other session Running Merged · 2 pull requests"),
            "",
            Some(&labels)
        ));
    }

    #[test]
    fn unrecognized_or_malformed_badges_remain_ambiguous() {
        for badge in [
            "Open · 0 pull requests",
            "Open · 01 pull request",
            "Open · 1 pull requests",
            "Open · 2 pull request",
            "Open · -3 pull requests",
            "Open · 3 pull requests extra",
            "Open · 99999999999999999999999 pull requests",
            "Other session",
            "· Offline",
            "workspace\nother · Offline",
            "Started by Claude from ",
            "Unknown state",
        ] {
            let name = format!("{TITLE} {badge}");
            assert!(
                !title_matches(
                    true,
                    TITLE,
                    true,
                    &name,
                    "",
                    Some(&[badge.into(), TITLE.into()])
                ),
                "{badge}"
            );
        }
        let labels = [
            "SSH".into(),
            "Started by Claude from Parent".into(),
            TITLE.into(),
        ];
        assert!(!title_matches(
            true,
            TITLE,
            true,
            &format!("{TITLE} SSH Started by Claude from Parent"),
            "",
            Some(&labels)
        ));
        assert!(!title_matches(
            true,
            TITLE,
            true,
            &format!("{TITLE} Open · 3 pull requests"),
            "",
            None
        ));
    }

    #[test]
    fn captured_claude_group_with_press_still_exposes_its_title() {
        let text = Node("AXStaticText", Some(TITLE), false, vec![]);
        let group = Node("AXGroup", None, true, vec![text]);
        let button = Node(
            "AXButton",
            None,
            true,
            vec![Node("AXImage", Some("Idle"), false, vec![]), group],
        );
        let (labels, nodes, skipped, stop) = read_label(&button);
        assert_eq!(labels.as_deref(), Some(&[TITLE.to_owned()][..]));
        assert_eq!((nodes, skipped, stop), (3, 0, "complete"));
        assert!(title_matches(
            true,
            TITLE,
            true,
            &format!("Idle {TITLE}"),
            "",
            labels.as_deref()
        ));
    }

    #[test]
    fn nested_controls_and_incomplete_or_ambiguous_labels_cannot_supply_a_title() {
        let text = Node("AXStaticText", Some(TITLE), false, vec![]);
        for role in ["AXButton", "AXLink", "AXRow", "AXPopUpButton", "AXMenu"] {
            let root = Node(
                "AXButton",
                None,
                true,
                vec![Node(
                    "AXGroup",
                    None,
                    true,
                    vec![Node(role, None, false, vec![text.clone()])],
                )],
            );
            assert_eq!(read_label(&root).0, Some(vec![]));
        }
        for children in [
            vec![Node("AXStaticText", None, false, vec![])],
            vec![
                text.clone(),
                Node("AXStaticText", Some("second"), false, vec![]),
            ],
            (0..65)
                .map(|n| Node("AXImage", None, false, vec![text.clone(); n]))
                .collect(),
        ] {
            let root = Node("AXButton", None, true, children);
            let labels = read_label(&root).0;
            assert!(!title_matches(
                true,
                TITLE,
                true,
                "Idle",
                "",
                labels.as_deref()
            ));
        }
    }

    #[test]
    fn claude_status_does_not_change_the_independent_session_title() {
        for name in [
            format!("Idle {TITLE}"),
            format!("Unread response {TITLE}"),
            format!("Working {TITLE}"),
        ] {
            assert!(title_matches(
                true,
                TITLE,
                true,
                &name,
                "",
                Some(&[TITLE.into()])
            ));
        }
    }

    #[test]
    fn never_guesses_prefixes_substrings_or_incomplete_labels() {
        let name = format!("Idle {TITLE}");
        for labels in [
            None,
            Some(vec![]),
            Some(vec![format!("{TITLE} 2")]),
            Some(vec![TITLE.into(), "Other session".into()]),
            Some(vec![TITLE.into(), TITLE.into()]),
        ] {
            assert!(!title_matches(
                true,
                TITLE,
                true,
                &name,
                "",
                labels.as_deref()
            ));
        }
        assert!(!title_matches(
            true,
            "Idle",
            true,
            &name,
            "",
            Some(&[TITLE.into()])
        ));
    }

    #[test]
    fn preserves_catalog_uniqueness_and_provider_boundaries() {
        assert!(!title_matches(
            true,
            TITLE,
            false,
            TITLE,
            "",
            Some(&[TITLE.into()])
        ));
        assert!(!title_matches(true, " ", true, " ", "", None));
        assert!(!title_matches(
            false,
            TITLE,
            true,
            &format!("Idle {TITLE}"),
            "",
            Some(&[TITLE.into()])
        ));
        for standalone_title in [false, true] {
            assert!(title_matches(
                standalone_title,
                TITLE,
                true,
                TITLE,
                "",
                None
            ));
            assert!(title_matches(
                standalone_title,
                TITLE,
                true,
                "",
                TITLE,
                None
            ));
        }
    }
}

#[cfg(test)]
mod navigation_tests {
    use super::exact_session_route;
    const SESSION: &str = "local_12345678-1234-4234-8234-123456789abc";

    #[test]
    fn only_provider_conversation_routes_supply_mode_or_thread_evidence() {
        use super::{claude_chat_page, codex_thread_id};
        let uuid = SESSION.strip_prefix("local_").unwrap();
        for path in ["/new", "/recents", "/chat/example", "/project/example"] {
            assert!(claude_chat_page(&format!("https://claude.ai{path}")));
        }
        for url in [
            "https://claude.ai/settings",
            "https://claude.ai/epitaxy",
            "https://example.org/chat/example",
        ] {
            assert!(!claude_chat_page(url));
        }
        for url in [
            format!("codex://threads/{uuid}"),
            format!("app://-/#/thread/{uuid}"),
        ] {
            assert_eq!(codex_thread_id(&url).as_deref(), Some(uuid));
        }
        assert!(codex_thread_id(&format!("https://example.org/threads/{uuid}")).is_none());
    }

    #[test]
    fn absent_row_uses_exact_id_without_a_title_or_last_selector() {
        assert_eq!(
            exact_session_route("claude", SESSION),
            Some(format!("claude://code/continue?session={SESSION}"))
        );
    }

    #[test]
    fn exact_routes_keep_provider_and_native_identity_separate() {
        let uuid = SESSION.strip_prefix("local_").unwrap();
        assert_eq!(
            exact_session_route("codex", uuid),
            Some(format!("codex://threads/{uuid}"))
        );
        assert!(exact_session_route("codex", SESSION).is_none());
        assert!(exact_session_route("claude", uuid).is_none());
        assert!(exact_session_route("deepseek", uuid).is_none());
    }

    #[test]
    fn malformed_ids_and_navigation_injection_are_rejected() {
        for id in [
            "12345678-1234-4234-8234-123456789abc",
            "local_12345678-1234-4234-8234-123456789abc&prompt=send",
            "local_12345678-1234-4234-8234-123456789abc#fragment",
            "local_12345678-1234-4234-8234-123456789abC",
            "local_12345678-1234-4234-8234-123456789abg",
            "",
            "last",
            "../session",
            "12345678-1234-4234-8234-123456789abC",
            "123456781234-4234-8234-123456789abc",
            "12345678-1234-4234-8234-123456789abg",
            "12345678-1234-4234-8234-123456789abc&prompt=send",
            "12345678-1234-4234-8234-123456789abc#fragment",
            "12345678-1234-4234-8234-123456789abé",
        ] {
            assert!(exact_session_route("claude", id).is_none(), "{id}");
        }
    }
}
