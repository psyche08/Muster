//! Shared AX navigation workflow. Host handles are opaque observations, never
//! authority to submit. A navigation is dispatched once and verified by identity.
pub mod restore;

use crate::{Error, control_guard, native_step::Step};
use crate::{
    ax_engine::sidebar::nested::NestedSession,
    ax_engine::sidebar::nested::{State as NestedState, Toggle},
};
use std::time::Duration;

pub struct Sidebar<C> {
    pub candidates: Vec<C>,
    pub more: Option<C>,
    pub rows: usize,
    pub navigation: usize,
    pub complete: bool,
    /// The session's title can find its row (`native_sidebar::title_usable`).
    pub title_usable: bool,
    /// Rows that say which session they open, by an id of their own.
    pub identified: usize,
}

impl<C> Sidebar<C> {
    /// A complete look at a list with rows, none of which can be the
    /// session's: no row names a session by id, and the title is missing
    /// or shared. Showing older rows changes nothing about that, and the
    /// session may well be listed.
    fn unnameable(&self) -> bool {
        self.complete
            && self.candidates.is_empty()
            && self.rows > 0
            && self.identified == 0
            && !self.title_usable
    }
}

/// The refusal for a session whose row cannot be told from the others.
pub const UNNAMEABLE: &str = "The desktop app's list cannot tell this session's row from the others: its title is missing or shared with another session; nothing was submitted";

/// The same refusal where the session could be opened by its id if the
/// app had one window: a route goes to the app, not to a window.
pub const UNNAMEABLE_WINDOWS: &str = "The desktop app's list cannot tell this session's row from the others, and the session cannot be opened by its id while the app has more than one window; closing the other window would let it be reached; nothing was submitted";

/// A route was dispatched and the bound window did not show the session.
/// Not "nothing changed": the window may show something else now.
pub const ROUTE_UNVERIFIED: &str = "The desktop app was asked to open the session by its id and did not show it in time; its window may show something else now; nothing was submitted";

/// A window appeared after the route was dispatched. Nothing of it is used.
pub const ROUTE_WINDOW: &str = "The desktop app's windows changed after it was asked to open the session by its id; its window may show something else now; nothing was submitted";

#[async_trait::async_trait]
pub trait Host: Send + Sync {
    type Surface: Send;
    type Control: Clone + Send + Sync;
    fn check(&self) -> Result<(), Error>;
    fn generation(&self) -> u64;
    fn surface(&self) -> Result<Option<Self::Surface>, Error>;
    /// The visible target needs no navigation. Check before planning any other route
    /// and again at the OS action boundary.
    fn check_navigation(&self) -> Result<(), Error>;
    fn sidebar_only(&self) -> bool;
    /// The host can hand a session's route to the app while it is bound
    /// to one window (`sidebar_only`). Where it cannot, a session without
    /// a nameable row is refused and `sole_window` is never asked.
    fn dispatches_routes(&self) -> bool;
    /// The bound window is the app's only window a route could reach:
    /// read now, never remembered. Only then does an app-wide route name
    /// the window as well (archived ADR 0343 D12, against ADR 0006).
    fn sole_window(&self) -> bool;
    fn inspection_idle(&self) -> Option<Duration> {
        None
    }
    fn sidebar(&self) -> Result<Sidebar<Self::Control>, Error>;
    fn reveal_sidebar(&self, _permit: &ActionPermit) -> Result<bool, Error> {
        Ok(false)
    }
    fn nested_target(&self) -> Option<NestedSession> {
        None
    }
    fn nested_state(
        &self,
        _target: &NestedSession,
        _budget: Duration,
    ) -> Option<NestedState<Self::Control>> {
        None
    }
    fn expand(
        &self,
        _target: &NestedSession,
        _toggle: &Toggle<Self::Control>,
        _permit: &ActionPermit,
    ) -> Result<(), Error> {
        Err(Error::Unavailable(crate::display!(
            agent_errors::NO_NESTED_DISCLOSURE_AVAILABLE
        )))
    }
    fn exact_route(&self) -> Option<String>;
    fn requires_exact_route(&self) -> bool {
        false
    }
    fn press(&self, control: &Self::Control, permit: &ActionPermit) -> Result<(), Error>;
    async fn navigate(&self, route: &str, permit: &ActionPermit) -> Result<(), Error>;
    fn refresh_renderer(&self, budget: Duration) -> Result<(), Error>;
}

pub fn admit_inspection(idle: Option<Duration>) -> Result<(), Error> {
    if idle.is_some_and(|d| d < Duration::from_secs(3)) {
        return Err(Error::Unavailable(muster_proto::INSPECT_LOCAL_INPUT.into()));
    }
    Ok(())
}

/// Limits belong to one navigation, not to the length of the whole user task.
/// The live console guard remains authoritative even before these clocks expire.
#[derive(Clone, Copy)]
pub struct Budget {
    pub total: Duration,
    pub ready: Duration,
    pub expansion: Duration,
    pub verify: Duration,
    pub poll: Duration,
    pub expansions: usize,
}
impl Default for Budget {
    fn default() -> Self {
        Self {
            total: Duration::from_secs(10),
            ready: Duration::from_secs(3),
            expansion: Duration::from_secs(2),
            verify: Duration::from_secs(3),
            poll: Duration::from_millis(100),
            expansions: 5,
        }
    }
}

enum Ready<S, C> {
    Visible(S),
    Exact(String),
    Sidebar(Sidebar<C>),
    /// A native id route and whether it uniquely named the bound window.
    Route(String, bool),
}

/// A targeted URL can make the addressed application frontmost. Only a
/// quiet, observed transition to that exact process and window is admissible.
/// Once seen, ownership cannot bounce back or move to a third process.
#[derive(Default)]
pub struct RouteOwner(std::sync::OnceLock<()>);

impl RouteOwner {
    pub fn check(
        &self,
        original: crate::native_runtime::NativeConsole,
        current: crate::native_runtime::NativeConsole,
        prove: impl FnOnce() -> bool,
    ) -> Result<(), Error> {
        use crate::native_runtime::NativeConsole::{Background, Provider};
        if matches!(original, Background(_)) {
            if current == Provider && prove() {
                self.0.get_or_init(|| ());
                return Ok(());
            }
            if self.0.get().is_some() {
                return Err(Error::Conflict(crate::display!(
                    agent_errors::FOREGROUND_OWNER_CHANGED_UNAVAILABLE_DURING
                )));
            }
        }
        original.check_navigation(current)
    }
    pub fn transferred(&self) -> bool {
        self.0.get().is_some()
    }
}

#[test]
fn route_handoff_is_one_way_and_requires_fresh_proof() {
    use crate::native_runtime::NativeConsole::*;
    assert!(input_conflict(&check_generation(1, 2).unwrap_err()));
    assert!(!input_conflict(
        &Waiting.check_navigation(Provider).unwrap_err()
    ));
    let owner = RouteOwner::default();
    let start = Background(10);
    assert!(owner.check(start, start, || false).is_ok());
    for other in [Waiting, Covered, Background(12)] {
        assert!(owner.check(start, other, || true).is_err());
    }
    assert!(owner.check(start, Provider, || false).is_err());
    assert!(owner.check(start, Provider, || true).is_ok());
    assert!(owner.check(start, Provider, || false).is_err());
    assert!(owner.check(start, start, || true).is_err());
    assert!(owner.check(Waiting, Provider, || true).is_err());
}

/// Recheck immediately before the OS action, after potentially slow identity IPC.
pub fn check_generation(expected: u64, current: u64) -> Result<(), Error> {
    control_guard::check()?;
    if expected != current {
        return Err(Error::Conflict(crate::display!(
            agent_errors::LOCAL_INPUT_CHANGED_DURING_SESSION_NAVIGATION
        )));
    }
    Ok(())
}

pub fn input_conflict(error: &Error) -> bool {
    matches!(error, Error::Conflict(reason) if crate::display_text::names(reason.named.as_deref(),crate::display_text::k::agent_errors::LOCAL_INPUT_CHANGED_DURING_SESSION_NAVIGATION))
}

/// A non-serializable deadline/input binding. OS adapters must recheck it after
/// identity IPC and immediately before dispatch; it cannot renew authorization.
pub struct ActionPermit {
    generation: u64,
    deadline: tokio::time::Instant,
}
impl ActionPermit {
    pub fn check(&self, current: u64) -> Result<(), Error> {
        check_generation(self.generation, current)?;
        if self.remaining().is_zero() {
            return Err(Error::Unavailable(crate::display!(
                agent_errors::SESSION_NAVIGATION_BUDGET_EXPIRED_BEFORE_OS
            )));
        }
        Ok(())
    }
    pub fn remaining(&self) -> Duration {
        self.deadline
            .saturating_duration_since(tokio::time::Instant::now())
    }
    pub fn for_restoration(generation: u64) -> Self {
        Self {
            generation,
            deadline: tokio::time::Instant::now() + Duration::from_secs(3),
        }
    }
    fn bounded(&self, budget: Duration) -> Self {
        Self {
            generation: self.generation,
            deadline: self.deadline.min(tokio::time::Instant::now() + budget),
        }
    }
}

/// Recover the failed lookup within the original host. Once any navigation
/// action might have run, a retry can only observe the exact destination.
pub async fn select_with_recovery<H: Host>(
    host: &H,
    provider: &str,
    session: &str,
    dispatched: impl Fn() -> bool,
    budget: Budget,
) -> Result<(H::Surface, u64), Error> {
    use crate::ax_recovery::{self, Stage};
    let initial = host.generation();
    let check = || {
        host.check()?;
        host.check_navigation()?;
        check_generation(initial, host.generation())
    };
    let mut error = match select(host, budget).await {
        Ok(found) => return Ok(found),
        Err(error) => error,
    };
    loop {
        check()?;
        let verify = dispatched();
        let stage = if verify {
            Stage::Destination
        } else {
            Stage::Navigation
        };
        if ax_recovery::request(provider, session, stage, 0)
            .await
            .is_none()
        {
            return Err(error);
        }
        check()?;
        let refreshed = host.refresh_renderer(Duration::from_secs(2));
        check()?;
        if let Err(reason) = refreshed {
            error = reason;
            // A refresh may fail after the renderer has already exposed
            // the destination. Never route a second time to find out.
            if !verify {
                continue;
            }
        }
        if verify {
            // The renderer may update only after the AX query returns.
            let step = Step::new(
                "navigation recovery",
                budget.verify.min(Duration::from_millis(750)),
            );
            loop {
                check()?;
                let surface = host.surface();
                check()?;
                match surface {
                    Ok(Some(surface)) => return Ok((surface, initial)),
                    Err(reason) => {
                        error = reason;
                        break;
                    }
                    Ok(None) if step.expired() => break,
                    Ok(None) => tokio::time::sleep(budget.poll.min(step.remaining())).await,
                }
            }
        } else {
            let recovery = Budget {
                total: budget.total.min(Duration::from_secs(5)),
                ready: if ax_recovery::expanded() && ax_recovery::sending() {
                    Duration::from_secs(4).min(budget.total)
                } else {
                    budget.ready
                },
                ..budget
            };
            match select_bound(host, recovery, Some(initial)).await {
                Ok(found) => return Ok(found),
                Err(reason) => error = reason,
            }
        }
    }
}

pub async fn select<H: Host>(host: &H, budget: Budget) -> Result<(H::Surface, u64), Error> {
    select_bound(host, budget, None).await
}

async fn select_bound<H: Host>(
    host: &H,
    budget: Budget,
    original: Option<u64>,
) -> Result<(H::Surface, u64), Error> {
    let chain = Step::new("session navigation", budget.total);
    let (ready, generation) = control_guard::prepare_readonly(
        "session selection",
        budget.ready.min(chain.remaining()),
        || host.generation(),
        || async {
            chain.check()?;
            host.check()?;
            if let Some(surface) = host.surface()? {
                return Ok(Some(Ready::Visible(surface)));
            }
            admit_inspection(host.inspection_idle())?;
            host.check_navigation()?;
            // A native ID makes sidebar titles and pagination irrelevant. It
            // does not make the future destination or its composer trusted.
            if let Some(route) = host.exact_route() {
                if !host.sidebar_only() {
                    return Ok(Some(Ready::Exact(route)));
                }
                // A PID-addressed event can only name our window if it is
                // the sole destination. Never rely on a generated row title
                // in that case, even if the catalog considers it unique.
                if host.dispatches_routes() && host.sole_window() {
                    return Ok(Some(Ready::Route(route, true)));
                }
            } else if host.requires_exact_route() {
                return Err(Error::Unavailable(crate::display!(
                    agent_errors::LOCAL_SESSION_UUID_MAPPING_MISSING_AMBIGUOUS
                )));
            }
            let sidebar = host.sidebar()?;
            // Multiple windows: only an in-window locator can be used.
            if sidebar.navigation > 0
                && sidebar.unnameable()
                && host.dispatches_routes()
                && let Some(route) = host.exact_route()
            {
                return Ok(Some(Ready::Route(route, false)));
            }
            Ok((sidebar.navigation > 0).then_some(Ready::Sidebar(sidebar)))
        },
    )
    .await?;
    if let Some(initial) = original {
        check_generation(initial, generation)?;
    }
    let permit = ActionPermit {
        generation,
        deadline: chain.deadline(),
    };
    let check = || {
        chain.check()?;
        host.check()?;
        check_generation(generation, host.generation())
    };
    check()?;
    let mut routed = false;
    let mut expanded_parent = false;
    match ready {
        Ready::Visible(surface) => return Ok((surface, generation)),
        Ready::Route(route, sole) => {
            if !sole {
                return Err(Error::Unavailable(UNNAMEABLE_WINDOWS.into()));
            }
            check()?;
            host.check_navigation()?;
            // Again at the action: a window opened since the look would
            // make the route's destination a guess.
            if !host.sole_window() {
                return Err(Error::Unavailable(UNNAMEABLE_WINDOWS.into()));
            }
            log::info!("AX navigation phase=dispatch route=id_sole_window");
            routed = true;
            host.navigate(&route, &permit.bounded(Duration::from_secs(2)))
                .await?;
            check()?;
            if !host.sole_window() {
                return Err(Error::Conflict(ROUTE_WINDOW.into()));
            }
        }
        Ready::Exact(route) => {
            log::info!("AX navigation phase=dispatch route=exact_id");
            check()?;
            host.navigate(&route, &permit.bounded(Duration::from_secs(2)))
                .await?;
            check()?;
        }
        Ready::Sidebar(mut sidebar) => {
            // A successful renderer query only schedules a refresh. During
            // Regions recovery the first complete list may still be the
            // previous frame. Never repeat a press or wait out ambiguity.
            if crate::ax_recovery::expanded() && host.sidebar_only() {
                for _ in 0..2 {
                    if !sidebar.complete
                        || sidebar.navigation != 1
                        || sidebar.rows <= 3
                        || !sidebar.candidates.is_empty()
                        || sidebar.more.is_some()
                        || sidebar.unnameable()
                    {
                        break;
                    }
                    tokio::time::sleep(budget.poll.min(chain.remaining())).await;
                    check()?;
                    if let Some(surface) = host.surface()? {
                        check()?;
                        return Ok((surface, generation));
                    }
                    check()?;
                    admit_inspection(host.inspection_idle())?;
                    host.check_navigation()?;
                    sidebar = host.sidebar()?;
                    check()?;
                }
            }
            // A collapsed Claude sidebar contains only Show sidebar, Back
            // and Forward. Never navigate by one of those labels as a title.
            if host.sidebar_only()
                && sidebar.complete
                && sidebar.navigation == 1
                && sidebar.rows == 3
                && sidebar.identified == 0
                && sidebar.more.is_none()
                && host.reveal_sidebar(&permit)?
            {
                let step = Step::new(
                    "visible session list",
                    budget.expansion.min(chain.remaining()),
                );
                loop {
                    tokio::time::sleep(budget.poll.min(step.remaining())).await;
                    check()?;
                    step.check()?;
                    sidebar = host.sidebar()?;
                    check()?;
                    step.check()?;
                    if sidebar.complete && sidebar.navigation == 1 && sidebar.rows > 3 {
                        break;
                    }
                }
                log::info!("AX navigation phase=sidebar_revealed rows={}", sidebar.rows);
            }
            // Not "not listed": nothing is pressed, older rows included.
            if sidebar.unnameable() {
                return Err(Error::Unavailable(UNNAMEABLE.into()));
            }
            // A proven collapsed parent already accounts for the missing row.
            // Pagination would dispatch a different preparation first.
            let target = (sidebar.complete && sidebar.candidates.is_empty())
                .then(|| host.nested_target())
                .flatten();
            let mut nested = None;
            for page in 0..=budget.expansions {
                if !sidebar.complete || !sidebar.candidates.is_empty() {
                    break;
                }
                if let Some(target) = &target
                    && let Some(NestedState::Collapsed(toggle)) =
                        host.nested_state(target, chain.remaining())
                {
                    nested = Some((target, toggle));
                    break;
                }
                if page == budget.expansions {
                    break;
                }
                let Some(more) = sidebar.more.take() else {
                    break;
                };
                check()?;
                host.press(&more, &permit)?;
                let before = sidebar.rows;
                let step = Step::new(
                    "expanded sidebar rows",
                    budget.expansion.min(chain.remaining()),
                );
                loop {
                    tokio::time::sleep(budget.poll.min(step.remaining())).await;
                    check()?;
                    // Expiration is final even if the OS read returns late.
                    step.check()?;
                    sidebar = host.sidebar()?;
                    check()?;
                    step.check()?;
                    if !sidebar.complete || sidebar.rows > before || !sidebar.candidates.is_empty()
                    {
                        break;
                    }
                }
                if sidebar.rows <= before {
                    break;
                }
            }
            if let Some((target, toggle)) = nested {
                check()?;
                host.check_navigation()?;
                host.expand(target, &toggle, &permit)?;
                expanded_parent = true;
                let step = Step::new(
                    "expanded parent session",
                    budget.expansion.min(chain.remaining()),
                );
                loop {
                    check()?;
                    step.check()?;
                    let state = host.nested_state(target, step.remaining());
                    check()?;
                    step.check()?;
                    match state {
                        Some(NestedState::Expanded(_, Some(child))) => {
                            sidebar.candidates.push(child);
                            break;
                        }
                        None => {
                            return Err(Error::Unavailable(crate::display!(
                                agent_errors::NESTED_SESSION_RELATIONSHIP_LIST_COULD_NOT
                            )));
                        }
                        _ => tokio::time::sleep(budget.poll.min(step.remaining())).await,
                    }
                }
            }
            if host.sidebar_only() && sidebar.complete && sidebar.candidates.is_empty() {
                return Err(Error::Unavailable(crate::display!(
                    agent_errors::DESKTOP_APP_DID_NOT_EXPOSE_SESSION
                )));
            }
            if !sidebar.complete || sidebar.candidates.len() != 1 {
                return Err(Error::Unavailable(crate::display!(
                    agent_errors::SESSION_NOT_UNIQUE,
                    candidates = sidebar.candidates.len(),
                    complete = sidebar.complete
                )));
            }
            check()?;
            log::info!("AX navigation phase=dispatch route=sidebar");
            host.press(&sidebar.candidates[0], &permit)?;
            check()?;
        }
    }
    let verify = Step::new(
        "selected session surface",
        budget.verify.min(chain.remaining()),
    );
    let verified = async {
        let mut refreshes = 0;
        loop {
            check()?;
            verify.check()?;
            let surface = host.surface()?;
            check()?;
            verify.check()?;
            if let Some(surface) = surface {
                // The session is shown in the bound window; a second
                // window that came with it is still a refusal.
                if routed && !host.sole_window() {
                    return Err(Error::Conflict(ROUTE_WINDOW.into()));
                }
                log::info!(
                    "AX navigation phase=verified elapsed_ms={}",
                    chain.elapsed().as_millis()
                );
                if expanded_parent {
                    restore::Navigation::reached_child();
                }
                return Ok((surface, generation));
            }
            if refreshes < 3 && verify.elapsed() >= Duration::from_secs(refreshes) {
                host.refresh_renderer(verify.remaining().min(chain.remaining()))?;
                check()?;
                verify.check()?;
                refreshes += 1;
            }
            tokio::time::sleep(budget.poll.min(verify.remaining()).min(chain.remaining())).await;
        }
    }
    .await;
    match verified {
        // Dispatched once and never again; the refusal says a route went out.
        Err(Error::Unavailable(_)) if routed && (verify.expired() || chain.expired()) => {
            Err(Error::Unavailable(ROUTE_UNVERIFIED.into()))
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst};

    #[derive(Default)]
    struct Fixture {
        visible: AtomicBool,
        generation: AtomicU64,
        dispatches: AtomicUsize,
        presses: AtomicUsize,
        reads: AtomicUsize,
        exact: bool,
        require_exact: bool,
        missing: bool,
        ambiguous: bool,
        background: bool,
        no_rows: bool,
        delayed_row: Option<usize>,
        input_on_read: Option<usize>,
        inspect: bool,
        recent_input: bool,
        ambiguous_rows: bool,
        incomplete: bool,
        untitled: bool,
        /// The host dispatches routes under a bound window.
        routes: bool,
        /// The app's windows a route could reach.
        windows: AtomicUsize,
        sole_reads: AtomicUsize,
        /// A second window is there from this read of `sole_window` on.
        window_at_read: Option<usize>,
        window_on_dispatch: bool,
        input_on_dispatch: bool,
        slow_surface: bool,
        slow_verification: bool,
        slow_expansion: bool,
        action_delay: Duration,
        pages: usize,
        nested: bool,
        parent_page: usize,
        expanded: AtomicBool,
        wrong_parent: bool,
        folded: bool,
        revealed: AtomicBool,
    }
    #[async_trait::async_trait]
    impl Host for Fixture {
        type Surface = &'static str;
        type Control = bool; // true = exact target row; false = expand
        fn check(&self) -> Result<(), Error> {
            control_guard::check()
        }
        fn generation(&self) -> u64 {
            self.generation.load(SeqCst)
        }
        fn surface(&self) -> Result<Option<Self::Surface>, Error> {
            if self.slow_surface || (self.slow_verification && self.visible.load(SeqCst)) {
                std::thread::sleep(Duration::from_millis(25));
            }
            if self.ambiguous {
                return Err(Error::Conflict("ambiguous views".into()));
            }
            Ok(self.visible.load(SeqCst).then_some("verified-target"))
        }
        fn check_navigation(&self) -> Result<(), Error> {
            Ok(())
        }
        fn inspection_idle(&self) -> Option<Duration> {
            (self.inspect && self.recent_input).then_some(Duration::from_millis(10))
        }
        fn sidebar_only(&self) -> bool {
            self.background
        }
        fn dispatches_routes(&self) -> bool {
            self.routes
        }
        fn sole_window(&self) -> bool {
            let read = self.sole_reads.fetch_add(1, SeqCst) + 1;
            if self.window_at_read.is_some_and(|at| read >= at) {
                self.windows.store(2, SeqCst);
            }
            self.windows.load(SeqCst) == 1
        }
        fn sidebar(&self) -> Result<Sidebar<bool>, Error> {
            let read = self.reads.fetch_add(1, SeqCst) + 1;
            if self.input_on_read == Some(read) {
                self.generation.fetch_add(1, SeqCst);
            }
            if self.folded && !self.revealed.load(SeqCst) {
                return Ok(Sidebar {
                    candidates: vec![],
                    more: None,
                    rows: 3,
                    navigation: 1,
                    complete: !self.incomplete,
                    title_usable: true,
                    identified: 0,
                });
            }
            let page = self.presses.load(SeqCst);
            if self.slow_expansion && page > 0 {
                std::thread::sleep(Duration::from_millis(25));
            }
            Ok(Sidebar {
                candidates: if self.ambiguous_rows {
                    vec![true, true]
                } else if self.delayed_row.is_some_and(|at| read < at) {
                    vec![]
                } else if page >= self.pages && !self.no_rows {
                    vec![true]
                } else {
                    vec![]
                },
                more: (page < self.pages).then_some(false),
                rows: page
                    + if self.folded || self.delayed_row.is_some() {
                        5
                    } else {
                        1
                    },
                navigation: 1,
                complete: !self.incomplete,
                title_usable: !self.untitled,
                identified: 0,
            })
        }
        fn reveal_sidebar(&self, permit: &ActionPermit) -> Result<bool, Error> {
            permit.check(self.generation())?;
            Ok(self.folded && !self.revealed.swap(true, SeqCst))
        }
        fn nested_target(&self) -> Option<NestedSession> {
            self.nested.then(|| NestedSession {
                child: "child".into(),
                parent: "parent".into(),
                child_desktop: "child-desktop".into(),
                parent_desktop: "parent-desktop".into(),
                child_title: "Child".into(),
                parent_title: "Parent".into(),
                provenance: "Started by Claude from Parent".into(),
            })
        }
        fn nested_state(&self, _: &NestedSession, _: Duration) -> Option<NestedState<bool>> {
            if self.presses.load(SeqCst) < self.parent_page {
                return None;
            }
            let toggle = Toggle {
                control: false,
                name: "disclosure".into(),
            };
            if self.expanded.load(SeqCst) {
                (!self.wrong_parent).then_some(NestedState::Expanded(toggle, Some(true)))
            } else {
                Some(NestedState::Collapsed(toggle))
            }
        }
        fn expand(
            &self,
            _: &NestedSession,
            _: &Toggle<bool>,
            permit: &ActionPermit,
        ) -> Result<(), Error> {
            permit.check(self.generation())?;
            assert!(!self.expanded.swap(true, SeqCst));
            Ok(())
        }
        fn requires_exact_route(&self) -> bool {
            self.require_exact
        }
        fn exact_route(&self) -> Option<String> {
            self.exact.then(|| "exact-test-route".into())
        }
        fn press(&self, target: &bool, permit: &ActionPermit) -> Result<(), Error> {
            permit.check(self.generation())?;
            self.presses.fetch_add(1, SeqCst);
            if *target {
                self.visible.store(!self.missing, SeqCst);
            }
            Ok(())
        }
        async fn navigate(&self, _: &str, permit: &ActionPermit) -> Result<(), Error> {
            tokio::time::sleep(self.action_delay).await;
            permit.check(self.generation())?;
            self.dispatches.fetch_add(1, SeqCst);
            if self.window_on_dispatch {
                self.windows.store(2, SeqCst);
            }
            if self.input_on_dispatch {
                self.generation.fetch_add(1, SeqCst);
            }
            self.visible.store(!self.missing, SeqCst);
            Ok(())
        }
        fn refresh_renderer(&self, _: Duration) -> Result<(), Error> {
            Ok(())
        }
    }
    fn budget() -> Budget {
        Budget {
            total: Duration::from_secs(1),
            ready: Duration::from_millis(200),
            expansion: Duration::from_millis(100),
            verify: Duration::from_millis(20),
            poll: Duration::from_millis(1),
            expansions: 5,
        }
    }
    #[tokio::test(start_paused = true)]
    async fn ax_recovery_continues_after_a_second_lookup_failure_without_replaying_a_press() {
        use crate::ax_recovery::{Advisor, Purpose, Request, Run, Stage, Tool};
        struct AdvisorLog(std::sync::Mutex<Vec<Stage>>);
        #[async_trait::async_trait]
        impl Advisor for AdvisorLog {
            async fn choose(&self, r: Request) -> Result<Tool, &'static str> {
                self.0.lock().unwrap().push(r.stage);
                Ok(if r.stage == Stage::Destination {
                    Tool::Verify
                } else {
                    Tool::Refresh
                })
            }
        }
        let log = std::sync::Arc::new(AdvisorLog(Default::default()));
        let run = Run::for_task(log.clone(), "claude", "a", Purpose::Send);
        let host = Fixture {
            delayed_row: Some(3),
            ..Default::default()
        };
        let result = run
            .scope(select_with_recovery(
                &host,
                "claude",
                "a",
                || host.presses.load(SeqCst) > 0,
                budget(),
            ))
            .await
            .unwrap();
        assert_eq!(result.0, "verified-target");
        assert_eq!(host.presses.load(SeqCst), 1);
        assert_eq!(
            *log.0.lock().unwrap(),
            [Stage::Navigation, Stage::Navigation]
        );

        log.0.lock().unwrap().clear();
        let run = Run::for_task(log.clone(), "claude", "a", Purpose::Send);
        let host = Fixture {
            missing: true,
            ..Default::default()
        };
        assert!(
            run.scope(select_with_recovery(
                &host,
                "claude",
                "a",
                || host.presses.load(SeqCst) > 0,
                budget()
            ))
            .await
            .is_err()
        );
        assert_eq!(host.presses.load(SeqCst), 1);
        assert_eq!(
            *log.0.lock().unwrap(),
            [Stage::Destination, Stage::Destination]
        );
    }

    #[tokio::test]
    async fn regions_waits_for_a_late_row_without_replaying_navigation() {
        use crate::ax_recovery::{self, Advisor, Request, Run, Stage, Tool};
        struct Regions;
        #[async_trait::async_trait]
        impl Advisor for Regions {
            async fn choose(&self, _: Request) -> Result<Tool, &'static str> {
                Ok(Tool::Regions)
            }
        }
        for (at, input, ambiguous, reads, success) in [
            (3, None, false, 3, true),
            (4, None, false, 3, false),
            (2, Some(2), false, 2, false),
            (3, None, true, 1, false),
        ] {
            let host = Fixture {
                background: true,
                delayed_row: Some(at),
                input_on_read: input,
                ambiguous_rows: ambiguous,
                ..Default::default()
            };
            Run::new(std::sync::Arc::new(Regions), "claude", "thread", false)
                .scope(async {
                    assert_eq!(
                        ax_recovery::request("claude", "thread", Stage::Navigation, 0).await,
                        Some(Tool::Regions)
                    );
                    assert_eq!(select(&host, budget()).await.is_ok(), success);
                    assert_eq!(host.reads.load(SeqCst), reads);
                    assert_eq!(host.presses.load(SeqCst), usize::from(success));
                    assert_eq!(host.dispatches.load(SeqCst), 0);
                })
                .await;
        }
    }
    #[tokio::test]
    async fn revealing_the_sidebar_rechecks_the_list_and_requires_destination_proof() {
        for (missing, incomplete) in [(false, false), (true, false), (false, true)] {
            let host = Fixture {
                folded: true,
                background: true,
                missing,
                incomplete,
                ..Default::default()
            };
            let result = select(&host, budget()).await;
            assert_eq!(result.is_ok(), !missing && !incomplete);
            assert_eq!(host.revealed.load(SeqCst), !incomplete);
            assert_eq!(host.presses.load(SeqCst), usize::from(!incomplete));
        }
    }
    #[tokio::test]
    async fn nested_parent_first_rendered_on_last_page_is_expanded() {
        let host = Fixture {
            nested: true,
            parent_page: 2,
            pages: 3,
            no_rows: true,
            background: true,
            ..Default::default()
        };
        let limit = Budget {
            expansions: 2,
            ..budget()
        };
        assert!(select(&host, limit).await.is_ok());
        assert!(host.expanded.load(SeqCst));
        assert_eq!(host.presses.load(SeqCst), 3); // two pages, then the child
        assert_eq!(host.dispatches.load(SeqCst), 0);
    }

    #[tokio::test]
    async fn nested_route_presses_once_and_requires_both_relationship_and_destination() {
        for (wrong_parent, missing, presses, success) in [
            (false, false, 1, true),
            (true, false, 0, false),
            (false, true, 1, false),
        ] {
            let host = Fixture {
                nested: true,
                background: true,
                no_rows: true,
                pages: 1,
                wrong_parent,
                missing,
                ..Default::default()
            };
            assert_eq!(select(&host, budget()).await.is_ok(), success);
            assert!(host.expanded.load(SeqCst));
            assert_eq!(host.presses.load(SeqCst), presses);
            assert_eq!(host.dispatches.load(SeqCst), 0);
        }
    }

    #[tokio::test]
    async fn missing_local_uuid_mapping_never_queries_or_presses_a_title() {
        let host = Fixture {
            require_exact: true,
            ..Default::default()
        };
        assert!(select(&host, budget()).await.is_err());
        assert_eq!(host.reads.load(SeqCst), 0);
        assert_eq!(host.presses.load(SeqCst), 0);
        assert_eq!(host.dispatches.load(SeqCst), 0);
    }

    #[tokio::test]
    async fn busy_inspection_can_read_visible_surface_but_never_navigates() {
        let host = Fixture {
            inspect: true,
            exact: true,
            recent_input: true,
            ..Default::default()
        };
        assert!(
            matches!(select(&host,budget()).await,Err(Error::Unavailable(reason)) if reason==muster_proto::INSPECT_LOCAL_INPUT)
        );
        assert_eq!(host.dispatches.load(SeqCst) + host.presses.load(SeqCst), 0);
        host.visible.store(true, SeqCst);
        assert!(select(&host, budget()).await.is_ok());
    }
    #[tokio::test]
    async fn hidden_background_write_uses_in_app_rows_with_or_without_a_url_route() {
        for exact in [true, false] {
            let h = Fixture {
                background: true,
                exact,
                require_exact: exact,
                recent_input: true, // input in the unrelated foreground app
                ..Default::default()
            };
            assert_eq!(select(&h, budget()).await.unwrap().0, "verified-target");
            assert_eq!(h.presses.load(SeqCst), 1);
            assert_eq!(h.dispatches.load(SeqCst), 0);
        }
    }
    #[tokio::test]
    async fn background_inspection_selects_and_verifies_only_through_the_sidebar() {
        let inspect = || Fixture {
            background: true,
            inspect: true,
            exact: true,
            require_exact: true,
            ..Default::default()
        };
        let h = Fixture {
            pages: 1,
            ..inspect()
        };
        assert_eq!(select(&h, budget()).await.unwrap().0, "verified-target");
        assert_eq!(h.presses.load(SeqCst), 2);
        assert_eq!(h.dispatches.load(SeqCst), 0);
        let unmapped = Fixture {
            exact: false,
            ..inspect()
        };
        assert!(select(&unmapped, budget()).await.is_err());
        assert_eq!(unmapped.reads.load(SeqCst), 0);
        for h in [
            Fixture {
                ambiguous_rows: true,
                ..inspect()
            },
            Fixture {
                incomplete: true,
                ..inspect()
            },
        ] {
            assert!(select(&h, budget()).await.is_err());
            assert_eq!(h.presses.load(SeqCst) + h.dispatches.load(SeqCst), 0);
        }
        let wrong = Fixture {
            missing: true,
            ..inspect()
        };
        assert!(select(&wrong, budget()).await.is_err());
        assert_eq!(wrong.presses.load(SeqCst), 1);
        assert_eq!(wrong.dispatches.load(SeqCst), 0);
    }
    #[tokio::test]
    async fn a_missing_window_row_never_dispatches_a_process_wide_url() {
        let h = Fixture {
            background: true,
            exact: true,
            no_rows: true,
            pages: 1,
            ..Default::default()
        };
        assert!(select(&h, budget()).await.is_err());
        assert_eq!(h.presses.load(SeqCst), 1); // one in-window expansion
        assert_eq!(h.dispatches.load(SeqCst), 0);
    }
    #[tokio::test]
    async fn a_session_without_a_usable_title_is_refused_by_that_name_and_presses_nothing() {
        // The list has rows and a "more" control; no row can be the
        // session's, so nothing is pressed and the refusal says why.
        let h = Fixture {
            background: true,
            exact: true,
            no_rows: true,
            untitled: true,
            pages: 1,
            ..Default::default()
        };
        let Err(Error::Unavailable(text)) = select(&h, budget()).await else {
            panic!("an unnameable session was selected");
        };
        assert_eq!(text, UNNAMEABLE);
        assert_eq!(h.presses.load(SeqCst) + h.dispatches.load(SeqCst), 0);

        // With a usable title the same list is searched to its end, and
        // the session is then not exposed.
        let h = Fixture {
            background: true,
            exact: true,
            no_rows: true,
            pages: 1,
            ..Default::default()
        };
        let Err(Error::Unavailable(text)) = select(&h, budget()).await else {
            panic!("a session that is not listed was selected");
        };
        assert!(text.contains("did not expose this session"), "{text}");
        assert_eq!(h.presses.load(SeqCst), 1);
    }
    /// A window-bound host that dispatches routes, with a list that
    /// cannot name the session's row.
    fn unnameable(windows: usize) -> Fixture {
        Fixture {
            background: true,
            exact: true,
            no_rows: true,
            untitled: true,
            routes: true,
            windows: AtomicUsize::new(windows),
            pages: 1,
            ..Default::default()
        }
    }
    fn refusal(result: Result<(&'static str, u64), Error>) -> String {
        match result {
            Err(Error::Unavailable(text)) => text.into(),
            Err(other) => panic!("refused otherwise: {other}"),
            Ok(_) => panic!("selected"),
        }
    }
    #[tokio::test]
    async fn an_unnameable_session_in_a_sole_window_is_opened_by_its_id_once() {
        let h = unnameable(1);
        assert_eq!(select(&h, budget()).await.unwrap().0, "verified-target");
        assert_eq!(h.dispatches.load(SeqCst), 1);
        assert_eq!(h.presses.load(SeqCst), 0);
        // Asked at the look, at the dispatch, after it and at the proof.
        assert_eq!(h.sole_reads.load(SeqCst), 4);
    }
    #[tokio::test]
    async fn a_second_window_refuses_the_id_route_before_anything_is_dispatched() {
        // There at the look.
        let h = unnameable(2);
        assert_eq!(refusal(select(&h, budget()).await), UNNAMEABLE_WINDOWS);
        assert_eq!(h.dispatches.load(SeqCst) + h.presses.load(SeqCst), 0);
        // Opened between the look and the dispatch.
        let h = Fixture {
            window_at_read: Some(2),
            ..unnameable(1)
        };
        assert_eq!(refusal(select(&h, budget()).await), UNNAMEABLE_WINDOWS);
        assert_eq!(h.sole_reads.load(SeqCst), 2);
        assert_eq!(h.dispatches.load(SeqCst) + h.presses.load(SeqCst), 0);
    }
    #[tokio::test]
    async fn a_window_that_appears_after_the_dispatch_is_a_conflict() {
        let h = Fixture {
            window_on_dispatch: true,
            ..unnameable(1)
        };
        assert!(matches!(
            select(&h, budget()).await,
            Err(Error::Conflict(text)) if text == ROUTE_WINDOW
        ));
        assert_eq!(h.dispatches.load(SeqCst), 1);
        // One that comes with the session, after the dispatch was checked.
        let h = Fixture {
            window_at_read: Some(4),
            ..unnameable(1)
        };
        assert!(matches!(
            select(&h, budget()).await,
            Err(Error::Conflict(text)) if text == ROUTE_WINDOW
        ));
        assert_eq!(h.dispatches.load(SeqCst), 1);
    }
    #[tokio::test]
    async fn an_id_route_the_app_does_not_follow_is_refused_as_dispatched_and_not_retried() {
        let h = Fixture {
            missing: true,
            ..unnameable(1)
        };
        assert_eq!(refusal(select(&h, budget()).await), ROUTE_UNVERIFIED);
        assert_eq!(h.dispatches.load(SeqCst), 1);
        assert_eq!(h.presses.load(SeqCst), 0);
    }
    #[tokio::test]
    async fn sole_window_uses_uuid_even_for_an_available_or_stale_title() {
        for no_rows in [false, true] {
            let h = Fixture {
                untitled: false,
                no_rows,
                pages: 0,
                ..unnameable(1)
            };
            assert_eq!(select(&h, budget()).await.unwrap().0, "verified-target");
            assert_eq!(h.dispatches.load(SeqCst), 1);
            assert_eq!(h.presses.load(SeqCst) + h.reads.load(SeqCst), 0);
        }
        let h = Fixture {
            untitled: false,
            no_rows: false,
            pages: 0,
            ..unnameable(2)
        };
        assert_eq!(select(&h, budget()).await.unwrap().0, "verified-target");
        assert_eq!(h.dispatches.load(SeqCst), 0);
        assert_eq!(h.presses.load(SeqCst), 1);
        // No id to route by: the list's refusal, whatever the windows.
        let h = Fixture {
            exact: false,
            ..unnameable(1)
        };
        assert_eq!(refusal(select(&h, budget()).await), UNNAMEABLE);
        // A host that dispatches no route never asks about its windows.
        let h = Fixture {
            routes: false,
            ..unnameable(1)
        };
        assert_eq!(refusal(select(&h, budget()).await), UNNAMEABLE);
        assert_eq!(h.dispatches.load(SeqCst) + h.sole_reads.load(SeqCst), 0);
    }
    #[tokio::test]
    async fn visible_target_needs_no_navigation_or_sidebar() {
        let h = Fixture {
            visible: AtomicBool::new(true),
            background: true,
            exact: true,
            ..Default::default()
        };
        assert_eq!(select(&h, budget()).await.unwrap().0, "verified-target");
        assert_eq!(
            h.dispatches.load(SeqCst) + h.reads.load(SeqCst) + h.presses.load(SeqCst),
            0
        );
    }
    #[tokio::test]
    async fn exact_identity_skips_a_long_sidebar_and_requires_destination_evidence() {
        let h = Fixture {
            exact: true,
            pages: 1000,
            ..Default::default()
        };
        assert_eq!(select(&h, budget()).await.unwrap().0, "verified-target");
        assert_eq!(h.dispatches.load(SeqCst), 1);
        assert_eq!(h.reads.load(SeqCst), 0);
    }
    #[tokio::test]
    async fn missing_destination_never_replays_or_falls_back_to_sidebar() {
        let h = Fixture {
            exact: true,
            missing: true,
            ..Default::default()
        };
        assert!(select(&h, budget()).await.is_err());
        assert_eq!(h.dispatches.load(SeqCst), 1);
        assert_eq!(h.reads.load(SeqCst) + h.presses.load(SeqCst), 0);
    }
    #[tokio::test]
    async fn ambiguous_surface_is_not_permission_to_navigate() {
        let h = Fixture {
            exact: true,
            ambiguous: true,
            ..Default::default()
        };
        assert!(matches!(
            select(&h, budget()).await,
            Err(Error::Conflict(_))
        ));
        assert_eq!(h.dispatches.load(SeqCst), 0);
    }
    #[tokio::test]
    async fn input_change_after_dispatch_stops_the_chain() {
        let h = Fixture {
            exact: true,
            input_on_dispatch: true,
            ..Default::default()
        };
        assert!(matches!(
            select(&h, budget()).await,
            Err(Error::Conflict(_))
        ));
        assert_eq!(h.dispatches.load(SeqCst), 1);
    }
    #[tokio::test]
    async fn known_sidebar_progress_continues_but_incomplete_reads_never_press() {
        let h = Fixture {
            pages: 4,
            ..Default::default()
        };
        assert!(select(&h, budget()).await.is_ok());
        assert_eq!(h.presses.load(SeqCst), 5);
        let h = Fixture {
            incomplete: true,
            ..Default::default()
        };
        assert!(select(&h, budget()).await.is_err());
        assert_eq!(h.presses.load(SeqCst), 0);
    }
    #[tokio::test]
    async fn late_read_cannot_admit_a_dispatch() {
        let h = Fixture {
            exact: true,
            slow_surface: true,
            ..Default::default()
        };
        let b = Budget {
            ready: Duration::from_millis(5),
            ..budget()
        };
        assert!(
            select(&h, b)
                .await
                .unwrap_err()
                .to_string()
                .contains("preparation budget")
        );
        assert_eq!(h.dispatches.load(SeqCst), 0);
    }
    #[tokio::test]
    async fn late_destination_evidence_does_not_complete_or_replay_navigation() {
        let h = Fixture {
            exact: true,
            slow_verification: true,
            ..Default::default()
        };
        assert!(select(&h, budget()).await.is_err());
        assert_eq!(h.dispatches.load(SeqCst), 1);
        assert_eq!(h.reads.load(SeqCst) + h.presses.load(SeqCst), 0);
    }
    #[tokio::test]
    async fn slow_identity_check_cannot_dispatch_after_total_budget() {
        let h = Fixture {
            exact: true,
            action_delay: Duration::from_millis(25),
            ..Default::default()
        };
        assert!(
            select(
                &h,
                Budget {
                    total: Duration::from_millis(10),
                    ..budget()
                }
            )
            .await
            .is_err()
        );
        assert_eq!(h.dispatches.load(SeqCst), 0);
    }
    #[tokio::test]
    async fn sidebar_progress_does_not_extend_total_budget() {
        let h = Fixture {
            pages: 4,
            slow_expansion: true,
            ..Default::default()
        };
        assert!(
            select(
                &h,
                Budget {
                    total: Duration::from_millis(10),
                    ..budget()
                }
            )
            .await
            .is_err()
        );
        assert!(h.presses.load(SeqCst) <= 1);
        assert!(!h.visible.load(SeqCst));
    }
    #[tokio::test]
    async fn cancelled_authority_and_zero_total_budget_allow_no_actions() {
        let h = Fixture {
            exact: true,
            ..Default::default()
        };
        control_guard::scope(std::sync::Arc::new(|| false), async {
            assert!(select(&h, budget()).await.is_err());
        })
        .await;
        assert!(
            select(
                &h,
                Budget {
                    total: Duration::ZERO,
                    ..budget()
                }
            )
            .await
            .is_err()
        );
        assert_eq!(h.dispatches.load(SeqCst), 0);
    }
}
