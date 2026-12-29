//! Select from window metadata before reading any session content.
use super::{ax::Element, native_app::cli_session_from_url};
use muster_agent::{
    Error,
    ax_engine::frame::FrameState,
    native_navigation::restore::{Inspection, Navigation},
    native_scan::{inspection_window, merge_windows, preferred_window},
    profile::Controls,
};

/// A window that can hold a session: not a dialog and not a floating one.
fn holds_sessions(window: &Element) -> bool {
    window.role() == "AXWindow"
        && !matches!(
            window.string("AXSubrole").as_deref(),
            Some("AXDialog" | "AXSystemDialog" | "AXFloatingWindow")
        )
}

// Full-screen Electron windows can vanish from AXWindows, AXMainWindow
// and AXFocusedWindow simultaneously. Use only live, same-process window
// handles. No Space switch, activation, title match, or synthetic window.
fn additional_windows(app: &Element) -> Vec<Element> {
    let Some(pid) = app.pid() else {
        return Vec::new();
    };
    let focused = app
        .element("AXFocusedUIElement")
        .and_then(|e| e.element("AXWindow"));
    app.children()
        .into_iter()
        .chain(focused)
        .filter(|w| w != app && w.pid() == Some(pid) && w.role() == "AXWindow")
        .collect()
}

/// Whether `root` is the only window of `app` that can hold a session,
/// minimised ones counted: read-only, and false when the windows cannot
/// be read. The focused and the main window count even where `AXWindows`
/// leaves them out.
pub(super) fn sole(app: &Element, root: &Element) -> bool {
    let Ok(listed) = app.attribute_result("AXWindows") else {
        return false;
    };
    let mut windows: Vec<Element> = Vec::new();
    for window in Element::elements_of(&listed)
        .into_iter()
        .chain(app.element("AXFocusedWindow"))
        .chain(app.element("AXMainWindow"))
        .chain(
            muster_agent::ax_recovery::sending()
                .then(|| additional_windows(app))
                .into_iter()
                .flatten(),
        )
    {
        if holds_sessions(&window) && !windows.contains(&window) {
            windows.push(window);
        }
    }
    windows.len() == 1 && windows[0] == *root
}

pub(super) fn selected(app: &Element, inspection: Option<&Inspection>) -> Result<Element, Error> {
    let target = inspection
        .map(|target| {
            app.pid()
                .map(|pid| (target, pid))
                .ok_or_else(|| Error::Unavailable("Claude process unavailable".into()))
        })
        .transpose()?;
    read_window(app, target).map_err(|state| state.failure().into_error(state.message()))
}

fn read_window(
    app: &Element,
    inspection: Option<(&Inspection, u32)>,
) -> Result<Element, FrameState> {
    // A failed read is kept apart from an empty list (archived ADR 0343 D5).
    let (listed, read_error) = match app.attribute_result("AXWindows") {
        Ok(value) => (Element::elements_of(&value), None),
        Err(code) => (Vec::new(), Some(code)),
    };
    let focused = app.element("AXFocusedWindow");
    let main = app.element("AXMainWindow");
    // AXWindows leaves out a window on another Space that the app still
    // names as focused or main (ADR 0006); `sole` counts them too.
    let mut windows = merge_windows(listed, focused.as_ref(), main.as_ref(), |w| {
        w.role() == "AXWindow"
    });
    // Electron can temporarily return the application itself for all three
    // window attributes. That is an empty frame, not an open dialog.
    windows.retain(|window| window != app);
    if windows.is_empty() && inspection.is_none() && muster_agent::ax_recovery::sending() {
        let mut extra = additional_windows(app);
        extra.dedup();
        if extra.len() == 1
            && holds_sessions(&extra[0])
            && extra[0].bool("AXMinimized") == Some(false)
        {
            windows = extra;
        }
    }
    let eligible = holds_sessions;
    let selected = if let Some((target, pid)) = inspection {
        let resolves = |url: &str| cli_session_from_url(url).as_deref() == Some(&*target.session);
        // A renderer handle previously attached to this exact session may
        // still identify its window while AXWindows omits it. Re-prove the
        // live URL and window relationship before using the handle.
        let retained = target
            .hint
            .as_ref()
            .and_then(|h| h.downcast_ref::<(Element, Element)>())
            .filter(|(w, area)| {
                w.pid() == Some(pid)
                    && area.string("AXURL").is_some_and(|url| resolves(&url))
                    && w.contains(area)
            })
            .map(|(w, _)| w);
        for w in focused
            .iter()
            .chain(main.iter())
            .chain(retained)
            .cloned()
            .chain(app.children())
        {
            if !windows.contains(&w) && w.role() == "AXWindow" {
                windows.push(w);
            }
        }
        let places: Vec<_> = windows
            .iter()
            .filter(|w| w.pid() == Some(pid) && eligible(w))
            .map(|w| {
                let exact = retained == Some(w)
                    || ["AXDocument", "AXURL"]
                        .iter()
                        .any(|a| w.string(a).is_some_and(|url| resolves(&url)));
                (w.clone(), exact, w.bool("AXMinimized") == Some(true))
            })
            .collect();
        inspection_window(&places, focused.as_ref(), main.as_ref()).cloned()
    } else {
        preferred_window(&windows, focused.as_ref(), main.as_ref(), |w| {
            eligible(w) && w.bool("AXMinimized") != Some(true)
        })
        .cloned()
    };
    selected.ok_or_else(|| {
        use muster_agent::ax_engine::failure::Context;
        use muster_agent::ax_engine::frame::{FrameState, Windows};
        let usable: Vec<_> = windows.iter().filter(|w| eligible(w)).collect();
        // The window server's counts tell windows on another Space from
        // none at all; read only when Accessibility listed nothing.
        let (on_screen, off_screen) = windows
            .is_empty()
            .then(|| app.pid().and_then(super::input::window_server_windows))
            .flatten()
            .unwrap_or_default();
        let facts = Windows {
            read_error,
            listed: windows.len(),
            eligible: usable.len(),
            minimized: usable
                .iter()
                .filter(|w| w.bool("AXMinimized") == Some(true))
                .count(),
            on_screen,
            off_screen,
        };
        let locked = super::lock::session_state().is_some_and(|s| s.screen_locked || !s.login_done);
        let state = FrameState::of(locked, &facts, inspection.is_some());
        let failure = state.failure();
        // The caller reports the refusal; this records which case it was.
        log::debug!(
            "{} frame={} windows={} eligible={} minimized={} on_screen={} off_screen={}",
            failure.line(&Context::default()),
            state.name(),
            facts.listed,
            facts.eligible,
            facts.minimized,
            facts.on_screen,
            facts.off_screen
        );
        state
    })
}

pub(crate) fn root(app: &Element) -> Result<Element, Error> {
    Navigation::bind_window(selected(app, Navigation::inspection().as_ref())?)
}

/// Where an operation of the app reads: the one window bound to it where
/// the profile says so, else the application.
pub(super) fn for_profile(app: &Element, controls: &Controls) -> Result<Element, Error> {
    if controls.bound_window {
        root(app)
    } else {
        Ok(app.clone())
    }
}

/// Only a real window returned by the normal selector can be bound.
pub(super) async fn for_navigation(
    app: &Element,
    controls: &Controls,
    provider: &str,
    session: &str,
    check: impl Fn() -> Result<(), Error>,
) -> Result<Element, Error> {
    if !controls.bound_window || Navigation::inspection().is_some() {
        return for_profile(app, controls);
    }
    let mut initial = true;
    let window = muster_agent::ax_recovery::navigation_frame(provider, session, check, || {
        if !initial {
            app.enable_manual_accessibility();
        }
        initial = false;
        read_window(app, None)
    })
    .await?;
    Navigation::bind_window(window)
}
