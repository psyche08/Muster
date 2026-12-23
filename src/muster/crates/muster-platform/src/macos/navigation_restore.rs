//! OS observations for a single borrowed desktop projection. Titles are never
//! session identities. Keep the exact native window for its visibility flags.
use super::{ax::Element, codesign, events, input, lock, native_app, procs};
use muster_agent::{
    Error,
    controller::ProcessIdentity,
    local_input::Owner,
    native_navigation::{
        ActionPermit,
        restore::{self, Page},
    },
    profile::{App, CodePage, Controls},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

fn unavailable(msg: &str) -> Error {
    Error::Unavailable(msg.into())
}
fn process(pid: u32) -> Option<ProcessIdentity> {
    Some(ProcessIdentity {
        pid,
        start: codesign::process_start(pid)?,
    })
}
fn front() -> Option<ProcessIdentity> {
    match events::foreground_owner() {
        Owner::Process(pid) => process(pid),
        _ => None,
    }
}
pub(super) fn note_foreground() {
    restore::observed_foreground(front());
}
fn window(app: &Element) -> Option<Element> {
    app.element("AXFocusedWindow")
        .or_else(|| app.element("AXMainWindow"))
}

/// The page `raw` names, by the profile's page forms. A session page is
/// resolved as its form says; the ids come from the app's own data.
pub(super) fn from_url(controls: &Controls, raw: &str) -> Option<Page> {
    url::Url::parse(raw).ok()?;
    let code = controls.pages.code.and_then(|form| match form {
        CodePage::DesktopId => native_app::cli_session_from_url(raw),
        CodePage::Thread => muster_agent::native_sidebar::codex_thread_id(raw),
    });
    code.map(Page::Code)
        .or_else(|| controls.pages.chat_id(raw).map(Page::Chat))
}
/// The page `window` shows, when it shows exactly one: one frame capture,
/// decided in Shared Rust (archived ADR 0343 D2, D3).
fn selection(controls: &Controls, window: &Element) -> Option<Page> {
    let mut host = super::ax_capture::LiveHost::new(window.clone());
    muster_agent::ax_engine::surface::page(
        &mut host,
        |node: &muster_agent::desktop_chat::AxNode| from_url(controls, &node.url),
        super::ax::WALK_BUDGET,
    )
}
// The provider may not allocate a session UUID before a failed creation.
// The signed process's new-window/page handles can prove an unchanged form.
#[derive(Clone)]
pub struct CreationForm {
    window: Element,
    page: Element,
    provider: &'static str,
}
tokio::task_local! { pub(super) static FORM: std::sync::Arc<std::sync::Mutex<Option<CreationForm>>>; }
/// Not an `async fn`, which would hold `operation` twice (ADR 0001).
pub fn track_form<F: Future>(
    slot: std::sync::Arc<std::sync::Mutex<Option<CreationForm>>>,
    operation: F,
) -> tokio::task::futures::TaskLocalFuture<std::sync::Arc<std::sync::Mutex<Option<CreationForm>>>, F>
{
    FORM.scope(slot, operation)
}
pub fn current_form() -> std::sync::Arc<std::sync::Mutex<Option<CreationForm>>> {
    FORM.try_with(Clone::clone).unwrap_or_default()
}
pub(super) fn track_new_page(provider: &'static str, window: &Element, page: &Element) {
    let _ = FORM.try_with(|slot| {
        *slot.lock().unwrap() = Some(CreationForm {
            window: window.clone(),
            page: page.clone(),
            provider,
        })
    });
}
pub struct Snapshot {
    profile: &'static App,
    single_window: bool,
    inspection: Option<restore::Inspection>,
    target: ProcessIdentity,
    front: ProcessIdentity,
    app: Element,
    window: Option<Element>,
    original: Option<Page>,
    hidden: Option<bool>,
    minimized: Option<bool>,
    hid: u64,
    disclosure: restore::DisclosureSlot,
    sidebar: Arc<AtomicBool>,
    pub creation: std::sync::Arc<std::sync::Mutex<Option<CreationForm>>>,
}
impl Snapshot {
    pub fn capture(profile: &'static App, existing_session: bool) -> Option<Self> {
        let hid = input::user_input_generation();
        let frontmost = front()?;
        let pids = native_app::app_pids(profile);
        let [pid] = pids.as_slice() else { return None };
        let target = process(*pid)?;
        if !codesign::process_satisfies(*pid, &profile.app.requirement()) {
            return None;
        }
        let app = Element::application(*pid);
        let single_window = existing_session && profile.controls().bound_window;
        let window = if single_window {
            Some(super::session_window::root(&app).ok()?)
        } else {
            window(&app)
        };
        let original = window
            .as_ref()
            .and_then(|w| selection(profile.controls(), w));
        let hidden = app.bool("AXHidden");
        let minimized = window.as_ref().and_then(|w| w.bool("AXMinimized"));
        (input::user_input_generation() == hid && front() == Some(frontmost)).then_some(Self {
            profile,
            single_window,
            inspection: restore::Navigation::inspection(),
            target,
            front: frontmost,
            app,
            window,
            original,
            hidden,
            minimized,
            hid,
            creation: Default::default(),
            disclosure: Default::default(),
            sidebar: Default::default(),
        })
    }
    pub fn enable_disclosure(self: &std::sync::Arc<Self>, scope: &restore::Navigation) {
        if !self.single_window
            || self
                .profile
                .controls()
                .in_window()
                .and_then(|rule| rule.disclosure)
                .is_none()
        {
            return;
        }
        if let Some(page) = self.original.clone() {
            let snapshot = self.clone();
            scope.enable_disclosure(self.disclosure.clone(), self.sidebar.clone(), move || {
                snapshot.owns(&page, snapshot.front)
            });
        }
    }

    fn current_window(&self) -> Option<Element> {
        if self.single_window {
            let current =
                super::session_window::selected(&self.app, self.inspection.as_ref()).ok()?;
            (Some(&current) == self.window.as_ref()).then_some(current)
        } else {
            window(&self.app)
        }
    }

    pub fn owns(&self, destination: &Page, expected_front: ProcessIdentity) -> Result<(), Error> {
        muster_agent::control_guard::check()?;
        if !lock::session_state().is_some_and(|v| v.on_console && v.login_done && !v.screen_locked)
            || process(self.target.pid) != Some(self.target)
        {
            return Err(unavailable("console or provider process changed"));
        }
        let shown = self.current_window().and_then(|w| {
            let selected = selection(self.profile.controls(), &w);
            if matches!(destination, Page::Creation(_))
                && selected.is_none()
                && let Some(f) = self.creation.lock().unwrap().as_ref()
                && w == f.window
                && f.window.contains(&f.page)
                && super::native_create::verified_empty_form(f.provider, &f.page)
            {
                return Some(destination.clone());
            }
            selected
        });
        restore::ownership(
            (self.hid, input::user_input_generation()),
            (expected_front, front()),
            (destination, shown.as_ref()),
        )
    }
    pub fn expected_front(
        &self,
        may_activate: bool,
        observed: Option<ProcessIdentity>,
    ) -> ProcessIdentity {
        if may_activate && observed == Some(self.target) {
            self.target
        } else {
            self.front
        }
    }

    /// The controls of the current window that open `page` by its URL
    /// and can be pressed: one shell capture, decided in Shared Rust
    /// (archived ADR 0343 D2, D3). Empty unless the whole window was read.
    fn exact_links(&self, page: &Page) -> Vec<Element> {
        let Some(w) = self.current_window() else {
            return Vec::new();
        };
        let controls = self.profile.controls();
        let mut host = super::ax_capture::LiveHost::new(w);
        let links = muster_agent::ax_engine::sidebar::links(
            &mut host,
            |node: &muster_agent::desktop_chat::AxNode| {
                from_url(controls, &node.url).as_ref() == Some(page)
            },
            super::ax::WALK_BUDGET,
        );
        let elements: Vec<Element> = links
            .iter()
            .filter_map(|&node| host.element(node).cloned())
            .collect();
        // A link the host no longer holds leaves their number unknown.
        if elements.len() == links.len() {
            elements
        } else {
            Vec::new()
        }
    }
    pub async fn restore(
        &self,
        destination: &Page,
        expected: ProcessIdentity,
    ) -> Result<(), Error> {
        let permit = ActionPermit::for_restoration(self.hid);
        let guard = |page: &Page, owner: ProcessIdentity| {
            self.owns(page, owner)?;
            permit.check(input::user_input_generation())
        };
        let original = self.original.as_ref();
        let nested = self.disclosure.lock().unwrap().clone();
        let borrowed_sidebar = self.sidebar.load(Ordering::Acquire);
        // A failed expansion may have left the original page in place.
        // Only the two pages bound to this operation can own its cleanup.
        let destination = match guard(destination, expected) {
            Ok(()) => destination,
            Err(_)
                if (nested.as_ref().is_some_and(|entry| !entry.reached_child)
                    || borrowed_sidebar)
                    && let Some(page) = original =>
            {
                guard(page, expected)?;
                page
            }
            Err(error) => return Err(error),
        };
        let collapse = if let Some(target) = nested {
            self.restore_disclosure(&target.target, destination, expected, &permit)
        } else {
            Ok(())
        };
        let owner = expected;
        if let Some(page) = original
            && page != destination
        {
            let route = match page {
                Page::Code(id) => {
                    muster_agent::native_sidebar::catalog_session_route(self.profile.provider(), id)
                }
                // Chat page controls can expose their own destination URL.
                // Resolve those in the running app instead of inventing a deep link.
                Page::Chat(_) | Page::Creation(_) => None,
            };
            // A provider without an exact dispatch route can still have the
            // original session in its original, separate window.
            let links = if self.single_window || route.is_none() || expected != self.target {
                self.exact_links(page)
            } else {
                Vec::new()
            };
            if !self.single_window
                && expected == self.target
                && let Some(w) = self.window.as_ref()
                && self.current_window().as_ref() != Some(w)
                && selection(self.profile.controls(), w).as_ref() == Some(page)
                && self.app.contains(w)
            {
                guard(destination, expected)?;
                w.perform("AXRaise")
                    .map_err(|_| unavailable("original window could not be raised"))?;
            } else if self.single_window || route.is_none() || expected != self.target {
                let link = match links.as_slice() {
                    [link] => Some(link.clone()),
                    [] if self.profile.provider() == "claude"
                        && let Page::Code(id) = page
                        && let Some(w) = self.window.as_ref()
                        && self.current_window().as_ref() == Some(w) =>
                    {
                        native_app::claude_return_row(w, id)
                    }
                    _ => None,
                }
                .ok_or_else(|| {
                    unavailable("no unique in-app return path to the original session")
                })?;
                guard(destination, expected)?;
                link.press()
                    .map_err(|_| unavailable("original session link refused"))?;
            } else {
                let route =
                    route.ok_or_else(|| unavailable("no exact restore route for original page"))?;
                let bundle = procs::process_bundle(self.target.pid)
                    .ok_or_else(|| unavailable("provider bundle unavailable"))?;
                if !codesign::process_satisfies(self.target.pid, &self.profile.app.requirement()) {
                    return Err(unavailable("provider signature changed"));
                }
                guard(destination, expected)?;
                let status = tokio::time::timeout(
                    permit.remaining(),
                    tokio::process::Command::new("/usr/bin/open")
                        .args(["-g", "-a"])
                        .arg(bundle)
                        .arg(route)
                        .kill_on_drop(true)
                        .status(),
                )
                .await
                .map_err(|_| unavailable("restore dispatch timed out"))?
                .map_err(|_| unavailable("restore dispatch failed"))?;
                if !status.success() {
                    return Err(unavailable("provider refused original session"));
                }
            }
            loop {
                permit.check(input::user_input_generation())?;
                if front() != Some(expected) {
                    return Err(unavailable("foreground changed during restore"));
                }
                if self
                    .current_window()
                    .and_then(|w| selection(self.profile.controls(), &w))
                    .as_ref()
                    == Some(page)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(60)).await;
            }
            guard(page, owner)?;
        }
        let page = original.unwrap_or(destination);
        // The return row is inside the borrowed sidebar. Fold it only
        // after the original session is proven again.
        if borrowed_sidebar {
            use muster_agent::ax_engine::sidebar::visibility::Visibility;
            guard(page, owner)?;
            let window = self
                .current_window()
                .ok_or_else(|| unavailable("sidebar window changed"))?;
            let observe = || native_app::sidebar_control(self.profile, &window, permit.remaining());
            let (state, toggle) =
                observe().ok_or_else(|| unavailable("sidebar state is unproven"))?;
            if state == Visibility::Expanded {
                guard(page, owner)?;
                native_app::check_toggle(&window, &toggle)?;
                permit.check(input::user_input_generation())?;
                toggle
                    .control
                    .press()
                    .map_err(|_| unavailable("sidebar collapse failed; not retried"))?;
                loop {
                    tokio::time::sleep(Duration::from_millis(60)).await;
                    guard(page, owner)?;
                    if matches!(observe(), Some((Visibility::Collapsed, _))) {
                        break;
                    }
                }
            }
            self.sidebar.store(false, Ordering::Release);
            log::info!("AX navigation phase=sidebar_restored");
        }
        if original.is_some() {
            if let Some(w) = self.window.as_ref()
                && self.minimized == Some(true)
                && w.bool("AXMinimized") == Some(false)
                && (self.single_window || self.app.contains(w))
            {
                guard(page, owner)?;
                w.set_bool("AXMinimized", true)
                    .map_err(|_| unavailable("could not restore minimized window"))?;
            }
            if self.hidden == Some(true) && self.app.bool("AXHidden") == Some(false) {
                guard(page, owner)?;
                self.app
                    .set_bool("AXHidden", true)
                    .map_err(|_| unavailable("could not restore hidden app"))?;
            }
        }
        if owner != self.front && front() != Some(self.front) {
            let outgoing = input::quiet_foreground(owner.pid).await?;
            guard(page, owner)?;
            outgoing.check()?;
            if process(self.front.pid) != Some(self.front)
                || !events::activate(self.front.pid as i32)
            {
                return Err(unavailable(
                    "could not restore original foreground application",
                ));
            }
        }
        collapse
    }

    fn restore_disclosure(
        &self,
        target: &muster_agent::ax_engine::sidebar::nested::NestedSession,
        page: &Page,
        expected: ProcessIdentity,
        permit: &ActionPermit,
    ) -> Result<(), Error> {
        use muster_agent::ax_engine::sidebar::nested::State;
        let w = self
            .current_window()
            .ok_or_else(|| unavailable("nested session window changed"))?;
        let state = || {
            native_app::nested_controls(
                self.profile,
                &w,
                target,
                permit.remaining(),
                &mut Default::default(),
            )
        };
        match state() {
            Some(State::Expanded(toggle, _)) => {
                self.owns(page, expected)?;
                native_app::check_toggle(&w, &toggle)?;
                permit.check(input::user_input_generation())?;
                toggle
                    .control
                    .press()
                    .map_err(|_| unavailable("parent collapse failed; not retried"))?;
                if !matches!(state(), Some(State::Collapsed(_))) {
                    return Err(unavailable(
                        "parent collapse was dispatched but not confirmed",
                    ));
                }
            }
            Some(State::Collapsed(_)) => {}
            None => {
                return Err(unavailable(
                    "expanded parent could not be uniquely identified",
                ));
            }
        }
        self.disclosure.lock().unwrap().take();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use muster_agent::{
        ax_engine::sidebar::nested::State,
        control_guard,
        desktop_lock::{DesktopLocks, LockKind, MAX_TTL},
        model::Provider,
        native_navigation::{admit_inspection, restore::Navigation},
    };
    use std::sync::Arc;

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "attended: expands one parent, selects its child, then restores the original desktop"]
    async fn nested_session_navigation_and_restore_on_device() {
        assert!(
            std::env::var("MUSTER_WINDOW_TEST_NAVIGATION").as_deref() == Ok("select-and-restore"),
            "stage=explicit_opt_in"
        );
        let name = std::env::var("MUSTER_WINDOW_TEST_PROVIDER").expect("stage=provider_env");
        let child = std::env::var("MUSTER_WINDOW_TEST_SESSION").expect("stage=child_env");
        let source = Provider::parse(&name).expect("stage=profile");
        let profile = source.profile();
        assert!(
            source == Provider::of(&native_app::CLAUDE_APP),
            "stage=fixture_provider"
        );
        let target = source
            .nested_session(&child)
            .expect("stage=registry_relationship");
        assert!(super::super::ax::trusted(), "stage=ax_permission");
        let locks =
            DesktopLocks::new(muster_paths::desktop_lock_dir().expect("stage=lock_directory"));
        let started = std::time::Instant::now();
        let _provider = locks
            .try_acquire(
                profile.lock,
                LockKind::Agent,
                "attended nested session navigation",
                MAX_TTL,
            )
            .unwrap_or_else(|_| panic!("stage=provider_lock"));
        let scope = Navigation::default();
        scope.scope(async {
            let snapshot = Arc::new(Snapshot::capture(profile, true).expect("stage=capture"));
            let window = snapshot.window.as_ref().expect("stage=bound_window");
            let Some(original @ Page::Code(original_id)) = snapshot.original.as_ref() else {
                panic!("stage=original_code_session")
            };
            let destination = Page::Code(child.clone());
            assert!(original != &destination, "stage=already_on_target");
            assert!(super::super::session_window::sole(&snapshot.app, window), "stage=sole_window");
            let collapsed = || {
                let state = native_app::nested_controls(
                    profile, window, &target, super::super::ax::WALK_BUDGET, &mut Default::default(),
                );
                matches!(state, Some(State::Collapsed(_)))
            };
            assert!(collapsed(), "stage=initial_disclosure");
            let links = snapshot.exact_links(original);
            let can_return = match links.as_slice() {
                [_] => true,
                [] => native_app::claude_return_row(window, original_id).is_some(),
                _ => false,
            };
            assert!(can_return, "stage=original_return_row");
            admit_inspection(Some(input::user_input_idle())).expect("stage=idle_console");
            snapshot.owns(original, snapshot.front).expect("stage=original_ownership");
            snapshot.enable_disclosure(&scope);

            let owner = snapshot.clone();
            let guard = Arc::new(move || {
                started.elapsed() < MAX_TTL
                    && input::user_input_generation() == owner.hid
                    && front() == Some(owner.front)
                    && owner.window.as_ref().is_some_and(|w| super::super::session_window::sole(&owner.app, w))
            });
            control_guard::scope(guard, async {
                let resolver = native_app::claude_resolver();
                let selected = native_app::select_session(
                    profile, snapshot.target.pid, &child, &target.child_title, true,
                    &resolver, false, true,
                ).await;
                scope.drain().await;
                // Collect observations before asserting so a selection failure
                // after a press still takes the production cleanup path.
                let reached = snapshot.disclosure.lock().unwrap().as_ref()
                    .is_some_and(|entry| entry.reached_child && entry.target == target);
                let verified = selected.is_ok() && snapshot.owns(&destination, snapshot.front).is_ok();
                let returned = if scope.dispatched() {
                    snapshot.restore(&destination, snapshot.front).await
                } else {
                    Ok(())
                };
                let original_shown = snapshot.owns(original, snapshot.front).is_ok();
                let folded = collapsed();
                eprintln!("selected={} verified={verified} reached_child={reached} restore_completed={} original_shown={original_shown} collapsed={folded}", selected.is_ok(), returned.is_ok());
                if let Err(error) = returned { panic!("stage=restore: {error}"); }
                assert!(original_shown && folded, "stage=restored_state");
                assert!(selected.is_ok(), "stage=select");
                assert!(verified && reached, "stage=target_identity");
            }).await;
        }).await;
    }
}
