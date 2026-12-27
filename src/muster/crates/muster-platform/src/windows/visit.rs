//! Keep an app's page drawn while Muster works on it (ADR 0005, 0006).
//!
//! Chromium stops drawing a page that nobody can see: its window is fully
//! covered by others, or the display is off. UI Automation then goes on
//! reporting the page as it was. A prompt written into it arrives but is
//! never seen, so it can be neither proven nor taken back.
//!
//! So a window that is not drawn stays on top of the others for the time of
//! the work and then goes back to its place. That does not activate it, but
//! Chromium does when it carries out a write: the keyboard then goes back at
//! once to the window that had it.
use super::chat;
use std::{
    cell::{Cell, RefCell},
    thread,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
        System::Power::{ES_DISPLAY_REQUIRED, SetThreadExecutionState},
        UI::{Accessibility::NotifyWinEvent, WindowsAndMessaging::*},
    },
    core::BOOL,
};

/// How long a raised window may take until it is drawn. Chromium needs
/// under 0.1 s, and a display that was off longer.
const DRAWN: Duration = Duration::from_secs(3);
const POLL: Duration = Duration::from_millis(20);
/// Longer than any single step takes.
const STEP: Duration = Duration::from_secs(60);
/// How long a page that is drawn again takes to report what changed while
/// it was not.
const SETTLED: Duration = Duration::from_millis(400);

/// How long after a write or a link the app may take to activate its window
/// for it.
pub(super) const ACTIVATES: Duration = Duration::from_secs(1);

/// The child window that Chromium keeps over every page it draws and, as a
/// rule, takes away from a page that is not drawn.
const PAGE: &str = "Chrome_RenderWidgetHostHWND";

/// Whether the app draws a page in this window now. A covered page may keep
/// its child window, as Claude's does at times; it is not brought up to date
/// all the same.
pub(super) fn drawn(window: isize) -> bool {
    shows_page(window) && in_view(window)
}
fn shows_page(window: isize) -> bool {
    unsafe extern "system" fn page(child: HWND, found: LPARAM) -> BOOL {
        // SAFETY: a live child handle and the caller's flag.
        unsafe {
            let shown = IsWindowVisible(child) != 0 && is_class(child, PAGE);
            if shown {
                *(found as *mut bool) = true;
            }
            BOOL::from(!shown)
        }
    }
    let mut found = false;
    // SAFETY: the callback runs only during the call, with this flag.
    unsafe {
        EnumChildWindows(window as HWND, Some(page), &mut found as *mut _ as LPARAM);
    }
    found
}

/// Whether some part of the window can be seen.
fn in_view(window: isize) -> bool {
    let over = || {
        walk(window, GW_HWNDPREV)
            .filter(|above| hides(*above as HWND))
            .filter_map(bounds)
            .collect::<Vec<_>>()
    };
    seen(window as HWND)
        && !cloaked(window as HWND)
        && bounds(window).is_none_or(|own| shows_beside(own, &over()))
}
/// Whether `others` leave a part of `own` free. The top left corner of such
/// a part is on an edge of each direction.
fn shows_beside(own: RECT, others: &[RECT]) -> bool {
    let right = others.iter().map(|o| o.right);
    let below = others.iter().map(|o| o.bottom);
    let xs: Vec<i32> = right.chain([own.left]).collect();
    let ys: Vec<i32> = below.chain([own.top]).collect();
    let inside = |x, y, r: &RECT| (r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y);
    xs.iter().any(|x| {
        ys.iter()
            .any(|y| inside(*x, *y, &own) && !others.iter().any(|other| inside(*x, *y, other)))
    })
}
/// Whether nothing below the window shows through it.
fn hides(window: HWND) -> bool {
    // SAFETY: plain calls on a window handle, with out-pointers.
    unsafe {
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE) as u32;
        let (mut alpha, mut flags) = (u8::MAX, 0);
        let solid = style & WS_EX_LAYERED == 0
            || GetLayeredWindowAttributes(window, std::ptr::null_mut(), &mut alpha, &mut flags)
                != 0
                && flags & LWA_COLORKEY == 0
                && (flags & LWA_ALPHA == 0 || alpha == u8::MAX);
        seen(window) && !cloaked(window) && style & WS_EX_TRANSPARENT == 0 && solid
    }
}
/// Where the window is on the desktop, without the borders that nobody sees:
/// those of a maximized window reach beyond the screen.
fn bounds(window: isize) -> Option<RECT> {
    let mut bounds = RECT::default();
    // SAFETY: an out-pointer whose size is stated.
    let read = unsafe {
        DwmGetWindowAttribute(
            window as HWND,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            &mut bounds as *mut _ as *mut _,
            size_of::<RECT>() as u32,
        )
    };
    (read == 0).then_some(bounds)
}

/// Which window has the keyboard, and the last input on this PC.
#[derive(Clone, Copy)]
pub(super) struct Keyboard {
    front: isize,
    input: u64,
}
impl Keyboard {
    pub(super) fn now() -> Self {
        Self {
            front: front(),
            input: chat::target_input_generation(0),
        }
    }
    /// The same, unless a window of this process has the keyboard.
    pub(super) fn outside(pid: u32) -> Option<Self> {
        let now = Self::now();
        let mut owner = 0;
        // SAFETY: a plain call on a window handle, with an out-pointer.
        unsafe { GetWindowThreadProcessId(now.front as HWND, &mut owner) };
        (now.front != 0 && owner != pid).then_some(now)
    }
    /// Give the keyboard back once the process takes it, which it may still
    /// do for a link that did not work out.
    pub(super) fn restore(self, pid: u32, limit: Duration) {
        let deadline = Instant::now() + limit;
        while Instant::now() < deadline {
            if front() != 0 && Self::outside(pid).is_none() {
                activate(self.front);
                return;
            }
            thread::sleep(POLL);
        }
    }
}

/// An app's window while Muster works on it. When the work ends, the
/// keyboard is with the window that a person used last, and this window is
/// below the ones that covered it.
pub(super) struct Visit {
    window: isize,
    /// When another window had the keyboard last.
    before: Cell<Keyboard>,
    /// Until when a step of Muster's may still activate the window.
    activates: Cell<Instant>,
    /// The windows above this one before Muster's first step, the nearest
    /// first.
    above: RefCell<Vec<isize>>,
    /// Set while Muster keeps the window on top of the others.
    raised: Cell<bool>,
    /// Set while the keyboard stays with the window between steps.
    held: Cell<bool>,
    /// The last input that Windows made up for an action of Muster's.
    own: Cell<Option<u64>>,
}

impl Visit {
    pub(super) fn new(window: isize) -> Self {
        Self {
            window,
            before: Cell::new(Keyboard::now()),
            activates: Cell::new(Instant::now()),
            above: RefCell::default(),
            // A daemon that was killed during a send left it so.
            raised: Cell::new(marked(window)),
            held: Cell::new(false),
            own: Cell::new(None),
        }
    }
    /// A window that Muster just had the app show, over the one that had
    /// the keyboard then.
    pub(super) fn shown(window: isize, before: Keyboard) -> Self {
        let visit = Self::new(window);
        visit.before.set(before);
        visit.activates.set(Instant::now() + ACTIVATES);
        visit
            .above
            .replace(Vec::from_iter(Some(before.front).filter(|w| normal(*w))));
        visit
    }
    /// Whether the app draws a page in the window now.
    pub(super) fn drawn(&self) -> bool {
        drawn(self.window)
    }
    /// Whether Muster keeps the window on top of the others now.
    pub(super) fn raised(&self) -> bool {
        self.raised.get()
    }
    /// Have the page drawn: the window goes on top of the others, without
    /// the keyboard. Returns whether it is drawn in the end; it is not on
    /// another virtual desktop. `check` runs while waiting.
    pub(super) fn draw<E>(&self, check: impl Fn() -> Result<(), E>) -> Result<bool, E> {
        if self.drawn() {
            return Ok(true);
        }
        if cloaked(self.window as HWND) {
            return Ok(false);
        }
        // SAFETY: a plain call. It brings back a display that is off.
        unsafe { SetThreadExecutionState(ES_DISPLAY_REQUIRED) };
        self.raise();
        let deadline = Instant::now() + DRAWN;
        while !self.drawn() {
            check()?;
            if Instant::now() >= deadline {
                return Ok(false);
            }
            announce(self.window);
            thread::sleep(POLL);
        }
        // A page that kept its child window looks drawn as soon as it is in
        // view, before Chromium knows that it is.
        announce(self.window);
        thread::sleep(SETTLED);
        Ok(true)
    }
    fn raise(&self) {
        if !self.raised.get() {
            if on_top(self.window as HWND) {
                return;
            }
            self.note_place();
            self.raised.set(true);
        }
        mark(self.window, true);
        // Only as one that stays on top may a program in the background put
        // a window above the one in front. It also stays drawn when that
        // one gets the keyboard back.
        place(self.window, HWND_TOPMOST);
    }
    fn note_place(&self) {
        if self.above.borrow().is_empty() {
            self.above.replace(
                walk(self.window, GW_HWNDPREV)
                    .filter(|window| normal(*window))
                    .collect(),
            );
        }
    }
    /// One step of Muster's that may give the window the keyboard, also `late`
    /// after it. It goes back at once, whatever was typed during the step: it
    /// was meant for the other window.
    pub(super) fn step<T>(&self, late: Duration, step: impl FnOnce() -> T) -> T {
        let before = Keyboard::now();
        if before.front == self.window {
            // From an earlier step of Muster's, or because a person gave it
            // since.
            if before.input != self.before.get().input && !self.own(before.input) {
                self.before.set(before);
            }
        } else if before.front != 0 {
            self.before.set(before);
            self.note_place();
        }
        self.activates.set(Instant::now() + STEP);
        let done = step();
        self.activates.set(Instant::now() + late);
        self.give_back();
        done
    }
    /// One action on a control, else a [`Visit::step`]. Windows activates the
    /// window for it. Where a program in the background may not do that,
    /// it presses a key without a meaning first, which counts as input on
    /// this PC but is none of a person's.
    pub(super) fn act<T>(&self, late: Duration, act: impl FnOnce() -> T) -> T {
        let act = || {
            let before = Keyboard::now();
            let done = act();
            let now = Keyboard::now();
            let activated = before.front != self.window && now.front == self.window;
            if activated && now.input != before.input {
                self.own.set(Some(now.input));
            }
            done
        };
        if self.held.get() {
            act()
        } else {
            self.step(late, act)
        }
    }
    /// Whether `input`, the last one on this PC, came from an action of
    /// Muster's.
    pub(super) fn own(&self, input: u64) -> bool {
        self.own.get() == Some(input)
    }
    /// Several actions between which the window keeps the keyboard, such as
    /// those in a menu that closes without it.
    pub(super) fn hold<T>(&self, acts: impl FnOnce() -> T) -> T {
        self.step(ACTIVATES, || {
            self.held.set(true);
            let done = acts();
            self.held.set(false);
            done
        })
    }
    pub(super) fn held(&self) -> bool {
        self.held.get()
    }
    /// Give the keyboard back when Muster's last step took it. A person who
    /// typed or pointed since the app could still take it for that step
    /// keeps it here. Returns whether another window has the keyboard.
    pub(super) fn give_back(&self) -> bool {
        let now = Keyboard::now();
        if self.held.get() {
            return now.front != self.window;
        }
        if now.front != self.window {
            if now.front != 0 {
                self.before.set(now);
            }
            return true;
        }
        let before = self.before.get();
        if before.front == self.window
            || (before.input != now.input
                && !self.own(now.input)
                && Instant::now() >= self.activates.get())
        {
            return false;
        }
        self.activates.set(Instant::now());
        self.before.set(Keyboard {
            input: now.input,
            ..before
        });
        // A menu or a dialog may be gone since; what it was over is not.
        let given = std::iter::once(before.front)
            .chain(self.above.borrow().iter().rev().copied())
            .find(|window| seen(*window as HWND) && !cloaked(*window as HWND))
            .is_some_and(activate);
        if !given {
            log::warn!("the keyboard did not go back to the window that had it");
        }
        // A window that always stays on top covers this one again now.
        if self.raised.get() {
            place(self.window, HWND_TOPMOST);
            announce(self.window);
        }
        given
    }
    /// Wait until the app can no longer take the keyboard for the last step.
    pub(super) fn settle(&self) {
        while Instant::now() < self.activates.get() {
            self.give_back();
            thread::sleep(POLL);
        }
    }
    /// Put the keyboard and the window order back.
    pub(super) fn end(&self) {
        let elsewhere = self.give_back();
        let raised = self.raised.replace(false);
        if raised {
            place(self.window, HWND_NOTOPMOST);
            mark(self.window, false);
        }
        let above = self.above.take();
        if elsewhere && !above.is_empty() {
            // Of those that are below it now, the lowest. When all are gone,
            // the window that is used instead.
            let still = |window: &isize| seen(*window as HWND) && !on_top(*window as HWND);
            let lowest = walk(self.window, GW_HWNDNEXT)
                .filter(|window| above.contains(window) && still(window))
                .last();
            let below = lowest.or_else(|| {
                let front = front();
                let gone = !above.iter().any(still);
                (gone && normal(front) && walk(self.window, GW_HWNDNEXT).any(|w| w == front))
                    .then_some(front)
            });
            if let Some(below) = below {
                place(self.window, below as HWND);
            }
        }
        if raised {
            announce(self.window);
        }
    }
}
impl Drop for Visit {
    fn drop(&mut self) {
        self.end();
    }
}

/// The window that has the keyboard, 0 while none has. UI Automation activates
/// the page inside an app's window: Windows then names that child window.
fn front() -> isize {
    // SAFETY: plain calls; a null window has no ancestor.
    unsafe { GetAncestor(GetForegroundWindow(), GA_ROOT) as isize }
}
fn activate(window: isize) -> bool {
    // SAFETY: a plain call on a window handle.
    unsafe { SetForegroundWindow(window as HWND) != 0 }
}
fn seen(window: HWND) -> bool {
    // SAFETY: plain calls; a handle that is gone or null is not visible.
    unsafe { IsWindowVisible(window) != 0 && IsIconic(window) == 0 }
}

/// Whether a person sees the window here and it does not always stay on top.
/// The desktop is no such window: nothing goes below it.
fn normal(window: isize) -> bool {
    let window = window as HWND;
    let desktop = || {
        ["Progman", "WorkerW"]
            .iter()
            .any(|name| is_class(window, name))
    };
    seen(window) && !on_top(window) && !cloaked(window) && !desktop()
}
fn is_class(window: HWND, name: &str) -> bool {
    let mut class = [0u16; 64];
    // SAFETY: a window handle and a buffer of the stated length.
    let len = unsafe { GetClassNameW(window, class.as_mut_ptr(), class.len() as i32) };
    class[..len.max(0) as usize]
        .iter()
        .copied()
        .eq(name.encode_utf16())
}
/// A window that Muster keeps on top carries a mark, so that a later send
/// can tell it from one that a person keeps there.
const MARK: windows_sys::core::PCWSTR = windows_sys::core::w!("Muster.Visit");
fn mark(window: isize, set: bool) {
    let window = window as HWND;
    // SAFETY: plain calls on a window handle; the value is no pointer.
    unsafe {
        if set {
            SetPropW(window, MARK, 1 as HANDLE);
        } else {
            RemovePropW(window, MARK);
        }
    }
}
fn marked(window: isize) -> bool {
    // SAFETY: a plain call on a window handle.
    on_top(window as HWND) && !unsafe { GetPropW(window as HWND, MARK) }.is_null()
}
/// The windows above or below this one, the nearest first.
fn walk(window: isize, to: GET_WINDOW_CMD) -> impl Iterator<Item = isize> {
    std::iter::successors(Some(window), move |window| {
        // SAFETY: a plain call on a window handle; null ends the walk.
        Some(unsafe { GetWindow(*window as HWND, to) } as isize).filter(|next| *next != 0)
    })
    .skip(1)
}
fn on_top(window: HWND) -> bool {
    // SAFETY: a plain call on a window handle.
    unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0 }
}
/// Whether Windows hides the window although it counts as visible, such as
/// one on another virtual desktop.
fn cloaked(window: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: an out-pointer whose size is stated.
    let read = unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED as u32,
            &mut cloaked as *mut _ as *mut _,
            size_of::<u32>() as u32,
        )
    };
    read == 0 && cloaked != 0
}
/// Change only the window's place among the others, without waiting for an
/// app that does not answer.
fn place(window: isize, after: HWND) {
    let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS;
    // SAFETY: a plain call on window handles.
    unsafe { SetWindowPos(window as HWND, after, 0, 0, 0, 0, keep) };
}
/// Chromium looks again at what covers its windows when Windows reports a
/// change of a window, but a new order alone is not reported.
fn announce(window: isize) {
    // SAFETY: a plain call; it carries no data.
    unsafe {
        NotifyWinEvent(
            EVENT_OBJECT_STATECHANGE,
            window as HWND,
            OBJID_WINDOW,
            CHILDID_SELF as i32,
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tests change one order of windows, that of this desktop.
    fn alone() -> std::sync::MutexGuard<'static, ()> {
        static ORDER: std::sync::Mutex<()> = std::sync::Mutex::new(());
        ORDER.lock().unwrap_or_else(|held| held.into_inner())
    }
    fn above(above: isize, window: isize) -> bool {
        walk(window, GW_HWNDPREV).any(|window| window == above)
    }

    /// A plain window of this test, `child` with a page like Chromium's.
    struct Own(HWND);
    impl Own {
        fn new(child: Option<&str>, shown: bool) -> Self {
            let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
            let make = |class: &str, style: u32, parent: HWND| unsafe {
                CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    wide(class).as_ptr(),
                    std::ptr::null(),
                    style,
                    -30000,
                    -30000,
                    10,
                    10,
                    parent,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                )
            };
            let top = make("STATIC", WS_POPUP, std::ptr::null_mut());
            assert!(!top.is_null());
            unsafe { ShowWindow(top, SW_SHOWNOACTIVATE) };
            if let Some(class) = child {
                let name = wide(class);
                let known = WNDCLASSW {
                    lpfnWndProc: Some(DefWindowProcW),
                    lpszClassName: name.as_ptr(),
                    ..unsafe { std::mem::zeroed() }
                };
                unsafe { RegisterClassW(&known) };
                let visible = if shown { WS_VISIBLE } else { 0 };
                assert!(!make(class, WS_CHILD | visible, top).is_null());
            }
            Self(top)
        }
        /// Moved to the side, so that a part of what is below shows.
        fn aside(self) -> Self {
            let keep = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
            unsafe { SetWindowPos(self.0, std::ptr::null_mut(), -29995, -30000, 0, 0, keep) };
            self
        }
    }
    impl Drop for Own {
        fn drop(&mut self) {
            unsafe { DestroyWindow(self.0) };
        }
    }

    #[test]
    fn a_page_is_drawn_while_its_child_window_is_shown() {
        let _alone = alone();
        for (child, shown, expected) in [
            (Some(PAGE), true, true),
            (Some(PAGE), false, false),
            (Some("STATIC"), true, false),
            (None, false, false),
        ] {
            let window = Own::new(child, shown);
            assert_eq!(drawn(window.0 as isize), expected, "{child:?} {shown}");
        }
    }

    #[test]
    fn a_raised_window_goes_back_below_the_one_that_covered_it() {
        let _alone = alone();
        let under = Own::new(Some(PAGE), true);
        let over = Own::new(None, false);
        let (window, cover) = (under.0 as isize, over.0 as isize);
        place(window, over.0);
        assert!(above(cover, window));
        let visit = Visit::new(window);
        visit.raise();
        assert!(!above(cover, window));
        assert!(on_top(under.0));
        // Raised once more, it still goes back to the place it came from.
        visit.raise();
        drop(visit);
        assert!(above(cover, window));
        assert!(!on_top(under.0));
    }

    #[test]
    fn a_covered_page_is_not_drawn_although_its_child_window_is_shown() {
        let _alone = alone();
        let under = Own::new(Some(PAGE), true);
        let over = Own::new(None, false);
        let (window, cover) = (under.0 as isize, over.0 as isize);
        place(window, over.0);
        assert!(shows_page(window) && !drawn(window));
        let visit = Visit::new(window);
        assert_eq!(visit.draw(|| Ok::<_, ()>(())), Ok(true));
        assert!(drawn(window) && !above(cover, window));
        drop(visit);
        assert!(above(cover, window));
    }

    #[test]
    fn a_part_that_no_window_covers_is_in_view() {
        let rect = |left, top, right, bottom| RECT {
            left,
            top,
            right,
            bottom,
        };
        let own = rect(0, 0, 100, 100);
        let (left, right) = (rect(-9, 0, 50, 100), rect(50, 0, 100, 100));
        for (others, expected) in [
            (vec![], true),
            (vec![own], false),
            (vec![rect(-7, -7, 107, 107)], false),
            (vec![left], true),
            (vec![left, right], false),
            // A gap of one pixel, between the two and at the bottom.
            (vec![left, rect(51, 0, 100, 100)], true),
            (vec![left, rect(50, 0, 100, 99)], true),
            // A hole in the middle, and windows elsewhere.
            (
                vec![
                    rect(0, 0, 100, 40),
                    rect(0, 60, 100, 100),
                    rect(0, 0, 40, 100),
                    rect(60, 0, 100, 100),
                ],
                true,
            ),
            (vec![rect(200, 0, 300, 100)], true),
        ] {
            assert_eq!(shows_beside(own, &others), expected);
        }
        assert!(!shows_beside(rect(0, 0, 0, 0), &[]));
    }

    #[test]
    fn a_window_that_is_drawn_keeps_its_place() {
        let _alone = alone();
        let under = Own::new(Some(PAGE), true);
        let over = Own::new(None, false).aside();
        let (window, cover) = (under.0 as isize, over.0 as isize);
        place(window, over.0);
        let visit = Visit::new(window);
        assert_eq!(visit.draw(|| Ok::<_, ()>(())), Ok(true));
        assert!(above(cover, window));
    }

    #[test]
    fn a_window_that_came_up_in_a_step_goes_back_to_its_place() {
        let _alone = alone();
        let under = Own::new(Some(PAGE), true);
        let over = Own::new(None, false);
        let (window, cover) = (under.0 as isize, over.0 as isize);
        place(window, over.0);
        let visit = Visit::new(window);
        // Without a window that has the keyboard, no place is noted.
        visit.note_place();
        visit.step(ACTIVATES, || place(window, HWND_TOP));
        drop(visit);
        assert!(above(cover, window));
        assert!(!above(window, cover));
    }

    #[test]
    fn a_raised_window_goes_back_below_all_that_covered_it() {
        let _alone = alone();
        let own = [(); 3].map(|_| Own::new(None, false));
        let [window, left, right] = [0, 1, 2].map(|i| own[i].0 as isize);
        place(left, own[2].0);
        place(window, own[1].0);
        let visit = Visit::new(window);
        visit.raise();
        // A person takes the other one meanwhile.
        place(left, HWND_TOP);
        assert!(above(left, right));
        drop(visit);
        assert!(above(left, window) && above(right, window));
    }

    #[test]
    fn a_window_that_a_person_keeps_on_top_stays_there() {
        let _alone = alone();
        let own = Own::new(None, false);
        let window = own.0 as isize;
        place(window, HWND_TOPMOST);
        let visit = Visit::new(window);
        visit.raise();
        drop(visit);
        assert!(on_top(own.0));
    }

    #[test]
    fn a_window_left_on_top_by_a_killed_daemon_comes_down() {
        let _alone = alone();
        let own = Own::new(None, false);
        let window = own.0 as isize;
        let killed = Visit::new(window);
        killed.raise();
        std::mem::forget(killed);
        assert!(on_top(own.0));
        drop(Visit::new(window));
        assert!(!on_top(own.0));
    }

    #[test]
    fn nothing_goes_below_the_desktop() {
        let _alone = alone();
        let window = Own::new(None, false);
        assert!(normal(window.0 as isize));
        let desktop = unsafe { GetShellWindow() } as isize;
        assert!(!normal(desktop));
    }

    #[test]
    fn a_stopped_operation_puts_the_window_back() {
        let _alone = alone();
        let under = Own::new(None, false);
        let over = Own::new(None, false);
        let (window, cover) = (under.0 as isize, over.0 as isize);
        place(window, over.0);
        let visit = Visit::new(window);
        assert_eq!(visit.draw(|| Err("stopped")), Err("stopped"));
        drop(visit);
        assert!(above(cover, window));
    }

    #[test]
    fn the_keyboard_is_not_given_back_between_held_actions() {
        let _alone = alone();
        let own = Own::new(None, false);
        let visit = Visit::new(own.0 as isize);
        assert!(!visit.held());
        let inside = visit.hold(|| {
            let before = visit.before.get().front;
            // Not a step of its own: that would end the hold.
            visit.act(ACTIVATES, || ());
            (visit.held(), visit.before.get().front == before)
        });
        assert_eq!(inside, (true, true));
        assert!(!visit.held());
    }

    #[test]
    fn only_input_made_up_for_an_action_is_not_a_persons() {
        let _alone = alone();
        let own = Own::new(None, false);
        let visit = Visit::new(own.0 as isize);
        let input = Keyboard::now().input;
        // The action did not activate the window, so nothing was made up.
        visit.act(ACTIVATES, || ());
        assert!(!visit.own(input));
        visit.own.set(Some(input));
        assert!(visit.own(input) && !visit.own(input + 1));
    }
}
