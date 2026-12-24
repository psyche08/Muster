//! Submit one ordinary desktop prompt only after verifying the live thread.
use crate::{
    Error, control_guard, native_sidebar, receipt,
    unconfirmed::{Origin, WriteGuard},
};
use std::{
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

/// Each observation and OS operation belongs to the same signed process,
/// window and physical input generation.
pub trait Window {
    type Editor;
    type Submit;
    fn check(&self) -> Result<(), Error>;
    fn navigate(&self, route: &str) -> Result<(), Error>;
    fn thread_link(&self) -> Result<String, Error>;
    fn editor(&self) -> Result<(Self::Editor, String), Error>;
    fn write(&self, editor: &Self::Editor, text: &str) -> Result<(), Error>;
    /// Take back `text` that this send wrote, when the composer still holds
    /// exactly it (ADR 0005). It acts even after local input, which is
    /// why the send stopped: input that changed the composer leaves it as
    /// it is.
    fn clear(&self, editor: &Self::Editor, text: &str) -> Result<(), Error>;
    fn submit_control(&self, editor: &Self::Editor, text: &str) -> Result<Self::Submit, Error>;
    fn press(&self, control: &Self::Submit) -> Result<(), Error>;
}

fn wrong_thread() -> Error {
    Error::Conflict(crate::display!(
        agent_errors::CODEX_DID_NOT_OPEN_SELECTED_THREAD
    ))
}

fn exact(window: &impl Window, session: &str) -> Result<(), Error> {
    window.check()?;
    if native_sidebar::codex_thread_id(&window.thread_link()?).as_deref() != Some(session) {
        return Err(wrong_thread());
    }
    window.check()
}

/// How long Codex may keep showing the previous thread after it was asked
/// to open another (ADR 0005). The launch returns once Windows hands the
/// link over, before the app has switched threads.
const OPEN_WAIT: Duration = Duration::from_secs(4);
const OPEN_POLL: Duration = Duration::from_millis(150);

/// Wait until the window shows `session` after it was asked to open it.
/// Only another thread's link is waited out; any other stop the adapter
/// reports, and a failed [`Window::check`], end the wait at once.
pub(crate) fn opened(window: &impl Window, session: &str) -> Result<(), Error> {
    // Unit tests advance one poll at a time. The same deadline and
    // link checks apply regardless of how long the OS deschedules us.
    #[cfg(test)]
    let mut elapsed = Duration::ZERO;
    #[cfg(not(test))]
    let started = Instant::now();
    loop {
        window.check()?;
        if native_sidebar::codex_thread_id(&window.thread_link()?).as_deref() == Some(session) {
            return window.check();
        }
        #[cfg(not(test))]
        let elapsed = started.elapsed();
        if elapsed >= OPEN_WAIT {
            return Err(wrong_thread());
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

pub fn send(
    window: &impl Window,
    session: &str,
    text: &str,
    source: &receipt::Source,
    pending: &WriteGuard,
) -> Result<(), Error> {
    pending.admit()?;
    let route = native_sidebar::catalog_session_route("codex", session).ok_or_else(|| {
        Error::Unavailable(crate::display!(
            agent_errors::CODEX_DID_NOT_PUBLISH_DESKTOP_THREAD
        ))
    })?;
    window.check()?;
    window.navigate(&route)?;
    opened(window, session)?;
    let (editor, draft) = window.editor()?;
    if !blank(&draft) {
        return Err(Error::Conflict(crate::display!(
            agent_errors::CODEX_CONTAINS_EXISTING_DRAFT_PRESERVED
        )));
    }
    window.check()?;
    window.write(&editor, text)?;
    let armed = (|| {
        exact(window, session)?;
        let submit = window.submit_control(&editor, text)?;
        let receipt = source(text)?;
        window.check()?;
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
            if let Err(left) = window.clear(&editor, text) {
                log::warn!("codex desktop kept a prompt it did not send: {left}");
            }
            return Err(error);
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
                agent_errors::CODEX_HAS_NOT_RECORDED_SUBMITTED_USER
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
    /// Finding the one verified Codex process and its one window.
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
            Stage::Process => "Codex window",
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

    /// [`Stage::missing`] as the error the operation fails with.
    pub fn fail(self, detail: impl Into<String>) -> Error {
        self.missing(detail).error()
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
    /// The error the user sees. Logs the stage once at WARN, so a host
    /// whose log keeps only warnings still says where it stopped.
    pub fn error(self) -> Error {
        log::warn!(
            "codex desktop stopped stage={:?} ambiguous={} {}",
            self.stage.name(),
            self.ambiguous,
            self.detail
        );
        let name = self.stage.name();
        let detail = &self.detail;
        if self.ambiguous {
            return Error::Conflict(crate::display!(
                agent_errors::CODEX_CONTROLS_AMBIGUOUS,
                name = name,
                detail = detail
            ));
        }
        Error::Unavailable(match self.stage {
            Stage::Dialog => format!("Close the open Codex dialog and retry ({detail})").into(),
            Stage::Process => {
                format!("Open the official Codex desktop app in one window ({detail})").into()
            }
            _ => format!(
                "Codex desktop does not expose the required thread controls ({name}: {detail})"
            )
            .into(),
        })
    }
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
        path: PathBuf,
        draft: RefCell<String>,
        links: RefCell<std::collections::VecDeque<&'static str>>,
        reads: Cell<usize>,
        submits: Cell<usize>,
        ambiguous: bool,
        acknowledge: bool,
        interrupted: bool,
    }
    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("thread.jsonl");
            std::fs::write(&path, b"").unwrap();
            Self {
                _dir: dir,
                path,
                draft: RefCell::default(),
                links: RefCell::new([ID, ID].into()),
                reads: Cell::new(0),
                submits: Cell::new(0),
                ambiguous: false,
                acknowledge: true,
                interrupted: false,
            }
        }
        fn record(&self) {
            let record = serde_json::json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"sample prompt"}]}});
            writeln!(
                OpenOptions::new().append(true).open(&self.path).unwrap(),
                "{record}"
            )
            .unwrap();
        }
        fn run(&self, pending: &WriteGuard) -> Result<(), Error> {
            let path = self.path.clone();
            let source: receipt::Source = Arc::new(move |text| {
                Receipt::new(&path, crate::codex::PROVIDER, text)
                    .map_err(|e| Error::Unavailable(e.to_string().into()))
            });
            send(self, ID, "sample prompt", &source, pending)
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
        fn navigate(&self, route: &str) -> Result<(), Error> {
            assert_eq!(route, format!("codex://threads/{ID}"));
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
            Ok(format!("codex://threads/{}", link.unwrap()))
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
            let mut draft = self.draft.borrow_mut();
            if *draft == text {
                draft.clear();
            }
            Ok(())
        }
        fn submit_control(&self, _: &(), text: &str) -> Result<(), Error> {
            assert_eq!(&*self.draft.borrow(), text);
            Ok(())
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
        let f = Fixture::new();
        let pending = WriteGuard::default();
        f.run(&pending).unwrap();
        assert_eq!(f.submits.get(), 1);
        assert!(!pending.is_unconfirmed());
    }
    #[test]
    fn wrong_thread_existing_draft_and_ambiguous_editor_stop_before_writing() {
        let mut f = Fixture::new();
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
        assert!(f.run(&pending).is_err());
        assert_eq!(&*f.draft.borrow(), "unfinished");
        assert_eq!(f.submits.get(), 0);
    }
    #[test]
    fn the_previous_thread_is_waited_out_after_opening_the_selected_one() {
        let f = Fixture::new();
        *f.links.borrow_mut() = [OTHER, OTHER, ID, ID].into();
        let pending = WriteGuard::default();
        f.run(&pending).unwrap();
        assert_eq!(f.submits.get(), 1);
        assert_eq!(f.reads.get(), 4);
    }
    #[test]
    fn a_thread_that_never_opens_is_refused_after_the_wait() {
        let f = Fixture::new();
        *f.links.borrow_mut() = [OTHER].into();
        assert!(matches!(
            f.run(&WriteGuard::default()),
            Err(Error::Conflict(m)) if m.starts_with("Codex did not open the selected thread")
        ));
        let polls = OPEN_WAIT.as_millis().div_ceil(OPEN_POLL.as_millis());
        assert_eq!(f.reads.get() as u128, polls + 1);
        assert_eq!(f.submits.get(), 0);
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
        for interrupted in [false, true] {
            let mut f = Fixture::new();
            f.interrupted = interrupted;
            *f.links.borrow_mut() = [ID, OTHER].into();
            assert!(f.run(&WriteGuard::default()).is_err());
            assert_eq!(f.submits.get(), 0);
            // The prompt this send wrote is taken back.
            assert!(f.draft.borrow().is_empty());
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
    fn a_stop_names_its_stage_and_counts_and_nothing_else() {
        let missing = Stage::Composer.missing("0 editors on screen, 2 off screen");
        assert!(matches!(
            missing.error(),
            Error::Unavailable(m) if m == "Codex desktop does not expose the required thread controls (composer: 0 editors on screen, 2 off screen)"
        ));
        assert!(matches!(
            Stage::Submit.ambiguous(2).error(),
            Error::Conflict(m) if m == "Codex desktop controls are ambiguous (Send button: 2 candidates)"
        ));
        assert!(matches!(
            Stage::Dialog.fail("1 dialog"),
            Error::Unavailable(m) if m.starts_with("Close the open Codex dialog")
        ));
        assert!(matches!(
            Stage::Process.fail("2 verified windows"),
            Error::Unavailable(m) if m.starts_with("Open the official Codex desktop app in one window")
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
