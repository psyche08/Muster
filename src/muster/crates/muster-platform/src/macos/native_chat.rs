//! macOS Accessibility adapter for shared desktop chat control.
pub(crate) use super::ax::Element;
pub(crate) use super::codesign::{observe_process_start, process_start};
pub(crate) use super::input::target_input_generation;
pub(crate) use super::session_window::root as window;
use super::{ax, codesign};
pub use crate::native_chat::{
    catalog, diagnostic, inspect_options, open, options, return_to_code, set_mode,
};
use muster_agent::Error;
use muster_agent::desktop_chat::{AxNode, AxTree, ChatApp};
use std::time::{Duration, Instant};
pub(crate) fn draft(app: ChatApp, element: &Element, text: &str) -> Result<(), ax::AXError> {
    super::native_app::draft(app.profile(), element, text)
}
const ATTRIBUTES: [&str; 14] = [
    "AXRole",
    "AXSubrole",
    "AXTitle",
    "AXDescription",
    "AXValue",
    "AXURL",
    "AXIdentifier",
    "AXDOMIdentifier",
    "AXPlaceholderValue",
    "AXEnabled",
    "AXSelected",
    "AXChildren",
    "AXLabel",
    "AXARIACurrent",
];
/// [`ATTRIBUTES`], then the web element's class names: read only by the
/// walks that tell elements apart by them (Orca's terminals, ADR 0011).
const ATTRIBUTES_WITH_CLASSES: [&str; 15] = [
    "AXRole",
    "AXSubrole",
    "AXTitle",
    "AXDescription",
    "AXValue",
    "AXURL",
    "AXIdentifier",
    "AXDOMIdentifier",
    "AXPlaceholderValue",
    "AXEnabled",
    "AXSelected",
    "AXChildren",
    "AXLabel",
    "AXARIACurrent",
    "AXDOMClassList",
];
const SNAPSHOT_NODES: usize = 12_000;
const SNAPSHOT_TIME: Duration = Duration::from_secs(3);
const MAX_DEPTH: usize = 256;
/// The app's element tree in document order, bounded by nodes and time.
/// The menu bar is included only when asked (mode and menu fallbacks).
pub fn snapshot(root: &Element, menu_bar: bool) -> (AxTree, Vec<Element>) {
    snapshot_impl(root, menu_bar, false, false)
}

/// Permission controls require an explicit enabled flag; absent is unavailable.
pub fn approval_snapshot(root: &Element) -> (AxTree, Vec<Element>) {
    snapshot_impl(root, false, true, false)
}

/// [`snapshot`] without the menu bar, with each element's class names.
pub fn class_snapshot(root: &Element) -> (AxTree, Vec<Element>) {
    snapshot_impl(root, false, false, true)
}

fn snapshot_impl(
    root: &Element,
    menu_bar: bool,
    strict: bool,
    classes: bool,
) -> (AxTree, Vec<Element>) {
    let names: &[&str] = if classes {
        &ATTRIBUTES_WITH_CLASSES
    } else {
        &ATTRIBUTES
    };
    // A snapshot takes its turn at the app like any walk (archived ADR 0343 D1).
    let mut turn = super::ax_port::Turn::take(root);
    let started = Instant::now();
    let mut tree = AxTree {
        nodes: Vec::new(),
        complete: true,
    };
    let mut elements = Vec::new();
    let mut stack: Vec<(Element, Option<usize>, usize)> = vec![(root.clone(), None, 0)];
    while let Some((element, parent, depth)) = stack.pop() {
        turn.checkpoint();
        if tree.nodes.len() >= SNAPSHOT_NODES || turn.walked(started) > SNAPSHOT_TIME {
            tree.complete = false;
            break;
        }
        let values = if strict {
            match element.try_attributes(names) {
                Ok(values) => values,
                Err(_) => {
                    tree.complete = false;
                    break;
                }
            }
        } else {
            element.attributes(names)
        };
        let text = |i: usize| {
            values
                .get(i)
                .and_then(Option::as_ref)
                .and_then(ax::value_string)
                .unwrap_or_default()
        };
        let flag = |i: usize| values[i].as_ref().and_then(ax::value_bool);
        let role = text(0);
        let checkable = matches!(
            role.as_str(),
            "AXRadioButton"
                | "AXCheckBox"
                | "AXMenuItem"
                | "AXMenuItemRadio"
                | "AXMenuItemCheckBox"
                | "AXTab"
        );
        let identifier = Some(text(6))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| text(7));
        let placeholder = Some(text(8))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| text(12));
        let index = tree.nodes.len();
        tree.nodes.push(AxNode {
            subrole: text(1),
            title: text(2),
            description: text(3),
            value: text(4),
            url: text(5),
            identifier,
            placeholder,
            enabled: flag(9).unwrap_or(!strict),
            selected: flag(10).unwrap_or(false)
                || (checkable && flag(4) == Some(true))
                || !matches!(text(13).as_str(), "" | "false" | "0"),
            classes: values
                .get(14)
                .and_then(Option::as_ref)
                .and_then(ax::value_words)
                .unwrap_or_default(),
            children: Vec::new(),
            parent,
            role,
        });
        if let Some(parent) = parent {
            tree.nodes[parent].children.push(index);
        }
        elements.push(element);
        let descend = depth < MAX_DEPTH && (menu_bar || tree.nodes[index].role != "AXMenuBar");
        if strict && depth >= MAX_DEPTH {
            tree.complete = false;
        }
        if descend && let Some(children) = values[11].as_ref() {
            for child in Element::elements_of(children).into_iter().rev() {
                stack.push((child, Some(index), depth + 1));
            }
        }
    }
    (tree, elements)
}

/// The app's main process, signature-checked, with its launch time.
pub(crate) fn process(app: ChatApp) -> Option<(u32, u64)> {
    let profile = app.profile();
    super::procs::pids_by_executable_suffix(profile.executable)
        .into_iter()
        .filter(|&pid| codesign::process_satisfies(pid, &profile.app.requirement()))
        .find_map(|pid| codesign::process_start(pid).map(|start| (pid, start)))
}

/// Whether `pid` runs above this daemon's integrity level: a Windows
/// notion; macOS has no such barrier to Accessibility.
pub(crate) fn elevated(_pid: u32) -> bool {
    false
}

/// Whether focusing a control can bring the app to the front. An AX
/// `AXFocused` write focuses within the app without activating it.
pub(crate) const FOCUS_TAKES_FOREGROUND: bool = false;

/// Whether `pid` is the frontmost app now.
pub(crate) fn in_front(pid: u32) -> bool {
    super::events::foreground_owner() == muster_agent::local_input::Owner::Process(pid)
}

pub(crate) fn chat_window(pid: u32) -> Result<Element, Error> {
    let app = Element::application(pid);
    app.enable_manual_accessibility();
    super::session_window::root(&app)
}

pub(crate) fn console_ready() -> Result<(), Error> {
    if !ax::trusted() {
        return Err(Error::Unavailable(
            "Accessibility is not granted to musterd on this Mac".into(),
        ));
    }
    if super::lock::session_state()
        .is_none_or(|s| s.screen_locked || !s.login_done || !s.on_console)
    {
        return Err(Error::Unavailable(
            "the Mac is locked or not at its console; desktop chats need it unlocked".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use muster_agent::desktop_chat::{self as chat, ChatKey};

    /// Where the nodes of one read of a Chat page are, on a real app:
    /// `MUSTER_CHAT_TEST_APP` is `claude` or `codex`. Read-only, and it
    /// navigates nowhere: when the app shows another mode it says so and
    /// counts all the same. Prints counts, times and fixed names only.
    #[test]
    #[ignore = "needs an unlocked Mac and a running app; says more when it shows a Chat page"]
    fn chat_page_read_on_device() {
        let name = std::env::var("MUSTER_CHAT_TEST_APP").unwrap();
        let app = ChatApp::from_provider(&name).unwrap();
        let (pid, _) = process(app).expect("the app is not running");
        let root = chat_window(pid).unwrap();
        let started = Instant::now();
        let (tree, _) = snapshot(&root, false);
        let took = started.elapsed().as_millis();
        // The part a node belongs to: the nearest of the menu bar, the
        // main landmark and a list landmark above it.
        let mut parts = [0usize; 4];
        for index in 0..tree.nodes.len() {
            let part = std::iter::once(index)
                .chain(tree.ancestors(index))
                .find_map(|at| {
                    let node = &tree.nodes[at];
                    match (node.role.as_str(), node.subrole.as_str()) {
                        ("AXMenuBar", _) => Some(2),
                        (_, "AXLandmarkMain") => Some(1),
                        (_, "AXLandmarkNavigation" | "AXLandmarkComplementary") => Some(0),
                        _ => None,
                    }
                })
                .unwrap_or(3);
            parts[part] += 1;
        }
        let [lists, main, menu, other] = parts;
        let mode = match chat::mode(app, &tree) {
            view if view.settings => "settings",
            view => match view.chat {
                Some(true) => "chat",
                Some(false) => "other",
                None => "unknown",
            },
        };
        let conversation = chat::conversation(app, &tree);
        let key = match conversation.as_ref().map(|c| &c.key) {
            Some(ChatKey::New) => "new",
            Some(ChatKey::Dot(_)) => "dot",
            Some(ChatKey::Id(_)) => "id",
            Some(ChatKey::Title(_)) => "title",
            None => "none",
        };
        // Whether the page's own URL names the conversation, or only the
        // list does: a read that leaves the list out needs the former.
        let by_url = conversation
            .as_ref()
            .is_some_and(|c| chat::key_from_url(app, &tree.nodes[c.web_area].url).is_some());
        eprintln!(
            "app={name} mode={mode} read=(nodes={} complete={} {took} ms) parts=(lists={lists} main={main} menu_bar={menu} other={other}) conversation=(key={key} by_url={by_url} lines={} stop={} rows={})",
            tree.nodes.len(),
            tree.complete,
            conversation.as_ref().map_or(0, |c| c.lines.len()),
            conversation.as_ref().is_some_and(|c| c.stop.is_some()),
            chat::sidebar(app, &tree).len(),
        );
    }
}
