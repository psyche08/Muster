//! Submit one ordinary desktop prompt only after verifying the live
//! conversation: the steps of a Windows host's send, the same for each app
//! it drives (ADR 0005). The adapter reads and acts on the window; which
//! app that is, is its profile's data.
use crate::{
    Error,
    ax_engine::{
        capture::{Capture, replay},
        controls, plan,
    },
    claude_identity::{self, Lookup, Unproven},
    control_guard,
    desktop_chat::AxTree,
    native_send, native_sidebar,
    profile::{App, CodePage},
    questions, receipt,
    unconfirmed::{Origin, WriteGuard},
};
use std::{
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

/// Older builds name the menu button. Newer builds use the current title
/// on both the button and its menu. Neither is evidence of thread identity.
pub const CHAT_ACTIONS: [&str; 3] = ["Chat actions", "聊天操作", "对话操作"]; // i18n: Codex menu labels

pub fn thread_headers(
    tree: &crate::desktop_chat::AxTree,
    expandable: impl Fn(usize) -> bool,
) -> Vec<usize> {
    let mut legacy = Vec::new();
    let mut titles = Vec::new();
    let mut marked = Vec::new();
    for (i, node) in tree.nodes.iter().enumerate() {
        if !matches!(node.role.as_str(), "AXButton" | "AXPopUpButton") {
            continue;
        }
        let Some(bar) = tree
            .ancestors(i)
            .map(|a| &tree.nodes[a])
            .find(|n| n.role == "AXToolbar")
        else {
            continue;
        };
        let chat = matches!(
            bar.title.as_str(),
            "Chat toolbar" | "聊天工具栏" | "对话工具栏" // i18n: Codex toolbar labels
        );
        if chat
            && node
                .classes
                .split_ascii_whitespace()
                .any(|c| c == "text-conversation-title")
        {
            marked.push(i);
        }
        if node.enabled && !node.title.trim().is_empty() {
            if CHAT_ACTIONS.contains(&node.title.as_str()) {
                legacy.push(i);
            } else if chat {
                titles.push(i);
            }
        }
    }
    // A second expandable toolbar action can sit alongside the title.
    // Never substitute that action while the marked title is re-rendering.
    if !marked.is_empty() {
        if let [i] = marked.as_slice() {
            let node = &tree.nodes[*i];
            if !node.enabled || node.title.trim().is_empty() || !expandable(*i) {
                return Vec::new();
            }
        }
        return marked;
    }
    if !legacy.is_empty() {
        return legacy;
    }
    titles.retain(|i| expandable(*i));
    titles
}

/// The conversation a send or an answer goes to: its app and session, the
/// link that asks the app to open it, and how the address a window shows
/// proves that it is the one.
#[derive(Clone, Debug)]
pub struct Conversation {
    app: &'static App,
    session: String,
    route: String,
    /// The app's own list of its desktop conversations, for an app whose
    /// page names one of those (`CodePage::DesktopId`).
    registry: Option<PathBuf>,
}

impl Conversation {
    /// `session` of `app`, as this user's desktop app knows it. Refuses a
    /// session the app has no conversation for.
    pub fn of(app: &'static App, session: &str) -> Result<Self, Error> {
        let registry = match app.controls.and_then(|controls| controls.pages.code) {
            Some(CodePage::DesktopId) => crate::claude::desktop_registry(),
            _ => None,
        };
        Self::within(app, session, registry)
    }

    /// [`Conversation::of`] with the app's list at `registry`.
    pub fn within(
        app: &'static App,
        session: &str,
        registry: Option<PathBuf>,
    ) -> Result<Self, Error> {
        let route = match app.controls.and_then(|controls| controls.pages.code) {
            Some(CodePage::Thread) => native_sidebar::exact_session_route(app.provider(), session)
                .ok_or_else(|| {
                    Error::Unavailable(crate::display!(
                        agent_errors::CODEX_DID_NOT_PUBLISH_DESKTOP_THREAD
                    ))
                }),
            Some(CodePage::DesktopId) => {
                let own = match registry.as_deref() {
                    Some(root) => match claude_identity::lookup_desktop(root, session) {
                        // What the read that ran out of time parsed is kept,
                        // so the next one goes further (ADR 0009).
                        Lookup::Unproven(Unproven::Budget) => {
                            claude_identity::lookup_desktop(root, session)
                        }
                        found => found,
                    },
                    None => Lookup::Absent,
                };
                if own.clone().resolved().is_none() {
                    log::warn!(
                        "{} desktop has no conversation to open registry={}",
                        app.app.source_label,
                        own.name()
                    );
                }
                own.resolved()
                    .and_then(|id| native_sidebar::exact_session_route(app.provider(), &id))
                    .ok_or_else(|| {
                        Error::Unavailable(crate::display!(
                            agent_errors::DESKTOP_APP_LISTS_NO_CONVERSATION,
                            app = app.app.source_label
                        ))
                    })
            }
            None => Err(Error::Unavailable(crate::display!(
                agent_errors::DESKTOP_APP_LISTS_NO_CONVERSATION,
                app = app.app.source_label
            ))),
        }?;
        Ok(Self {
            app,
            session: session.to_owned(),
            route,
            registry,
        })
    }

    pub fn app(&self) -> &'static App {
        self.app
    }

    /// How users and the log know the app.
    pub fn name(&self) -> &'static str {
        self.app.app.source_label
    }

    pub fn session(&self) -> &str {
        &self.session
    }

    /// The link that asks the app to open the conversation.
    pub fn route(&self) -> &str {
        &self.route
    }

    /// Whether `address` is this conversation's. The app's list is asked
    /// each time: it may name another session meanwhile.
    pub fn shown_by(&self, address: &str) -> bool {
        let shown = match self.app.controls.and_then(|controls| controls.pages.code) {
            Some(CodePage::Thread) => native_sidebar::codex_thread_id(address),
            Some(CodePage::DesktopId) => self
                .registry
                .as_deref()
                .zip(claude_identity::session_from_url(address))
                .and_then(|(root, id)| claude_identity::cli_for_desktop(root, &id)),
            None => None,
        };
        shown.is_some_and(|shown| shown.eq_ignore_ascii_case(&self.session))
    }
}

/// Each observation and OS operation belongs to the same signed process,
/// window and physical input generation.
pub trait Window {
    type Editor;
    type Submit;
    fn check(&self) -> Result<(), Error>;
    /// Whether the window shows `to` on screen now. Only an adapter that
    /// reads this without a press, a menu or the clipboard answers; then
    /// the app is not asked to open what it already shows, which would
    /// bring its window to the front (ADR 0005).
    fn already_shows(&self, _to: &Conversation) -> Result<bool, Error> {
        Ok(false)
    }
    fn navigate(&self, route: &str) -> Result<(), Error>;
    /// The address of the conversation the window shows.
    fn thread_link(&self) -> Result<String, Error>;
    fn editor(&self) -> Result<(Self::Editor, String), Error>;
    fn write(&self, editor: &Self::Editor, text: &str) -> Result<(), Error>;
    /// Take back `text` that this send wrote, when the composer still holds
    /// exactly it (ADR 0005). It acts even after local input, which is
    /// why the send stopped: input that changed the composer leaves it as
    /// it is.
    fn clear(&self, editor: &Self::Editor, text: &str) -> Result<(), Error>;
    fn submit_control(&self, editor: &Self::Editor, text: &str) -> Result<Self::Submit, Error>;
    /// The last look before the press: whether the control still submits
    /// the prompt. A refusal here is a definite one, and the prompt is taken
    /// back; one inside [`Window::press`] could no longer be told from a
    /// press that was carried out.
    fn still_sends(&self, _control: &Self::Submit) -> Result<(), Error> {
        self.check()
    }
    fn press(&self, control: &Self::Submit) -> Result<(), Error>;
}

fn wrong_thread(to: &Conversation) -> Error {
    Error::Conflict(crate::display!(
        agent_errors::DESKTOP_APP_DID_NOT_OPEN_CONVERSATION,
        app = to.name()
    ))
}

fn exact(window: &impl Window, to: &Conversation) -> Result<(), Error> {
    window.check()?;
    if !to.shown_by(&window.thread_link()?) {
        return Err(wrong_thread(to));
    }
    window.check()
}

/// How long an app may keep showing the previous conversation after it was asked
/// to open another (ADR 0005). The launch returns once Windows hands the
/// link over, before the app has switched threads.
const OPEN_WAIT: Duration = Duration::from_secs(4);
const OPEN_POLL: Duration = Duration::from_millis(150);

/// Wait until the window shows `to` after it was asked to open it.
/// Only another conversation's link is waited out; any other stop the adapter
/// reports, and a failed [`Window::check`], end the wait at once.
pub(crate) fn opened(window: &impl Window, to: &Conversation) -> Result<(), Error> {
    // Unit tests advance one poll at a time. The same deadline and
    // link checks apply regardless of how long the OS deschedules us.
    #[cfg(test)]
    let mut elapsed = Duration::ZERO;
    #[cfg(not(test))]
    let started = Instant::now();
    loop {
        window.check()?;
        if to.shown_by(&window.thread_link()?) {
            return window.check();
        }
        #[cfg(not(test))]
        let elapsed = started.elapsed();
        if elapsed >= OPEN_WAIT {
            return Err(wrong_thread(to));
        }
        #[cfg(not(test))]
        thread::sleep(OPEN_POLL);
        #[cfg(test)]
        {
            elapsed += OPEN_POLL;
        }
    }
}

/// Whether a composer's value holds no draft. An empty ProseMirror
/// composer reads as one line break through Windows UI Automation (ADR
/// 0005), and a draft of nothing but blank lines carries nothing to keep.
pub fn blank(value: &str) -> bool {
    value.trim().is_empty()
}

/// What the user is told about a prompt that was written and not sent:
/// `error`, or that the prompt could not be taken back.
pub fn not_sent(to: &Conversation, error: Error, taken_back: Result<(), Error>) -> Error {
    let Err(left) = taken_back else {
        return error;
    };
    log::warn!(
        "{} desktop kept a prompt it did not send ({error}): {left}",
        to.name()
    );
    Error::Conflict(crate::display!(
        agent_errors::DESKTOP_APP_PROMPT_LEFT,
        app = to.name()
    ))
}

pub fn send(
    window: &impl Window,
    to: &Conversation,
    text: &str,
    source: &receipt::Source,
    pending: &WriteGuard,
) -> Result<(), Error> {
    let text = native_send::composer_text(text, false)?;
    let text = text.as_ref();
    pending.admit()?;
    window.check()?;
    if !window.already_shows(to)? {
        window.navigate(to.route())?;
        opened(window, to)?;
    }
    let (editor, draft) = window.editor()?;
    if !blank(&draft) {
        return Err(Error::Conflict(crate::display!(
            agent_errors::DESKTOP_APP_CONTAINS_DRAFT_PRESERVED,
            app = to.name()
        )));
    }
    window.check()?;
    window.write(&editor, text)?;
    let armed = (|| {
        exact(window, to)?;
        let submit = window.submit_control(&editor, text)?;
        // Not before the control is ready: until then a running turn may
        // record an earlier prompt of the same words.
        let receipt = source(text)?;
        window.still_sends(&submit)?;
        control_guard::delivery_attempt();
        control_guard::check()?;
        let origin = Origin::now("send");
        let token = origin.token();
        pending.arm(origin, Some(receipt), None)?;
        Ok((submit, token))
    })();
    let (submit, token) = match armed {
        Ok(armed) => armed,
        Err(error) => {
            // Nothing was submitted: the prompt must neither linger as a
            // draft nor stop the next send as one.
            return Err(not_sent(to, error, window.clear(&editor, text)));
        }
    };
    let _ = window.press(&submit);
    let deadline = Instant::now() + control_guard::receipt_budget();
    loop {
        if pending.confirmed_operation(&token) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(Error::UnknownOutcome(crate::display!(
                agent_errors::DESKTOP_APP_HAS_NOT_RECORDED_PROMPT,
                app = to.name()
            )));
        }
        thread::sleep(Duration::from_millis(100));
    }
}

/// Where a platform adapter of [`Window`] stopped before submitting (ADR
/// 0005). The user's error names the stage briefly; the adapter's WARN line
/// names the same stage with counts and flags only. Neither ever carries UI
/// text, a title, an address or conversation content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Finding the one verified process of the app and its one window.
    Process,
    /// Asking the provider to open the thread's link.
    Open,
    /// Reading the window's accessibility tree.
    Snapshot,
    /// A dialog covers the window.
    Dialog,
    /// The window's one top-level page.
    Page,
    /// The thread's own link: the page address or the header's Chat
    /// actions menu.
    ThreadLink,
    /// The thread's composer.
    Composer,
    /// The thread layout that holds the composer.
    ThreadLayout,
    /// The composer's footer, which holds Send.
    Footer,
    /// The composer's Send button.
    Submit,
    /// An accessibility call the OS refused.
    Automation,
}

impl Stage {
    /// The stage as the user's error and the log name it.
    pub fn name(self) -> &'static str {
        match self {
            Stage::Process => "app window",
            Stage::Open => "open thread",
            Stage::Snapshot => "window snapshot",
            Stage::Dialog => "dialog",
            Stage::Page => "page",
            Stage::ThreadLink => "thread link",
            Stage::Composer => "composer",
            Stage::ThreadLayout => "thread layout",
            Stage::Footer => "composer footer",
            Stage::Submit => "Send button",
            Stage::Automation => "UI Automation",
        }
    }

    /// Stop here: `detail` says what was found, in counts and flags only.
    pub fn missing(self, detail: impl Into<String>) -> Stop {
        Stop {
            stage: self,
            detail: detail.into(),
            ambiguous: false,
        }
    }

    /// Stop here because `count` candidates matched where one must.
    pub fn ambiguous(self, count: usize) -> Stop {
        Stop {
            stage: self,
            detail: format!("{count} candidates"),
            ambiguous: true,
        }
    }

    /// [`Stage::missing`] as the error an operation in `app` fails with.
    pub fn fail(self, app: &str, detail: impl Into<String>) -> Error {
        self.missing(detail).error(app)
    }
}

/// An adapter's stop: its stage and a content-free detail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stop {
    pub stage: Stage,
    pub detail: String,
    /// More than one candidate matched; otherwise none, or the one found
    /// did not qualify.
    pub ambiguous: bool,
}

impl Stop {
    /// The error the user of `app` sees. Logs the stage once at WARN, so a
    /// host whose log keeps only warnings still says where it stopped.
    pub fn error(self, app: &str) -> Error {
        log::warn!(
            "{} desktop stopped stage={:?} ambiguous={} {}",
            app.to_ascii_lowercase(),
            self.stage.name(),
            self.ambiguous,
            self.detail
        );
        let name = self.stage.name();
        let detail = &self.detail;
        if self.ambiguous {
            return Error::Conflict(crate::display!(
                agent_errors::DESKTOP_APP_CONTROLS_AMBIGUOUS,
                app = app,
                name = name,
                detail = detail
            ));
        }
        Error::Unavailable(match self.stage {
            Stage::Dialog => crate::display!(
                agent_errors::DESKTOP_APP_DIALOG_OPEN,
                app = app,
                detail = detail
            ),
            Stage::Process => crate::display!(
                agent_errors::DESKTOP_APP_NOT_ONE_WINDOW,
                app = app,
                detail = detail
            ),
            _ => crate::display!(
                agent_errors::DESKTOP_APP_CONTROLS_MISSING,
                app = app,
                name = name,
                detail = detail
            ),
        })
    }
}

/// What a snapshot of an app's window shows of a conversation whose page
/// names it: its controls, as indices into the snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown {
    pub composer: usize,
    /// The one button that submits the composer. While a turn runs and the
    /// composer is empty, Stop stands in its place and this is `None`.
    pub submit: Option<usize>,
    /// How many buttons could submit it; above one, none is named.
    pub submits: usize,
}

/// The pages of `tree` that show `to`, by their address alone: a title is
/// never evidence (ADR 0005).
pub fn pages_of(to: &Conversation, tree: &AxTree) -> Vec<usize> {
    (0..tree.nodes.len())
        .filter(|&i| {
            let node = &tree.nodes[i];
            node.role == "AXWebArea" && !node.url.is_empty() && to.shown_by(&node.url)
        })
        .collect()
}

/// The controls of `to` in `tree`, one whole snapshot of the app's window,
/// by the rules a Mac's control scan uses (`ax_engine::controls`): only
/// inside the one page that shows the conversation, never a side chat's,
/// and only a button in the composer's own branch.
pub fn shown_controls(to: &Conversation, tree: &AxTree) -> Result<Shown, Stop> {
    let controls = to
        .app()
        .controls
        .ok_or_else(|| Stage::Composer.missing("no recorded controls"))?;
    let page = match pages_of(to, tree)[..] {
        [one] => one,
        [] => return Err(Stage::Page.missing("0 pages show the conversation")),
        ref many => return Err(Stage::Page.ambiguous(many.len())),
    };
    // A Mac marks the transcript as an application group, which the scan
    // does not enter; UI Automation gives only its name. A button in a
    // message must not count as the composer's.
    let mut marked = tree.clone();
    for node in &mut marked.nodes {
        if node.role == "AXGroup"
            && node.subrole.is_empty()
            && controls.transcript_regions.contains(&node.label())
        {
            node.subrole = "AXApplicationGroup".into();
        }
    }
    let mut window = Capture::recorded(marked, 1);
    for (facts, node) in window.facts.iter_mut().zip(&tree.nodes) {
        facts.enabled = Some(node.enabled);
    }
    // The snapshot has its own node limit; a walk of it needs no other.
    let limit = tree.nodes.len();
    let (view, origin) = replay(&window, page, limit, 2, plan::controls(controls));
    let found = controls::resolve(controls, &view);
    let composer = match found.composer[..] {
        [one] if view.complete() => origin[one],
        // A page behind a modal dialog hides its composer.
        [] => {
            let dialogs = view
                .tree
                .nodes
                .iter()
                .filter(|n| n.subrole == "AXApplicationDialog")
                .count();
            return Err(if dialogs > 0 {
                Stage::Dialog.missing(format!("{dialogs} open"))
            } else {
                Stage::Composer.missing(format!("0 of {} text boxes", found.candidates))
            });
        }
        _ => return Err(Stage::Composer.ambiguous(found.composer.len())),
    };
    Ok(Shown {
        composer,
        submit: match found.send[..] {
            [one] => Some(origin[one]),
            _ => None,
        },
        submits: found.send.len(),
    })
}

/// What a rich-text composer holds, line by line. The editor keeps each
/// line as a paragraph, and Chromium drops an empty one from the value it
/// gives through UI Automation, so the value alone cannot tell whether a
/// prompt with blank lines arrived whole (ADR 0005). `None` for a composer
/// that shows no paragraphs.
pub fn composer_lines(tree: &AxTree, composer: usize) -> Option<String> {
    let paragraphs = &tree.nodes.get(composer)?.children;
    let mut lines = Vec::with_capacity(paragraphs.len());
    for &paragraph in paragraphs {
        if tree.nodes.get(paragraph)?.role == "AXStaticText" {
            return None;
        }
        let line: String = tree
            .preorder(paragraph)
            .into_iter()
            .map(|i| &tree.nodes[i])
            .filter(|node| node.role == "AXStaticText")
            .map(|node| node.title.as_str())
            .collect();
        // An empty paragraph holds the line break that gives it its height.
        lines.push(if line == "\n" { String::new() } else { line });
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// What the composer at `composer` holds: its lines, or its value where it
/// shows none.
pub fn composer_holds(tree: &AxTree, composer: usize) -> String {
    composer_lines(tree, composer).unwrap_or_else(|| tree.nodes[composer].value.clone())
}

/// Refuses while a question card waits for the user's answer: a prompt
/// would go around the card, or into it. Clients do not show the card of a
/// host that takes no answers for it, so the words say where it is.
pub fn no_card_waits(app: &str, questions: &questions::Source) -> Result<(), Error> {
    if questions().is_some_and(|asked| {
        asked
            .iter()
            .any(|q| !q.optional && !crate::claude_cards::uses_composer(q))
    }) {
        return Err(Error::Conflict(crate::display!(
            agent_errors::DESKTOP_APP_QUESTION_WAITS,
            app = app
        )));
    }
    Ok(())
}

/// What an adapter knows of one rich-text editor in the window, in flags
/// only (the Codex composer is a ProseMirror editor).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EditorFacts {
    pub offscreen: bool,
    pub read_only: bool,
    /// A rendered message or a dialog lies between it and the thread
    /// layout: an editor inside a message body is never the composer.
    pub contained: bool,
    /// It lies inside the provider's thread layout.
    pub in_layout: bool,
    /// The nearest footer between it and the thread layout, by node index.
    pub footer: Option<usize>,
}

/// The one composer among `editors`, or where the choice stopped. Off-screen
/// editors do not count; a read-only one on screen stops the choice, as does
/// none or more than one on screen.
pub fn choose_composer(editors: &[EditorFacts]) -> Result<(usize, usize), Stop> {
    let shown: Vec<usize> = (0..editors.len())
        .filter(|&i| !editors[i].offscreen)
        .collect();
    if shown.iter().any(|&i| editors[i].read_only) {
        return Err(Stage::Composer.missing("an editor on screen is read-only"));
    }
    let one = match shown[..] {
        [one] => one,
        [] => {
            return Err(Stage::Composer
                .missing(format!("0 editors on screen, {} off screen", editors.len())));
        }
        _ => return Err(Stage::Composer.ambiguous(shown.len())),
    };
    let editor = editors[one];
    if editor.contained {
        return Err(Stage::ThreadLayout.missing("the editor is inside a message or dialog"));
    }
    if !editor.in_layout {
        return Err(Stage::ThreadLayout.missing("no thread layout around the editor"));
    }
    let footer = editor.footer.ok_or_else(|| {
        Stage::Footer.missing("no footer between the editor and the thread layout")
    })?;
    Ok((one, footer))
}

/// What kind of address a page shows, for a diagnostic that must not
/// record the address itself. A scheme the web does not use is the app's
/// own page; the app is not named (archived ADR 0343 D10).
pub fn url_kind(url: &str) -> &'static str {
    let scheme = url
        .split_once(':')
        .map_or("", |(scheme, _)| scheme)
        .to_ascii_lowercase();
    // One letter is a Windows drive, not a scheme.
    let custom = scheme.len() > 1
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    if url.is_empty() {
        "none"
    } else if native_sidebar::codex_thread_id(url).is_some() {
        "thread"
    } else {
        match scheme.as_str() {
            "http" | "https" => "web",
            "file" => "file",
            "about" | "chrome" | "devtools" => "browser page",
            _ if custom => "app page",
            _ => "other",
        }
    }
}

/// The Windows clipboard formats, in the order `EnumClipboardFormats`
/// lists them, that the Codex adapter copies before it borrows the
/// clipboard to read a thread's link, so that it can put them back (ADR
/// 0005). `None` when one of them cannot be copied and put back faithfully,
/// and the clipboard must not be borrowed.
///
/// Only formats whose data is a movable global memory block are copied:
/// text, locale, DIB images, file lists and the other standard memory
/// formats, and every registered format (an app's HTML, rich text or
/// private data), which Windows requires to be memory. GDI and metafile
/// handles, owner-display, private-range and GDI-object formats are not.
/// Both DIB formats are copied, since an app may place each with its own
/// pixels (a DIBV5 with transparency beside a plain DIB). A bitmap handle
/// is skipped when a DIB is listed before it: Windows lists the formats an
/// app placed before those it synthesizes, and makes the handle again from
/// that DIB once it is back. A bitmap handle listed first was placed by the
/// app and cannot be copied.
pub fn restorable_clipboard(formats: &[u32]) -> Option<Vec<u32>> {
    const BITMAP: u32 = 2;
    const DIB: u32 = 8;
    const DIBV5: u32 = 17;
    let mut kept = Vec::new();
    let mut dib = false;
    for &format in formats {
        match format {
            BITMAP if dib => continue,
            DIB | DIBV5 => {
                dib = true;
                kept.push(format);
            }
            // CF_TEXT, CF_SYLK, CF_DIF, CF_TIFF, CF_OEMTEXT, CF_PENDATA,
            // CF_RIFF, CF_WAVE, CF_UNICODETEXT, CF_HDROP, CF_LOCALE, and
            // registered formats.
            1 | 4..=7 | 10..=13 | 15 | 16 | 0xC000..=0xFFFF => kept.push(format),
            _ => return None,
        }
    }
    Some(kept)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Provider;
    use crate::profile::{CLAUDE_APP, CODEX_APP};
    use crate::receipt::Receipt;
    use std::{
        cell::{Cell, RefCell},
        fs::OpenOptions,
        io::Write,
        path::PathBuf,
        sync::Arc,
    };
    const ID: &str = "10000000-0000-4000-8000-000000000001";
    const OTHER: &str = "20000000-0000-4000-8000-000000000002";
    /// The desktop app's own ids of the conversations that run `ID` and
    /// `OTHER`.
    const DESKTOP: &str = "local_30000000-0000-4000-8000-000000000003";
    const DESKTOP_OTHER: &str = "local_40000000-0000-4000-8000-000000000004";

    /// Claude's list of desktop conversations: `DESKTOP` runs `ID` and
    /// `DESKTOP_OTHER` runs `OTHER`.
    fn registry() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let user = dir.path().join("org/user");
        std::fs::create_dir_all(&user).unwrap();
        for (desktop, cli) in [(DESKTOP, ID), (DESKTOP_OTHER, OTHER)] {
            std::fs::write(
                user.join(format!("{desktop}.json")),
                serde_json::json!({"sessionId": desktop, "cliSessionId": cli, "isArchived": false})
                    .to_string(),
            )
            .unwrap();
        }
        dir
    }
    fn codex() -> Conversation {
        Conversation::within(&CODEX_APP, ID, None).unwrap()
    }
    fn claude(registry: &tempfile::TempDir) -> Conversation {
        Conversation::within(&CLAUDE_APP, ID, Some(registry.path().into())).unwrap()
    }
    fn page(desktop: &str) -> String {
        format!("https://claude.ai/epitaxy/{desktop}")
    }

    #[test]
    fn only_the_chat_toolbar_can_supply_a_dynamic_menu() {
        use crate::desktop_chat::{AxNode, AxTree};
        let node = |role: &str, title: &str, parent| AxNode {
            role: role.into(),
            title: title.into(),
            enabled: true,
            parent,
            ..Default::default()
        };
        let mut tree = AxTree {
            complete: true,
            nodes: vec![
                node("AXToolbar", "Chat toolbar", None),
                node("AXButton", "Sample thread", Some(0)),
                node("AXButton", "Share", Some(0)),
                node("AXToolbar", "Other", None),
                node("AXPopUpButton", "Sample thread", Some(3)),
            ],
        };
        assert_eq!(thread_headers(&tree, |i| i != 2), vec![1]);
        assert!(thread_headers(&tree, |_| false).is_empty());
        tree.nodes
            .push(node("AXPopUpButton", "Sample thread", Some(0)));
        assert_eq!(thread_headers(&tree, |i| i != 2), vec![1, 5]);
        tree.nodes[1].enabled = false;
        tree.nodes[5].title.clear();
        assert!(thread_headers(&tree, |i| i != 2).is_empty());
        tree.nodes[1].enabled = true;
        tree.nodes[5].title = "Chat actions".into();
        assert_eq!(
            thread_headers(&tree, |_| panic!("legacy needs no probe")),
            vec![5]
        );
    }

    #[test]
    fn marked_title_is_the_only_dynamic_thread_menu_even_when_another_action_expands() {
        use crate::desktop_chat::{AxNode, AxTree};
        let button = |title: &str, classes: &str| AxNode {
            role: "AXPopUpButton".into(),
            title: title.into(),
            classes: classes.into(),
            enabled: true,
            parent: Some(0),
            ..Default::default()
        };
        let mut tree = AxTree {
            complete: true,
            nodes: vec![
                AxNode {
                    role: "AXToolbar".into(),
                    title: "Chat toolbar".into(),
                    ..Default::default()
                },
                button("Example", "text-default text-conversation-title max-w-full"),
                button("Share", "text-sm"),
                button("Example", "text-conversation-title-extra"),
            ],
        };
        assert_eq!(thread_headers(&tree, |i| i != 2), vec![1]);
        assert!(thread_headers(&tree, |i| i == 3).is_empty());
        tree.nodes[1].enabled = false;
        assert!(thread_headers(&tree, |_| true).is_empty());
        tree.nodes[1].enabled = true;
        tree.nodes[3].classes = "text-conversation-title".into();
        assert_eq!(thread_headers(&tree, |_| true), vec![1, 3]);
        tree.nodes[0].title = "Other toolbar".into();
        assert!(thread_headers(&tree, |_| true).is_empty());
    }

    struct Fixture {
        _dir: tempfile::TempDir,
        to: Conversation,
        path: PathBuf,
        draft: RefCell<String>,
        links: RefCell<std::collections::VecDeque<&'static str>>,
        reads: Cell<usize>,
        submits: Cell<usize>,
        ambiguous: bool,
        acknowledge: bool,
        interrupted: bool,
        /// The window shows the conversation, and its adapter can tell.
        open: bool,
        opened: Cell<usize>,
        /// Send became something else once it was found.
        relabelled: bool,
        /// The prompt cannot be taken back.
        stuck: bool,
        /// An earlier prompt of the same words is recorded while the
        /// composer is getting ready.
        earlier: bool,
    }
    impl Fixture {
        fn new() -> Self {
            Self::showing(tempfile::tempdir().unwrap(), codex())
        }
        /// A Claude window; `_dir` holds the app's list of conversations.
        fn claude() -> Self {
            let dir = registry();
            let to = claude(&dir);
            Self::showing(dir, to)
        }
        fn both() -> [Self; 2] {
            [Self::new(), Self::claude()]
        }
        fn showing(dir: tempfile::TempDir, to: Conversation) -> Self {
            let path = dir.path().join("thread.jsonl");
            std::fs::write(&path, b"").unwrap();
            Self {
                _dir: dir,
                to,
                path,
                draft: RefCell::default(),
                links: RefCell::new([ID, ID].into()),
                reads: Cell::new(0),
                submits: Cell::new(0),
                ambiguous: false,
                acknowledge: true,
                interrupted: false,
                open: false,
                opened: Cell::new(0),
                relabelled: false,
                stuck: false,
                earlier: false,
            }
        }
        fn codex(&self) -> bool {
            self.to.app().provider() == "codex"
        }
        fn record(&self) {
            let record = if self.codex() {
                serde_json::json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"sample prompt"}]}})
            } else {
                serde_json::json!({"type":"queue-operation","operation":"enqueue","content":"sample prompt"})
            };
            writeln!(
                OpenOptions::new().append(true).open(&self.path).unwrap(),
                "{record}"
            )
            .unwrap();
        }
        fn run(&self, pending: &WriteGuard) -> Result<(), Error> {
            self.run_text("sample prompt", pending)
        }
        fn run_text(&self, text: &str, pending: &WriteGuard) -> Result<(), Error> {
            let path = self.path.clone();
            let provider = Provider::parse(self.to.app().provider()).unwrap();
            let source: receipt::Source = Arc::new(move |text| {
                Receipt::new(&path, provider, text)
                    .map_err(|e| Error::Unavailable(e.to_string().into()))
            });
            send(self, &self.to, text, &source, pending)
        }
    }
    impl Window for Fixture {
        type Editor = ();
        type Submit = ();
        fn check(&self) -> Result<(), Error> {
            if self.interrupted && !self.draft.borrow().is_empty() {
                Err(Error::Conflict("local input".into()))
            } else {
                Ok(())
            }
        }
        fn already_shows(&self, to: &Conversation) -> Result<bool, Error> {
            assert_eq!(to.session(), ID);
            Ok(self.open)
        }
        fn navigate(&self, route: &str) -> Result<(), Error> {
            assert_eq!(
                route,
                if self.codex() {
                    format!("codex://threads/{ID}")
                } else {
                    format!("claude://code/continue?session={DESKTOP}")
                }
            );
            self.opened.set(self.opened.get() + 1);
            Ok(())
        }
        fn thread_link(&self) -> Result<String, Error> {
            let mut links = self.links.borrow_mut();
            let link = if links.len() > 1 {
                links.pop_front()
            } else {
                links.front().copied()
            };
            self.reads.set(self.reads.get() + 1);
            let link = link.unwrap();
            Ok(if self.codex() {
                format!("codex://threads/{link}")
            } else {
                page(if link == ID { DESKTOP } else { DESKTOP_OTHER })
            })
        }
        fn editor(&self) -> Result<((), String), Error> {
            if self.ambiguous {
                return Err(Error::Conflict("multiple composers".into()));
            }
            Ok(((), self.draft.borrow().clone()))
        }
        fn write(&self, _: &(), text: &str) -> Result<(), Error> {
            *self.draft.borrow_mut() = text.into();
            Ok(())
        }
        fn clear(&self, _: &(), text: &str) -> Result<(), Error> {
            if self.stuck {
                return Err(Error::Unavailable("not on screen".into()));
            }
            let mut draft = self.draft.borrow_mut();
            if *draft == text {
                draft.clear();
            }
            Ok(())
        }
        fn submit_control(&self, _: &(), text: &str) -> Result<(), Error> {
            assert_eq!(&*self.draft.borrow(), text);
            if self.earlier {
                self.record();
            }
            Ok(())
        }
        fn still_sends(&self, _: &()) -> Result<(), Error> {
            if self.relabelled {
                return Err(Error::Unavailable("the button is Stop now".into()));
            }
            self.check()
        }
        fn press(&self, _: &()) -> Result<(), Error> {
            self.submits.set(self.submits.get() + 1);
            if self.acknowledge {
                self.record();
            }
            Ok(())
        }
    }
    #[test]
    fn exact_thread_requires_new_provider_record() {
        for f in Fixture::both() {
            let pending = WriteGuard::default();
            f.run(&pending).unwrap();
            assert_eq!(f.submits.get(), 1);
            assert!(!pending.is_unconfirmed());
        }
    }
    #[test]
    fn wrong_thread_existing_draft_and_ambiguous_editor_stop_before_writing() {
        for mut f in Fixture::both() {
            let pending = WriteGuard::default();
            *f.links.borrow_mut() = [OTHER].into();
            assert!(f.run(&pending).is_err());
            assert!(f.draft.borrow().is_empty());
            *f.links.borrow_mut() = [ID, ID].into();
            f.ambiguous = true;
            assert!(f.run(&pending).is_err());
            assert!(f.draft.borrow().is_empty());
            f.ambiguous = false;
            *f.draft.borrow_mut() = "unfinished".into();
            assert!(matches!(
                f.run(&pending),
                Err(Error::Conflict(m)) if m == format!("{} contains an existing draft; it was preserved", f.to.name())
            ));
            assert_eq!(&*f.draft.borrow(), "unfinished");
            assert_eq!(f.submits.get(), 0);
        }
    }
    #[test]
    fn the_previous_thread_is_waited_out_after_opening_the_selected_one() {
        for f in Fixture::both() {
            *f.links.borrow_mut() = [OTHER, OTHER, ID, ID].into();
            let pending = WriteGuard::default();
            f.run(&pending).unwrap();
            assert_eq!(f.submits.get(), 1);
            assert_eq!(f.reads.get(), 4);
        }
    }
    #[test]
    fn a_thread_that_never_opens_is_refused_after_the_wait() {
        for f in Fixture::both() {
            *f.links.borrow_mut() = [OTHER].into();
            assert!(matches!(
                f.run(&WriteGuard::default()),
                Err(Error::Conflict(m)) if m == format!("{} did not open the selected conversation; nothing submitted", f.to.name())
            ));
            let polls = OPEN_WAIT.as_millis().div_ceil(OPEN_POLL.as_millis());
            assert_eq!(f.reads.get() as u128, polls + 1);
            assert_eq!(f.submits.get(), 0);
        }
    }
    #[test]
    fn a_conversation_on_screen_is_not_opened_again_but_still_proven() {
        for open in [false, true] {
            let mut f = Fixture::claude();
            f.open = open;
            f.run(&WriteGuard::default()).unwrap();
            assert_eq!(f.opened.get(), usize::from(!open));
            assert_eq!(f.submits.get(), 1);
        }
        // The window moved on to another conversation once the prompt was
        // written: it is taken back and nothing is pressed.
        let mut f = Fixture::claude();
        f.open = true;
        *f.links.borrow_mut() = [OTHER].into();
        assert!(f.run(&WriteGuard::default()).is_err());
        assert!(f.draft.borrow().is_empty());
        assert_eq!(f.submits.get(), 0);
    }
    #[test]
    fn a_prompt_with_windows_line_ends_is_written_as_the_editor_reads_it() {
        let f = Fixture::claude();
        let error = f.run_text("one\r\ntwo\u{7}", &WriteGuard::default());
        assert!(matches!(error, Err(Error::Invalid(_))));
        assert_eq!((f.opened.get(), f.submits.get()), (0, 0));
        let mut f = Fixture::claude();
        f.interrupted = true;
        assert!(f.run_text("one\r\ntwo", &WriteGuard::default()).is_err());
        // Taken back, so what was written is what `clear` was given.
        assert!(f.draft.borrow().is_empty());
    }
    #[test]
    fn a_blank_composer_holds_no_draft() {
        for value in ["", "\n", " \r\n\t", "\u{a0}"] {
            assert!(blank(value), "{value:?}");
        }
        assert!(!blank("unfinished"));
        assert!(!blank("\nunfinished\n"));
        let f = Fixture::new();
        *f.draft.borrow_mut() = "\n".into();
        f.run(&WriteGuard::default()).unwrap();
        assert_eq!(f.submits.get(), 1);
    }
    #[test]
    fn target_change_or_user_input_stops_submission() {
        for (interrupted, mut f) in [false, true]
            .into_iter()
            .flat_map(|interrupted| Fixture::both().map(|f| (interrupted, f)))
        {
            f.interrupted = interrupted;
            *f.links.borrow_mut() = [ID, OTHER].into();
            assert!(f.run(&WriteGuard::default()).is_err());
            assert_eq!(f.submits.get(), 0);
            // The prompt this send wrote is taken back.
            assert!(f.draft.borrow().is_empty());
        }
    }
    #[test]
    fn a_send_button_that_changed_is_a_definite_refusal() {
        for mut f in Fixture::both() {
            f.relabelled = true;
            let pending = WriteGuard::default();
            assert!(matches!(f.run(&pending), Err(Error::Unavailable(_))));
            assert_eq!(f.submits.get(), 0);
            assert!(!pending.is_unconfirmed());
            assert!(f.draft.borrow().is_empty());
        }
    }
    #[test]
    fn a_prompt_that_stays_behind_is_told() {
        for mut f in Fixture::both() {
            f.relabelled = true;
            f.stuck = true;
            let pending = WriteGuard::default();
            let error = f.run(&pending).unwrap_err();
            assert!(matches!(error, Error::Conflict(_)));
            assert!(error.to_string().contains("still be in its composer"));
            assert!(!pending.is_unconfirmed());
        }
    }
    #[tokio::test]
    async fn an_earlier_prompt_of_the_same_words_confirms_nothing() {
        for mut f in Fixture::both() {
            f.earlier = true;
            f.acknowledge = false;
            let pending = WriteGuard::default();
            let scope = control_guard::Delivery::default();
            scope.set_receipt_budget(Duration::ZERO);
            scope
                .scope(async {
                    assert!(matches!(f.run(&pending), Err(Error::UnknownOutcome(_))));
                })
                .await;
            assert!(pending.is_unconfirmed());
        }
    }
    #[test]
    fn the_composer_is_the_one_editor_on_screen_inside_the_thread_layout() {
        let composer = EditorFacts {
            in_layout: true,
            footer: Some(7),
            ..Default::default()
        };
        let hidden = EditorFacts {
            offscreen: true,
            ..Default::default()
        };
        assert_eq!(choose_composer(&[hidden, composer]), Ok((1, 7)));
        let stage = |editors: &[EditorFacts]| choose_composer(editors).unwrap_err().stage;
        assert_eq!(stage(&[hidden]), Stage::Composer);
        assert!(
            choose_composer(&[composer, composer])
                .unwrap_err()
                .ambiguous
        );
        let read_only = EditorFacts {
            read_only: true,
            ..composer
        };
        assert_eq!(stage(&[composer, read_only]), Stage::Composer);
        let in_message = EditorFacts {
            contained: true,
            ..composer
        };
        assert_eq!(stage(&[in_message]), Stage::ThreadLayout);
        let outside = EditorFacts {
            in_layout: false,
            ..composer
        };
        assert_eq!(stage(&[outside]), Stage::ThreadLayout);
        let no_footer = EditorFacts {
            footer: None,
            ..composer
        };
        assert_eq!(stage(&[no_footer]), Stage::Footer);
    }

    #[test]
    fn a_stop_names_its_app_its_stage_and_counts_and_nothing_else() {
        let missing = Stage::Composer.missing("0 editors on screen, 2 off screen");
        assert!(matches!(
            missing.error("Codex"),
            Error::Unavailable(m) if m == "Codex desktop does not expose the required controls (composer: 0 editors on screen, 2 off screen)"
        ));
        assert!(matches!(
            Stage::Submit.ambiguous(2).error("Claude"),
            Error::Conflict(m) if m == "Claude desktop controls are ambiguous (Send button: 2 candidates)"
        ));
        assert!(matches!(
            Stage::Dialog.fail("Codex", "1 dialog"),
            Error::Unavailable(m) if m.starts_with("Close the open Codex dialog")
        ));
        assert!(matches!(
            Stage::Process.fail("Claude", "2 verified windows"),
            Error::Unavailable(m) if m.starts_with("Open the official Claude desktop app in one window")
        ));
    }

    #[test]
    fn a_claude_conversation_is_known_by_the_apps_own_list_and_address() {
        let list = registry();
        let to = claude(&list);
        assert_eq!(
            to.route(),
            format!("claude://code/continue?session={DESKTOP}")
        );
        assert!(to.shown_by(&page(DESKTOP)));
        for other in [
            page(DESKTOP_OTHER),
            page(&format!("{DESKTOP}/files")),
            page(DESKTOP).replace("claude.ai", "example.com"),
            // The session's own id is not the app's id of the conversation.
            page(ID),
            format!("claude://code/continue?session={DESKTOP}"),
            String::new(),
        ] {
            assert!(!to.shown_by(&other), "{other}");
        }
        // The app now runs another session in that conversation, as after
        // a clear: the address proves this one no longer.
        std::fs::write(
            list.path().join(format!("org/user/{DESKTOP}.json")),
            serde_json::json!({"sessionId": DESKTOP, "cliSessionId": "50000000-0000-4000-8000-000000000005", "isArchived": false, "title": "x"})
                .to_string(),
        )
        .unwrap();
        assert!(!to.shown_by(&page(DESKTOP)));
        for registry in [None, Some(list.path().to_path_buf())] {
            assert!(matches!(
                Conversation::within(&CLAUDE_APP, ID, registry),
                Err(Error::Unavailable(m)) if m.starts_with("The Claude desktop app lists no open conversation")
            ));
        }
        // An app Muster drives no window of has no conversation to open.
        assert!(Conversation::within(&crate::profile::DEEPSEEK_APP, ID, None).is_err());
    }

    /// A window as Windows UI Automation gives it: a control's name is its
    /// title, never its description, and few subroles have a counterpart.
    fn on_windows(dump: &str) -> AxTree {
        let mut tree = crate::desktop_chat::tests::tree(dump);
        for node in &mut tree.nodes {
            if node.title.is_empty() {
                node.title = std::mem::take(&mut node.description);
            }
            node.description.clear();
            if !matches!(
                node.subrole.as_str(),
                "AXLandmarkMain"
                    | "AXLandmarkNavigation"
                    | "AXLandmarkComplementary"
                    | "AXLandmarkRegion"
                    | "AXApplicationDialog"
                    | "AXDocumentArticle"
            ) {
                node.subrole.clear();
            }
        }
        tree
    }
    const RECORDED: &str = "https://claude.ai/epitaxy/id0000000000000000000000000000000000000002";

    #[test]
    fn a_claude_window_shows_the_conversations_composer_and_send() {
        let list = registry();
        let to = claude(&list);
        for (dump, sends) in [
            (
                include_str!("../tests/fixtures/ax/claude-code-running.dump"),
                false,
            ),
            (
                include_str!("../tests/fixtures/ax/claude-code-running-draft.dump"),
                true,
            ),
        ] {
            assert!(dump.contains(RECORDED));
            for tree in [
                crate::desktop_chat::tests::tree(&dump.replace(RECORDED, &page(DESKTOP))),
                on_windows(&dump.replace(RECORDED, &page(DESKTOP))),
            ] {
                let shown = shown_controls(&to, &tree).unwrap();
                assert_eq!(tree.nodes[shown.composer].role, "AXTextArea");
                assert_eq!(tree.nodes[shown.composer].label(), "Prompt");
                assert_eq!(shown.submits, usize::from(sends));
                assert_eq!(
                    shown.submit.map(|i| tree.nodes[i].label().to_owned()),
                    sends.then(|| "Send".to_owned())
                );
            }
            // The same window on another conversation offers nothing.
            let other = on_windows(&dump.replace(RECORDED, &page(DESKTOP_OTHER)));
            assert_eq!(shown_controls(&to, &other).unwrap_err().stage, Stage::Page);
        }
    }

    #[test]
    fn only_the_conversations_own_composer_takes_a_prompt() {
        let list = registry();
        let to = claude(&list);
        let window = |page: &str, inside: &str| {
            on_windows(&format!(
                "AXWindow title=\"Claude\"\n  AXWebArea url=\"claude-ui://bundle/main_window/index.html\"\n  AXWebArea title=\"Sample\" url=\"{page}\"\n{inside}"
            ))
        };
        let pane =
            "    AXGroup/AXLandmarkMain\n      AXGroup/AXLandmarkRegion title=\"Primary pane\"\n";
        let own = "        AXGroup\n          AXTextArea title=\"Prompt\"\n          AXButton title=\"Send\"\n";
        let side = "        AXGroup/AXLandmarkRegion title=\"Side chat\"\n          AXGroup\n            AXTextArea title=\"Prompt\"\n            AXButton title=\"Send\"\n";
        let shown = |inside: &str| shown_controls(&to, &window(&page(DESKTOP), inside));
        let alone = shown(&format!("{pane}{own}")).unwrap();
        assert_eq!(alone.submits, 1);
        // An open side chat has its own Prompt and Send: they are never
        // the session's, also when the session's own are not there.
        assert_eq!(shown(&format!("{pane}{own}{side}")).unwrap(), alone);
        let stop = shown(&format!("{pane}{side}")).unwrap_err();
        assert_eq!((stop.stage, stop.ambiguous), (Stage::Composer, false));
        // Two sessions side by side in one page.
        let stop = shown(&format!("{pane}{own}{pane}{own}")).unwrap_err();
        assert_eq!((stop.stage, stop.ambiguous), (Stage::Composer, true));
        // A dialog in front of the page hides the composer.
        let stop = shown("    AXGroup/AXApplicationDialog title=\"Sample\"\n").unwrap_err();
        assert_eq!(stop.stage, Stage::Dialog);
        // Two pages of the same conversation.
        let twice = format!(
            "{pane}{own}  AXWebArea url=\"{}\"\n{pane}{own}",
            page(DESKTOP)
        );
        let stop = shown(&twice).unwrap_err();
        assert_eq!((stop.stage, stop.ambiguous), (Stage::Page, true));
        // A Send that a message shows is never the composer's, beside the
        // composer's own or without it.
        let message = "        AXGroup title=\"Chat messages\"\n          AXGroup\n            AXButton title=\"Send\"\n";
        let quoted = shown(&format!("{pane}{message}{own}")).unwrap();
        assert_eq!(quoted.submits, 1);
        assert!(quoted.submit > Some(quoted.composer));
        let unready = own.replace("          AXButton title=\"Send\"\n", "");
        assert_eq!(
            shown(&format!("{pane}{message}{unready}")).unwrap().submits,
            0
        );
        // A Send that is not in the composer's branch submits nothing.
        let apart = format!("{pane}        AXGroup\n          AXTextArea title=\"Prompt\"\n");
        let elsewhere = shown(&format!("{apart}  AXGroup\n    AXButton title=\"Send\"\n")).unwrap();
        assert_eq!(elsewhere.submits, 0);
    }

    /// Recorded from the Claude app on Windows: what the editor holds after
    /// a prompt was written, beside the value it reports.
    #[test]
    fn a_composer_is_read_line_by_line_where_its_value_drops_blank_lines() {
        let composer = |value: &str, paragraphs: &[&[&str]]| {
            let mut dump = "AXTextArea title=\"Prompt\"\n".to_owned();
            for paragraph in paragraphs {
                dump.push_str("  AXGroup\n");
                for _ in *paragraph {
                    dump.push_str("    AXStaticText\n");
                }
            }
            let mut tree = crate::desktop_chat::tests::tree(&dump);
            tree.nodes[0].value = value.into();
            let mut texts = paragraphs.iter().flat_map(|p| p.iter());
            for node in tree.nodes.iter_mut().filter(|n| n.role == "AXStaticText") {
                node.title = texts.next().unwrap().to_string();
            }
            tree
        };
        for (text, value, paragraphs) in [
            ("one", "one", &[&["one"][..]][..]),
            ("one\ntwo", "one\ntwo", &[&["one"], &["two"]]),
            ("one\n\ntwo", "one\ntwo", &[&["one"], &["\n"], &["two"]]),
            (
                "one\n\n\ntwo",
                "one\n\ntwo",
                &[&["one"], &["\n"], &["\n"], &["two"]],
            ),
            (
                "```js\n  let a = 1;\n```",
                "```js  \nlet a = 1;\n```",
                &[&["```js"], &["  let a = 1;"], &["```"]],
            ),
            // A line drawn in several pieces, such as one with a mention.
            (
                "see @file now",
                "see @file now",
                &[&["see ", "@file", " now"]],
            ),
        ] {
            assert_eq!(composer_holds(&composer(value, paragraphs), 0), text);
        }
        // An empty composer is one empty paragraph.
        assert!(blank(&composer_holds(&composer("\n", &[&["\n"]]), 0)));
        // Without paragraphs there is only the value.
        let plain = crate::desktop_chat::tests::tree("AXTextArea title=\"Prompt\" value=\"one\"");
        assert_eq!(composer_lines(&plain, 0), None);
        assert_eq!(composer_holds(&plain, 0), "one");
    }

    #[test]
    fn a_waiting_question_card_stops_a_prompt() {
        use muster_proto::v1::{InteractionQuestion, PendingInteraction};
        let asked = |id: &str, optional: bool| -> questions::Source {
            let card = PendingInteraction {
                kind: "question".into(),
                optional,
                questions: vec![InteractionQuestion {
                    id: id.into(),
                    ..Default::default()
                }],
                ..Default::default()
            };
            Arc::new(move || {
                Some(questions::Snapshot {
                    pending: Some(card.clone()),
                    ..Default::default()
                })
            })
        };
        let none: questions::Source = Arc::new(|| None);
        no_card_waits("Claude", &none).unwrap();
        no_card_waits("Claude", &asked("q0", true)).unwrap();
        // The closing question is answered in the composer itself.
        no_card_waits("Claude", &asked(crate::claude_cards::WRAP_QUESTION, false)).unwrap();
        assert!(matches!(
            no_card_waits("Claude", &asked("q0", false)),
            Err(Error::Conflict(m)) if m.starts_with("Claude is waiting for the answer")
        ));
    }

    #[test]
    fn the_clipboard_is_borrowed_only_when_all_of_it_can_be_put_back() {
        // A browser copy: HTML, Unicode text, two Chromium formats, then
        // the locale and the text Windows synthesized.
        let browser = [0xC0E1, 13, 0xC2E2, 0xC0C3, 16, 1, 7];
        assert_eq!(restorable_clipboard(&browser), Some(browser.to_vec()));
        assert_eq!(restorable_clipboard(&[]), Some(Vec::new()));
        // A screenshot: PNG and a DIB the app placed, then the bitmap and
        // DIBV5 Windows synthesizes. Both DIBs are copied; the bitmap is
        // made again from them.
        assert_eq!(
            restorable_clipboard(&[0xC1F0, 8, 2, 17]),
            Some(vec![0xC1F0, 8, 17])
        );
        assert_eq!(restorable_clipboard(&[17, 8, 2]), Some(vec![17, 8]));
        assert_eq!(restorable_clipboard(&[15, 0xC0FF]), Some(vec![15, 0xC0FF]));
        // A bitmap handle the app placed, metafiles, a palette,
        // owner-display, private and GDI-object formats are refused.
        for refused in [
            vec![2, 8, 17],
            vec![13, 3],
            vec![14],
            vec![9],
            vec![0x80],
            vec![0x82],
            vec![0x200],
            vec![0x3FF],
            vec![0x1234],
        ] {
            assert_eq!(restorable_clipboard(&refused), None, "{refused:?}");
        }
    }

    #[test]
    fn a_page_address_is_reported_by_kind_only() {
        assert_eq!(url_kind(""), "none");
        assert_eq!(url_kind(&format!("codex://threads/{ID}")), "thread");
        assert_eq!(
            url_kind(&format!("app://-/index.html#/thread/{ID}")),
            "thread"
        );
        assert_eq!(url_kind("app://-/index.html#/"), "app page");
        assert_eq!(url_kind("codex://settings"), "app page");
        assert_eq!(url_kind("https://example.com/c/1"), "web");
        assert_eq!(url_kind("file:///C:/example/index.html"), "file");
        assert_eq!(url_kind("about:blank"), "browser page");
        assert_eq!(url_kind("no scheme"), "other");
        assert_eq!(url_kind(r"C:\example\index.html"), "other");
    }

    #[tokio::test]
    async fn click_without_receipt_blocks_replay_until_late_evidence() {
        let mut f = Fixture::new();
        f.acknowledge = false;
        f.record(); // An identical record from before the attempt cannot confirm it.
        let pending = WriteGuard::default();
        let scope = control_guard::Delivery::default();
        scope.set_receipt_budget(Duration::ZERO);
        scope
            .scope(async {
                assert!(matches!(f.run(&pending), Err(Error::UnknownOutcome(_))));
                assert!(f.run(&pending).is_err());
                assert_eq!(f.submits.get(), 1);
                f.record();
                assert!(matches!(
                    pending.reconcile(),
                    crate::unconfirmed::Reconciled::Confirmed(..)
                ));
            })
            .await;
    }
}
