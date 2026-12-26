//! The reads and writes the AX agent makes, on Cua Driver's primitives.
//!
//! The walk is Muster's: upstream's own walker renders a tree for a model,
//! drops the nodes it finds uninteresting, reads the menu bar and does not
//! treat secure text apart. This one returns every node of one window in
//! order, marks what it could not read, and reads nothing inside a secure
//! field.

use std::collections::HashSet;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use core_foundation::array::CFArray;
use core_foundation::base::{CFType, TCFType};
use core_foundation::string::CFString;

use super::batch::{copy_multiple, NodeAttr, NodeAttributes, Reply};
use super::bindings::{
    ax_value_of, bool_of, copy_action_names_checked, copy_children_checked, element_of,
    elements_of, finite_screen_rect, frame_of, is_absent_action_names_error, is_absent_value_error,
    is_attribute_settable_checked, kAXErrorAttributeUnsupported, kAXErrorCannotComplete,
    kAXErrorFailure, kAXErrorInvalidUIElement, kAXErrorSuccess, number_of, perform_action,
    read_attr, set_bool_attr_true, set_number_attr, set_string_attr, string_of, stringish_of,
    url_of, AXError, AXUIElementRef, Ax,
};
use super::enablement;
use super::menu_reads::{is_native_menu_subtree_root, may_read_children};
use super::responsiveness::{apply_messaging_timeout, classify_ipc_error, AxIpcStop};

/// An `AXError`; 0 is success.
pub type Status = AXError;

/// How long one read waits for the app. Upstream waits 2 s; a walk that
/// meets a blocked app stops at the first such read, so this is what a
/// blocked app costs a capture.
pub const READ_TIMEOUT: Duration = Duration::from_secs(1);
/// The deepest a capture walks.
const MAX_DEPTH: u32 = 64;
/// How long the first capture of a Chromium app waits for its page tree,
/// and how much of the caller's time it leaves for the walk.
const PAGE_WAIT: Duration = Duration::from_secs(3);
const WALK_RESERVE: Duration = Duration::from_millis(1500);
/// How long an app upstream does not know as Chromium gets to build a tree
/// after it took `AXManualAccessibility`.
const TREE_SETTLE: Duration = Duration::from_millis(300);
/// A capture goes past an element that does not answer while the app itself
/// does, but stops at this many; and how long the app gets to show that it does.
const SLOW_ELEMENTS: u32 = 3;
const APP_CHECK: Duration = Duration::from_millis(250);
/// How long the last look at a control before its value is written waits.
const WRITE_CHECK: Duration = Duration::from_millis(250);
/// The longest one request for a covered page's pending changes waits.
const FLUSH_WAIT: Duration = Duration::from_millis(500);
/// How long a written value gets to read back, and how often it is read.
const VALUE_WAIT: Duration = Duration::from_millis(300);
const VALUE_POLL: Duration = Duration::from_millis(20);

const WEB_AREA: &str = "AXWebArea";
const SECURE: &str = "AXSecureTextField";

/// One batched read per element. Upstream's own list also asks for frames,
/// ranges, help and labels, which a snapshot does not show.
const REQUEST: [NodeAttr; 11] = [
    NodeAttr::Role,
    NodeAttr::Subrole,
    NodeAttr::Title,
    NodeAttr::Description,
    NodeAttr::Value,
    NodeAttr::Identifier,
    NodeAttr::PlaceholderValue,
    NodeAttr::Enabled,
    NodeAttr::Focused,
    NodeAttr::Selected,
    // Last: a read without the children asks for the names before it.
    NodeAttr::Children,
];

/// What says whether a value may be kept, and the value.
const SECRET: [NodeAttr; 3] = [NodeAttr::Role, NodeAttr::Subrole, NodeAttr::Value];

thread_local! {
    static NAMES: CFArray<CFString> = names(&REQUEST);
    static NAMES_WITHOUT_CHILDREN: CFArray<CFString> = names(&REQUEST[..REQUEST.len() - 1]);
    static SECRECY: CFArray<CFString> = names(&SECRET);
}

fn names(attributes: &[NodeAttr]) -> CFArray<CFString> {
    let names: Vec<CFString> = attributes
        .iter()
        .map(|attribute| CFString::new(attribute.name()))
        .collect();
    CFArray::from_CFTypes(&names)
}

/// An element of one app, kept for a later read or write.
#[derive(Clone, Debug)]
pub struct Element {
    ax: Ax,
    pid: i32,
    /// Inside web content, whose changes a covered window reports late.
    web: bool,
}

impl PartialEq for Element {
    fn eq(&self, other: &Self) -> bool {
        self.ax == other.ax
    }
}

/// What an element says about itself. Secure text has no `value`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Attributes {
    pub role: String,
    pub subrole: String,
    pub title: String,
    pub description: String,
    pub value: String,
    pub identifier: String,
    pub placeholder: String,
    pub enabled: bool,
    pub focused: bool,
    pub selected: bool,
    pub actions: Vec<String>,
    pub value_settable: bool,
}

/// One window, its elements in walk order with their depth, and whether
/// every one of them was read.
#[derive(Debug, Default)]
pub struct Window {
    pub title: String,
    pub nodes: Vec<(u32, Attributes, Element)>,
    pub complete: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureError {
    /// The app shows no window Accessibility can read.
    NoWindow,
    /// The app stopped answering.
    Unresponsive,
    /// The window's own read failed.
    Unreadable,
}

/// The answer to one write and how long the app took over it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Delivered {
    pub status: Status,
    pub elapsed: Duration,
}

/// Why a value was not written. Nothing reached the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotSent {
    /// It is secure text now.
    Secure,
    /// The control holds a number and the text is not a finite one.
    NeedsNumber,
    /// What the control holds could not be read.
    Unread,
}

/// What an element holds as its value.
enum Held {
    Secure,
    Open(Option<CFType>),
}

/// Why a node has no attributes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unread {
    /// It went away.
    Gone,
    Failed(AXError),
    Stopped(AxIpcStop),
}

/// The answer to one batched read, or single reads where the app refuses
/// batches (upstream's fallback, which stops at the first timeout).
enum Slots {
    Batch(CFArray),
    Single(NodeAttributes),
}

impl Slots {
    fn value(&self, attribute: NodeAttr) -> Option<CFType> {
        match self {
            Self::Batch(values) => {
                let slot = REQUEST.iter().position(|a| *a == attribute)?;
                let value = *values.get(slot as isize)?;
                // SAFETY: the reply owns its values and outlives the borrow.
                (!value.is_null()).then(|| unsafe { CFType::wrap_under_get_rule(value) })
            }
            // SAFETY: `read_node` keeps the element alive around the reads.
            Self::Single(attributes) => unsafe { attributes.value(attribute) },
        }
    }

    fn text(&self, attribute: NodeAttr) -> String {
        self.value(attribute)
            .as_ref()
            .and_then(text_of)
            .unwrap_or_default()
    }

    fn flag(&self, attribute: NodeAttr) -> Option<bool> {
        self.value(attribute).as_ref().and_then(bool_of)
    }

    /// The error a batched reply carries in place of `attribute`, unless it
    /// only says there is none.
    fn failure(&self, attribute: NodeAttr) -> Option<AXError> {
        failure_in(&self.value(attribute)?)
    }

    fn stop(&self) -> Option<AxIpcStop> {
        match self {
            Self::Batch(_) => None,
            Self::Single(attributes) => attributes.ipc_stop(),
        }
    }
}

/// The error a value in a batched reply stands for, unless it only says the
/// element has none.
fn failure_in(value: &CFType) -> Option<AXError> {
    const AX_VALUE_AX_ERROR: i32 = 5;
    // SAFETY: a live CF value; the kind is checked before it is copied.
    let error: AXError = unsafe { ax_value_of(value, AX_VALUE_AX_ERROR) }?;
    (error != kAXErrorSuccess && !is_absent_value_error(error)).then_some(error)
}

/// A string, number, boolean or URL as text.
fn text_of(value: &CFType) -> Option<String> {
    stringish_of(value)
        .map(|value| value.state_value)
        .or_else(|| url_of(value))
}

/// Bounds the requests that follow on `element` by `deadline`; how long each
/// of them may take, or a stop once there is no time left.
fn bound(element: &Ax, deadline: Instant) -> Result<f32, Unread> {
    // SAFETY: `element` is a live element this process retains.
    unsafe { apply_messaging_timeout(**element, Some(deadline), READ_TIMEOUT.as_secs_f32()) }
        .ok_or(Unread::Stopped(AxIpcStop::Timeout))
}

/// What a failed request says about the walk: go on without the node, or
/// stop asking this app.
fn unread(error: AXError, started: Instant, applied: f32, deadline: Instant) -> Unread {
    if error == kAXErrorInvalidUIElement {
        return Unread::Gone;
    }
    match classify_ipc_error(
        error,
        started.elapsed(),
        applied,
        Some(deadline),
        Instant::now(),
    ) {
        Some(stop) => Unread::Stopped(stop),
        None => Unread::Failed(error),
    }
}

/// One request to `element`, bounded by `deadline`. `None` when `absent`
/// says the failure only means there is no such thing.
fn ask<T>(
    element: &Ax,
    deadline: Instant,
    absent: impl Fn(AXError) -> bool,
    request: impl FnOnce(AXUIElementRef) -> Result<T, AXError>,
) -> Result<Option<T>, Unread> {
    let applied = bound(element, deadline)?;
    let started = Instant::now();
    match request(**element) {
        Ok(answer) => Ok(Some(answer)),
        Err(error) if absent(error) => Ok(None),
        Err(error) => Err(unread(error, started, applied, deadline)),
    }
}

fn attribute(element: &Ax, name: &str, deadline: Instant) -> Result<Option<CFType>, Unread> {
    // SAFETY: `ask` passes the live element it was given.
    ask(element, deadline, is_absent_value_error, |raw| unsafe {
        read_attr(raw, name)
    })
    .map(Option::flatten)
}

fn element_attribute(element: &Ax, name: &str, deadline: Instant) -> Result<Option<Ax>, Unread> {
    // SAFETY: a live CF value; its type is checked before it is retained.
    Ok(attribute(element, name, deadline)?.and_then(|value| unsafe { element_of(&value) }))
}

fn children(element: &Ax, deadline: Instant) -> Result<Vec<Ax>, Unread> {
    // SAFETY: `ask` passes the live element it was given.
    ask(element, deadline, is_absent_value_error, |raw| unsafe {
        copy_children_checked(raw)
    })
    .map(Option::unwrap_or_default)
}

/// One element's place in the walk.
struct Pending {
    element: Ax,
    depth: u32,
    /// Below a native menu, which may be closed.
    in_menu: bool,
    web: bool,
}

struct Read {
    attributes: Attributes,
    children: Vec<Ax>,
    in_menu: bool,
    web: bool,
    /// Whether the app said what it is, so that it is not secure text.
    known: bool,
    /// Something about the node or its children could not be read.
    partial: bool,
}

/// Reads one element: one batched request, its action names and, for a role
/// in `value_roles`, whether its value takes a write.
fn read_node(
    pending: &Pending,
    value_roles: &[&str],
    with_children: bool,
    deadline: Instant,
) -> Result<Read, Unread> {
    let element = &pending.element;
    // Asking a closed menu for its children makes AppKit run the app's menu
    // delegate, so below a menu they wait until it is known to be open.
    let batched = with_children && !pending.in_menu;
    let applied = bound(element, deadline)?;
    let started = Instant::now();
    let request = if batched {
        &NAMES
    } else {
        &NAMES_WITHOUT_CHILDREN
    };
    // SAFETY: `element` is live for the whole function.
    let slots = match request.with(|names| unsafe { copy_multiple(**element, names) }) {
        Reply::Values(values) => Slots::Batch(values),
        Reply::Unanswered(error) => return Err(unread(error, started, applied, deadline)),
        Reply::Refused => Slots::Single(NodeAttributes::Single {
            element: **element,
            deadline: Some(deadline),
            stop: Default::default(),
        }),
    };
    // Without its subrole a node may be secure text: its value is left out,
    // and so is what a text field holds inside.
    let kind = |attr: NodeAttr| -> Result<String, Unread> {
        let value = match &slots {
            Slots::Batch(_) => match slots.failure(attr) {
                Some(error) => return Err(unread(error, started, applied, deadline)),
                None => slots.value(attr),
            },
            // An app that takes no batches, or an element that is gone.
            Slots::Single(_) => attribute(element, attr.name(), deadline)?,
        };
        Ok(value.as_ref().and_then(text_of).unwrap_or_default())
    };
    let role = kind(NodeAttr::Role)?;
    let (subrole, known) = match kind(NodeAttr::Subrole) {
        Ok(subrole) => (subrole, true),
        Err(Unread::Failed(_)) => (String::new(), false),
        Err(stopped) => return Err(stopped),
    };
    let secure = is_secure(&role, &subrole);
    let takes_text = value_roles.contains(&role.as_str());
    let web = pending.web || role == WEB_AREA;
    let in_menu = !web && (pending.in_menu || is_native_menu_subtree_root(&role));
    let mut partial = !known;
    // SAFETY: `ask` passes the live element it was given.
    let actions = match ask(
        element,
        deadline,
        is_absent_action_names_error,
        |raw| unsafe { copy_action_names_checked(raw) },
    ) {
        Ok(actions) => actions.unwrap_or_default(),
        // AppKit answers so for a custom element without actions; the
        // element itself was read.
        Err(Unread::Failed(_)) => Vec::new(),
        Err(stopped) => return Err(stopped),
    };
    let value_settable = !secure
        && known
        && takes_text
        && match ask(element, deadline, is_absent_value_error, |raw| unsafe {
            is_attribute_settable_checked(raw, "AXValue")
        }) {
            Ok(settable) => settable.unwrap_or(false),
            Err(Unread::Failed(_)) => {
                partial = true;
                false
            }
            Err(stopped) => return Err(stopped),
        };
    let attributes = Attributes {
        title: slots.text(NodeAttr::Title),
        description: slots.text(NodeAttr::Description),
        // Secure text is never kept, even in memory.
        value: if secure || !known {
            String::new()
        } else {
            slots.text(NodeAttr::Value)
        },
        identifier: slots.text(NodeAttr::Identifier),
        placeholder: slots.text(NodeAttr::PlaceholderValue),
        enabled: slots.flag(NodeAttr::Enabled).unwrap_or(true),
        focused: slots.flag(NodeAttr::Focused).unwrap_or(false),
        selected: slots.flag(NodeAttr::Selected).unwrap_or(false),
        actions,
        value_settable,
        role,
        subrole,
    };
    if let Some(stop) = slots.stop() {
        return Err(Unread::Stopped(stop));
    }
    // What a secure field holds inside is its text in another form.
    let children = if !with_children || secure || (!known && takes_text) {
        Vec::new()
    } else if batched && matches!(slots, Slots::Batch(_)) {
        partial |= slots.failure(NodeAttr::Children).is_some();
        slots
            .value(NodeAttr::Children)
            // SAFETY: a live CF value; its type is checked first.
            .and_then(|value| unsafe { elements_of(&value) })
            .unwrap_or_default()
    } else if in_menu && !menu_is_open(element, &attributes, deadline)? {
        Vec::new()
    } else {
        match self::children(element, deadline) {
            Ok(children) => children,
            Err(Unread::Failed(_)) => {
                partial = true;
                Vec::new()
            }
            Err(stopped) => return Err(stopped),
        }
    };
    Ok(Read {
        attributes,
        children,
        in_menu,
        web,
        known,
        partial,
    })
}

/// Upstream's rule for reading below a menu: its item is selected, or the
/// menu itself is on screen.
fn menu_is_open(element: &Ax, node: &Attributes, deadline: Instant) -> Result<bool, Unread> {
    let on_screen = node.role == "AXMenu"
        && match frame(element, deadline) {
            Ok(frame) => frame.is_some(),
            Err(Unread::Gone | Unread::Failed(_)) => false,
            Err(stopped) => return Err(stopped),
        };
    Ok(may_read_children(
        &node.role,
        Some(node.selected),
        on_screen,
    ))
}

fn window_of(app: &Ax, deadline: Instant) -> Result<Option<Ax>, Unread> {
    for name in ["AXFocusedWindow", "AXMainWindow"] {
        match element_attribute(app, name, deadline) {
            Ok(Some(window)) => return Ok(Some(window)),
            // An app may have one of them and fail the other.
            Ok(None) | Err(Unread::Gone | Unread::Failed(_)) => {}
            Err(stopped) => return Err(stopped),
        }
    }
    match attribute(app, "AXWindows", deadline) {
        // SAFETY: a live CF value; its type is checked first.
        Ok(windows) => Ok(windows
            .and_then(|windows| unsafe { elements_of(&windows) })
            .and_then(|windows| windows.into_iter().next())),
        Err(Unread::Gone | Unread::Failed(_)) => Ok(None),
        Err(stopped) => Err(stopped),
    }
}

/// Asks one document for its pending changes before it is read. Chromium
/// sends them to the process that answers Accessibility on a rendering pass,
/// which a covered or hidden window does not get, so such a window keeps
/// answering with the tree from before the last action. A hit test makes the
/// document under the point send them first (upstream's
/// `flush_pending_web_updates`) and has no effect on the page. Upstream tests
/// the middle of a window's first document; where that is an iframe, the
/// document around it stays behind, so this also tests a corner, and the walk
/// asks every document it meets.
fn refresh_page(pid: i32, page: &Ax, window: &Ax, deadline: Instant) -> Result<(), Unread> {
    let (Some(page), Some(window)) = (frame(page, deadline)?, frame(window, deadline)?) else {
        return Ok(());
    };
    let Some([left, top, right, bottom]) = overlap(page, window) else {
        return Ok(());
    };
    hit(pid, [(left + right) / 2.0, (top + bottom) / 2.0], deadline)?;
    hit(pid, [left + 1.0, top + 1.0], deadline)
}

/// `[x, y, width, height]` on the screen, unless it is empty.
fn frame(element: &Ax, deadline: Instant) -> Result<Option<[f64; 4]>, Unread> {
    let Some(position) = attribute(element, "AXPosition", deadline)? else {
        return Ok(None);
    };
    let size = attribute(element, "AXSize", deadline)?;
    // SAFETY: live CF values; their types are checked first.
    let frame = unsafe { frame_of(&position, || size) };
    Ok(frame.and_then(|[x, y, width, height]| finite_screen_rect(x, y, width, height)))
}

/// The part of `a` inside `b`, as `[left, top, right, bottom]`.
fn overlap(a: [f64; 4], b: [f64; 4]) -> Option<[f64; 4]> {
    let left = a[0].max(b[0]);
    let top = a[1].max(b[1]);
    let right = (a[0] + a[2]).min(b[0] + b[2]);
    let bottom = (a[1] + a[3]).min(b[1] + b[3]);
    (right - left >= 1.0 && bottom - top >= 1.0).then_some([left, top, right, bottom])
}

/// One hit test in the app at a screen point. It posts no input.
fn hit(pid: i32, [x, y]: [f64; 2], deadline: Instant) -> Result<(), Unread> {
    let Some(app) = Ax::app(pid) else {
        return Err(Unread::Gone);
    };
    bound(&app, deadline)?;
    app.at(x, y);
    if Instant::now() < deadline {
        Ok(())
    } else {
        Err(Unread::Stopped(AxIpcStop::Timeout))
    }
}

/// A process lifetime: its pid and start time.
type Process = (i32, (u64, u64));

/// The processes upstream does not know as Chromium that were asked for
/// their web content anyway.
static ASKED: Mutex<Option<HashSet<Process>>> = Mutex::new(None);

/// Asks a Chromium app for its web content and waits for the page tree, once
/// per process lifetime. An app that embeds Chromium under a name upstream
/// does not know is asked the way the native backend asks it.
fn ask_for_web_content(pid: i32, app: &Ax, deadline: Instant) -> Result<(), Unread> {
    if enablement::is_chromium_family(pid) {
        let until = (Instant::now() + PAGE_WAIT).min(
            deadline
                .checked_sub(WALK_RESERVE)
                .unwrap_or_else(Instant::now),
        );
        // SAFETY: `app` is the live application element of `pid`.
        return match unsafe {
            enablement::ensure_chromium_ax_enabled_within(pid, **app, Some(until))
        } {
            Some(AxIpcStop::AppUnresponsive) => Err(Unread::Stopped(AxIpcStop::AppUnresponsive)),
            // The page is not there yet; the capture says so.
            Some(AxIpcStop::Timeout) | None => Ok(()),
        };
    }
    let Some(started) = enablement::process_start_stamp(pid) else {
        return Ok(());
    };
    let process = (pid, started);
    // Not held across the request: another app must not wait for this one.
    let asked = || ASKED.lock().unwrap_or_else(PoisonError::into_inner);
    if asked().get_or_insert_with(HashSet::new).contains(&process) {
        return Ok(());
    }
    bound(app, deadline)?;
    // SAFETY: `app` is live.
    let status = unsafe { set_bool_attr_true(**app, "AXManualAccessibility") };
    if status == kAXErrorSuccess || status == kAXErrorAttributeUnsupported {
        asked().get_or_insert_with(HashSet::new).insert(process);
    }
    if status == kAXErrorSuccess {
        std::thread::sleep(TREE_SETTLE);
    }
    Ok(())
}

/// Whether the app itself still answers.
fn answers(app: &Ax, deadline: Instant) -> bool {
    !matches!(
        attribute(app, "AXRole", deadline),
        Err(Unread::Stopped(_) | Unread::Gone)
    )
}

/// The most of a page a walk met.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Page {
    None,
    /// A document without contents.
    Empty,
    Read,
}

/// One walk through a window.
struct Walk {
    stack: Vec<Pending>,
    seen: HashSet<Ax>,
    nodes: Vec<(u32, Attributes, Element)>,
    complete: bool,
    page: Page,
}

impl Walk {
    fn from(window: &Ax) -> Self {
        Self {
            stack: vec![Pending {
                element: window.clone(),
                depth: 0,
                in_menu: false,
                web: false,
            }],
            seen: HashSet::new(),
            nodes: Vec::new(),
            complete: true,
            page: Page::None,
        }
    }

    fn add(&mut self, pid: i32, pending: Pending, read: Read) {
        self.complete &= !read.partial;
        if read.attributes.role == WEB_AREA {
            self.page = self.page.max(if read.children.is_empty() {
                Page::Empty
            } else {
                Page::Read
            });
        }
        let depth = pending.depth;
        if depth < MAX_DEPTH {
            let children = read.children.into_iter().rev().map(|element| Pending {
                element,
                depth: depth + 1,
                in_menu: read.in_menu,
                web: read.web,
            });
            self.stack.extend(children);
        } else if !read.children.is_empty() {
            self.complete = false;
        }
        let element = Element {
            ax: pending.element,
            pid,
            web: read.web,
        };
        self.nodes.push((depth, read.attributes, element));
    }
}

/// The focused window of `pid` (else its main, else its first), at most
/// `max_nodes` elements within `budget`. It raises and activates nothing.
pub fn capture(
    pid: u32,
    max_nodes: usize,
    budget: Duration,
    value_roles: &[&str],
) -> Result<Window, CaptureError> {
    let deadline = Instant::now() + budget;
    let stopped = |why| match why {
        // Out of time or blocked: another backend would only wait again.
        Unread::Stopped(_) => CaptureError::Unresponsive,
        Unread::Gone | Unread::Failed(_) => CaptureError::Unreadable,
    };
    let pid = i32::try_from(pid).map_err(|_| CaptureError::NoWindow)?;
    let app = Ax::app(pid).ok_or(CaptureError::NoWindow)?;
    // Before anything is written to the app: one without a window is left
    // as it was.
    let window = window_of(&app, deadline)
        .map_err(stopped)?
        .ok_or(CaptureError::NoWindow)?;
    ask_for_web_content(pid, &app, deadline).map_err(stopped)?;
    let has_pages = enablement::chromium_web_process(pid);
    let title = attribute(&window, "AXTitle", deadline)
        .ok()
        .flatten()
        .as_ref()
        .and_then(text_of)
        .unwrap_or_default();
    let mut walk = Walk::from(&window);
    // The walk that met a page about to be replaced.
    let mut before: Option<Walk> = None;
    let mut slow = 0;
    // What it is when the time is up before the first element.
    let mut last = Unread::Stopped(AxIpcStop::Timeout);
    while let Some(pending) = walk.stack.pop() {
        if walk.nodes.len() >= max_nodes || Instant::now() >= deadline {
            walk.complete = false;
            break;
        }
        if !walk.seen.insert(pending.element.clone()) {
            continue;
        }
        let mut read = read_node(&pending, value_roles, true, deadline);
        let page = matches!(&read, Ok(read) if read.attributes.role == WEB_AREA);
        if has_pages && page {
            let until = (Instant::now() + FLUSH_WAIT).min(deadline);
            match refresh_page(pid, &pending.element, &window, until) {
                Ok(()) => read = read_node(&pending, value_roles, true, deadline),
                Err(why @ (Unread::Stopped(AxIpcStop::AppUnresponsive) | Unread::Gone)) => {
                    read = Err(why);
                }
                // What was read may be from before the page's last changes.
                Err(_) => walk.complete = false,
            }
        }
        // The page was replaced, by its last changes or since its parent was
        // read, and the list it came from is older than that. What is gone
        // outside a page may have been one.
        if has_pages && (page || !pending.web) && matches!(read, Err(Unread::Gone)) {
            last = Unread::Gone;
            if before.is_some() {
                walk.complete = false;
            } else {
                before = Some(std::mem::replace(&mut walk, Walk::from(&window)));
            }
            continue;
        }
        match read {
            Ok(read) => walk.add(pid, pending, read),
            // It vanished mid-walk: left out.
            Err(Unread::Gone) => last = Unread::Gone,
            // It takes its subtree with it, so the capture is not whole.
            Err(why @ Unread::Failed(_)) => {
                last = why;
                walk.complete = false;
            }
            // Asking a blocked app again would wait again, node by node. But
            // one element may be slow alone: a page's own process answers
            // for it, and the window around it is still there to read.
            Err(why @ Unread::Stopped(_)) => {
                last = why;
                walk.complete = false;
                slow += 1;
                let alone = why == Unread::Stopped(AxIpcStop::AppUnresponsive)
                    && !walk.nodes.is_empty()
                    && slow < SLOW_ELEMENTS
                    && answers(&app, (Instant::now() + APP_CHECK).min(deadline));
                if !alone {
                    break;
                }
            }
        }
    }
    // The app was too busy with its new page to be read again.
    if let (true, Some(first)) = (walk.nodes.is_empty(), before) {
        walk = Walk {
            complete: false,
            ..first
        };
    }
    let Walk {
        nodes,
        mut complete,
        page,
        ..
    } = walk;
    if nodes.is_empty() {
        return Err(stopped(last));
    }
    if page == Page::Read {
        enablement::web_content_seen(pid);
    } else if enablement::page_may_come(pid, page == Page::Empty) {
        complete = false;
    }
    Ok(Window {
        title,
        nodes,
        complete,
    })
}

impl Element {
    /// The element read again.
    pub fn read(&self, value_roles: &[&str]) -> Result<Attributes, Status> {
        self.flush();
        let pending = Pending {
            element: self.ax.clone(),
            depth: 0,
            in_menu: false,
            web: self.web,
        };
        read_node(&pending, value_roles, false, Instant::now() + READ_TIMEOUT)
            .map_err(|why| match why {
                Unread::Gone => kAXErrorInvalidUIElement,
                Unread::Failed(error) => error,
                Unread::Stopped(_) => kAXErrorCannotComplete,
            })
            .and_then(|read| read.known.then_some(read.attributes).ok_or(kAXErrorFailure))
    }

    /// Whether this is the element its app would send a key to.
    pub fn is_focused(&self) -> bool {
        self.flush();
        Ax::app(self.pid).is_some_and(|app| {
            element_attribute(&app, "AXFocusedUIElement", Instant::now() + READ_TIMEOUT)
                .is_ok_and(|focused| focused.is_some_and(|focused| focused == self.ax))
        })
    }

    /// `AXPress`, once.
    pub fn press(&self, timeout: Duration) -> Delivered {
        // SAFETY: `deliver` passes this element, which is live.
        self.deliver(timeout, |raw| unsafe { perform_action(raw, "AXPress") })
    }

    /// `AXFocused`, once. It does not make the app active.
    pub fn focus(&self, timeout: Duration) -> Delivered {
        // SAFETY: `deliver` passes this element, which is live.
        self.deliver(timeout, |raw| unsafe {
            set_bool_attr_true(raw, "AXFocused")
        })
    }

    /// `AXValue`, once, in the form the control takes (see [`form`]).
    pub fn set_value(&self, text: &str, timeout: Duration) -> Result<Delivered, NotSent> {
        let held = self
            .held(Instant::now() + WRITE_CHECK)
            .map_err(|_| NotSent::Unread)?;
        let Held::Open(now) = held else {
            return Err(NotSent::Secure);
        };
        let holds_number = now.as_ref().and_then(number_of).is_some();
        match form(text, holds_number, self.web)? {
            // SAFETY: `deliver` passes this element, which is live.
            Form::Text => Ok(self.deliver(timeout, |raw| unsafe {
                set_string_attr(raw, "AXValue", text)
            })),
            // SAFETY: as above.
            Form::Number(number) => Ok(self.deliver(timeout, |raw| unsafe {
                set_number_attr(raw, "AXValue", number)
            })),
        }
    }

    /// The value as text once it reads as `written`, or as it stands after a
    /// moment: a page applies a write and reports it on its own time.
    pub fn settled_value(&self, written: &str) -> Option<String> {
        let deadline = Instant::now() + VALUE_WAIT;
        loop {
            self.flush();
            let value = self.value();
            let settled = value.as_deref().is_some_and(|value| {
                value == written || finite(written).is_some_and(|n| finite(value) == Some(n))
            });
            if settled || Instant::now() >= deadline {
                return value;
            }
            std::thread::sleep(VALUE_POLL);
        }
    }

    /// The value now; none for secure text or one that could not be read.
    fn value(&self) -> Option<String> {
        match self.held(Instant::now() + READ_TIMEOUT).ok()? {
            Held::Open(value) => value.as_ref().and_then(text_of),
            Held::Secure => None,
        }
    }

    /// The value, read together with what says whether it is secure text.
    /// Where that cannot be told, this fails.
    fn held(&self, deadline: Instant) -> Result<Held, Unread> {
        let applied = bound(&self.ax, deadline)?;
        let started = Instant::now();
        // SAFETY: this element is live.
        let values = match SECRECY.with(|names| unsafe { copy_multiple(*self.ax, names) }) {
            Reply::Values(values) => Some(values),
            Reply::Refused => None,
            Reply::Unanswered(error) => return Err(unread(error, started, applied, deadline)),
        };
        let slot = |index: usize| -> Result<Option<CFType>, Unread> {
            let Some(values) = &values else {
                return attribute(&self.ax, SECRET[index].name(), deadline);
            };
            let Some(value) = values.get(index as isize).filter(|value| !value.is_null()) else {
                return Ok(None);
            };
            // SAFETY: the reply owns its values and outlives the borrow.
            let value = unsafe { CFType::wrap_under_get_rule(*value) };
            match failure_in(&value) {
                Some(error) => Err(unread(error, started, applied, deadline)),
                None => Ok(Some(value)),
            }
        };
        let kind = |index| {
            Ok(slot(index)?
                .as_ref()
                .and_then(string_of)
                .unwrap_or_default())
        };
        if is_secure(&kind(0)?, &kind(1)?) {
            return Ok(Held::Secure);
        }
        slot(2).map(Held::Open)
    }

    /// Asks the document this element is in for its pending changes (see
    /// [`refresh_page`]): at the element's own place, or, where that is out
    /// of the window, in the middle of the page as upstream does. A failure
    /// changes nothing: the read after it says what it finds.
    fn flush(&self) {
        if !self.web || !enablement::chromium_web_process(self.pid) {
            return;
        }
        let deadline = Instant::now() + FLUSH_WAIT;
        let Ok(Some(window)) = element_attribute(&self.ax, "AXWindow", deadline) else {
            return;
        };
        let (Ok(own), Ok(around)) = (frame(&self.ax, deadline), frame(&window, deadline)) else {
            return;
        };
        let visible = own
            .zip(around)
            .and_then(|(own, around)| overlap(own, around));
        if let Some([left, top, right, bottom]) = visible {
            let _ = hit(
                self.pid,
                [(left + right) / 2.0, (top + bottom) / 2.0],
                deadline,
            );
        } else {
            // SAFETY: `window` is a live window of this element's app.
            unsafe {
                enablement::flush_pending_web_updates_within(self.pid, *window, Some(deadline));
            }
        }
    }

    /// Sends one request that changes the app, under `timeout`.
    fn deliver(
        &self,
        timeout: Duration,
        send: impl FnOnce(AXUIElementRef) -> AXError,
    ) -> Delivered {
        self.ax.set_timeout(timeout.as_secs_f32());
        let started = Instant::now();
        let status = send(*self.ax);
        let elapsed = started.elapsed();
        self.ax.set_timeout(READ_TIMEOUT.as_secs_f32());
        Delivered { status, elapsed }
    }
}

fn is_secure(role: &str, subrole: &str) -> bool {
    role == SECURE || subrole == SECURE
}

/// How a value is written.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Form {
    Text,
    Number(f64),
}

/// An AppKit control that holds a number takes one and refuses text. A page
/// takes text only, a number empties its field; but words are kept from a
/// control of either kind that holds a number.
fn form(text: &str, holds_number: bool, web: bool) -> Result<Form, NotSent> {
    match finite(text) {
        _ if !holds_number => Ok(Form::Text),
        Some(number) if !web => Ok(Form::Number(number)),
        Some(_) => Ok(Form::Text),
        None if web && text.is_empty() => Ok(Form::Text),
        None => Err(NotSent::NeedsNumber),
    }
}

fn finite(text: &str) -> Option<f64> {
    text.trim().parse().ok().filter(|n: &f64| n.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_visible_overlap_is_hit_tested() {
        let window = [-100.0, 50.0, 200.0, 100.0];
        assert_eq!(
            overlap([-150.0, 0.0, 100.0, 100.0], window),
            Some([-100.0, 50.0, -50.0, 100.0])
        );
        assert_eq!(overlap([100.0, 50.0, 10.0, 10.0], window), None);
        assert_eq!(overlap([0.0, 149.5, 10.0, 10.0], window), None);
    }

    #[test]
    fn only_a_finite_number_is_one() {
        assert_eq!(finite(" 42.5 "), Some(42.5));
        for text in ["", "loud", "NaN", "inf", "-infinity", "1e999", "1,5"] {
            assert_eq!(finite(text), None, "{text}");
        }
    }

    #[test]
    fn a_value_is_written_in_the_form_its_control_takes() {
        use NotSent::NeedsNumber;
        for (text, holds_number, web, expected) in [
            ("loud", false, false, Ok(Form::Text)),
            ("42", false, false, Ok(Form::Text)),
            ("", false, true, Ok(Form::Text)),
            ("42", true, false, Ok(Form::Number(42.0))),
            ("42", true, true, Ok(Form::Text)),
            ("", true, true, Ok(Form::Text)),
            ("", true, false, Err(NeedsNumber)),
            ("loud", true, false, Err(NeedsNumber)),
            ("loud", true, true, Err(NeedsNumber)),
            ("NaN", true, false, Err(NeedsNumber)),
        ] {
            assert_eq!(form(text, holds_number, web), expected, "{text:?}");
        }
    }

    #[test]
    fn secure_text_is_known_by_role_or_subrole() {
        assert!(is_secure("AXTextField", SECURE));
        assert!(is_secure(SECURE, ""));
        assert!(!is_secure("AXTextField", ""));
    }

    /// An element of a process that is not there: whether it is secure
    /// cannot be told, so nothing is read from it or sent to it.
    #[test]
    fn an_element_that_cannot_be_read_is_not_written() {
        let element = Element {
            ax: Ax::app(i32::MAX).unwrap(),
            pid: i32::MAX,
            web: false,
        };
        let sent = element.set_value("text", Duration::from_millis(200));
        assert_eq!(sent, Err(NotSent::Unread));
        assert_eq!(element.settled_value("text"), None);
        assert!(element.read(&[]).is_err());
    }

    /// No Accessibility permission needed: this process has no window, and
    /// asking says so within the budget and writes to nothing.
    #[test]
    fn a_process_without_a_window_is_an_error_in_time() {
        let started = Instant::now();
        let captured = capture(std::process::id(), 10, Duration::from_secs(2), &[]);
        assert!(captured.is_err());
        assert!(started.elapsed() < Duration::from_secs(3));
        assert_eq!(
            capture(u32::MAX, 10, Duration::from_secs(1), &[]).unwrap_err(),
            CaptureError::NoWindow
        );
    }
}
