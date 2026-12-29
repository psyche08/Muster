//! A scoped, live admission check. Controllers call it immediately before
//! each side effect; cancellation invalidates authority before cleanup starts.
use std::{future::Future, sync::Arc};
use tokio::task::futures::TaskLocalFuture;
tokio::task_local! { static CHECK: Arc<dyn Fn() -> bool + Send + Sync>; }
tokio::task_local! { static WORK: WorkQueue; }
tokio::task_local! { static DELIVERY: Delivery; }

tokio::task_local! { static STARTED: std::time::Instant; }

pub fn execution_started() -> std::time::Instant {
    STARTED
        .try_with(|at| *at)
        .unwrap_or_else(|_| std::time::Instant::now())
}

pub fn execution<F: Future>(
    at: std::time::Instant,
    task: F,
) -> TaskLocalFuture<std::time::Instant, F> {
    STARTED.scope(at, task)
}

/// Save a pre-submit provider position, scoped to the current ledger row.
pub type Checkpoint = Arc<dyn Fn(&str, &[u8]) -> Result<(), crate::Error> + Send + Sync>;
/// Persists provider evidence for exactly the operation captured by the caller.
/// It must be idempotent: a receipt can race the synchronous completion path.
pub type Confirmation = Arc<dyn Fn() -> Result<(), crate::Error> + Send + Sync>;

/// A first desktop chat send settles with the id assigned by the provider.
/// Like Confirmation, the closure is bound to one operation and request hash.
pub type ChatConfirmation = Arc<dyn Fn(&str) -> Result<(), crate::Error> + Send + Sync>;

/// Where one ledgered operation stands relative to its provider submission.
/// Nothing can be submitted before a controller method starts. A controller
/// that reports its submit boundary calls [`delivery_attempt`] immediately
/// before every press that may deliver; any other controller leaves the
/// outcome unknown once entered.
#[derive(Clone, Default)]
pub struct Delivery(Arc<std::sync::Mutex<DeliveryState>>);
#[derive(Default)]
struct DeliveryState {
    entered: bool,
    tracked: bool,
    attempted: bool,
    /// The ledger operation this delivery belongs to, for diagnostics.
    operation: Option<String>,
    checkpoint: Option<Checkpoint>,
    confirmation: Option<Confirmation>,
    chat_confirmation: Option<ChatConfirmation>,
    receipt_budget: Option<std::time::Duration>,
    console_deadline: Option<std::time::Instant>,
    /// The last Accessibility failure turned into an error, with that
    /// error's message (archived ADR 0414 D5).
    recovery: Option<(crate::ax_engine::failure::Recovery, String)>,
}
impl Delivery {
    /// True only when this operation provably submitted nothing.
    pub fn not_started(&self) -> bool {
        let state = self.0.lock().unwrap();
        !state.attempted && (!state.entered || state.tracked)
    }
    /// A plain function, not an `async fn`, as are this module's other
    /// scopes: an `async fn` would keep `future` and the scoped copy of it,
    /// doubling every caller's future (ADR 0001).
    pub fn scope<F: Future>(&self, future: F) -> TaskLocalFuture<Delivery, F> {
        DELIVERY.scope(self.clone(), future)
    }
    /// Captured by the write guard before submission and retained for late receipts.
    pub fn set_confirmation(&self, confirmation: Confirmation) {
        self.0.lock().unwrap().confirmation = Some(confirmation);
    }
    pub fn confirmation(&self) -> Option<Confirmation> {
        self.0.lock().unwrap().confirmation.clone()
    }
    pub fn set_checkpoint(&self, persist: Checkpoint) {
        self.0.lock().unwrap().checkpoint = Some(persist);
    }
    pub(crate) fn checkpoint(&self, text: &str, data: &[u8]) -> Result<(), crate::Error> {
        let persist = self.0.lock().unwrap().checkpoint.clone();
        if let Some(save) = persist {
            save(text, data)?;
        }
        Ok(())
    }
    pub fn set_chat_confirmation(&self, confirm: ChatConfirmation) {
        self.0.lock().unwrap().chat_confirmation = Some(confirm);
    }
    pub fn chat_confirmation(&self) -> Option<ChatConfirmation> {
        self.0.lock().unwrap().chat_confirmation.clone()
    }
    /// Scheduling hint only. The live console check still owns admission.
    pub fn set_console_deadline(&self, deadline: std::time::Instant) {
        self.0.lock().unwrap().console_deadline = Some(deadline);
    }
    /// Bound only the immediate evidence wait inside a console lease. This
    /// does not change submission authority, delivery evidence or lease duration.
    pub fn set_receipt_budget(&self, budget: std::time::Duration) {
        self.0.lock().unwrap().receipt_budget = Some(budget);
    }
    /// The recovery of the Accessibility failure that ended this operation
    /// with `message`, if one did. A failure noted earlier and then
    /// recovered from, or an error from elsewhere, does not match.
    pub fn recovery_for(&self, message: &str) -> Option<crate::ax_engine::failure::Recovery> {
        let state = self.0.lock().unwrap();
        let (recovery, noted) = state.recovery.as_ref()?;
        (!noted.is_empty() && message.contains(noted.as_str())).then_some(*recovery)
    }
    /// Names the ledger operation; never affects what was or was not sent.
    pub fn set_operation(&self, operation: &str) {
        let mut state = self.0.lock().unwrap();
        state.operation = Some(operation.to_owned());
        state.checkpoint = None;
        state.confirmation = None;
        state.chat_confirmation = None;
    }
}
pub fn console_remaining() -> Option<std::time::Duration> {
    let deadline = current_delivery()?.0.lock().unwrap().console_deadline?;
    Some(deadline.saturating_duration_since(std::time::Instant::now()))
}

pub fn receipt_budget() -> std::time::Duration {
    current_delivery()
        .and_then(|delivery| delivery.0.lock().unwrap().receipt_budget)
        .unwrap_or(std::time::Duration::from_secs(10))
}

/// The ledger operation of the current delivery scope, if it has one.
pub fn current_operation() -> Option<String> {
    DELIVERY
        .try_with(|delivery| delivery.0.lock().unwrap().operation.clone())
        .ok()
        .flatten()
}
/// The delivery state of the current operation, if it is tracked at all.
pub fn current_delivery() -> Option<Delivery> {
    DELIVERY.try_with(Clone::clone).ok()
}
/// A controller method that may submit begins. Every controller entered by
/// the operation must report its boundary for "not started" to stay provable.
pub fn delivery_enter(tracked: bool) {
    let _ = DELIVERY.try_with(|delivery| {
        let mut state = delivery.0.lock().unwrap();
        state.tracked = tracked && (state.tracked || !state.entered);
        state.entered = true;
    });
}
/// An Accessibility failure became the error `message` (archived ADR 0414 D5). The
/// last one noted wins; outside a delivery scope nothing is kept.
pub fn note_recovery(recovery: crate::ax_engine::failure::Recovery, message: &str) {
    let _ = DELIVERY.try_with(|delivery| {
        delivery.0.lock().unwrap().recovery = Some((recovery, message.to_owned()));
    });
}
/// Call before the final live check and the press: once set, an abort can no
/// longer be reported as "not started", even if the press never happens.
pub fn delivery_attempt() {
    let _ = DELIVERY.try_with(|delivery| delivery.0.lock().unwrap().attempted = true);
}

/// Outstanding OS work, including blocking AX calls that cannot be aborted
/// with their async caller. The console owner retains this until cleanup.
#[derive(Clone, Default)]
pub struct WorkQueue(Arc<std::sync::Mutex<WorkState>>);
#[derive(Default)]
struct WorkState {
    active: usize,
    retained: Vec<Box<dyn Send>>,
}
impl WorkQueue {
    pub fn is_idle(&self) -> bool {
        self.0.lock().unwrap().active == 0
    }
    pub fn scope<F: Future>(&self, future: F) -> TaskLocalFuture<WorkQueue, F> {
        WORK.scope(self.clone(), future)
    }
    /// Release an operation's exclusion permits only after its last OS worker.
    /// Registration and deferred release share the same mutex, including when
    /// cancellation races worker completion. Drop resources outside that mutex.
    pub fn retain_until_idle(&self, resource: impl Send + 'static) {
        let mut state = self.0.lock().unwrap();
        if state.active == 0 {
            drop(state);
            drop(resource);
        } else {
            state.retained.push(Box::new(resource));
        }
    }
    fn enter(&self) -> WorkPermit {
        self.0.lock().unwrap().active += 1;
        WorkPermit(self.clone())
    }
}
/// The operation's OS-work lifetime, inherited by blocking workers.
pub fn current_work_queue() -> Option<WorkQueue> {
    WORK.try_with(Clone::clone).ok()
}
struct WorkPermit(WorkQueue);
impl Drop for WorkPermit {
    fn drop(&mut self) {
        let retained = {
            let mut state = self.0.0.lock().unwrap();
            state.active -= 1;
            if state.active == 0 {
                std::mem::take(&mut state.retained)
            } else {
                Vec::new()
            }
        };
        drop(retained);
    }
}

/// Inherit the live check and register before enqueueing, not when the OS
/// worker starts. Dropping/aborting its JoinHandle cannot release the permit.
pub fn spawn_blocking<F, T>(work: F) -> tokio::task::JoinHandle<T>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    let started = STARTED.try_with(|at| *at).ok();
    let queue = WORK.try_with(Clone::clone).ok();
    let permit = queue.as_ref().map(WorkQueue::enter);
    let check = CHECK.try_with(Clone::clone).ok();
    let delivery = current_delivery();
    let recovery = crate::ax_recovery::current();
    let navigation = crate::native_navigation::restore::NAVIGATION
        .try_with(Clone::clone)
        .ok();
    let navigation_worker = navigation.as_ref().map(|n| n.worker());
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let _navigation_worker = navigation_worker;
        let work = || match recovery {
            Some(run) => crate::ax_recovery::CURRENT.sync_scope(run, work),
            None => work(),
        };
        let checked = || match check {
            Some(check) => CHECK.sync_scope(check, work),
            None => work(),
        };
        let run = || match delivery {
            Some(delivery) => DELIVERY.sync_scope(delivery, checked),
            None => checked(),
        };
        let run = || match navigation {
            Some(n) => crate::native_navigation::restore::NAVIGATION.sync_scope(n, run),
            None => run(),
        };
        let run = || match started {
            Some(at) => STARTED.sync_scope(at, run),
            None => run(),
        };
        match queue {
            Some(queue) => WORK.sync_scope(queue, run),
            None => run(),
        }
    })
}

/// AX workflows mix synchronous OS IPC with async readiness waits. Poll the
/// entire workflow on a blocking worker so an IPC stall cannot starve the
/// console owner's heartbeat. Preserve admission checks and queue lifetime,
/// including when the async caller is aborted during an uninterruptible call.
pub fn spawn_blocking_async<F>(future: F) -> tokio::task::JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    let runtime = tokio::runtime::Handle::current();
    spawn_blocking(move || runtime.block_on(future))
}
pub fn scope<F: Future>(
    check: Arc<dyn Fn() -> bool + Send + Sync>,
    future: F,
) -> TaskLocalFuture<Arc<dyn Fn() -> bool + Send + Sync>, F> {
    CHECK.scope(check, future)
}
/// Clone the current live check for an operation-owned cleanup worker.
pub fn current_check() -> Option<Arc<dyn Fn() -> bool + Send + Sync>> {
    CHECK.try_with(Clone::clone).ok()
}
pub fn check() -> Result<(), crate::Error> {
    if CHECK.try_with(|check| check()).unwrap_or(true) {
        Ok(())
    } else {
        Err(crate::Error::Unavailable(crate::display!(
            agent_errors::CONSOLE_AUTHORIZATION_ENDED
        )))
    }
}

/// Wait before any navigation or draft write, never replay an interrupted write.
/// Platforms report HID idle time; policy and cancellation remain shared Rust.
pub async fn wait_for_quiet(
    idle_for: impl Fn() -> std::time::Duration,
    quiet: std::time::Duration,
    budget: std::time::Duration,
) -> Result<(), crate::Error> {
    let deadline = tokio::time::Instant::now() + budget;
    let mut waited = false;
    loop {
        check()?;
        let idle = idle_for();
        if idle >= quiet {
            return Ok(());
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(crate::Error::Conflict(crate::display!(
                agent_errors::APP_BEING_USED_LOCALLY_NOTHING_WRITTEN
            )));
        }
        if !waited {
            log::info!("native admission: waiting for local input to become quiet");
            waited = true;
        }
        tokio::time::sleep_until(deadline.min(
            tokio::time::Instant::now() + (quiet - idle).min(std::time::Duration::from_millis(50)),
        ))
        .await;
    }
}

pub fn focus_conflict() -> crate::Error {
    crate::Error::Conflict(crate::display!(
        agent_errors::LOCAL_INPUT_CHANGED_DURING_FOCUS
    ))
}

/// HID facts bracketing the *first* focus request. Button-up, drag, scroll,
/// keys and modifier changes are all actions, even outside the target app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FocusInput {
    pub movement: u64,
    pub actions: u64,
}

/// Only before editing. Discard the stale read and never repeat the
/// action. The caller must prove the same destination after navigation,
/// or the same empty, focused editor after focus.
pub async fn settle_focus_motion<T, F>(
    before: FocusInput,
    input: impl Fn() -> FocusInput,
    generation: impl Fn() -> u64,
    prove: impl FnOnce(u64) -> F,
) -> Result<(T, u64), crate::Error>
where
    F: Future<Output = Result<T, crate::Error>>,
{
    use tokio::time::{Duration, Instant};
    let admitted = || {
        check()?;
        if current_delivery().is_none_or(|d| !d.not_started()) {
            return Err(focus_conflict());
        }
        let now = input();
        if now.actions != before.actions || now.movement <= before.movement {
            log::info!("native focus: input was not movement alone");
            return Err(focus_conflict());
        }
        Ok(now)
    };
    let deadline = Instant::now() + Duration::from_secs(3);
    let (stable, quiet_sample) = loop {
        let sample = admitted()?;
        let gen_before = generation();
        tokio::time::sleep_until(deadline.min(Instant::now() + Duration::from_millis(250))).await;
        let now = admitted()?;
        if Instant::now() >= deadline {
            return Err(focus_conflict());
        }
        if now == sample && generation() == gen_before {
            break (gen_before, sample);
        }
    };
    let proof = prove(stable).await?;
    if generation() != stable || admitted()? != quiet_sample {
        return Err(focus_conflict());
    }
    Ok((proof, stable))
}

/// Prepare a write using read-only observations. If local input changes during
/// preparation, wait for a short quiet interval and revalidate from scratch.
/// Never put a side effect in `prepare`: once a write begins its original input
/// generation must remain fixed. Live authorization is checked across every wait.
pub async fn prepare_stable<T>(
    generation: impl Fn() -> u64,
    mut prepare: impl FnMut() -> Result<T, crate::Error>,
) -> Result<(T, u64), crate::Error> {
    prepare_readonly(
        "write preparation",
        if crate::ax_recovery::sending() && crate::ax_recovery::expanded() {
            // A Regions capture can itself take four seconds. Do not
            // discard every successful expanded read at the normal 1 s.
            std::time::Duration::from_secs(4)
        } else {
            std::time::Duration::from_secs(1)
        },
        generation,
        || std::future::ready(prepare().map(Some)),
    )
    .await
}

/// Wait for a usable, stable read-only snapshot before the first side effect.
/// `None` means the provider has not exposed its UI yet; it never authorizes a
/// fallback target. Input changes discard the whole snapshot and require a
/// quiet interval. The single deadline and live authority survive every retry.
/// Never include a navigation press, draft write or submission in `observe`.
/// The returned generation must stay fixed throughout subsequent side effects.
pub async fn prepare_readonly<T, F>(
    name: &str,
    budget: std::time::Duration,
    generation: impl Fn() -> u64,
    mut observe: impl FnMut() -> F,
) -> Result<(T, u64), crate::Error>
where
    F: Future<Output = Result<Option<T>, crate::Error>>,
{
    use std::time::Duration;
    let deadline = tokio::time::Instant::now() + budget;
    let mut wait_for_quiet = false;
    loop {
        check()?;
        if tokio::time::Instant::now() >= deadline {
            return Err(if wait_for_quiet {
                crate::Error::Conflict(crate::display!(
                    agent_errors::LOCAL_INPUT_STILL_ACTIVE_NOTHING_WRITTEN
                ))
            } else {
                crate::Error::Unavailable(crate::display!(
                    agent_errors::DESKTOP_CONTENT_NOT_READY,
                    name = name
                ))
            });
        }
        let before = generation();
        if wait_for_quiet {
            tokio::time::sleep_until(
                deadline.min(tokio::time::Instant::now() + Duration::from_millis(150)),
            )
            .await;
            check()?;
            if generation() != before || tokio::time::Instant::now() >= deadline {
                continue;
            }
        }
        let prepared = observe().await?;
        check()?;
        let after = generation();
        if after != before {
            log::info!(
                "local input changed during read-only {name} ({before} -> {after}); discarding snapshot and waiting for quiet"
            );
            wait_for_quiet = true;
            continue;
        }
        // A slow synchronous AX read may return a valid-looking snapshot after
        // its budget. Do not let that late read admit a navigation or write.
        if tokio::time::Instant::now() >= deadline {
            return Err(crate::Error::Unavailable(crate::display!(
                agent_errors::OBSERVATION_OVER_BUDGET,
                name = name
            )));
        }
        if let Some(prepared) = prepared {
            return Ok((prepared, after));
        }
        wait_for_quiet = false;
        tokio::time::sleep_until(
            deadline.min(tokio::time::Instant::now() + Duration::from_millis(100)),
        )
        .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BEFORE: FocusInput = FocusInput {
        movement: 10,
        actions: 4,
    };
    const MOVED: FocusInput = FocusInput {
        movement: 11,
        ..BEFORE
    };

    #[tokio::test(start_paused = true)]
    async fn focus_motion_requires_a_quiet_interval_and_one_fresh_proof() {
        let start = tokio::time::Instant::now();
        let generation = || {
            if start.elapsed().as_millis() < 120 {
                1
            } else {
                2
            }
        };
        let proof = Delivery::default()
            .scope(settle_focus_motion(
                BEFORE,
                || MOVED,
                generation,
                |stable| async move {
                    assert_eq!(stable, 2);
                    assert!(start.elapsed().as_millis() >= 500);
                    Ok("empty")
                },
            ))
            .await
            .unwrap();
        assert_eq!(proof, ("empty", 2));
    }

    #[tokio::test(start_paused = true)]
    async fn focus_motion_never_absorbs_actions_or_an_unproved_editor() {
        for changed in [
            BEFORE,
            FocusInput {
                actions: 5,
                ..MOVED
            },
        ] {
            assert!(
                Delivery::default()
                    .scope(settle_focus_motion::<(), _>(
                        BEFORE,
                        || changed,
                        || 1,
                        |_| async { panic!("not movement alone") },
                    ))
                    .await
                    .is_err()
            );
        }
        let input = std::cell::Cell::new(MOVED);
        let result = Delivery::default()
            .scope(settle_focus_motion(
                BEFORE,
                || input.get(),
                || 1,
                |_| async {
                    input.set(FocusInput {
                        actions: 5,
                        ..MOVED
                    });
                    Ok(())
                },
            ))
            .await;
        assert!(result.is_err());
        assert!(
            Delivery::default()
                .scope(settle_focus_motion(
                    BEFORE,
                    || MOVED,
                    || 1,
                    |_| async { Err::<(), _>(crate::Error::Conflict("draft appeared".into())) },
                ))
                .await
                .is_err()
        );
    }

    #[tokio::test(start_paused = true)]
    async fn focus_motion_is_bounded_revocable_and_never_follows_submission() {
        let start = tokio::time::Instant::now();
        let generation = || start.elapsed().as_millis() as u64;
        let run = || {
            settle_focus_motion::<(), _>(
                BEFORE,
                || MOVED,
                generation,
                |_| async { panic!("no stable proof") },
            )
        };
        assert!(Delivery::default().scope(run()).await.is_err());
        assert_eq!(start.elapsed().as_secs(), 3);
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(100);
        assert!(matches!(
            Delivery::default()
                .scope(scope(
                    Arc::new(move || tokio::time::Instant::now() < deadline),
                    run()
                ))
                .await,
            Err(crate::Error::Unavailable(_))
        ));
        let delivery = Delivery::default();
        delivery.scope(async { delivery_attempt() }).await;
        let at = tokio::time::Instant::now();
        assert!(delivery.scope(run()).await.is_err());
        assert_eq!(at.elapsed(), std::time::Duration::ZERO);
    }

    #[tokio::test]
    async fn an_accessibility_failure_names_its_recovery_only_for_its_own_error() {
        use crate::ax_engine::failure::{AxFailure, Kind, Recovery, unknown_outcome};
        let delivery = Delivery::default();
        assert_eq!(delivery.recovery_for("anything"), None);
        let error = delivery
            .scope(async {
                spawn_blocking(|| AxFailure::new(Kind::ScreenLocked, "s").into_error("locked"))
                    .await
                    .unwrap()
            })
            .await;
        let message = error.to_string();
        assert_eq!(delivery.recovery_for(&message), Some(Recovery::UnlockMac));
        assert_eq!(
            delivery.recovery_for(&format!("{message}; not sent")),
            Some(Recovery::UnlockMac)
        );
        assert_eq!(delivery.recovery_for("an error from elsewhere"), None);
        let _ = delivery.scope(async { unknown_outcome("no effect") }).await;
        assert_eq!(
            delivery.recovery_for("no effect"),
            Some(Recovery::CheckAppBeforeRetry)
        );
        assert_eq!(delivery.recovery_for(&message), None);
        // Outside a delivery scope nothing is kept and nothing fails.
        let _ = AxFailure::new(Kind::NoWindows, "s").into_error("none");
    }
    #[tokio::test]
    async fn quiet_admission_is_bounded_and_revocable_and_idle_is_immediate() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::Duration;
        let start = tokio::time::Instant::now();
        wait_for_quiet(
            || Duration::from_secs(1),
            Duration::from_millis(250),
            Duration::from_secs(3),
        )
        .await
        .unwrap();
        assert!(start.elapsed() < Duration::from_millis(50));
        assert!(matches!(
            wait_for_quiet(
                || Duration::ZERO,
                Duration::from_millis(250),
                Duration::from_millis(70)
            )
            .await,
            Err(crate::Error::Conflict(_))
        ));
        let live = Arc::new(AtomicBool::new(true));
        let check_live = live.clone();
        let revoke = live.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            revoke.store(false, Ordering::SeqCst);
        });
        assert!(
            scope(
                Arc::new(move || check_live.load(Ordering::SeqCst)),
                wait_for_quiet(
                    || Duration::ZERO,
                    Duration::from_millis(250),
                    Duration::from_secs(3)
                )
            )
            .await
            .is_err()
        );
        let start = tokio::time::Instant::now();
        wait_for_quiet(
            || start.elapsed(),
            Duration::from_millis(60),
            Duration::from_secs(1),
        )
        .await
        .unwrap();
        assert!(start.elapsed() >= Duration::from_millis(60));
    }

    #[tokio::test]
    async fn aborted_caller_keeps_blocking_work_registered_and_live_check_inherited() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let queue = WorkQueue::default();
        let live = Arc::new(AtomicBool::new(true));
        let authority = live.clone();
        let (started, ready) = tokio::sync::oneshot::channel();
        let (finish, wait) = std::sync::mpsc::channel();
        let (verified, verification) = tokio::sync::oneshot::channel();
        let worker_queue = queue.clone();
        let job = tokio::spawn(async move {
            worker_queue
                .scope(scope(
                    Arc::new(move || authority.load(Ordering::SeqCst)),
                    async move {
                        spawn_blocking(move || {
                            let initially_live = check().is_ok();
                            started.send(()).unwrap();
                            wait.recv().unwrap();
                            verified.send((initially_live, check().is_err())).unwrap();
                        })
                        .await
                        .unwrap();
                    },
                ))
                .await;
        });
        ready.await.unwrap();
        assert!(!queue.is_idle());
        job.abort();
        let _ = job.await;
        live.store(false, Ordering::SeqCst);
        assert!(
            !queue.is_idle(),
            "aborting the caller cannot end an OS call"
        );
        finish.send(()).unwrap();
        assert_eq!(verification.await.unwrap(), (true, true));
        tokio::time::timeout(std::time::Duration::from_secs(1), async {
            while !queue.is_idle() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }
    #[tokio::test(flavor = "current_thread")]
    async fn blocking_async_work_keeps_heartbeat_and_revocation_live_across_awaits() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let queue = WorkQueue::default();
        let live = Arc::new(AtomicBool::new(true));
        let authority = live.clone();
        let (started, ready) = tokio::sync::oneshot::channel();
        let (finish, wait) = std::sync::mpsc::channel();
        let (verified, verification) = tokio::sync::oneshot::channel();
        let worker_queue = queue.clone();
        let caller = tokio::spawn(async move {
            worker_queue
                .scope(scope(
                    Arc::new(move || authority.load(Ordering::SeqCst)),
                    async move {
                        spawn_blocking_async(async move {
                            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
                            let initially_live = check().is_ok();
                            started.send(()).unwrap();
                            // Simulates AX IPC; the timer/owner must keep running on
                            // even a single-thread runtime while this call is blocked.
                            wait.recv_timeout(std::time::Duration::from_secs(2))
                                .unwrap();
                            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
                            verified.send((initially_live, check().is_err())).unwrap();
                        })
                        .await
                        .unwrap();
                    },
                ))
                .await;
        });
        ready.await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(!queue.is_idle());
        live.store(false, Ordering::SeqCst);
        caller.abort();
        let _ = caller.await;
        assert!(!queue.is_idle(), "cleanup must wait for the AX worker");
        finish.send(()).unwrap();
        assert_eq!(verification.await.unwrap(), (true, true));
        tokio::time::timeout(std::time::Duration::from_secs(1), async {
            while !queue.is_idle() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }
    #[tokio::test]
    async fn authority_is_rechecked_and_does_not_escape_scope() {
        let live = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let read = live.clone();
        scope(
            Arc::new(move || read.load(std::sync::atomic::Ordering::SeqCst)),
            async {
                assert!(check().is_ok());
                live.store(false, std::sync::atomic::Ordering::SeqCst);
                assert!(check().is_err());
            },
        )
        .await;
        assert!(check().is_ok());
    }

    #[tokio::test]
    async fn input_change_discards_prepared_controls_and_prepares_again() {
        use std::cell::Cell;
        let input = Cell::new(0);
        let calls = Cell::new(0);
        let (prepared, generation) = prepare_stable(
            || input.get(),
            || {
                calls.set(calls.get() + 1);
                if calls.get() == 1 {
                    input.set(1);
                }
                Ok(calls.get())
            },
        )
        .await
        .unwrap();
        assert_eq!((prepared, generation, calls.get()), (2, 1, 2));
    }

    #[tokio::test]
    async fn ongoing_input_times_out_without_reusing_stale_preparation() {
        use std::cell::Cell;
        let input = Cell::new(0);
        let calls = Cell::new(0);
        let result = prepare_stable(
            || {
                input.set(input.get() + 1);
                input.get()
            },
            || {
                calls.set(calls.get() + 1);
                Ok(())
            },
        )
        .await;
        assert!(matches!(result, Err(crate::Error::Conflict(_))));
        assert_eq!(calls.get(), 1);
    }

    #[tokio::test]
    async fn revoked_authority_during_quiet_wait_cannot_prepare_again() {
        use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
        let live = Arc::new(AtomicBool::new(true));
        let input = AtomicU64::new(0);
        let calls = AtomicU64::new(0);
        let cancel = live.clone();
        let revoke = tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            cancel.store(false, Ordering::SeqCst);
        });
        let check_live = live.clone();
        let result = scope(
            Arc::new(move || check_live.load(Ordering::SeqCst)),
            prepare_stable(
                || input.load(Ordering::SeqCst),
                || {
                    calls.fetch_add(1, Ordering::SeqCst);
                    input.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                },
            ),
        )
        .await;
        revoke.await.unwrap();
        assert!(matches!(result, Err(crate::Error::Unavailable(_))));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn preparation_errors_are_not_retried() {
        let mut calls = 0;
        let result: Result<((), u64), _> = prepare_stable(
            || 0,
            || {
                calls += 1;
                Err(crate::Error::UnknownOutcome("prior press".into()))
            },
        )
        .await;
        assert!(matches!(result, Err(crate::Error::UnknownOutcome(_))));
        assert_eq!(calls, 1);
    }

    #[tokio::test]
    async fn unready_renderer_and_changed_async_snapshot_are_reobserved_before_use() {
        use std::{cell::Cell, time::Duration};
        let input = Cell::new(10);
        let reads = Cell::new(0);
        let (snapshot, generation) = prepare_readonly(
            "navigation",
            Duration::from_secs(1),
            || input.get(),
            || async {
                let call = reads.get() + 1;
                reads.set(call);
                tokio::task::yield_now().await;
                match call {
                    1 => Ok(None), // menu-only tree, no content yet
                    2 => {
                        input.set(11); // input arrived while reading old controls
                        Ok(Some("stale session"))
                    }
                    _ => Ok(Some("fresh session")),
                }
            },
        )
        .await
        .unwrap();
        assert_eq!(
            (snapshot, generation, reads.get()),
            ("fresh session", 11, 3)
        );
    }

    #[tokio::test]
    async fn missing_renderer_has_one_bounded_deadline_and_no_fallback_target() {
        let start = tokio::time::Instant::now();
        let result = prepare_readonly::<(), _>(
            "session selection",
            std::time::Duration::from_millis(180),
            || 1,
            || async { Ok(None) },
        )
        .await;
        assert!(
            matches!(result, Err(crate::Error::Unavailable(ref message)) if message.contains("session selection") && message.contains("not ready"))
        );
        assert!(start.elapsed() < std::time::Duration::from_secs(1));
    }

    #[tokio::test]
    async fn revoked_during_async_observation_discards_even_a_ready_snapshot() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let live = Arc::new(AtomicBool::new(true));
        let check_live = live.clone();
        let result = scope(
            Arc::new(move || check_live.load(Ordering::SeqCst)),
            prepare_readonly(
                "navigation",
                std::time::Duration::from_secs(1),
                || 1,
                || async {
                    tokio::task::yield_now().await;
                    live.store(false, Ordering::SeqCst);
                    Ok(Some("ready but unauthorized"))
                },
            ),
        )
        .await;
        assert!(matches!(result, Err(crate::Error::Unavailable(_))));
    }

    #[tokio::test]
    async fn only_an_unentered_or_unpressed_tracked_operation_is_not_started() {
        let fresh = Delivery::default();
        assert!(fresh.not_started());
        fresh.scope(async { delivery_attempt() }).await;
        assert!(
            !fresh.not_started(),
            "an attempt is never reported as not started"
        );

        let tracked = Delivery::default();
        tracked.scope(async { delivery_enter(true) }).await;
        assert!(tracked.not_started());
        tracked.scope(async { delivery_attempt() }).await;
        assert!(!tracked.not_started());

        let untracked = Delivery::default();
        untracked.scope(async { delivery_enter(false) }).await;
        assert!(!untracked.not_started());

        // A later untracked controller cannot be hidden by an earlier tracked one,
        // nor can a tracked one restore provability after an untracked one.
        for order in [[true, false], [false, true]] {
            let mixed = Delivery::default();
            mixed
                .scope(async {
                    delivery_enter(order[0]);
                    delivery_enter(order[1]);
                })
                .await;
            assert!(!mixed.not_started(), "{order:?}");
        }
        // Outside any scope the markers are no-ops.
        delivery_enter(true);
        delivery_attempt();
        assert!(current_delivery().is_none());
    }

    #[tokio::test]
    async fn delivery_attempts_on_the_blocking_worker_reach_the_operation() {
        let delivery = Delivery::default();
        delivery
            .scope(async {
                spawn_blocking_async(async {
                    delivery_enter(true);
                    tokio::task::yield_now().await;
                    delivery_attempt();
                })
                .await
                .unwrap();
            })
            .await;
        assert!(!delivery.not_started());
    }
}
