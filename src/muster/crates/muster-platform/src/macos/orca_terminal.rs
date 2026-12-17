//! Orca's window through Accessibility, for the terminal fallback of
//! ADR 0502. Facts and bounded actions only:
//! `muster_agent::orca_ide::ax_fallback` decides what is pressed, focused
//! and typed. The message is inserted the way the Lexical composers take a
//! draft (an editing command on the focused input), and Return is an
//! application-directed key event; the clipboard is never used.
use std::time::Duration;

use super::ax::{self, Element};
use muster_agent::Error;
use muster_agent::desktop_chat::AxTree;
use muster_agent::orca_ide::ax_fallback::Window;

/// How long a press or a focus change is given to show in the window.
const SETTLE: Duration = Duration::from_millis(300);

/// Orca's running main processes, signature-checked, as `(pid, start)`.
pub fn processes() -> Vec<(u32, u64)> {
    let profile = &muster_agent::profile::ORCA_IDE_APP;
    let requirement = profile.app.requirement();
    super::procs::pids_by_executable_suffix(profile.executable)
        .into_iter()
        .filter(|&pid| super::codesign::process_satisfies(pid, &requirement))
        .filter_map(|pid| super::codesign::process_start(pid).map(|start| (pid, start)))
        .collect()
}

/// How long input that could reach Orca has been quiet.
pub fn input_idle(pid: u32) -> Duration {
    super::input::target_input_idle(&[pid])
}

/// One Orca process's windows.
pub struct OrcaWindow {
    app: Element,
    elements: Vec<Element>,
}

impl OrcaWindow {
    /// Orca is an Electron app: its web content is exposed once asked for.
    pub fn open(pid: u32) -> Self {
        let app = Element::application(pid);
        app.enable_manual_accessibility();
        Self {
            app,
            elements: Vec::new(),
        }
    }

    fn element(&self, node: usize) -> Result<&Element, Error> {
        self.elements
            .get(node)
            .ok_or_else(|| failed("an element of its last capture", -25202))
    }
}

fn failed(what: &str, code: ax::AXError) -> Error {
    Error::Unavailable(muster_agent::display!(
        agent_errors::NOT_SENT_BECAUSE,
        why = format!("Orca did not accept {what} through Accessibility (error {code})")
    ))
}

impl Window for OrcaWindow {
    fn capture(&mut self) -> Result<AxTree, Error> {
        let (tree, elements) = super::native_chat::class_snapshot(&self.app);
        self.elements = elements;
        Ok(tree)
    }

    fn press(&mut self, node: usize) -> Result<(), Error> {
        self.element(node)?
            .press()
            .map_err(|code| failed("a press", code))
    }

    fn focus(&mut self, node: usize) -> Result<(), Error> {
        self.element(node)?
            .set_bool("AXFocused", true)
            .map_err(|code| failed("the focus", code))
    }

    fn insert(&mut self, node: usize, text: &str) -> Result<(), Error> {
        self.element(node)?
            .set_string("AXSelectedText", text)
            .map_err(|code| failed("the text", code))
    }

    /// `Conflict` when Return was not posted, as the trait asks.
    fn submit(&mut self, node: usize) -> Result<(), Error> {
        if self.element(node).is_err() {
            // i18n: diagnostic detail inside an operation error
            return Err(Error::Conflict(
                "Orca's terminal is not in Muster's last capture".into(),
            ));
        }
        super::app_keys::send(&self.app, muster_agent::native_key::Key::Return)
            .map(drop)
            .map_err(|failure| failure.error(failure.to_string()))
    }

    fn settle(&mut self) {
        std::thread::sleep(SETTLE);
    }

    fn modifier_held(&self) -> bool {
        super::input::modifiers_held()
    }
}
