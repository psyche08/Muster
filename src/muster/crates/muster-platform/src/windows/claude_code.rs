//! Send a prompt to a Claude Code session in the Claude desktop app (ADR
//! 0005): the window's own composer and Send, through UI Automation.
//!
//! The page's address names the conversation, so nothing is pressed or
//! copied to learn which one the window shows, and a conversation that is
//! on screen already is not opened again. Which text box is the composer
//! and which button submits it is decided in Shared Rust, by the rules a
//! Mac uses (`native_code_send::shown_controls`).
use super::{
    chat::{self, Element},
    code::{launch_route, same_app, take_back, value_of, write_blank},
    provider,
};
use muster_agent::{
    Error, control_guard,
    controller::ProcessIdentity,
    desktop_chat::AxTree,
    native_code_send::{self, Conversation, Shown, Stage, Stop, Window},
    native_send::{self, DraftWait, Readiness},
    questions, receipt,
    unconfirmed::WriteGuard,
};
use std::{
    cell::Cell,
    thread,
    time::{Duration, Instant},
};
use windows::Win32::UI::Accessibility::{
    IUIAutomationElement, IUIAutomationInvokePattern, UIA_InvokePatternId,
};

/// How long a window may take to appear, or its pages to be there, before a
/// look at it counts. Chromium builds a window's tree when it is first read.
const READY: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(60);
/// How long to look again while the app draws its page anew: a node goes
/// away during the read, or the composer is not there for a moment.
const REDRAW: Duration = Duration::from_secs(1);
/// How long the person at the PC must not have typed or moved the mouse
/// before a prompt is written into a window that is in front, and how long
/// to wait for that.
const QUIET: Duration = Duration::from_millis(250);
const QUIET_BUDGET: Duration = Duration::from_secs(3);

/// The one running Claude app, with its window on screen. A window closed
/// to the notification area is brought back by the link to `to`; an app
/// that is not running is not started.
fn window(to: &Conversation, process: ProcessIdentity) -> Result<Element, Error> {
    let app = to.name();
    let running = provider::claude_app();
    let [found] = &running[..] else {
        return Err(Stage::Process.fail(app, format!("{} verified processes", running.len())));
    };
    if (found.pid, found.start) != (process.pid, process.start) {
        return Err(changed(app));
    }
    if found.windows == 0 {
        let ready = || {
            control_guard::check()?;
            chat::console_ready()
        };
        launch_route(
            app,
            family(app, found.family.as_deref())?,
            to.route(),
            ready,
        )?;
        let deadline = Instant::now() + READY;
        while provider::window(found.pid).is_none() && Instant::now() < deadline {
            ready()?;
            thread::sleep(POLL);
        }
    }
    chat::chat_window(found.pid)
        .map_err(|_| Stage::Process.fail(app, "its window is not the only one, or did not open"))
}

/// The package whose handler opens Claude's links. A link goes to the
/// verified app only through it, so an install without one opens nothing.
fn family<'a>(app: &str, family: Option<&'a str>) -> Result<&'a str, Error> {
    family
        .filter(|name| *name == provider::CLAUDE_PACKAGE)
        .ok_or_else(|| {
            Stage::Open.fail(
                app,
                "the app is not the packaged build; open the session there first",
            )
        })
}

fn changed(app: &str) -> Error {
    Error::Conflict(muster_agent::display!(
        agent_errors::DESKTOP_APP_CHANGED_OR_INPUT,
        app = app
    ))
}

/// Claude's window during one send.
struct Surface<'a> {
    to: &'a Conversation,
    questions: &'a questions::Source,
    identity: ProcessIdentity,
    family: Option<String>,
    root: Element,
    /// The input generation the composer was read at. From then on, input
    /// while Claude is in front stops the send: it may be meant for this
    /// composer. Input anywhere else is not, and UI Automation acts on the
    /// controls themselves, wherever the keyboard is.
    input: Cell<Option<u64>>,
}

struct Look {
    tree: AxTree,
    elements: Vec<Element>,
}

/// The composer's Send button, resolved so far that only the press is left.
struct Send {
    control: IUIAutomationElement,
    invoke: IUIAutomationInvokePattern,
}
impl Send {
    fn of(button: &Element) -> windows::core::Result<Self> {
        let control = button.control()?;
        let invoke = unsafe { control.GetCurrentPatternAs(UIA_InvokePatternId) }?;
        Ok(Self { control, invoke })
    }
}

impl Surface<'_> {
    fn name(&self) -> &'static str {
        self.to.name()
    }
    fn refused(&self, error: windows::core::Error) -> Error {
        Stage::Automation.fail(
            self.name(),
            format!("call refused {:#010x}", error.code().0 as u32),
        )
    }
    fn look(&self) -> Result<Look, Error> {
        self.look_while(|| self.check())
    }
    /// One whole snapshot of the window. A read that stopped because a node
    /// went away is repeated for [`REDRAW`]; `check` runs before each.
    fn look_while(&self, check: impl Fn() -> Result<(), Error>) -> Result<Look, Error> {
        let deadline = Instant::now() + REDRAW;
        loop {
            check()?;
            let (tree, elements, read) = chat::measured(&self.root);
            if tree.complete && !tree.nodes.is_empty() {
                return Ok(Look { tree, elements });
            }
            if !read.redrawn() || Instant::now() >= deadline {
                return Err(Stage::Snapshot.fail(self.name(), read.to_string()));
            }
            thread::sleep(POLL);
        }
    }
    /// A look once the window holds pages with something in them.
    fn ready(&self) -> Result<Look, Error> {
        let deadline = Instant::now() + READY;
        loop {
            let look = self.look()?;
            let built = look.tree.nodes.iter().any(|n| {
                n.role == "AXWebArea" && n.url.starts_with("https://") && !n.children.is_empty()
            });
            if built || Instant::now() >= deadline {
                return Ok(look);
            }
            thread::sleep(POLL);
        }
    }
    fn controls(&self, look: &Look) -> Result<Shown, Stop> {
        native_code_send::shown_controls(self.to, &look.tree)
    }
    /// Wait until nobody types or points, where `concerns` says that this
    /// matters.
    fn quiet(&self, concerns: impl Fn() -> bool) -> Result<(), Error> {
        let deadline = Instant::now() + QUIET_BUDGET;
        while concerns() && chat::input_idle() < QUIET {
            self.check()?;
            if Instant::now() >= deadline {
                return Err(Error::Conflict(muster_agent::display!(
                    agent_errors::APP_BEING_USED_LOCALLY_NOTHING_WRITTEN
                )));
            }
            thread::sleep(POLL);
        }
        Ok(())
    }
    /// Wait until nobody types or points in Claude's window, and fence
    /// their input from here on.
    fn fence(&self) -> Result<(), Error> {
        let pid = self.identity.pid;
        self.quiet(|| chat::in_front(pid))?;
        self.input.set(Some(chat::target_input_generation(pid)));
        Ok(())
    }
}

impl Window for Surface<'_> {
    type Editor = Element;
    type Submit = Send;
    fn check(&self) -> Result<(), Error> {
        control_guard::check()?;
        chat::console_ready()?;
        let pid = self.identity.pid;
        let interrupted = self.input.get().is_some_and(|since| {
            chat::in_front(pid) && chat::target_input_generation(pid) != since
        });
        if interrupted || !same_app(&self.root, self.identity) {
            return Err(changed(self.name()));
        }
        Ok(())
    }
    fn already_shows(&self, to: &Conversation) -> Result<bool, Error> {
        let look = self.ready()?;
        // A minimized window keeps its page but shows no composer; the
        // link restores it.
        Ok(!self.root.minimized() && native_code_send::pages_of(to, &look.tree).len() == 1)
    }
    /// The link may bring Claude to the front, so nobody may be typing
    /// then: in Claude, the page would change under their hands, and in
    /// another app the rest would go to Claude (ADR 0006).
    fn navigate(&self, route: &str) -> Result<(), Error> {
        let family = family(self.name(), self.family.as_deref())?;
        self.quiet(|| true)?;
        launch_route(self.name(), family, route, || self.check())
    }
    /// The address of the page that shows the conversation, else none: a
    /// page still loading has no address yet, which is waited out.
    fn thread_link(&self) -> Result<String, Error> {
        let look = self.ready()?;
        match native_code_send::pages_of(self.to, &look.tree)[..] {
            [] => Ok(String::new()),
            [one] => Ok(look.tree.nodes[one].url.clone()),
            ref many => Err(Stage::Page.ambiguous(many.len()).error(self.name())),
        }
    }
    fn editor(&self) -> Result<(Element, String), Error> {
        native_code_send::no_card_waits(self.name(), self.questions)?;
        self.fence()?;
        // A page that just opened draws its composer a moment later.
        let deadline = Instant::now() + READY;
        let (look, shown) = loop {
            let look = self.look()?;
            match self.controls(&look) {
                Ok(shown) => break (look, shown),
                Err(stop) if stop.ambiguous || Instant::now() >= deadline => {
                    return Err(stop.error(self.name()));
                }
                Err(_) => thread::sleep(POLL),
            }
        };
        let editor = look.elements[shown.composer].clone();
        let control = editor.control().map_err(|e| self.refused(e))?;
        if unsafe { control.CurrentIsOffscreen() }
            .map_err(|e| self.refused(e))?
            .as_bool()
        {
            return Err(Stage::Composer.fail(self.name(), "it is not on screen"));
        }
        let value = value_of(&editor).map_err(|e| self.refused(e))?;
        if unsafe { value.CurrentIsReadOnly() }
            .map_err(|e| self.refused(e))?
            .as_bool()
        {
            return Err(Stage::Composer.fail(self.name(), "it is read-only"));
        }
        let draft = unsafe { value.CurrentValue() }
            .map_err(|e| self.refused(e))?
            .to_string();
        Ok((editor, draft))
    }
    fn write(&self, editor: &Element, text: &str) -> Result<(), Error> {
        write_blank(self.name(), editor, text, || self.check())
    }
    fn clear(&self, editor: &Element, text: &str) -> Result<(), Error> {
        if !same_app(&self.root, self.identity) {
            return Err(changed(self.name()));
        }
        // The editor may have been drawn again around the write: the one
        // the conversation shows now is the one that holds the prompt.
        let deadline = Instant::now() + REDRAW;
        loop {
            let Ok(look) = self.look_while(|| Ok(())) else {
                return take_back(self.name(), editor, text);
            };
            if let Ok(shown) = self.controls(&look) {
                return take_back(self.name(), &look.elements[shown.composer], text);
            }
            if Instant::now() >= deadline {
                // Another conversation is on screen: the editor may be its
                // own now, with a draft that is not Muster's.
                if native_code_send::pages_of(self.to, &look.tree).is_empty() {
                    return Err(changed(self.name()));
                }
                return take_back(self.name(), editor, text);
            }
            thread::sleep(POLL);
        }
    }
    /// The one enabled Send of this conversation's composer, once the
    /// composer reads back exactly as the prompt.
    fn submit_control(&self, _: &Element, text: &str) -> Result<Send, Error> {
        let started = Instant::now();
        let mut wait = DraftWait::default();
        loop {
            native_code_send::no_card_waits(self.name(), self.questions)?;
            let look = self.look()?;
            // The write may make the app draw its composer anew: one that
            // is not there is waited for as long as the prompt itself.
            let (shown, held) = match self.controls(&look) {
                Ok(shown) => {
                    let held = native_code_send::composer_holds(&look.tree, shown.composer);
                    (Ok(shown), held)
                }
                Err(stop) if stop.stage == Stage::Composer && !stop.ambiguous => {
                    (Err(stop), String::new())
                }
                Err(stop) => return Err(stop.error(self.name())),
            };
            let (submit, submits) = shown
                .as_ref()
                .map_or((None, 0), |shown| (shown.submit, shown.submits));
            let echoed = shown.is_ok() && held.trim_end() == text.trim_end();
            let enabled = submit.is_some_and(|i| look.tree.nodes[i].enabled);
            let failed = |stage: Stage, detail: String| Err(stage.fail(self.name(), detail));
            match wait.observe(started.elapsed(), echoed, submits, enabled) {
                Readiness::Ready => {
                    if let Some(index) = submit {
                        return Send::of(&look.elements[index]).map_err(|e| self.refused(e));
                    }
                }
                Readiness::Focus => {
                    // Focus would bring Claude to the front, so it is given
                    // only to a window that is there already (ADR 0006).
                    if native_send::may_focus(
                        chat::FOCUS_TAKES_FOREGROUND,
                        chat::in_front(self.identity.pid),
                        false,
                    ) {
                        if let Ok(shown) = &shown {
                            let _ = look.elements[shown.composer].set_bool("AXFocused", true);
                        }
                    }
                    wait.focus_completed(started.elapsed());
                }
                Readiness::Wait => {}
                Readiness::EchoTimeout => {
                    if let Err(stop) = shown {
                        return Err(stop.error(self.name()));
                    }
                    let read = native_send::echo_mismatch(Some(&held), text);
                    return failed(Stage::Composer, format!("the prompt reads back {read}"));
                }
                Readiness::AmbiguousButtons => {
                    return Err(Stage::Submit.ambiguous(submits).error(self.name()));
                }
                Readiness::MissingButton => {
                    return failed(Stage::Submit, "0 for this composer".into());
                }
                Readiness::DisabledButton | Readiness::SubmitTimeout => {
                    return failed(Stage::Submit, "it stays disabled".into());
                }
            }
            thread::sleep(POLL);
        }
    }
    /// The button may have become Stop since it was found: a control that
    /// does not say Send now is not pressed.
    fn still_sends(&self, submit: &Send) -> Result<(), Error> {
        self.check()?;
        let name = unsafe { submit.control.CurrentName() }
            .map_err(|e| self.refused(e))?
            .to_string();
        let enabled = unsafe { submit.control.CurrentIsEnabled() }.map_err(|e| self.refused(e))?;
        let sends = self
            .to
            .app()
            .controls
            .is_some_and(|controls| controls.send.labels.contains(&name.as_str()));
        if !sends || !enabled.as_bool() {
            return Err(Stage::Submit.fail(self.name(), "it changed before the press"));
        }
        Ok(())
    }
    fn press(&self, submit: &Send) -> Result<(), Error> {
        unsafe { submit.invoke.Invoke() }.map_err(|e| self.refused(e))
    }
}

/// The running Claude app a controller is attached to.
pub(super) fn process(to: &Conversation) -> Result<ProcessIdentity, Error> {
    let running = provider::claude_app();
    let [found] = &running[..] else {
        return Err(Stage::Process.fail(to.name(), format!("{} verified processes", running.len())));
    };
    Ok(ProcessIdentity {
        pid: found.pid,
        start: found.start,
    })
}

fn surface<'a>(
    to: &'a Conversation,
    process: ProcessIdentity,
    questions: &'a questions::Source,
) -> Result<Surface<'a>, Error> {
    Ok(Surface {
        root: window(to, process)?,
        to,
        questions,
        identity: process,
        family: provider::package_family(process.pid),
        input: Cell::new(None),
    })
}

pub(super) fn send(
    to: &Conversation,
    process: ProcessIdentity,
    text: &str,
    source: &receipt::Source,
    questions: &questions::Source,
    pending: &WriteGuard,
) -> Result<(), Error> {
    // Before the window is brought back or anything else is touched.
    pending.admit()?;
    native_send::composer_text(text, false)?;
    native_code_send::no_card_waits(to.name(), questions)?;
    // The app may have moved the session to another conversation of its own
    // since the controller was attached.
    let to = &Conversation::of(to.app(), to.session())?;
    native_code_send::send(&surface(to, process, questions)?, to, text, source, pending)
}

/// A read-only report of what this adapter sees in the running Claude app
/// (`muster debug ax-code Claude`; ADR 0005). Counts and flags only: no
/// titles, addresses or text. Nothing is pressed, focused or typed.
pub(crate) fn diagnostic() -> Result<String, String> {
    use muster_agent::profile::CLAUDE_APP;
    chat::console_ready().map_err(|e| e.to_string())?;
    let running = provider::claude_app();
    let mut out = format!("Claude desktop: {} verified processes\n", running.len());
    let [found] = &running[..] else {
        out.push_str("nothing read: the adapter needs exactly one\n");
        return Ok(out);
    };
    out.push_str(&format!(
        "top-level windows on screen: {}; opens links: {}\n",
        found.windows,
        found.family.as_deref() == Some(provider::CLAUDE_PACKAGE)
    ));
    let Ok(root) = chat::chat_window(found.pid) else {
        out.push_str("nothing read: the adapter needs exactly one window\n");
        return Ok(out);
    };
    let (tree, elements, read) = chat::measured(&root);
    out.push_str(&format!(
        "snapshot: {read}; complete: {}; minimized: {}; in front: {}\n",
        tree.complete,
        root.minimized(),
        chat::in_front(found.pid)
    ));
    let addresses: Vec<&str> = tree
        .nodes
        .iter()
        .filter(|n| n.role == "AXWebArea")
        .map(|n| n.url.as_str())
        .collect();
    let registry = muster_agent::claude::desktop_registry();
    let sessions: Vec<String> = addresses
        .iter()
        .filter_map(|url| muster_agent::claude_identity::session_from_url(url))
        .filter_map(|id| muster_agent::claude_identity::cli_for_desktop(registry.as_deref()?, &id))
        .collect();
    out.push_str(&format!(
        "pages: {} (address kinds: {}); {} show a session the app lists\n",
        addresses.len(),
        addresses
            .iter()
            .map(|url| native_code_send::url_kind(url))
            .collect::<Vec<_>>()
            .join(", "),
        sessions.len()
    ));
    for session in &sessions {
        let found = Conversation::of(&CLAUDE_APP, session)
            .map_err(|e| e.to_string())
            .and_then(|to| {
                native_code_send::shown_controls(&to, &tree)
                    .map_err(|stop| format!("stops at {} ({})", stop.stage.name(), stop.detail))
            });
        out.push_str(&match found {
            Ok(shown) => format!(
                "composer: found, {}, {}; Send buttons beside it: {}{}\n",
                if native_code_send::blank(&tree.nodes[shown.composer].value) {
                    "no draft"
                } else {
                    "holds a draft"
                },
                match elements[shown.composer]
                    .control()
                    .and_then(|c| unsafe { c.CurrentIsOffscreen() })
                {
                    Ok(off) if off.as_bool() => "off screen",
                    Ok(_) => "on screen",
                    Err(_) => "unreadable",
                },
                shown.submits,
                match shown.submit {
                    Some(i) if tree.nodes[i].enabled => ", enabled",
                    Some(_) => ", disabled",
                    None => "",
                }
            ),
            Err(stop) => format!("composer: {stop}\n"),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod device {
    use super::*;
    use muster_agent::profile::CLAUDE_APP;

    /// The session whose conversation the window shows; the tester may name
    /// another one, which is then opened.
    fn conversation() -> Conversation {
        if let Ok(session) = std::env::var("MUSTER_CLAUDE_SESSION") {
            return Conversation::of(&CLAUDE_APP, &session).unwrap();
        }
        let running = provider::claude_app();
        let [found] = &running[..] else {
            panic!("open the Claude desktop app in one window");
        };
        let (tree, _, _) = chat::measured(&chat::chat_window(found.pid).unwrap());
        let registry = muster_agent::claude::desktop_registry().unwrap();
        let shown: Vec<String> = tree
            .nodes
            .iter()
            .filter(|n| n.role == "AXWebArea")
            .filter_map(|n| muster_agent::claude_identity::session_from_url(&n.url))
            .filter_map(|id| muster_agent::claude_identity::cli_for_desktop(&registry, &id))
            .collect();
        let [session] = &shown[..] else {
            panic!("show one Claude Code session in the window");
        };
        Conversation::of(&CLAUDE_APP, session).unwrap()
    }

    /// Reads the window and changes nothing.
    #[test]
    #[ignore = "reads the Claude desktop app on a device"]
    fn the_open_session_reads_as_one_composer() {
        eprint!("{}", diagnostic().unwrap());
        let to = conversation();
        let none: questions::Source = std::sync::Arc::new(|| None);
        let surface = surface(&to, process(&to).unwrap(), &none).unwrap();
        assert!(surface.already_shows(&to).unwrap());
        assert!(to.shown_by(&surface.thread_link().unwrap()));
        surface.editor().unwrap();
    }

    /// Run on the console of a PC where the Claude desktop app shows a
    /// session the tester owns, with an empty composer. Goes through every
    /// step of a send but the press: it writes a prompt, waits for the
    /// enabled Send, takes the prompt back and reads the composer again.
    #[test]
    #[ignore = "drives the Claude desktop app on a device"]
    fn a_written_prompt_is_ready_to_send_and_is_taken_back() {
        let to = conversation();
        let none: questions::Source = std::sync::Arc::new(|| None);
        let surface = surface(&to, process(&to).unwrap(), &none).unwrap();
        for text in [
            "Muster take-back test; this is never sent",
            "Muster take-back test 你好 😀\n\nsecond paragraph\n\n\n- a  b\n- https://example.com/x?y=1&z=2\n\n```rust\n    let a = \"<b>&amp;\";\n\n\tlet c;  \n```\n**bold** _it_ `code` and @nobody; this is never sent",
            "/nothing take-back test; this is never sent",
        ] {
            if !surface.already_shows(&to).unwrap() {
                surface.navigate(to.route()).unwrap();
                thread::sleep(Duration::from_secs(2));
            }
            let (editor, draft) = surface.editor().unwrap();
            assert!(
                native_code_send::blank(&draft),
                "the composer holds a draft"
            );
            let started = Instant::now();
            let front = provider::foreground_pid();
            surface.write(&editor, text).unwrap();
            thread::sleep(Duration::from_millis(300));
            // The composer was blank, so this can only be the test's text.
            let echo = value_of(&editor).and_then(|v| unsafe { v.CurrentValue() });
            eprintln!("value {:?}", echo.map(|v| v.to_string()));
            let look = surface.look().unwrap();
            if let Ok(shown) = surface.controls(&look) {
                eprintln!(
                    "holds {:?}",
                    native_code_send::composer_holds(&look.tree, shown.composer)
                );
            }
            let ready = surface.submit_control(&editor, text).map(|_| ());
            let waited = started.elapsed();
            surface.clear(&editor, text).unwrap();
            surface.input.set(None);
            let (_, left) = surface.editor().unwrap();
            assert!(native_code_send::blank(&left), "the prompt stayed");
            ready.unwrap();
            assert_eq!(provider::foreground_pid(), front, "it took the front");
            eprintln!("Send was ready after {} ms", waited.as_millis());
        }
    }
}
