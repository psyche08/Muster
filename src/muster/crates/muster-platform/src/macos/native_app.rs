//! The NativeApp controller (§3.6.2): an agent session shown in a desktop
//! app (Claude Code in the Claude app, Codex in the ChatGPT app), driven
//! through Accessibility. Each app is an [`AppProfile`]: how its process
//! is found and verified, how a web area maps to a session, and what its
//! composer and send button look like. The rules carried
//! over from `macos_claude_native_input.rs`: the target process must pass
//! its signature requirement and keep its start time; the composer is
//! replaced with the explicitly requested text; the user's own input counter must not move
//! between reading and writing; nothing is retried after a write that may
//! have taken effect. Locked-screen operation depends on the P0 check.

use muster_agent::ax_engine::failure::{self, Class};
use muster_agent::ax_engine::settle;
use muster_agent::ax_engine::surface::Look;
use muster_agent::ax_recovery::{self, Stage, Tool};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use muster_agent::Error;
use muster_agent::controller::{Controller, ControllerEvent, ControllerEvents};
use muster_agent::controller::{ProcessIdentity, ProcessState};
use muster_agent::model::{ControllerKind, PendingInteraction, SessionState};
use muster_agent::native_send::{ComposerButton, WorkingQueuePress};
use muster_agent::native_step::Step;

use super::ax::{self, Element};
use super::codesign;
use super::input::{element_input_generation, modifiers_held, target_input_generation};

#[path = "native_diagnostics.rs"]
mod diagnostics;
#[path = "native_options.rs"]
pub(super) mod native_options;
#[path = "native_organization.rs"]
mod native_organization;
#[path = "native_permission.rs"]
mod native_permission;
#[path = "native_queue.rs"]
mod native_queue;
use diagnostics::{Trace, control_label, label};
use muster_agent::native_approval::Target as ApprovalTarget;

const ECHO_POLL: Duration = Duration::from_millis(50);
const STATE_POLL: Duration = Duration::from_secs(1);

/// What a web area tells about the session it shows; the resolver turns
/// it into the session id the transcripts (and the phone) know.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WebAreaKey {
    pub url: Option<String>,
    pub title: Option<String>,
}

impl WebAreaKey {
    pub fn of(node: &Element) -> WebAreaKey {
        WebAreaKey {
            url: node.string("AXURL"),
            title: node.string("AXTitle"),
        }
    }
}

/// Maps a web area to a session id: the daemon knows the transcripts, the
/// platform only the app.
pub type Resolver = Arc<dyn Fn(&WebAreaKey) -> Option<String> + Send + Sync>;

/// One desktop app the controller can drive: its compiled profile
/// (`muster_agent::profile`, from `profiles/<app>.toml`), which says who
/// the app is, how its process and windows are found, and how its controls
/// are recognized and driven.
pub type AppProfile = muster_agent::profile::App;
pub use muster_agent::profile::{APPS, CLAUDE_APP, CODEX_APP, Gui};

/// Puts the requested text into the composer (replacing any draft); the
/// caller then waits for the exact echo before any press.
pub(super) fn draft(
    profile: &AppProfile,
    composer: &Element,
    text: &str,
) -> Result<(), ax::AXError> {
    match profile.controls().draft {
        muster_agent::profile::Draft::Value => draft_value(composer, text),
    }
}

/// Electron editors that re-read their DOM (ProseMirror) take the text as
/// the composer's value.
fn draft_value(composer: &Element, text: &str) -> Result<(), ax::AXError> {
    composer.set_string("AXValue", text)
}

pub(super) fn exact_echo(composer: &Element, value: Option<&str>, text: &str) -> bool {
    muster_agent::native_send::exact_echo(value, text, || {
        let length = usize::try_from(composer.number("AXNumberOfCharacters")?).ok()?;
        if length == 0 || length > 64 * 1024 + 2 {
            return None;
        }
        let read = composer.string_for_range(0, length)?;
        (composer.number("AXNumberOfCharacters")? == length as i64).then_some((length, read))
    })
}

/// One attempt to empty an editor. Shared Rust chose the mechanism and
/// confirms the result; this performs the OS calls and rechecks authority and
/// local input between them. Nothing here can submit.
pub(super) fn clear_editor(
    profile: Option<&AppProfile>,
    editor: &Element,
    with: muster_agent::native_send::ClearWith,
) -> Result<(), ax::AXError> {
    use muster_agent::native_send::ClearWith;
    let generation = element_input_generation(editor);
    let check = || {
        if element_input_generation(editor) != generation
            || muster_agent::control_guard::check().is_err()
        {
            Err(-25200) // AX failure: authority/input changed between OS calls.
        } else {
            Ok(())
        }
    };
    check()?;
    match with {
        // A DOM write. Chromium applies it to a plain field; a rich editor
        // may re-read it or ignore it, which the confirmation decides.
        ClearWith::Value => editor.set_string("AXValue", ""),
        // An editing command (`beforeinput`) the editor applies to its own
        // document, like the selection draft write for Lexical.
        ClearWith::Selection => {
            editor.set_bool("AXFocused", true)?;
            check()?;
            let length = editor
                .string("AXValue")
                .map(|value| {
                    if profile.is_some_and(|p| p.is_empty(&value)) {
                        0
                    } else {
                        value.encode_utf16().count()
                    }
                })
                .ok_or(-25212)?; // An unreadable draft is not an empty draft.
            check()?;
            editor.set_range("AXSelectedTextRange", 0, length)?;
            check()?;
            editor.set_string("AXSelectedText", "")
        }
    }
}

/// A live element answers a profile's queries.
impl muster_agent::profile::AxQuery for Element {
    fn role(&self) -> String {
        Element::role(self)
    }
    fn title(&self) -> Option<String> {
        self.string("AXTitle").filter(|value| !value.is_empty())
    }
    fn description(&self) -> Option<String> {
        self.string("AXDescription")
            .filter(|value| !value.is_empty())
    }
    fn placeholder(&self) -> Option<String> {
        self.string("AXPlaceholderValue")
            .filter(|value| !value.is_empty())
    }
}

/// A control's names, read once so several selectors can test it.
fn names(node: &Element, role: String) -> muster_agent::desktop_chat::AxNode {
    muster_agent::desktop_chat::AxNode {
        role,
        title: text(node, "AXTitle"),
        description: text(node, "AXDescription"),
        ..Default::default()
    }
}

/// Whether this text area is the app's composer and holds a draft.
fn holds_draft(profile: &AppProfile, node: &Element, role: String) -> bool {
    let field = muster_agent::desktop_chat::AxNode {
        role,
        title: text(node, "AXTitle"),
        description: text(node, "AXDescription"),
        placeholder: text(node, "AXPlaceholderValue"),
        ..Default::default()
    };
    profile.controls().composer.matches(&field)
        && node
            .string("AXValue")
            .is_some_and(|value| profile.controls().is_draft(&value))
}

fn text(node: &Element, attr: &str) -> String {
    node.string(attr).unwrap_or_default()
}

/// A button's name: Chromium reports an `aria-label` as the description
/// and leaves the title empty.
fn button_label(node: &Element) -> String {
    node.string("AXTitle")
        .filter(|t| !t.is_empty())
        .or_else(|| node.string("AXDescription"))
        .unwrap_or_default()
}

#[derive(Debug, PartialEq, Eq)]
enum DraftAction {
    Write,
    Reuse,
}

/// What a write may do to a differing draft already in the native prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Draft {
    /// An explicit send replaces it with Muster's text.
    Replace,
    /// An automatic write (idle compaction) leaves it and sends nothing.
    Keep,
}

fn draft_action(
    profile: &AppProfile,
    value: Option<&str>,
    text: &str,
    draft: Draft,
) -> Result<DraftAction, Error> {
    match value {
        Some(value) if profile.is_empty(value) => Ok(DraftAction::Write),
        // Matching drafts need no rewrite. Unknown presses still cannot replay.
        Some(value) if value.trim_end() == text.trim_end() => Ok(DraftAction::Reuse),
        Some(_) if draft == Draft::Replace => Ok(DraftAction::Write),
        Some(_) => Err(Error::Conflict(
            "the native prompt holds a draft; it was preserved, not sent".into(),
        )),
        None => Err(Error::Unavailable(
            "the prompt cannot be read; not sent".into(),
        )),
    }
}

/// Collect only OS ancestry facts. Shared Rust decides approval eligibility.
fn approval_in_scope(profile: &AppProfile, web_area: &Element, button: &Element) -> bool {
    let started = std::time::Instant::now();
    let mut node = button.clone();
    let mut seen = Vec::new();
    let mut ancestry = Vec::new();
    for _ in 0..64 {
        if node == *web_area {
            return profile.controls().approval_scope.admits(&ancestry, true);
        }
        if seen.contains(&node) || started.elapsed() > Duration::from_millis(250) {
            break;
        }
        ancestry.push(node.string("AXSubrole").unwrap_or_default());
        seen.push(node.clone());
        let Some(parent) = node.element("AXParent") else {
            break;
        };
        node = parent;
    }
    profile.controls().approval_scope.admits(&ancestry, false)
}

/// Every app the engine drives, in scan order. An app whose profile
/// records no controls (DeepSeek Harness) is viewed only: its windows are
/// never scanned.
pub fn profiles() -> Vec<&'static AppProfile> {
    APPS.into_iter().filter(|app| app.driven()).collect()
}

/// The app's GUI processes: every process running its main executable.
pub fn app_pids(profile: &AppProfile) -> Vec<u32> {
    match profile.gui {
        Some(Gui::Executable) => super::procs::pids_by_executable_suffix(profile.executable),
        // An app that is not driven shows no window Muster looks at.
        None => Vec::new(),
    }
}

/// Candidates for one background scan. An earlier profile can spend time
/// in AX, so recheck the executable before using a later candidate.
pub async fn discovery_processes(
    profiles: &[&AppProfile],
) -> (Vec<Vec<u32>>, Vec<(ProcessIdentity, std::path::PathBuf)>) {
    let suffixes = profiles
        .iter()
        .map(|p| p.gui.map(|Gui::Executable| p.executable))
        .collect::<Vec<_>>();
    let relay = super::procs::own_relay();
    let (groups, rows) = super::procs::matching_processes(&suffixes, relay.as_deref());
    (
        groups,
        super::procs::codex_runtime_files(&rows, relay.as_deref()).await,
    )
}

pub fn still_candidate(profile: &AppProfile, pid: u32) -> bool {
    profile.gui.is_some()
        && super::procs::executable(pid)
            .is_some_and(|p| p.to_string_lossy().ends_with(profile.executable))
}

/// The web areas an app shows, raw (for diagnosis).
pub fn web_areas(pid: u32) -> Vec<WebAreaKey> {
    let mut out = Vec::new();
    if !ax::trusted() {
        return out;
    }
    let app = Element::application(pid);
    app.enable_manual_accessibility();
    app.walk(|node| {
        if node.role() == "AXWebArea" {
            out.push(WebAreaKey::of(node));
        }
        true
    });
    out
}

/// Read only passive labels belonging to this control. Never borrow text
/// from a nested button/menu or a sibling row. An incomplete read cannot
/// establish that the control has exactly one standalone title.
impl muster_agent::native_sidebar::LabelNode for Element {
    fn role(&self) -> String {
        Element::role(self)
    }
    fn text(&self) -> Option<String> {
        self.string("AXValue").or_else(|| self.string("AXTitle"))
    }
    fn children(&self) -> Vec<Self> {
        Element::children(self)
    }
}

/// The sessions an app shows, through the resolver.
pub fn discover(profile: &AppProfile, pid: u32, resolver: &Resolver) -> Vec<String> {
    let app = Element::application(pid);
    app.enable_manual_accessibility();
    let Ok(root) = super::session_window::for_profile(&app, profile.controls()) else {
        return Vec::new();
    };
    // One frame capture (archived ADR 0343 D2, D8): a batched read per node, and
    // nothing below a web area that shows a conversation.
    let mut host = super::ax_capture::LiveHost::new(root);
    let shown = super::ax_port::with_priority(super::ax_port::Priority::Discovery, || {
        muster_agent::ax_engine::surface::shown(
            &mut host,
            // As the session scan keys an area: a conversation whose
            // session is not known is kept, and its content not read.
            |node: &muster_agent::desktop_chat::AxNode| area_key(profile, resolver, node),
            ax::WALK_BUDGET,
        )
    });
    match shown {
        Ok(shown) => {
            if let Some(stop) = shown.stop {
                log::debug!(
                    "native_app discover provider={} incomplete stop={} nodes={} web_areas={} sessions={}",
                    profile.provider(),
                    stop.describe(),
                    shown.nodes,
                    shown.areas,
                    shown.sessions.len()
                );
            }
            shown.sessions
        }
        Err(_) => Vec::new(),
    }
}

/// What one look at the session list found: rows naming the session, the
/// rows seen, the navigation areas searched and the list's "more" control.
struct SidebarScan {
    candidates: Vec<Element>,
    rows: usize,
    navigation: usize,
    more: Option<Element>,
    provider_unavailable: bool,
    complete: bool,
    /// Rows whose URL names the session they open.
    identified: usize,
    /// Times the shell was read, and questions asked of the app outside a
    /// walk. The trace carries both; only the device test reads them here.
    #[cfg(test)]
    passes: usize,
    #[cfg(test)]
    asked: usize,
}

/// Read-only: finds the controls that name `session` in the app's session
/// list (see the profile's `SessionList`). The look itself, which areas
/// are read and what their rows mean, is `ax_engine::sidebar::list` on one
/// live host (archived ADR 0343 D8); this keeps the trace lines and the elements.
#[allow(clippy::too_many_arguments)]
fn scan_sidebar(
    profile: &AppProfile,
    app: &Element,
    session: &str,
    title: &str,
    title_is_unique: bool,
    workspace: Option<&str>,
    resolver: &Resolver,
    trace: &Trace,
    one_window: bool,
) -> SidebarScan {
    use muster_agent::ax_engine::sidebar;
    let controls = profile.controls();
    let mut host = super::ax_capture::LiveHost::new(app.clone());
    let query = sidebar::Query {
        session,
        title,
        title_is_unique,
        workspace,
        exact_navigation: profile.requires_exact_navigation(),
    };
    let listing = sidebar::list(
        &mut host,
        controls,
        one_window,
        &query,
        |node: &muster_agent::desktop_chat::AxNode| {
            let part = |text: &String| (!text.is_empty()).then(|| text.clone());
            resolver(&WebAreaKey {
                url: part(&node.url),
                title: part(&node.title),
            })
        },
        |raw: &str| {
            if profile.provider() == "codex" {
                muster_agent::native_sidebar::codex_thread_id(raw)
            } else {
                resolver(&WebAreaKey {
                    url: Some(raw.to_owned()),
                    title: None,
                })
            }
        },
        ax::WALK_BUDGET,
    );
    let listing = match listing {
        Ok(listing) => listing,
        Err(failure) => {
            // The shell itself was not captured: no area, no row, and
            // nothing proven.
            log::warn!(
                "native_app sidebar: the shell was not read ({})",
                failure.kind.name()
            );
            trace.record(format_args!("sidebar_look_failed={}", failure.kind.name()));
            muster_agent::ax_engine::ring::record(
                "session_list",
                profile.provider(),
                failure.kind.name(),
                &[],
                |_| Duration::ZERO,
            );
            return SidebarScan {
                candidates: Vec::new(),
                rows: 0,
                navigation: 0,
                more: None,
                provider_unavailable: false,
                complete: false,
                identified: 0,
                #[cfg(test)]
                passes: 0,
                #[cfg(test)]
                asked: 0,
            };
        }
    };
    if let Some(failure) = listing.failure {
        // An area was not captured at all. The look is not complete; a
        // list that stopped early says so on its own `area_walk` line.
        let what = match failure.kind {
            muster_agent::ax_engine::failure::Kind::Stale => "changed while it was read",
            _ => "could not be read",
        };
        log::warn!("native_app sidebar: a session list {what}");
        trace.record(format_args!("sidebar_area_failed={}", failure.kind.name()));
    }
    if !listing.evidence.is_empty() {
        // The look ended without a row and not complete: what it read is
        // kept, content-free, to tell this failure from others (D9).
        muster_agent::ax_engine::ring::record(
            "session_list",
            profile.provider(),
            listing
                .failure
                .map_or("incomplete", |failure| failure.kind.name()),
            &listing.evidence,
            |epoch| host.elapsed(epoch),
        );
    }
    let describe = |walk: &sidebar::Walk| {
        format!(
            "({}, {}, {})",
            walk.nodes,
            walk.stop
                .map_or_else(|| "complete".to_string(), |stop| stop.describe()),
            host.elapsed(walk.epoch).as_millis()
        )
    };
    let last = listing.passes.len().saturating_sub(1);
    for (at, pass) in listing.passes.iter().enumerate() {
        trace.record(format_args!(
            "navigation_areas={} conversation_views={} transcripts={} main_skipped={} app_walk={} (nodes, stop, ms)",
            pass.navigation,
            pass.conversation_views,
            pass.transcripts,
            pass.mains,
            describe(&pass.shell)
        ));
        for area in &pass.areas {
            trace.record(format_args!(
                "area_walk={} (nodes, stop, ms)",
                describe(area)
            ));
        }
        // A pass that is read again found no area, so no row.
        if at != last {
            trace.record(format_args!("rows=0 candidates=0"));
        }
    }
    let mut complete = listing.complete;
    let rows = listing.rows;
    let mut candidates: Vec<Element> = Vec::new();
    // A node without its element can be neither pressed nor counted: the
    // look then proves nothing, as an incomplete one.
    let mut missing = 0usize;
    for &row in &listing.candidates {
        match host.element(row) {
            Some(row) => candidates.push(row.clone()),
            None => missing += 1,
        }
    }
    let more = match listing.more {
        Some(node) => {
            let element = host.element(node).cloned();
            missing += usize::from(element.is_none());
            element
        }
        None => None,
    };
    if missing > 0 {
        log::warn!("native_app sidebar: the host no longer holds {missing} listed controls");
        trace.record(format_args!("sidebar element_missing={missing}"));
        complete = false;
    }
    trace.record(format_args!("rows={rows} candidates={}", candidates.len()));
    let (passes, asked) = (listing.passes.len(), listing.asked);
    trace.record(format_args!("look passes={passes} asked={asked}"));
    SidebarScan {
        candidates,
        rows,
        navigation: listing.navigation,
        provider_unavailable: listing.provider_unavailable,
        more,
        complete,
        identified: listing.identified,
        #[cfg(test)]
        passes,
        #[cfg(test)]
        asked,
    }
}

/// Select only a uniquely identified navigation control, then resolve the
/// resulting web area again. Never write to whichever composer is focused.
/// A verified selection, usable only for controller attachment. Its AX handles
/// are never submission authority; the controller revalidates before writing.
pub struct PreparedSession {
    profile: &'static AppProfile,
    pid: u32,
    start: u64,
    session: String,
    generation: u64,
    app: Element,
    surface: Surface,
}

use muster_agent::native_runtime::NativeConsole;

struct NavigationHost<'a> {
    dispatched: std::sync::atomic::AtomicBool,
    profile: &'static AppProfile,
    pid: u32,
    start: u64,
    app: Element,
    session: &'a str,
    title: &'a str,
    title_is_unique: bool,
    resolver: &'a Resolver,
    trace: &'a Trace,
    console: NativeConsole,
    root: Element,
    foreground: Option<super::input::QuietWindow>,
    inspect_uncovered: bool,
    inspect: bool,
    routed: std::sync::atomic::AtomicBool,
    route_owner: muster_agent::native_navigation::RouteOwner,
    route_input: std::sync::OnceLock<(muster_agent::control_guard::FocusInput, bool)>,
}

impl NavigationHost<'_> {
    fn check_window(&self) -> Result<(), Error> {
        if super::session_window::for_profile(&self.app, self.profile.controls())? != self.root {
            return Err(Error::Conflict("Session navigation window changed".into()));
        }
        Ok(())
    }
    fn check_owner(&self) -> Result<(), Error> {
        let now = NativeConsole::observe(
            self.console == NativeConsole::Covered,
            Some(self.pid),
            super::events::foreground_owner(),
        );
        self.route_owner.check(self.console, now, || {
            self.route_input.get().is_some_and(|(start, quiet)| {
                *quiet && start.actions == super::input::focus_input().actions
            }) && self.routed.load(std::sync::atomic::Ordering::Acquire)
                && super::session_window::sole(&self.app, &self.root)
                && super::input::focused_window(None).as_ref() == Some(&self.root)
                && super::events::foreground_owner()
                    == muster_agent::local_input::Owner::Process(self.pid)
        })
    }
}

#[async_trait]
impl muster_agent::native_navigation::Host for NavigationHost<'_> {
    type Surface = Surface;
    type Control = Element;

    fn check(&self) -> Result<(), Error> {
        muster_agent::control_guard::check()?;
        if codesign::process_start(self.pid) != Some(self.start) {
            return Err(Error::Unavailable(
                "Provider process identity changed or is unavailable during session selection"
                    .into(),
            ));
        }
        let state = super::lock::session_state().ok_or_else(|| {
            Error::Unavailable("Console state unavailable during session selection".into())
        })?;
        if state.screen_locked {
            return Err(Error::Unavailable(
                "Console locked during session selection".into(),
            ));
        }
        if !state.login_done || !state.on_console {
            return Err(Error::Unavailable(
                "Console session inactive during session selection".into(),
            ));
        }
        if let Some(watch) = &self.foreground {
            watch.check()?;
        }
        self.check_window()?;
        if matches!(self.console, NativeConsole::Background(_)) {
            self.check_owner()?;
        }
        Ok(())
    }
    fn sidebar_only(&self) -> bool {
        self.root != self.app || matches!(self.console, NativeConsole::Background(_))
    }
    fn dispatches_routes(&self) -> bool {
        !self.inspect && self.root != self.app
    }
    fn sole_window(&self) -> bool {
        super::session_window::sole(&self.app, &self.root)
    }
    fn inspection_idle(&self) -> Option<Duration> {
        self.inspect_uncovered.then(super::input::user_input_idle)
    }
    fn check_navigation(&self) -> Result<(), Error> {
        muster_agent::native_navigation::admit_inspection(self.inspection_idle())?;
        self.check_owner()
    }
    fn generation(&self) -> u64 {
        target_input_generation(self.pid)
    }
    fn surface(&self) -> Result<Option<Surface>, Error> {
        match find_surface_traced(
            self.profile,
            &self.root,
            self.session,
            self.resolver,
            Some(self.trace),
            // Navigation polls this within its own budget.
            Look::Poll,
        ) {
            Ok(surface) => Ok(Some(surface)),
            Err(Error::NotFound(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }
    fn sidebar(&self) -> Result<muster_agent::native_navigation::Sidebar<Element>, Error> {
        let one_window = self.sidebar_only();
        // Claude is the one app with an `in_window` rule, and such a look
        // names its rows as Claude's registry does, whose title can differ
        // from the catalog's. The registry is Claude's own; another app
        // with the rule needs its own source for the title.
        let registry_title = (one_window && self.profile.controls().in_window().is_some())
            .then(|| {
                let root = muster_agent::claude::desktop_registry()?;
                muster_agent::claude::desktop_navigation_title(&root, self.session)
            })
            .flatten();
        let (title, unique, workspace) = registry_title.as_ref().map_or(
            (self.title, self.title_is_unique, None),
            |(title, unique, workspace)| (title.as_str(), *unique, workspace.as_deref()),
        );
        let scan = scan_sidebar(
            self.profile,
            &self.root,
            self.session,
            title,
            unique,
            workspace,
            self.resolver,
            self.trace,
            one_window,
        );
        if scan.provider_unavailable && scan.navigation == 0 && scan.complete {
            return Err(Error::Unavailable(
                "Claude reports that it is temporarily unavailable; nothing was submitted".into(),
            ));
        }
        Ok(muster_agent::native_navigation::Sidebar {
            candidates: scan.candidates,
            more: scan.more,
            rows: scan.rows,
            navigation: scan.navigation,
            complete: scan.complete,
            title_usable: muster_agent::native_sidebar::title_usable(title, unique),
            identified: scan.identified,
        })
    }
    fn reveal_sidebar(
        &self,
        permit: &muster_agent::native_navigation::ActionPermit,
    ) -> Result<bool, Error> {
        use muster_agent::ax_engine::sidebar::visibility::Visibility;
        if self.root == self.app || self.profile.controls().in_window().is_none() {
            return Ok(false);
        }
        let Some((Visibility::Collapsed, toggle)) =
            sidebar_control(self.profile, &self.root, permit.remaining())
        else {
            return Ok(false);
        };
        muster_agent::native_navigation::restore::Navigation::reveal_sidebar(
            || {
                self.dispatched
                    .store(true, std::sync::atomic::Ordering::Release);
                toggle
                    .control
                    .press()
                    .map_err(|_| Error::Unavailable("sidebar press failed; not retried".into()))
            },
            || {
                self.check()?;
                self.check_navigation()?;
                check_toggle(&self.root, &toggle)?;
                permit.check(self.generation())
            },
        )
    }
    fn nested_target(&self) -> Option<muster_agent::ax_engine::sidebar::nested::NestedSession> {
        if self.app == self.root {
            return None;
        }
        muster_agent::model::Provider::of(self.profile).nested_session(self.session)
    }
    fn nested_state(
        &self,
        target: &muster_agent::ax_engine::sidebar::nested::NestedSession,
        budget: Duration,
    ) -> Option<muster_agent::ax_engine::sidebar::nested::State<Element>> {
        nested_controls(
            self.profile,
            &self.root,
            target,
            budget,
            &mut Default::default(),
        )
    }
    fn expand(
        &self,
        target: &muster_agent::ax_engine::sidebar::nested::NestedSession,
        toggle: &muster_agent::ax_engine::sidebar::nested::Toggle<Element>,
        permit: &muster_agent::native_navigation::ActionPermit,
    ) -> Result<(), Error> {
        muster_agent::native_navigation::restore::Navigation::expand(
            target,
            || {
                self.dispatched
                    .store(true, std::sync::atomic::Ordering::Release);
                toggle.control.press().map_err(|_| {
                    Error::Unavailable("parent disclosure press failed; not retried".into())
                })
            },
            || {
                self.check()?;
                self.check_navigation()?;
                check_toggle(&self.root, toggle)?;
                permit.check(self.generation())
            },
        )
    }
    fn requires_exact_route(&self) -> bool {
        self.profile.requires_exact_navigation()
    }
    fn exact_route(&self) -> Option<String> {
        muster_agent::native_sidebar::catalog_session_route(self.profile.app.provider, self.session)
    }
    fn press(
        &self,
        control: &Element,
        permit: &muster_agent::native_navigation::ActionPermit,
    ) -> Result<(), Error> {
        self.check()?;
        self.check_navigation()?;
        if !self.root.contains(control) {
            return Err(Error::Conflict(
                "Sidebar control left the selected window".into(),
            ));
        }
        permit.check(self.generation())?;
        muster_agent::native_navigation::restore::dispatch(false);
        self.dispatched
            .store(true, std::sync::atomic::Ordering::Release);
        let pressed = control.press_timed();
        match pressed.failure("navigation_press") {
            None => Ok(()),
            // No submission happened either way; the message says whether
            // the view may have switched.
            Some(failure) => {
                log::info!("{}", failure.line(&Default::default()));
                let code = failure.code.unwrap_or_default();
                Err(Error::Unavailable(
                    if failure.class == Class::UnknownOutcome {
                        format!(
                            "AX navigation reported status {code} after {} ms and may have switched the view; not retried",
                            pressed.elapsed.as_millis()
                        ).into()
                    } else {
                        format!("AX navigation failed ({code}); not retried").into()
                    },
                ))
            }
        }
    }
    async fn navigate(
        &self,
        route: &str,
        permit: &muster_agent::native_navigation::ActionPermit,
    ) -> Result<(), Error> {
        if !self.dispatches_routes() || self.exact_route().as_deref() != Some(route) {
            return Err(Error::Conflict("Session route changed".into()));
        }
        self.check()?;
        self.check_navigation()?;
        if !self.sole_window() {
            return Err(Error::Conflict(
                "Session window changed before navigation".into(),
            ));
        }
        permit.check(self.generation())?;
        if ax_recovery::sending() && !self.inspect && self.console != NativeConsole::Covered {
            let sample = super::input::focus_input();
            let quiet =
                super::input::user_input_idle() >= muster_agent::local_input::FOREGROUND_QUIET;
            self.check_owner()?;
            permit.check(self.generation())?;
            let _ = self.route_input.set((sample, quiet));
        }
        muster_agent::native_navigation::restore::dispatch(true);
        self.dispatched
            .store(true, std::sync::atomic::Ordering::Release);
        self.routed
            .store(true, std::sync::atomic::Ordering::Release);
        let result = super::handoff::send_session_url(self.pid, route);
        super::navigation_restore::note_foreground();
        result.map_err(|status| {
            Error::Unavailable(
                format!("Session navigation event failed ({status}); not retried").into(),
            )
        })
    }
    fn refresh_renderer(&self, budget: Duration) -> Result<(), Error> {
        use muster_agent::ax_engine::host::{AxHost, Reading};
        let started = std::time::Instant::now();
        // The window's outermost web areas from one frame capture: a
        // batched read per node, nothing below a web area (archived ADR 0343 D2).
        // A capture that stopped early still names the areas it met.
        let mut host = super::ax_capture::LiveHost::new(self.root.clone());
        let Ok(capture) = host.capture(
            None,
            Reading::Frame,
            budget.min(ax::WALK_BUDGET),
            &mut muster_agent::ax_engine::plan::outer_web_areas(),
        ) else {
            return Ok(());
        };
        let areas: Vec<Element> = (0..capture.tree.nodes.len())
            .filter(|&index| capture.tree.nodes[index].role == "AXWebArea")
            .take(8)
            .filter_map(|index| host.element(capture.node_ref(index)?).cloned())
            .collect();
        for area in areas {
            self.check()?;
            if started.elapsed() >= budget {
                break;
            }
            self.trace.record(format_args!(
                "selection_renderer_query accepted={}",
                self.app.query_renderer(&area)
            ));
        }
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn select_session(
    profile: &'static AppProfile,
    pid: u32,
    session: &str,
    title: &str,
    title_is_unique: bool,
    resolver: &Resolver,
    covered: bool,
    inspect: bool,
) -> Result<PreparedSession, Error> {
    let (session, title, resolver) = (session.to_owned(), title.to_owned(), resolver.clone());
    muster_agent::control_guard::spawn_blocking_async(async move {
        let mut trace = Trace::new("select", profile.app.provider, &session);
        let start = codesign::process_start(pid)
            .ok_or_else(|| Error::NotFound(format!("pid {pid}").into()))?;
        admission(profile, pid)?;
        let app = Element::application(pid);
        app.enable_manual_accessibility();
        let focus = super::events::foreground_owner();
        let console = NativeConsole::observe(covered, Some(pid), focus);
        let generation = target_input_generation(pid);
        let root = super::session_window::for_navigation(
            &app,
            profile.controls(),
            profile.provider(),
            &session,
            || {
                muster_agent::control_guard::check()?;
                if codesign::process_start(pid) != Some(start)
                    || !super::lock::session_state()
                        .is_some_and(|s| s.on_console && s.login_done && !s.screen_locked)
                {
                    return Err(Error::Unavailable(
                        "Provider or console changed during window recovery".into(),
                    ));
                }
                console.check_navigation(NativeConsole::observe(
                    covered,
                    Some(pid),
                    super::events::foreground_owner(),
                ))?;
                muster_agent::native_navigation::check_generation(
                    generation,
                    target_input_generation(pid),
                )
            },
        )
        .await?;
        let host = NavigationHost {
            dispatched: false.into(),
            profile,
            pid,
            start,
            app: app.clone(),
            session: &session,
            title: &title,
            title_is_unique,
            resolver: &resolver,
            trace: &trace,
            console,
            root,
            // A covered window is guarded by its lease, not by focus (ADR 0004).
            foreground: if !covered && focus == muster_agent::local_input::Owner::Process(pid) {
                Some(super::input::quiet_foreground(pid).await?)
            } else {
                None
            },
            inspect_uncovered: inspect && !covered,
            inspect,
            routed: false.into(),
            route_owner: Default::default(),
            route_input: Default::default(),
        };
        use muster_agent::native_navigation::Host as _;
        let selected = muster_agent::native_navigation::select_with_recovery(
            &host,
            profile.provider(),
            &session,
            || host.dispatched.load(std::sync::atomic::Ordering::Acquire),
            Default::default(),
        )
        .await;
        // An app taking the front on its own URL event must prove its
        // focused window and the quiet interval before any edit. Never
        // route again, even when the renderer is slow.
        let (surface, generation) = match selected {
            Err(error)
                if muster_agent::native_navigation::input_conflict(&error)
                    && host.route_input.get().is_some() =>
            {
                let (before, _) = *host.route_input.get().unwrap();
                host.check()?;
                host.check_navigation()?;
                if super::input::focus_input().actions != before.actions
                    || ax_recovery::request(profile.provider(), &session, Stage::Destination, 0)
                        .await
                        != Some(Tool::Verify)
                {
                    return Err(error);
                }
                muster_agent::control_guard::settle_focus_motion(
                    before,
                    super::input::focus_input,
                    || host.generation(),
                    |_| async {
                        host.check()?;
                        host.check_navigation()?;
                        host.surface()?.ok_or(error)
                    },
                )
                .await?
            }
            other => other?,
        };
        // Includes the advisor's read-only recovery after a possible dispatch.
        if host.routed.load(std::sync::atomic::Ordering::Acquire) {
            host.check()?;
            host.check_navigation()?;
            if host.route_owner.transferred() {
                let watch = super::input::quiet_foreground_now(pid)?;
                watch.check()?;
                if watch.window() != &host.root {
                    return Err(Error::Conflict("Session navigation window changed".into()));
                }
                host.check()?;
                host.check_navigation()?;
                super::navigation_restore::note_foreground();
                log::info!("AX navigation verified quiet provider handoff");
            }
            if !host.sole_window() {
                return Err(Error::Conflict(
                    muster_agent::native_navigation::ROUTE_WINDOW.into(),
                ));
            }
            muster_agent::native_navigation::check_generation(generation, host.generation())?;
        }
        trace.finish();
        Ok(PreparedSession {
            profile,
            pid,
            start,
            session,
            generation,
            app,
            surface,
        })
    })
    .await
    .map_err(|e| Error::Unavailable(format!("AX selection worker failed: {e}").into()))?
}

pub(super) fn sidebar_control(
    profile: &'static AppProfile,
    window: &Element,
    remaining: Duration,
) -> Option<(
    muster_agent::ax_engine::sidebar::visibility::Visibility,
    muster_agent::ax_engine::sidebar::nested::Toggle<Element>,
)> {
    use muster_agent::ax_engine::sidebar::{nested::Toggle, visibility};
    let mut host = super::ax_capture::LiveHost::new(window.clone());
    let (state, toggle) = visibility::observe(
        &mut host,
        profile.controls(),
        remaining.min(ax::WALK_BUDGET),
    )?;
    Some((
        state,
        Toggle {
            control: host.element(toggle.control)?.clone(),
            name: toggle.name,
        },
    ))
}

pub(super) fn check_toggle(
    window: &Element,
    toggle: &muster_agent::ax_engine::sidebar::nested::Toggle<Element>,
) -> Result<(), Error> {
    if !window.contains(&toggle.control)
        || toggle.control.string("AXTitle").as_deref() != Some(toggle.name.as_str())
    {
        return Err(Error::Conflict("sidebar control changed".into()));
    }
    Ok(())
}

pub(super) fn nested_controls(
    profile: &'static AppProfile,
    window: &Element,
    target: &muster_agent::ax_engine::sidebar::nested::NestedSession,
    budget: Duration,
    evidence: &mut muster_agent::ax_engine::sidebar::nested::Evidence,
) -> Option<muster_agent::ax_engine::sidebar::nested::State<Element>> {
    use muster_agent::ax_engine::sidebar::nested::{self, State, Toggle};
    let start = std::time::Instant::now();
    *evidence = Default::default();
    evidence.stage = "registry_recheck";
    let current = muster_agent::model::Provider::of(profile).nested_session(&target.child);
    evidence.registry_ms = start.elapsed().as_millis();
    if current.as_ref() != Some(target) {
        return None;
    }
    let mut host = super::ax_capture::LiveHost::new(window.clone());
    let state = nested::observe(
        &mut host,
        profile.controls(),
        target,
        |url| {
            matches!(
                super::navigation_restore::from_url(profile.controls(), url),
                Some(muster_agent::native_navigation::restore::Page::Code(_))
            )
        },
        budget.saturating_sub(start.elapsed()).min(ax::WALK_BUDGET),
        evidence,
    )?;
    let observed = evidence.stage;
    evidence.stage = "live_handle";
    let toggle = |t: Toggle<_>| {
        Some(Toggle {
            control: host.element(t.control)?.clone(),
            name: t.name,
        })
    };
    let state = match state {
        State::Collapsed(t) => State::Collapsed(toggle(t)?),
        State::Expanded(t, child) => State::Expanded(
            toggle(t)?,
            match child {
                Some(row) => Some(host.element(row)?.clone()),
                None => None,
            },
        ),
    };
    evidence.stage = observed;
    Some(state)
}

/// Restoration must stay in the original window and must not page the sidebar
/// or guess a title. The caller guards ownership again after this read and
/// verifies the destination UUID after pressing this one control.
pub(super) fn claude_return_row(window: &Element, session: &str) -> Option<Element> {
    let registry = muster_agent::claude::desktop_registry()?;
    muster_agent::claude::desktop_navigation_id(&registry, session)?;
    let (title, unique, workspace) =
        muster_agent::claude::desktop_navigation_title(&registry, session)?;
    let mut trace = Trace::new("return_sidebar", "claude", session);
    let scan = scan_sidebar(
        &CLAUDE_APP,
        window,
        session,
        &title,
        unique,
        workspace.as_deref(),
        &claude_resolver(),
        &trace,
        true,
    );
    trace.finish();
    match scan.candidates.as_slice() {
        [row] if scan.complete && window.contains(row) => Some(row.clone()),
        _ => None,
    }
}

/// The Claude desktop app's resolver: `/epitaxy/<desktop id>` in the URL,
/// mapped to the CLI session.
pub fn claude_resolver() -> Resolver {
    Arc::new(|key: &WebAreaKey| key.url.as_deref().and_then(cli_session_from_url))
}

/// The desktop app's own id of the conversation a web area shows:
/// `local_<uuid>` in current builds, a bare uuid in older ones.
pub fn session_from_url(url: &str) -> Option<String> {
    muster_agent::claude_identity::session_from_url(url)
}

pub fn cli_session_from_url(url: &str) -> Option<String> {
    cli_session_for(&session_from_url(url)?)
}

pub fn cli_session_for(desktop_id: &str) -> Option<String> {
    muster_agent::claude_identity::cli_for_desktop(
        &muster_agent::claude::desktop_registry()?,
        desktop_id,
    )
}

#[derive(Clone)]
struct Surface {
    root: Element,
    web_area: Element,
    composer: Option<Element>,
    sends: Vec<Element>,
    composer_button: ComposerButton,
    /// Submit candidates the scan found destroyed.
    stale_sends: usize,
    // Content-free metadata from this scan; diagnostics must not walk again.
    control_diagnostics: Vec<String>,
}

impl Surface {
    fn record_controls(&self, trace: &Trace) {
        for detail in &self.control_diagnostics {
            trace.record(format_args!("{detail}"));
        }
        if self.stale_sends > 0 {
            trace.record(format_args!("stale_sends={}", self.stale_sends));
        }
    }
}

/// Finds the surface of a session, looking as the caller's port priority
/// says. A new periodic or background caller must run under
/// `with_priority(Observation | Discovery)`: the default priority is an
/// operation's, which waits for the app and looks again (archived ADR 0343 D5).
fn find_surface(
    profile: &AppProfile,
    app: &Element,
    session: &str,
    resolver: &Resolver,
) -> Result<Surface, Error> {
    // An operation and an attach wait for the app; the periodic look of an
    // attached session does not (archived ADR 0343 D5).
    let look = Look::of(super::ax_port::priority());
    find_surface_traced(profile, app, session, resolver, None, look)
}

/// OS facts about the windows that hold several views of one conversation:
/// the app's main window and its front-to-back window order. Read only.
pub(super) fn view_places(
    app: &Element,
    views: &[Element],
) -> Vec<muster_agent::native_scan::ViewPlace> {
    let main = app.element("AXMainWindow");
    let windows = app
        .attribute("AXWindows")
        .map(|value| Element::elements_of(&value))
        .unwrap_or_default();
    views
        .iter()
        .map(|view| {
            let window = view.element("AXWindow");
            muster_agent::native_scan::ViewPlace {
                main_window: window.is_some() && window == main,
                window_rank: window
                    .as_ref()
                    .and_then(|window| windows.iter().position(|w| w == window)),
                minimized: window
                    .as_ref()
                    .and_then(|window| window.bool("AXMinimized"))
                    .unwrap_or(false),
            }
        })
        .collect()
}

/// Why one surface scan did not produce a surface.
enum SurfaceScan {
    /// The control scan stopped early; Shared Rust decides whether to repeat.
    Incomplete(muster_agent::native_scan::ScanStop),
    /// No view shows the session and the app has not built its tree, so
    /// that proves nothing yet (archived ADR 0343 D5). With the empty web areas met.
    NotReady(muster_agent::ax_engine::surface::TreeState, Vec<Element>),
    /// A conversation on screen whose session could not be proven, with
    /// the reason's name and what the frame read (archived ADR 0343 D13).
    Unproven {
        reason: &'static str,
        nodes: usize,
        web_areas: usize,
        elapsed: Duration,
    },
    Failed(Error),
}

impl From<Error> for SurfaceScan {
    fn from(error: Error) -> Self {
        Self::Failed(error)
    }
}

fn find_surface_traced(
    profile: &AppProfile,
    app: &Element,
    session: &str,
    resolver: &Resolver,
    trace: Option<&Trace>,
    look: Look,
) -> Result<Surface, Error> {
    use muster_agent::native_scan::{SCAN_RETRY_PAUSE, repeat_scan};
    let mut attempts = 0;
    // Looks that found a tree the app had not built, and looks that could
    // not prove which session is on screen.
    let (mut unready, mut unproven) = (0, 0);
    loop {
        attempts += 1;
        match scan_surface(profile, app, session, resolver, trace) {
            Ok(surface) => return Ok(surface),
            Err(SurfaceScan::NotReady(state, empty)) => {
                unready += 1;
                let pause = state.look_again(unready, look);
                if let Some(trace) = trace {
                    trace.record(format_args!(
                        "tree={} look={unready} again={}",
                        state.name(),
                        pause.is_some()
                    ));
                }
                // Ask the app for its tree again and have the renderer
                // serialize what it holds (a read-only hit test, ADR 0004).
                // Nothing is activated, raised or opened. Every caller does
                // this; only one that waits also looks again here.
                if let Some(process) = app.pid().map(Element::application) {
                    process.enable_manual_accessibility();
                    for area in &empty {
                        process.query_renderer(area);
                    }
                }
                let Some(pause) = pause else {
                    use muster_agent::ax_engine::failure::{AxFailure, Context, Kind};
                    // A periodic look says so every period: not at info.
                    let level = if look == Look::Settle {
                        log::Level::Info
                    } else {
                        log::Level::Debug
                    };
                    log::log!(
                        level,
                        "{} tree={}",
                        AxFailure::new(Kind::TreeNotReady, "session_scan").line(&Context {
                            provider: Some(profile.provider()),
                            session: Some(session),
                            attempts: Some(unready),
                            ..Default::default()
                        }),
                        state.name()
                    );
                    // To the caller this is what it was before the state
                    // had a name: no view of the session.
                    return Err(Error::NotFound(
                        format!("session {session} is not open in the app").into(),
                    ));
                };
                std::thread::sleep(pause);
                // Not one of the walks a failed node read may repeat.
                attempts -= 1;
            }
            Err(SurfaceScan::Unproven {
                reason,
                nodes,
                web_areas,
                elapsed,
            }) => {
                unproven += 1;
                let out_of_time = reason == muster_agent::claude_identity::Unproven::Budget.name();
                if look.identity_again(unproven, out_of_time) {
                    // The lookup cached what it read; this look finishes it.
                    attempts -= 1;
                    continue;
                }
                // A conversation is on screen and its session is not known:
                // nothing says the target is elsewhere, so nothing navigates.
                use muster_agent::ax_engine::failure::{AxFailure, Context, Kind};
                let failure = AxFailure::new(Kind::IdentityUnproven, "session_scan");
                log::warn!(
                    "{} reason={reason}",
                    failure.line(&Context {
                        provider: Some(profile.provider()),
                        session: Some(session),
                        nodes: Some(nodes),
                        elapsed_ms: Some(elapsed.as_millis()),
                        web_areas: Some(web_areas),
                        attempts: Some(unproven),
                        ..Default::default()
                    })
                );
                return Err(failure.into_error(format!(
                    "The session the app shows could not be identified ({reason}); not sent"
                )));
            }
            Err(SurfaceScan::Incomplete(stop)) if repeat_scan(stop, attempts) => {
                log::info!(
                    "native_app scan of {}: controls stopped early ({}); walking again after attempt {attempts}",
                    &session[..8.min(session.len())],
                    stop.describe()
                );
                std::thread::sleep(SCAN_RETRY_PAUSE);
            }
            Err(SurfaceScan::Incomplete(stop)) => {
                use muster_agent::ax_engine::failure::{AxFailure, Context};
                let failure = AxFailure::stopped(stop, "control_scan");
                log::warn!(
                    "{}",
                    failure.line(&Context {
                        provider: Some(profile.provider()),
                        session: Some(session),
                        attempts: Some(attempts),
                        ..Default::default()
                    })
                );
                return Err(failure.into_error(format!(
                    "The native control scan was incomplete ({}); not sent",
                    stop.describe()
                )));
            }
            Err(SurfaceScan::Failed(error)) => return Err(error),
        }
    }
}

/// What a web area shows, by its own URL and title (archived ADR 0343 D2).
///
/// The resolver answers with a session or with nothing, and "nothing" is
/// also its answer when the app's registry could not be read in time. A
/// URL that names a conversation is therefore asked about once more, in
/// three values: such an area is never "no conversation".
fn area_key(
    profile: &AppProfile,
    resolver: &Resolver,
    node: &muster_agent::desktop_chat::AxNode,
) -> muster_agent::ax_engine::surface::Key {
    use muster_agent::ax_engine::surface::Key;
    use muster_agent::claude_identity::{Lookup, Unproven, lookup_cli};
    let part = |text: &String| (!text.is_empty()).then(|| text.clone());
    if let Some(session) = resolver(&WebAreaKey {
        url: part(&node.url),
        title: part(&node.title),
    }) {
        return Key::Session(session);
    }
    if profile.provider() != "claude" {
        return Key::None;
    }
    let Some(desktop) = session_from_url(&node.url) else {
        return Key::None;
    };
    let lookup = match muster_agent::claude::desktop_registry() {
        Some(root) => lookup_cli(&root, &desktop),
        None => Lookup::Unproven(Unproven::Unreadable),
    };
    match lookup {
        // The first read ran out of time and this one finished it.
        Lookup::Resolved(session) => Key::Session(session),
        Lookup::Absent => Key::Other,
        Lookup::Unproven(reason) => Key::Unproven(reason.name()),
    }
}

fn scan_surface(
    profile: &AppProfile,
    app: &Element,
    session: &str,
    resolver: &Resolver,
    trace: Option<&Trace>,
) -> Result<Surface, SurfaceScan> {
    use muster_agent::ax_engine::surface::{self, Sight, Views};
    // One look, decided in Shared Rust (archived ADR 0343 D2, D3, D8): a frame
    // capture from the application, every web area with its key, and the
    // controls of the one view that shows the session. A conversation's
    // view is resolved from its own key; its transcript is never read.
    let mut host = super::ax_capture::LiveHost::new(app.clone());
    let one_window = profile.controls().bound_window;
    let surface::Sighting {
        frame: capture,
        areas,
        sight,
    } = surface::sight(
        &mut host,
        profile.controls(),
        |node: &muster_agent::desktop_chat::AxNode| area_key(profile, resolver, node),
        session,
        one_window,
        ax::WALK_BUDGET,
    )
    .map_err(|failure| {
        // Only a root the host no longer holds is "changed"; any other
        // failure of a capture is the app not being read.
        let message = match failure.kind {
            muster_agent::ax_engine::failure::Kind::Stale => {
                "The app changed while it was read; not sent"
            }
            _ => "The app could not be read; not sent",
        };
        failure.into_error(message)
    })?;
    let elapsed = host.elapsed_of(&capture);
    let areas = areas.as_slice();
    let found = surface::views(&capture, areas, session);
    if let Some(trace) = trace {
        for (at, area) in areas.iter().take(8).enumerate() {
            let node = &capture.tree.nodes[area.index];
            let url = node.url.as_str();
            let route = (!url.is_empty()).then(|| {
                if url.contains("/epitaxy/") {
                    "claude_session".to_string()
                } else if url.contains("/epitaxy") {
                    "claude_home".to_string()
                } else if url.starts_with("file:") {
                    "app_shell".to_string()
                } else {
                    "other".to_string()
                }
            });
            trace.record(format_args!(
                "web_area={} route={route:?} title_chars={} resolved_session={:?} target_match={}",
                at + 1,
                node.title.chars().count(),
                area.session.as_ref().map(|s| label(s)),
                area.session.as_deref() == Some(session)
            ));
        }
        let target_views = match &found {
            Views::One(_) => 1,
            Views::Several(views) => views.len(),
            Views::Incomplete(_) => areas
                .iter()
                .filter(|a| a.session.as_deref() == Some(session))
                .count(),
            Views::NotOpen | Views::Unproven(_) => 0,
        };
        trace.record(format_args!(
            "web_areas={} unproven={:?} target_found={} target_views={target_views} walk=({}, {}, {}) (nodes, stop, ms)",
            areas.len(),
            areas.iter().find_map(|area| area.unproven),
            target_views > 0,
            capture.tree.nodes.len(),
            capture
                .stop
                .map_or_else(|| "complete".to_string(), |stop| stop.describe()),
            elapsed.as_millis()
        ));
    }
    let stale = |_: ()| -> SurfaceScan {
        use muster_agent::ax_engine::failure::{AxFailure, Kind};
        AxFailure::new(Kind::Stale, "session_scan")
            .into_error("The app changed while it was read; not sent")
            .into()
    };
    let seen = match sight {
        Sight::Incomplete(stop) => {
            // Only the ceiling or the budget stops this walk: its plan
            // never ends it, and an unreadable node just has no children.
            use muster_agent::ax_engine::failure::{AxFailure, Context};
            let failure = AxFailure::stopped(stop, "session_scan");
            log::warn!(
                "{}",
                failure.line(&Context {
                    provider: Some(profile.provider()),
                    session: Some(session),
                    nodes: Some(capture.tree.nodes.len()),
                    elapsed_ms: Some(elapsed.as_millis()),
                    web_areas: Some(areas.len()),
                    ..Default::default()
                })
            );
            return Err(failure
                .into_error(format!(
                    "The native session scan was incomplete ({}); not sent",
                    stop.describe()
                ))
                .into());
        }
        Sight::Unproven(reason) => {
            return Err(SurfaceScan::Unproven {
                reason,
                nodes: capture.tree.nodes.len(),
                web_areas: areas.len(),
                elapsed,
            });
        }
        Sight::NotReady(state, met) => {
            let empty = met
                .iter()
                .map(|&node| host.element(node).cloned().ok_or(()).map_err(stale))
                .collect::<Result<_, _>>()?;
            return Err(SurfaceScan::NotReady(state, empty));
        }
        Sight::NotOpen => {
            return Err(Error::NotFound(
                format!("session {session} is not open in the app").into(),
            )
            .into());
        }
        Sight::Several(..) if one_window => {
            return Err(
                Error::Conflict("Multiple target views in the selected window".into()).into(),
            );
        }
        Sight::Several(views, places) => {
            let facts = place_facts(&places);
            if let Some(trace) = trace {
                trace.record(format_args!(
                    "duplicate_views={views} chosen=None places={facts}"
                ));
            }
            log::warn!(
                "native_app scan of {}: {views} views show this session and none is the main or frontmost visible one: {facts}",
                &session[..8.min(session.len())],
            );
            return Err(Error::Unavailable("more than one view shows this session".into()).into());
        }
        Sight::Seen(seen) => seen,
    };
    if seen.views > 1 {
        let facts = place_facts(&seen.places);
        if let Some(trace) = trace {
            trace.record(format_args!(
                "duplicate_views={} chosen={:?} places={facts}",
                seen.views,
                Some(seen.index)
            ));
        }
        log::info!(
            "native_app scan of {}: {} views show this session; using view {} {}",
            &session[..8.min(session.len())],
            seen.views,
            seen.index + 1,
            if seen.places.get(seen.index).is_some_and(|p| p.main_window) {
                "in the main window"
            } else {
                "in the frontmost visible window"
            }
        );
    }
    let web_area = host.element(seen.view).cloned().ok_or(()).map_err(stale)?;
    let Controls {
        composer,
        send,
        diagnostics,
        composer_button,
        stop,
        stale: stale_sends,
    } = controls_of(
        profile.controls(),
        &host,
        &seen.controls,
        &seen.found,
        seen.gone,
    );
    if let Some(trace) = trace {
        for detail in &diagnostics {
            trace.record(format_args!("{detail}"));
        }
    }
    if let Some(stop) = stop {
        return Err(SurfaceScan::Incomplete(stop));
    }
    if composer.len() > 1 {
        return Err(Error::Unavailable(
            format!("expected one prompt, found {}", composer.len()).into(),
        )
        .into());
    }
    Ok(Surface {
        root: app.clone(),
        web_area,
        composer: composer.into_iter().next(),
        sends: send,
        composer_button,
        stale_sends,
        control_diagnostics: diagnostics,
    })
}

/// The window facts of several views, for a log line: no text of the app.
fn place_facts(places: &[muster_agent::native_scan::ViewPlace]) -> String {
    places
        .iter()
        .map(|p| {
            format!(
                "(main={} rank={:?} minimized={})",
                p.main_window, p.window_rank, p.minimized
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

struct Controls {
    composer_button: ComposerButton,
    composer: Vec<Element>,
    send: Vec<Element>,
    diagnostics: Vec<String>,
    /// Why the walk stopped before the whole web area; `None` when complete.
    stop: Option<muster_agent::native_scan::ScanStop>,
    /// Submit candidates the app destroyed between the walk and the
    /// second read of their state.
    stale: usize,
}

fn find_controls(profile: &AppProfile, web_area: &Element) -> Controls {
    find_controls_with_budget(profile, web_area, ax::WALK_BUDGET)
}

/// For a walk from a conversation's web area that skips the profile's
/// panels as the control scan does (ADR 0006): whether `element` is one,
/// kept but not walked below, and whether its children sit inside a
/// landmark region. `in_region` says whether `element` does. The subrole
/// is read only for a profile that skips panels.
fn panel_walk(profile: &AppProfile, element: &Element, in_region: bool) -> (bool, bool) {
    if !profile.controls().skip_panels {
        return (false, false);
    }
    let subrole = element.string("AXSubrole").unwrap_or_default();
    (
        profile.controls().skips_panel(&subrole, in_region),
        in_region || subrole == "AXLandmarkRegion",
    )
}

fn find_controls_with_budget(
    profile: &AppProfile,
    web_area: &Element,
    budget: Duration,
) -> Controls {
    use muster_agent::ax_engine::{controls, plan};
    let rules = profile.controls();
    // One bounded capture of the conversation's web area, decided in
    // Shared Rust (archived ADR 0343 D2, D3). A transcript and, where the profile
    // says so, the panels are kept as single nodes (ADR 0006).
    use muster_agent::ax_engine::host::{AxHost, Reading};
    let mut host = super::ax_capture::LiveHost::new(web_area.clone());
    let mut descent = plan::controls(rules);
    let mut capture = match host.capture(None, Reading::Controls, budget, &mut descent) {
        Ok(capture) => capture,
        // A capture from the host's own root does not fail; if it ever
        // does, nothing was read and nothing is proven.
        Err(_) => {
            return Controls {
                composer_button: ComposerButton::Other,
                composer: Vec::new(),
                send: Vec::new(),
                diagnostics: Vec::new(),
                stop: Some(muster_agent::native_scan::ScanStop::NodeRead(None)),
                stale: 0,
            };
        }
    };
    // Electron rebuilds the composer and its controls around a write. The
    // state a press depends on is read again after the walk, and a
    // candidate the app destroyed meanwhile answers "invalid": it can
    // press nothing and must not make the live control ambiguous. Its
    // unreadable state otherwise refused the send as "found 2".
    let stale = controls::refresh(rules, &mut capture, |node| host.enabled(node));
    let found = controls::resolve(rules, &capture);
    controls_of(rules, &host, &capture, &found, stale)
}

/// The elements and the content-free diagnostics of a resolved controls
/// capture that `host` holds.
fn controls_of(
    rules: &muster_agent::profile::Controls,
    host: &super::ax_capture::LiveHost,
    capture: &muster_agent::ax_engine::capture::Capture,
    found: &muster_agent::ax_engine::controls::Found,
    stale: usize,
) -> Controls {
    let elapsed = host.elapsed_of(capture);
    let pressable = |node: &muster_agent::desktop_chat::AxNode| {
        rules.send.matches(node) || (node.role == "AXButton" && rules.stop.matches(node))
    };
    let mut diagnostics = Vec::new();
    if log::log_enabled!(log::Level::Info) {
        let nodes = &capture.tree.nodes;
        for (index, node) in nodes.iter().enumerate() {
            let composer = rules.composer.matches(node);
            if composer && diagnostics.len() < 4 {
                // Never the draft value: names and states only.
                diagnostics.push(format!(
                    "composer index={index} parent={:?} title={:?} description={:?} placeholder={:?} enabled={:?} focused={:?}",
                    node.parent,
                    control_label(&node.title),
                    control_label(&node.description),
                    control_label(&node.placeholder),
                    capture.facts[index].enabled,
                    capture.facts[index].focused
                ));
            } else if !composer && pressable(node) && diagnostics.len() < 24 {
                diagnostics.push(format!(
                    "control role={} title={:?} description={:?} send_match={} enabled={:?} gone={}",
                    node.role,
                    control_label(&node.title),
                    control_label(&node.description),
                    rules.send.matches(node),
                    capture.facts[index].enabled,
                    capture.facts[index].gone
                ));
            }
        }
        let buttons = nodes.iter().filter(|n| n.role == "AXButton").count();
        let kept = capture.facts.iter().filter(|f| f.kept).count();
        diagnostics.push(format!(
            "controls composer_scope={:?} candidates={} composers={} send_buttons={} stale_sends={stale} all_buttons={buttons} kept_regions={kept} walk=({}, complete={}, {} ms) stop={:?}",
            rules.composer_scope,
            found.candidates,
            found.composer.len(),
            found.send.len(),
            nodes.len(),
            capture.complete(),
            elapsed.as_millis(),
            capture.stop.map(|s| s.describe())
        ));
    }
    let pick = |indices: &[usize]| -> Option<Vec<Element>> {
        indices
            .iter()
            .map(|&i| host.element(capture.node_ref(i)?).cloned())
            .collect()
    };
    let (Some(composer), Some(send)) = (pick(&found.composer), pick(&found.send)) else {
        // A control without its element can be neither pressed nor
        // counted. Leaving it out would turn "found 2" into "found 1", so
        // the scan says what an incomplete one says: nothing is proven.
        log::warn!(
            "native_app controls: the host no longer holds a resolved control ({} composers, {} sends)",
            found.composer.len(),
            found.send.len()
        );
        diagnostics.push("controls element_missing=true".to_string());
        return Controls {
            composer_button: ComposerButton::Other,
            composer: Vec::new(),
            send: Vec::new(),
            diagnostics,
            stop: Some(muster_agent::native_scan::ScanStop::NodeRead(None)),
            stale,
        };
    };
    Controls {
        composer,
        send,
        diagnostics,
        composer_button: found.button,
        stop: capture.stop,
        stale,
    }
}

struct Shared {
    state: SessionState,
    interaction: Option<PendingInteraction>,
    additional: Vec<PendingInteraction>,
    options: Vec<(String, ApprovalTarget<Element>)>,
}

pub struct NativeAppController {
    profile: &'static AppProfile,
    resolver: Resolver,
    pid: u32,
    start: u64,
    session: String,
    app: Element,
    surface: Mutex<Surface>,
    shared: Mutex<Shared>,
    /// A submitted write without provider evidence blocks later writes.
    /// Its own lock: evidence reads never hold up state or pending readers.
    unconfirmed: Arc<muster_agent::unconfirmed::WriteGuard>,
    /// Question presses and text writes made by the current operation.
    question_writes: std::sync::atomic::AtomicU64,
    write: tokio::sync::Mutex<()>,
    observation: tokio::sync::Mutex<()>,
    last_send: Mutex<Option<std::time::Instant>>,
    events: ControllerEvents,
    question_source: muster_agent::questions::Source,
    send_receipt_source: muster_agent::receipt::Source,
    queue_source: muster_agent::queue::Source,
    interaction_epoch: u128,
    next_interaction: std::sync::atomic::AtomicU64,
}

// SAFETY: AXUIElementRef is a CF object usable from any thread; access is serialised by the mutexes.
unsafe impl Send for NativeAppController {}
unsafe impl Sync for NativeAppController {}

impl NativeAppController {
    /// The pending card as a settle judges it: present when it is still
    /// `interaction`, fingerprinted by its id and offered options.
    fn card_look(&self, interaction: &str, complete: bool) -> settle::Look {
        use std::hash::{Hash, Hasher};
        let shared = self.shared.lock().unwrap();
        let card = shared
            .interaction
            .as_ref()
            .filter(|i| i.id == interaction)
            .map(|i| {
                let mut hash = std::collections::hash_map::DefaultHasher::new();
                i.id.hash(&mut hash);
                for (title, _) in &shared.options {
                    title.hash(&mut hash);
                }
                hash.finish()
            });
        settle::Look {
            complete,
            card,
            ..Default::default()
        }
    }

    /// The composer's button as a settle judges it, from one bounded
    /// capture of `web_area`.
    fn stop_look(&self, web_area: &Element, budget: Duration) -> settle::Look {
        let controls = find_controls_with_budget(self.profile, web_area, budget);
        settle::Look {
            complete: controls.stop.is_none(),
            stop_shown: controls.composer_button == ComposerButton::Stop,
            card: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn attach(
        profile: &'static AppProfile,
        pid: u32,
        session: &str,
        resolver: Resolver,
        events: ControllerEvents,
        question_source: muster_agent::questions::Source,
        send_receipt_source: muster_agent::receipt::Source,
        queue_source: muster_agent::queue::Source,
        unconfirmed: Arc<muster_agent::unconfirmed::WriteGuard>,
        demand: Arc<dyn Fn() -> bool + Send + Sync>,
        runtime: tokio::runtime::Handle,
    ) -> Result<Arc<Self>, Error> {
        // An untrusted reading is read again for up to 1.5 s: off the
        // async worker.
        muster_agent::control_guard::spawn_blocking(move || admission(profile, pid))
            .await
            .map_err(|_| Error::Unavailable("the Accessibility check stopped".into()))??;
        let start = codesign::process_start(pid)
            .ok_or_else(|| Error::NotFound(format!("pid {pid}").into()))?;
        let app = Element::application(pid);
        app.enable_manual_accessibility();
        let generation = target_input_generation(pid);
        let root = super::session_window::for_profile(&app, profile.controls())?;
        let surface = match find_surface(profile, &root, session, &resolver) {
            Ok(surface) => surface,
            Err(error) => {
                if ax_recovery::request(profile.provider(), session, Stage::Frame, 0)
                    .await
                    .is_none()
                    || codesign::process_start(pid) != Some(start)
                    || screen_locked()
                    || target_input_generation(pid) != generation
                {
                    return Err(error);
                }
                app.enable_manual_accessibility();
                find_surface(profile, &root, session, &resolver)?
            }
        };
        Self::attach_prepared(
            PreparedSession {
                profile,
                pid,
                start,
                session: session.to_owned(),
                generation,
                app,
                surface,
            },
            resolver,
            events,
            question_source,
            send_receipt_source,
            queue_source,
            unconfirmed,
            demand,
            runtime,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn attach_prepared(
        prepared: PreparedSession,
        resolver: Resolver,
        events: ControllerEvents,
        question_source: muster_agent::questions::Source,
        send_receipt_source: muster_agent::receipt::Source,
        queue_source: muster_agent::queue::Source,
        unconfirmed: Arc<muster_agent::unconfirmed::WriteGuard>,
        demand: Arc<dyn Fn() -> bool + Send + Sync>,
        runtime: tokio::runtime::Handle,
    ) -> Result<Arc<Self>, Error> {
        let PreparedSession {
            profile,
            pid,
            start,
            session,
            generation,
            app,
            surface,
        } = prepared;
        muster_agent::control_guard::check()?;
        if codesign::process_start(pid) != Some(start) || target_input_generation(pid) != generation
        {
            return Err(Error::Conflict(
                "desktop changed after session preparation".into(),
            ));
        }
        if super::session_window::for_profile(&app, profile.controls())? != surface.root {
            return Err(Error::Conflict(
                "Window changed before controller attachment".into(),
            ));
        }
        let controller = Arc::new(Self {
            profile,
            resolver,
            pid,
            start,
            session: session.to_string(),
            app,
            surface: Mutex::new(surface),
            write: tokio::sync::Mutex::new(()),
            observation: tokio::sync::Mutex::new(()),
            last_send: Mutex::new(None),
            shared: Mutex::new(Shared {
                state: SessionState::Idle,
                interaction: None,
                additional: Vec::new(),
                options: Vec::new(),
            }),
            unconfirmed,
            question_writes: Default::default(),
            events,
            question_source,
            send_receipt_source,
            queue_source,
            interaction_epoch: rand::random(),
            next_interaction: std::sync::atomic::AtomicU64::new(1),
        });
        let observer = ax_recovery::current();
        runtime.spawn(controller.clone().poll_loop(observer, demand));
        Ok(controller)
    }

    /// Input that could reach this app since attach; a person's use of other
    /// apps does not change it (ADR 0006).
    fn input_generation(&self) -> u64 {
        target_input_generation(self.pid)
    }

    // Re-resolve only the bound session, after the model turn and the
    // same process, console and input checks as the original task.
    async fn recover_view(&self, stage: Stage, generation: u64, nodes: usize) -> Option<Tool> {
        let live = || {
            codesign::process_start(self.pid) == Some(self.start)
                && !screen_locked()
                && ax::trusted()
                && self.input_generation() == generation
                && muster_agent::control_guard::check().is_ok()
        };
        loop {
            if !live() {
                return None;
            }
            let tool =
                ax_recovery::request(self.profile.provider(), &self.session, stage, nodes).await?;
            if !live() {
                return None;
            }
            // A user task may have started during a background model turn.
            // Do not keep the write permit across the network request.
            let _idle = if stage == Stage::Observation {
                Some(self.write.try_lock().ok()?)
            } else {
                None
            };
            self.app.enable_manual_accessibility();
            let area = self.surface.lock().unwrap().web_area.clone();
            if self.operation_root().is_ok_and(|root| root.contains(&area))
                && (self.resolver)(&WebAreaKey::of(&area)).as_deref() == Some(self.session.as_str())
            {
                self.app.query_renderer(&area);
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
            if !live() {
                return None;
            }
            let fresh = match self.fresh_surface() {
                Ok(fresh) => fresh,
                Err(Error::NotFound(_) | Error::Unavailable(_)) if ax_recovery::sending() => {
                    continue;
                }
                Err(_) => return None,
            };
            if !live() || self.operation_root().ok()? != fresh.root {
                return None;
            }
            *self.surface.lock().unwrap() = fresh;
            return Some(tool);
        }
    }

    /// Re-run only a read. A focus, clear, draft or press must never be
    /// inside this closure. Every pass uses the same input generation.
    async fn read_for_send<T>(
        &self,
        stage: Stage,
        generation: u64,
        mut read: impl FnMut() -> Result<T, Error>,
    ) -> Result<T, Error> {
        loop {
            let error = match read() {
                Err(e @ (Error::Unavailable(_) | Error::NotFound(_))) if ax_recovery::sending() => {
                    e
                }
                result => return result,
            };
            if self.recover_view(stage, generation, 0).await.is_none() {
                return Err(error);
            }
        }
    }

    fn operation_root(&self) -> Result<Element, Error> {
        super::session_window::for_profile(&self.app, self.profile.controls())
    }

    fn fresh_surface(&self) -> Result<Surface, Error> {
        find_surface(
            self.profile,
            &self.operation_root()?,
            &self.session,
            &self.resolver,
        )
    }

    /// The target is still the process we attached to and still shows the session.
    fn check_identity(&self) -> Result<(), Error> {
        if codesign::process_start(self.pid) != Some(self.start) {
            return Err(Error::Unavailable("the app was restarted".into()));
        }
        if screen_locked() {
            // Electron apps expose no windows to AX while the screen is
            // locked, so the tree cannot be walked; the elements retained
            // from before the lock are used as they are (P0-1).
            return Ok(());
        }
        let mut surface = self.surface.lock().unwrap();
        let root = self.operation_root()?;
        let same_session = surface.root == root
            && root.contains(&surface.web_area)
            && (self.resolver)(&WebAreaKey::of(&surface.web_area)).as_deref()
                == Some(self.session.as_str());
        if !same_session
            || surface
                .composer
                .as_ref()
                .is_none_or(|c| !surface.web_area.contains(c))
        {
            // Electron can replace its controls while locked. A write can
            // arrive immediately after unlock, before the background poll.
            // Resolve the same session uniquely in the same process; never
            // adopt whichever view happens to be focused or reset this
            // controller's unknown-write / interaction state by reattaching.
            let replacement = self.fresh_surface()?;
            if codesign::process_start(self.pid) != Some(self.start) || screen_locked() {
                return Err(Error::Unavailable(
                    "the app or lock state changed while refreshing the session view".into(),
                ));
            }
            *surface = replacement;
            log::info!(
                "native_app refreshed session view for {}",
                &self.session[..8.min(self.session.len())]
            );
        }
        // Send candidates are consumed only from a fresh surface scan, never
        // from this cache. Validating unused cached buttons would walk the
        // whole conversation again without making the next press safer.
        Ok(())
    }

    fn check_write_surface(&self, web_area: &Element, composer: &Element) -> Result<(), Error> {
        self.check_identity()?;
        if (self.resolver)(&WebAreaKey::of(web_area)).as_deref() != Some(self.session.as_str())
            || !self.operation_root()?.contains(web_area)
            || !web_area.contains(composer)
        {
            return Err(Error::Unavailable(
                "the selected session view changed before input".into(),
            ));
        }
        Ok(())
    }

    /// Read-only, content-free view of what the controller would drive:
    /// the composer (counts, and which attributes the app lets AX set), the
    /// send and stop controls by their known labels. No value is written and
    /// nothing is pressed; the draft is reported by length only.
    fn surface_diagnostic(&self) -> Result<String, Error> {
        muster_agent::control_guard::check()?;
        self.check_identity()?;
        let fresh = self.fresh_surface()?;
        let composer = fresh.composer.as_ref().map(|c| {
            serde_json::json!({
                "role": c.role(),
                "subrole": c.string("AXSubrole"),
                "description": control_label(&text(c, "AXDescription")),
                "draft_chars": c.string("AXValue").map(|v| v.chars().count()),
                "settable": {
                    "AXValue": c.settable("AXValue"),
                    "AXSelectedText": c.settable("AXSelectedText"),
                    "AXSelectedTextRange": c.settable("AXSelectedTextRange"),
                    "AXFocused": c.settable("AXFocused"),
                },
                "focused": c.bool("AXFocused"),
                "actions": c.action_names(),
            })
        });
        let mut stops = 0usize;
        fresh.web_area.walk(|node| {
            if self.profile.controls().stop.matches(node) {
                stops += 1;
            }
            true
        });
        Ok(serde_json::json!({
            "session": self.session,
            "provider": self.profile.app.provider,
            "read_only": true,
            "web_area_url_present": fresh.web_area.string("AXURL").is_some(),
            "composers": usize::from(fresh.composer.is_some()),
            "composer": composer,
            "send_buttons": fresh.sends.iter().map(|b| serde_json::json!({
                "label": control_label(&button_label(b)),
                "enabled": b.bool("AXEnabled"),
            })).collect::<Vec<_>>(),
            "stop_buttons": stops,
        })
        .to_string())
    }

    async fn poll_loop(
        self: Arc<Self>,
        observer: Option<Arc<ax_recovery::Run>>,
        demand: Arc<dyn Fn() -> bool + Send + Sync>,
    ) {
        use muster_agent::ax_engine::port::ObservationBackoff;
        let mut was_active = false;
        use super::ax_port::{Priority, with_priority};
        let mut previous_process = None;
        let mut next_observation = std::time::Instant::now();
        // A session whose view is not shown fails every look the same way;
        // look less often until one finds it again (archived ADR 0343 D1).
        let mut backoff = ObservationBackoff::default();
        loop {
            tokio::time::sleep(STATE_POLL).await;
            if Arc::strong_count(&self) == 1 {
                return;
            }
            let process = self.process_state();
            if previous_process != Some(process) {
                previous_process = Some(process);
                let _ = self
                    .events
                    .send((self.session.clone(), ControllerEvent::State(self.state())))
                    .await;
            }
            match process {
                ProcessState::Ended => {
                    self.unobserve(SessionState::Ended).await;
                    let _ = self
                        .events
                        .send((
                            self.session.clone(),
                            ControllerEvent::Detached {
                                process: self.process_identity(),
                            },
                        ))
                        .await;
                    return;
                }
                ProcessState::Unknown => {
                    self.unobserve(SessionState::Unknown).await;
                    continue;
                }
                ProcessState::Running => {}
            }
            // Provider evidence is a file read, not an AX one: an unconfirmed
            // write is reconciled while locked or while another conversation
            // is shown, not only when this one happens to be visible.
            if self.unconfirmed.is_unconfirmed() {
                self.unconfirmed.reconcile();
            }
            // Losing an AX surface (tab switch, lock or TCC change) is not a process exit.
            let locked = screen_locked();
            let trusted = ax::trusted();
            if locked
                && muster_agent::native_approval::retain_while_locked(
                    self.profile,
                    self.shared.lock().unwrap().interaction.as_ref(),
                    locked,
                    process,
                    trusted,
                )
            {
                continue;
            }
            if locked || !trusted {
                next_observation = std::time::Instant::now();
                backoff.succeeded();
                self.unobserve(SessionState::Unknown).await;
                continue;
            }
            let active = demand()
                || self.unconfirmed.is_unconfirmed()
                || self
                    .last_send
                    .lock()
                    .unwrap()
                    .is_some_and(|at| at.elapsed() < Duration::from_secs(60));
            let wake = active && !was_active;
            was_active = active;
            if !wake && std::time::Instant::now() < next_observation {
                continue;
            }
            // The background look gives way to a client's operation on the
            // same app.
            if let Err(error) = with_priority(Priority::Observation, || self.check_identity()) {
                // A denied background turn must not start a 20 s input
                // watch. Explicit operations never take this shortcut.
                if let Some(run) = &observer
                    && run.observation_due()
                    && !self.unconfirmed.is_unconfirmed()
                    && self.write.try_lock().is_ok()
                    && run
                        .observer()
                        .scope(self.recover_view(Stage::Observation, self.input_generation(), 0))
                        .await
                        .is_some()
                {
                    backoff.succeeded();
                    next_observation = std::time::Instant::now() + backoff.delay();
                    continue;
                }
                next_observation = std::time::Instant::now() + backoff.failed();
                if backoff.first_failure() {
                    log::info!(
                        "native observation paused for session={}: {error}; looking again with backoff",
                        self.session
                    );
                }
                self.unobserve(SessionState::Unknown).await;
                continue;
            }
            backoff.succeeded();
            let now = std::time::Instant::now();
            let complete = self.observe_at(Priority::Observation).await;
            let delay = if self.unconfirmed.is_unconfirmed() {
                Duration::ZERO
            } else {
                ObservationBackoff::after_snapshot(active || !complete, self.state())
            };
            next_observation = now + delay;
        }
    }

    fn retain_locked_approval(&self) -> bool {
        muster_agent::native_approval::retain_while_locked(
            self.profile,
            self.shared.lock().unwrap().interaction.as_ref(),
            screen_locked(),
            self.process_state(),
            ax::trusted(),
        )
    }

    async fn unobserve(&self, state: SessionState) {
        let snapshot = (self.question_source)();
        let mut events = Vec::new();
        {
            let mut shared = self.shared.lock().unwrap();
            let question =
                question_forms::pending_question(snapshot.as_ref(), shared.interaction.as_ref());
            question_forms::update_snapshot(
                &mut shared.interaction,
                question,
                snapshot.as_ref(),
                &mut events,
            );
            question_forms::update_additional(
                &mut shared.additional,
                snapshot.as_ref(),
                &mut events,
            );
            shared.options.clear();
            if shared.state != state {
                shared.state = state;
                events.push(ControllerEvent::State(state));
            }
        }
        for event in events {
            let _ = self.events.send((self.session.clone(), event)).await;
        }
    }

    /// Reads the visible state: an enabled Stop control means running,
    /// enabled approval options mean a decision is pending.
    async fn observe(&self) -> bool {
        self.observe_at(super::ax_port::Priority::Operation).await
    }

    /// `observe` for a caller that is not an operation: its walks give way
    /// to one (archived ADR 0343 D1).
    async fn observe_at(&self, priority: super::ax_port::Priority) -> bool {
        let _observation = self.observation.lock().await;
        let (root, web_area) = {
            let surface = self.surface.lock().unwrap();
            (surface.root.clone(), surface.web_area.clone())
        };
        let valid = || {
            self.operation_root().as_ref().ok() == Some(&root)
                && root.contains(&web_area)
                && (self.resolver)(&WebAreaKey::of(&web_area)).as_deref()
                    == Some(self.session.as_str())
        };
        use super::ax_port::with_priority;
        if !with_priority(priority, valid) {
            return false;
        }
        let controls = self.profile.controls();
        let observed = web_area.clone();
        let snapshot = muster_agent::control_guard::spawn_blocking(move || {
            with_priority(priority, || {
                super::native_chat::approval_snapshot(&observed)
            })
        })
        .await;
        let Ok((tree, elements)) = snapshot else {
            if !self.retain_locked_approval() {
                self.unobserve(SessionState::Unknown).await;
            }
            return false;
        };
        if !tree.complete {
            // Lock may have arrived during the read. Keep display, never grant
            // authority from this partial snapshot (respond checks the result).
            if !self.retain_locked_approval() {
                self.unobserve(SessionState::Unknown).await;
            }
            return false;
        }
        if !with_priority(priority, valid) {
            return false;
        }
        let stop = tree
            .nodes
            .iter()
            .any(|node| node.enabled && controls.stop.matches(node));
        let draft = tree
            .nodes
            .iter()
            .any(|node| controls.composer.matches(node) && controls.is_draft(&node.value));
        let card = muster_agent::native_approval::observe(self.profile, &tree);
        let prompt = card.as_ref().map(|c| c.prompt.clone());
        let options = card
            .as_ref()
            .map(|card| card.targets(&tree, &elements))
            .unwrap_or_default();
        let mut snapshot = (self.question_source)();
        if !options.is_empty() {
            if let Some(snapshot) = &mut snapshot {
                if snapshot.pending.as_ref().is_some_and(|q| q.optional)
                    || card.as_ref().is_some_and(|c| c.named) && snapshot.pending.is_some()
                {
                    let suggestion = snapshot.pending.take().unwrap();
                    snapshot.additional.insert(0, suggestion);
                }
            }
        }
        let mut to_send = Vec::new();
        {
            let mut shared = self.shared.lock().unwrap();
            let question = if options.is_empty() {
                question_forms::pending_question(snapshot.as_ref(), shared.interaction.as_ref())
            } else {
                snapshot.as_ref().and_then(|s| s.pending.clone())
            };
            let labels: Vec<String> = options.iter().map(|(t, _)| t.clone()).collect();
            let previous: Vec<String> = shared.options.iter().map(|(t, _)| t.clone()).collect();
            if question.is_some()
                || labels.is_empty()
                    && shared
                        .interaction
                        .as_ref()
                        .is_some_and(|i| i.kind == "question")
            {
                question_forms::update_snapshot(
                    &mut shared.interaction,
                    question,
                    snapshot.as_ref(),
                    &mut to_send,
                );
                shared.options.clear();
            } else if labels != previous
                || shared.options != options
                || shared
                    .interaction
                    .as_ref()
                    .filter(|i| i.kind == "approval")
                    .map(|i| &i.prompt)
                    != prompt.as_ref()
            {
                log::info!(
                    "AX approval options changed: session={} provider={} enabled={} provider_receipt=not_checked",
                    self.session,
                    self.profile.app.provider,
                    labels.len()
                );
                if let Some(old) = shared.interaction.take()
                    && !snapshot.as_ref().is_some_and(|s| s.find(&old.id).is_some())
                {
                    to_send.push(ControllerEvent::Resolved {
                        interaction: old.id,
                    });
                }
                if !labels.is_empty() {
                    let id = format!(
                        "ax-{:032x}-{}",
                        self.interaction_epoch,
                        self.next_interaction
                            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                    );
                    let interaction = PendingInteraction {
                        id,
                        session: self.session.clone(),
                        kind: "approval".into(),
                        optional: false,
                        prompt: prompt.clone().unwrap_or_default(),
                        options: labels,
                        questions: Vec::new(),
                        actions: Vec::new(),
                    };
                    shared.interaction = Some(interaction.clone());
                    to_send.push(ControllerEvent::Interaction(interaction));
                }
                shared.options = options;
            }
            question_forms::update_additional(
                &mut shared.additional,
                snapshot.as_ref(),
                &mut to_send,
            );
            let state = muster_agent::native_send::observed_state(
                shared.interaction.as_ref().is_some_and(|q| !q.optional),
                stop,
                draft,
            );
            if state != shared.state {
                shared.state = state;
                to_send.push(ControllerEvent::State(state));
            }
        }
        for event in to_send {
            let _ = self.events.send((self.session.clone(), event)).await;
        }
        true
    }
}

impl NativeAppController {
    fn composer_question_guard(&self, expected: Option<&PendingInteraction>) -> Result<(), Error> {
        let snapshot = (self.question_source)();
        if snapshot.as_ref().is_some_and(|s| {
            s.iter()
                .any(|q| !q.optional && !muster_agent::claude_cards::uses_composer(q))
        }) {
            return Err(Error::Conflict(
                "Answer the pending question card before sending a new message".into(),
            ));
        }
        if let Some(expected) = expected {
            if !snapshot
                .and_then(|s| s.find(&expected.id).cloned())
                .is_some_and(|q| muster_agent::questions::remaining_matches(expected, &q))
            {
                return Err(Error::Conflict(
                    "The question was answered or changed; not sent".into(),
                ));
            }
        }
        Ok(())
    }
    /// Empty the composer and confirm it empty before any draft write.
    /// Electron's rich editors merge a value written over a draft, so the
    /// exact echo could never match and the request was reported as not sent
    /// while a mixed draft stayed behind. Shared Rust owns the policy; the
    /// surface is resolved again between attempts because a write can rebuild
    /// it. Nothing here presses anything.
    /// `answering` is the answer path, where a waiting question card is
    /// expected and must not refuse the clear; a send refuses while a card
    /// waits, as it always has. It also reports `None` for a conversation
    /// with no visible composer: there is nothing to clear, and the card's
    /// own controls are what the answer drives. A send needs the composer and
    /// says so.
    async fn empty_composer(
        &self,
        trace: &Trace,
        generation: u64,
        expected: Option<&PendingInteraction>,
        answering: bool,
    ) -> Result<Option<Element>, Error> {
        use muster_agent::native_send::{ClearWait, Clearing};
        let started = std::time::Instant::now();
        let mut wait = ClearWait::default();
        loop {
            muster_agent::control_guard::check()?;
            if self.input_generation() != generation {
                return Err(Error::Conflict(
                    "local input changed before clearing the composer; not sent".into(),
                ));
            }
            if !answering {
                self.composer_question_guard(expected)?;
            }
            let fresh = self.fresh_surface()?;
            let Some(composer) = fresh.composer.clone() else {
                *self.surface.lock().unwrap() = fresh;
                if answering {
                    return Ok(None);
                }
                return Err(Error::Unavailable(
                    "The native prompt is not visible; not sent".into(),
                ));
            };
            self.check_write_surface(&fresh.web_area, &composer)?;
            *self.surface.lock().unwrap() = fresh;
            let value = composer.string("AXValue");
            let draft = value.as_deref().map(|value| !self.profile.is_empty(value));
            match wait.observe(started.elapsed(), draft) {
                Clearing::Done => {
                    if wait.attempts() > 0 {
                        trace.record(format_args!(
                            "composer_cleared attempts={} elapsed_ms={}",
                            wait.attempts(),
                            started.elapsed().as_millis()
                        ));
                    }
                    return Ok(Some(composer));
                }
                Clearing::Clear(with) => {
                    trace.record(format_args!(
                        "composer_clear with={with:?} value_chars={:?} elapsed_ms={}",
                        value.as_ref().map(|value| value.chars().count()),
                        started.elapsed().as_millis()
                    ));
                    clear_editor(Some(self.profile), &composer, with).map_err(|code| {
                        Error::Unavailable(
                            format!("AX composer clear failed ({code}); not sent").into(),
                        )
                    })?;
                }
                Clearing::Wait => {}
                Clearing::Timeout => {
                    log::warn!(
                        "native_app send to {}: the composer still held a draft after {} ms ({} clear attempts); not sent",
                        &self.session[..8.min(self.session.len())],
                        started.elapsed().as_millis(),
                        wait.attempts()
                    );
                    return Err(Error::Unavailable(
                        "the native composer could not be emptied; nothing was written or sent"
                            .into(),
                    ));
                }
                Clearing::Unreadable => {
                    return Err(Error::Unavailable(
                        "the prompt cannot be read; not sent".into(),
                    ));
                }
            }
            tokio::time::sleep(ECHO_POLL).await;
        }
    }

    async fn send_prompt(
        &self,
        text: &str,
        expected: Option<&PendingInteraction>,
        on_draft: Draft,
    ) -> Result<(), Error> {
        let _write = self
            .write
            .try_lock()
            .map_err(|_| Error::Conflict("Another native operation is in progress".into()))?;
        self.send_prompt_locked(text, expected, on_draft, None)
            .await
    }

    async fn send_prompt_locked(
        &self,
        text: &str,
        expected: Option<&PendingInteraction>,
        on_draft: Draft,
        required_generation: Option<u64>,
    ) -> Result<(), Error> {
        *self.last_send.lock().unwrap() = Some(std::time::Instant::now());
        let mut trace = Trace::new("send", self.profile.app.provider, &self.session);
        if required_generation.is_some_and(|g| self.input_generation() != g) {
            return Err(Error::Conflict(
                "Input changed before the question reply".into(),
            ));
        }
        let normalized = muster_agent::native_send::composer_text(text, expected.is_some())?;
        let text = normalized.as_ref();
        let initial = self.input_generation();
        if let Err(error) = self.check_identity()
            && self.recover_view(Stage::Frame, initial, 0).await.is_none()
        {
            return Err(error);
        }
        self.composer_question_guard(expected)?;
        if (self.question_source)().is_some_and(|s| {
            s.iter()
                .any(|q| !q.optional && !muster_agent::claude_cards::uses_composer(q))
        }) {
            return Err(Error::Conflict(
                "Answer the pending question card before sending a new message".into(),
            ));
        }
        // Re-read the provider evidence of an earlier unconfirmed write, then
        // refuse before any input: this request is then definitely not sent.
        self.unconfirmed.admit()?;
        if let Some(state) = super::lock::session_state() {
            log::info!(
                "native_app send to {}: screen_locked={} login_done={} on_console={}",
                &self.session[..8.min(self.session.len())],
                state.screen_locked,
                state.login_done,
                state.on_console
            );
        }
        // Preparation is read-only. A brief input change here may settle;
        // every retry resolves this exact session and reads its draft afresh.
        trace.stage("prepare_draft");
        let prepare = || {
            muster_agent::control_guard::prepare_stable(
                || self.input_generation(),
                || {
                    self.check_identity()?;
                    self.composer_question_guard(expected)?;
                    // A cached composer may still belong to the web area after
                    // Electron replaces its active editor. Always resolve afresh.
                    let fresh = self.fresh_surface()?;
                    let composer = fresh.composer.clone().ok_or_else(|| {
                        Error::Unavailable("The native prompt is not visible".into())
                    })?;
                    let value = composer.string("AXValue");
                    let action = draft_action(self.profile, value.as_deref(), text, on_draft)?;
                    self.check_write_surface(&fresh.web_area, &composer)?;
                    let working_view = (on_draft == Draft::Replace
                        && expected.is_none()
                        && fresh.composer_button == ComposerButton::Stop)
                        .then(|| fresh.web_area.clone());
                    *self.surface.lock().unwrap() = fresh;
                    Ok((
                        action,
                        composer,
                        working_view,
                        value.is_some_and(|v| self.profile.is_empty(&v)),
                    ))
                },
            )
        };
        let mut recovered_preparation = false;
        let ((mut action, composer, working_view, was_empty), mut generation) = loop {
            let error = match prepare().await {
                Err(error @ (Error::Unavailable(_) | Error::NotFound(_))) => error,
                result => break result?,
            };
            if self
                .recover_view(Stage::Composer, initial, 0)
                .await
                .is_none()
            {
                return Err(error);
            }
            recovered_preparation = true;
        };
        muster_agent::control_guard::check()?;
        let focus_input = (was_empty
            && expected.is_none()
            && required_generation.is_none()
            && on_draft == Draft::Replace
            && ax_recovery::sending()
            && muster_agent::control_guard::console_remaining().is_none())
        .then(super::input::focus_input);
        if (recovered_preparation && generation != initial)
            || self.input_generation() != generation
            || required_generation.is_some_and(|g| g != generation)
        {
            return Err(Error::Conflict(
                "local input changed before drafting; not sent".into(),
            ));
        }
        if action == DraftAction::Write {
            // Activate the editor before replacing its whole value. Focus can
            // rebuild it; resolve the same session again before any text write.
            trace.stage("focus_draft");
            let focus = composer.set_bool("AXFocused", true);
            if let Err(code) = focus
                && (!ax_recovery::sending()
                    || self
                        .recover_view(Stage::Focus, generation, 0)
                        .await
                        .is_none())
            {
                return Err(Error::Unavailable(
                    format!("AX composer focus failed ({code}); not sent").into(),
                ));
            }
            let (after_focus, still_empty) = self
                .read_for_send(Stage::Focus, generation, || {
                    let fresh = self.fresh_surface()?;
                    let current = fresh.composer.as_ref().ok_or_else(|| {
                        Error::Unavailable(
                            "The native prompt is not visible after focus; not sent".into(),
                        )
                    })?;
                    self.check_write_surface(&fresh.web_area, current)?;
                    if focus.is_err() && current.bool("AXFocused") != Some(true) {
                        return Err(Error::Unavailable(
                            "AX composer focus was not confirmed; not sent".into(),
                        ));
                    }
                    let value = current.string("AXValue");
                    let action = draft_action(self.profile, value.as_deref(), text, on_draft)?;
                    *self.surface.lock().unwrap() = fresh;
                    Ok((action, value.is_some_and(|v| self.profile.is_empty(&v))))
                })
                .await?;
            muster_agent::control_guard::check()?;
            action = after_focus;
            let mut settled = None;
            if self.input_generation() != generation {
                use muster_agent::control_guard::focus_conflict as conflict;
                let before = focus_input
                    .filter(|_| focus.is_ok() && still_empty)
                    .ok_or_else(conflict)?;
                trace.stage("settle_focus_motion");
                let (editor, stable) = muster_agent::control_guard::settle_focus_motion(
                    before,
                    super::input::focus_input,
                    || self.input_generation(),
                    |stable| async move {
                        self.read_for_send(Stage::Focus, stable, || {
                            self.composer_question_guard(None)?;
                            let fresh = self.fresh_surface()?;
                            let current = fresh.composer.as_ref().ok_or_else(conflict)?;
                            self.check_write_surface(&fresh.web_area, current)?;
                            if current != &composer
                                || screen_locked()
                                || !ax::trusted()
                                || current.bool("AXFocused") != Some(true)
                                || !current
                                    .string("AXValue")
                                    .is_some_and(|v| self.profile.is_empty(&v))
                            {
                                return Err(conflict());
                            }
                            *self.surface.lock().unwrap() = fresh;
                            Ok(composer.clone())
                        })
                        .await
                    },
                )
                .await?;
                generation = stable;
                settled = Some(editor);
            }
            if action == DraftAction::Write {
                // Start from an empty composer: a write over a draft is
                // merged, never replaced, so the echo below could not match.
                let current = if let Some(editor) = settled {
                    // The revalidated path never clears a draft.
                    editor
                } else {
                    trace.stage("clear_draft");
                    match self
                        .empty_composer(&trace, generation, expected, false)
                        .await
                    {
                        Err(error @ (Error::Unavailable(_) | Error::NotFound(_)))
                            if ax_recovery::sending() =>
                        {
                            // A clear may already have applied. Only prove emptiness,
                            // never start another sequence of edits.
                            if self
                                .recover_view(Stage::Clear, generation, 0)
                                .await
                                .is_none()
                            {
                                return Err(error);
                            }
                            self.read_for_send(Stage::Clear, generation, || {
                                let fresh = self.fresh_surface()?;
                                let editor = fresh
                                    .composer
                                    .filter(|c| {
                                        c.string("AXValue")
                                            .is_some_and(|v| self.profile.is_empty(&v))
                                    })
                                    .ok_or_else(|| {
                                        Error::Unavailable(
                                            "The composer is not confirmed empty; not sent".into(),
                                        )
                                    })?;
                                self.check_write_surface(&fresh.web_area, &editor)?;
                                Ok(editor)
                            })
                            .await?
                        }
                        result => result?.ok_or_else(|| {
                            Error::Unavailable("The native prompt is not visible; not sent".into())
                        })?,
                    }
                };
                trace.stage("write_draft");
                self.composer_question_guard(expected)?;
                muster_agent::native_navigation::check_generation(
                    generation,
                    self.input_generation(),
                )?;
                if let Err(code) = draft(self.profile, &current, text)
                    && (!ax_recovery::sending()
                        || self
                            .recover_view(Stage::Echo, generation, 0)
                            .await
                            .is_none())
                {
                    return Err(Error::Unavailable(
                        format!("AX draft write failed ({code}); not sent").into(),
                    ));
                }
            }
        }
        log::info!(
            "native_app send to {}: draft {:?}; checking echo",
            &self.session[..8.min(self.session.len())],
            action
        );
        trace.record(format_args!("draft_action={action:?}"));
        let link_runs = self.profile.controls().draft_link_breaks
            && action == DraftAction::Write
            && expected.is_none();
        let echoed_draft =
            |value: &str| muster_agent::native_send::draft_echo(value, text, link_runs);
        // Both readiness and final validation use the same two proofs.
        let verified_echo = |node: &Element, value: Option<&str>| {
            value.is_some_and(echoed_draft) || exact_echo(node, value, text)
        };
        trace.stage("draft_echo");
        // Setting AXValue can rebuild Electron's composer and send button.
        // Re-resolve only this verified session, then confirm the exact draft.
        let started = std::time::Instant::now();
        let mut sought_help = false;
        let mut readiness = muster_agent::native_send::DraftWait::default();
        // Content-free evidence for an unconfirmed draft: how the value differs
        // and whether Electron replaced the composer element meanwhile.
        let mut previous_composer: Option<Element> = None;
        let mut composer_changes = 0usize;
        let mut last_miss: Option<&'static str> = None;
        let (web_area, composer, send, before_press, receipt, admission) = loop {
            use muster_agent::native_send::Readiness;
            muster_agent::control_guard::check()?;
            if self.input_generation() != generation {
                return Err(Error::Conflict(
                    "local input changed; the draft was preserved, not sent".into(),
                ));
            }
            self.composer_question_guard(expected)?;
            // Re-read after a renderer wake-up, including a failed nested
            // read. This never returns to the draft write.
            let fresh = self
                .read_for_send(Stage::Echo, generation, || {
                    self.check_identity()?;
                    let fresh = self.fresh_surface()?;
                    let cached_echo = fresh
                        .composer
                        .as_ref()
                        .and_then(|node| node.string("AXValue"))
                        .as_deref()
                        .is_some_and(echoed_draft);
                    if !cached_echo && started.elapsed() < muster_agent::native_send::ECHO_DEADLINE
                    {
                        let queried = self.app.query_renderer(&fresh.web_area);
                        trace.record(format_args!("draft_renderer_query accepted={queried}"));
                        return self.fresh_surface();
                    }
                    Ok(fresh)
                })
                .await?;
            let current = fresh.composer.clone();
            if previous_composer.is_some() && previous_composer != current {
                composer_changes += 1;
            }
            previous_composer = current.clone();
            let value = current.as_ref().and_then(|node| node.string("AXValue"));
            let echoed = current
                .as_ref()
                .is_some_and(|c| verified_echo(c, value.as_deref()));
            if !echoed {
                let miss = if current.is_none() {
                    "no_composer"
                } else if value
                    .as_deref()
                    .is_some_and(|v| !v.trim().is_empty() && self.profile.is_empty(v))
                {
                    // The composer still reports its placeholder: the written
                    // text has not reached this AX read (not a different draft).
                    "placeholder"
                } else {
                    muster_agent::native_send::echo_mismatch(value.as_deref(), text)
                };
                if last_miss != Some(miss) {
                    last_miss = Some(miss);
                    trace.record(format_args!(
                        "echo_miss value={miss} value_chars={:?} text_chars={} composer_changes={composer_changes} elapsed_ms={}",
                        value.as_ref().map(|v| v.chars().count()),
                        text.chars().count(),
                        started.elapsed().as_millis()
                    ));
                }
            }
            // The surface scan already resolved all submit candidates in this
            // exact composer branch. Keep their count (including ambiguity)
            // and re-read enabled state without a second tree traversal.
            let buttons = &fresh.sends;
            let enabled = buttons.len() == 1 && buttons[0].bool("AXEnabled").unwrap_or(false);
            *self.surface.lock().unwrap() = fresh.clone();
            let state = readiness.observe(started.elapsed(), echoed, buttons.len(), enabled);
            if state != Readiness::Wait {
                fresh.record_controls(&trace);
                trace.record(format_args!("readiness={state:?} echoed={echoed} send_buttons={} enabled={enabled} elapsed_ms={}", buttons.len(), started.elapsed().as_millis()));
            }
            match state {
                Readiness::Ready => {
                    let current = current.ok_or_else(|| {
                        Error::Unavailable("The native prompt is not visible; not sent".into())
                    })?;
                    trace.stage("validate_before_send");
                    let send = &buttons[0];
                    muster_agent::native_navigation::check_generation(
                        generation,
                        self.input_generation(),
                    )?;
                    let before_press = find_controls(self.profile, &fresh.web_area);
                    if self.check_write_surface(&fresh.web_area, &current).is_ok()
                        && before_press.send.as_slice() == std::slice::from_ref(send)
                        && fresh.web_area.contains(send)
                        && verified_echo(&current, current.string("AXValue").as_deref())
                    {
                        // Until the final press, discard unarmed receipt baselines
                        // if the renderer changes its button during store reads.
                        trace.stage("prepare_receipt");
                        let receipt = (self.send_receipt_source)(text)?;
                        let admission = if self.profile.controls().queue.is_some() {
                            muster_agent::queue::Admission::new(
                                self.queue_source.clone(),
                                self.profile.app.provider,
                                text,
                            )
                            .ok()
                        } else {
                            None
                        };
                        self.composer_question_guard(expected)?;
                        let controls = self.profile.controls();
                        let button = names(send, send.role());
                        if controls.send.matches(&button)
                            && !controls.stop.matches(&button)
                            && send.bool("AXEnabled") == Some(true)
                        {
                            break (
                                fresh.web_area.clone(),
                                current,
                                send.clone(),
                                before_press,
                                receipt,
                                admission,
                            );
                        }
                    }
                    if ax_recovery::sending()
                        && self
                            .recover_view(Stage::Send, generation, buttons.len())
                            .await
                            .is_some()
                    {
                        readiness.recovered(started.elapsed());
                        continue;
                    }
                    return Err(Error::Conflict(
                        "draft or send control changed; not sent".into(),
                    ));
                }
                Readiness::Focus => {
                    let current = current.ok_or_else(|| {
                        Error::Unavailable("The native prompt is not visible; not sent".into())
                    })?;
                    trace.stage("wait_send_ready");
                    if let Err(error) = self.check_write_surface(&fresh.web_area, &current) {
                        if ax_recovery::sending()
                            && self
                                .recover_view(Stage::Focus, generation, 0)
                                .await
                                .is_some()
                        {
                            readiness.recovered(started.elapsed());
                            continue;
                        }
                        return Err(error);
                    }
                    muster_agent::control_guard::check()?;
                    if self.input_generation() != generation {
                        return Err(Error::Conflict(
                            "local input changed before focus; not sent".into(),
                        ));
                    }
                    let focus = current.set_bool("AXFocused", true);
                    readiness.focus_completed(started.elapsed());
                    trace.record(format_args!("focus_once_result={focus:?}"));
                    if focus.is_err()
                        && ax_recovery::sending()
                        && self
                            .recover_view(Stage::Focus, generation, 0)
                            .await
                            .is_some()
                    {
                        readiness.recovered(started.elapsed());
                    }
                }
                Readiness::Wait
                    if !sought_help
                        && ax_recovery::sending()
                        && started.elapsed() >= muster_agent::native_send::RECOVERY_AFTER =>
                {
                    sought_help = true;
                    let stage = if echoed { Stage::Send } else { Stage::Echo };
                    if self
                        .recover_view(stage, generation, buttons.len())
                        .await
                        .is_some()
                    {
                        readiness.recovered(started.elapsed());
                        continue;
                    }
                }
                Readiness::Wait => {}
                failure => {
                    let stage = if echoed { Stage::Send } else { Stage::Echo };
                    if self
                        .recover_view(stage, generation, buttons.len())
                        .await
                        .is_some()
                    {
                        // Re-read the existing echo. Never type the draft a second time.
                        readiness.recovered(started.elapsed());
                        continue;
                    }
                    let message = match failure {
                        Readiness::EchoTimeout => {
                            log::warn!(
                                "native_app send to {}: draft unconfirmed after {} ms (value={}, composer_changes={composer_changes}); not sent",
                                &self.session[..8.min(self.session.len())],
                                started.elapsed().as_millis(),
                                last_miss.unwrap_or("exact")
                            );
                            "the app did not confirm the draft; not sent".to_owned()
                        }
                        Readiness::SubmitTimeout => {
                            "send button readiness timed out; draft preserved, not sent".to_owned()
                        }
                        Readiness::DisabledButton => {
                            "the send button is disabled; draft preserved, not sent".to_owned()
                        }
                        _ => format!(
                            "expected one send button, found {}; draft preserved, not sent",
                            buttons.len()
                        ),
                    };
                    return Err(Error::Unavailable(message.into()));
                }
            }
            tokio::time::sleep(ECHO_POLL).await;
        };
        receipt.checkpoint()?;
        muster_agent::control_guard::check()?;
        if self.input_generation() != generation
            || required_generation.is_some_and(|g| g != generation)
        {
            return Err(Error::Conflict(
                "Local input changed before submit; not sent".into(),
            ));
        }
        let origin = muster_agent::unconfirmed::Origin::now("send");
        let token = origin.token();
        self.unconfirmed
            .arm(origin.clone(), Some(receipt), admission)?;
        trace.stage("send_press");
        muster_agent::control_guard::delivery_attempt();
        let front = super::events::foreground_owner();
        let pressed = send.press_timed();
        let press = pressed.status;
        trace.record(format_args!(
            "press_result={press:?} {} took_foreground={}",
            pressed.fields(),
            took_foreground(self.pid, front)
        ));
        let working_press = if press.is_ok()
            && working_view.as_ref() == Some(&web_area)
            && before_press.composer.as_slice() == std::slice::from_ref(&composer)
        {
            WorkingQueuePress::observed(
                self.profile,
                ComposerButton::Stop,
                before_press.composer_button,
            )
        } else {
            None
        };
        trace.stage("await_provider_receipt");
        let receipt_budget = muster_agent::control_guard::receipt_budget();
        let step = Step::new("provider send receipt", receipt_budget);
        loop {
            // The background poll may have read the evidence first: either
            // way only confirmation of this operation completes the send.
            if self.unconfirmed.confirmed_operation(&token) {
                break;
            }
            if step.expired() {
                log::warn!(
                    "native_app send to {}: receipt pending after {} ms; later writes refused until evidence arrives",
                    &self.session[..8.min(self.session.len())],
                    receipt_budget.as_millis()
                );
                self.unconfirmed.reconcile();
                if self.unconfirmed.confirmed_operation(&token) {
                    break;
                }
                if ax_recovery::request(self.profile.provider(), &self.session, Stage::Receipt, 0)
                    .await
                    == Some(Tool::Verify)
                {
                    self.unconfirmed.reconcile();
                    if self.unconfirmed.confirmed_operation(&token) {
                        break;
                    }
                }
                return Err(Error::UnknownOutcome("Waiting for the provider's send receipt; delivery is unconfirmed, do not resend".into()));
            }
            if let Some(working) = &working_press
                && step.check().is_ok()
                && self.input_generation() == generation
            {
                let observed = find_controls_with_budget(
                    self.profile,
                    &web_area,
                    step.remaining().min(ax::WALK_BUDGET),
                );
                if let [editor] = observed.composer.as_slice()
                    && observed.composer_button == ComposerButton::Stop
                    && self.check_write_surface(&web_area, editor).is_ok()
                    && working.accepted(
                        observed.composer_button,
                        editor.string("AXValue").as_deref(),
                    )
                    && self.input_generation() == generation
                    && step.check().is_ok()
                    && self.unconfirmed.confirm_working_queue(&origin)
                {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        log::info!(
            "native_app send to {}: sent",
            &self.session[..8.min(self.session.len())]
        );
        {
            let mut shared = self.shared.lock().unwrap();
            shared.state = SessionState::Running;
        }
        let _ = self
            .events
            .send((
                self.session.clone(),
                ControllerEvent::State(SessionState::Running),
            ))
            .await;
        trace.finish();
        Ok(())
    }
}

#[async_trait]
impl Controller for NativeAppController {
    async fn organize(&self, plan: &muster_agent::organization::Plan) -> Result<(), Error> {
        self.session_organize(plan).await
    }
    fn inspection_window(&self) -> Option<muster_agent::native_navigation::restore::WindowHint> {
        let surface = self.surface.lock().unwrap();
        Some(Arc::new((surface.root.clone(), surface.web_area.clone())))
    }
    async fn native_surface_ready(&self) -> Result<bool, Error> {
        muster_agent::control_guard::check()?;
        if !ax::trusted()
            || screen_locked()
            || codesign::process_start(self.pid) != Some(self.start)
        {
            return Ok(false);
        }
        let generation = self.input_generation();
        // The service asks this repeatedly: its next question is the
        // further look.
        let fresh = self.operation_root().and_then(|root| {
            find_surface_traced(
                self.profile,
                &root,
                &self.session,
                &self.resolver,
                None,
                Look::Poll,
            )
        });
        let fresh = match fresh {
            Ok(surface)
                if surface.composer.is_some()
                    || muster_agent::native_navigation::restore::Navigation::inspection()
                        .is_some() =>
            {
                surface
            }
            Ok(_) | Err(Error::NotFound(_)) => return Ok(false),
            Err(error @ Error::Unavailable(_)) if ax_recovery::sending() => {
                // A stale retained controller used to fail preparation before
                // selection could consult the agent.
                self.recover_view(Stage::Frame, generation, 0)
                    .await
                    .ok_or(error)?;
                return Ok(self.surface.lock().unwrap().composer.is_some());
            }
            Err(error) => return Err(error),
        };
        muster_agent::control_guard::check()?;
        if generation != self.input_generation()
            || screen_locked()
            || codesign::process_start(self.pid) != Some(self.start)
        {
            return Ok(false);
        }
        *self.surface.lock().unwrap() = fresh;
        Ok(true)
    }

    fn kind(&self) -> ControllerKind {
        ControllerKind::NativeApp
    }
    fn reports_delivery(&self) -> bool {
        true
    }
    fn session_id(&self) -> String {
        self.session.clone()
    }
    fn state(&self) -> SessionState {
        self.shared.lock().unwrap().state
    }
    fn process_identity(&self) -> ProcessIdentity {
        ProcessIdentity {
            pid: self.pid,
            start: self.start,
        }
    }
    fn process_state(&self) -> ProcessState {
        self.process_identity()
            .observe(codesign::observe_process_start(self.pid).map_err(|_| ()))
    }
    fn pending(&self) -> Vec<PendingInteraction> {
        let shared = self.shared.lock().unwrap();
        shared
            .interaction
            .iter()
            .chain(&shared.additional)
            .cloned()
            .collect()
    }

    fn confirm_delivered(
        &self,
        operation: &str,
        persist: &muster_agent::control_guard::Confirmation,
    ) -> Result<(), Error> {
        self.unconfirmed.user_confirm(operation, persist)
    }

    fn release_unconfirmed(&self, operation: &str) -> Result<(), Error> {
        self.unconfirmed.release(operation)
    }

    async fn model_options(
        &self,
        set: Option<(&str, &str)>,
    ) -> Result<muster_proto::v1::AgentChatOptions, Error> {
        self.session_options(set).await
    }

    async fn send(&self, text: &str) -> Result<(), Error> {
        self.send_prompt(text, None, Draft::Replace).await
    }

    async fn compact(&self) -> Result<(), Error> {
        if !muster_agent::idle_compact::typed_command(self.profile.app.provider) {
            return Err(Error::Unavailable(
                "This app runs /compact only from its prompt's command menu; nothing was sent"
                    .into(),
            ));
        }
        self.send_prompt(muster_agent::idle_compact::COMMAND, None, Draft::Keep)
            .await
    }

    async fn complete(&self) -> Result<String, Error> {
        if !matches!(self.profile.app.provider, "claude" | "codex") {
            return Err(Error::Unavailable(
                "Native Tab suggestions are only available for Claude and Codex".into(),
            ));
        }
        let _write = self
            .write
            .try_lock()
            .map_err(|_| Error::Conflict("Another native operation is in progress".into()))?;
        self.unconfirmed.admit()?;
        let generation = self.input_generation();
        let locate = || -> Result<Element, Error> {
            muster_agent::control_guard::check()?;
            self.composer_question_guard(None)?;
            if self.input_generation() != generation {
                return Err(Error::Conflict(
                    "Local input changed during completion; draft preserved".into(),
                ));
            }
            let fresh = self.fresh_surface()?;
            let composer = fresh
                .composer
                .clone()
                .ok_or_else(|| Error::Unavailable("The native prompt is not visible".into()))?;
            self.check_write_surface(&fresh.web_area, &composer)?;
            *self.surface.lock().unwrap() = fresh;
            Ok(composer)
        };
        let composer = locate()?;
        let original = composer.string("AXValue");
        let controls = find_controls(self.profile, &self.surface.lock().unwrap().web_area);
        if let Some(stop) = controls.stop {
            return Err(Error::Unavailable(
                format!(
                    "The native control scan was incomplete ({}); no Tab sent",
                    stop.describe()
                )
                .into(),
            ));
        }
        let buttons = controls.send;
        let may_submit = buttons
            .iter()
            .any(|button| button.bool("AXEnabled") != Some(false));
        let original = muster_agent::native_send::completion_baseline(
            original.as_deref(),
            self.profile.controls().placeholders,
            may_submit,
        )?
        .to_owned();
        composer.set_bool("AXFocused", true).map_err(|e| {
            Error::Unavailable(format!("Cannot focus the native prompt ({e})").into())
        })?;
        let focused = locate()?;
        if self.app.element("AXFocusedWindow").as_ref() != Some(&self.operation_root()?)
            || self.app.element("AXFocusedUIElement").as_ref() != Some(&focused)
            || focused.bool("AXFocused") != Some(true)
            || focused.string("AXValue").as_deref() != Some(original.as_str())
        {
            return Err(Error::Conflict(
                "The native draft or focus changed; no Tab sent".into(),
            ));
        }
        if self.input_generation() != generation || modifiers_held() {
            return Err(Error::Conflict(
                "Local input changed or a modifier key is held; no Tab sent".into(),
            ));
        }
        super::app_keys::send(&self.app, muster_agent::native_key::Key::Tab)
            .map_err(|e| e.error(format!("Native Tab failed ({e})")))?;
        let started = std::time::Instant::now();
        loop {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let current = locate()?;
            let value = current.string("AXValue").ok_or_else(|| {
                Error::Unavailable("Cannot read the completed native draft".into())
            })?;
            if value != original && !self.profile.is_empty(&value) {
                // Compare immediately before restoration; never overwrite a
                // person's edits or another editor after a view transition.
                muster_agent::control_guard::check()?;
                if self.input_generation() != generation
                    || current.string("AXValue").as_deref() != Some(value.as_str())
                {
                    return Err(Error::Conflict(
                        "Native draft changed; completion left untouched".into(),
                    ));
                }
                draft(self.profile, &current, "").map_err(|e| {
                    Error::Unavailable(format!(
                        "Cannot restore empty draft ({e}); check the desktop app before retrying"
                    ).into())
                })?;
                self.app
                    .query_renderer(&self.surface.lock().unwrap().web_area);
                let cleanup = std::time::Instant::now();
                loop {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    if locate()?
                        .string("AXValue")
                        .is_some_and(|v| self.profile.is_empty(&v))
                    {
                        return Ok(value.trim().to_owned());
                    }
                    if cleanup.elapsed() >= Duration::from_secs(1) {
                        return Err(Error::Unavailable("Empty draft restoration was not confirmed; check the desktop app before retrying".into()));
                    }
                }
            }
            if started.elapsed() >= Duration::from_secs(1) {
                return Ok(String::new());
            }
            self.app
                .query_renderer(&self.surface.lock().unwrap().web_area);
        }
    }

    async fn respond(&self, interaction: &str, option: &str, _answer: &str) -> Result<(), Error> {
        let _write = self
            .write
            .try_lock()
            .map_err(|_| Error::Conflict("Another native operation is in progress".into()))?;
        self.check_identity()?;
        let generation = self.input_generation();
        // Refresh request content and native controls before accepting an old
        // interaction ID. Identical labels on a later command are not consent.
        if !self.profile.controls().permission_card_prefixes.is_empty() {
            self.app
                .query_renderer(&self.surface.lock().unwrap().web_area);
        }
        if !self.observe().await
            && (self
                .recover_view(Stage::Approval, generation, 0)
                .await
                .is_none()
                || !self.observe().await)
        {
            return Err(Error::Unavailable(
                "Cannot refresh the permission card; no press sent".into(),
            ));
        }
        let target = {
            let shared = self.shared.lock().unwrap();
            match &shared.interaction {
                Some(i) if i.id == interaction => {}
                _ => return Err(Error::NotFound(format!("interaction {interaction}").into())),
            }
            shared
                .options
                .iter()
                .find(|(title, _)| title == option)
                .map(|(_, el)| el.clone())
                .ok_or_else(|| Error::Invalid(format!("option {option:?} is not offered").into()))?
        };
        self.check_identity()?;
        let web_area = self.surface.lock().unwrap().web_area.clone();
        let button = match target {
            ApprovalTarget::Button(button) if self.profile.controls().approve.matches(&button) => {
                button
            }
            ApprovalTarget::Once { trigger, .. } => {
                self.once_button(interaction, &web_area, &trigger, generation)
                    .await?
            }
            _ => {
                return Err(Error::Unavailable(
                    "Approval control changed; no press sent".into(),
                ));
            }
        };
        if button.bool("AXEnabled") != Some(true)
            || names(&button, button.role()).label() != option
            || !approval_in_scope(self.profile, &web_area, &button)
            || self.input_generation() != generation
        {
            return Err(Error::Unavailable(
                "Approval control changed or left the conversation; no press sent".into(),
            ));
        }
        let before = self.card_look(interaction, true);
        let mut trace = Trace::new("respond", self.profile.app.provider, &self.session);
        trace.stage("approval_press");
        muster_agent::control_guard::check()?;
        muster_agent::control_guard::delivery_attempt();
        let front = super::events::foreground_owner();
        let pressed = button.press_timed();
        trace.record(format_args!("{}", pressed.fields()));
        // AX can report an error after delivering a press: only a status
        // that reached no control is "not sent" (ADR 0006).
        if let Some(failure) = pressed.failure("approval_press") {
            log::info!("{}", failure.line(&Default::default()));
            let code = failure.code.unwrap_or_default();
            return Err(failure.into_error(if failure.class == Class::UnknownOutcome {
                format!(
                    "The approval press reported an error ({code}) and may still have been delivered; check the app before retrying"
                )
            } else {
                format!("The approval control refused the press ({code}); no press was delivered")
            }));
        }
        // The card has no provider receipt: read again until it leaves or
        // changes, and never press again.
        trace.stage("settle");
        let mut settle = settle::Settle::new(settle::Expect::CardResolved, before);
        let started = std::time::Instant::now();
        let mut next = settle.start();
        let outcome = loop {
            match next {
                settle::Next::Done(outcome) => break outcome,
                settle::Next::Read(wait) => {
                    tokio::time::sleep(wait).await;
                    let complete = self.observe().await;
                    next = settle.observe(started.elapsed(), self.card_look(interaction, complete));
                }
            }
        };
        trace.record(format_args!(
            "settle={} settle_ms={} took_foreground={}",
            outcome.name(),
            started.elapsed().as_millis(),
            took_foreground(self.pid, front)
        ));
        if outcome == settle::Outcome::SuspectedNoop {
            return Err(failure::unknown_outcome(
                "The approval was pressed but its card still shows the same options; check the app before answering again",
            ));
        }
        trace.finish();
        Ok(())
    }

    async fn refresh_interactions(&self) -> Result<(), Error> {
        self.check_identity()?;
        if screen_locked() {
            return Err(Error::Unavailable(
                "Interaction observation needs a protected unlocked console".into(),
            ));
        }
        self.app
            .query_renderer(&self.surface.lock().unwrap().web_area);
        if !self.observe().await {
            return Err(Error::Unavailable(
                "The permission-card observation was incomplete".into(),
            ));
        }
        Ok(())
    }

    fn question_diagnostic(&self) -> Result<String, Error> {
        if self.profile.controls().questions.is_none() {
            return self.surface_diagnostic();
        }
        // With no card waiting there is no form to read, but the composer and
        // send controls this session would drive are what the operator is
        // after. Report them instead of only "no pending native question".
        match self.inspect_question_form() {
            Err(Error::NotFound(_)) => self.surface_diagnostic(),
            other => other,
        }
    }

    async fn answer_questions(
        &self,
        interaction: &str,
        answers: &[muster_proto::v1::QuestionAnswer],
    ) -> Result<(), Error> {
        if let Some(pending) = (self.question_source)().and_then(|s| s.find(interaction).cloned()) {
            let plans = muster_agent::questions::validate(&pending, answers)?;
            if muster_agent::claude_cards::uses_composer(&pending)
                && plans.len() == 1
                && !plans[0].text.is_empty()
            {
                return self
                    .send_prompt(&plans[0].text, Some(&pending), Draft::Replace)
                    .await;
            }
        }
        let _write = self
            .write
            .try_lock()
            .map_err(|_| Error::Conflict("Another native operation is in progress".into()))?;
        use std::sync::atomic::Ordering;
        let writes = self.question_writes.load(Ordering::SeqCst);
        // Each question/control wait has its own deadline. A whole-form
        // timer would charge later questions for earlier pages. The live
        // Locked Use guard and OS IPC/walk bounds still apply throughout.
        let result = self.answer_form(interaction, answers).await;
        if result.is_err()
            && (self.question_source)().is_some_and(|s| s.resolved.contains(interaction))
        {
            self.observe().await;
            return Ok(());
        }
        // A failure after any question press or text write may follow a
        // delivered answer. Only a failure before the first one is "not sent".
        match result {
            Err(error)
                if !matches!(error, Error::UnknownOutcome(_))
                    && self.question_writes.load(Ordering::SeqCst) != writes =>
            {
                Err(failure::unknown_outcome(format!(
                    "{error}; question actions were already performed, so the answer may have been submitted. Check the native conversation before retrying"
                )))
            }
            result => result,
        }
    }

    async fn queued_action(
        &self,
        interaction: &str,
        action: muster_agent::queue::Action,
    ) -> Result<(), Error> {
        self.queued_message_action(&self.queue_source, interaction, action)
            .await
    }

    async fn interrupt(&self) -> Result<(), Error> {
        let _write = self
            .write
            .try_lock()
            .map_err(|_| Error::Conflict("Another native operation is in progress".into()))?;
        let generation = self.input_generation();
        let locate = || {
            self.check_identity()?;
            let web_area = self.surface.lock().unwrap().web_area.clone();
            let mut stop = None;
            web_area.walk(|node| {
                if self.profile.controls().stop.matches(node) {
                    stop = Some(node.clone());
                    return false;
                }
                true
            });
            Ok::<_, Error>((web_area, stop))
        };
        let first = locate();
        let (web_area, stop) = if !matches!(first, Ok((_, Some(_))))
            && self
                .recover_view(Stage::Stop, generation, 0)
                .await
                .is_some()
        {
            locate()?
        } else {
            first?
        };
        let Some(stop) = stop else {
            let mut draft = false;
            web_area.walk(|node| {
                let role = node.role();
                draft = role == "AXTextArea" && holds_draft(self.profile, node, role);
                !draft
            });
            return Err(Error::Conflict(if draft {
                "The composer on the Mac holds an unsent draft, which hides Stop; clear it there to interrupt".into()
            } else {
                "no turn is running".into()
            }));
        };
        // The composer's state from a capture, as the settle compares it
        // after the press (ADR 0006). A capture that does not show this
        // Stop as the composer's button leaves the press unjudged.
        let before = self.stop_look(&web_area, STOP_LOOK_BUDGET);
        let mut trace = Trace::new("interrupt", self.profile.app.provider, &self.session);
        trace.stage("stop_press");
        muster_agent::native_navigation::check_generation(generation, self.input_generation())?;
        muster_agent::control_guard::check()?;
        muster_agent::control_guard::delivery_attempt();
        let front = super::events::foreground_owner();
        let pressed = stop.press_timed();
        trace.record(format_args!("{}", pressed.fields()));
        // A Stop that errored may still have fired: the ledger must keep
        // it undecided, never "not sent" (ADR 0006).
        if let Some(failure) = pressed.failure("stop_press") {
            log::info!("{}", failure.line(&Default::default()));
            let code = failure.code.unwrap_or_default();
            return Err(failure.into_error(if failure.class == Class::UnknownOutcome {
                format!(
                    "Stop reported status {code} after {} ms and may have taken effect; check the app before pressing it again",
                    pressed.elapsed.as_millis()
                )
            } else {
                format!("Stop refused the press ({code}); nothing was pressed")
            }));
        }
        trace.stage("settle");
        let mut settle = settle::Settle::new(settle::Expect::StopGone, before);
        let started = std::time::Instant::now();
        let mut next = settle.start();
        let outcome = loop {
            match next {
                settle::Next::Done(outcome) => break outcome,
                settle::Next::Read(wait) => {
                    tokio::time::sleep(wait).await;
                    let look = self.stop_look(&web_area, STOP_LOOK_BUDGET);
                    next = settle.observe(started.elapsed(), look);
                }
            }
        };
        trace.record(format_args!(
            "settle={} settle_ms={} took_foreground={}",
            outcome.name(),
            started.elapsed().as_millis(),
            took_foreground(self.pid, front)
        ));
        if outcome == settle::Outcome::SuspectedNoop {
            return Err(failure::unknown_outcome(
                "Stop was pressed but the turn still shows running; check the app before pressing it again",
            ));
        }
        trace.finish();
        Ok(())
    }

    async fn stop(&self) {}
}

fn screen_locked() -> bool {
    super::lock::session_state().is_some_and(|s| s.screen_locked || !s.login_done)
}

/// The budget of one controls capture a Stop settle reads: the controls
/// plan keeps the transcript as one node, so a capture is short, but an
/// incomplete one proves nothing (ADR 0006).
const STOP_LOOK_BUDGET: Duration = Duration::from_millis(600);

/// Whether the daemon may drive `pid` as `profile`'s app (ADR 0006): the
/// settled Accessibility trust, explained by the lock first when it says
/// no, then the code signature. Blocking: an untrusted reading is read
/// again for up to 1.5 s.
fn admission(profile: &'static AppProfile, pid: u32) -> Result<(), Error> {
    use muster_agent::ax_engine::trust::Refusal;
    let trusted = ax::trusted_settled();
    let locked = !trusted && screen_locked();
    let signed = !trusted || codesign::process_satisfies(pid, &profile.app.requirement());
    match Refusal::of(trusted, locked, signed) {
        Some(refusal) => Err(refusal.into_error(profile.app.provider)),
        None => Ok(()),
    }
}

/// `1` when the target `pid` is in front now and `before` was another
/// app: the delivering step brought it forward (ADR 0006). Content-free.
fn took_foreground(pid: u32, before: muster_agent::local_input::Owner) -> u8 {
    use muster_agent::local_input::Owner;
    let target = Owner::Process(pid);
    u8::from(before != target && super::events::foreground_owner() == target)
}

#[path = "native_questions.rs"]
mod question_forms;

#[cfg(test)]
mod inspection_tests {
    use super::*;
    use muster_agent::local_input::Owner;

    /// Inspect one known sidebar row without selecting it or changing focus.
    #[test]
    #[ignore = "needs an unlocked Mac, a running provider and a named sidebar fixture"]
    fn single_window_sidebar_on_device() {
        let provider = std::env::var("MUSTER_WINDOW_TEST_PROVIDER").unwrap();
        let session = std::env::var("MUSTER_WINDOW_TEST_SESSION").unwrap();
        let title = std::env::var("MUSTER_WINDOW_TEST_TITLE").unwrap();
        let profile = profiles()
            .into_iter()
            .find(|p| p.provider() == provider)
            .unwrap();
        assert!(profile.controls().bound_window);
        let pids = app_pids(profile);
        let [pid] = pids.as_slice() else {
            panic!("need one signed provider")
        };
        let app = Element::application(*pid);
        app.enable_manual_accessibility();
        let selected = super::super::session_window::root(&app).unwrap();
        let windows = app
            .attribute("AXWindows")
            .map(|v| Element::elements_of(&v))
            .unwrap();
        let resolver: Resolver = if provider == "claude" {
            claude_resolver()
        } else {
            Arc::new(|key| {
                key.url
                    .as_deref()
                    .and_then(muster_agent::native_sidebar::codex_thread_id)
            })
        };
        let trace = Trace::new("single_window_test", &provider, &session);
        let scan = scan_sidebar(
            profile,
            &selected,
            &session,
            &title,
            true,
            None,
            &resolver,
            &trace,
            provider == "claude",
        );
        eprintln!(
            "provider={provider} listed_windows={} selected_index={:?} sidebars={} matches={} complete={}",
            windows.len(),
            windows.iter().position(|w| w == &selected),
            scan.navigation,
            scan.candidates.len(),
            scan.complete
        );
        assert!(scan.complete && scan.navigation == 1 && scan.candidates.len() == 1);
        assert!(selected.contains(&scan.candidates[0]));
        assert!(super::super::session_window::root(&app).unwrap() == selected);
    }

    /// Read the recorded disclosure state without changing any AX attribute or
    /// pressing a control. The operator supplies the child CLI ID and the state.
    #[test]
    #[ignore = "requires an unlocked Mac and a nested session in its provider's only session window"]
    fn nested_session_disclosure_on_device() {
        use super::super::session_window;
        use muster_agent::ax_engine::sidebar::nested::State;
        use muster_agent::model::Provider;

        let provider = std::env::var("MUSTER_WINDOW_TEST_PROVIDER").expect("stage=provider_env");
        let child = std::env::var("MUSTER_WINDOW_TEST_SESSION").expect("stage=child_env");
        let expected = std::env::var("MUSTER_WINDOW_TEST_DISCLOSURE").expect("stage=state_env");
        assert!(
            matches!(expected.as_str(), "collapsed" | "expanded"),
            "stage=expected_state"
        );
        let source = Provider::parse(&provider).expect("stage=profile");
        let profile = source.profile();
        assert!(
            profile.controls().bound_window
                && profile
                    .controls()
                    .in_window()
                    .and_then(|rule| rule.disclosure)
                    .is_some(),
            "stage=disclosure_profile"
        );
        let target = source
            .nested_session(&child)
            .expect("stage=registry_relationship");
        assert!(ax::trusted(), "stage=ax_permission");
        let pids = app_pids(profile);
        let [pid] = pids.as_slice() else {
            panic!("stage=provider_process matches={}", pids.len());
        };
        assert!(
            codesign::process_satisfies(*pid, &profile.app.requirement()),
            "stage=signature"
        );
        let app = Element::application(*pid);
        let window = session_window::root(&app).expect("stage=window_selection");
        assert!(session_window::sole(&app, &window), "stage=sole_window");
        let mut evidence = muster_agent::ax_engine::sidebar::nested::Evidence::default();
        let found = nested_controls(profile, &window, &target, ax::WALK_BUDGET, &mut evidence);
        eprintln!("nested {evidence:?}");
        let found = found.expect("stage=nested_controls");
        let (state, toggle, row) = match found {
            State::Collapsed(toggle) => ("collapsed", toggle, None),
            State::Expanded(toggle, row) => ("expanded", toggle, row),
        };
        eprintln!(
            "state={state} toggles=1 children={}",
            usize::from(row.is_some())
        );
        assert_eq!(state, expected, "stage=disclosure_state");
        check_toggle(&window, &toggle).expect("stage=live_toggle");
        if state == "expanded" {
            assert!(
                row.is_some_and(|child| window.contains(&child)),
                "stage=unique_child"
            );
        }
        assert!(session_window::sole(&app, &window), "stage=window_recheck");
    }

    /// Discovers the sessions an app shows as the scan tick does, then
    /// names them once more with the walk discovery made before (every
    /// node, one request each) and compares. Presses nothing, writes
    /// nothing, moves no focus. Prints counts and times.
    #[test]
    #[ignore = "needs an unlocked Mac and a running provider"]
    fn discovery_on_device() {
        let provider = std::env::var("MUSTER_DISCOVER_TEST_PROVIDER").unwrap();
        // For an app whose web area names its conversation by title only:
        // the displayed session and its title.
        let session = std::env::var("MUSTER_DISCOVER_TEST_SESSION").ok();
        let title = std::env::var("MUSTER_DISCOVER_TEST_TITLE").ok();
        let profile = profiles()
            .into_iter()
            .find(|p| p.provider() == provider)
            .unwrap();
        let pids = app_pids(profile);
        let [pid] = pids.as_slice() else {
            panic!("need one signed provider")
        };
        let resolver: Resolver = if provider == "claude" {
            claude_resolver()
        } else {
            Arc::new(move |key| {
                key.url
                    .as_deref()
                    .and_then(muster_agent::native_sidebar::codex_thread_id)
                    .or_else(|| {
                        (title.is_some() && key.title == title)
                            .then(|| session.clone())
                            .flatten()
                    })
            })
        };
        // The first look pays for what the later ones find ready. Each
        // part is done once by hand first, so the line says where the
        // time of a process's first look goes; the second look is a
        // tick's cost.
        let timed = |work: &mut dyn FnMut()| {
            let started = std::time::Instant::now();
            work();
            started.elapsed().as_millis()
        };
        // An id no conversation has: the lookup reads the whole registry.
        let registry = timed(&mut || {
            if provider == "claude" {
                let _ = cli_session_for("local_00000000-0000-4000-8000-000000000000");
            }
        });
        let app = Element::application(*pid);
        let activation = timed(&mut || app.enable_manual_accessibility());
        let mut root = None;
        let window = timed(&mut || {
            root = super::super::session_window::for_profile(&app, profile.controls()).ok();
        });
        let root = root.unwrap();
        let started = std::time::Instant::now();
        let first = discover(profile, *pid, &resolver);
        let cold = started.elapsed();
        eprintln!(
            "provider={provider} first=(registry {registry} ms, activation {activation} ms, window {window} ms)"
        );

        let (mut walked, mut areas) = (Vec::new(), 0usize);
        let (nodes, stop, old) = root.walk_report(|node| {
            if node.role() == "AXWebArea" {
                areas += 1;
                walked.extend(resolver(&WebAreaKey::of(node)));
            }
            true
        });

        let started = std::time::Instant::now();
        let found = discover(profile, *pid, &resolver);
        let warm = started.elapsed();
        eprintln!(
            "provider={provider} discover=(sessions={}, after the parts {} ms, again {} ms) walk=(sessions={} web_areas={areas} nodes={nodes} {stop}, {old} ms)",
            found.len(),
            cold.as_millis(),
            warm.as_millis(),
            walked.len()
        );
        // The walk names a session once per web area that shows it; the
        // discovery names it once.
        assert_eq!(first, found);
        assert!(found.iter().all(|session| walked.contains(session)));
        assert!(walked.iter().all(|session| found.contains(session)));
        assert!(!found.is_empty(), "no session is shown; nothing compared");
    }

    /// The web areas a navigation asks to refresh: the frame capture
    /// against the walk made before (one request per node, breadth
    /// first). Read-only; no renderer is queried. Prints counts and times.
    #[test]
    #[ignore = "needs an unlocked Mac and a running provider"]
    fn outer_web_areas_on_device() {
        use muster_agent::ax_engine::host::{AxHost, Reading};
        let provider = std::env::var("MUSTER_DISCOVER_TEST_PROVIDER").unwrap();
        let profile = profiles()
            .into_iter()
            .find(|p| p.provider() == provider)
            .unwrap();
        let pids = app_pids(profile);
        let [pid] = pids.as_slice() else {
            panic!("need one signed provider")
        };
        let app = Element::application(*pid);
        app.enable_manual_accessibility();
        let root = super::super::session_window::for_profile(&app, profile.controls()).unwrap();
        let mut walked = Vec::new();
        let (nodes, stop, old) = root.walk_pruned(|node| {
            if node.role() == "AXWebArea" {
                walked.push(node.clone());
                return ax::Visit::Skip;
            }
            ax::Visit::Descend
        });
        let mut host = super::super::ax_capture::LiveHost::new(root.clone());
        let capture = host
            .capture(
                None,
                Reading::Frame,
                ax::WALK_BUDGET,
                &mut muster_agent::ax_engine::plan::outer_web_areas(),
            )
            .unwrap();
        let captured: Vec<Element> = (0..capture.tree.nodes.len())
            .filter(|&index| capture.tree.nodes[index].role == "AXWebArea")
            .filter_map(|index| host.element(capture.node_ref(index)?).cloned())
            .collect();
        eprintln!(
            "provider={provider} capture=(web_areas={} nodes={} complete={}, {} ms) walk=(web_areas={} nodes={nodes} {stop}, {old} ms)",
            captured.len(),
            capture.tree.nodes.len(),
            capture.complete(),
            host.elapsed_of(&capture).as_millis(),
            walked.len()
        );
        assert!(capture.complete() && stop == "complete");
        assert_eq!(captured.len(), walked.len());
        assert!(captured.iter().all(|area| walked.contains(area)));
        assert!(!captured.is_empty());
    }

    /// Looks at the session list as a navigation does, then reads it once
    /// more capture by capture and compares what the two found. Presses
    /// nothing, writes nothing, moves no focus. Prints counts and times.
    #[test]
    #[ignore = "needs an unlocked Mac and a running provider"]
    fn session_list_look_on_device() {
        use muster_agent::ax_engine::capture::Descent;
        use muster_agent::ax_engine::host::{AxHost, Reading};
        use muster_agent::ax_engine::sidebar;
        use muster_agent::desktop_chat::{AxNode, AxTree};
        use muster_agent::profile::SessionList;

        let provider = std::env::var("MUSTER_SIDEBAR_TEST_PROVIDER").unwrap();
        let session = std::env::var("MUSTER_SIDEBAR_TEST_SESSION").unwrap();
        // Without a title a row is matched by its id only.
        let title = std::env::var("MUSTER_SIDEBAR_TEST_TITLE").unwrap_or_default();
        // "1": the look a background navigation makes. An app whose
        // profile binds an operation to a window is looked at that way
        // with or without it.
        let background = std::env::var("MUSTER_SIDEBAR_TEST_BACKGROUND").as_deref() == Ok("1");
        let profile = profiles()
            .into_iter()
            .find(|p| p.provider() == provider)
            .unwrap();
        let pids = app_pids(profile);
        let [pid] = pids.as_slice() else {
            panic!("need one signed provider")
        };
        let app = Element::application(*pid);
        app.enable_manual_accessibility();
        let root = super::super::session_window::for_profile(&app, profile.controls()).unwrap();
        let resolver: Resolver = if provider == "claude" {
            claude_resolver()
        } else {
            Arc::new(|key| {
                key.url
                    .as_deref()
                    .and_then(muster_agent::native_sidebar::codex_thread_id)
            })
        };
        // As production does (`sidebar_only`): a look rooted at the window
        // an operation is bound to reads that window only.
        let one_window = background || root != app;
        let unique = !title.is_empty();
        let short = &session[..8.min(session.len())];

        let workspace = (provider == "claude")
            .then(|| {
                let root = muster_agent::claude::desktop_registry()?;
                let (registered, unique, workspace) =
                    muster_agent::claude::desktop_navigation_title(&root, &session)?;
                workspace.filter(|_| unique && registered == title)
            })
            .flatten();
        let trace = Trace::new("sidebar_test", &provider, &session);
        let started = std::time::Instant::now();
        let scan = scan_sidebar(
            profile,
            &root,
            &session,
            &title,
            unique,
            workspace.as_deref(),
            &resolver,
            &trace,
            one_window,
        );
        eprintln!(
            "provider={provider} session={short} list=(passes={} areas={} rows={} candidates={} more={} complete={} asked={}, {} ms)",
            scan.passes,
            scan.navigation,
            scan.rows,
            scan.candidates.len(),
            scan.more.is_some(),
            scan.complete,
            scan.asked,
            started.elapsed().as_millis()
        );

        // The same look, one capture at a time.
        let controls = profile.controls();
        let outside_main = matches!(
            controls.sessions,
            SessionList::Sidebar {
                outside_main: true,
                ..
            }
        );
        let resolve = |node: &AxNode| -> Option<String> {
            let part = |text: &String| (!text.is_empty()).then(|| text.clone());
            resolver(&WebAreaKey {
                url: part(&node.url),
                title: part(&node.title),
            })
        };
        let by_url = |raw: &str| -> Option<String> {
            if provider == "codex" {
                muster_agent::native_sidebar::codex_thread_id(raw)
            } else {
                resolver(&WebAreaKey {
                    url: Some(raw.to_owned()),
                    title: None,
                })
            }
        };
        let query = sidebar::Query {
            session: &session,
            title: &title,
            title_is_unique: unique,
            workspace: workspace.as_deref(),
            exact_navigation: profile.requires_exact_navigation(),
        };
        let mut host = super::super::ax_capture::LiveHost::new(root.clone());
        let (mut areas, mut rows, mut more, mut complete, mut chat) = (0, 0, false, true, false);
        let mut found_rows: Vec<Element> = Vec::new();
        for skip_main in [outside_main, false] {
            let mut plan = sidebar::Shell::new(
                sidebar::Rules {
                    controls,
                    one_window,
                    skip_main,
                },
                &resolve,
            );
            let shell = host
                .capture(
                    None,
                    Reading::Shell,
                    ax::WALK_BUDGET,
                    &mut |tree: &AxTree, index: usize| plan.descent(tree, index),
                )
                .unwrap();
            areas = plan.navigation.len();
            complete = shell.complete();
            for &at in &plan.navigation {
                let in_chat = one_window
                    && controls.in_window().is_some()
                    && sidebar::in_chat_page(&shell.tree, at);
                chat |= in_chat;
                let area = host
                    .capture(
                        shell.node_ref(at),
                        Reading::List,
                        ax::WALK_BUDGET,
                        &mut |_: &AxTree, _: usize| Descent::Enter,
                    )
                    .unwrap();
                let found = sidebar::rows(controls, &area, in_chat, &query, &by_url);
                rows += found.rows;
                complete &= area.complete();
                let pressable = |index: &usize| {
                    area.node_ref(*index)
                        .and_then(|node| host.element(node))
                        .filter(|element| element.has_action("AXPress"))
                        .cloned()
                };
                more |= found.more.iter().any(|index| pressable(index).is_some());
                for row in found.candidates.iter().filter_map(pressable) {
                    if !found_rows.contains(&row) {
                        found_rows.push(row);
                    }
                }
                host.release(&area);
            }
            if !(skip_main && areas == 0) {
                break;
            }
        }
        eprintln!(
            "provider={provider} session={short} by_hand=(areas={areas} rows={rows} candidates={} more={more} complete={complete} chat={chat})",
            found_rows.len()
        );
        assert_eq!(scan.navigation, areas);
        assert_eq!(scan.complete, complete);
        if chat {
            // A Chat page lists no session of Code.
            assert!(scan.candidates.is_empty() && scan.rows == 0);
        } else {
            // The list may gain a row between two looks; its matches and
            // its "more" control do not change by themselves.
            assert_eq!(scan.candidates.len(), found_rows.len());
            assert!(scan.candidates.iter().all(|row| found_rows.contains(row)));
            assert_eq!(scan.more.is_some(), more);
        }
    }

    fn surface_test_resolver(provider: &str, session: &str, title: Option<String>) -> Resolver {
        if provider == "claude" {
            claude_resolver()
        } else {
            let id = session.to_owned();
            Arc::new(move |key| {
                key.url
                    .as_deref()
                    .and_then(muster_agent::native_sidebar::codex_thread_id)
                    .or_else(|| (title.is_some() && key.title == title).then(|| id.clone()))
            })
        }
    }

    fn process_cpu_us() -> u64 {
        let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
        // SAFETY: getrusage initializes the entire output on success.
        assert_eq!(
            unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) },
            0
        );
        let usage = unsafe { usage.assume_init() };
        let micros = |t: libc::timeval| t.tv_sec as u64 * 1_000_000 + t.tv_usec as u64;
        micros(usage.ru_utime) + micros(usage.ru_stime)
    }

    /// Real AX calls in one test process, both orders, on the same retained
    /// handles. The negative lookup exercises the bounded descendant scan.
    #[test]
    #[ignore = "needs a stable displayed session with a composer and Accessibility permission"]
    fn session_membership_cpu_on_device() {
        let provider = std::env::var("MUSTER_SURFACE_TEST_PROVIDER").unwrap();
        let session = std::env::var("MUSTER_SURFACE_TEST_SESSION").unwrap();
        let title = std::env::var("MUSTER_SURFACE_TEST_TITLE").ok();
        let profile = profiles()
            .into_iter()
            .find(|p| p.provider() == provider)
            .unwrap();
        let [pid] = app_pids(profile)[..] else {
            panic!("need a single provider process");
        };
        assert!(ax::trusted() && codesign::process_satisfies(pid, &profile.app.requirement()));
        let app = Element::application(pid);
        let window = super::super::session_window::root(&app).expect("need an available window");
        let resolver = surface_test_resolver(&provider, &session, title);
        let surface =
            find_surface(profile, &window, &session, &resolver).expect("need a displayed session");
        let view = &surface.web_area;
        let composer = surface.composer.as_ref().expect("need a visible composer");
        let stable = || {
            super::super::session_window::root(&app).is_ok_and(|w| w == window)
                && resolver(&WebAreaKey::of(view)).as_deref() == Some(session.as_str())
        };
        for (label, root, target, expected) in [
            ("window_view", &window, view, true),
            ("view_composer", view, composer, true),
            ("view_excludes_window", view, &window, false),
        ] {
            let before = Element::contains_before_cpu_fix;
            let after = Element::contains;
            assert_eq!(before(root, target), expected, "warmup before: {label}");
            assert_eq!(after(root, target), expected, "warmup after: {label}");
            let mut cpu_us = [0_u64; 2];
            let mut wall_us = [0_u128; 2];
            const ROUNDS: usize = 6;
            for round in 0..ROUNDS {
                assert!(stable(), "session or window changed");
                for mode in [round % 2, 1 - round % 2] {
                    let start = std::time::Instant::now();
                    let cpu = process_cpu_us();
                    let found = if mode == 0 {
                        before(root, target)
                    } else {
                        after(root, target)
                    };
                    cpu_us[mode] += process_cpu_us() - cpu;
                    wall_us[mode] += start.elapsed().as_micros();
                    assert_eq!(found, expected, "{label} mode={mode} round={round}");
                }
            }
            assert!(stable(), "session or window changed");
            eprintln!(
                "membership pair={label} matches={expected} rounds={ROUNDS} before_cpu_us={} after_cpu_us={} before_wall_us={} after_wall_us={}",
                cpu_us[0], cpu_us[1], wall_us[0], wall_us[1]
            );
        }
    }

    /// Reads the displayed session as an attach does, and nothing more:
    /// the frame capture and its views, the control capture and what it
    /// resolves to. Presses nothing, writes nothing, moves no focus.
    /// Prints counts, times and fixed names only.
    #[test]
    #[ignore = "needs an unlocked Mac and a running provider that displays the named session"]
    fn displayed_session_surface_and_controls_on_device() {
        use muster_agent::ax_engine::surface::{self, Views};
        use muster_agent::ax_engine::{controls, plan};
        use muster_agent::native_send::ComposerButton;

        let provider = std::env::var("MUSTER_SURFACE_TEST_PROVIDER").unwrap();
        let session = std::env::var("MUSTER_SURFACE_TEST_SESSION").unwrap();
        // For an app whose web area names its conversation by title only.
        let title = std::env::var("MUSTER_SURFACE_TEST_TITLE").ok();
        // "submit", "stop" or "other", when the state is known beforehand.
        let expect = std::env::var("MUSTER_SURFACE_TEST_EXPECT").ok();
        let profile = profiles()
            .into_iter()
            .find(|p| p.provider() == provider)
            .unwrap();
        let pids = app_pids(profile);
        let [pid] = pids.as_slice() else {
            panic!("need one signed provider")
        };
        let front = super::super::events::foreground_owner();
        let app = Element::application(*pid);
        app.enable_manual_accessibility();
        // A window is selected only from a usable frame (FrameState::Ready).
        let root = match super::super::session_window::root(&app) {
            Ok(root) => root,
            Err(_) => panic!("frame not ready: no usable session window"),
        };
        let resolver = surface_test_resolver(&provider, &session, title);
        let short = &session[..8.min(session.len())];
        let stop_name = |stop: Option<muster_agent::native_scan::ScanStop>| {
            stop.map_or_else(|| "complete".to_string(), |stop| stop.describe())
        };
        // Every sampled node of a capture is the element at its index.
        let misaligned = |walked: &super::super::ax_capture::Walked| {
            let nodes = &walked.capture.tree.nodes;
            assert_eq!(nodes.len(), walked.elements.len());
            let step = (nodes.len() / 24).max(1);
            let (mut sampled, mut gone, mut wrong) = (0, 0, 0);
            for index in (0..nodes.len()).step_by(step) {
                sampled += 1;
                match walked.elements[index].string("AXRole") {
                    None => gone += 1,
                    Some(role) if role != nodes[index].role => wrong += 1,
                    Some(_) => {}
                }
            }
            (sampled, gone, wrong)
        };

        // What the periodic look gets from a registry this process has not
        // read yet: one look, which nothing repeats (`Look::Once`).
        let started = std::time::Instant::now();
        let once = match scan_surface(profile, &root, &session, &resolver, None) {
            Ok(_) => "resolved".to_string(),
            Err(SurfaceScan::Incomplete(stop)) => format!("incomplete:{}", stop.describe()),
            Err(SurfaceScan::NotReady(state, _)) => format!("not_ready:{}", state.name()),
            Err(SurfaceScan::Unproven { reason, .. }) => format!("unproven:{reason}"),
            Err(SurfaceScan::Failed(_)) => "failed".to_string(),
        };
        eprintln!(
            "provider={provider} session={short} look_once=({once}, {} ms)",
            started.elapsed().as_millis()
        );

        // A registry read for the first time by this process may spend its
        // budget; each call goes further. Shown, and not a failure.
        if provider == "claude" {
            use muster_agent::claude_identity::{Lookup, Unproven, lookup_desktop};
            let registry = muster_agent::claude::desktop_registry().expect("Claude registry");
            let started = std::time::Instant::now();
            let first = lookup_desktop(&registry, &session);
            let first_ms = started.elapsed().as_millis();
            let (mut last, mut calls) = (first.clone(), 1);
            while last == Lookup::Unproven(Unproven::Budget) && calls < 20 {
                last = lookup_desktop(&registry, &session);
                calls += 1;
            }
            eprintln!(
                "provider={provider} session={short} registry_first=({}, {first_ms} ms) registry=({}, {} ms, {calls} calls)",
                first.name(),
                last.name(),
                started.elapsed().as_millis()
            );
            assert!(
                matches!(last, Lookup::Resolved(_)),
                "registry: {}",
                last.name()
            );
        }
        let mut areas = surface::Areas::new(|node: &muster_agent::desktop_chat::AxNode| {
            area_key(profile, &resolver, node)
        });
        // The frame as production reads it, through the live host.
        let frame = {
            use muster_agent::ax_engine::host::{AxHost, Reading};
            let mut host = super::super::ax_capture::LiveHost::new(root.clone());
            let capture = host
                .capture(
                    None,
                    Reading::Frame,
                    ax::WALK_BUDGET,
                    &mut |tree: &muster_agent::desktop_chat::AxTree, index: usize| {
                        areas.descent(tree, index)
                    },
                )
                .unwrap();
            let elements = (0..capture.tree.nodes.len())
                .map(|index| {
                    host.element(capture.node_ref(index).unwrap())
                        .unwrap()
                        .clone()
                })
                .collect();
            super::super::ax_capture::Walked {
                elements,
                elapsed: host.elapsed_of(&capture),
                capture,
            }
        };
        let areas = areas.seen().to_vec();
        let views = surface::views(&frame.capture, &areas, &session);
        let state = surface::TreeState::of(&frame.capture, &areas);
        let (sampled, gone, wrong) = misaligned(&frame);
        eprintln!(
            "provider={provider} session={short} frame=ready tree={} frame_walk=({}, {}, {} ms) web_areas={} resolved={} unproven={:?} kept={} views={} aligned=({sampled} sampled, {gone} gone, {wrong} wrong)",
            state.name(),
            frame.capture.tree.nodes.len(),
            stop_name(frame.capture.stop),
            frame.elapsed.as_millis(),
            areas.len(),
            areas.iter().filter(|a| a.session.is_some()).count(),
            areas.iter().find_map(|a| a.unproven),
            frame.capture.facts.iter().filter(|f| f.kept).count(),
            match &views {
                Views::Incomplete(_) => "incomplete".to_string(),
                Views::NotOpen => "not_open".to_string(),
                Views::Unproven(reason) => format!("unproven:{reason}"),
                Views::One(_) => "one".to_string(),
                Views::Several(several) => format!("several:{}", several.len()),
            }
        );
        assert_eq!(wrong, 0);
        let Views::One(view) = views else {
            panic!("the session is not displayed in exactly one view")
        };
        assert!(frame.capture.facts[view].kept);
        let web_area = &frame.elements[view];

        let rules = profile.controls();
        // The controls as production reads them: through the live host,
        // with the state of each press candidate read again after the walk.
        let (walked, stale) = {
            use muster_agent::ax_engine::host::{AxHost, Reading};
            let mut host = super::super::ax_capture::LiveHost::new(web_area.clone());
            let mut descent = plan::controls(rules);
            let mut capture = host
                .capture(None, Reading::Controls, ax::WALK_BUDGET, &mut descent)
                .unwrap();
            let stale = controls::refresh(rules, &mut capture, |node| host.enabled(node));
            let elements = (0..capture.tree.nodes.len())
                .map(|index| {
                    host.element(capture.node_ref(index).unwrap())
                        .unwrap()
                        .clone()
                })
                .collect();
            let walked = super::super::ax_capture::Walked {
                elements,
                elapsed: host.elapsed_of(&capture),
                capture,
            };
            (walked, stale)
        };
        let (sampled, gone, wrong) = misaligned(&walked);
        let found = controls::resolve(rules, &walked.capture);
        let name = |button: ComposerButton| match button {
            ComposerButton::Submit => "submit",
            ComposerButton::Stop => "stop",
            ComposerButton::Other => "other",
        };
        eprintln!(
            "provider={provider} session={short} control_walk=({}, {}, {} ms) kept_regions={} composers={} sends={} candidates={} stale={stale} button={} aligned=({sampled} sampled, {gone} gone, {wrong} wrong)",
            walked.capture.tree.nodes.len(),
            stop_name(walked.capture.stop),
            walked.elapsed.as_millis(),
            walked.capture.facts.iter().filter(|f| f.kept).count(),
            found.composer.len(),
            found.send.len(),
            found.candidates,
            name(found.button)
        );
        assert!(walked.capture.complete());
        assert_eq!(wrong, 0);
        assert_eq!(found.composer.len(), 1);

        // The production path end to end agrees with the pieces above.
        let started = std::time::Instant::now();
        let surface = match scan_surface(profile, &root, &session, &resolver, None) {
            Ok(surface) => surface,
            Err(SurfaceScan::Incomplete(stop)) => panic!("scan incomplete: {}", stop.describe()),
            Err(SurfaceScan::NotReady(state, _)) => panic!("tree not ready: {}", state.name()),
            Err(SurfaceScan::Unproven { reason, .. }) => panic!("identity unproven: {reason}"),
            Err(SurfaceScan::Failed(_)) => panic!("scan failed"),
        };
        eprintln!(
            "provider={provider} session={short} scan_surface=({} ms) composer={} sends={} button={}",
            started.elapsed().as_millis(),
            surface.composer.is_some(),
            surface.sends.len(),
            name(surface.composer_button)
        );
        // The look in one piece against the frame and the controls read
        // one by one above: the same elements, not the same indices.
        let same = |ours: &[Element], theirs: &[usize]| {
            ours.len() == theirs.len()
                && theirs
                    .iter()
                    .all(|&index| ours.contains(&walked.elements[index]))
        };
        let composer: Vec<Element> = surface.composer.iter().cloned().collect();
        let word = |same: bool| if same { "same" } else { "differs" };
        eprintln!(
            "provider={provider} session={short} compare=(view={} composer={} sends={} {}/{} button={}/{} stale={}/{stale})",
            word(surface.web_area == *web_area),
            word(same(&composer, &found.composer)),
            word(same(&surface.sends, &found.send)),
            surface.sends.len(),
            found.send.len(),
            name(surface.composer_button),
            name(found.button),
            surface.stale_sends
        );
        assert!(surface.web_area == *web_area);
        assert!(same(&composer, &found.composer));
        assert!(same(&surface.sends, &found.send));
        assert_eq!(name(surface.composer_button), name(found.button));
        assert_eq!(surface.stale_sends, stale);
        assert!(surface.composer.is_some());
        if let Some(expect) = expect {
            assert_eq!(name(surface.composer_button), expect);
            assert_eq!(name(found.button), expect);
        }
        assert!(super::super::session_window::root(&app).is_ok_and(|again| again == root));
        assert!(super::super::events::foreground_owner() == front);
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "requires a live tool approval in a named background Claude session"]
    async fn read_required_background_approval_on_device() {
        use muster_agent::native_navigation::restore::Navigation;
        let session = std::env::var("MUSTER_INSPECT_TEST_SESSION").unwrap();
        let marker = std::env::var("MUSTER_INSPECT_TEST_MARKER").unwrap();
        assert!(!marker.is_empty());
        let [pid] = app_pids(&CLAUDE_APP)[..] else {
            panic!("need one Claude process")
        };
        let front = super::super::events::foreground_owner();
        assert!(matches!(front, Owner::Process(other) if other != pid));
        let scope = Navigation::for_inspection(&session, None);
        scope
            .scope(async {
                let resolver = claude_resolver();
                let selected = select_session(
                    &CLAUDE_APP,
                    pid,
                    &session,
                    "",
                    false,
                    &resolver,
                    false,
                    true,
                )
                .await
                .expect("select the target without activating Claude");
                let window = selected.surface.root.clone();
                let minimized = window.bool("AXMinimized");
                if std::env::var_os("MUSTER_INSPECT_TEST_MINIMIZED").is_some() {
                    assert_eq!(minimized, Some(true));
                }
                let key = WebAreaKey::of(&selected.surface.web_area);
                assert_eq!(resolver(&key).as_deref(), Some(session.as_str()));
                let (tx, _rx) = tokio::sync::mpsc::channel(32);
                let controller = NativeAppController::attach_prepared(
                    selected,
                    resolver,
                    tx,
                    Arc::new(|| None),
                    Arc::new(|_| panic!("read requested a send receipt")),
                    Arc::new(|| Ok(Vec::new())),
                    Default::default(),
                    Arc::new(|| true),
                    tokio::runtime::Handle::current(),
                )
                .unwrap();
                controller.refresh_interactions().await.unwrap();
                let pending = controller.pending();
                let cards: Vec<_> = pending
                    .iter()
                    .filter(|p| p.session == session && p.kind == "approval" && !p.optional)
                    .collect();
                let [card] = cards.as_slice() else {
                    panic!("expected one required approval")
                };
                assert!(
                    card.prompt.contains(&marker),
                    "test command missing from live card"
                );
                assert!(card.options.len() >= 2);
                assert_eq!(window.bool("AXMinimized"), minimized);
                assert_eq!(super::super::events::foreground_owner(), front);
                eprintln!(
                    "marker matched, options={:?}, minimized={minimized:?}, foreground preserved",
                    card.options
                );
            })
            .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "requires a named local Claude Code session and a different app in front"]
    async fn inspect_background_claude_session_on_device() {
        let session = std::env::var("MUSTER_INSPECT_TEST_SESSION").expect("target CLI UUID");
        let profile = profiles()
            .into_iter()
            .find(|p| p.provider() == "claude")
            .unwrap();
        let pid = app_pids(profile)
            .into_iter()
            .next()
            .expect("running Claude");
        let Owner::Process(front) = super::super::events::foreground_owner() else {
            panic!("no observable foreground application");
        };
        assert_ne!(pid, front, "requires Claude in the background");
        let resolver = claude_resolver();
        assert!(
            !discover(profile, pid, &resolver).contains(&session),
            "test needs a different session initially displayed"
        );
        let selected = select_session(profile, pid, &session, "", false, &resolver, false, true)
            .await
            .expect("select the exact session without foreground navigation");
        assert_eq!(
            resolver(&WebAreaKey::of(&selected.surface.web_area)).as_deref(),
            Some(session.as_str())
        );
        let (tree, _) = super::super::native_chat::approval_snapshot(&selected.surface.web_area);
        assert!(tree.complete);
        eprintln!(
            "live permission card observed: {}",
            muster_agent::native_approval::observe(profile, &tree).is_some()
        );
        assert_eq!(
            super::super::events::foreground_owner(),
            Owner::Process(front)
        );
    }
}

#[cfg(test)]
mod send_tests {
    use super::*;

    #[test]
    fn batched_control_names_preserve_empty_title_fallback_and_composer_selectors() {
        use core_foundation::{base::TCFType, string::CFString};
        let metadata = |role: &str, title: &str, description: &str, placeholder: &str| {
            super::super::ax_capture::control_node(
                &[role, title, description, placeholder]
                    .map(|v| Some(CFString::new(v).as_CFType())),
            )
            .unwrap()
            .0
        };
        for profile in [&CODEX_APP, &CLAUDE_APP] {
            let send = metadata("AXButton", "", "Send", "");
            assert!(profile.controls().send.matches(&send));
            let stop = metadata("AXButton", "", "Stop", "");
            assert!(!profile.controls().send.matches(&stop));
            assert!(profile.controls().stop.matches(&stop));
        }
        // A missing optional label must not erase a present description.
        let values = [
            Some(CFString::new("AXButton").as_CFType()),
            None,
            Some(CFString::new("Send").as_CFType()),
            None,
        ];
        assert!(
            CODEX_APP
                .controls()
                .send
                .matches(&super::super::ax_capture::control_node(&values).unwrap().0)
        );
        assert!(super::super::ax_capture::control_node(&[]).is_none());
        assert!(super::super::ax_capture::control_node(&[None]).is_none());
    }

    #[test]
    fn explicit_send_reuses_matching_drafts_and_replaces_different_drafts() {
        let replace = Draft::Replace;
        assert_eq!(
            draft_action(
                &CODEX_APP,
                Some("先本地安装测试"),
                "先本地安装测试",
                replace
            )
            .unwrap(),
            DraftAction::Reuse
        );
        assert_eq!(
            draft_action(&CODEX_APP, Some("\nDo anything"), "hello", replace).unwrap(),
            DraftAction::Write
        );
        assert_eq!(
            draft_action(&CLAUDE_APP, Some(""), "hello", replace).unwrap(),
            DraftAction::Write
        );
        for profile in [&CODEX_APP, &CLAUDE_APP] {
            assert_eq!(
                draft_action(profile, Some("old draft"), "hello", replace).unwrap(),
                DraftAction::Write
            );
        }
        assert!(draft_action(&CODEX_APP, None, "hello", replace).is_err());
    }

    #[test]
    fn an_automatic_write_keeps_a_differing_draft() {
        let keep = Draft::Keep;
        assert_eq!(
            draft_action(&CLAUDE_APP, Some(""), "/compact", keep).unwrap(),
            DraftAction::Write
        );
        assert_eq!(
            draft_action(&CLAUDE_APP, Some("/compact"), "/compact", keep).unwrap(),
            DraftAction::Reuse
        );
        assert!(matches!(
            draft_action(&CLAUDE_APP, Some("half a thought"), "/compact", keep),
            Err(Error::Conflict(_))
        ));
        assert!(draft_action(&CLAUDE_APP, None, "/compact", keep).is_err());
    }
}
