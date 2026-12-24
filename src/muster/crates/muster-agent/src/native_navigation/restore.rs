//! Records only operations that actually dispatched native navigation.
use crate::{Error, controller::ProcessIdentity};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Default)]
pub struct Navigation(Arc<Record>, Option<Inspection>);
pub type WindowHint = Arc<dyn std::any::Any + Send + Sync>;
#[derive(Clone)]
pub struct Inspection {
    pub session: Arc<str>,
    pub hint: Option<WindowHint>,
}
#[derive(Clone)]
pub struct BorrowedDisclosure {
    pub target: crate::ax_engine::sidebar::nested::NestedSession,
    pub reached_child: bool,
}
pub type DisclosureSlot = Arc<Mutex<Option<BorrowedDisclosure>>>;
type DisclosureOwner = (
    DisclosureSlot,
    Arc<AtomicBool>,
    Arc<dyn Fn() -> Result<(), Error> + Send + Sync>,
);

struct Record {
    disclosure: std::sync::OnceLock<DisclosureOwner>,
    window: std::sync::OnceLock<Box<dyn std::any::Any + Send + Sync>>,
    dispatched: AtomicBool,
    may_activate: AtomicBool,
    foreground: Mutex<Option<ProcessIdentity>>,
    created: Mutex<Option<String>>,
    workers: tokio::sync::watch::Sender<usize>,
}
impl Default for Record {
    fn default() -> Self {
        Self {
            disclosure: Default::default(),
            window: Default::default(),
            dispatched: Default::default(),
            may_activate: Default::default(),
            foreground: Default::default(),
            created: Default::default(),
            workers: tokio::sync::watch::channel(0).0,
        }
    }
}
pub(crate) struct Worker(Navigation);
impl Drop for Worker {
    fn drop(&mut self) {
        self.0.0.workers.send_modify(|count| *count -= 1);
    }
}
tokio::task_local! { pub(crate) static NAVIGATION: Navigation; }

impl Navigation {
    pub fn enable_disclosure(
        &self,
        slot: DisclosureSlot,
        sidebar: Arc<AtomicBool>,
        owner: impl Fn() -> Result<(), Error> + Send + Sync + 'static,
    ) {
        let _ = self.0.disclosure.set((slot, sidebar, Arc::new(owner)));
    }

    /// Only borrow a collapsed sidebar on an owned page. Journal before
    /// dispatch, including when the platform cannot confirm the press.
    pub fn reveal_sidebar(
        press: impl FnOnce() -> Result<(), Error>,
        check: impl FnOnce() -> Result<(), Error>,
    ) -> Result<bool, Error> {
        let Some(scope) = NAVIGATION.try_with(Clone::clone).ok() else {
            return Ok(false);
        };
        let Some((_, borrowed, owner)) = scope.0.disclosure.get() else {
            return Ok(false);
        };
        if scope.1.is_some() || borrowed.load(Ordering::Acquire) {
            return Ok(false);
        }
        owner()?;
        check()?;
        if borrowed.swap(true, Ordering::AcqRel) {
            return Ok(false);
        }
        dispatch(false);
        press()?;
        Ok(true)
    }

    /// Journal before AXPress: even an error may follow a delivered press.
    pub fn expand(
        target: &crate::ax_engine::sidebar::nested::NestedSession,
        press: impl FnOnce() -> Result<(), Error>,
        check: impl FnOnce() -> Result<(), Error>,
    ) -> Result<(), Error> {
        let scope = NAVIGATION.try_with(Clone::clone).ok();
        let (slot, _, owner) = scope
            .as_ref()
            .and_then(|n| n.0.disclosure.get())
            .ok_or_else(|| {
                Error::Unavailable(crate::display!(
                    agent_errors::NO_OWNED_DESKTOP_SNAPSHOT_NESTED_NAVIGATION
                ))
            })?;
        owner()?;
        let mut journal = slot.lock().unwrap();
        if journal.is_some() {
            return Err(Error::Conflict(crate::display!(
                agent_errors::NESTED_DISCLOSURE_ALREADY_BORROWED
            )));
        }
        check()?;
        *journal = Some(BorrowedDisclosure {
            target: target.clone(),
            reached_child: false,
        });
        dispatch(false);
        drop(journal);
        press()
    }

    pub(super) fn reached_child() {
        let _ = NAVIGATION.try_with(|scope| {
            if let Some((slot, _, _)) = scope.0.disclosure.get()
                && let Some(entry) = slot.lock().unwrap().as_mut()
            {
                entry.reached_child = true;
            }
        });
    }
    pub fn for_inspection(session: &str, hint: Option<WindowHint>) -> Self {
        Self(
            Default::default(),
            Some(Inspection {
                session: session.into(),
                hint,
            }),
        )
    }

    pub fn inspection() -> Option<Inspection> {
        NAVIGATION.try_with(|scope| scope.1.clone()).ok().flatten()
    }

    /// Nested preparation and execution must inherit the same window, even in
    /// callers that do not request restoration (e.g. model options).
    pub async fn with_window_scope<T>(operation: impl Future<Output = T>) -> T {
        if NAVIGATION.try_with(|_| ()).is_ok() {
            operation.await
        } else {
            Self::default().scope(operation).await
        }
    }
    pub fn bind_window<W: 'static + Send + Sync + Clone + PartialEq>(
        current: W,
    ) -> Result<W, Error> {
        if let Ok(scope) = NAVIGATION.try_with(Clone::clone) {
            let bound = scope.0.window.get_or_init(|| Box::new(current.clone()));
            if bound.downcast_ref::<W>() != Some(&current) {
                return Err(Error::Conflict(crate::display!(
                    agent_errors::SELECTED_DESKTOP_WINDOW_CHANGED_OPERATION
                )));
            }
        }
        Ok(current)
    }

    pub(crate) fn worker(&self) -> Worker {
        self.0.workers.send_modify(|count| *count += 1);
        Worker(self.clone())
    }
    pub fn busy(&self) -> bool {
        *self.0.workers.borrow() > 0
    }
    pub async fn drain(&self) {
        let mut rx = self.0.workers.subscribe();
        let _ = rx.wait_for(|n| *n == 0).await;
    }
    /// Not an `async fn`, which would hold `f` twice (ADR 0001).
    pub fn scope<F: Future>(&self, f: F) -> tokio::task::futures::TaskLocalFuture<Navigation, F> {
        NAVIGATION.scope(self.clone(), f)
    }
    pub fn dispatched(&self) -> bool {
        self.0.dispatched.load(Ordering::Acquire)
    }
    pub fn may_activate(&self) -> bool {
        self.0.may_activate.load(Ordering::Acquire)
    }
    pub fn foreground(&self) -> Option<ProcessIdentity> {
        *self.0.foreground.lock().unwrap()
    }
    pub fn created(&self) -> Option<String> {
        self.0.created.lock().unwrap().clone()
    }
}
pub fn observed_foreground(process: Option<ProcessIdentity>) {
    let _ = NAVIGATION.try_with(|n| *n.0.foreground.lock().unwrap() = process);
}

pub fn dispatch(may_activate: bool) {
    let _ = NAVIGATION.try_with(|n| {
        n.0.dispatched.store(true, Ordering::Release);
        if may_activate {
            n.0.may_activate.store(true, Ordering::Release);
        }
    });
}
pub fn created(session: &str) {
    let _ = NAVIGATION.try_with(|n| *n.0.created.lock().unwrap() = Some(session.to_owned()));
}

#[derive(Clone, PartialEq, Eq)]
pub enum Page {
    Code(String),
    Chat(String),
    Creation(String),
}

/// All three observations are required again immediately before a restore action.
pub fn ownership(
    generation: (u64, u64),
    front: (ProcessIdentity, Option<ProcessIdentity>),
    destination: (&Page, Option<&Page>),
) -> Result<(), Error> {
    if generation.0 != generation.1 {
        return Err(Error::Conflict(crate::display!(
            agent_errors::LOCAL_HID_INPUT_CHANGED
        )));
    }
    if Some(front.0) != front.1 {
        return Err(Error::Conflict(crate::display!(
            agent_errors::FOREGROUND_APPLICATION_CHANGED
        )));
    }
    if Some(destination.0) != destination.1 {
        return Err(Error::Conflict(crate::display!(
            agent_errors::SELECTED_SESSION_CHANGED_UNOBSERVABLE
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn nested_disclosure_requires_owner_and_journals_even_a_failed_press() {
        let scope = Navigation::default();
        let slot = DisclosureSlot::default();
        let target = crate::ax_engine::sidebar::nested::NestedSession {
            parent: "parent".into(),
            child: "child".into(),
            parent_desktop: "parent-desktop".into(),
            child_desktop: "child-desktop".into(),
            parent_title: "Parent".into(),
            child_title: "Child".into(),
            provenance: "Started by Claude from Parent".into(),
        };
        let refused = || Err(Error::Conflict("changed".into()));
        scope
            .scope(async {
                assert!(Navigation::expand(&target, || panic!(), || Ok(())).is_err());
                scope.enable_disclosure(slot.clone(), Default::default(), || Ok(()));
                assert!(Navigation::expand(&target, || panic!(), refused).is_err());
                assert!(!scope.dispatched() && slot.lock().unwrap().is_none());
                assert!(Navigation::expand(&target, refused, || Ok(())).is_err());
                assert!(
                    scope.dispatched()
                        && slot.lock().unwrap().as_ref().map(|entry| &entry.target)
                            == Some(&target)
                );
                assert!(Navigation::expand(&target, || panic!(), || Ok(())).is_err());
            })
            .await;
    }

    #[tokio::test]
    async fn sidebar_press_is_owned_and_a_failed_press_is_not_retried() {
        let scope = Navigation::default();
        let borrowed = Arc::new(AtomicBool::new(false));
        scope
            .scope(async {
                let refused = || Err(Error::Conflict("changed".into()));
                assert!(!Navigation::reveal_sidebar(|| panic!(), || Ok(())).unwrap());
                scope.enable_disclosure(Default::default(), borrowed.clone(), || Ok(()));
                assert!(Navigation::reveal_sidebar(|| panic!(), refused).is_err());
                assert!(!scope.dispatched());
                assert!(Navigation::reveal_sidebar(refused, || Ok(())).is_err());
                assert!(scope.dispatched() && borrowed.load(Ordering::Acquire));
                assert!(!Navigation::reveal_sidebar(|| panic!(), || Ok(())).unwrap());
            })
            .await;
    }

    #[tokio::test]
    async fn one_window_is_pinned_across_workers_but_not_across_operations() {
        use crate::{control_guard, native_scan::preferred_window};
        // Both sidebars contain the same target; window 1 has a duplicate too.
        let windows = [0usize, 1];
        let rows = [vec!["target"], vec!["target", "target", "other"]];
        for preferred in windows {
            Navigation::with_window_scope(async {
                let selected =
                    *preferred_window(&windows, Some(&preferred), None, |_| true).unwrap();
                let root = Navigation::bind_window(selected).unwrap();
                let candidates = rows[root].iter().filter(|r| **r == "target").count();
                assert_eq!(candidates, if preferred == 0 { 1 } else { 2 });
                if preferred == 0 {
                    assert!(!rows[root].contains(&"other"));
                }
                control_guard::spawn_blocking(move || {
                    assert!(Navigation::bind_window(1 - root).is_err());
                    assert_eq!(Navigation::bind_window(root).unwrap(), root);
                })
                .await
                .unwrap();
            })
            .await;
        }
    }

    struct FakeHost {
        hid: u64,
        front: ProcessIdentity,
        shown: Page,
        session_returns: usize,
        focus_returns: usize,
    }
    impl FakeHost {
        fn borrowed() -> Self {
            Self {
                hid: 5,
                front: ProcessIdentity { pid: 2, start: 1 },
                shown: Page::Code("B".into()),
                session_returns: 0,
                focus_returns: 0,
            }
        }
        fn finish(&mut self, original: Option<Page>) {
            let target = Self::borrowed();
            if ownership(
                (target.hid, self.hid),
                (target.front, Some(self.front)),
                (&target.shown, Some(&self.shown)),
            )
            .is_err()
            {
                return;
            }
            if let Some(page) = original {
                self.shown = page;
                self.session_returns += 1;
            }
            self.focus_returns += 1;
        }
    }
    #[tokio::test]
    async fn dispatch_marker_survives_failure_timeout_and_worker_cancellation() {
        for mode in 0..3 {
            let log = Navigation::default();
            let run = log.scope(async {
                crate::control_guard::spawn_blocking(|| dispatch(true))
                    .await
                    .unwrap();
                match mode {
                    0 => Ok(()),
                    1 => Err("failed"),
                    _ => std::future::pending().await,
                }
            });
            let _ = tokio::time::timeout(std::time::Duration::from_millis(200), run).await;
            assert!(log.dispatched() && log.may_activate());
            let mut host = FakeHost::borrowed();
            host.finish(Some(Page::Code("A".into())));
            assert_eq!((host.session_returns, host.focus_returns), (1, 1));
        }
    }
    #[tokio::test]
    async fn cancellation_waits_for_a_dispatched_os_worker() {
        let journal = Navigation::default();
        let (release, wait) = std::sync::mpsc::channel();
        journal
            .scope(async {
                drop(crate::control_guard::spawn_blocking(move || {
                    wait.recv_timeout(std::time::Duration::from_secs(2))
                        .unwrap();
                    dispatch(true);
                }));
            })
            .await;
        assert!(journal.busy());
        assert!(!journal.dispatched());
        release.send(()).unwrap();
        journal.drain().await;
        assert!(journal.dispatched());
    }
    #[test]
    fn user_takeover_cancels_all_cleanup_and_unknown_original_only_restores_focus() {
        let mut host = FakeHost::borrowed();
        host.hid += 1;
        host.finish(None);
        assert_eq!(host.focus_returns, 0);
        let mut host = FakeHost::borrowed();
        host.shown = Page::Chat("C".into());
        host.finish(None);
        assert_eq!(host.focus_returns, 0);
        let mut host = FakeHost::borrowed();
        host.front.start += 1;
        host.finish(None);
        assert_eq!(host.focus_returns, 0);
        let mut host = FakeHost::borrowed();
        host.finish(None);
        assert_eq!((host.session_returns, host.focus_returns), (0, 1));
    }
}

/// The timer may consume only the exact Arc issued at this completion.
pub fn take_ticket<K: std::hash::Hash + Eq, T>(
    slots: &mut std::collections::HashMap<K, Arc<T>>,
    key: &K,
    ticket: &Arc<T>,
) -> Option<Arc<T>> {
    if slots.get(key).is_some_and(|s| Arc::ptr_eq(s, ticket)) {
        slots.remove(key)
    } else {
        None
    }
}
#[cfg(test)]
mod debounce_tests {
    use super::*;
    #[test]
    fn two_consecutive_operations_only_finish_the_last_ticket() {
        let first = Arc::new("A");
        let second = Arc::new("A");
        let mut slots = std::collections::HashMap::from([("provider", second.clone())]);
        assert!(take_ticket(&mut slots, &"provider", &first).is_none());
        assert!(take_ticket(&mut slots, &"provider", &second).is_some());
        assert!(take_ticket(&mut slots, &"provider", &second).is_none());
    }
}
