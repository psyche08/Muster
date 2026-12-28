//! Translate Chromium's Windows UI Automation tree into the shared chat tree.
use super::{Windows, provider, visit::Visit};
use crate::Platform;
use muster_agent::{
    Error,
    desktop_chat::{AxNode, AxTree, ChatApp},
};
pub(crate) use provider::{elevated, observe_process_start, process, process_start};
use std::cell::OnceCell;
use std::time::{Duration, Instant};
use windows::{
    Win32::{Foundation::HWND, System::Com::*, UI::Accessibility::*},
    core::{AgileReference, BSTR, Interface, Result as WinResult},
};
use windows_sys::Win32::UI::{
    Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
    WindowsAndMessaging::{
        GWL_EXSTYLE, GetForegroundWindow, GetWindowLongW, GetWindowThreadProcessId,
        SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER,
        SWP_NOSIZE, SetWindowLongW, SetWindowPos, ShowWindowAsync, WS_EX_NOACTIVATE,
    },
};

thread_local! { static CLIENT: OnceCell<IUIAutomation> = const { OnceCell::new() }; }
/// The longest one UI Automation connection or transaction may wait for
/// the provider before the call fails (ADR 0006). Without it a hung app
/// blocks for UIA's default, several seconds per call.
const UIA_TIMEOUT_MS: u32 = 2000;
pub(super) fn client() -> WinResult<IUIAutomation> {
    CLIENT.with(|cell| {
        if let Some(c) = cell.get() {
            return Ok(c.clone());
        }
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let c: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            if let Ok(bounded) = c.cast::<IUIAutomation2>() {
                let _ = bounded.SetConnectionTimeout(UIA_TIMEOUT_MS);
                let _ = bounded.SetTransactionTimeout(UIA_TIMEOUT_MS);
            }
            let _ = cell.set(c.clone());
            Ok(c)
        }
    })
}

#[derive(Clone, Debug)]
pub(crate) struct Element {
    pid: u32,
    hwnd: isize,
    node: Option<AgileReference<IUIAutomationElement>>,
}
impl Element {
    /// The top-level window this element was read from.
    pub(super) fn window(&self) -> isize {
        self.hwnd
    }
}
impl PartialEq for Element {
    fn eq(&self, other: &Self) -> bool {
        self.pid == other.pid && self.hwnd == other.hwnd && self.node == other.node
    }
}
fn unavailable() -> windows::core::Error {
    windows::core::Error::from_hresult(windows::core::HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32))
}
/// The window's thread did not answer the hang probe: nothing was read
/// from or sent to it (ADR 0006).
fn not_responding() -> windows::core::Error {
    windows::core::Error::from_hresult(windows::core::HRESULT(UIA_E_TIMEOUT as i32))
}
impl Element {
    pub(crate) fn application(pid: u32) -> Self {
        Self {
            pid,
            hwnd: provider::window(pid).unwrap_or(0),
            node: None,
        }
    }
    /// Whether its window is reduced to its taskbar button.
    pub(super) fn minimized(&self) -> bool {
        provider::minimized(self.hwnd)
    }
    pub(crate) fn enable_manual_accessibility(&self) {} // UIA activates the Chromium provider on first request.
    pub(super) fn control(&self) -> WinResult<IUIAutomationElement> {
        client()?;
        if self.hwnd == 0
            || provider::window(self.pid) != Some(self.hwnd)
            || console_ready().is_err()
        {
            return Err(unavailable());
        }
        // Before every read and pattern call: a hung window would hold
        // the call until the UIA timeout and may act on it late.
        if provider::hung(self.hwnd) {
            return Err(not_responding());
        }
        self.node.as_ref().ok_or_else(unavailable)?.resolve()
    }
    pub(crate) fn press(&self) -> WinResult<()> {
        let node = self.control()?;
        unsafe {
            if !node.CurrentIsEnabled()?.as_bool() {
                return Err(unavailable());
            }
            if let Ok(pattern) =
                node.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
            {
                return pattern.Invoke();
            }
            if let Ok(pattern) = node.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                UIA_SelectionItemPatternId,
            ) {
                return pattern.Select();
            }
            if let Ok(pattern) = node.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                UIA_ExpandCollapsePatternId,
            ) {
                // A press toggles a disclosure, as AXPress does on macOS:
                // Shared Rust picks the direction from its state (ADR 0006).
                use muster_agent::desktop_chat::{Disclosure, toggle_disclosure};
                let state = pattern.CurrentExpandCollapseState()?;
                let state = if state == ExpandCollapseState_Expanded {
                    Disclosure::Expanded
                } else if state == ExpandCollapseState_PartiallyExpanded {
                    Disclosure::Partial
                } else if state == ExpandCollapseState_LeafNode {
                    Disclosure::Leaf
                } else {
                    Disclosure::Collapsed
                };
                return match toggle_disclosure(state) {
                    Some(Disclosure::Collapsed) => pattern.Collapse(),
                    Some(_) => pattern.Expand(),
                    None => Err(unavailable()),
                };
            }
            if let Ok(toggle) =
                node.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
            {
                return toggle.Toggle();
            }
            node.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(
                UIA_LegacyIAccessiblePatternId,
            )?
            .DoDefaultAction()
        }
    }
    pub(crate) fn set_bool(&self, attr: &str, value: bool) -> WinResult<()> {
        if attr != "AXFocused" || !value {
            return Err(unavailable());
        }
        unsafe { self.control()?.SetFocus() }
    }
    pub(crate) fn has_action(&self, action: &str) -> bool {
        let Ok(n) = self.control() else { return false };
        unsafe {
            match action {
                "AXScrollDownByPage" => n
                    .GetCurrentPatternAs::<IUIAutomationScrollPattern>(UIA_ScrollPatternId)
                    .is_ok(),
                "AXScrollToVisible" => n
                    .GetCurrentPatternAs::<IUIAutomationScrollItemPattern>(UIA_ScrollItemPatternId)
                    .is_ok(),
                _ => false,
            }
        }
    }
    pub(crate) fn action_names(&self) -> Vec<&'static str> {
        ["AXScrollDownByPage", "AXScrollToVisible"]
            .into_iter()
            .filter(|a| self.has_action(a))
            .collect()
    }
    pub(crate) fn perform(&self, action: &str) -> WinResult<()> {
        let n = self.control()?;
        unsafe {
            match action {
                "AXScrollDownByPage" => n
                    .GetCurrentPatternAs::<IUIAutomationScrollPattern>(UIA_ScrollPatternId)?
                    .Scroll(ScrollAmount_NoAmount, ScrollAmount_LargeIncrement),
                "AXScrollToVisible" => n
                    .GetCurrentPatternAs::<IUIAutomationScrollItemPattern>(UIA_ScrollItemPatternId)?
                    .ScrollIntoView(),
                _ => Err(unavailable()),
            }
        }
    }
}
/// Rust drops fields in declaration order. Remove the activation bit
/// *before* Visit posts asynchronous Z-order restoration. Otherwise a
/// concurrent style write can put WS_EX_TOPMOST back after the demotion
/// and prevent the next covered visit from raising the window.
pub(crate) struct ChatWindow {
    _activation: ActivationGuard,
    visit: Visit,
    restore: RestoreMinimized,
}

/// SW_SHOWNOACTIVATE alone cannot prevent Chromium activating itself
/// during a UIA write. Own just the bit added on the verified window.
struct ActivationGuard {
    pid: u32,
    start: u64,
    hwnd: isize,
    added: bool,
}

impl ActivationGuard {
    fn acquire(root: &Element, start: u64) -> Result<Self, Error> {
        let mut guard = Self {
            pid: root.pid,
            start,
            hwnd: root.hwnd,
            added: false,
        };
        let h = root.hwnd as _;
        // SAFETY: the caller verified this provider and its unique HWND.
        unsafe {
            if GetForegroundWindow() != h {
                let style = GetWindowLongW(h, GWL_EXSTYLE) as u32;
                if style & WS_EX_NOACTIVATE == 0 {
                    if style == 0
                        || SetWindowLongW(h, GWL_EXSTYLE, (style | WS_EX_NOACTIVATE) as i32) == 0
                    {
                        return Err(Error::Unavailable(
                            "Cannot guard background Claude activation".into(),
                        ));
                    }
                    guard.added = true;
                }
            }
        }
        Ok(guard)
    }

    fn same_window(&self) -> bool {
        let mut owner = 0;
        // A popup may make the primary window ambiguous. Only remove
        // our bit from the exact HWND still owned by the original launch.
        unsafe { GetWindowThreadProcessId(self.hwnd as _, &mut owner) };
        owner == self.pid && process_start(self.pid) == Some(self.start)
    }
}

impl Drop for ActivationGuard {
    fn drop(&mut self) {
        if self.added && self.same_window() {
            // SAFETY: preserve unrelated changes before restoring Z order.
            unsafe {
                let style = GetWindowLongW(self.hwnd as _, GWL_EXSTYLE) as u32;
                if style & WS_EX_NOACTIVATE != 0 {
                    SetWindowLongW(
                        self.hwnd as _,
                        GWL_EXSTYLE,
                        (style & !WS_EX_NOACTIVATE) as i32,
                    );
                }
            }
        }
    }
}

struct RestoreMinimized {
    pid: u32,
    start: u64,
    hwnd: isize,
    input: u64,
    minimized: bool,
}

impl RestoreMinimized {
    fn unchanged(&self) -> bool {
        console_ready().is_ok()
            && process_start(self.pid) == Some(self.start)
            && provider::window(self.pid) == Some(self.hwnd)
            && target_input_generation(self.pid) == self.input
    }
}

impl Drop for RestoreMinimized {
    fn drop(&mut self) {
        if self.minimized && self.unchanged() && !provider::minimized(self.hwnd) {
            // SAFETY: the same verified window, without activating another.
            unsafe { ShowWindowAsync(self.hwnd as _, SW_SHOWMINNOACTIVE) };
        }
    }
}

impl ChatWindow {
    pub(crate) async fn prepare(
        app: ChatApp,
        root: &Element,
        start: u64,
    ) -> Result<Option<Self>, Error> {
        if app != ChatApp::Claude {
            return Ok(None);
        }
        muster_agent::control_guard::check()?;
        console_ready()?;
        window(root)?;
        if process_start(root.pid) != Some(start) || provider::hung(root.hwnd) {
            return Err(Error::Unavailable("Claude window unavailable".into()));
        }
        finish_paint();
        let guard = Self {
            _activation: ActivationGuard::acquire(root, start)?,
            visit: Visit::background(root.hwnd),
            restore: RestoreMinimized {
                pid: root.pid,
                start,
                hwnd: root.hwnd,
                input: target_input_generation(root.pid),
                minimized: root.minimized(),
            },
        };
        if guard.restore.minimized {
            guard.check()?;
            // SAFETY: request a non-activating restore of the bound HWND.
            if unsafe { ShowWindowAsync(root.hwnd as _, SW_SHOWNOACTIVATE) } == 0 {
                return Err(Error::Unavailable(
                    "Could not restore the Claude window".into(),
                ));
            }
            let started = Instant::now();
            loop {
                tokio::time::sleep(Duration::from_millis(50)).await;
                guard.check()?;
                if !root.minimized() {
                    break;
                }
                if started.elapsed() >= Duration::from_secs(3) {
                    return Err(Error::Unavailable("Claude window did not restore".into()));
                }
            }
        }
        // A restore can place a maximized window over the user's app
        // despite not activating it. Put it behind that app before drawing.
        if guard.restore.minimized {
            guard.check()?;
            unsafe {
                let front = GetForegroundWindow();
                if !front.is_null() && front as isize != root.hwnd {
                    SetWindowPos(
                        root.hwnd as _,
                        front,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER,
                    );
                }
            }
        }
        guard.draw()?;
        Ok(Some(guard))
    }

    fn check(&self) -> Result<(), Error> {
        muster_agent::control_guard::check()?;
        if !self.restore.unchanged() {
            return Err(Error::Conflict(
                "Claude window or local input changed".into(),
            ));
        }
        Ok(())
    }

    pub(crate) fn needs_paint(&self) -> bool {
        self.restore.minimized || self.visit.raised()
    }

    pub(crate) fn draw(&self) -> Result<(), Error> {
        self.check()?;
        self.visit.give_back();
        if !self.visit.draw(|| self.check())? {
            return Err(Error::Unavailable(
                "Claude conversation is not drawn".into(),
            ));
        }
        self.check()
    }
}

/// Retain only an already prepared visit. Neither status queries nor
/// passive transcript polling may initiate a restore or a new visit.
struct Paint {
    operation: String,
    session: Option<String>,
    window: ChatWindow,
}

static PAINT: std::sync::Mutex<Option<Paint>> = std::sync::Mutex::new(None);

fn finish_paint() {
    PAINT.lock().unwrap().take();
}

pub(crate) fn hold_paint(window: ChatWindow, operation: String) {
    let allowed = muster_agent::control_guard::current_check();
    let budget = if window.visit.raised() { 15 } else { 60 };
    let until = Instant::now() + Duration::from_secs(budget);
    *PAINT.lock().unwrap() = Some(Paint {
        operation: operation.clone(),
        session: None,
        window,
    });
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(200)).await;
            let revoked = allowed.as_ref().is_some_and(|check| !check());
            let mut paint = PAINT.lock().unwrap();
            let Some(p) = paint.as_ref().filter(|p| p.operation == operation) else {
                return;
            };
            if revoked
                || Instant::now() >= until
                || !p.window.restore.unchanged()
                || provider::minimized(p.window.restore.hwnd)
            {
                paint.take();
                return;
            }
        }
    });
}

pub(crate) fn bind_paint(operation: &str, session: &str) {
    let mut paint = PAINT.lock().unwrap();
    if let Some(p) = paint.as_mut().filter(|p| p.operation == operation) {
        p.session = Some(session.to_owned());
    }
}

pub(crate) fn observed_reply(pid: u32, start: u64, shown: &str, complete: bool) {
    let mut paint = PAINT.lock().unwrap();
    if let Some(p) = paint.as_ref()
        && p.window.restore.pid == pid
        && p.window.restore.start == start
        && let Some(session) = &p.session
        && (session != shown || complete)
    {
        paint.take();
    }
}

/// Request a fresh layout from Chromium without typing, rewriting the
/// prompt or activating a background editor through SetFocus.
pub(crate) fn refresh_composer(editor: &Element) {
    if let Ok(n) = editor.control() {
        unsafe {
            if let Ok(scroll) =
                n.GetCurrentPatternAs::<IUIAutomationScrollItemPattern>(UIA_ScrollItemPatternId)
            {
                let _ = scroll.ScrollIntoView();
            }
        }
    }
}

pub(crate) fn draft(_: ChatApp, e: &Element, text: &str) -> WinResult<()> {
    let n = e.control()?;
    unsafe {
        if n.CurrentControlType()? != UIA_EditControlTypeId || !n.CurrentIsEnabled()?.as_bool() {
            return Err(unavailable());
        }
        if let Ok(p) = n.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) {
            return p.SetValue(&BSTR::from(text));
        }
        n.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(
            UIA_LegacyIAccessiblePatternId,
        )?
        .SetValue(&BSTR::from(text))
    }
}
pub(crate) fn target_input_generation(_: u32) -> u64 {
    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    if unsafe { GetLastInputInfo(&mut info) } != 0 {
        return u64::from(info.dwTime);
    }
    // A failed observation must never produce two matching generation reads.
    static FAILED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1 << 32);
    FAILED.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}
/// How long nobody has typed or moved the mouse on this desktop; zero when
/// that cannot be read.
pub(super) fn input_idle() -> Duration {
    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: an out-pointer whose size is stated, and a plain call.
    unsafe {
        if GetLastInputInfo(&mut info) == 0 {
            return Duration::ZERO;
        }
        let now = windows_sys::Win32::System::SystemInformation::GetTickCount();
        Duration::from_millis(now.wrapping_sub(info.dwTime).into())
    }
}
/// Whether focusing a control can bring the app to the front: UIA
/// `SetFocus` activates the target's window (ADR 0006).
pub(crate) const FOCUS_TAKES_FOREGROUND: bool = true;

/// Whether `pid` owns the foreground window now.
pub(crate) fn in_front(pid: u32) -> bool {
    provider::foreground_pid() == Some(pid)
}

pub(crate) fn console_ready() -> Result<(), Error> {
    if Windows.locked() {
        Err(Error::Unavailable(
            "Windows desktop session is locked or disconnected".into(),
        ))
    } else {
        Ok(())
    }
}
pub(crate) fn chat_window(pid: u32) -> Result<Element, Error> {
    window(&Element::application(pid))
}
pub(crate) fn window(e: &Element) -> Result<Element, Error> {
    if e.hwnd == 0 || provider::window(e.pid) != Some(e.hwnd) {
        return Err(Error::Conflict(
            "Provider window changed or is ambiguous".into(),
        ));
    }
    Ok(Element {
        node: None,
        ..e.clone()
    })
}
#[allow(non_upper_case_globals)] // SDK constants retain their Win32 names.
fn role(control: UIA_CONTROLTYPE_ID, aria: &str, properties: &str) -> (&'static str, &'static str) {
    match aria.split_ascii_whitespace().next().unwrap_or("") {
        "navigation" => return ("AXGroup", "AXLandmarkNavigation"),
        "main" => return ("AXGroup", "AXLandmarkMain"),
        "complementary" => return ("AXGroup", "AXLandmarkComplementary"),
        "region" => return ("AXGroup", "AXLandmarkRegion"),
        "dialog" | "alertdialog" => return ("AXGroup", "AXApplicationDialog"),
        "article" => return ("AXGroup", "AXDocumentArticle"),
        "heading" => return ("AXHeading", ""),
        "radiogroup" => return ("AXRadioGroup", ""),
        "radio" => return ("AXRadioButton", ""),
        "textbox" => return ("AXTextArea", ""),
        "menuitemradio" => return ("AXMenuItem", "AXMenuItemRadio"),
        "menuitemcheckbox" => return ("AXMenuItem", "AXMenuItemCheckBox"),
        _ => {}
    }
    let r = match control {
        UIA_DocumentControlTypeId => "AXWebArea",
        UIA_WindowControlTypeId => "AXWindow",
        UIA_ButtonControlTypeId
            if properties
                .split(';')
                .any(|v| matches!(v, "haspopup=menu" | "haspopup=true")) =>
        {
            "AXPopUpButton"
        }
        UIA_ButtonControlTypeId => "AXButton",
        UIA_ComboBoxControlTypeId => "AXPopUpButton",
        UIA_EditControlTypeId => "AXTextArea",
        UIA_HyperlinkControlTypeId => "AXLink",
        UIA_TextControlTypeId => "AXStaticText",
        UIA_ListControlTypeId => "AXList",
        UIA_ListItemControlTypeId => "AXRow",
        UIA_RadioButtonControlTypeId => "AXRadioButton",
        UIA_CheckBoxControlTypeId => "AXCheckBox",
        UIA_ToolBarControlTypeId => "AXToolbar",
        UIA_MenuControlTypeId => "AXMenu",
        UIA_MenuBarControlTypeId => "AXMenuBar",
        UIA_MenuItemControlTypeId => "AXMenuItem",
        UIA_ImageControlTypeId => "AXImage",
        UIA_TabItemControlTypeId => "AXRadioButton",
        UIA_ScrollBarControlTypeId => "AXScrollBar",
        _ => "AXGroup",
    };
    (r, "")
}
fn cached_string(n: &IUIAutomationElement, id: UIA_PROPERTY_ID) -> String {
    unsafe { n.GetCachedPropertyValue(id) }
        .ok()
        .and_then(|v| BSTR::try_from(&v).ok())
        .map(|s| s.to_string())
        .unwrap_or_default()
}
/// The most nodes and the longest time one snapshot reads before it gives
/// up as incomplete.
const NODE_CAP: usize = 12000;
const TIME_CAP: Duration = Duration::from_secs(4);

/// How a snapshot read went, in counts only (ADR 0005).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Read {
    /// Nodes read, including those of an incomplete read.
    pub(crate) nodes: usize,
    pub(crate) elapsed_ms: u128,
    /// Why the read stopped early; `None` when it completed.
    pub(crate) stopped: Option<&'static str>,
    /// The HRESULT of a refused UI Automation call.
    pub(crate) hresult: Option<u32>,
}
impl std::fmt::Display for Read {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} nodes in {} ms", self.nodes, self.elapsed_ms)?;
        if let Some(stopped) = self.stopped {
            write!(f, ", stopped by the {stopped}")?;
        }
        if let Some(code) = self.hresult {
            write!(f, " {code:#010x}")?;
        }
        Ok(())
    }
}

impl Read {
    /// Whether the read stopped because a node went away while the app drew
    /// its window anew: another read may get past that.
    pub(super) fn redrawn(&self) -> bool {
        self.hresult == Some(UIA_E_ELEMENTNOTAVAILABLE)
    }
}

fn read(root: &Element, stats: &mut Read) -> WinResult<(AxTree, Vec<Element>)> {
    let c = client()?;
    if provider::hung(root.hwnd) {
        stats.stopped = Some("hang probe");
        return Err(not_responding());
    }
    let started = Instant::now();
    unsafe {
        let cache = c.CreateCacheRequest()?;
        cache.SetTreeScope(TreeScope_Subtree)?;
        cache.SetTreeFilter(&c.RawViewCondition()?)?;
        for prop in [
            UIA_ControlTypePropertyId,
            UIA_AriaRolePropertyId,
            UIA_AriaPropertiesPropertyId,
            UIA_NamePropertyId,
            UIA_ClassNamePropertyId,
            UIA_HelpTextPropertyId,
            UIA_AutomationIdPropertyId,
            UIA_IsEnabledPropertyId,
            UIA_ValueValuePropertyId,
            UIA_LegacyIAccessibleValuePropertyId,
            UIA_SelectionItemIsSelectedPropertyId,
            UIA_ToggleToggleStatePropertyId,
            UIA_LandmarkTypePropertyId,
        ] {
            cache.AddProperty(prop)?;
        }
        let top = c.ElementFromHandleBuildCache(HWND(root.hwnd as _), &cache)?;
        let mut tree = AxTree {
            complete: true,
            ..Default::default()
        };
        let mut elements = Vec::new();
        let mut stack = vec![(top, None::<usize>)];
        while let Some((n, parent)) = stack.pop() {
            stats.nodes = tree.nodes.len();
            if tree.nodes.len() >= NODE_CAP {
                stats.stopped = Some("node cap");
                return Err(unavailable());
            }
            if started.elapsed() > TIME_CAP {
                stats.stopped = Some("time cap");
                return Err(unavailable());
            }
            let properties = n.CachedAriaProperties()?.to_string();
            let (role, mut subrole) = role(
                n.CachedControlType()?,
                &n.CachedAriaRole()?.to_string(),
                &properties,
            );
            if subrole.is_empty() {
                let landmark = n.GetCachedPropertyValue(UIA_LandmarkTypePropertyId)?;
                subrole = match i32::try_from(&landmark).unwrap_or(0) {
                    80002 => "AXLandmarkMain",
                    80003 => "AXLandmarkNavigation",
                    _ => "",
                };
            }
            let title = n.CachedName()?.to_string();
            let mut value = cached_string(&n, UIA_ValueValuePropertyId);
            if value.is_empty() {
                value = cached_string(&n, UIA_LegacyIAccessibleValuePropertyId);
            }
            let url = if matches!(role, "AXLink" | "AXWebArea") {
                value.clone()
            } else {
                String::new()
            };
            if role == "AXStaticText" && value.is_empty() {
                value = title.clone();
            }
            let selected =
                bool::try_from(&n.GetCachedPropertyValue(UIA_SelectionItemIsSelectedPropertyId)?)
                    .unwrap_or(false)
                    || i32::try_from(&n.GetCachedPropertyValue(UIA_ToggleToggleStatePropertyId)?)
                        .ok()
                        == Some(ToggleState_On.0)
                    || properties.split(';').any(|v| {
                        matches!(
                            v,
                            "selected=true"
                                | "pressed=true"
                                | "checked=true"
                                | "current=page"
                                | "current=true"
                        )
                    });
            let i = tree.nodes.len();
            tree.nodes.push(AxNode {
                role: role.into(),
                subrole: subrole.into(),
                title,
                description: n.CachedHelpText()?.to_string(),
                value,
                url,
                identifier: n.CachedAutomationId()?.to_string(),
                classes: if matches!(role, "AXButton" | "AXPopUpButton") {
                    cached_string(&n, UIA_ClassNamePropertyId)
                } else {
                    String::new()
                },
                placeholder: properties
                    .split(';')
                    .find_map(|v| v.strip_prefix("placeholder="))
                    .unwrap_or_default()
                    .into(),
                enabled: n.CachedIsEnabled()?.as_bool(),
                selected,
                parent,
                ..Default::default()
            });
            elements.push(Element {
                node: Some(AgileReference::new(&n)?),
                ..root.clone()
            });
            if let Some(p) = parent {
                tree.nodes[p].children.push(i);
            }
            // GetCachedChildren returns S_OK and a null array for a leaf.
            if let Ok(children) = n.GetCachedChildren() {
                for j in (0..children.Length()?).rev() {
                    stack.push((children.GetElement(j)?, Some(i)));
                }
            }
        }
        Ok((tree, elements))
    }
}
/// A snapshot and how its read went: an incomplete read returns an empty,
/// incomplete tree, as [`snapshot`] does, with the counts that say why.
pub(crate) fn measured(root: &Element) -> (AxTree, Vec<Element>, Read) {
    let started = Instant::now();
    let mut stats = Read::default();
    let result = read(root, &mut stats);
    stats.elapsed_ms = started.elapsed().as_millis();
    match result {
        Ok((tree, elements)) => {
            stats.nodes = tree.nodes.len();
            (tree, elements, stats)
        }
        Err(error) => {
            if stats.stopped.is_none() {
                stats.stopped = Some("UI Automation");
                stats.hresult = Some(error.code().0 as u32);
            }
            (AxTree::default(), Vec::new(), stats)
        }
    }
}
pub(crate) fn snapshot(root: &Element, _: bool) -> (AxTree, Vec<Element>) {
    let (tree, elements, _) = measured(root);
    (tree, elements)
}

#[cfg(test)]
mod roles {
    use super::*;

    /// The shared rules leave a side chat's composer out by its region.
    #[test]
    fn a_landmark_keeps_its_kind() {
        for (aria, subrole) in [
            ("main", "AXLandmarkMain"),
            ("region", "AXLandmarkRegion"),
            ("complementary", "AXLandmarkComplementary"),
            ("dialog", "AXApplicationDialog"),
        ] {
            assert_eq!(role(UIA_GroupControlTypeId, aria, ""), ("AXGroup", subrole));
        }
        assert_eq!(role(UIA_GroupControlTypeId, "group", ""), ("AXGroup", ""));
    }
}

#[cfg(test)]
mod acceptance {
    use super::*;

    /// The caller starts an isolated Edge app window containing a unique fixture button.
    /// Read back its changed accessible name after invoking through the production adapter.
    #[test]
    #[ignore = "requires an unlocked interactive desktop and a dedicated Edge fixture"]
    fn operates_an_isolated_windows_application() {
        let pid = std::env::var("MUSTER_UIA_FIXTURE_PID")
            .unwrap()
            .parse()
            .unwrap();
        let name = std::env::var("MUSTER_UIA_FIXTURE_BUTTON").unwrap();
        assert!(name.starts_with("Muster fixture ") && name.len() > 30);
        let changed = format!("{name} complete");
        let find = |expected: &str| {
            let deadline = Instant::now() + Duration::from_secs(15);
            loop {
                if let Ok(root) = chat_window(pid) {
                    let (tree, controls) = snapshot(&root, false);
                    if tree.complete {
                        let mut matches = tree.nodes.iter().enumerate().filter(|(_, node)| {
                            node.role == "AXButton" && node.title == expected && node.enabled
                        });
                        if let Some((index, _)) = matches.next() {
                            assert!(matches.next().is_none(), "ambiguous fixture button");
                            return controls[index].clone();
                        }
                    }
                }
                assert!(
                    Instant::now() < deadline,
                    "fixture button unavailable: {expected}"
                );
                std::thread::sleep(Duration::from_millis(160));
            }
        };
        let button = find(&name);
        button.set_bool("AXFocused", true).unwrap();
        button.press().unwrap();
        find(&changed);
    }
}
