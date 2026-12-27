//! Desktop-first destination policy and native project evidence.
mod codex_worktree;
mod routed_project;
use crate::Error;
pub use routed_project::RoutedProject;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Destination {
    Desktop,
    Cli(PathBuf),
    /// The provider CLI with its model traffic sent to the host's local
    /// CatBoss gateway and a private CLI profile (ADRs 0008 and 0014).
    Gateway {
        program: PathBuf,
        model: String,
    },
    Unavailable,
}

/// How new Multica tasks for one provider reach a runtime (ADR 0014).
/// `Auto` is the desktop-first policy of [`destination`]; every other kind is
/// an explicit choice that never falls back to another one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RouteKind {
    #[default]
    Auto,
    /// The subscription desktop application.
    Desktop,
    /// The CLI [`cli`] resolves, preferring a desktop app's bundled copy.
    Cli,
    /// The standalone `codex` Orca's terminal runs; Codex only.
    Orca,
    /// The CLI [`cli`] resolves, through the local CatBoss gateway.
    Catboss,
    /// A native executable the owner chose.
    Custom,
}

impl RouteKind {
    pub const ALL: [Self; 6] = [
        Self::Auto,
        Self::Desktop,
        Self::Cli,
        Self::Orca,
        Self::Catboss,
        Self::Custom,
    ];

    /// The stored name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Desktop => "desktop",
            Self::Cli => "cli",
            Self::Orca => "orca",
            Self::Catboss => "catboss",
            Self::Custom => "custom",
        }
    }

    /// A stored name; empty is `Auto`. `None` for a name this build does not
    /// know, which the caller must treat as unavailable, never as `Auto`.
    pub fn parse(name: &str) -> Option<Self> {
        if name.is_empty() {
            return Some(Self::Auto);
        }
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }
}

/// One provider's configured route and the fields its kind uses.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Route {
    pub kind: RouteKind,
    pub catboss_model: String,
    pub custom_path: PathBuf,
}

/// What this host offers one provider right now. Validation, destinations
/// and the Settings projection all read this one value.
#[derive(Clone, Debug)]
pub struct Inventory {
    /// Whether the desktop application is installed; `None` when the
    /// application inventory cannot be read.
    pub desktop: Option<bool>,
    /// The provider's native CLI. Every route that runs a CLI, `Auto`
    /// included, needs a native executable (ADR 0014).
    pub cli: Option<PathBuf>,
    pub orca: Option<PathBuf>,
    /// The local CatBoss gateway port, or why the configured one is invalid.
    pub catboss_port: Result<u16, String>,
}

impl Inventory {
    pub fn probe(provider: &str, desktop: Option<bool>, orca_installed: Option<bool>) -> Self {
        use crate::cli::runtime::catboss;
        Self {
            desktop,
            cli: cli(provider).filter(|path| native_executable(path)),
            orca: orca_cli(provider, orca_installed),
            catboss_port: catboss::port().map_err(|error| match error {
                Error::Invalid(message) => message.into(),
                other => other.to_string(),
            }),
        }
    }

    /// The native CLI, if there is one.
    fn native_cli(&self) -> Option<&PathBuf> {
        self.cli.as_ref().filter(|path| native_executable(path))
    }

    /// The program and port a CatBoss route uses: a native CLI and a valid
    /// gateway port, or the reason it cannot be used (`None` for a missing
    /// native CLI, `Some` with the port error).
    pub fn catboss(&self) -> Result<(&Path, u16), Option<&str>> {
        let program = self.native_cli().ok_or(None)?;
        let port = self.catboss_port.as_ref().map_err(|e| Some(e.as_str()))?;
        Ok((program, *port))
    }
}

/// The `codex` Orca runs. Orca bundles no Codex CLI; its terminal runs the
/// `codex` the user's shell finds, so this is the standalone native CLI in the
/// user's directories, not a desktop app's bundled copy. Only while Orca is
/// installed.
pub fn orca_cli(provider: &str, orca_installed: Option<bool>) -> Option<PathBuf> {
    if provider != "codex" || orca_installed != Some(true) {
        return None;
    }
    crate::cli::runtime::program::resolve_standalone(provider)
}

/// A native executable file: scripts and Node wrappers are refused.
pub fn native_executable(path: &Path) -> bool {
    crate::cli::runtime::program::native_executable(path)
}

fn custom_program(path: &Path) -> Result<(), Error> {
    let text = path.to_str().unwrap_or_default();
    if text.is_empty()
        || text.len() > 4096
        || !path.is_absolute()
        || text.chars().any(char::is_control)
    {
        return Err(Error::Invalid(crate::display!(
            agent_errors::ENTER_ABSOLUTE_PATH_NATIVE_EXECUTABLE
        )));
    }
    if !native_executable(path) {
        return Err(Error::Invalid(crate::display!(
            agent_errors::CUSTOM_RUNTIME_MUST_EXECUTABLE_MACH_O
        )));
    }
    Ok(())
}

/// Check a requested route against this host before it is stored, and return
/// its stored form: fields the kind does not use are cleared. A choice the
/// host cannot serve now is refused rather than stored.
pub fn validate_route(provider: &str, route: Route, inventory: &Inventory) -> Result<Route, Error> {
    if !matches!(provider, "codex" | "claude") {
        return Err(Error::Invalid(crate::display!(
            agent_errors::CHOOSE_CODEX_CLAUDE_RUNTIME
        )));
    }
    let kind = route.kind;
    let label = if provider == "codex" {
        "Codex"
    } else {
        "Claude"
    };
    match kind {
        RouteKind::Auto => {}
        RouteKind::Desktop => match inventory.desktop {
            Some(true) => {}
            Some(false) => {
                return Err(Error::Invalid(crate::display!(
                    agent_errors::DESKTOP_APP_NOT_INSTALLED,
                    app = label
                )));
            }
            None => {
                return Err(Error::Unavailable(crate::display!(
                    daemon_errors::DESKTOP_APPLICATION_INVENTORY_UNAVAILABLE
                )));
            }
        },
        RouteKind::Cli | RouteKind::Catboss if inventory.native_cli().is_none() => {
            return Err(Error::Invalid(crate::display!(
                agent_errors::NATIVE_CLI_NOT_FOUND,
                app = label
            )));
        }
        RouteKind::Cli => {}
        RouteKind::Orca if provider != "codex" => {
            return Err(Error::Invalid(crate::display!(
                agent_errors::ORCA_ROUTE_CODEX_ONLY
            )));
        }
        RouteKind::Orca if !inventory.orca.as_deref().is_some_and(native_executable) => {
            return Err(Error::Invalid(crate::display!(
                agent_errors::ORCA_NOT_INSTALLED_NO_STANDALONE_NATIVE
            )));
        }
        RouteKind::Orca => {}
        RouteKind::Catboss => {
            crate::cli::runtime::catboss::model_id(&route.catboss_model)?;
            if let Err(Some(port)) = inventory.catboss() {
                return Err(Error::Invalid(port.to_owned().into()));
            }
        }
        RouteKind::Custom => custom_program(&route.custom_path)?,
    }
    Ok(Route {
        kind,
        catboss_model: if kind == RouteKind::Catboss {
            route.catboss_model
        } else {
            String::new()
        },
        custom_path: if kind == RouteKind::Custom {
            route.custom_path
        } else {
            PathBuf::new()
        },
    })
}

/// The destination a new task takes under `route`. `Auto` is the
/// [`destination`] policy over the native CLI. An explicit route whose
/// runtime is missing now is `Unavailable`: the task is refused, never sent
/// to another runtime. Every CLI destination is a native executable, the
/// same rule a pinned task is resumed under.
pub fn route_destination(route: &Route, inventory: &Inventory) -> Result<Destination, Error> {
    let cli = inventory.native_cli().cloned();
    let selected = match route.kind {
        RouteKind::Auto => destination(inventory.desktop, cli)?,
        RouteKind::Desktop => match inventory.desktop {
            Some(true) => Destination::Desktop,
            Some(false) => Destination::Unavailable,
            None => {
                return Err(Error::Unavailable(crate::display!(
                    daemon_errors::DESKTOP_APPLICATION_INVENTORY_UNAVAILABLE
                )));
            }
        },
        RouteKind::Cli => cli.map_or(Destination::Unavailable, Destination::Cli),
        RouteKind::Orca => inventory
            .orca
            .clone()
            .map_or(Destination::Unavailable, Destination::Cli),
        RouteKind::Catboss => match (inventory.catboss(), catboss_model(&route.catboss_model)) {
            (Ok((program, _)), Some(model)) => Destination::Gateway {
                program: program.to_path_buf(),
                model,
            },
            _ => Destination::Unavailable,
        },
        RouteKind::Custom => match custom_program(&route.custom_path) {
            Ok(()) => Destination::Cli(route.custom_path.clone()),
            Err(_) => Destination::Unavailable,
        },
    };
    Ok(match selected {
        Destination::Cli(program) | Destination::Gateway { program, .. }
            if !native_executable(&program) =>
        {
            Destination::Unavailable
        }
        selected => selected,
    })
}

fn catboss_model(model: &str) -> Option<String> {
    crate::cli::runtime::catboss::model_id(model)
        .ok()
        .map(|()| model.to_owned())
}

/// The console owner observed before choosing a window. Foreground actions
/// also require the quiet-window proof in archived ADR 0298.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NativeConsole {
    Covered,
    Provider,
    Background(u32),
    Waiting,
}

/// Poll one intentional foreground transition. Only the original process may
/// remain in front while waiting, and the target has to prove its window next.
pub fn handoff_arrived(
    previous: u32,
    target: u32,
    foreground: crate::local_input::Owner,
    input_changed: bool,
) -> Result<bool, Error> {
    use crate::local_input::Owner;
    if input_changed {
        return Err(Error::Conflict(crate::display!(
            agent_errors::USER_INPUT_DURING_FOREGROUND_HANDOFF
        )));
    }
    match foreground {
        Owner::Process(pid) if pid == target => Ok(true),
        Owner::Process(pid) if pid == previous => Ok(false),
        _ => Err(Error::Conflict(crate::display!(
            agent_errors::FOREGROUND_CHANGED_DURING_HANDOFF
        ))),
    }
}

impl NativeConsole {
    /// A visible surface does not need permission to navigate. For a hidden one
    /// the original focus owner must still be known, or this must be covered.
    pub fn check_navigation(self, current: Self) -> Result<(), Error> {
        if self == Self::Waiting || self != current {
            return Err(Error::Conflict(crate::display!(
                agent_errors::FOREGROUND_OWNER_CHANGED_UNAVAILABLE_DURING
            )));
        }
        Ok(())
    }

    /// A known foreground owner permits the adapter to check window admission.
    pub fn may_create(self) -> bool {
        self != Self::Waiting
    }

    /// Whether a creation admitted in this console may go on in `now`. A
    /// background creation goes on while any other app owns the foreground:
    /// a switch among other apps does not touch the provider. It stops once
    /// the provider is the active app or no app owns the foreground (ADR 0007,
    /// rule 1; ADR 0014).
    pub fn creation_continues(self, now: Self) -> bool {
        match self {
            Self::Background(_) => matches!(now, Self::Background(_)),
            _ => self == now,
        }
    }

    /// With no usable background route or known focus, fail before submission.
    pub fn check_wait(self, provider: &str) -> Result<(), Error> {
        match self {
            Self::Covered | Self::Provider => Ok(()),
            Self::Background(_) => Err(Error::Conflict(crate::display!(
                agent_errors::NO_BACKGROUND_ROUTE,
                provider = provider
            ))),
            Self::Waiting => Err(Error::Conflict(crate::display!(
                agent_errors::FOREGROUND_WINDOW_UNKNOWN,
                provider = provider
            ))),
        }
    }

    /// Creation can use a non-activating route inside a Locked Use lease.
    /// This chooses navigation only. The caller retains the lease and its
    /// system-wide input guard throughout the operation.
    pub fn for_creation(covered: bool, pid: Option<u32>, focus: crate::local_input::Owner) -> Self {
        let actual = Self::observe(false, pid, focus);
        if covered && pid.is_none() {
            Self::Covered
        } else {
            actual
        }
    }

    pub fn target_scoped_input(self, covered: bool) -> bool {
        !covered && matches!(self, Self::Background(_))
    }

    pub fn creation_focus_holds(self, covered: bool, actual: Self) -> bool {
        match (covered, self) {
            (true, Self::Covered) => true,
            (true, Self::Background(_)) => self == actual,
            _ => self.creation_continues(actual),
        }
    }

    pub fn observe(covered: bool, provider: Option<u32>, focus: crate::local_input::Owner) -> Self {
        use crate::local_input::Owner;
        if covered {
            return Self::Covered;
        }
        match (provider, focus) {
            (Some(pid), Owner::Process(front)) if pid == front => Self::Provider,
            (Some(_), Owner::Process(front)) => Self::Background(front),
            _ => Self::Waiting,
        }
    }
}

/// Secondary evidence for a covered Codex creation if the system-wide
/// focus query is unavailable. A reported different owner never qualifies.
pub fn covered_project_window<W: PartialEq>(
    expected: u32,
    owner: crate::local_input::Owner,
    frontmost: bool,
    windows: &[W],
    main: Option<&W>,
    focused: Option<&W>,
) -> bool {
    let [only] = windows else {
        return false;
    };
    frontmost
        && owner == crate::local_input::Owner::Process(expected)
        && main == Some(only)
        && focused == Some(only)
}

/// Only a window allocated by this daemon in this provider process can be
/// reclaimed for another creation. Window order and focus are not identities.
pub struct CreationWindow<T> {
    process: (u32, u64),
    window: T,
}

impl<T: PartialEq> CreationWindow<T> {
    pub fn new(pid: u32, start: u64, window: T) -> Self {
        Self {
            process: (pid, start),
            window,
        }
    }

    pub fn live(&self, pid: u32, start: u64, windows: &[T]) -> Option<&T> {
        (self.process == (pid, start) && windows.contains(&self.window)).then_some(&self.window)
    }
}

/// Choose an opaque new-session window. A reusable main shell must have been
/// uniquely verified by the OS adapter before navigation; the caller must
/// prove its new-session page, directory/mode and empty composer before writing.
pub fn session_window<T: PartialEq + Clone>(
    before_activation: &[T],
    before_route: &[T],
    current: &[T],
    allow_activation: bool,
    reusable_main: Option<&T>,
) -> Result<Option<T>, Error> {
    let fresh: Vec<_> = current
        .iter()
        .filter(|w| !before_route.contains(w))
        .collect();
    if fresh.len() > 1 {
        return Err(Error::Conflict(crate::display!(
            agent_errors::NEW_WINDOW_IDENTITY_AMBIGUOUS
        )));
    }
    if let Some(window) = fresh.first() {
        return Ok(Some((*window).clone()));
    }
    if allow_activation
        && before_activation.is_empty()
        && before_route.len() == 1
        && current.contains(&before_route[0])
    {
        return Ok(Some(before_route[0].clone()));
    }
    if let Some(main) = reusable_main
        && before_route.contains(main)
        && current.contains(main)
    {
        return Ok(Some(main.clone()));
    }
    Ok(None)
}

/// Running state and window count deliberately are not policy inputs.
pub fn destination(installed: Option<bool>, cli: Option<PathBuf>) -> Result<Destination, Error> {
    match installed {
        Some(true) => Ok(Destination::Desktop),
        Some(false) => Ok(cli
            .map(Destination::Cli)
            .unwrap_or(Destination::Unavailable)),
        None => Err(Error::Unavailable(crate::display!(
            daemon_errors::DESKTOP_APPLICATION_INVENTORY_UNAVAILABLE
        ))),
    }
}

pub fn cli(provider: &str) -> Option<PathBuf> {
    if !matches!(provider, "codex" | "claude") {
        return None;
    }
    if let Some(path) = crate::cli::runtime::program::resolve(provider) {
        return Some(path);
    }
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| {
            std::env::split_paths(&p)
                .filter(|p| p.is_absolute())
                .collect()
        })
        .unwrap_or_default();
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join(".local/bin"));
    }
    dirs.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ]);
    dirs.into_iter()
        .map(|d| d.join(provider))
        .find(|p| executable(p))
}

fn executable(path: &Path) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Accept only the full path or its exact known-home display abbreviation.
pub fn directory_label_matches(label: &str, cwd: &Path, home: Option<&Path>) -> bool {
    if cwd.to_str() == Some(label) {
        return true;
    }
    home.and_then(|home| cwd.strip_prefix(home).ok())
        .and_then(Path::to_str)
        .is_some_and(|relative| !relative.is_empty() && label == format!("~/{relative}"))
}

/// A rich-text Codex composer can store literal input as Markdown, including
/// hard breaks. Compare the whole expected serialization, never a substring.
pub fn first_prompt_matches(provider: &str, recorded: &str, expected: &str) -> bool {
    let recorded = recorded.trim_end();
    let expected = expected.trim_end();
    if recorded == expected {
        return true;
    }
    if provider != "codex" {
        return false;
    }
    codex_composer_record(expected) == recorded
}

fn codex_composer_record(expected: &str) -> String {
    let mut rendered = String::with_capacity(expected.len());
    for (i, line) in expected.split('\n').enumerate() {
        if i != 0 {
            rendered.push_str("\\\n");
        }
        let heading = line.bytes().take_while(|c| *c == b'#').count();
        if (1..=6).contains(&heading) && line.as_bytes().get(heading) == Some(&b' ') {
            rendered.push('\\');
        }
        for ch in line.chars() {
            if matches!(ch, '\\' | '*' | '`' | '<') {
                rendered.push('\\');
            }
            rendered.push(ch);
        }
    }
    rendered
}

/// First turn reconstructed independently from the enrolled service issue.
pub fn multica_issue_prompt(issue: &str, title: &str, body: &str) -> String {
    format!(
        "Multica issue {issue}\n\n{}\n\n{}",
        title.trim(),
        body.trim()
    )
    .trim_end()
    .to_owned()
}

/// A Multica run's working directory is `<workspace>/<run[..8]>/workdir`.
/// Its native session is created in `<workspace>`, a folder the owner adds
/// to each app once, never in the per-run directory (ADR 0014).
pub fn multica_workspace_directory<'a>(workdir: &'a Path, run: &str) -> Option<&'a Path> {
    use std::path::Component;
    let task = run
        .get(..8)
        .filter(|t| t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))?;
    if !workdir.is_absolute()
        || !workdir.components().all(|c| {
            matches!(
                c,
                Component::Prefix(_) | Component::RootDir | Component::Normal(_)
            )
        })
        || workdir.file_name()? != "workdir"
    {
        return None;
    }
    let run_dir = workdir.parent()?;
    if run_dir.file_name()? != task {
        return None;
    }
    let workspace = run_dir.parent()?;
    workspace.file_name().is_some().then_some(workspace)
}

/// Sent before a Multica first turn that runs in the workspace folder, so
/// the agent works in the run's own directory (ADR 0014).
pub fn multica_workspace_brief(workdir: &str) -> String {
    format!(
        "This Multica task's working directory is {workdir}. Before anything else, \
         change to it and read its AGENTS.md if it has one. Run every command and \
         make every change there; the other folders here belong to other tasks."
    )
}

/// The first turn submitted in the workspace folder: the brief, a blank
/// line, then the run's own first turn unchanged.
pub fn multica_workspace_prompt(workdir: &str, text: &str) -> String {
    format!("{}\n\n{text}", multica_workspace_brief(workdir))
}

/// The run's own first turn, when `submitted` is its workspace prompt.
pub fn strip_multica_workspace_brief<'a>(workdir: &str, submitted: &'a str) -> Option<&'a str> {
    submitted
        .strip_prefix(&multica_workspace_brief(workdir))?
        .strip_prefix("\n\n")
}

/// The only alternative considered for a digest-bound receipt is a complete
/// reversible serialization. The caller still checks the original SHA-256.
pub fn codex_composer_original(record: &str) -> Option<String> {
    let mut original = String::with_capacity(record.len());
    let mut chars = record.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            original.push(ch);
            continue;
        }
        let escaped = chars.next()?;
        if !matches!(escaped, '\\' | '\n' | '#' | '*' | '`' | '<') {
            return None;
        }
        original.push(escaped);
    }
    (original != record && codex_composer_record(&original) == record).then_some(original)
}

/// An identity proven against the provider's selected local project and exact root.
/// Retain it across form preparation; a different selection invalidates the proof.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodexProject(String);

/// Only a single unambiguous selection can supply the project identity.
fn selected_codex_project(json: &serde_json::Value) -> Option<&serde_json::Value> {
    let mut scoped = json
        .as_object()?
        .iter()
        .filter(|(k, _)| {
            k.strip_prefix("electron-owner-value:selected-project:")
                .is_some_and(|owner| !owner.is_empty())
        })
        .map(|(_, v)| v);
    let first = scoped.next();
    match (json.get("selected-project"), first) {
        (_, Some(_)) if scoped.next().is_some() => None,
        (Some(legacy), Some(current)) if legacy != current => None,
        (_, Some(current)) => Some(current),
        (legacy, None) => legacy,
    }
}

/// An empty Codex home can navigate to a project but cannot prove one.
#[derive(Debug, PartialEq, Eq)]
pub enum CodexPicker {
    Empty,
    Selected(String),
}

impl CodexPicker {
    pub fn from_label(value: &str) -> Option<Self> {
        match value {
            "Choose project" => Some(Self::Empty),
            _ => value
                .strip_prefix("Change project: ")
                .filter(|name| !name.trim().is_empty())
                .map(|name| Self::Selected(name.to_owned())),
        }
    }

    pub fn home_heading(value: &str, has_empty_picker: impl FnOnce() -> bool) -> bool {
        match value.trim() {
            "What should we build in" | "What should we work on in" => true,
            "What should we build?" => has_empty_picker(),
            _ => false,
        }
    }
}

/// A notice of something Claude has already done: a model upgrade, or
/// archived sessions. Never an offer or a question with a dismissal action.
pub fn claude_finished_notice(title: &str, buttons: &[&str]) -> bool {
    buttons == ["Undo", "Dismiss"] && (upgraded_model(title) || archived_sessions(title))
}

/// A notice's elements and groups, itself included. Only the front notice of
/// a stack puts its Undo button in a group of its own.
pub fn claude_notice_layout(elements: usize, groups: usize) -> bool {
    matches!((elements, groups), (6, 2) | (5, 1))
}

fn archived_sessions(title: &str) -> bool {
    match title
        .strip_prefix("Archived ")
        .and_then(|t| t.split_once(' '))
    {
        Some(("1", "session")) => true,
        Some((count, "sessions")) => {
            count.bytes().all(|b| b.is_ascii_digit()) && count.parse::<u32>().is_ok_and(|n| n > 1)
        }
        _ => title == "Archived session",
    }
}

fn upgraded_model(title: &str) -> bool {
    fn version(model: &str) -> Option<(&str, u32, u32)> {
        let (family, number) = model.split_once(' ')?;
        let (major, minor) = number.split_once('.')?;
        matches!(family, "Opus" | "Sonnet" | "Haiku").then_some((
            family,
            major.parse().ok()?,
            minor.parse().ok()?,
        ))
    }
    let Some((session, change)) = title
        .strip_prefix("Switched “")
        .and_then(|s| s.strip_suffix('.'))
        .and_then(|s| s.rsplit_once("” to "))
    else {
        return false;
    };
    let Some((new, old)) = change.split_once(", the newer version of ") else {
        return false;
    };
    !session.trim().is_empty()
        && matches!((version(new), version(old)),
        (Some((a,x,y)), Some((b,u,v))) if a == b && (x,y) > (u,v))
}

/// Exact registry label for the sidebar action or the new-chat project picker.
/// The live selection is verified independently after navigation.
pub fn codex_sidebar_project(bytes: &[u8], cwd: &Path) -> Option<String> {
    let state: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let projects = state["local-projects"].as_object()?;
    let cwd = cwd.to_str().filter(|_| cwd.is_absolute())?;
    let mut matches = projects.values().filter(|p| {
        p["rootPaths"]
            .as_array()
            .is_some_and(|roots| roots.len() == 1 && roots[0].as_str() == Some(cwd))
    });
    let label = matches.next()?["name"].as_str()?;
    if label.trim().is_empty()
        || matches.next().is_some()
        || projects
            .values()
            .filter(|p| p["name"].as_str() == Some(label))
            .count()
            != 1
    {
        return None;
    }
    Some(label.to_owned())
}

/// The enclosing project row of a matching new-chat action. Codex gives
/// local and remote actions the very same accessible name.
pub struct ProjectRow {
    pub title: String,
    pub description: String,
    pub image_classes: Vec<String>,
    pub host_labels: Vec<String>,
}

/// Return the one local action in the original order. The caller has
/// separately bound the requested directory to a single registry entry.
/// A host suffix alone cannot establish that an extra row is remote.
pub fn local_project_action(name: &str, rows: &[ProjectRow]) -> Option<usize> {
    if name.trim().is_empty() {
        return None;
    }
    let mut local = None;
    for (index, row) in rows.iter().enumerate() {
        if row.title != row.description {
            return None;
        }
        let remote = row
            .image_classes
            .iter()
            .flat_map(|v| v.split_whitespace())
            .any(|class| class == "remoteGlobeBadge" || class.starts_with("remoteGlobeBadge-"));
        if remote || !row.host_labels.is_empty() {
            let host = row.title.strip_prefix(name)?.strip_prefix(' ')?;
            if host.trim().is_empty()
                || row.host_labels.len() > 1
                || row.host_labels.first().is_some_and(|label| label != host)
            {
                return None;
            }
        } else if row.title != name || local.replace(index).is_some() {
            return None;
        }
    }
    local
}

/// The picker can only choose a displayed name. Prove its identity before
/// navigating, including when a form already shows that name.
pub fn require_codex_project(state: &[u8], cwd: &Path) -> Result<String, Error> {
    if codex_lists_directory(state, cwd) == Some(false) {
        return Err(Error::Invalid(crate::display!(
            agent_errors::DIRECTORY_NOT_PROJECT_CHATGPT_APP
        )));
    }
    codex_sidebar_project(state, cwd).ok_or_else(|| {
        Error::Conflict(crate::display!(
            agent_errors::CODEX_PROJECT_UNREADABLE_AMBIGUOUS_HAS_MULTIPLE
        ))
    })
}

/// Whether any of the app's local projects has `cwd` among its roots. A
/// directory none lists cannot be reached without adding a project, which
/// Muster never does (ADR 0007). Unreadable state proves nothing either way.
pub fn codex_lists_directory(bytes: &[u8], cwd: &Path) -> Option<bool> {
    let state: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let projects = state["local-projects"].as_object()?;
    Some(projects.values().any(|p| {
        p["rootPaths"]
            .as_array()
            .is_some_and(|roots| roots.iter().any(|r| r.as_str() == cwd.to_str()))
    }))
}

/// The name of the one local Claude environment whose main folder is `cwd`,
/// read from the app's own `ccd-session-presets.json`. Its extra folders do
/// not matter: a session started from it runs in the main folder and has the
/// extra folders attached (ADR 0007). The form shows an environment only by
/// name, so a name that any other environment also uses names no folder.
/// Unreadable state or a remote target prove nothing.
pub fn claude_environment(bytes: &[u8], cwd: &Path) -> Option<String> {
    let state: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let cwd = cwd.to_str().filter(|_| cwd.is_absolute())?;
    let presets: Vec<&serde_json::Value> = state["byAccount"]
        .as_object()?
        .values()
        .filter_map(|account| account["presets"].as_array())
        .flatten()
        .collect();
    let exact = |p: &serde_json::Value| {
        let target = &p["target"];
        target["kind"].as_str() == Some("local") && target["cwd"].as_str() == Some(cwd)
    };
    let mut names = presets
        .iter()
        .filter(|p| exact(p))
        .filter_map(|p| p["name"].as_str().map(str::trim))
        // The form's own local choice carries this name.
        .filter(|n| !n.is_empty() && *n != "This computer");
    let name = names.next()?;
    if names.any(|n| n != name)
        || presets
            .iter()
            .any(|p| p["name"].as_str().map(str::trim) == Some(name) && !exact(p))
    {
        return None;
    }
    Some(name.to_owned())
}

/// One item of Claude's open environment menu, as the platform read it: the
/// title of the nearest titled group around it, if any, and every name it
/// shows (ADR 0007).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EnvironmentItem {
    pub group: Option<String>,
    pub labels: Vec<String>,
}

/// What to do next with Claude's open environment menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnvironmentStep {
    /// Press this item: the one local environment with the name.
    Press(usize),
    /// Open the environment submenu or show the rest of a folded list once.
    Expand(usize),
    /// The menu has not opened yet, or shows no such environment yet.
    Wait,
    /// Two local items carry the name.
    Ambiguous,
}

/// A group for environments that do not run on this computer. Its items
/// never stand for a local preset, even one with the same name.
fn remote_environment_group(title: &str) -> bool {
    let title = title.trim().to_lowercase();
    ["cloud", "remote", "ssh", "other machines"]
        .iter()
        .any(|w| title.contains(w))
}

fn folded(labels: &[String]) -> bool {
    labels.iter().any(|l| {
        l.trim()
            .strip_prefix("More ")
            .is_some_and(|n| n.parse::<u32>().is_ok())
    })
}

/// Which item of Claude's open environment menu is the local environment
/// `name`. The app's group titles are not relied on to find it: any item
/// outside a cloud, remote or SSH group counts, and a group titled "Local"
/// settles a tie. A folded list is shown once.
pub fn claude_environment_step(
    items: &[EnvironmentItem],
    name: &str,
    expanded: bool,
) -> EnvironmentStep {
    let local: Vec<usize> = (0..items.len())
        .filter(|&i| {
            items[i]
                .group
                .as_deref()
                .is_none_or(|g| !remote_environment_group(g))
        })
        .collect();
    // The grouped picker keeps its top level visible while Environments
    // is open. Recent items, folder commands and other machines must never
    // compete with a preset, including one named like a command.
    let command =
        |i: usize, label: &str| items[i].labels.first().is_some_and(|l| l.trim() == label);
    let grouped = ["Folders", "Repositories"]
        .iter()
        .all(|name| local.iter().any(|&i| command(i, name)));
    if grouped {
        let mut choices = local.iter().copied().filter(|&i| {
            command(i, "Environments") && items[i].group.as_deref() != Some("Environments")
        });
        let Some(open) = choices.next() else {
            return EnvironmentStep::Wait;
        };
        if choices.next().is_some() {
            return EnvironmentStep::Ambiguous;
        }
        let in_submenu = |i: usize| items[i].group.as_deref() == Some("Environments");
        if !local.iter().any(|&i| in_submenu(i)) {
            return if expanded {
                EnvironmentStep::Wait
            } else {
                EnvironmentStep::Expand(open)
            };
        }
        let mut matches = local
            .iter()
            .copied()
            .filter(|&i| in_submenu(i) && items[i].labels.iter().any(|l| l.trim() == name));
        return match (matches.next(), matches.next()) {
            (Some(i), None) => EnvironmentStep::Press(i),
            (None, _) => EnvironmentStep::Wait,
            _ => EnvironmentStep::Ambiguous,
        };
    }
    let named: Vec<usize> = local
        .iter()
        .copied()
        .filter(|&i| items[i].labels.iter().any(|l| l.trim() == name))
        .collect();
    match named.as_slice() {
        [one] => return EnvironmentStep::Press(*one),
        [] => {}
        many => {
            let titled: Vec<usize> = many
                .iter()
                .copied()
                .filter(|&i| {
                    items[i]
                        .group
                        .as_deref()
                        .is_some_and(|g| g.trim().eq_ignore_ascii_case("local"))
                })
                .collect();
            return match titled.as_slice() {
                [one] => EnvironmentStep::Press(*one),
                _ => EnvironmentStep::Ambiguous,
            };
        }
    }
    if !expanded
        && let [more] = local
            .iter()
            .copied()
            .filter(|&i| folded(&items[i].labels))
            .collect::<Vec<_>>()
            .as_slice()
    {
        return EnvironmentStep::Expand(*more);
    }
    EnvironmentStep::Wait
}

pub fn selected_codex_directory(bytes: &[u8], cwd: &Path) -> bool {
    let Ok(json) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return false;
    };
    project_in_directory(&json, None, cwd).is_some()
}

pub fn codex_project(bytes: &[u8], label: &str, cwd: &Path) -> Option<CodexProject> {
    project_in_directory(&serde_json::from_slice(bytes).ok()?, Some(label), cwd)
}

fn project_in_directory(
    json: &serde_json::Value,
    label: Option<&str>,
    cwd: &Path,
) -> Option<CodexProject> {
    let selected = selected_codex_project(json)?;
    if selected["type"].as_str() != Some("local") || !cwd.is_absolute() {
        return None;
    }
    let id = selected["projectId"].as_str().filter(|id| !id.is_empty())?;
    let project = json["local-projects"].as_object()?.get(id)?;
    if label.is_some_and(|name| project["name"].as_str() != Some(name))
        || project
            .get("id")
            .is_some_and(|value| value.as_str() != Some(id))
    {
        return None;
    }
    let roots = project["rootPaths"].as_array()?;
    (roots.len() == 1 && roots[0].as_str() == cwd.to_str()).then(|| CodexProject(id.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local_path::fixture::{absolute, absolute_json};

    #[test]
    fn local_project_action_needs_one_local_row_and_proven_remote_peers() {
        let row = |label: &str, badge: bool| ProjectRow {
            title: label.into(),
            description: label.into(),
            host_labels: Vec::new(),
            image_classes: if badge {
                vec!["icon remoteGlobeBadge-example".into()]
            } else {
                vec![]
            },
        };
        let local = || row("Demo", false);
        let remote = || row("Demo Test Host", true);
        let pick = |rows: &[ProjectRow]| local_project_action("Demo", rows);
        assert_eq!(pick(&[local()]), Some(0));
        assert_eq!(pick(&[remote(), local()]), Some(1));
        assert_eq!(pick(&[local(), remote(), row("Demo Other", true)]), Some(0));
        let host_text = |host: &str| ProjectRow {
            host_labels: vec![host.into()],
            ..row("Demo Test Host", false)
        };
        assert_eq!(pick(&[host_text("Test Host"), local()]), Some(1));
        assert_eq!(pick(&[local(), host_text("Other")]), None);
        assert_eq!(
            pick(&[
                local(),
                ProjectRow {
                    host_labels: vec!["Test Host".into(), "Test Host".into()],
                    ..remote()
                }
            ]),
            None
        );
        assert_eq!(
            pick(&[ProjectRow {
                host_labels: vec!["Test Host".into()],
                ..local()
            }]),
            None
        );
        assert_eq!(pick(&[remote()]), None);
        assert_eq!(pick(&[local(), local()]), None);
        assert_eq!(pick(&[local(), row("Demo Host", false)]), None);
        assert_eq!(pick(&[row("Demo", true)]), None);
        assert_eq!(pick(&[local(), row("Demo2 Host", true)]), None);
        assert_eq!(
            pick(&[ProjectRow {
                description: "Demo Host".into(),
                ..local()
            }]),
            None
        );
    }

    #[test]
    fn only_a_finished_change_with_a_dismiss_action_matches() {
        let title = "Switched “Example” to Opus 5.6, the newer version of Opus 5.5.";
        let buttons = ["Undo", "Dismiss"];
        assert!(claude_finished_notice(title, &buttons));
        for other in [
            "Switch model?",
            "Dismiss",
            "Approve",
            "Switched “Example” to Opus 5.6.",
            &title.replace("5.6", "5.4"),
            &title.replace("Example", ""),
            &title.replace("5.5.", "5.5?"),
        ] {
            assert!(!claude_finished_notice(other, &buttons));
        }
        for archived in [
            "Archived session",
            "Archived 1 session",
            "Archived 72 sessions",
        ] {
            assert!(claude_finished_notice(archived, &buttons));
        }
        for other in [
            "Archived 0 sessions",
            "Archived +2 sessions",
            "Archived 2 session",
            "Archived 72 sessions?",
            "Archived project",
            "Archive 72 sessions",
            "Deleted 2 sessions",
        ] {
            assert!(!claude_finished_notice(other, &buttons), "{other}");
        }
        assert!(!claude_finished_notice(title, &["Confirm", "Dismiss"]));
        assert!(!claude_finished_notice(
            title,
            &["Undo", "Dismiss", "Allow"]
        ));
    }

    #[test]
    fn a_notice_is_recognized_in_front_of_a_stack_and_inside_it() {
        assert!(claude_notice_layout(6, 2) && claude_notice_layout(5, 1));
        for other in [(6, 1), (5, 2), (7, 2), (4, 1)] {
            assert!(!claude_notice_layout(other.0, other.1));
        }
    }

    #[test]
    fn a_foreground_handoff_stops_on_input_or_an_unexpected_owner() {
        use crate::local_input::Owner;
        assert!(!handoff_arrived(1, 2, Owner::Process(1), false).unwrap());
        assert!(handoff_arrived(1, 2, Owner::Process(2), false).unwrap());
        for front in [
            Owner::Process(1),
            Owner::Process(2),
            Owner::Process(3),
            Owner::Unknown,
        ] {
            assert!(handoff_arrived(1, 2, front, true).is_err());
        }
        assert!(handoff_arrived(1, 2, Owner::Process(3), false).is_err());
    }

    #[test]
    fn codex_picker_distinguishes_navigation_from_destination_evidence() {
        assert!(CodexPicker::home_heading("What should we build?", || true));
        assert!(!CodexPicker::home_heading("What should we build?", || {
            false
        }));
        assert!(!CodexPicker::home_heading("Build?", || true));
        assert!(CodexPicker::home_heading("What should we build in", || {
            false
        }));
        assert_eq!(
            CodexPicker::from_label("Choose project"),
            Some(CodexPicker::Empty)
        );
        assert_eq!(
            CodexPicker::from_label("Change project: Example"),
            Some(CodexPicker::Selected("Example".into()))
        );
        assert_eq!(CodexPicker::from_label("Change project: "), None);
        assert_eq!(CodexPicker::from_label("Choose project Example"), None);
    }

    #[test]
    fn project_admission_distinguishes_an_unlisted_root_from_an_ambiguous_label() {
        let state = absolute_json(serde_json::json!({"local-projects":{
            "1":{"name":"Work","rootPaths":["/first"]},
            "2":{"name":"Work","rootPaths":["/second"]},
            "3":{"name":"Other","rootPaths":["/other"]}}}));
        let state = serde_json::to_vec(&state).unwrap();
        let require = |cwd: &str| require_codex_project(&state, Path::new(&absolute(cwd)));
        assert_eq!(require("/other").unwrap(), "Other");
        assert!(matches!(require("/first"), Err(Error::Conflict(_))));
        assert!(matches!(require("/absent"), Err(Error::Invalid(_))));
    }
    #[test]
    fn covered_project_focus_requires_the_unique_frontmost_main_window() {
        use crate::local_input::Owner::*;
        let valid = |owner, front, windows: &[u8], focus| {
            covered_project_window(7, owner, front, windows, Some(&1), focus)
        };
        assert!(valid(Process(7), true, &[1], Some(&1)));
        assert!(!valid(Process(8), true, &[1], Some(&1)));
        assert!(!valid(Unknown, true, &[1], Some(&1)));
        assert!(!valid(Process(7), false, &[1], Some(&1)));
        assert!(!valid(Process(7), true, &[1, 2], Some(&1)));
        assert!(!valid(Process(7), true, &[1], None));
        assert!(!valid(Process(7), true, &[1], Some(&2)));
        assert!(!valid(Process(7), true, &[2], Some(&2)));
    }

    #[test]
    fn covered_codex_keeps_lease_input_scope_and_the_background_owner() {
        use crate::local_input::Owner;
        use NativeConsole::*;
        let mode = NativeConsole::for_creation(true, Some(9), Owner::Process(7));
        assert_eq!(mode, Background(7));
        assert!(!mode.target_scoped_input(true));
        assert!(mode.creation_focus_holds(true, Background(7)));
        for changed in [Background(8), Provider, Waiting] {
            assert!(!mode.creation_focus_holds(true, changed));
        }
        assert!(mode.check_wait("codex").is_err());
        assert_eq!(
            NativeConsole::for_creation(true, Some(9), Owner::Unknown),
            Waiting
        );
        assert_eq!(
            NativeConsole::for_creation(true, Some(9), Owner::Process(9)),
            Provider
        );
        assert_eq!(
            NativeConsole::for_creation(true, None, Owner::Process(7)),
            Covered
        );
        assert_eq!(
            NativeConsole::for_creation(true, Some(9), Owner::Process(7)),
            Background(7)
        );
        assert!(mode.target_scoped_input(false));
        assert!(mode.creation_focus_holds(false, Background(8)));
    }

    /// Issue 6: the menu opened, but Muster only looked under a group titled
    /// "Local" and reported that the picker never opened (ADR 0007).
    #[test]
    fn grouped_environment_picker_opens_once_and_excludes_other_machines_and_recents() {
        use EnvironmentStep::*;
        let item = |group: &str, labels: &[&str]| EnvironmentItem {
            group: Some(group.into()),
            labels: labels.iter().map(|s| s.to_string()).collect(),
        };
        let mut menu = vec![
            item("Recent", &["Example"]),
            item("Environment: Current", &["Folders"]),
            item("Environment: Current", &["Repositories"]),
            item("Environment: Current", &["Environments"]),
            item("Environment: Current", &["Open a folder"]),
        ];
        assert_eq!(claude_environment_step(&menu, "Example", false), Expand(3));
        assert_eq!(claude_environment_step(&menu, "Example", true), Wait);
        menu.push(item("Other machines", &["Example"]));
        assert_eq!(claude_environment_step(&menu, "Example", true), Wait);
        menu.push(item(
            "Environments",
            &["Example local path", "Example", "/srv/demo"],
        ));
        assert_eq!(claude_environment_step(&menu, "Example", true), Press(6));
        assert_eq!(claude_environment_step(&menu, "Folders", true), Wait);
        assert_eq!(claude_environment_step(&menu, "Environments", true), Wait);
        menu.push(item("Environments", &["Example"]));
        assert_eq!(claude_environment_step(&menu, "Example", true), Ambiguous);
        menu.push(item("Environment: Current", &["Environments"]));
        assert_eq!(claude_environment_step(&menu, "Example", false), Ambiguous);
    }

    #[test]
    fn the_local_environment_is_found_whatever_its_group_is_called() {
        use EnvironmentStep::*;
        let item = |group: Option<&str>, labels: &[&str]| EnvironmentItem {
            group: group.map(str::to_owned),
            labels: labels.iter().map(|l| (*l).to_owned()).collect(),
        };
        // No group, an untitled list, or a group the app renamed.
        for group in [None, Some("Local"), Some("Environments"), Some("本地")] {
            let menu = [
                item(group, &["This computer"]),
                item(group, &["WS", "~/srv/ws-1"]),
            ];
            assert_eq!(claude_environment_step(&menu, "WS", false), Press(1));
        }
        // A cloud, remote or SSH environment of the same name never counts.
        for remote in ["Cloud", "Remote Control", "SSH"] {
            let menu = [item(Some(remote), &["WS"])];
            assert_eq!(claude_environment_step(&menu, "WS", false), Wait);
            let menu = [item(Some(remote), &["WS"]), item(None, &["WS"])];
            assert_eq!(claude_environment_step(&menu, "WS", false), Press(1));
        }
        // Two local items: a group titled Local settles it, else nothing.
        let menu = [item(Some("Recent"), &["WS"]), item(Some("Local"), &["WS"])];
        assert_eq!(claude_environment_step(&menu, "WS", false), Press(1));
        let menu = [item(None, &["WS"]), item(Some("Recent"), &["WS"])];
        assert_eq!(claude_environment_step(&menu, "WS", false), Ambiguous);
        // A folded list is shown once, then the menu waits.
        let menu = [item(None, &["Other"]), item(None, &["More 3"])];
        assert_eq!(claude_environment_step(&menu, "WS", false), Expand(1));
        assert_eq!(claude_environment_step(&menu, "WS", true), Wait);
        let menu = [item(Some("Cloud"), &["More 2"])];
        assert_eq!(claude_environment_step(&menu, "WS", false), Wait);
        // A closed menu and an exact name only.
        assert_eq!(claude_environment_step(&[], "WS", false), Wait);
        let menu = [item(None, &["WS-2", "ws"])];
        assert_eq!(claude_environment_step(&menu, "WS", false), Wait);
    }

    #[test]
    fn a_claude_environment_names_its_main_folder() {
        let state = |presets: &str| {
            let state = format!(
                r#"{{"byAccount":{{"a":{{"presets":[{presets}]}},"b":{{"builtIns":{{}}}}}}}}"#
            );
            absolute_json(serde_json::from_str(&state).unwrap()).to_string()
        };
        let ws = absolute("/srv/multica/ws-1");
        let ws = Path::new(&ws);
        let own = r#"{"name":"WS","target":{"kind":"local","cwd":"/srv/multica/ws-1"}}"#;
        assert_eq!(
            claude_environment(state(own).as_bytes(), ws).as_deref(),
            Some("WS")
        );
        let empty_extra = r#"{"name":"WS","target":{"kind":"local","cwd":"/srv/multica/ws-1","additionalFolders":[]}}"#;
        assert_eq!(
            claude_environment(state(empty_extra).as_bytes(), ws).as_deref(),
            Some("WS")
        );
        // Extra folders are attached to the session; its folder is the main one.
        let extra = r#"{"name":"WS","target":{"kind":"local","cwd":"/srv/multica/ws-1","additionalFolders":["/srv/x","/srv/y"]}}"#;
        assert_eq!(
            claude_environment(state(extra).as_bytes(), ws).as_deref(),
            Some("WS")
        );
        // Only the main folder names the environment, never an extra one.
        assert_eq!(
            claude_environment(state(extra).as_bytes(), Path::new(&absolute("/srv/x"))),
            None
        );
        for presets in [
            // Another folder, a remote target, no name.
            r#"{"name":"WS","target":{"kind":"local","cwd":"/srv/multica/ws-2"}}"#,
            r#"{"name":"WS","target":{"kind":"ssh","cwd":"/srv/multica/ws-1"}}"#,
            r#"{"name":"WS","target":{"kind":"ssh","cwd":"/srv/multica/ws-1","additionalFolders":["/srv/x"]}}"#,
            r#"{"target":{"kind":"local","cwd":"/srv/multica/ws-1"}}"#,
            r#"{"name":"This computer","target":{"kind":"local","cwd":"/srv/multica/ws-1"}}"#,
            r#"{"name":"This computer","target":{"kind":"local","cwd":"/srv/multica/ws-1","additionalFolders":["/srv/x"]}}"#,
            // The same name on another folder, or two names for the folder.
            &format!(r#"{own},{{"name":"WS","target":{{"kind":"local","cwd":"/srv/other"}}}}"#),
            &format!(r#"{extra},{{"name":"WS","target":{{"kind":"local","cwd":"/srv/other"}}}}"#),
            &format!(
                r#"{own},{{"name":"WS2","target":{{"kind":"local","cwd":"/srv/multica/ws-1"}}}}"#
            ),
            &format!(
                r#"{extra},{{"name":"WS2","target":{{"kind":"local","cwd":"/srv/multica/ws-1","additionalFolders":["/srv/z"]}}}}"#
            ),
        ] {
            assert_eq!(
                claude_environment(state(presets).as_bytes(), ws),
                None,
                "{presets}"
            );
        }
        assert_eq!(claude_environment(b"not json", ws), None);
        assert_eq!(
            claude_environment(state(own).as_bytes(), Path::new("srv/multica/ws-1")),
            None
        );
    }

    #[test]
    fn multica_sessions_live_in_the_workspace_folder() {
        let run = "6df77065-0000-4000-8000-000000000001";
        let workdir = absolute("/srv/multica/ws-1/6df77065/workdir");
        let workdir = Path::new(&workdir);
        assert_eq!(
            multica_workspace_directory(workdir, run),
            Some(Path::new(&absolute("/srv/multica/ws-1")))
        );
        for other in [
            absolute("/srv/multica/ws-1/6df77066/workdir"),
            absolute("/srv/multica/ws-1/6df77065/work"),
            absolute("/srv/multica/ws-1/../6df77065/workdir"),
            "srv/multica/ws-1/6df77065/workdir".into(),
            absolute("/6df77065/workdir"),
        ] {
            assert_eq!(multica_workspace_directory(Path::new(&other), run), None);
        }
        assert_eq!(multica_workspace_directory(workdir, "short"), None);
        let dir = workdir.to_str().unwrap();
        let prompt = multica_workspace_prompt(dir, "## Task\n\nDo it.");
        assert!(prompt.starts_with(&format!(
            "This Multica task's working directory is {}",
            absolute("/srv/")
        )));
        assert_eq!(
            strip_multica_workspace_brief(dir, &prompt),
            Some("## Task\n\nDo it.")
        );
        assert_eq!(strip_multica_workspace_brief("/other", &prompt), None);
        assert_eq!(strip_multica_workspace_brief(dir, "## Task"), None);
        // Codex records the whole submission in its composer form, which
        // reverses to the original before the brief is removed.
        let recorded = codex_composer_record(&prompt);
        let original = codex_composer_original(&recorded).unwrap();
        assert_eq!(
            strip_multica_workspace_brief(dir, &original),
            Some("## Task\n\nDo it.")
        );
    }

    #[test]
    fn desktop_receipt_requires_the_complete_expected_input() {
        let prompt = "## Task\n\nRead `x` and **return** <one>.";
        let record = "\\## Task\\\n\\\nRead \\`x\\` and \\*\\*return\\*\\* \\<one>.\n";
        assert_eq!(
            codex_composer_original(record.trim_end()).as_deref(),
            Some(prompt)
        );
        assert!(codex_composer_original("unrelated\\#text").is_none());
        assert!(first_prompt_matches("codex", record, prompt));
        assert!(!first_prompt_matches("claude", record, prompt));
        assert!(!first_prompt_matches("codex", record, "## Task"));
        assert!(!first_prompt_matches(
            "codex",
            &format!("extra{record}"),
            prompt
        ));
    }

    #[test]
    fn background_or_unknown_focus_never_admits_foreground_work() {
        use crate::local_input::Owner::*;
        use NativeConsole::*;
        assert_eq!(
            NativeConsole::observe(false, Some(2), Process(1)),
            Background(1)
        );
        assert_eq!(NativeConsole::observe(false, Some(2), Process(2)), Provider);
        for owner in [Nobody, Unknown] {
            assert_eq!(NativeConsole::observe(false, Some(2), owner), Waiting);
        }
        assert_eq!(NativeConsole::observe(false, None, Process(1)), Waiting);
        assert_eq!(NativeConsole::observe(true, None, Nobody), Covered);
    }

    #[test]
    fn a_background_creation_stops_only_when_the_provider_or_nobody_is_in_front() {
        use NativeConsole::*;
        assert!(Background(7).creation_continues(Background(7)));
        assert!(Background(7).creation_continues(Background(8)));
        for now in [Provider, Waiting, Covered] {
            assert!(!Background(7).creation_continues(now));
        }
        assert!(Covered.creation_continues(Covered));
        for now in [Provider, Waiting, Background(7)] {
            assert!(!Covered.creation_continues(now));
        }
    }

    #[test]
    fn session_navigation_binds_the_observed_console_at_dispatch() {
        use NativeConsole::*;
        for before in [Waiting, Provider, Background(7), Background(8), Covered] {
            for now in [Waiting, Provider, Background(7), Background(8), Covered] {
                assert_eq!(
                    before.check_navigation(now).is_ok(),
                    before == now && before != Waiting
                );
            }
        }
    }

    #[test]
    fn a_provider_in_front_can_prepare_after_the_window_quiet_check() {
        use NativeConsole::*;
        for mode in [Provider, Covered, Background(3)] {
            assert!(mode.may_create());
        }
        assert!(!Waiting.may_create());
        assert!(Provider.check_wait("codex").is_ok());
        assert!(Background(3).check_wait("codex").is_err());
    }

    #[test]
    fn only_the_allocated_window_in_the_same_process_is_reused() {
        let pin = CreationWindow::new(10, 20, 2);
        for windows in [[1, 2], [2, 1], [3, 2]] {
            assert_eq!(pin.live(10, 20, &windows), Some(&2));
        }
        assert_eq!(pin.live(10, 20, &[1]), None);
        assert_eq!(pin.live(10, 21, &[2]), None);
        assert_eq!(pin.live(11, 20, &[2]), None);
    }

    #[test]
    fn only_new_or_proved_activation_windows_are_eligible() {
        assert_eq!(
            session_window(&[1], &[1], &[1, 2], true, None).unwrap(),
            Some(2)
        );
        assert_eq!(
            session_window(&[], &[2], &[2], true, None).unwrap(),
            Some(2)
        );
        assert_eq!(session_window(&[], &[2], &[2], false, None).unwrap(), None);
        assert_eq!(session_window(&[2], &[2], &[2], true, None).unwrap(), None);
        assert_eq!(
            session_window(&[], &[1, 2], &[1, 2], true, None).unwrap(),
            None
        );
        assert_eq!(session_window(&[], &[2], &[], true, None).unwrap(), None);
        assert!(session_window(&[1], &[1], &[1, 2, 3], true, None).is_err());
        assert_eq!(
            session_window(&[1, 2], &[1, 2], &[1, 2], true, Some(&2)).unwrap(),
            Some(2)
        );
        assert_eq!(
            session_window(&[1], &[1], &[1], true, Some(&2)).unwrap(),
            None
        );
        assert_eq!(
            session_window(&[1, 2], &[1, 2], &[1], true, Some(&2)).unwrap(),
            None
        );
        assert!(session_window(&[1], &[1], &[1, 2, 3], true, Some(&1)).is_err());
        assert_eq!(
            session_window(&[1], &[1], &[1, 2], true, Some(&1)).unwrap(),
            Some(2)
        );
    }
    #[test]
    fn directory_labels_require_the_entire_authorized_path() {
        let home = Path::new("/tmp/native-fixture/home");
        let cwd = home.join("Documents/Multica/task");
        assert!(directory_label_matches(
            cwd.to_str().unwrap(),
            &cwd,
            Some(home)
        ));
        assert!(directory_label_matches(
            "~/Documents/Multica/task",
            &cwd,
            Some(home)
        ));
        for bad in [
            "task",
            "Multica/task",
            "~/task",
            "~/Documents/Multica/task-other",
            "/tmp/native-fixture/other/Documents/Multica/task",
        ] {
            assert!(!directory_label_matches(bad, &cwd, Some(home)));
        }
        assert!(!directory_label_matches(
            "~/Documents/Multica/task",
            &cwd,
            None
        ));
    }
    #[cfg(unix)]
    #[test]
    fn standalone_script_cli_is_available_only_when_executable() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("codex");
        std::fs::write(&path, "#!/usr/bin/env node\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!executable(&path));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(executable(&path));
        assert!(!executable(dir.path()));
    }
    #[test]
    fn installed_always_selects_desktop_even_with_cli() {
        for cli in [None, Some(PathBuf::from("/bin/cli"))] {
            assert_eq!(destination(Some(true), cli).unwrap(), Destination::Desktop);
        }
        assert!(destination(None, Some(PathBuf::from("/bin/cli"))).is_err());
        assert_eq!(
            destination(Some(false), None).unwrap(),
            Destination::Unavailable
        );
        assert_eq!(
            destination(Some(false), Some("/bin/cli".into())).unwrap(),
            Destination::Cli("/bin/cli".into())
        );
    }
    #[test]
    fn route_names_round_trip_and_unknown_names_are_not_auto() {
        for kind in RouteKind::ALL {
            assert_eq!(RouteKind::parse(kind.name()), Some(kind));
        }
        assert_eq!(RouteKind::parse(""), Some(RouteKind::Auto));
        assert_eq!(RouteKind::parse("future-route"), None);
        assert_eq!(RouteKind::parse("Desktop"), None);
    }

    /// Native and script executables in a temporary directory.
    #[cfg(unix)]
    struct Fixtures {
        dir: tempfile::TempDir,
        cli: PathBuf,
        orca: PathBuf,
        script: PathBuf,
    }

    #[cfg(unix)]
    fn fixtures() -> Fixtures {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str, bytes: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path
        };
        let cli = file("fixture-cli", b"\xcf\xfa\xed\xfe");
        let orca = file("fixture-orca-codex", b"\xcf\xfa\xed\xfe");
        let script = file("fixture-script", b"#!/bin/sh\n");
        Fixtures {
            dir,
            cli,
            orca,
            script,
        }
    }

    #[cfg(unix)]
    fn inventory(desktop: Option<bool>, cli: Option<&Path>, orca: Option<&Path>) -> Inventory {
        Inventory {
            desktop,
            cli: cli.map(Path::to_path_buf),
            orca: orca.map(Path::to_path_buf),
            catboss_port: Ok(3425),
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_auto_route_is_the_desktop_first_policy_over_a_native_cli() {
        let f = fixtures();
        for desktop in [Some(true), Some(false), None] {
            for cli in [None, Some(f.cli.as_path())] {
                let host = inventory(desktop, cli, Some(&f.orca));
                let auto = route_destination(&Route::default(), &host);
                let policy = destination(desktop, cli.map(Path::to_path_buf));
                assert_eq!(auto.is_ok(), policy.is_ok());
                if let (Ok(auto), Ok(policy)) = (auto, policy) {
                    assert_eq!(auto, policy);
                }
            }
        }
        // A script CLI cannot be pinned, so no route selects it.
        let script = inventory(Some(false), Some(&f.script), None);
        assert_eq!(
            route_destination(&Route::default(), &script).unwrap(),
            Destination::Unavailable
        );
    }

    #[cfg(unix)]
    #[test]
    fn an_explicit_route_never_falls_back_to_another_runtime() {
        let f = fixtures();
        let route = |kind| Route {
            kind,
            catboss_model: "example/coding".into(),
            ..Default::default()
        };
        let installed = inventory(Some(true), Some(&f.cli), Some(&f.orca));
        assert_eq!(
            route_destination(&route(RouteKind::Cli), &installed).unwrap(),
            Destination::Cli(f.cli.clone())
        );
        assert_eq!(
            route_destination(&route(RouteKind::Orca), &installed).unwrap(),
            Destination::Cli(f.orca.clone())
        );
        assert_eq!(
            route_destination(&route(RouteKind::Catboss), &installed).unwrap(),
            Destination::Gateway {
                program: f.cli.clone(),
                model: "example/coding".into()
            }
        );
        let bare = inventory(Some(false), None, None);
        for kind in [
            RouteKind::Desktop,
            RouteKind::Cli,
            RouteKind::Orca,
            RouteKind::Catboss,
            RouteKind::Custom,
        ] {
            assert_eq!(
                route_destination(&route(kind), &bare).unwrap(),
                Destination::Unavailable,
                "{kind:?}"
            );
        }
        // An app-only host does not send a CLI route to the app.
        let app_only = inventory(Some(true), None, None);
        assert_eq!(
            route_destination(&route(RouteKind::Cli), &app_only).unwrap(),
            Destination::Unavailable
        );
        // A stored CatBoss route whose model is no longer acceptable is refused.
        let mut stale = route(RouteKind::Catboss);
        stale.catboss_model = "-x".into();
        assert_eq!(
            route_destination(&stale, &installed).unwrap(),
            Destination::Unavailable
        );
        assert!(
            route_destination(&route(RouteKind::Desktop), &inventory(None, None, None)).is_err()
        );
    }

    #[cfg(unix)]
    #[test]
    fn catboss_needs_a_native_cli_and_a_valid_gateway_port() {
        let f = fixtures();
        let catboss = Route {
            kind: RouteKind::Catboss,
            catboss_model: "example/coding".into(),
            ..Default::default()
        };
        // A script CLI is neither accepted nor used: its pin could not be read.
        for cli in [None, Some(f.script.as_path())] {
            let host = inventory(Some(true), cli, None);
            assert!(matches!(host.catboss(), Err(None)));
            assert!(validate_route("claude", catboss.clone(), &host).is_err());
            assert_eq!(
                route_destination(&catboss, &host).unwrap(),
                Destination::Unavailable
            );
            for kind in [RouteKind::Cli, RouteKind::Auto] {
                let route = Route {
                    kind,
                    ..Default::default()
                };
                assert_ne!(
                    route_destination(&route, &host).unwrap(),
                    Destination::Cli(f.script.clone())
                );
            }
            assert!(
                validate_route(
                    "claude",
                    Route {
                        kind: RouteKind::Cli,
                        ..Default::default()
                    },
                    &host
                )
                .is_err()
            );
        }
        // An invalid gateway port refuses the route and every new task on it.
        let mut host = inventory(Some(true), Some(&f.cli), None);
        host.catboss_port = Err("MUSTER_CATBOSS_PORT must be a port from 1 to 65535".into());
        assert_eq!(
            host.catboss(),
            Err(Some("MUSTER_CATBOSS_PORT must be a port from 1 to 65535"))
        );
        let refused = validate_route("codex", catboss.clone(), &host).unwrap_err();
        assert!(format!("{refused:?}").contains("MUSTER_CATBOSS_PORT"));
        assert_eq!(
            route_destination(&catboss, &host).unwrap(),
            Destination::Unavailable
        );
        host.catboss_port = Ok(3425);
        assert_eq!(host.catboss(), Ok((f.cli.as_path(), 3425)));
        assert!(validate_route("codex", catboss.clone(), &host).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn routes_are_validated_against_the_host_and_stored_without_unused_fields() {
        let f = fixtures();
        let native = f.cli.clone();
        let host = inventory(Some(false), Some(&f.cli), None);
        let request = |kind, model: &str, path: &Path| Route {
            kind,
            catboss_model: model.into(),
            custom_path: path.to_path_buf(),
        };

        let stored = validate_route(
            "codex",
            request(RouteKind::Catboss, "example/coding", &native),
            &host,
        )
        .unwrap();
        assert_eq!(stored.catboss_model, "example/coding");
        assert_eq!(stored.custom_path, PathBuf::new());
        let stored = validate_route(
            "claude",
            request(RouteKind::Custom, "unused", &native),
            &host,
        )
        .unwrap();
        assert_eq!(stored.custom_path, native);
        assert!(stored.catboss_model.is_empty());
        assert_eq!(
            validate_route("codex", request(RouteKind::Auto, "x", &native), &host).unwrap(),
            Route::default()
        );

        for (provider, route) in [
            ("kiro", request(RouteKind::Auto, "", Path::new(""))),
            ("codex", request(RouteKind::Desktop, "", Path::new(""))),
            ("codex", request(RouteKind::Orca, "", Path::new(""))),
            ("claude", request(RouteKind::Orca, "", Path::new(""))),
            ("codex", request(RouteKind::Catboss, "", Path::new(""))),
            (
                "codex",
                request(RouteKind::Catboss, "two words", Path::new("")),
            ),
            (
                "codex",
                request(RouteKind::Custom, "", Path::new("relative/codex")),
            ),
            ("codex", request(RouteKind::Custom, "", &f.script)),
            (
                "codex",
                request(RouteKind::Custom, "", &f.dir.path().join("missing")),
            ),
            ("codex", request(RouteKind::Custom, "", f.dir.path())),
        ] {
            assert!(
                validate_route(provider, route.clone(), &host).is_err(),
                "{provider} {route:?}"
            );
        }
        let no_cli = inventory(Some(true), None, Some(&f.orca));
        for kind in [RouteKind::Cli, RouteKind::Catboss] {
            assert!(
                validate_route("codex", request(kind, "example/coding", &native), &no_cli).is_err()
            );
        }
        assert!(validate_route("codex", request(RouteKind::Orca, "", &native), &no_cli).is_ok());
        assert!(validate_route("codex", request(RouteKind::Desktop, "", &native), &no_cli).is_ok());
        // A custom executable that later becomes a script is not launched.
        let custom = request(RouteKind::Custom, "", &native);
        assert_eq!(
            route_destination(&custom, &host).unwrap(),
            Destination::Cli(native.clone())
        );
        std::fs::write(&native, "#!/bin/sh\n").unwrap();
        assert_eq!(
            route_destination(&custom, &host).unwrap(),
            Destination::Unavailable
        );
    }

    #[test]
    fn orca_offers_only_codex_and_only_while_installed() {
        for (provider, installed) in [
            ("claude", Some(true)),
            ("codex", Some(false)),
            ("codex", None),
        ] {
            assert_eq!(orca_cli(provider, installed), None, "{provider}");
        }
    }

    #[test]
    fn owner_scoped_project_needs_one_consistent_record_and_exact_path() {
        let (work, elsewhere) = (absolute("/tmp/test-work"), absolute("/tmp/other"));
        let (work, elsewhere) = (Path::new(&work), Path::new(&elsewhere));
        let mut state = serde_json::json!({
            "electron-owner-value:selected-project:fixture": {"type":"local","projectId":"p"},
            "local-projects":{"p":{"id":"p","name":"Task","rootPaths":[work]}}
        });
        let matches = |s: &serde_json::Value| {
            let bytes = serde_json::to_vec(s).unwrap();
            selected_codex_directory(&bytes, work) && codex_project(&bytes, "Task", work).is_some()
        };
        let bytes = serde_json::to_vec(&state).unwrap();
        assert_eq!(codex_sidebar_project(&bytes, work).as_deref(), Some("Task"));
        let mut duplicate = state.clone();
        duplicate["local-projects"]["other"] =
            serde_json::json!({"name":"Task","rootPaths":[absolute("/tmp/elsewhere")]});
        assert!(codex_sidebar_project(&serde_json::to_vec(&duplicate).unwrap(), work).is_none());
        assert!(matches(&state));
        for (state, dir, listed) in [
            (&state, work, Some(true)),
            (&duplicate, work, Some(true)),
            (&state, elsewhere, Some(false)),
        ] {
            let bytes = serde_json::to_vec(state).unwrap();
            assert_eq!(codex_lists_directory(&bytes, dir), listed);
        }
        assert_eq!(codex_lists_directory(b"{}", work), None);
        assert!(!selected_codex_directory(
            &serde_json::to_vec(&state).unwrap(),
            elsewhere
        ));
        state["selected-project"] = serde_json::json!({"type":"local","projectId":"other"});
        assert!(!matches(&state));
        state.as_object_mut().unwrap().remove("selected-project");
        state["electron-owner-value:selected-project:another"] =
            state["electron-owner-value:selected-project:fixture"].clone();
        assert!(!matches(&state));
    }

    #[test]
    fn navigation_requires_one_exact_root_and_unique_registry_label() {
        let cwd = absolute("/srv/work");
        let first = serde_json::json!({"name":"Example","rootPaths":["/srv/work"]});
        let resolve = |projects| {
            let state = absolute_json(serde_json::json!({"local-projects": projects}));
            codex_sidebar_project(&serde_json::to_vec(&state).unwrap(), Path::new(&cwd))
        };
        assert_eq!(
            resolve(serde_json::json!({"a":first})).as_deref(),
            Some("Example")
        );
        for projects in [
            serde_json::json!({}),
            serde_json::json!({"a":{"name":"work","rootPaths":["/tmp/work"]}}),
            serde_json::json!({"a":{"name":"Example","rootPaths":["/srv/work","/srv/extra"]}}),
            serde_json::json!({"a":first,"b":{"name":"Other","rootPaths":["/srv/work"]}}),
            serde_json::json!({"a":first,"b":{"name":"Example","rootPaths":["/tmp/work"]}}),
        ] {
            assert_eq!(resolve(projects), None);
        }
    }

    #[test]
    fn project_requires_selected_identity_and_exact_single_root() {
        let cwd = absolute("/tmp/one/workdir");
        let cwd = Path::new(&cwd);
        let base = absolute_json(serde_json::json!({
            "selected-project": {"type": "local", "projectId": "one"},
            "local-projects": {
                "one": {"id":"one", "name":"workdir", "rootPaths":["/tmp/one/workdir"]},
                "two": {"id":"two", "name":"workdir", "rootPaths":["/tmp/two/workdir"]}
            }
        }));
        let proof =
            |j: &serde_json::Value| codex_project(&serde_json::to_vec(j).unwrap(), "workdir", cwd);
        let first = proof(&base).unwrap();
        for selected in [
            serde_json::Value::Null,
            serde_json::json!({"type":"remote", "projectId":"one"}),
            serde_json::json!({"type":"local", "projectId":"missing"}),
            serde_json::json!({"type":"local", "projectId":"two"}),
            serde_json::json!({"type":"local", "projectId":""}),
        ] {
            let mut changed = base.clone();
            changed["selected-project"] = selected;
            assert!(proof(&changed).is_none());
        }
        for roots in [
            serde_json::json!([]),
            serde_json::json!(["/tmp/two/workdir"]),
            serde_json::json!(["/tmp/one/workdir", "/tmp/two/workdir"]),
        ] {
            let mut changed = base.clone();
            changed["local-projects"]["one"]["rootPaths"] = absolute_json(roots);
            assert!(proof(&changed).is_none());
        }
        for (field, value) in [("name", "other"), ("id", "two")] {
            let mut changed = base.clone();
            changed["local-projects"]["one"][field] = value.into();
            assert!(proof(&changed).is_none());
        }
        let mut changed = base.clone();
        changed["local-projects"]["two"]["rootPaths"] = serde_json::json!([cwd]);
        changed["selected-project"]["projectId"] = "two".into();
        assert_ne!(proof(&changed).unwrap(), first);
        assert!(codex_project(b"invalid", "workdir", cwd).is_none());
        assert!(codex_project(&serde_json::to_vec(&base).unwrap(), "other", cwd).is_none());
    }
}
