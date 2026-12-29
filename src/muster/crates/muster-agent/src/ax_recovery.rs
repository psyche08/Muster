//! Restricted AX agent run within a native task (ADR 0006, 0024).
//! The model selects a read strategy. It cannot address a process, choose
//! an answer, issue a press or claim that a submission was delivered.
use crate::control_guard;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Frame,
    Navigation,
    Destination,
    Creation,
    ProjectCreation,
    Picker,
    Composer,
    Focus,
    Clear,
    Echo,
    Send,
    Question,
    Approval,
    Stop,
    Receipt,
    Observation,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Refresh,
    Regions,
    Form,
    Verify,
}
impl Stage {
    pub fn tools(self) -> &'static [Tool] {
        use Tool::*;
        match self {
            Self::Receipt | Self::Destination => &[Verify],
            Self::Question | Self::Creation | Self::ProjectCreation | Self::Picker => {
                &[Form, Refresh]
            }
            Self::Frame | Self::Observation | Self::Navigation => &[Regions, Refresh],
            Self::Composer
            | Self::Focus
            | Self::Clear
            | Self::Echo
            | Self::Send
            | Self::Stop
            | Self::Approval => &[Refresh, Regions],
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Request {
    pub provider: &'static str,
    pub stage: Stage,
    pub nodes: usize,
    pub background: bool,
    pub attempt: usize,
}

#[async_trait::async_trait]
pub trait Advisor: Send + Sync {
    /// Negative hint only. choose() still enforces admission atomically.
    fn observation_due(&self, _provider: &'static str) -> bool {
        true
    }
    /// A timed-out gateway future cannot perform its own final live check.
    fn live(&self, _background: bool) -> bool {
        true
    }
    async fn choose(&self, request: Request) -> Result<Tool, &'static str>;
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Background,
    Single,
    Send,
    Create,
}

#[derive(Default)]
struct Turns {
    stages: Vec<Stage>,
    waiting: Duration,
    stopped: bool,
}

impl Turns {
    fn reserve(&mut self, stage: Stage, submission: bool) -> Result<usize, &'static str> {
        if self.stopped {
            return Err("stopped");
        }
        let previous = self.stages.iter().filter(|&&s| s == stage).count();
        // A possible delivery always has a separate, evidence-only turn.
        if (!submission && !self.stages.is_empty())
            || (stage == Stage::Receipt && previous != 0)
            || (stage != Stage::Receipt && (previous >= 2 || self.stages.len() >= 8))
        {
            return Err("already_attempted");
        }
        self.stages.push(stage);
        Ok(previous + 1)
    }
}

/// An operation's scope follows its blocking AX workers. No retained
/// controller can reuse the operation's turn for a later write.
pub struct Run {
    advisor: Arc<dyn Advisor>,
    provider: &'static str,
    session: String,
    background: bool,
    purpose: Purpose,
    turns: tokio::sync::Mutex<Turns>,
    expanded: AtomicBool,
}
tokio::task_local! { pub(crate) static CURRENT: Arc<Run>; }
pub fn current() -> Option<Arc<Run>> {
    CURRENT.try_with(Clone::clone).ok()
}
pub fn expanded() -> bool {
    CURRENT
        .try_with(|r| r.expanded.load(Ordering::Acquire))
        .unwrap_or(false)
}
impl Run {
    pub fn new(
        advisor: Arc<dyn Advisor>,
        provider: &'static str,
        session: &str,
        background: bool,
    ) -> Arc<Self> {
        Self::for_task(
            advisor,
            provider,
            session,
            if background {
                Purpose::Background
            } else {
                Purpose::Single
            },
        )
    }
    pub fn for_task(
        advisor: Arc<dyn Advisor>,
        provider: &'static str,
        session: &str,
        purpose: Purpose,
    ) -> Arc<Self> {
        Arc::new(Self {
            advisor,
            provider,
            session: session.to_owned(),
            background: purpose == Purpose::Background,
            purpose,
            turns: Default::default(),
            expanded: false.into(),
        })
    }
    pub fn observation_due(&self) -> bool {
        self.advisor.observation_due(self.provider)
    }
    pub fn observer(&self) -> Arc<Self> {
        Self::new(self.advisor.clone(), self.provider, &self.session, true)
    }
    pub fn scope<F: std::future::Future>(
        self: Arc<Self>,
        task: F,
    ) -> impl std::future::Future<Output = F::Output> {
        CURRENT.scope(self, task)
    }
    pub fn used(&self) -> bool {
        self.turns.try_lock().map_or(true, |t| !t.stages.is_empty())
    }
    pub fn submission(&self) -> bool {
        matches!(self.purpose, Purpose::Send | Purpose::Create)
            && matches!(self.provider, "claude" | "codex")
    }
}

pub fn sending() -> bool {
    current().is_some_and(|run| run.purpose == Purpose::Send && run.submission())
}

/// Creation has no session yet. Only the ledger entry that owns the
/// current delivery may ask for help with its pinned form.
pub async fn creation(provider: &str, nodes: usize) -> Option<Tool> {
    let operation = control_guard::current_operation()?;
    request(provider, &operation, Stage::Creation, nodes).await
}

/// A new conversation has no provider session yet. A later form step
/// must prove the same live ledger binding as the original project read.
pub async fn creation_step(provider: &str, stage: Stage, nodes: usize) -> Option<Tool> {
    if current()?.purpose != Purpose::Create
        || !matches!(
            stage,
            Stage::Picker | Stage::Focus | Stage::Echo | Stage::Send
        )
    {
        return None;
    }
    let operation = control_guard::current_operation()?;
    request(provider, &operation, stage, nodes).await
}

/// A registered Codex project can be re-inspected on a slow advisor.
/// This never applies to a generic picker or a draft.
pub async fn project_creation(provider: &str, nodes: usize) -> Option<Tool> {
    let operation = control_guard::current_operation()?;
    request(provider, &operation, Stage::ProjectCreation, nodes).await
}

/// Recover a missing window before a navigation has any surface to verify.
/// A transient empty tree can outlive the first renderer wake-up. Retry
/// metadata only, keeping the original input fence across advisor turns.
pub async fn navigation_frame<W>(
    provider: &str,
    session: &str,
    check: impl Fn() -> Result<(), crate::Error>,
    mut read: impl FnMut() -> Result<W, crate::ax_engine::frame::FrameState>,
) -> Result<W, crate::Error> {
    use crate::ax_engine::frame::FrameState::*;
    let mut state = match read() {
        Ok(window) => return Ok(window),
        Err(state) => state,
    };
    let last_read = if sending() { 24 } else { 6 };
    for attempt in 0..=last_read {
        if !matches!(
            state,
            NoWindows | OnOtherSpace | WindowsUnreadable(_) | Ready
        ) {
            break;
        }
        check()?;
        if attempt == 0 || attempt == 7 {
            if request(provider, session, Stage::Frame, 0).await.is_none() {
                break;
            }
        } else {
            tokio::time::sleep(Duration::from_millis(if attempt > 12 { 250 } else { 150 })).await;
        }
        check()?;
        let result = read();
        check()?;
        match result {
            Ok(window) => return Ok(window),
            Err(next) => state = next,
        }
    }
    Err(state.failure().into_error(state.message()))
}

pub async fn request(provider: &str, session: &str, stage: Stage, nodes: usize) -> Option<Tool> {
    let run = current()?;
    let result = choose(&run, provider, session, stage, nodes).await;
    match result {
        Ok(tool) => {
            log::info!(
                "ax_recovery provider={provider} stage={stage:?} background={} tool={tool:?}",
                run.background
            );
            if matches!(tool, Tool::Regions | Tool::Form) {
                run.expanded.store(true, Ordering::Release);
            }
            Some(tool)
        }
        Err(reason) => {
            log::info!(
                "ax_recovery provider={} stage={stage:?} skipped={reason}",
                run.provider
            );
            None
        }
    }
}
async fn choose(
    run: &Run,
    provider: &str,
    session: &str,
    stage: Stage,
    nodes: usize,
) -> Result<Tool, &'static str> {
    if !(matches!(provider, "codex" | "claude")
        || (provider == "orca-ide" && stage == Stage::Receipt))
        || run.provider != provider
        || run.session != session
        || session.is_empty()
    {
        return Err("binding");
    }
    let creating = matches!(stage, Stage::Creation | Stage::ProjectCreation);
    let bound = || {
        !(creating || run.purpose == Purpose::Create)
            || control_guard::current_operation().as_deref() == Some(session)
    };
    if !bound() || (stage == Stage::ProjectCreation && provider != "codex") {
        return Err("creation_binding");
    }
    if run.background && !matches!(stage, Stage::Observation | Stage::Frame) {
        return Err("background_read_only");
    }
    let admitted = || {
        control_guard::check().is_ok()
            && (stage == Stage::Receipt
                || control_guard::current_delivery().is_none_or(|d| d.not_started()))
    };
    if !admitted() {
        return Err("authorization_or_delivery");
    }
    let mut turns = run.turns.try_lock().map_err(|_| "busy")?;
    let submission = run.submission();
    let attempt = turns.reserve(stage, submission)?;
    let request = Request {
        provider: run.provider,
        stage,
        nodes,
        background: run.background,
        attempt,
    };
    let budget = if submission {
        // Preserve time for resolving the controls, the actual press and
        // confirmation. Spending longer on one turn leaves less for later ones.
        let per_turn = match stage {
            Stage::Receipt if control_guard::receipt_budget() <= Duration::from_millis(500) => {
                Duration::ZERO
            }
            Stage::Receipt | Stage::Destination => Duration::from_millis(1250),
            Stage::Creation | Stage::ProjectCreation => Duration::from_millis(2500),
            _ => Duration::from_secs(2),
        };
        let mut available = Duration::from_secs(7).saturating_sub(turns.waiting);
        if let Some(remaining) = control_guard::console_remaining() {
            available = available.min(remaining.saturating_sub(Duration::from_secs(2)));
        }
        per_turn.min(available)
    } else if creating {
        Duration::from_secs(4)
    } else {
        Duration::from_secs(10)
    };
    let started = tokio::time::Instant::now();
    let decision = if budget.is_zero() {
        Err("budget")
    } else {
        tokio::time::timeout(budget, run.advisor.choose(request))
            .await
            .unwrap_or(Err("timeout"))
    };
    let elapsed = started.elapsed();
    turns.waiting += elapsed;
    if !bound() || !run.advisor.live(run.background) || !admitted() {
        return Err("stale_or_invalid");
    }
    log::info!(
        "ax_recovery provider={provider} stage={stage:?} attempt={attempt} budget_ms={} elapsed_ms={}",
        budget.as_millis(),
        elapsed.as_millis()
    );
    let tool = match decision {
        Ok(tool) if stage.tools().contains(&tool) => tool,
        // The local choice can only request a bounded read, never an
        // action. A refusal or an invalid model reply cannot select it.
        Err(reason)
            if (submission
                && matches!(
                    reason,
                    "timeout" | "budget" | "transport" | "body" | "upstream_unavailable"
                ))
                || (reason == "timeout" && stage == Stage::ProjectCreation) =>
        {
            let fallback = if stage.tools().contains(&Tool::Regions) {
                Tool::Regions
            } else {
                stage.tools()[0]
            };
            log::info!(
                "ax_recovery provider={provider} stage={stage:?} advisor_failure={reason} fallback={fallback:?}"
            );
            fallback
        }
        result => {
            turns.stopped = true;
            return Err(result.err().unwrap_or("stale_or_invalid"));
        }
    };
    Ok(tool)
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fake(Tool);
    #[async_trait::async_trait]
    impl Advisor for Fake {
        async fn choose(&self, _: Request) -> Result<Tool, &'static str> {
            Ok(self.0)
        }
    }
    fn run(tool: Tool) -> Arc<Run> {
        Run::new(Arc::new(Fake(tool)), "codex", "a", false)
    }
    struct Delayed;
    #[async_trait::async_trait]
    impl Advisor for Delayed {
        async fn choose(&self, _: Request) -> Result<Tool, &'static str> {
            std::future::pending().await
        }
    }

    #[tokio::test(start_paused = true)]
    async fn send_recovers_across_stages_and_reserves_verification_after_the_limit() {
        use Stage::*;
        let run = Run::for_task(Arc::new(Delayed), "codex", "a", Purpose::Send);
        let delivery = control_guard::Delivery::default();
        let started = tokio::time::Instant::now();
        delivery
            .scope(run.scope(async {
                assert_eq!(request("codex", "b", Frame, 0).await, None);
                assert_eq!(request("claude", "a", Frame, 0).await, None);
                for stage in [Frame, Navigation, Composer, Focus, Clear, Echo, Echo, Send] {
                    assert_eq!(request("codex", "a", stage, 0).await, Some(Tool::Regions));
                }
                assert_eq!(started.elapsed(), Duration::from_secs(7));
                assert_eq!(request("codex", "a", Send, 0).await, None);
                control_guard::delivery_attempt();
                assert_eq!(request("codex", "a", Receipt, 0).await, Some(Tool::Verify));
                assert_eq!(request("codex", "a", Receipt, 0).await, None);
                assert_eq!(request("codex", "a", Composer, 0).await, None);
            }))
            .await;
    }

    #[tokio::test(start_paused = true)]
    async fn stale_advice_cannot_authorize_a_later_write_or_extend_a_console_grant() {
        let run = Run::for_task(Arc::new(Delayed), "claude", "a", Purpose::Send);
        let delivery = control_guard::Delivery::default();
        delivery
            .scope(run.scope(async {
                let (decision, ()) = tokio::join!(request("claude", "a", Stage::Focus, 0), async {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    control_guard::delivery_attempt();
                });
                assert_eq!(decision, None);
                assert_eq!(request("claude", "a", Stage::Send, 0).await, None);
                delivery.set_receipt_budget(Duration::from_millis(500));
                let started = tokio::time::Instant::now();
                assert_eq!(
                    request("claude", "a", Stage::Receipt, 0).await,
                    Some(Tool::Verify)
                );
                assert_eq!(started.elapsed(), Duration::ZERO);
            }))
            .await;
        let run = Run::for_task(Arc::new(Delayed), "claude", "a", Purpose::Send);
        let delivery = control_guard::Delivery::default();
        delivery.set_console_deadline(std::time::Instant::now() + Duration::from_secs(1));
        let started = tokio::time::Instant::now();
        assert_eq!(
            delivery
                .scope(run.scope(request("claude", "a", Stage::Composer, 0)))
                .await,
            Some(Tool::Regions)
        );
        assert_eq!(started.elapsed(), Duration::ZERO);
    }

    #[tokio::test]
    async fn a_transient_gateway_error_does_not_consume_the_next_read() {
        struct Transient;
        #[async_trait::async_trait]
        impl Advisor for Transient {
            async fn choose(&self, request: Request) -> Result<Tool, &'static str> {
                if request.stage == Stage::Echo && request.attempt == 1 {
                    Err("transport")
                } else {
                    Ok(Tool::Refresh)
                }
            }
        }
        let run = Run::for_task(Arc::new(Transient), "codex", "a", Purpose::Send);
        run.scope(async {
            let read = |stage| request("codex", "a", stage, 1);
            assert_eq!(read(Stage::Echo).await, Some(Tool::Regions));
            assert_eq!(read(Stage::Echo).await, Some(Tool::Refresh));
            assert_eq!(read(Stage::Echo).await, None);
            assert_eq!(read(Stage::Send).await, Some(Tool::Refresh));
        })
        .await;
    }

    #[tokio::test]
    async fn creation_recovery_stays_on_the_original_ledger_across_steps() {
        let delivery = control_guard::Delivery::default();
        delivery.set_operation("a");
        let run = Run::for_task(
            Arc::new(Fake(Tool::Refresh)),
            "claude",
            "a",
            Purpose::Create,
        );
        delivery
            .scope(run.scope(async {
                assert_eq!(creation("claude", 1).await, Some(Tool::Refresh));
                assert_eq!(
                    creation_step("claude", Stage::Picker, 1).await,
                    Some(Tool::Refresh)
                );
                assert_eq!(
                    creation_step("claude", Stage::Echo, 0).await,
                    Some(Tool::Refresh)
                );
                delivery.set_operation("b");
                assert_eq!(creation_step("claude", Stage::Send, 1).await, None);
                assert_eq!(request("claude", "a", Stage::Send, 1).await, None);
            }))
            .await;
    }

    #[tokio::test]
    async fn invalid_tool_ends_recovery_even_if_allowed_at_a_later_step() {
        let run = Run::for_task(Arc::new(Fake(Tool::Form)), "codex", "a", Purpose::Create);
        let delivery = control_guard::Delivery::default();
        delivery.set_operation("a");
        delivery
            .scope(run.scope(async {
                assert_eq!(creation_step("codex", Stage::Focus, 0).await, None);
                assert_eq!(creation("codex", 1).await, None);
            }))
            .await;
    }

    #[tokio::test]
    async fn missing_frame_uses_one_turn_and_rechecks_input() {
        use crate::ax_engine::frame::FrameState::*;
        let recovery = run(Tool::Regions);
        let mut reads = [Err(OnOtherSpace), Ok(17)].into_iter();
        let window = recovery
            .clone()
            .scope(navigation_frame(
                "codex",
                "a",
                || Ok(()),
                || reads.next().unwrap(),
            ))
            .await
            .unwrap();
        assert_eq!(window, 17);
        assert!(recovery.used());
        let stale = run(Tool::Refresh);
        let result = stale
            .clone()
            .scope(navigation_frame::<()>(
                "codex",
                "a",
                || {
                    if stale.used() {
                        Err(crate::Error::Conflict("changed".into()))
                    } else {
                        Ok(())
                    }
                },
                || Err(NoWindows),
            ))
            .await;
        assert!(matches!(result, Err(crate::Error::Conflict(_))));
        for state in [
            ScreenLocked,
            AccessibilityStale,
            OnlyMinimized,
            NoSessionWindow,
        ] {
            let denied = run(Tool::Regions);
            assert!(
                denied
                    .clone()
                    .scope(navigation_frame::<()>(
                        "codex",
                        "a",
                        || Ok(()),
                        || Err(state)
                    ))
                    .await
                    .is_err()
            );
            assert!(!denied.used());
        }
    }

    #[tokio::test]
    async fn creation_requires_its_own_live_ledger_entry() {
        let delivery = control_guard::Delivery::default();
        let run = run(Tool::Form);
        run.clone()
            .scope(delivery.scope(async {
                assert_eq!(creation("codex", 1).await, None);
                delivery.set_operation("b");
                assert_eq!(creation("codex", 1).await, None);
                delivery.set_operation("a");
                assert_eq!(run.observer().scope(creation("codex", 1)).await, None);
                assert_eq!(
                    control_guard::spawn_blocking_async(creation("codex", 1))
                        .await
                        .unwrap(),
                    Some(Tool::Form)
                );
                assert_eq!(creation("codex", 1).await, None);
            }))
            .await;
    }

    #[tokio::test(start_paused = true)]
    async fn only_a_live_project_creation_can_inspect_the_form_on_timeout() {
        struct Slow;
        #[async_trait::async_trait]
        impl Advisor for Slow {
            async fn choose(&self, _: Request) -> Result<Tool, &'static str> {
                std::future::pending().await
            }
        }
        let slow = || Run::new(Arc::new(Slow), "codex", "a", false);
        let delivery = control_guard::Delivery::default();
        delivery.set_operation("a");
        delivery
            .scope(async {
                assert_eq!(slow().scope(creation("codex", 1)).await, None);
                assert_eq!(
                    slow().observer().scope(project_creation("codex", 1)).await,
                    None
                );
                assert_eq!(
                    run(Tool::Verify).scope(project_creation("codex", 1)).await,
                    None
                );
                slow()
                    .scope(async {
                        assert_eq!(project_creation("codex", 1).await, Some(Tool::Form));
                        assert!(expanded());
                        assert_eq!(project_creation("codex", 1).await, None);
                    })
                    .await;
                let (result, ()) =
                    tokio::join!(slow().scope(project_creation("codex", 1)), async {
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        control_guard::delivery_attempt();
                    });
                assert_eq!(result, None);
            })
            .await;
    }

    #[tokio::test]
    async fn one_bound_turn_including_blocking_workers() {
        run(Tool::Form)
            .scope(async {
                assert_eq!(request("codex", "b", Stage::Question, 42).await, None);
                assert_eq!(request("claude", "a", Stage::Question, 42).await, None);
                assert_eq!(
                    control_guard::spawn_blocking_async(async {
                        request("codex", "a", Stage::Question, 42).await
                    })
                    .await
                    .unwrap(),
                    Some(Tool::Form)
                );
                assert!(expanded());
                assert_eq!(request("codex", "a", Stage::Question, 42).await, None);
            })
            .await;
        assert!(!expanded());
    }
    #[tokio::test]
    async fn ax_recovery_reaches_the_end_of_a_large_frame() {
        use crate::ax_engine::{
            capture::{Capture, Descent, replay},
            plan::capture_budget,
        };
        let mut nodes = vec![crate::desktop_chat::AxNode::default(); 4200];
        nodes[0].children = (1..nodes.len()).collect();
        for n in &mut nodes[1..] {
            n.parent = Some(0);
        }
        let source = Capture::recorded(
            crate::desktop_chat::AxTree {
                nodes,
                complete: true,
            },
            1,
        );
        let scan = || {
            replay(
                &source,
                0,
                capture_budget(Duration::from_secs(2)).0,
                2,
                |_, _| Descent::Enter,
            )
            .0
            .complete()
        };
        assert!(!scan());
        run(Tool::Regions)
            .scope(async {
                assert_eq!(
                    request("codex", "a", Stage::Frame, 4096).await,
                    Some(Tool::Regions)
                );
                assert!(scan());
            })
            .await;
        assert!(!scan());
    }
    #[tokio::test]
    async fn orca_terminal_only_allows_evidence() {
        let run = Run::new(Arc::new(Fake(Tool::Verify)), "orca-ide", "terminal", false);
        run.scope(async {
            assert_eq!(request("orca-ide", "terminal", Stage::Send, 0).await, None);
            assert_eq!(
                request("orca-ide", "terminal", Stage::Receipt, 0).await,
                Some(Tool::Verify)
            );
        })
        .await;
    }

    #[tokio::test]
    async fn unknown_delivery_can_only_verify() {
        control_guard::Delivery::default()
            .scope(async {
                control_guard::delivery_attempt();
                run(Tool::Verify)
                    .scope(async {
                        assert_eq!(request("codex", "a", Stage::Send, 0).await, None);
                        assert_eq!(
                            request("codex", "a", Stage::Receipt, 0).await,
                            Some(Tool::Verify)
                        );
                    })
                    .await;
                assert_eq!(
                    run(Tool::Refresh)
                        .scope(request("codex", "a", Stage::Receipt, 0))
                        .await,
                    None
                );
            })
            .await;
    }
    #[tokio::test]
    async fn background_and_revoked_tasks_cannot_take_over() {
        let task = run(Tool::Refresh).observer();
        assert_eq!(
            task.scope(request("codex", "a", Stage::Approval, 0)).await,
            None
        );
        assert_eq!(
            control_guard::scope(
                Arc::new(|| false),
                run(Tool::Refresh).scope(request("codex", "a", Stage::Send, 0))
            )
            .await,
            None
        );
    }
}
