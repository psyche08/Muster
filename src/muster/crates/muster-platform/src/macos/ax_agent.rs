//! The AX agent's macOS adapter (ADR 0534): lists apps, reads one window
//! and acts on one element, all in the background. It never activates an
//! app, raises a window, moves the pointer or reads the screen. Which app,
//! which element and whether to act are decided in
//! `muster_agent::ax_agent` and musterd.

use std::collections::HashSet;
use std::ffi::{CStr, c_char, c_void};
use std::sync::Arc;
use std::time::{Duration, Instant};

use muster_agent::ax_agent::{Act, Acted, Capture, Handle, Node, Os, RunningApp};
use muster_agent::local_input::Owner;

use super::ax::{self, AXError, Element};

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
const VALUE_ROLES: [&str; 6] = [
    "AXTextField",
    "AXTextArea",
    "AXComboBox",
    "AXSearchField",
    "AXSlider",
    "AXIncrementor",
];

/// Accessibility errors that mean the app did nothing: a bad argument, a
/// gone element, an unsupported attribute or action, the API disabled.
const NOTHING_DONE: [AXError; 6] = [-25201, -25202, -25205, -25206, -25208, -25211];

pub struct MacAxAgent;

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
        // Chromium apps expose their web contents only when asked; this
        // sets no focus and shows nothing.
        let _ = app.set_bool("AXManualAccessibility", true);
        let window = app
            .element("AXFocusedWindow")
            .or_else(|| app.element("AXMainWindow"))
            .or_else(|| first_window(&app))
            // i18n: diagnostic detail inside an operation error
            .ok_or_else(|| "the app shows no window Accessibility can read".to_owned())?;
        let title = window.string("AXTitle").unwrap_or_default();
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
            let Ok((node, children)) = read_node(&element, depth) else {
                // A node that vanished mid-walk is left out, not the walk.
                continue;
            };
            if depth < MAX_DEPTH {
                for child in children.into_iter().rev() {
                    stack.push((child, depth + 1));
                }
            } else if !children.is_empty() {
                complete = false;
            }
            nodes.push(node);
            handles.push(Arc::new(element));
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
            .map(|(node, _)| node)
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
        let done = |status: Result<(), AXError>| match status {
            Ok(()) => Acted::Applied { value: None },
            Err(code) if NOTHING_DONE.contains(&code) => {
                // i18n: diagnostic detail inside an operation error
                Acted::NotDone(format!("Accessibility error {code}"))
            }
            // i18n: diagnostic detail inside an operation error
            Err(code) => Acted::Unknown(format!("Accessibility error {code}")),
        };
        match act {
            Act::Press => done(element.press()),
            Act::Focus => done(element.set_bool("AXFocused", true)),
            Act::SetValue(text) => match done(element.set_string("AXValue", text)) {
                Acted::Applied { .. } => Acted::Applied {
                    value: Some(element.string("AXValue").unwrap_or_default()),
                },
                other => other,
            },
            Act::Key(key) => match super::app_keys::send(&Element::application(pid), *key) {
                Ok(_) => Acted::Applied { value: None },
                Err(failure) if failure.nothing_sent() => Acted::NotDone(failure.to_string()),
                Err(failure) => Acted::Unknown(failure.to_string()),
            },
        }
    }

    fn input_generation(&self, pid: u32) -> u64 {
        super::input::target_input_generation(pid)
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

/// One element's node and its children, in one batched read plus its
/// action names and, for value roles, whether its value is settable.
fn read_node(element: &Element, depth: u32) -> Result<(Node, Vec<Element>), AXError> {
    let values = element.attributes_checked(&ATTRIBUTES)?;
    let value = |i: usize| values[i].as_ref().ok().and_then(|v| v.as_ref());
    let text = |i: usize| value(i).and_then(ax::value_string).unwrap_or_default();
    let flag = |i: usize| value(i).and_then(ax::value_bool);
    let role = text(0);
    if role.is_empty() && values[0].is_err() {
        return Err(*values[0].as_ref().err().unwrap_or(&-25202));
    }
    let subrole = text(1);
    let secure = role == "AXSecureTextField" || subrole == "AXSecureTextField";
    let value_role = VALUE_ROLES.contains(&role.as_str());
    let node = Node {
        depth,
        title: text(2),
        description: text(3),
        // Secure text is never kept, even in memory.
        value: if secure { String::new() } else { text(4) },
        identifier: text(5),
        placeholder: text(6),
        enabled: flag(7).unwrap_or(true),
        focused: flag(8).unwrap_or(false),
        selected: flag(9).unwrap_or(false),
        actions: element.action_names(),
        value_settable: !secure && value_role && element.settable("AXValue"),
        role,
        subrole,
    };
    let children = value(CHILDREN)
        .map(Element::elements_of)
        .unwrap_or_default();
    Ok((node, children))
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

    /// Reads the frontmost app's window without acting on it. Needs
    /// Accessibility for the test binary: `cargo test -p muster-platform
    /// ax_agent -- --ignored`.
    #[test]
    #[ignore]
    fn captures_a_real_window_read_only() {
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
}
