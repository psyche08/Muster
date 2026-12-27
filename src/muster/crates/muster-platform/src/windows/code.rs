//! Adapt public Windows package activation and UI Automation to Code threads.
//!
//! The controller of a desktop session is here for both apps; what it does
//! in a Claude window is [`super::claude_code`]'s.
//!
//! Each stop names its stage (ADR 0005): the user's error says it briefly and
//! one WARN line says it with counts and flags. Neither carries UI text.
use super::{
    chat::{self, Element},
    claude_code, link_clipboard, provider,
    visit::{self, Visit},
    work::Work,
};
use muster_agent::{
    Error,
    ax_engine::question,
    control_guard,
    controller::{Controller, ProcessIdentity, ProcessState},
    desktop_chat::{AxNode, AxTree},
    model::{ControllerKind, PendingInteraction, SessionState},
    native_code_answer::{self, Cards},
    native_code_send::{self, Conversation, EditorFacts, Stage, Stop, Window},
    native_send, native_sidebar, questions, receipt,
    unconfirmed::WriteGuard,
};
use std::{
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use windows::{
    Foundation::Uri,
    System::{Launcher, LauncherOptions},
    Win32::{Foundation::SysAllocString, UI::Accessibility::*},
    core::{BSTR, HSTRING, w},
};

/// The app this adapter's own refusals name.
const CODEX: &str = "Codex";
/// The labels the adapter acts on or waits out.
const SEND: [&str; 4] = ["Send", "Send message", "发送", "发送消息"];
const BUSY: [&str; 7] = [
    "Stop",
    "Stop response",
    "Stop generating",
    "Steer",
    "Queue",
    "停止",
    "排队",
];
use native_code_send::CHAT_ACTIONS;
const BUTTONS: [&str; 2] = ["AXButton", "AXPopUpButton"];

/// How long the thread's header may keep re-rendering after Codex was asked
/// to open the thread (ADR 0005).
const SETTLE: Duration = Duration::from_secs(4);
/// How long the header's Chat actions button must stay the same element
/// before its menu is opened, and the pause between reads.
const STEADY: Duration = Duration::from_millis(200);
/// How long a composer may take to show a prompt that was just written, and
/// to read back empty after it was cleared.
const CLEARED: Duration = Duration::from_secs(1);

/// Why reading the thread's link stopped: Codex was still re-rendering the
/// thread, which a later read may get past, or for good.
enum LinkStop {
    Changing(Stop),
    /// Expand reached the Chat actions button but the call failed because
    /// the button was re-rendered: the menu may be open, and is closed
    /// before the next read.
    Opened(Stop),
    /// The Chat actions menu is open: the one this send just used may
    /// still be closing, or the owner opened it.
    MenuOpen,
    Failed(Error),
}
impl From<Error> for LinkStop {
    fn from(error: Error) -> Self {
        LinkStop::Failed(error)
    }
}
impl LinkStop {
    fn error(self) -> Error {
        match self {
            LinkStop::Changing(stop) | LinkStop::Opened(stop) => stop.error(CODEX),
            LinkStop::MenuOpen => {
                log::warn!(
                    "codex desktop stopped stage=\"thread link\" the Chat actions menu stayed open"
                );
                Error::Unavailable(
                    "Close any open Codex menu and retry when the chat is idle".into(),
                )
            }
            LinkStop::Failed(error) => error,
        }
    }
}
/// Whether a UI Automation call failed because its element went away
/// between the snapshot and the call: Codex re-rendered it (ADR 0005).
fn gone(error: &windows::core::Error) -> bool {
    error.code().0 as u32 == UIA_E_ELEMENTNOTAVAILABLE
}

/// What a refused UI Automation or WinRT call says at `stage`: its HRESULT,
/// never its message.
fn refused(app: &str, stage: Stage) -> impl Fn(windows::core::Error) -> Error {
    move |error| stage.fail(app, format!("call refused {:#010x}", error.code().0 as u32))
}
fn uia(error: windows::core::Error) -> Error {
    refused(CODEX, Stage::Automation)(error)
}
/// The one of `items`, or where the choice stopped at `stage`; `what`
/// names the items when there are none.
fn unique<T>(stage: Stage, what: &str, items: impl IntoIterator<Item = T>) -> Result<T, Error> {
    let mut items: Vec<T> = items.into_iter().collect();
    match items.len() {
        1 => Ok(items.remove(0)),
        0 => Err(stage.fail(CODEX, format!("0 {what}"))),
        n => Err(stage.ambiguous(n).error(CODEX)),
    }
}
/// Codex's window during one operation.
struct Surface {
    work: Work,
}
struct Tree {
    ax: AxTree,
    elements: Vec<Element>,
}
/// One node of a question card: its element, and whether it read as
/// selected when the snapshot was taken.
struct Choice {
    element: Element,
    selected: bool,
}
/// One ProseMirror editor: its node, what the composer choice needs and,
/// for one on screen, its value.
type Editor = (usize, EditorFacts, Option<IUIAutomationValuePattern>);
impl Tree {
    fn headers(&self) -> Vec<usize> {
        native_code_send::thread_headers(&self.ax, |i| {
            self.elements[i].control().is_ok_and(|control| unsafe {
                control
                    .GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                        UIA_ExpandCollapsePatternId,
                    )
                    .is_ok()
            })
        })
    }

    fn ancestor(&self, index: usize, pred: impl Fn(&AxNode) -> bool) -> bool {
        let mut parent = self.ax.nodes[index].parent;
        while let Some(i) = parent {
            if pred(&self.ax.nodes[i]) {
                return true;
            }
            parent = self.ax.nodes[i].parent;
        }
        false
    }
    fn control(&self, stage: Stage, index: usize) -> Result<IUIAutomationElement, Error> {
        let node = self.elements[index].control().map_err(uia)?;
        if unsafe { node.CurrentIsOffscreen().map_err(uia)? }.as_bool() {
            return Err(stage.fail(CODEX, "the control is off screen"));
        }
        Ok(node)
    }
    /// Whether the control at `index` resolves and is on screen; nothing is
    /// logged, for a caller that polls.
    fn shown(&self, index: usize) -> bool {
        self.elements[index]
            .control()
            .is_ok_and(|node| unsafe { node.CurrentIsOffscreen() }.is_ok_and(|off| !off.as_bool()))
    }
    fn class(&self, index: usize) -> Result<String, Error> {
        let node = self.elements[index].control().map_err(uia)?;
        Ok(unsafe { node.CurrentClassName().map_err(uia)? }.to_string())
    }
    /// The enabled controls with one of `roles` and `names` below a node
    /// `ancestor` accepts.
    fn find(
        &self,
        roles: &[&str],
        names: &[&str],
        ancestor: impl Fn(&AxNode) -> bool,
    ) -> Vec<usize> {
        self.ax
            .nodes
            .iter()
            .enumerate()
            .filter(|(i, n)| {
                n.enabled
                    && roles.contains(&n.role.as_str())
                    && names.contains(&n.title.as_str())
                    && self.ancestor(*i, &ancestor)
            })
            .map(|(i, _)| i)
            .collect()
    }
    /// The window's top-level pages: web areas inside no other.
    fn pages(&self) -> Vec<usize> {
        self.ax
            .nodes
            .iter()
            .enumerate()
            .filter(|(i, n)| n.role == "AXWebArea" && !self.ancestor(*i, |n| n.role == "AXWebArea"))
            .map(|(i, _)| i)
            .collect()
    }
    fn text_boxes(&self) -> usize {
        self.ax
            .nodes
            .iter()
            .filter(|n| n.enabled && n.role == "AXTextArea")
            .count()
    }
    /// Every ProseMirror editor among the enabled text boxes.
    fn editors(&self) -> Result<Vec<Editor>, Error> {
        let mut editors = Vec::new();
        for (i, _) in self
            .ax
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.enabled && n.role == "AXTextArea")
        {
            if !self
                .class(i)?
                .split_ascii_whitespace()
                .any(|c| c == "ProseMirror")
            {
                continue;
            }
            let node = self.elements[i].control().map_err(uia)?;
            let mut facts = EditorFacts {
                offscreen: unsafe { node.CurrentIsOffscreen().map_err(uia)? }.as_bool(),
                ..Default::default()
            };
            if facts.offscreen {
                editors.push((i, facts, None));
                continue;
            }
            let value = unsafe {
                node.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            }
            .map_err(uia)?;
            facts.read_only = unsafe { value.CurrentIsReadOnly().map_err(uia)? }.as_bool();
            // Keep the editor in the provider's thread layout and out of
            // rendered message bodies.
            let mut parent = self.ax.nodes[i].parent;
            while let Some(p) = parent {
                let n = &self.ax.nodes[p];
                if n.subrole == "AXDocumentArticle" || n.subrole == "AXApplicationDialog" {
                    facts.contained = true;
                    break;
                }
                let class = self.class(p)?;
                if facts.footer.is_none()
                    && class
                        .split_ascii_whitespace()
                        .any(|c| c.starts_with("footer-"))
                {
                    facts.footer = Some(p);
                }
                if class
                    .split_ascii_whitespace()
                    .any(|c| c == "group/thread-scroll-layout")
                {
                    facts.in_layout = true;
                    break;
                }
                parent = n.parent;
            }
            editors.push((i, facts, Some(value)));
        }
        Ok(editors)
    }
    /// The composer's node when the adapter's rules find exactly one, for
    /// a caller that only bounds a question card by it: nothing is logged.
    fn composer_node(&self) -> Option<usize> {
        let editors = self.editors().ok()?;
        let facts: Vec<EditorFacts> = editors.iter().map(|(_, facts, _)| *facts).collect();
        let (one, _) = native_code_send::choose_composer(&facts).ok()?;
        Some(editors[one].0)
    }
    /// The snapshot as the question engine reads it, each node with its
    /// element and what it read as selected. The composer bounds every
    /// card: the profile's selector names it, and the adapter's own rules
    /// where they find one (ADR 0005).
    fn questions(self) -> Result<question::Tree<Choice>, Error> {
        let composer: Vec<usize> = self.composer_node().into_iter().collect();
        let elements = self
            .elements
            .into_iter()
            .zip(&self.ax.nodes)
            .map(|(element, node)| Choice {
                element,
                selected: node.selected,
            })
            .collect();
        let tree = question::Tree::of_snapshot(
            &self.ax,
            &muster_agent::profile::CODEX,
            &composer,
            elements,
        )
        .ok_or_else(|| Stage::Snapshot.fail(CODEX, "a partial snapshot"))?;
        if !tree.nodes.iter().any(|n| n.composer) {
            return Err(Stage::Composer.fail(CODEX, "no composer bounds the question card"));
        }
        Ok(tree)
    }
    fn composer(&self) -> Result<(usize, usize, IUIAutomationValuePattern), Error> {
        let editors = self.editors()?;
        if editors.is_empty() {
            return Err(Stage::Composer.fail(
                CODEX,
                format!(
                    "0 ProseMirror editors among {} text boxes",
                    self.text_boxes()
                ),
            ));
        }
        let facts: Vec<EditorFacts> = editors.iter().map(|(_, facts, _)| *facts).collect();
        let (one, footer) =
            native_code_send::choose_composer(&facts).map_err(|stop| stop.error(CODEX))?;
        match editors.into_iter().nth(one) {
            Some((index, _, Some(value))) => Ok((index, footer, value)),
            _ => Err(Stage::Composer.fail(CODEX, "the editor has no value")),
        }
    }
}
impl Surface {
    fn of(process: ProcessIdentity) -> Result<Self, Error> {
        let root = chat::chat_window(process.pid)?;
        let visit = Visit::new(root.window());
        Ok(Self {
            work: Work::new(CODEX, process, root, visit),
        })
    }
    fn tree(&self) -> Result<Tree, Error> {
        self.read_tree().map_err(LinkStop::error)
    }
    /// The window's snapshot; a read that stopped because a node went away
    /// is [`LinkStop::Changing`].
    fn read_tree(&self) -> Result<Tree, LinkStop> {
        let (ax, elements, read) = self.work.snapshot(|| self.check())?;
        if !ax.complete || ax.nodes.is_empty() {
            let stop = Stage::Snapshot.missing(read.to_string());
            return Err(if read.redrawn() {
                LinkStop::Changing(stop)
            } else {
                LinkStop::Failed(stop.error(CODEX))
            });
        }
        let dialogs = ax
            .nodes
            .iter()
            .filter(|n| n.subrole == "AXApplicationDialog")
            .count();
        if dialogs > 0 {
            return Err(Stage::Dialog.fail(CODEX, format!("{dialogs} open")).into());
        }
        Ok(Tree { ax, elements })
    }
    /// Whether the composer holds nothing any more, which shows that Codex
    /// took the prompt.
    fn emptied(&self) -> bool {
        let Ok((ax, elements, _)) = self.work.snapshot(|| Ok(())) else {
            return false;
        };
        let tree = Tree { ax, elements };
        tree.composer_node()
            .is_some_and(|i| native_code_send::blank(&tree.ax.nodes[i].value))
    }
    /// Open the header's Chat actions menu. A button that went away or is
    /// off screen while Codex re-renders the thread is
    /// [`LinkStop::Changing`].
    fn open_menu(&self, header: &Element) -> Result<IUIAutomationExpandCollapsePattern, LinkStop> {
        let changing = |error: windows::core::Error| {
            if gone(&error) {
                LinkStop::Changing(
                    Stage::ThreadLink
                        .missing("the Chat actions button went away while Codex re-rendered"),
                )
            } else {
                LinkStop::Failed(uia(error))
            }
        };
        let control = header.control().map_err(changing)?;
        if unsafe { control.CurrentIsOffscreen() }
            .map_err(changing)?
            .as_bool()
        {
            return Err(LinkStop::Changing(
                Stage::ThreadLink.missing("the Chat actions button is off screen"),
            ));
        }
        let pattern = unsafe {
            control.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                UIA_ExpandCollapsePatternId,
            )
        }
        .map_err(changing)?;
        let state = unsafe { pattern.CurrentExpandCollapseState() }.map_err(changing)?;
        if state == ExpandCollapseState_Expanded {
            return Err(LinkStop::MenuOpen);
        }
        if state != ExpandCollapseState_Collapsed {
            return Err(LinkStop::Changing(Stage::ThreadLink.missing(format!(
                "the Chat actions button is in state {}",
                state.0
            ))));
        }
        self.work.calm()?;
        self.check()?;
        self.work
            .act(|| unsafe { pattern.Expand() })
            .map_err(|error| match changing(error) {
                LinkStop::Changing(stop) => LinkStop::Opened(stop),
                other => other,
            })?;
        Ok(pattern)
    }
    /// The header's Chat actions button in a fresh snapshot.
    fn header(&self) -> Result<Option<Element>, LinkStop> {
        let tree = self.read_tree()?;
        Ok(match tree.headers()[..] {
            [one] => Some(tree.elements[one].clone()),
            _ => None,
        })
    }
    /// Wait until the header's Chat actions button is the same element in
    /// two snapshots [`STEADY`] apart, so that the menu is not opened on a
    /// header Codex is about to replace (ADR 0005). Returns at the deadline
    /// regardless; the read that follows reports what it finds.
    fn steady(&self, deadline: Instant) -> Result<(), Error> {
        let client = chat::client().map_err(uia)?;
        let mut last: Option<IUIAutomationElement> = None;
        while Instant::now() < deadline {
            let now = match self.header() {
                Ok(Some(el)) => el.control().ok(),
                Ok(None)
                | Err(LinkStop::Changing(_) | LinkStop::Opened(_) | LinkStop::MenuOpen) => None,
                Err(LinkStop::Failed(error)) => return Err(error),
            };
            if let (Some(a), Some(b)) = (&last, &now)
                && unsafe { client.CompareElements(a, b) }.is_ok_and(|same| same.as_bool())
            {
                return Ok(());
            }
            last = now;
            thread::sleep(STEADY);
        }
        Ok(())
    }
    /// Close the Chat actions menu that an Expand this read sent may have
    /// left open. Best effort: the next read stops if it is still open.
    fn close_menu(&self) {
        let Ok(Some(header)) = self.header() else {
            return;
        };
        let Ok(control) = header.control() else {
            return;
        };
        if let Ok(pattern) = unsafe {
            control.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                UIA_ExpandCollapsePatternId,
            )
        } && unsafe { pattern.CurrentExpandCollapseState() } == Ok(ExpandCollapseState_Expanded)
            && self.check().is_ok()
        {
            let _ = self.work.act(|| unsafe { pattern.Collapse() });
        }
    }
    /// The thread's link: from the page address, or else copied from the
    /// header's Chat actions menu.
    fn read_link(&self) -> Result<String, LinkStop> {
        let tree = self.read_tree()?;
        let page = unique(Stage::Page, "top-level pages", tree.pages())?;
        tree.control(Stage::Page, page)?;
        let url = &tree.ax.nodes[page].url;
        if native_sidebar::codex_thread_id(url).is_some() {
            return Ok(url.clone());
        }
        self.copied_link(&tree, native_code_send::url_kind(url))
    }
    fn wait_menu(&self, names: &[&str], parent: &[&str]) -> Result<Option<Element>, Error> {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let tree = self.tree()?;
            let items = tree.find(&["AXMenuItem"], names, |n| {
                n.role == "AXMenu" && parent.contains(&n.title.as_str())
            });
            if let [one] = items[..]
                && tree.shown(one)
            {
                return Ok(Some(tree.elements[one].clone()));
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
            thread::sleep(Duration::from_millis(80));
        }
    }
    fn expand(
        &self,
        stage: Stage,
        el: &Element,
    ) -> Result<IUIAutomationExpandCollapsePattern, Error> {
        let pattern = unsafe {
            el.control()
                .map_err(uia)?
                .GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                    UIA_ExpandCollapsePatternId,
                )
        }
        .map_err(uia)?;
        if unsafe { pattern.CurrentExpandCollapseState() }.map_err(uia)?
            != ExpandCollapseState_Collapsed
        {
            return Err(stage.fail(CODEX, "the menu is already open"));
        }
        self.work.calm()?;
        self.check()?;
        self.work.act(|| unsafe { pattern.Expand() }).map_err(uia)?;
        Ok(pattern)
    }
    /// `address` is the kind of address the page shows, never the address.
    /// A header still being drawn is [`LinkStop::Changing`].
    fn copied_link(&self, tree: &Tree, address: &str) -> Result<String, LinkStop> {
        let index = match tree.headers()[..] {
            [one] => one,
            [] => {
                return Err(LinkStop::Changing(Stage::ThreadLink.missing(format!(
                    "page address {address}; 0 thread menus in a toolbar, {} Chat actions buttons in all",
                    tree.find(&BUTTONS, &CHAT_ACTIONS, |_| true).len()
                ))));
            }
            ref many => return Err(Stage::ThreadLink.ambiguous(many.len()).error(CODEX).into()),
        };
        let title = tree.ax.nodes[index].title.as_str();
        // The menu closes when another window gets the keyboard.
        self.work.calm()?;
        self.work
            .hold(|| self.menu_link(&tree.elements[index], title))
    }
    /// The link that the header's menu copies.
    fn menu_link(&self, header: &Element, title: &str) -> Result<String, LinkStop> {
        let copy = ["Copy", "复制"];
        let opened = match self.open_menu(header) {
            Ok(opened) => opened,
            Err(stop @ (LinkStop::Changing(_) | LinkStop::Opened(_) | LinkStop::MenuOpen)) => {
                return Err(stop);
            }
            Err(LinkStop::Failed(_)) => {
                self.check()?;
                return Err(Error::Unavailable(
                    "Close any open Codex menu and retry when the chat is idle".into(),
                )
                .into());
            }
        };
        let result = (|| {
            let Some(item) = self.wait_menu(&copy, &[title])? else {
                self.check()?;
                // If Codex replaced the header before exposing Copy, restart
                // only the bounded link read. No clipboard action has run.
                let state = unsafe { opened.CurrentExpandCollapseState() };
                if state
                    .as_ref()
                    .is_ok_and(|s| *s == ExpandCollapseState_Collapsed)
                    || state.as_ref().is_err_and(gone)
                {
                    return Err(LinkStop::Changing(
                        Stage::ThreadLink
                            .missing("the title menu disappeared before Copy appeared"),
                    ));
                }
                return Err(
                    Error::Unavailable("Codex did not expose Copy in Chat actions".into()).into(),
                );
            };
            self.expand(Stage::ThreadLink, &item)?;
            let link = self
                .wait_menu(&["Copy deeplink", "复制深层链接", "复制深度链接"], &copy)?
                .ok_or_else(|| {
                    Error::Unavailable(
                        "Codex did not expose the conversation deeplink action".into(),
                    )
                })?;
            self.work.calm()?;
            Ok(link_clipboard::copied(self.work.pid(), || {
                self.check()?;
                self.work.act(|| link.press()).map_err(uia)
            })?)
        })();
        if result.is_err() && self.check().is_ok() {
            let _ = self.work.act(|| unsafe { opened.Collapse() });
        }
        // Choosing the item closes the menu; let the button say so before
        // the next read opens it again (ADR 0005).
        let closed = Instant::now() + Duration::from_secs(1);
        while Instant::now() < closed
            && unsafe { opened.CurrentExpandCollapseState() } == Ok(ExpandCollapseState_Expanded)
        {
            thread::sleep(Duration::from_millis(50));
        }
        result
    }
}
/// Whether the window still belongs to the process it was found in.
pub(super) fn same_app(root: &Element, identity: ProcessIdentity) -> bool {
    chat::window(root).is_ok() && provider::process_start(identity.pid) == Some(identity.start)
}
pub(super) fn value_of(control: &Element) -> windows::core::Result<IUIAutomationValuePattern> {
    unsafe {
        control
            .control()?
            .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
    }
}
/// Write `text` into a composer that holds nothing; `check` runs last
/// before the write.
pub(super) fn write_blank(
    app: &str,
    editor: &Element,
    text: &str,
    check: impl Fn() -> Result<(), Error>,
) -> Result<(), Error> {
    let value = value_of(editor).map_err(refused(app, Stage::Automation))?;
    let draft = unsafe { value.CurrentValue() }.map_err(refused(app, Stage::Automation))?;
    if !native_code_send::blank(&draft.to_string()) {
        return Err(Error::Conflict(muster_agent::display!(
            agent_errors::DESKTOP_APP_CONTAINS_DRAFT_PRESERVED,
            app = app
        )));
    }
    check()?;
    unsafe { value.SetValue(&BSTR::from(text)) }.map_err(refused(app, Stage::Automation))
}
/// Empty a composer that still holds what Muster wrote; one that holds
/// anything else is left alone, and that is an error: the prompt may be in it. `seen` runs before each look at it and
/// `empty` around the write. Spaces and line ends do not count: an
/// editor may give them back differently.
pub(super) fn take_back(
    app: &str,
    editor: &Element,
    text: &str,
    seen: impl Fn() -> Result<(), Error>,
    empty: impl FnOnce(&dyn Fn() -> Result<(), Error>) -> Result<(), Error>,
) -> Result<(), Error> {
    let refused = refused(app, Stage::Automation);
    let value = value_of(editor).map_err(&refused)?;
    let read = || {
        seen()?;
        unsafe { value.CurrentValue() }
            .map(|held| held.to_string())
            .map_err(&refused)
    };
    let holds = |held: &str| held.split_whitespace().eq(text.split_whitespace());
    // Typed text may have joined it.
    let bare = |text: &str| text.split_whitespace().collect::<String>();
    let left = |held: &str| bare(held).contains(&bare(text));
    let kept = || Error::Conflict(format!("{app} kept the prompt in its composer").into());
    // Chromium carries a write out after the call returned: a composer that
    // reads empty may be about to show the prompt.
    let deadline = Instant::now() + CLEARED;
    let mut held = read()?;
    while native_code_send::blank(&held) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(50));
        held = read()?;
    }
    if native_code_send::blank(&held) {
        return Ok(());
    }
    if !holds(&held) {
        return Err(kept());
    }
    empty(&|| {
        // `empty` may have waited.
        if !holds(&read()?) {
            return Ok(());
        }
        // `BSTR::new()` and `BSTR::from("")` are null pointers, which
        // Chromium's SetValue refuses; an allocated empty string is not
        // (ADR 0005).
        let nothing = unsafe { SysAllocString(w!("")) };
        unsafe { value.SetValue(&nothing) }.map_err(&refused)
    })?;
    let deadline = Instant::now() + CLEARED;
    loop {
        if !left(&read()?) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(kept());
        }
        thread::sleep(STEADY);
    }
}
/// Dispatch only to the verified desktop package, while the caller's
/// process and input guards remain valid.
pub(super) fn launch_route(
    app: &str,
    family: &str,
    route: &str,
    check: impl Fn() -> Result<(), Error>,
) -> Result<(), Error> {
    let open = refused(app, Stage::Open);
    let uri = Uri::CreateUri(&HSTRING::from(route)).map_err(&open)?;
    let options = LauncherOptions::new().map_err(&open)?;
    options
        .SetTargetApplicationPackageFamilyName(&HSTRING::from(family))
        .map_err(&open)?;
    check()?;
    let launch = Launcher::LaunchUriWithOptionsAsync(&uri, &options).map_err(&open)?;
    let deadline = Instant::now() + Duration::from_secs(4);
    while launch.Status().map_err(&open)?.0 == 0 {
        if let Err(error) = check() {
            let _ = launch.Cancel();
            return Err(error);
        }
        if Instant::now() >= deadline {
            let _ = launch.Cancel();
            return Err(Stage::Open.fail(app, "the launch did not finish within 4 s"));
        }
        thread::sleep(Duration::from_millis(30));
    }
    if !launch.GetResults().map_err(&open)? {
        return Err(Stage::Open.fail(app, "Windows declined the launch"));
    }
    Ok(())
}
/// Open a page of the ChatGPT app, which is the package Codex is in.
pub(crate) fn launch_chatgpt(
    route: &str,
    check: impl Fn() -> Result<(), Error>,
) -> Result<(), Error> {
    launch_route("ChatGPT", provider::CODE_PACKAGE, route, check)
}
impl Window for Surface {
    type Editor = Element;
    type Submit = IUIAutomationInvokePattern;
    fn check(&self) -> Result<(), Error> {
        self.work.check()
    }
    fn navigate(&self, route: &str) -> Result<(), Error> {
        self.work.open(provider::CODE_PACKAGE, route)
    }
    /// Wait for a steady header, then read; read again while Codex is still
    /// re-rendering the thread, for up to [`SETTLE`] (ADR 0005). Any other
    /// stop ends the read at once.
    fn thread_link(&self) -> Result<String, Error> {
        // Input in Codex from here on could change what the link proves.
        if !self.work.fenced() {
            self.work.fence()?;
        }
        // A page that has to be drawn first gets its time all the same.
        self.work.draw()?;
        let deadline = Instant::now() + SETTLE;
        self.steady(deadline)?;
        loop {
            let stop = match self.read_link() {
                Ok(link) => return Ok(link),
                Err(LinkStop::Failed(error)) => return Err(error),
                Err(LinkStop::Opened(stop)) => {
                    thread::sleep(STEADY);
                    self.close_menu();
                    LinkStop::Opened(stop)
                }
                Err(stop) => stop,
            };
            if let LinkStop::Changing(s) | LinkStop::Opened(s) = &stop {
                log::info!(
                    "codex desktop still re-rendering stage={:?} {}",
                    s.stage.name(),
                    s.detail
                );
            }
            if Instant::now() >= deadline {
                return Err(stop.error());
            }
            thread::sleep(STEADY);
        }
    }
    fn editor(&self) -> Result<(Element, String), Error> {
        let tree = self.tree()?;
        if tree
            .ax
            .nodes
            .iter()
            .any(|n| n.enabled && BUTTONS.contains(&n.role.as_str()) && BUSY.contains(&n.label()))
        {
            return Err(Error::Conflict("Codex is already processing a turn".into()));
        }
        let (i, _, value) = tree.composer()?;
        Ok((
            tree.elements[i].clone(),
            unsafe { value.CurrentValue() }.map_err(uia)?.to_string(),
        ))
    }
    fn write(&self, editor: &Element, text: &str) -> Result<(), Error> {
        self.work.write(editor, text, || self.clear(editor, text))
    }
    fn clear(&self, editor: &Element, text: &str) -> Result<(), Error> {
        self.work.take_back(text, || Ok(editor.clone()))
    }
    fn submit_control(&self, editor: &Element, text: &str) -> Result<Self::Submit, Error> {
        let tree = self.tree()?;
        let (i, footer, value) = tree.composer()?;
        let client = chat::client().map_err(uia)?;
        let same = unsafe {
            client.CompareElements(
                &editor.control().map_err(uia)?,
                &tree.elements[i].control().map_err(uia)?,
            )
        }
        .map_err(uia)?;
        if !same.as_bool() || unsafe { value.CurrentValue() }.map_err(uia)? != text {
            return Err(Error::Conflict(muster_agent::display!(
                agent_errors::DESKTOP_APP_COMPOSER_CHANGED,
                app = CODEX
            )));
        }
        let nodes: Vec<_> = tree
            .ax
            .nodes
            .iter()
            .map(|n| native_send::ControlNode {
                parent: n.parent,
                composer: n.role == "AXTextArea",
                submit: n.role == "AXButton" && n.enabled && SEND.contains(&n.label()),
                queued_delete: n.role == "AXButton"
                    && matches!(n.label(), "Delete queued message" | "删除排队消息"),
            })
            .collect();
        let index = match native_send::composer_submits_for(&nodes, i)[..] {
            [one] => one,
            [] => {
                return Err(Stage::Submit.fail(
                    CODEX,
                    format!(
                        "0 for this composer, {} enabled in the window",
                        nodes.iter().filter(|n| n.submit).count()
                    ),
                ));
            }
            ref many => return Err(Stage::Submit.ambiguous(many.len()).error(CODEX)),
        };
        if !tree.ax.preorder(footer).contains(&index) {
            return Err(Stage::Submit.fail(CODEX, "the button is outside the composer footer"));
        }
        unsafe {
            tree.control(Stage::Submit, index)?
                .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
        }
        .map_err(uia)
    }
    fn press(&self, button: &Self::Submit) -> Result<(), Error> {
        self.work.submit(
            || unsafe { button.Invoke() }.map_err(uia),
            || self.emptied(),
        )
    }
}

/// A Codex thread's question card, answered as the user would on it (ADR
/// 0005): `native_code_answer` decides which controls answer the question.
impl Cards for Surface {
    type Control = Choice;
    fn question_tree(&self) -> Result<question::Tree<Choice>, Error> {
        self.tree()?.questions()
    }
    fn selected(&self, control: &Choice) -> Option<bool> {
        Some(control.selected)
    }
    fn press_control(&self, control: &Choice) -> Result<(), Error> {
        self.check()?;
        self.work.act(|| control.element.press()).map_err(uia)
    }
    fn field_value(&self, control: &Choice) -> Result<String, Error> {
        Ok(
            unsafe { value_of(&control.element).map_err(uia)?.CurrentValue() }
                .map_err(uia)?
                .to_string(),
        )
    }
    fn write_field(&self, control: &Choice, text: &str) -> Result<(), Error> {
        let value = value_of(&control.element).map_err(uia)?;
        self.check()?;
        self.work
            .act(|| unsafe { value.SetValue(&BSTR::from(text)) })
            .map_err(uia)
    }
    fn calm(&self) -> Result<(), Error> {
        self.work.calm()
    }
    fn leave(&self) {
        self.work.leave();
    }
}

/// A read-only report of what this adapter sees in the running Codex app,
/// for calibrating it against a new app build (`muster debug ax-code`; ADR
/// 0005). Counts and flags only: no titles, addresses or text. Nothing is
/// pressed, focused or typed.
pub(crate) fn diagnostic() -> Result<String, String> {
    chat::console_ready().map_err(|e| e.to_string())?;
    let windows = provider::code_windows();
    let mut pids: Vec<u32> = windows.iter().map(|(pid, _)| *pid).collect();
    pids.sort_unstable();
    pids.dedup();
    let mut out = format!(
        "Codex desktop: {} verified processes, {} top-level windows\n",
        pids.len(),
        windows.len()
    );
    let [(pid, _)] = windows[..] else {
        out.push_str("nothing read: the adapter needs exactly one top-level window\n");
        return Ok(out);
    };
    let root = chat::chat_window(pid).map_err(|e| e.to_string())?;
    let (ax, elements, read) = chat::measured(&root);
    out.push_str(&format!(
        "snapshot: {read}; complete: {}; drawn: {}; minimized: {}; in front: {}\n",
        ax.complete,
        visit::drawn(root.window()),
        root.minimized(),
        chat::in_front(pid)
    ));
    if !ax.complete {
        return Ok(out);
    }
    let tree = Tree { ax, elements };
    let count = |pred: &dyn Fn(&AxNode) -> bool| tree.ax.nodes.iter().filter(|n| pred(n)).count();
    out.push_str(&format!(
        "dialogs: {}\n",
        count(&|n| n.subrole == "AXApplicationDialog")
    ));
    let kinds: Vec<&str> = tree
        .pages()
        .iter()
        .map(|&i| native_code_send::url_kind(&tree.ax.nodes[i].url))
        .collect();
    out.push_str(&format!(
        "top-level pages: {} (address kinds: {})\n",
        kinds.len(),
        if kinds.is_empty() {
            "none".to_string()
        } else {
            kinds.join(", ")
        }
    ));
    out.push_str(&format!("enabled text boxes: {}\n", tree.text_boxes()));
    match tree.editors() {
        Err(error) => out.push_str(&format!("ProseMirror editors: unreadable ({error})\n")),
        Ok(editors) => {
            let facts: Vec<EditorFacts> = editors.iter().map(|(_, facts, _)| *facts).collect();
            let with =
                |pred: &dyn Fn(&EditorFacts) -> bool| facts.iter().filter(|e| pred(e)).count();
            out.push_str(&format!(
                "ProseMirror editors: {} ({} on screen, {} read-only, {} inside a message or dialog, {} in the thread layout, {} with a footer)\n",
                facts.len(),
                with(&|e| !e.offscreen),
                with(&|e| e.read_only),
                with(&|e| e.contained),
                with(&|e| e.in_layout),
                with(&|e| e.footer.is_some()),
            ));
            out.push_str(&match native_code_send::choose_composer(&facts) {
                Ok((one, _)) => match &editors[one].2 {
                    Some(value) => match unsafe { value.CurrentValue() } {
                        Ok(v) if native_code_send::blank(&v.to_string()) => {
                            "composer: found, no draft\n".to_string()
                        }
                        Ok(_) => "composer: found, holds a draft\n".to_string(),
                        Err(e) => format!(
                            "composer: found, draft unreadable {:#010x}\n",
                            e.code().0 as u32
                        ),
                    },
                    None => "composer: found\n".to_string(),
                },
                Err(stop) => format!(
                    "composer: stops at {} ({})\n",
                    stop.stage.name(),
                    stop.detail
                ),
            });
        }
    }
    let buttons = |roles: &[&str], labels: &[&str]| {
        count(&|n| n.enabled && roles.contains(&n.role.as_str()) && labels.contains(&n.label()))
    };
    out.push_str(&format!(
        "thread menu candidates: {}\n",
        tree.headers().len()
    ));
    out.push_str(&format!(
        "composer nodes bounding a question card: {} by the profile's labels, {} by the adapter's rules\n",
        count(&|n| muster_agent::profile::CODEX.composer.matches(n)),
        usize::from(tree.composer_node().is_some())
    ));
    // Matched by title, as the adapter matches them; a button named only
    // in its help text is counted apart, since the adapter would miss it.
    out.push_str(&format!(
        "Chat actions buttons: {} in a toolbar, {} in all; {} more named only in help text\n",
        tree.find(&BUTTONS, &CHAT_ACTIONS, |n| n.role == "AXToolbar")
            .len(),
        tree.find(&BUTTONS, &CHAT_ACTIONS, |_| true).len(),
        count(&|n| n.enabled
            && n.title.is_empty()
            && BUTTONS.contains(&n.role.as_str())
            && CHAT_ACTIONS.contains(&n.label()))
    ));
    out.push_str(&format!(
        "enabled Send buttons: {}; enabled Stop, Steer or Queue buttons: {}\n",
        buttons(&["AXButton"], &SEND),
        buttons(&BUTTONS, &BUSY)
    ));
    // What a question card is answered with (ADR 0005), counted by the
    // profile's labels; never the question or its options.
    if let Some(cards) = muster_agent::profile::CODEX.questions.as_ref() {
        out.push_str(&format!(
            "question cards: {} Answer question buttons; {} enabled Submit, {} Next, {} Other controls; {} radio buttons ({} selected), {} checkboxes; {} answer fields showing a reply placeholder\n",
            buttons(&["AXButton"], cards.open),
            buttons(&["AXButton", "AXRadioButton", "AXCheckBox"], cards.submit),
            buttons(&["AXButton"], cards.next),
            buttons(&["AXButton", "AXRadioButton", "AXCheckBox"], cards.other),
            count(&|n| n.role == "AXRadioButton"),
            count(&|n| n.role == "AXRadioButton" && n.selected),
            count(&|n| n.role == "AXCheckBox"),
            count(&|n| matches!(n.role.as_str(), "AXTextArea" | "AXTextField")
                && [&n.title, &n.description, &n.value, &n.placeholder]
                    .iter()
                    .any(|s| cards.editor_placeholders.contains(&s.trim()))),
        ));
    }
    // Formats only, never the clipboard's data (ADR 0005).
    out.push_str(&match link_clipboard::borrowable() {
        Ok((formats, true)) => {
            format!(
                "clipboard: {formats} formats; types supported; actual backup and 128 MiB limit checked at send time\n"
            )
        }
        Ok((formats, false)) => format!(
            "clipboard: {formats} formats; one cannot be put back, so a send stops at the thread link\n"
        ),
        Err(_) => "clipboard: busy\n".to_string(),
    });
    Ok(out)
}

/// What Muster does with a desktop session on Windows (ADR 0005): it sends
/// a prompt to either app, and answers the question cards of Codex.
fn sends_only(to: &Conversation) -> Error {
    let app = to.name();
    let does = if to.app().provider() == "codex" {
        "sends prompts and answers question cards"
    } else {
        "sends prompts"
    };
    Error::Unavailable(
        format!(
            "Muster only {does} in {app} desktop on Windows; do anything else in the {app} app"
        )
        .into(),
    )
}

#[derive(Clone)]
struct Code {
    process: ProcessIdentity,
    to: Conversation,
    source: receipt::Source,
    questions: questions::Source,
    pending: Arc<WriteGuard>,
}
impl Code {
    /// The verified window of this controller's process.
    fn surface(&self) -> Result<Surface, Error> {
        Surface::of(self.process)
    }
    fn stopped(&self, what: &str) -> Error {
        Error::Unavailable(format!("The {} desktop {what} stopped", self.to.name()).into())
    }
}
// Only one operation may drive the app, even when requests name different threads.
static WINDOW: Mutex<()> = Mutex::new(());
pub fn attach_code(
    to: Conversation,
    source: receipt::Source,
    questions: questions::Source,
    pending: Arc<WriteGuard>,
) -> Result<Arc<dyn Controller>, Error> {
    let process = if to.app().provider() == "codex" {
        let windows = provider::code_windows();
        let [(pid, start)] = windows[..] else {
            return Err(Stage::Process.fail(
                CODEX,
                format!("{} verified top-level windows", windows.len()),
            ));
        };
        ProcessIdentity { pid, start }
    } else {
        claude_code::process(&to)?
    };
    // UIPI drops input to a process above this daemon's integrity level:
    // a Definite refusal instead of presses that do nothing (ADR 0006).
    if provider::elevated(process.pid) {
        return Err(Stage::Process.fail(to.name(), "the app runs as administrator"));
    }
    Ok(Arc::new(Code {
        process,
        to,
        source,
        questions,
        pending,
    }))
}
#[async_trait::async_trait]
impl Controller for Code {
    fn kind(&self) -> ControllerKind {
        ControllerKind::NativeApp
    }
    fn session_id(&self) -> String {
        self.to.session().to_owned()
    }
    fn state(&self) -> SessionState {
        SessionState::Unknown
    }
    fn process_identity(&self) -> ProcessIdentity {
        self.process
    }
    fn process_state(&self) -> ProcessState {
        self.process
            .observe(provider::observe_process_start(self.process.pid).map_err(|_| ()))
    }
    fn pending(&self) -> Vec<PendingInteraction> {
        Vec::new()
    }
    fn reports_delivery(&self) -> bool {
        true
    }
    async fn lookup_send(&self, operation: &str) -> Result<bool, Error> {
        let guard = self.pending.clone();
        let token = operation.to_owned();
        control_guard::spawn_blocking(move || matches!(guard.reconcile(),
            muster_agent::unconfirmed::Reconciled::Confirmed(origin,_) if origin.operation.as_deref()==Some(&token)))
            .await
            .map_err(|_| self.stopped("receipt check"))
    }
    fn release_unconfirmed(&self, op: &str) -> Result<(), Error> {
        self.pending.release(op)
    }
    fn confirm_delivered(
        &self,
        op: &str,
        persist: &control_guard::Confirmation,
    ) -> Result<(), Error> {
        self.pending.user_confirm(op, persist)
    }
    async fn send(&self, text: &str) -> Result<(), Error> {
        let this = self.clone();
        let text = text.to_owned();
        control_guard::spawn_blocking(move || {
            let _lock = WINDOW.try_lock().map_err(|_| {
                Error::Conflict("Another desktop app operation is in progress".into())
            })?;
            if this.to.app().provider() != "codex" {
                return claude_code::send(
                    &this.to,
                    this.process,
                    &text,
                    &this.source,
                    &this.questions,
                    &this.pending,
                );
            }
            let surface = this.surface()?;
            native_code_send::send(&surface, &this.to, &text, &this.source, &this.pending)
        })
        .await
        .map_err(|_| self.stopped("send worker"))?
    }
    async fn answer_questions(
        &self,
        interaction: &str,
        answers: &[muster_proto::v1::QuestionAnswer],
    ) -> Result<(), Error> {
        if self.to.app().provider() != "codex" {
            return Err(sends_only(&self.to));
        }
        let this = self.clone();
        let interaction = interaction.to_owned();
        let answers = answers.to_vec();
        control_guard::spawn_blocking(move || {
            let _lock = WINDOW.try_lock().map_err(|_| {
                Error::Conflict("Another desktop app operation is in progress".into())
            })?;
            let surface = this.surface()?;
            native_code_answer::answer(
                &surface,
                &this.to,
                &interaction,
                &answers,
                &this.questions,
                &this.pending,
            )
        })
        .await
        .map_err(|_| self.stopped("answer worker"))?
    }
    async fn respond(&self, _: &str, _: &str, _: &str) -> Result<(), Error> {
        Err(sends_only(&self.to))
    }
    async fn interrupt(&self) -> Result<(), Error> {
        Err(sends_only(&self.to))
    }
    async fn stop(&self) {}
}

#[cfg(test)]
mod device {
    use super::*;
    use muster_agent::profile::CODEX_APP;

    fn surface() -> Surface {
        let [(pid, start)] = provider::code_windows()[..] else {
            panic!("open the Codex desktop app in one window");
        };
        Surface::of(ProcessIdentity { pid, start }).unwrap()
    }

    /// Run on the console of a PC with the Codex desktop app, with other
    /// windows over it as well as in view. `MUSTER_CODEX_THREAD` names a
    /// thread the tester owns, with an empty composer. Goes through every
    /// step of a send but the press: it opens the thread, writes a prompt,
    /// finds the enabled Send, takes the prompt back and reads the composer
    /// again. The desktop must be as it was then.
    #[test]
    #[ignore = "drives the Codex desktop app on a device"]
    fn a_written_prompt_is_ready_to_send_and_is_taken_back() {
        const TEXT: &str = "Muster take-back test; this is never sent";
        let thread = std::env::var("MUSTER_CODEX_THREAD").expect("name a thread of your own");
        let to = Conversation::of(&CODEX_APP, &thread).unwrap();
        let front = provider::foreground_pid();
        let surface = surface();
        eprintln!("drawn before: {}", surface.work.drawn());
        let started = Instant::now();
        surface.navigate(to.route()).unwrap();
        while !to.shown_by(&surface.thread_link().unwrap()) {
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "another thread"
            );
        }
        let (editor, draft) = surface.editor().unwrap();
        assert!(
            native_code_send::blank(&draft),
            "the composer holds a draft"
        );
        surface.write(&editor, TEXT).unwrap();
        // From here on the prompt is taken back before anything fails.
        let proven = surface.thread_link().map(|link| to.shown_by(&link));
        let ready = surface.submit_control(&editor, TEXT).map(|_| ());
        let waited = started.elapsed();
        surface.clear(&editor, TEXT).unwrap();
        let (_, left) = surface.editor().unwrap();
        assert!(native_code_send::blank(&left), "the prompt stayed");
        ready.unwrap();
        assert!(proven.unwrap(), "another thread after the write");
        eprintln!("ready to send after {} ms", waited.as_millis());
        drop(surface);
        thread::sleep(Duration::from_millis(100));
        assert_eq!(provider::foreground_pid(), front, "it kept the front");
    }

    /// Run on the console of a PC where the Codex desktop app shows a
    /// thread. Reads the window as the question engine does, pressing
    /// nothing: a composer must bound every card, or no card is answered
    /// (ADR 0005).
    #[test]
    #[ignore = "reads the Codex desktop app on a device"]
    fn the_open_thread_reads_as_a_question_tree_bounded_by_its_composer() {
        let tree = surface().question_tree().unwrap();
        let composers = tree.nodes.iter().filter(|n| n.composer).count();
        eprintln!("nodes: {}, composer nodes: {composers}", tree.nodes.len());
        assert!(composers >= 1);
    }
}
