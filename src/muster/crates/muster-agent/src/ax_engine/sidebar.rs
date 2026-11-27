//! The session list of an app, found on captures (ADR 0343 D2, D3).
//!
//! Two captures, as the live scan made two walks: one of the app's shell,
//! which finds the areas that hold a session list and reads nothing a list
//! cannot be in, and one of each such area, whose rows are matched against
//! the session wanted. Each capture has the node ceiling to itself.
//!
//! Whether a control can be pressed is not in a capture. The rows returned
//! here are candidates by name; the platform keeps those the app says can
//! be pressed.
use crate::ax_engine::capture::{Capture, Descent};
use crate::desktop_chat::{AxNode, AxTree};
use crate::native_scan::descend_web_area;
use crate::native_sidebar::{self, LabelNode};
use crate::profile::{Controls, SessionList};

/// How one look at the session list reads the shell.
#[derive(Clone, Copy)]
pub struct Rules<'a> {
    pub controls: &'a Controls,
    /// Background inspection of Claude: only the landmark named as the
    /// sidebar is a list, and the app's "unavailable" alert is looked for.
    pub claude_sidebar: bool,
    /// The main landmark is kept and not read (ADR 0307).
    pub skip_main: bool,
}

/// The shell plan and its record.
pub struct Shell<'a, R> {
    rules: Rules<'a>,
    resolve: R,
    /// The areas that hold a session list, in document order.
    pub navigation: Vec<usize>,
    /// Conversation views kept without reading them.
    pub conversation_views: usize,
    pub transcripts: usize,
    pub mains: usize,
    /// Claude shows its "temporarily unavailable" alert.
    pub provider_unavailable: bool,
}

impl<'a, R: FnMut(&AxNode) -> Option<String>> Shell<'a, R> {
    /// `resolve` maps a web area to the conversation it shows.
    pub fn new(rules: Rules<'a>, resolve: R) -> Self {
        Self {
            rules,
            resolve,
            navigation: Vec::new(),
            conversation_views: 0,
            transcripts: 0,
            mains: 0,
            provider_unavailable: false,
        }
    }

    pub fn descent(&mut self, tree: &AxTree, index: usize) -> Descent {
        let node = &tree.nodes[index];
        // The macOS menu bar never contains the in-window session list, and
        // its offscreen children can fail to read.
        if node.role == "AXMenuBar" {
            return Descent::Keep;
        }
        let SessionList::Sidebar {
            landmarks,
            separate_conversation_views,
            ..
        } = self.rules.controls.sessions
        else {
            // No landmark: rows are found from their title text inside the
            // main window's page.
            let main = node.role == "AXWebArea"
                && crate::catdesk_ui::route(&node.url) == Some(crate::catdesk_ui::Route::Main);
            if main {
                self.navigation.push(index);
                return Descent::Keep;
            }
            return Descent::Enter;
        };
        // A transcript never holds the session list, and a long one would
        // use up the node ceiling before the list is reached (ADR 0307).
        if self
            .rules
            .controls
            .is_transcript_region(&node.subrole, node)
        {
            self.transcripts += 1;
            return Descent::Keep;
        }
        // The open conversation is the main landmark; the list is beside it.
        if self.rules.skip_main && node.subrole == "AXLandmarkMain" {
            self.mains += 1;
            return Descent::Keep;
        }
        // Only an app whose conversation views are web areas of their own
        // may have them left out: where one web area holds both the list
        // and the conversation, leaving it out hides the list (ADR 0091).
        if separate_conversation_views
            && !self.rules.claude_sidebar
            && node.role == "AXWebArea"
            && !descend_web_area((self.resolve)(node).is_some())
        {
            self.conversation_views += 1;
            return Descent::Keep;
        }
        let landmark = matches!(
            node.subrole.as_str(),
            "AXLandmarkComplementary" | "AXLandmarkNavigation"
        );
        let shell_sidebar = node.identifier == "app-shell-sidebar";
        if self.rules.claude_sidebar {
            if node.role == "AXHeading"
                && node.title == "Claude is temporarily unavailable"
                && node
                    .parent
                    .is_some_and(|p| tree.nodes[p].subrole == "AXApplicationAlert")
            {
                self.provider_unavailable = true;
                return Descent::Keep;
            }
            // Claude nests its sidebar inside the conversation's web area,
            // beside landmarks that hold tools and approval controls.
            if (shell_sidebar || landmark)
                && native_sidebar::claude_session_sidebar(
                    &node.identifier,
                    &node.subrole,
                    node.label(),
                )
            {
                self.navigation.push(index);
                return Descent::Keep;
            }
            return Descent::Enter;
        }
        if shell_sidebar || (landmarks && landmark) {
            self.navigation.push(index);
            // Without landmarks the shell sidebar is the one list; with
            // them the lists nested inside it are searched too.
            if !landmarks {
                return Descent::Keep;
            }
        }
        Descent::Enter
    }
}

/// Whether the node sits in a page of Claude's Chat mode: its nearest
/// enclosing web area shows one. A Chat sidebar lists other conversations,
/// even where titles collide.
pub fn in_chat_page(tree: &AxTree, index: usize) -> bool {
    tree.ancestors(index)
        .find(|&a| tree.nodes[a].role == "AXWebArea")
        .is_some_and(|a| native_sidebar::claude_chat_page(&tree.nodes[a].url))
}

/// The session a look at the list is for.
#[derive(Clone, Copy, Debug)]
pub struct Query<'a> {
    pub session: &'a str,
    pub title: &'a str,
    pub title_is_unique: bool,
    /// The app is navigated by exact route: a row that carries a URL is
    /// never matched by its title.
    pub exact_navigation: bool,
}

/// What one list area holds, as node indices of its capture. None of them
/// is known to be pressable yet.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rows {
    /// Buttons, links and rows seen.
    pub rows: usize,
    /// Rows that name the session, by id or by title.
    pub candidates: Vec<usize>,
    /// Rows named as the control that lists older sessions.
    pub more: Vec<usize>,
    /// In a Chat page: the enabled "Code" choice of the mode switch.
    pub code_mode: Vec<usize>,
}

/// A node of a capture as the label reader sees it.
#[derive(Clone, Copy)]
struct Label<'a> {
    capture: &'a Capture,
    index: usize,
}

impl PartialEq for Label<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index
    }
}

impl LabelNode for Label<'_> {
    fn role(&self) -> String {
        self.capture.tree.nodes[self.index].role.clone()
    }
    fn text(&self) -> Option<String> {
        let node = &self.capture.tree.nodes[self.index];
        if self.capture.facts[self.index].unread_text {
            return None;
        }
        Some(if node.value.is_empty() {
            node.title.clone()
        } else {
            node.value.clone()
        })
    }
    fn children(&self) -> Vec<Self> {
        self.capture.tree.nodes[self.index]
            .children
            .iter()
            .map(|&index| Label {
                capture: self.capture,
                index,
            })
            .collect()
    }
}

/// Reads the rows of one list area. `capture` is rooted at the area;
/// `in_chat` says whether the area sits in a Chat page (`in_chat_page` on
/// the shell capture). `by_url` maps a row's URL to the session it opens.
///
/// A capture that stopped early still yields the rows it holds; the caller
/// reports the look as incomplete.
pub fn rows(
    controls: &Controls,
    capture: &Capture,
    in_chat: bool,
    query: &Query,
    mut by_url: impl FnMut(&str) -> Option<String>,
) -> Rows {
    let mut found = Rows::default();
    let SessionList::Sidebar {
        standalone_title,
        more,
        ..
    } = controls.sessions
    else {
        return found;
    };
    let tree = &capture.tree;
    for (index, node) in tree.nodes.iter().enumerate() {
        if in_chat {
            // The Code choice is a bounded in-app preparation step, never a
            // submit. Nothing else in a Chat sidebar is a candidate.
            if node.role == "AXRadioButton"
                && node.label() == "Code"
                && node.parent.is_some_and(|group| {
                    tree.nodes[group].role == "AXRadioGroup" && tree.nodes[group].label() == "Mode"
                })
                && capture.facts[index].enabled == Some(true)
            {
                found.code_mode.push(index);
            }
            continue;
        }
        if !matches!(node.role.as_str(), "AXButton" | "AXLink" | "AXRow") {
            continue;
        }
        found.rows += 1;
        let row_id = (!node.url.is_empty()).then(|| by_url(&node.url)).flatten();
        let by_id = row_id.as_deref() == Some(query.session);
        let standalone = native_sidebar::reads_row_labels(
            standalone_title,
            query.title,
            query.title_is_unique,
            &node.role,
            &node.title,
            &node.description,
            query.exact_navigation,
        )
        .then(|| native_sidebar::read_label(&Label { capture, index }));
        let by_title = row_id.is_none()
            && (!query.exact_navigation || node.url.is_empty())
            && native_sidebar::title_matches(
                standalone_title,
                query.title,
                query.title_is_unique,
                &node.title,
                &node.description,
                standalone.as_ref().and_then(|read| read.0.as_deref()),
            );
        if more.is_some_and(|rule| rule.matches(node.label())) {
            found.more.push(index);
        }
        if by_id || by_title {
            found.candidates.push(index);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ax_engine::capture::{Facts, replay};
    use crate::ax_engine::plan::NODE_LIMIT;
    use crate::desktop_chat::tests::tree;
    use crate::profile::{CLAUDE, CODEX};

    fn by_url(node: &AxNode) -> Option<String> {
        let (_, id) = node.url.split_once("/epitaxy/")?;
        (!id.is_empty()).then(|| id.to_string())
    }

    struct Look {
        shell: Capture,
        origin: Vec<usize>,
        navigation: Vec<usize>,
        conversation_views: usize,
        transcripts: usize,
        mains: usize,
        unavailable: bool,
    }

    fn shell(source: &Capture, rules: Rules, resolve: fn(&AxNode) -> Option<String>) -> Look {
        let mut plan = Shell::new(rules, resolve);
        let (shell, origin) = replay(source, 0, NODE_LIMIT, 2, |t, i| plan.descent(t, i));
        Look {
            shell,
            origin,
            navigation: plan.navigation,
            conversation_views: plan.conversation_views,
            transcripts: plan.transcripts,
            mains: plan.mains,
            unavailable: plan.provider_unavailable,
        }
    }

    /// The area capture of one navigation node of `look`.
    fn area(source: &Capture, look: &Look, at: usize) -> Capture {
        replay(source, look.origin[at], NODE_LIMIT, 3, |_, _| {
            Descent::Enter
        })
        .0
    }

    fn query<'a>(session: &'a str, title: &'a str) -> Query<'a> {
        Query {
            session,
            title,
            title_is_unique: true,
            exact_navigation: false,
        }
    }

    const CODEX_DUMP: &str = include_str!("../../tests/fixtures/ax/codex-desktop.dump");
    const CLAUDE_DUMP: &str = include_str!("../../tests/fixtures/ax/claude-code.dump");

    #[test]
    fn codex_has_one_list_the_shell_sidebar_kept_whole() {
        let source = Capture::recorded(tree(CODEX_DUMP), 1);
        let look = shell(
            &source,
            Rules {
                controls: &CODEX,
                claude_sidebar: false,
                skip_main: false,
            },
            |_| None,
        );
        assert!(look.shell.complete());
        assert_eq!(look.navigation.len(), 1);
        let at = look.navigation[0];
        assert_eq!(look.shell.tree.nodes[at].identifier, "app-shell-sidebar");
        assert!(look.shell.facts[at].kept);
        // One web area holds list and conversation: it is not left out.
        assert_eq!(look.conversation_views, 0);

        let rows = rows(
            &CODEX,
            &area(&source, &look, at),
            false,
            &query("none", "text-1"),
            |_| None,
        );
        assert!(rows.rows > 0);
        assert_eq!(rows.candidates.len(), 1, "{rows:?}");
        assert!(rows.code_mode.is_empty());
    }

    #[test]
    fn claude_reads_the_lists_beside_the_main_landmark_only() {
        let source = Capture::recorded(tree(CLAUDE_DUMP), 1);
        let rules = Rules {
            controls: &CLAUDE,
            claude_sidebar: false,
            skip_main: true,
        };
        let look = shell(&source, rules, |_| None);
        assert!(look.shell.complete());
        assert!(!look.navigation.is_empty());
        assert_eq!(look.mains, 1);
        assert!(!look.unavailable);
        // The landmark nested in the main landmark is not reached.
        let all = shell(
            &source,
            Rules {
                skip_main: false,
                ..rules
            },
            |_| None,
        );
        assert!(all.navigation.len() > look.navigation.len());
        assert!(all.origin.len() > look.origin.len());
        assert!(all.transcripts >= look.transcripts);
        // The menu bar is kept, never read.
        let menu = (0..look.shell.tree.nodes.len())
            .find(|&i| look.shell.tree.nodes[i].role == "AXMenuBar")
            .unwrap();
        assert!(look.shell.facts[menu].kept);
    }

    #[test]
    fn a_conversation_view_of_its_own_is_left_out_with_what_it_holds() {
        // This recording nests the lists in the conversation's web area. A
        // look that may leave conversation views out therefore finds none:
        // only the background look (`claude_sidebar`) reads inside the view.
        let source = Capture::recorded(tree(CLAUDE_DUMP), 1);
        let look = shell(
            &source,
            Rules {
                controls: &CLAUDE,
                claude_sidebar: false,
                skip_main: true,
            },
            by_url,
        );
        assert!(look.shell.complete());
        assert_eq!(look.conversation_views, 1);
        assert!(look.navigation.is_empty());
        assert_eq!(look.mains, 0);
    }

    #[test]
    fn the_background_look_reads_the_sidebar_inside_the_conversation_view() {
        // Recorded 2026-11-27: the sidebar is a complementary landmark named
        // "Sidebar" inside the conversation's web area, beside the main
        // landmark; its rows are links named by their passive labels.
        let source = Capture::recorded(
            tree(include_str!(
                "../../tests/fixtures/ax/claude-code-sidebar.dump"
            )),
            1,
        );
        let look = shell(
            &source,
            Rules {
                controls: &CLAUDE,
                claude_sidebar: true,
                skip_main: true,
            },
            by_url,
        );
        assert!(look.shell.complete());
        assert_eq!(look.navigation, [21]);
        assert_eq!(look.mains, 1);
        assert_eq!(look.conversation_views, 0);
        assert!(!in_chat_page(&look.shell.tree, 21));
        // The transcript and the panels in the main landmark are not read.
        assert_eq!(look.origin.len(), 40);

        let capture = area(&source, &look, 21);
        assert!(capture.complete());
        let found = rows(&CLAUDE, &capture, false, &query("none", "value-7"), |_| {
            None
        });
        assert_eq!(found.rows, 104);
        // The link whose labels are the title and "Running".
        assert_eq!(found.candidates, [45]);
        assert_eq!(capture.tree.nodes[45].role, "AXLink");
        // This build's "Show more sessions" is not the profile's "more"
        // control yet (ADR 0343 D12).
        assert_eq!(capture.tree.nodes[738].title, "Show more sessions");
        assert!(found.more.is_empty());
    }

    const CHAT: &str = r#"
AXApplication title="Claude"
  AXWindow title="Claude"
    AXWebArea url="file:///shell"
      AXWebArea title="New chat" url="https://claude.ai/new"
        AXGroup/AXLandmarkComplementary desc="Sidebar"
          AXRadioGroup title="Mode" desc="Mode"
            AXRadioButton title="Claude" desc="Claude"
            AXRadioButton title="Code" desc="Code"
          AXButton title="The session"
        AXGroup/AXLandmarkMain
          AXGroup/AXLandmarkComplementary desc="Sidebar"
"#;

    #[test]
    fn a_chat_page_offers_only_its_enabled_code_choice() {
        let mut source = Capture::recorded(tree(CHAT), 1);
        for facts in &mut source.facts {
            facts.enabled = Some(true);
        }
        let look = shell(
            &source,
            Rules {
                controls: &CLAUDE,
                claude_sidebar: true,
                skip_main: true,
            },
            by_url,
        );
        // The Chat page resolves to no session and is entered; the landmark
        // named as the sidebar is the list; the one in main is not reached.
        assert_eq!(look.navigation, [4]);
        assert!(in_chat_page(&look.shell.tree, 4));
        let capture = area(&source, &look, 4);
        let found = rows(&CLAUDE, &capture, true, &query("s", "The session"), |_| {
            None
        });
        assert_eq!(found.rows, 0);
        assert!(found.candidates.is_empty());
        assert_eq!(found.code_mode, [3]);

        // Outside a Chat page the same area yields the row, not the choice.
        let found = rows(&CLAUDE, &capture, false, &query("s", "The session"), |_| {
            None
        });
        assert_eq!(found.candidates, [4]);
        assert!(found.code_mode.is_empty());

        // A disabled choice is not offered.
        let mut disabled = capture.clone();
        disabled.facts[3] = Facts {
            enabled: Some(false),
            ..Default::default()
        };
        let found = rows(&CLAUDE, &disabled, true, &query("s", "t"), |_| None);
        assert!(found.code_mode.is_empty());
    }

    const LIST: &str = r#"
AXGroup/AXLandmarkNavigation desc="Sidebar"
  AXLink title="Wanted Idle" url="https://claude.ai/epitaxy/other"
    AXStaticText value="Wanted"
    AXStaticText value="Idle"
  AXLink title="By id" url="https://claude.ai/epitaxy/wanted"
  AXButton title="Wanted Idle"
    AXStaticText value="Wanted"
    AXStaticText value="Idle"
  AXButton title="Show 20 more in Recents"
  AXGroup title="Wanted"
"#;

    #[test]
    fn a_row_is_matched_by_its_id_before_its_title() {
        let capture = Capture::recorded(tree(LIST), 1);
        let ids = |url: &str| url.split_once("/epitaxy/").map(|(_, id)| id.to_string());
        let found = rows(&CLAUDE, &capture, false, &query("wanted", "Wanted"), ids);
        assert_eq!(found.rows, 4);
        // The link that opens another session is not matched by its title;
        // the link with the id is, and so is the button read by its labels.
        assert_eq!(found.candidates, [4, 5]);
        assert_eq!(found.more, [8]);
    }

    #[test]
    fn a_label_the_app_did_not_state_supplies_no_title() {
        let mut capture = Capture::recorded(tree(LIST), 1);
        capture.facts[6].unread_text = true;
        let found = rows(&CLAUDE, &capture, false, &query("none", "Wanted"), |_| None);
        // Without ids the first link now reads by title; the button whose
        // label could not be read does not.
        assert_eq!(found.candidates, [1]);
    }
}
