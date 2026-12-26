//! The AX agent's macOS adapter (ADR 0024): lists apps, reads one window
//! and acts on one element, all in the background. It never activates an
//! app, raises a window, moves the pointer or reads the screen. Which app,
//! which element and whether to act are decided in
//! `muster_agent::ax_agent` and musterd.

use std::collections::HashSet;
use std::ffi::{CStr, c_char, c_void};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use muster_agent::ax_agent::{
    self as rules, Act, Acted, Backend, Capture, Handle, Node, Os, RunningApp,
};
use muster_agent::ax_engine::failure::{self, Class};
use muster_agent::local_input::Owner;
use muster_agent::native_key::Key;

use super::ax::{self, AXError, DELIVERY_TIMEOUT, Element};

type Id = *mut c_void;
type Sel = *const c_void;

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Sel;
    fn objc_msgSend();
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(pool: *mut c_void);
}

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}

/// `NSApplicationActivationPolicyRegular`: an app with a Dock tile and
/// windows.
const REGULAR: isize = 0;
/// The deepest a snapshot walks.
const MAX_DEPTH: u32 = 64;

/// One batched read per element, in this order.
const ATTRIBUTES: [&str; 11] = [
    "AXRole",
    "AXSubrole",
    "AXTitle",
    "AXDescription",
    "AXValue",
    "AXIdentifier",
    "AXPlaceholderValue",
    "AXEnabled",
    "AXFocused",
    "AXSelected",
    "AXChildren",
];
const CHILDREN: usize = 10;

/// Roles whose value a person types or picks.
pub(super) const VALUE_ROLES: [&str; 6] = [
    "AXTextField",
    "AXTextArea",
    "AXComboBox",
    "AXSearchField",
    "AXSlider",
    "AXIncrementor",
];

/// `kAXErrorInvalidUIElement`: the element is gone.
const GONE: AXError = -25202;
/// How long a Chromium app gets to build its web contents' tree after
/// its first `AXManualAccessibility` (ADR 0024).
const TREE_SETTLE: Duration = Duration::from_millis(300);

/// The processes, by pid and start time, whose `AXManualAccessibility`
/// this process has set (or that do not have it). A pid reused by a new
/// process is a new entry; a failed set is tried again next time.
static MANUAL: Mutex<Option<HashSet<(u32, u64)>>> = Mutex::new(None);

/// The not-supported answers: an app that is no Chromium app is not asked
/// again.
const NOT_SUPPORTED: [AXError; 2] = [-25205, -25206];

pub struct MacAxAgent;

/// The adapter that reads and writes through `backend`.
pub fn backend(backend: Backend) -> Arc<dyn Os> {
    match backend {
        Backend::Native => Arc::new(MacAxAgent),
        Backend::Cua => Arc::new(super::cua_ax::CuaAxBackend),
    }
}

/// What one delivering call did. It waited up to [`DELIVERY_TIMEOUT`], as
/// long as the provider controllers' do, and what an error means is Shared
/// Rust's to say (archived ADR 0414 D1).
pub(super) fn acted(code: AXError, elapsed: Duration) -> Acted {
    // i18n: diagnostic detail inside an operation error
    let why = || format!("Accessibility error {code}");
    match failure::classify_status("ax_agent", code, elapsed, DELIVERY_TIMEOUT, true) {
        None => Acted::Applied { value: None },
        Some(failure) if failure.class == Class::UnknownOutcome => Acted::Unknown(why()),
        Some(_) => Acted::NotDone(why()),
    }
}

impl MacAxAgent {
    /// One key to the app itself, by the route ADR 0006 sets.
    pub(super) fn key(&self, pid: u32, key: Key) -> Acted {
        match super::app_keys::send(&Element::application(pid), key) {
            Ok(route) => rules::key_sent(route, self.frontmost() == Some(pid)),
            Err(failure) if failure.nothing_sent() => Acted::NotDone(failure.to_string()),
            Err(failure) => Acted::Unknown(failure.to_string()),
        }
    }
}

impl Os for MacAxAgent {
    fn apps(&self) -> Vec<RunningApp> {
        running_apps()
    }

    fn signed(&self, pid: u32, requirement: &str) -> bool {
        super::codesign::process_satisfies(pid, requirement)
    }

    fn trusted(&self) -> bool {
        ax::trusted()
    }

    fn capture(&self, pid: u32, max_nodes: usize, budget: Duration) -> Result<Capture, String> {
        let started = Instant::now();
        let app = Element::application(pid);
        // Chromium apps expose their web contents only when asked. This
        // sets no focus and shows nothing, but it is a write: the app keeps
        // building its accessibility tree until it quits, as it does for a
        // screen reader (archived ADR 0534 D1). Set once per process; the first
        // time, give the tree a moment to appear.
        let process = (pid, super::codesign::process_start(pid).unwrap_or_default());
        let set = MANUAL
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_with(HashSet::new)
            .contains(&process);
        if !set {
            let answer = app.set_bool("AXManualAccessibility", true);
            if answer.is_ok() || answer.is_err_and(|status| NOT_SUPPORTED.contains(&status)) {
                MANUAL
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get_or_insert_with(HashSet::new)
                    .insert(process);
            }
            if answer.is_ok() {
                std::thread::sleep(TREE_SETTLE);
            }
        }
        let window = app
            .element("AXFocusedWindow")
            .or_else(|| app.element("AXMainWindow"))
            .or_else(|| first_window(&app))
            // i18n: diagnostic detail inside an operation error
            .ok_or_else(|| "the app shows no window Accessibility can read".to_owned())?;
        let title = window
            .attribute("AXTitle")
            .as_ref()
            .and_then(value_text)
            .unwrap_or_default();
        let mut nodes = Vec::new();
        let mut handles: Vec<Handle> = Vec::new();
        let mut seen = HashSet::new();
        let mut stack = vec![(window, 0u32)];
        let mut complete = true;
        while let Some((element, depth)) = stack.pop() {
            if nodes.len() >= max_nodes || started.elapsed() > budget {
                complete = false;
                break;
            }
            if !seen.insert(element.clone()) {
                continue;
            }
            let read = match read_node(&element, depth) {
                Ok(read) => read,
                Err(code) => {
                    // A node that vanished mid-walk is left out; one that
                    // could not be read takes its subtree with it, so the
                    // capture says it is not whole.
                    if code != GONE {
                        complete = false;
                    }
                    continue;
                }
            };
            complete &= read.whole;
            if depth < MAX_DEPTH {
                for child in read.children.into_iter().rev() {
                    stack.push((child, depth + 1));
                }
            } else if !read.children.is_empty() {
                complete = false;
            }
            nodes.push(read.node);
            handles.push(Arc::new(element));
        }
        if nodes.is_empty() {
            // i18n: diagnostic detail inside an operation error
            return Err("the window could not be read".to_owned());
        }
        Ok(Capture {
            window: title,
            nodes,
            handles,
            complete,
        })
    }

    fn read(&self, element: &Handle) -> Result<Node, String> {
        let element = element_of(element)?;
        read_node(element, 0)
            .and_then(|read| read.known.then_some(read.node).ok_or(-25200))
            // i18n: diagnostic detail inside an operation error
            .map_err(|code| format!("the element could not be read (Accessibility error {code})"))
    }

    fn focused(&self, pid: u32, element: &Handle) -> bool {
        let Ok(element) = element_of(element) else {
            return false;
        };
        Element::application(pid)
            .element("AXFocusedUIElement")
            .is_some_and(|focused| &focused == element)
    }

    fn act(&self, pid: u32, element: &Handle, act: &Act) -> Acted {
        let element = match element_of(element) {
            Ok(element) => element,
            Err(why) => return Acted::NotDone(why),
        };
        let done = |(status, elapsed): (Result<(), AXError>, Duration)| {
            acted(status.err().unwrap_or(0), elapsed)
        };
        match act {
            Act::Press => {
                let pressed = element.press_timed();
                done((pressed.status, pressed.elapsed))
            }
            Act::Focus => done(element.delivering(|e| e.set_bool("AXFocused", true))),
            Act::SetValue(text) => {
                match done(element.delivering(|e| e.set_string("AXValue", text))) {
                    Acted::Applied { .. } => Acted::Applied {
                        value: element.attribute("AXValue").as_ref().and_then(value_text),
                    },
                    other => other,
                }
            }
            Act::Key(key) => self.key(pid, *key),
        }
    }

    fn input_generation(&self, pid: u32) -> u64 {
        super::input::target_input_generation(pid)
    }

    fn watch_input(&self, pid: u32, period: Duration) {
        super::input::keep_target_watched(pid, Instant::now() + period);
    }

    fn input_idle(&self, pid: u32) -> Duration {
        super::input::target_input_idle(&[pid])
    }

    fn frontmost(&self) -> Option<u32> {
        match super::events::foreground_owner() {
            Owner::Process(pid) => Some(pid),
            _ => None,
        }
    }
}

fn element_of(handle: &Handle) -> Result<&Element, String> {
    handle
        .downcast_ref::<Element>()
        // i18n: diagnostic detail inside an operation error
        .ok_or_else(|| "not an element of this Mac".to_owned())
}

fn first_window(app: &Element) -> Option<Element> {
    let windows = app.attribute("AXWindows")?;
    Element::elements_of(&windows).into_iter().next()
}

/// A value read back as text: a string, a URL, or a number, fractional
/// ones included. `None` when there is none to read. A string is read as
/// UTF-16 and an unpaired surrogate becomes U+FFFD: an app may cut text in
/// the middle of a pair, and CFString's own UTF-8 conversion panics on it.
fn value_text(value: &core_foundation::base::CFType) -> Option<String> {
    if let Some(string) = value.downcast::<core_foundation::string::CFString>() {
        return Some(ax::utf16_lossy(&string));
    }
    ax::value_string(value).or_else(|| {
        value
            .downcast::<core_foundation::number::CFNumber>()
            .and_then(|n| n.to_f64())
            .map(|n| n.to_string())
    })
}

/// One element as read.
struct Read {
    node: Node,
    children: Vec<Element>,
    /// Whether its children, or that it has none, could be read.
    whole: bool,
    /// Whether its subrole could be read. If not, it may be secure text: it
    /// has no value here, and what a text field holds inside is left out.
    known: bool,
}

/// One batched read plus the element's action names and, for value roles,
/// whether its value is settable.
fn read_node(element: &Element, depth: u32) -> Result<Read, AXError> {
    let values = element.attributes_checked(&ATTRIBUTES)?;
    let value = |i: usize| values[i].as_ref().ok().and_then(|v| v.as_ref());
    let text = |i: usize| value(i).and_then(value_text).unwrap_or_default();
    let flag = |i: usize| value(i).and_then(ax::value_bool);
    let role = text(0);
    if role.is_empty() && values[0].is_err() {
        return Err(*values[0].as_ref().err().unwrap_or(&-25202));
    }
    let subrole = text(1);
    let known = values[1].is_ok();
    let secure = role == "AXSecureTextField" || subrole == "AXSecureTextField";
    let value_role = VALUE_ROLES.contains(&role.as_str());
    let node = Node {
        depth,
        title: text(2),
        description: text(3),
        // Secure text is never kept, even in memory.
        value: if secure || !known {
            String::new()
        } else {
            text(4)
        },
        identifier: text(5),
        placeholder: text(6),
        enabled: flag(7).unwrap_or(true),
        focused: flag(8).unwrap_or(false),
        selected: flag(9).unwrap_or(false),
        actions: element.action_names(),
        value_settable: !secure && known && value_role && element.settable("AXValue"),
        role,
        subrole,
    };
    let children = value(CHILDREN)
        .filter(|_| known || !value_role)
        .map(Element::elements_of)
        .unwrap_or_default();
    Ok(Read {
        node,
        children,
        whole: known && values[CHILDREN].is_ok(),
        known,
    })
}

fn class(name: &CStr) -> Id {
    // SAFETY: a NUL-terminated name; an unknown class returns null.
    unsafe { objc_getClass(name.as_ptr()) }
}

fn sel(name: &CStr) -> Sel {
    // SAFETY: a NUL-terminated selector name; registration is idempotent.
    unsafe { sel_registerName(name.as_ptr()) }
}

/// An `NSString` as UTF-8, read inside the caller's autorelease pool.
///
/// # Safety
/// `string` is null or a live `NSString`.
unsafe fn ns_string(string: Id) -> String {
    if string.is_null() {
        return String::new();
    }
    // SAFETY: `-UTF8String` takes no argument and returns a pointer valid
    // for the enclosing autorelease pool.
    unsafe {
        let utf8 = std::mem::transmute::<
            unsafe extern "C" fn(),
            unsafe extern "C" fn(Id, Sel) -> *const c_char,
        >(objc_msgSend);
        let raw = utf8(string, sel(c"UTF8String"));
        if raw.is_null() {
            String::new()
        } else {
            CStr::from_ptr(raw).to_string_lossy().into_owned()
        }
    }
}

/// `NSWorkspace.runningApplications` with a regular activation policy.
fn running_apps() -> Vec<RunningApp> {
    let workspace_class = class(c"NSWorkspace");
    if workspace_class.is_null() {
        return Vec::new();
    }
    let mut apps = Vec::new();
    // SAFETY: NSWorkspace and NSRunningApplication read-only accessors,
    // each taking no argument (or an index for `-objectAtIndex:`); every
    // object is autoreleased and read before the pool is popped.
    unsafe {
        let pool = objc_autoreleasePoolPush();
        let object = std::mem::transmute::<
            unsafe extern "C" fn(),
            unsafe extern "C" fn(Id, Sel) -> Id,
        >(objc_msgSend);
        let at = std::mem::transmute::<
            unsafe extern "C" fn(),
            unsafe extern "C" fn(Id, Sel, usize) -> Id,
        >(objc_msgSend);
        let count = std::mem::transmute::<
            unsafe extern "C" fn(),
            unsafe extern "C" fn(Id, Sel) -> usize,
        >(objc_msgSend);
        let integer = std::mem::transmute::<
            unsafe extern "C" fn(),
            unsafe extern "C" fn(Id, Sel) -> isize,
        >(objc_msgSend);
        let pid_of = std::mem::transmute::<
            unsafe extern "C" fn(),
            unsafe extern "C" fn(Id, Sel) -> libc::pid_t,
        >(objc_msgSend);
        let boolean = std::mem::transmute::<
            unsafe extern "C" fn(),
            unsafe extern "C" fn(Id, Sel) -> i8,
        >(objc_msgSend);
        let workspace = object(workspace_class, sel(c"sharedWorkspace"));
        let list = object(workspace, sel(c"runningApplications"));
        let total = if list.is_null() {
            0
        } else {
            count(list, sel(c"count"))
        };
        for index in 0..total {
            let app = at(list, sel(c"objectAtIndex:"), index);
            if app.is_null() || integer(app, sel(c"activationPolicy")) != REGULAR {
                continue;
            }
            let pid = pid_of(app, sel(c"processIdentifier"));
            if pid <= 0 || boolean(app, sel(c"isTerminated")) != 0 {
                continue;
            }
            let bundle_id = ns_string(object(app, sel(c"bundleIdentifier")));
            if bundle_id.is_empty() {
                continue;
            }
            apps.push(RunningApp {
                pid: pid as u32,
                bundle_id,
                name: ns_string(object(app, sel(c"localizedName"))),
                frontmost: boolean(app, sel(c"isActive")) != 0,
            });
        }
        objc_autoreleasePoolPop(pool);
    }
    apps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_session_lists_regular_apps_with_bundle_ids() {
        // Lists without Accessibility; the test runner itself is no
        // regular app, so only the shape is checked.
        for app in running_apps() {
            assert!(app.pid > 0);
            assert!(!app.bundle_id.is_empty());
        }
    }

    /// Reads the frontmost app's window. It presses nothing, but it is a
    /// write: like every capture it sets `AXManualAccessibility` on that
    /// app, which a Chromium or Electron app keeps until it quits. Needs
    /// Accessibility for the test binary: `cargo test -p muster-platform
    /// ax_agent -- --ignored`.
    #[test]
    #[ignore]
    fn captures_the_frontmost_window() {
        let agent = MacAxAgent;
        assert!(
            agent.trusted(),
            "Accessibility is not granted to this binary"
        );
        let front = agent.frontmost().expect("a frontmost app");
        let capture = agent
            .capture(front, 500, Duration::from_secs(5))
            .expect("a window");
        assert!(!capture.nodes.is_empty());
        assert_eq!(capture.nodes.len(), capture.handles.len());
        let again = agent.read(&capture.handles[0]).expect("the window again");
        assert_eq!(again.role, capture.nodes[0].role);
    }

    /// Text an app cut in the middle of a surrogate pair reads with a
    /// replacement character instead of panicking.
    #[test]
    fn an_unpaired_surrogate_reads_as_a_replacement() {
        use core_foundation::base::TCFType;
        let units: Vec<u16> = "ab".encode_utf16().chain([0xD83D]).collect();
        // SAFETY: a valid buffer of UTF-16 units; the string copies it.
        let string = unsafe {
            core_foundation::string::CFString::wrap_under_create_rule(
                core_foundation_sys::string::CFStringCreateWithCharacters(
                    std::ptr::null(),
                    units.as_ptr(),
                    units.len() as _,
                ),
            )
        };
        assert_eq!(
            value_text(&string.as_CFType()).as_deref(),
            Some("ab\u{FFFD}")
        );
        let plain = core_foundation::string::CFString::new("caf\u{e9} \u{1F600}");
        assert_eq!(
            value_text(&plain.as_CFType()).as_deref(),
            Some("caf\u{e9} \u{1F600}")
        );
        let empty = core_foundation::string::CFString::new("");
        assert_eq!(ax::utf16_lossy(&empty), "");
    }
}
