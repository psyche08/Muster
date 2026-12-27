//! The steps that every Windows adapter takes in an app's window (ADR 0005
//! §8): the window is read and written only while the app draws its page, and
//! nobody who types or points on this PC is disturbed.
use super::{
    chat::{self, Element, Read},
    code::{launch_route, same_app, take_back, write_blank},
    provider,
    visit::{self, Visit},
};
use muster_agent::{
    Error, control_guard,
    controller::ProcessIdentity,
    desktop_chat::AxTree,
    native_code_send::{self, Stage},
};
use std::{
    cell::Cell,
    thread,
    time::{Duration, Instant},
};

const POLL: Duration = Duration::from_millis(60);
/// How long the person at the PC must not have typed or moved the mouse
/// before the app's window may come to the front, and how long to wait for
/// that. They may be the one who just sent the prompt from this PC.
const QUIET: Duration = Duration::from_millis(250);
pub(super) const QUIET_BUDGET: Duration = Duration::from_secs(10);
/// How long to wait for a pause before a prompt is taken back.
const TAKE_BACK_QUIET: Duration = Duration::from_secs(2);
/// How long an app may take to answer again after a write that failed.
const ANSWERS: Duration = Duration::from_secs(5);
/// How long to look for the sign that the app took a prompt it was told to
/// send.
const TAKEN: Duration = Duration::from_secs(1);

/// Wait until nobody types or points on this PC, in any app: what follows
/// may put the app's window in front of the one they use.
pub(super) fn quiet(budget: Duration, check: impl Fn() -> Result<(), Error>) -> Result<(), Error> {
    wait_until(|| chat::input_idle() >= QUIET, budget, check)
}
fn wait_until(
    quiet: impl Fn() -> bool,
    budget: Duration,
    check: impl Fn() -> Result<(), Error>,
) -> Result<(), Error> {
    let deadline = Instant::now() + budget;
    while !quiet() {
        check()?;
        if Instant::now() >= deadline {
            return Err(Error::Conflict(muster_agent::display!(
                agent_errors::APP_BEING_USED_LOCALLY_NOTHING_WRITTEN
            )));
        }
        thread::sleep(POLL);
    }
    Ok(())
}

pub(super) fn changed(app: &str) -> Error {
    Error::Conflict(muster_agent::display!(
        agent_errors::DESKTOP_APP_CHANGED_OR_INPUT,
        app = app
    ))
}

/// An app's window during one operation of Muster's.
pub(super) struct Work {
    app: &'static str,
    identity: ProcessIdentity,
    root: Element,
    /// The last input that was not for this app, once it is fenced. Input
    /// after that while the app is in front stops the operation: it may be
    /// meant for what Muster works on. Input anywhere else is not, and UI
    /// Automation acts on the controls themselves, wherever the keyboard is.
    input: Cell<Option<u64>>,
    /// The window's place on the desktop, put back when the work is over.
    visit: Visit,
}

impl Work {
    pub(super) fn new(
        app: &'static str,
        identity: ProcessIdentity,
        root: Element,
        visit: Visit,
    ) -> Self {
        Self {
            app,
            identity,
            root,
            input: Cell::new(None),
            visit,
        }
    }
    pub(super) fn root(&self) -> &Element {
        &self.root
    }
    pub(super) fn pid(&self) -> u32 {
        self.identity.pid
    }
    pub(super) fn drawn(&self) -> bool {
        self.visit.drawn()
    }
    pub(super) fn check(&self) -> Result<(), Error> {
        control_guard::check()?;
        chat::console_ready()?;
        // The app may activate its window a moment after the step for which
        // it does so.
        self.visit.give_back();
        let pid = self.identity.pid;
        let interrupted = self.input.get().is_some_and(|since| {
            let input = chat::target_input_generation(pid);
            if !chat::in_front(pid) {
                self.input.set(Some(input));
                return false;
            }
            input != since && !self.visit.own(input)
        });
        if interrupted || !same_app(&self.root, self.identity) {
            return Err(changed(self.app));
        }
        Ok(())
    }
    /// Have the app draw its page, which is read as it was otherwise. The
    /// window may have to go above the others for that; it goes back when
    /// the work is over.
    fn draw_while(
        &self,
        budget: Duration,
        check: impl Fn() -> Result<(), Error>,
    ) -> Result<(), Error> {
        // The look itself tells when the app does not answer.
        if self.visit.drawn() || provider::hung(self.root.window()) {
            return Ok(());
        }
        // A click meant for the window in front would land in this one.
        self.quiet(budget, &check)?;
        if self.visit.draw(check)? {
            return Ok(());
        }
        Err(self.undrawn())
    }
    pub(super) fn draw(&self) -> Result<(), Error> {
        self.draw_while(QUIET_BUDGET, || self.check())
    }
    fn undrawn(&self) -> Error {
        Error::Unavailable(muster_agent::display!(
            agent_errors::DESKTOP_APP_WINDOW_NOT_DRAWN,
            app = self.app
        ))
    }
    /// One snapshot of the window while the app draws its page. `check` runs
    /// right before the read. A window that is covered again, such as by the
    /// one that just got the keyboard back, still counts as drawn for a
    /// moment: a read during which that ended is made once more.
    pub(super) fn snapshot(
        &self,
        check: impl Fn() -> Result<(), Error>,
    ) -> Result<(AxTree, Vec<Element>, Read), Error> {
        let read = || {
            self.visit.give_back();
            self.draw_while(QUIET_BUDGET, &check)?;
            check()?;
            Ok(chat::measured(&self.root))
        };
        let first = read()?;
        if self.visit.drawn() {
            return Ok(first);
        }
        read()
    }
    /// Wait until nobody types or points on this PC. Meanwhile the window
    /// does not stay on top of the one they use.
    fn quiet(&self, budget: Duration, check: impl Fn() -> Result<(), Error>) -> Result<(), Error> {
        let lower = || {
            if self.visit.raised() {
                self.visit.end();
            } else {
                self.visit.give_back();
            }
            check()
        };
        wait_until(|| self.idle(), budget, lower)
    }
    /// Whether nobody types or points on this PC now.
    fn idle(&self) -> bool {
        chat::input_idle() >= QUIET || self.visit.own(chat::target_input_generation(0))
    }
    /// Wait until the page is drawn while nobody types or points.
    fn calm_while(
        &self,
        budget: Duration,
        check: impl Fn() -> Result<(), Error>,
    ) -> Result<(), Error> {
        let deadline = Instant::now() + budget;
        let left = || deadline.saturating_duration_since(Instant::now());
        loop {
            self.draw_while(left(), &check)?;
            if self.idle() {
                return Ok(());
            }
            // Between two actions in a menu, input is for the app: it stops
            // the work instead of being waited out.
            if self.visit.held() {
                return check();
            }
            self.quiet(left(), &check)?;
        }
    }
    pub(super) fn calm(&self) -> Result<(), Error> {
        self.calm_while(QUIET_BUDGET, || self.check())
    }
    /// Wait until nobody types or points, and fence input to the app's
    /// window from here on.
    pub(super) fn fence(&self) -> Result<(), Error> {
        self.quiet(QUIET_BUDGET, || self.check())?;
        let input = chat::target_input_generation(self.identity.pid);
        self.input.set(Some(input));
        Ok(())
    }
    pub(super) fn fenced(&self) -> bool {
        self.input.get().is_some()
    }
    /// Follow a link of the app's. It may bring the app to the front, so
    /// nobody may be typing then: in the app, the page would change under
    /// their hands, and in another one the rest would go to this app (ADR
    /// 0006).
    pub(super) fn open(&self, family: &str, route: &str) -> Result<(), Error> {
        self.quiet(QUIET_BUDGET, || self.check())?;
        let opened = self.visit.step(visit::ACTIVATES, || {
            launch_route(self.app, family, route, || self.check())
        });
        if opened.is_err() {
            // The app may have the link all the same.
            self.visit.settle();
        }
        opened
    }
    /// One action on a control. Windows activates the window for it, so the
    /// keyboard goes back right after. The caller waited for a [`Work::calm`]
    /// moment and made its last check.
    pub(super) fn act<T>(&self, act: impl FnOnce() -> T) -> T {
        self.visit.act(visit::ACTIVATES, act)
    }
    /// Several actions between which the app keeps the keyboard, such as
    /// those in a menu that closes without it.
    pub(super) fn hold<T>(&self, acts: impl FnOnce() -> T) -> T {
        self.visit.hold(acts)
    }
    /// Write a prompt into a composer that holds nothing. A write that
    /// failed after it was started goes through `clear`.
    pub(super) fn write(
        &self,
        editor: &Element,
        text: &str,
        clear: impl FnOnce() -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.calm()?;
        let tried = Cell::new(false);
        // Chromium activates the window it writes into.
        let written = self.act(|| {
            write_blank(self.app, editor, text, || {
                self.check()?;
                tried.set(true);
                Ok(())
            })
        });
        let Err(error) = written else {
            return Ok(());
        };
        if !tried.get() {
            return Err(error);
        }
        // The app may still carry the write out.
        let deadline = Instant::now() + ANSWERS;
        while provider::hung(self.root.window()) && Instant::now() < deadline {
            thread::sleep(POLL);
        }
        Err(native_code_send::not_sent(self.app, error, clear()))
    }
    /// Take `text` back out of the composer that `holder` names once the
    /// page is drawn. Input does not stop this: left there, the prompt stops
    /// the next send.
    pub(super) fn take_back(
        &self,
        text: &str,
        holder: impl FnOnce() -> Result<Element, Error>,
    ) -> Result<(), Error> {
        if !same_app(&self.root, self.identity) {
            return Err(changed(self.app));
        }
        // What an undrawn page reports is not what it holds.
        let seen = || {
            self.visit.give_back();
            match self.visit.draw(|| Ok::<_, Error>(()))? {
                true => Ok(()),
                false => Err(self.undrawn()),
            }
        };
        let until = Instant::now() + TAKE_BACK_QUIET;
        let calm = || {
            let left = until.saturating_duration_since(Instant::now());
            if !left.is_zero() {
                let _ = self.calm_while(left, || Ok(()));
            }
            seen()
        };
        calm()?;
        let taken = take_back(self.app, &holder()?, text, seen, |empty| {
            calm()?;
            self.act(empty)
        });
        self.visit.settle();
        taken
    }
    /// Press the button that submits. The provider's own record tells the
    /// rest; `taken` only shows that the app has the prompt and that the
    /// window need not stay on top any longer.
    pub(super) fn submit(
        &self,
        press: impl FnOnce() -> Result<(), Error>,
        taken: impl Fn() -> bool,
    ) -> Result<(), Error> {
        let pressed = self.visit.act(Duration::ZERO, press);
        let deadline = Instant::now() + TAKEN;
        while pressed.is_ok() && self.visit.drawn() && Instant::now() < deadline && !taken() {
            thread::sleep(POLL);
        }
        self.visit.end();
        pressed
    }
    /// The app has all it needs: the keyboard and the window order go back.
    pub(super) fn leave(&self) {
        self.visit.settle();
        self.visit.end();
    }
    pub(super) fn refused(&self, error: windows::core::Error) -> Error {
        Stage::Automation.fail(
            self.app,
            format!("call refused {:#010x}", error.code().0 as u32),
        )
    }
}
