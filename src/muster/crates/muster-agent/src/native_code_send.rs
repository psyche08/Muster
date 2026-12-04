//! Submit one ordinary desktop prompt only after verifying the live thread.
use crate::{
    Error, control_guard, native_sidebar, receipt,
    unconfirmed::{Origin, WriteGuard},
};
use std::{
    thread,
    time::{Duration, Instant},
};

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
    fn submit_control(&self, editor: &Self::Editor, text: &str) -> Result<Self::Submit, Error>;
    fn press(&self, control: &Self::Submit) -> Result<(), Error>;
}

fn exact(window: &impl Window, session: &str) -> Result<(), Error> {
    window.check()?;
    if native_sidebar::codex_thread_id(&window.thread_link()?).as_deref() != Some(session) {
        return Err(Error::Conflict(
            "Codex did not open the selected thread; nothing submitted".into(),
        ));
    }
    window.check()
}

pub fn send(
    window: &impl Window,
    session: &str,
    text: &str,
    source: &receipt::Source,
    pending: &WriteGuard,
) -> Result<(), Error> {
    pending.admit()?;
    let route = native_sidebar::catalog_session_route("codex", session)
        .ok_or_else(|| Error::Unavailable("Codex did not publish a desktop thread route".into()))?;
    window.check()?;
    window.navigate(&route)?;
    exact(window, session)?;
    let (editor, draft) = window.editor()?;
    if !draft.is_empty() {
        return Err(Error::Conflict(
            "Codex contains an existing draft; it was preserved".into(),
        ));
    }
    window.check()?;
    window.write(&editor, text)?;
    exact(window, session)?;
    let submit = window.submit_control(&editor, text)?;
    let receipt = source(text)?;
    window.check()?;
    control_guard::delivery_attempt();
    control_guard::check()?;
    let origin = Origin::now("send");
    let token = origin.token();
    pending.arm(origin, Some(receipt), None)?;
    let _ = window.press(&submit);
    let deadline = Instant::now() + control_guard::receipt_budget();
    loop {
        if pending.confirmed_operation(&token) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(Error::UnknownOutcome(
                "Codex has not recorded the submitted user message in this thread".into(),
            ));
        }
        thread::sleep(Duration::from_millis(100));
    }
}

/// Where a platform adapter of [`Window`] stopped before submitting (ADR
/// 0384). The user's error names the stage briefly; the adapter's WARN line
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
            return Error::Conflict(format!(
                "Codex desktop controls are ambiguous ({name}: {detail})"
            ));
        }
        Error::Unavailable(match self.stage {
            Stage::Dialog => format!("Close the open Codex dialog and retry ({detail})"),
            Stage::Process => {
                format!("Open the official Codex desktop app in one window ({detail})")
            }
            _ => format!(
                "Codex desktop does not expose the required thread controls ({name}: {detail})"
            ),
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
/// own page; the app is not named (ADR 0343 D10).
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

    struct Fixture {
        _dir: tempfile::TempDir,
        path: PathBuf,
        draft: RefCell<String>,
        links: RefCell<std::collections::VecDeque<&'static str>>,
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
                    .map_err(|e| Error::Unavailable(e.to_string()))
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
            Ok(format!(
                "codex://threads/{}",
                self.links.borrow_mut().pop_front().unwrap()
            ))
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
    fn target_change_or_user_input_stops_submission() {
        for interrupted in [false, true] {
            let mut f = Fixture::new();
            f.interrupted = interrupted;
            *f.links.borrow_mut() = [ID, OTHER].into();
            assert!(f.run(&WriteGuard::default()).is_err());
            assert_eq!(f.submits.get(), 0);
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
