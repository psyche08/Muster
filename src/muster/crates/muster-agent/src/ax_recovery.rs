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
    Creation,
    ProjectCreation,
    Composer,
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
            Self::Receipt => &[Verify],
            Self::Question | Self::Creation | Self::ProjectCreation => &[Form, Refresh],
            Self::Frame | Self::Observation | Self::Navigation => &[Regions, Refresh],
            Self::Composer | Self::Send | Self::Stop | Self::Approval => &[Refresh, Regions],
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Request {
    pub provider: &'static str,
    pub stage: Stage,
    pub nodes: usize,
    pub background: bool,
}

#[async_trait::async_trait]
pub trait Advisor: Send + Sync {
    async fn choose(&self, request: Request) -> Result<Tool, &'static str>;
}

/// An operation's scope follows its blocking AX workers. No retained
/// controller can reuse the operation's turn for a later write.
pub struct Run {
    advisor: Arc<dyn Advisor>,
    provider: &'static str,
    session: String,
    background: bool,
    used: AtomicBool,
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
        Arc::new(Self {
            advisor,
            provider,
            session: session.to_owned(),
            background,
            used: false.into(),
            expanded: false.into(),
        })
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
        self.used.load(Ordering::Acquire)
    }
}

/// Creation has no session yet. Only the ledger entry that owns the
/// current delivery may ask for help with its pinned form.
pub async fn creation(provider: &str, nodes: usize) -> Option<Tool> {
    let operation = control_guard::current_operation()?;
    request(provider, &operation, Stage::Creation, nodes).await
}

/// A registered Codex project can be re-inspected on a slow advisor.
/// This never applies to a generic picker or a draft.
pub async fn project_creation(provider: &str, nodes: usize) -> Option<Tool> {
    let operation = control_guard::current_operation()?;
    request(provider, &operation, Stage::ProjectCreation, nodes).await
}

/// Recover a missing window before a navigation has any surface to verify.
/// A transient empty tree can outlive the first renderer wake-up. Retry
/// metadata only, with one advisor turn and the original input fence.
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
    for attempt in 0..=6 {
        if !matches!(
            state,
            NoWindows | OnOtherSpace | WindowsUnreadable(_) | Ready
        ) {
            break;
        }
        check()?;
        if attempt == 0 {
            if request(provider, session, Stage::Frame, 0).await.is_none() {
                break;
            }
        } else {
            tokio::time::sleep(Duration::from_millis(150)).await;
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
    let bound = || !creating || control_guard::current_operation().as_deref() == Some(session);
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
    if run.used.swap(true, Ordering::AcqRel) {
        return Err("already_attempted");
    }
    let request = Request {
        provider: run.provider,
        stage,
        nodes,
        background: run.background,
    };
    let budget = if creating {
        Duration::from_secs(4)
    } else {
        Duration::from_secs(10)
    };
    let decision = tokio::time::timeout(budget, run.advisor.choose(request)).await;
    if !bound() || !admitted() {
        return Err("stale_or_invalid");
    }
    let tool = match decision {
        Ok(result) => result?,
        Err(_) if stage == Stage::ProjectCreation => {
            // Only our own deadline elapsed. An explicit Stop or an
            // advisor error above cannot authorize another inspection.
            log::info!(
                "ax_recovery provider=codex stage=ProjectCreation advisor_timeout=true fallback=Form"
            );
            Tool::Form
        }
        Err(_) => return Err("timeout"),
    };
    if !stage.tools().contains(&tool) {
        return Err("stale_or_invalid");
    }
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
