//! End process (ADR 0008): ends the idle process serving one catalog row or
//! the open chat. The host decides whether End would act
//! (`AgentSession.process_endable`) and re-checks it before it signals;
//! the client only projects that, sends the row key its confirmation
//! captured when it opened (ADR 0019), and says what the host answered.
use super::*;
use crate::daemon_text::Shown;
use muster_i18n::t;

/// The `op_request` name of an End; its answer comes back as `OpDone`.
pub(super) const WHAT: &str = "end_process";

/// Ends the process of the row `a.row_key`, one End per row at a time.
pub(super) fn intent(state: &mut State, ctx: &Ctx, a: app::AgentEndProcess) {
    let Some(session) = state
        .agents
        .sessions
        .iter()
        .chain(state.agents_search_sessions.iter())
        .find(|s| crate::catalog::row_key(s) == a.row_key)
    else {
        state.toast(t!(sessions::REFRESH_BEFORE_ORGANIZING), true);
        return;
    };
    // A second confirmation while the first End is out, or a row that is
    // no longer offered (a turn started, the host went offline): the row
    // already shows why, and the host would refuse it anyway.
    if state.agent_ending.contains(&a.row_key) || !crate::catalog::can_end_process(state, session) {
        return;
    }
    let (device, id) = (session.device_id.clone(), session.id.clone());
    state.agent_ending.insert(a.row_key.clone());
    let op_id = state.op_id();
    op_request_from(
        state,
        ctx,
        WHAT,
        device,
        Req::AgentEndProcess(v1::AgentEndProcessRequest {
            op_id,
            session: id.clone(),
        }),
        Some((id, a.row_key)),
    );
}

/// The host's answer to the End of row `key`: the row may be ended again,
/// a toast says what happened, and the catalog reloads to show the row's
/// state now.
pub(super) fn ended(
    state: &mut State,
    ctx: &Ctx,
    key: String,
    result: Result<v1::OpResult, Error>,
) {
    use v1::op_result::Status;
    state.agent_ending.remove(&key);
    match result {
        Ok(r)
            if matches!(
                Status::try_from(r.status),
                Ok(Status::Applied | Status::Duplicate)
            ) =>
        {
            state.toast(
                if r.result_id == "not_running" {
                    t!(sessions::NOTHING_WAS_RUNNING)
                } else {
                    t!(sessions::PROCESS_ENDED)
                },
                false,
            )
        }
        // Refused, or a worker that did not exit in time (UNKNOWN): the
        // host's own words, already in the display language.
        Ok(r) if !r.message.is_empty() => state.toast(r.message, true),
        Ok(_) => state.toast(
            t!(
                operations::OUTCOME_UNKNOWN,
                what = t!(sessions::END_PROCESS)
            ),
            true,
        ),
        Err(error) => state.toast(error.shown(), true),
    }
    super::agents::load_catalog(state, ctx);
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROW: &str = "codex-cli:00:01";

    fn listed() -> v1::AgentSession {
        v1::AgentSession {
            id: ROW.into(),
            provider: "codex-cli".into(),
            mode: "cli".into(),
            device_id: "local".into(),
            state: "idle".into(),
            process_state: "running".into(),
            process_endable: true,
            muster_archivable: true,
            ..Default::default()
        }
    }

    fn key() -> String {
        crate::catalog::row_key(&listed())
    }

    fn toasts(state: &State) -> Vec<(String, bool)> {
        state
            .toasts
            .iter()
            .map(|t| (t.text.clone(), t.error))
            .collect()
    }

    /// A fixture daemon that records every End and answers each with the
    /// next queued reply.
    struct Host {
        ends: std::sync::Mutex<Vec<v1::AgentEndProcessRequest>>,
        replies: std::sync::Mutex<Vec<Resp>>,
    }
    impl muster_rpc::Handler for Host {
        fn call(
            &self,
            _: muster_rpc::Context,
            request: Req,
            _: muster_rpc::EventSink,
        ) -> muster_rpc::HandlerFuture<'_> {
            Box::pin(async move {
                match request {
                    Req::AgentEndProcess(r) => {
                        self.ends.lock().unwrap().push(r);
                        self.replies.lock().unwrap().remove(0)
                    }
                    _ => Resp::Ack(v1::Ack {}),
                }
            })
        }
    }

    struct QuietShell;
    impl crate::Shell for QuietShell {
        fn on_view(&self, _: &[u8]) {}
        fn on_effect(&self, _: u64, _: &[u8]) {}
        fn hw_public_key(&self) -> Option<Vec<u8>> {
            None
        }
        fn hw_sign(&self, _: &[u8]) -> Option<Vec<u8>> {
            None
        }
    }

    struct Fixture {
        _dir: tempfile::TempDir,
        host: Arc<Host>,
        ctx: Ctx,
        rx: mpsc::UnboundedReceiver<Loop>,
        accept: tokio::task::JoinHandle<()>,
    }

    /// This device's daemon, served by [`Host`] over a local socket.
    async fn fixture(replies: Vec<Resp>) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("fixture.sock");
        let listener = muster_local::Listener::bind(&socket).unwrap();
        let host = Arc::new(Host {
            ends: Default::default(),
            replies: std::sync::Mutex::new(replies),
        });
        let handler = host.clone();
        let accept = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(muster_rpc::serve(
                    stream,
                    muster_rpc::Principal::Local,
                    handler.clone(),
                ));
            }
        });
        let shell = Arc::new(QuietShell);
        let backend = Arc::new(
            crate::backend::Backend::connect(
                &crate::AppConfig {
                    dir: dir.path().into(),
                    mode: crate::Mode::Socket { path: socket },
                    allow_loopback: true,
                },
                shell.clone(),
            )
            .await
            .unwrap(),
        );
        let (tx, rx) = mpsc::unbounded_channel();
        let ctx = Ctx {
            shell,
            backend,
            tx,
            cache: Arc::new(crate::cache::Cache::new(dir.path().join("cache"))),
        };
        Fixture {
            _dir: dir,
            host,
            ctx,
            rx,
            accept,
        }
    }

    /// The End's answer, past anything else the reducer started.
    async fn answer(rx: &mut mpsc::UnboundedReceiver<Loop>) -> Msg {
        loop {
            let Loop::Msg(message) = tokio::time::timeout(Duration::from_secs(5), rx.recv())
                .await
                .expect("an answer")
                .expect("the loop is open")
            else {
                continue;
            };
            if matches!(*message, Msg::OpDone { what: WHAT, .. }) {
                return *message;
            }
        }
    }

    fn applied(result_id: &str) -> Resp {
        Resp::OpResult(v1::OpResult {
            status: v1::op_result::Status::Applied as i32,
            result_id: result_id.into(),
            ..Default::default()
        })
    }

    fn with_row() -> State {
        let mut state = State::new(false, Some("local".into()));
        state.agents.sessions = vec![listed()];
        state
    }

    #[tokio::test]
    async fn end_sends_one_request_with_an_operation_id_and_says_what_happened() {
        let mut f = fixture(vec![applied("stopped"), applied("not_running")]).await;
        let mut state = with_row();
        for expected in [
            t!(sessions::PROCESS_ENDED),
            t!(sessions::NOTHING_WAS_RUNNING),
        ] {
            // Each answer reloads the catalog, which drops rows of hosts
            // this fixture's state does not know.
            state.agents.sessions = vec![listed()];
            intent(&mut state, &f.ctx, app::AgentEndProcess { row_key: key() });
            assert!(state.agent_ending.contains(&key()));
            // While it is out, the row offers End no more, and a second
            // confirmation sends nothing.
            let rows = crate::catalog::project(&state, &state.agents.sessions);
            let row = rows.iter().flat_map(|g| &g.rows).find(|r| r.key == key());
            assert!(!row.unwrap().can_end_process);
            intent(&mut state, &f.ctx, app::AgentEndProcess { row_key: key() });
            let message = answer(&mut f.rx).await;
            msg(&mut state, &f.ctx, message);
            assert!(state.agent_ending.is_empty());
            assert_eq!(toasts(&state).last(), Some(&(expected, false)));
        }
        let ends = f.host.ends.lock().unwrap().clone();
        assert_eq!(ends.len(), 2, "one End per confirmation");
        for end in &ends {
            assert_eq!(end.session, ROW);
            assert!(!end.op_id.is_empty());
        }
        assert_ne!(ends[0].op_id, ends[1].op_id, "every End is a new operation");
        f.accept.abort();
    }

    #[tokio::test]
    async fn a_refusal_or_an_unknown_outcome_shows_the_hosts_words() {
        let refused = Resp::OpResult(v1::OpResult {
            status: v1::op_result::Status::Rejected as i32,
            message: "Stop the current turn or answer its prompt first".into(),
            ..Default::default()
        });
        let unknown = Resp::OpResult(v1::OpResult {
            status: v1::op_result::Status::Unknown as i32,
            ..Default::default()
        });
        let mut f = fixture(vec![refused, unknown]).await;
        let mut state = with_row();
        for expected in [
            "Stop the current turn or answer its prompt first".to_string(),
            t!(
                operations::OUTCOME_UNKNOWN,
                what = t!(sessions::END_PROCESS)
            ),
        ] {
            state.agents.sessions = vec![listed()];
            intent(&mut state, &f.ctx, app::AgentEndProcess { row_key: key() });
            let message = answer(&mut f.rx).await;
            msg(&mut state, &f.ctx, message);
            assert!(state.agent_ending.is_empty(), "the row may be ended again");
            assert_eq!(toasts(&state).last(), Some(&(expected, true)));
        }
        f.accept.abort();
    }

    #[tokio::test]
    async fn an_error_is_shown_and_the_row_is_offered_again() {
        let f = fixture(Vec::new()).await;
        let mut state = with_row();
        state.agent_ending.insert(key());
        let error = || Error::Unavailable("This session has no process Muster can end".into());
        ended(&mut state, &f.ctx, key(), Err(error()));
        assert!(state.agent_ending.is_empty());
        assert_eq!(toasts(&state), [(error().shown(), true)]);
        f.accept.abort();
    }

    #[tokio::test]
    async fn a_row_missing_or_no_longer_offered_sends_nothing() {
        let f = fixture(Vec::new()).await;
        // Missing: the catalog changed since the confirmation opened.
        let mut state = State::new(false, Some("local".into()));
        intent(&mut state, &f.ctx, app::AgentEndProcess { row_key: key() });
        assert_eq!(
            toasts(&state),
            [(t!(sessions::REFRESH_BEFORE_ORGANIZING), true)]
        );
        assert!(state.agent_ending.is_empty());
        // Listed, but a turn started, or the host no longer offers End.
        for change in [
            (|s: &mut v1::AgentSession| s.state = "running".into()) as fn(&mut v1::AgentSession),
            |s| s.state = "waiting_approval".into(),
            |s| s.process_endable = false,
            |s| s.read_only = true,
            |s| s.archived = true,
        ] {
            let mut state = with_row();
            change(&mut state.agents.sessions[0]);
            intent(&mut state, &f.ctx, app::AgentEndProcess { row_key: key() });
            assert!(state.agent_ending.is_empty());
            assert!(state.toasts.is_empty());
        }
        assert!(f.host.ends.lock().unwrap().is_empty());
        f.accept.abort();
    }
}
