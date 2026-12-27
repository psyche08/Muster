//! A single budget covers lookup, RPC, gateway processing, and backoff.
//! This loop can only issue translation requests, never a send or creation.
use super::*;
use muster_i18n::k::daemon_errors;
use tokio::time::{Instant, sleep, timeout_at};
use tokio_util::sync::DropGuard;

const BUDGET: Duration = Duration::from_secs(600);

/// Dropping the owning draft or session cancels even an outstanding call.
/// A growing reply may finish its first snapshot, but needs no stale retries.
#[derive(Default)]
pub(super) struct Control {
    pub owner: CancellationToken,
    pub stale: CancellationToken,
}

impl Control {
    pub fn guard(&self) -> DropGuard {
        self.owner.clone().drop_guard()
    }
}

fn transient(error: &Error) -> bool {
    match error {
        Error::Unavailable(_) => true, // transport or connection setup
        Error::Rpc(text) => text.named.as_ref().is_some_and(|name| {
            name.key == daemon_errors::GATEWAY_FAILED.name()
                || name.key == daemon_errors::GATEWAY_STATUS.name()
                    && matches!(
                        name.args.get("status").and_then(|s| s.parse::<u16>().ok()),
                        Some(408 | 429 | 500..=599)
                    )
        }),
        _ => false,
    }
}

// A phone often reconnects while the host route is still coming up.
// A failed availability probe otherwise disables all translation until reopen.
pub(super) async fn probe<F, Fut>(request: LlmRequest, mut attempt: F) -> ResultReply
where
    F: FnMut(LlmRequest) -> Fut,
    Fut: Future<Output = ResultReply>,
{
    for seconds in [2, 4] {
        match attempt(request.clone()).await {
            Err(e) if transient(&e) => sleep(Duration::from_secs(seconds)).await,
            result => return result,
        }
    }
    attempt(request).await
}

pub(super) async fn run<F, Fut>(
    control: Control,
    mut request: LlmRequest,
    mut attempt: F,
) -> ResultReply
where
    F: FnMut(LlmRequest) -> Fut,
    Fut: Future<Output = ResultReply>,
{
    let deadline = Instant::now() + BUDGET;
    let draft = match request.action() {
        Action::TranslateDraft => true,
        Action::TranslateToChinese => false,
        _ => return Err(unexpected()),
    };
    let original = std::mem::take(&mut request.text);
    use sha2::Digest;
    request.source_digest = sha2::Sha256::digest(original.as_bytes()).to_vec();
    request.text = prose::masked(&original, draft);
    if request.text.is_empty() {
        return Err(unexpected());
    }
    for pair in &mut request.context {
        pair.source = prose::masked(&pair.source, !pair.english.is_empty());
        pair.english = prose::masked(&pair.english, false);
        pair.chinese = prose::masked(&pair.chinese, true);
    }
    let mut delay = Duration::from_secs(2);
    let mut retrying = false;
    let work = async {
        loop {
            let result = tokio::select! {
                biased;
                _ = control.stale.cancelled(), if retrying => return Err(unexpected()),
                reply = attempt(request.clone()) => reply,
            };
            match result {
                Ok(mut reply) => {
                    if let Some(text) = prose::restore(&original, &reply.text, draft)
                        && !text.trim().is_empty()
                        && (!draft || text.trim() != original.trim())
                    {
                        reply.text = text;
                        return Ok(reply);
                    }
                    // Never loop on a cached reply with missing placeholders.
                    request.refresh_translation = true;
                }
                Err(e) if !transient(&e) => return Err(e),
                Err(_) => {}
            }
            tokio::select! {
                _ = control.stale.cancelled() => return Err(unexpected()),
                _ = sleep(delay) => {}
            }
            delay = (delay * 2).min(Duration::from_secs(60));
            retrying = true;
        }
    };
    tokio::select! {
        biased;
        _ = control.owner.cancelled() => Err(unexpected()),
        result = timeout_at(deadline, work) => result.unwrap_or_else(|_| {
            Err(Error::Unavailable(muster_agent::display!(voice::TRANSLATION_TIMEOUT)))
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use muster_agent::display;
    use std::future::{pending, ready};

    fn output() -> LlmRequest {
        LlmRequest {
            action: Action::TranslateToChinese as i32,
            text: "Check `pwd`.".into(),
            ..Default::default()
        }
    }

    fn reply(text: &str) -> ResultReply {
        Ok(LlmReply {
            text: text.into(),
            ..Default::default()
        })
    }

    #[tokio::test(start_paused = true)]
    async fn availability_recovers_after_a_temporary_mobile_connection_failure() {
        let mut calls = 0;
        let request = LlmRequest {
            action: Action::Services as i32,
            ..Default::default()
        };
        let result = probe(request, |r| {
            assert_eq!(r.action(), Action::Services);
            calls += 1;
            ready(if calls == 1 {
                Err(Error::Unavailable("offline".into()))
            } else {
                Ok(LlmReply::default())
            })
        })
        .await;
        assert!(result.is_ok());
        assert_eq!(calls, 2);
    }

    #[tokio::test(start_paused = true)]
    async fn only_foreign_sentences_reach_the_gateway_in_a_long_mixed_reply() {
        let source = (0..500)
            .map(|i| format!("已在 macOS 上验证 Muster 的 API 和 `step_{i}`。Check {i}.\r\n"))
            .collect::<String>();
        assert!(source.len() > 32 * 1024);
        let result = run(
            Control::default(),
            LlmRequest {
                text: source.clone(),
                ..output()
            },
            |request| {
                assert!(
                    request
                        .text
                        .lines()
                        .eq((0..500).map(|i| format!("Check {i}.")))
                );
                ready(reply(&request.text.replace("Check", "检查")))
            },
        )
        .await
        .unwrap();
        assert_eq!(result.text, source.replace("Check", "检查"));
    }

    #[tokio::test(start_paused = true)]
    async fn temporary_failure_and_missing_literal_retry_then_restore_the_original() {
        let mut count = 0;
        let start = Instant::now();
        let result = run(Control::default(), output(), |request| {
            count += 1;
            assert_eq!(request.text, "Check MUSTER_LITERAL_0.");
            assert_eq!(request.refresh_translation, count == 3);
            ready(match count {
                1 => Err(Error::Rpc(display!(
                    daemon_errors::GATEWAY_STATUS,
                    status = 429
                ))),
                2 => reply("检查。"),
                _ => reply("检查 MUSTER_LITERAL_0。"),
            })
        })
        .await
        .unwrap();
        assert_eq!(result.text, "检查 `pwd`。");
        assert_eq!(count, 3);
        assert_eq!(start.elapsed(), Duration::from_secs(6));
    }

    #[tokio::test(start_paused = true)]
    async fn explicit_errors_end_the_wait_even_after_a_transient_failure() {
        for error in [
            Error::Rpc(display!(daemon_errors::GATEWAY_STATUS, status = 401)),
            Error::Unauthorized("denied".into()),
            Error::Rpc(display!(daemon_errors::GATEWAY_CHANGED)),
            Error::Rpc(display!(daemon_errors::TRANSLATION_UNVERIFIED)),
            Error::Invalid(display!(daemon_errors::TRANSLATION_REJECTED)),
        ] {
            let expected = error.shown();
            let mut attempts = [
                Err(Error::Rpc(display!(daemon_errors::GATEWAY_FAILED))),
                Err(error),
            ]
            .into_iter();
            let start = Instant::now();
            let result = run(Control::default(), output(), |_| {
                ready(attempts.next().unwrap())
            })
            .await;
            assert_eq!(result.unwrap_err().shown(), expected);
            assert_eq!(start.elapsed(), Duration::from_secs(2));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn one_deadline_covers_backoff_connection_and_a_hung_draft() {
        for hung in [false, true] {
            let start = Instant::now();
            let mut count = 0;
            let request = LlmRequest {
                action: Action::TranslateDraft as i32,
                text: "检查模块".into(),
                ..Default::default()
            };
            let result = run(Control::default(), request, |_| {
                count += 1;
                let current = count;
                async move {
                    if hung && current > 1 {
                        pending::<()>().await;
                    }
                    Err(Error::Unavailable("connection closed".into()))
                }
            })
            .await;
            assert_eq!(result.unwrap_err().shown(), t!(voice::TRANSLATION_TIMEOUT));
            assert_eq!(start.elapsed(), Duration::from_secs(600));
            assert_eq!(count, if hung { 2 } else { 14 });
        }
    }

    #[tokio::test(start_paused = true)]
    async fn cancellation_stops_backoff_and_hung_calls() {
        let control = Control::default();
        let guard = control.guard();
        let stale = control.stale.clone();
        let start = Instant::now();
        let task = tokio::spawn(run(control, output(), |_| async { pending().await }));
        tokio::task::yield_now().await;
        drop(guard);
        assert!(task.await.unwrap().is_err());
        assert_eq!(start.elapsed(), Duration::ZERO);
        assert!(!stale.is_cancelled());

        let control = Control::default();
        let stale = control.stale.clone();
        let mut count = 0;
        let result = run(control, output(), |_| {
            count += 1;
            stale.cancel();
            ready(Err(Error::Unavailable("offline".into())))
        })
        .await;
        assert!(result.is_err());
        assert_eq!(count, 1);
        assert_eq!(start.elapsed(), Duration::ZERO);
    }
}
