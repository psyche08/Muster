//! A question to the OS that may never return, asked off the caller's thread
//! (ADR 0388). A macOS Apple Events permission check waits on the target app,
//! and one app that stopped answering once froze every daemon worker that
//! asked. A [`Probe`] asks on its own thread, at most one at a time, keeps the
//! latest answer, and makes its callers wait only as long as they choose.
use std::{
    sync::{Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};

/// How long a caller that has never had an answer waits for the first one.
/// The question normally takes milliseconds, so the first reader sees the
/// real answer instead of a placeholder.
pub const FIRST_WAIT: Duration = Duration::from_millis(100);
/// How long a question may stay unanswered before one WARN line says so.
const STUCK: Duration = Duration::from_secs(10);

pub struct Probe {
    /// Named in the WARN line: what is asked, never an answer's content.
    name: &'static str,
    ask: fn() -> &'static str,
    state: Mutex<State>,
    answered: Condvar,
}

struct State {
    /// The latest answer and when its question was asked.
    answer: Option<(&'static str, Instant)>,
    /// When the question still being asked started.
    asking: Option<Instant>,
    /// A caller has already waited [`FIRST_WAIT`] in vain.
    waited: bool,
    /// The question still being asked was reported stuck.
    warned: bool,
}

impl Probe {
    pub const fn new(name: &'static str, ask: fn() -> &'static str) -> Self {
        Self {
            name,
            ask,
            state: Mutex::new(State {
                answer: None,
                asking: None,
                waited: false,
                warned: false,
            }),
            answered: Condvar::new(),
        }
    }

    /// The latest answer, without waiting, except once for the first answer
    /// (at most [`FIRST_WAIT`]). Asks again in the background when the answer
    /// is older than `max_age` and no question is being asked. `None` until a
    /// question has been answered.
    pub fn latest(&'static self, max_age: Duration) -> Option<&'static str> {
        let mut state = self.state.lock().unwrap();
        let stale = state
            .answer
            .is_none_or(|(_, asked)| asked.elapsed() >= max_age);
        if stale {
            self.start(&mut state);
        }
        if state.answer.is_none() && !state.waited {
            let deadline = Instant::now() + FIRST_WAIT;
            while state.answer.is_none() {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                state = self.answered.wait_timeout(state, left).unwrap().0;
            }
            state.waited = true;
        }
        self.warn_if_stuck(&mut state);
        state.answer.map(|(answer, _)| answer)
    }

    /// An answer to a question asked no earlier than `max_age` ago, or to the
    /// one being asked now, waiting at most `wait` for it. Asks when neither
    /// exists. `None` when no such answer came in time. Blocks the calling
    /// thread, so an async caller runs it on a blocking thread.
    pub fn fresh(&'static self, max_age: Duration, wait: Duration) -> Option<&'static str> {
        let now = Instant::now();
        let deadline = now + wait;
        let mut state = self.state.lock().unwrap();
        let oldest = now.checked_sub(max_age).unwrap_or(now);
        let since = state.asking.map_or(oldest, |asking| asking.min(oldest));
        loop {
            if let Some((answer, asked)) = state.answer
                && asked >= since
            {
                return Some(answer);
            }
            self.start(&mut state);
            self.warn_if_stuck(&mut state);
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            state = self.answered.wait_timeout(state, left).unwrap().0;
        }
    }

    /// Starts a question unless one is being asked.
    fn start(&'static self, state: &mut State) {
        if state.asking.is_some() {
            return;
        }
        let asked = Instant::now();
        let spawned = thread::Builder::new()
            .name("muster-probe".into())
            .spawn(move || {
                let answer = (self.ask)();
                let mut state = self.state.lock().unwrap();
                if state.warned {
                    log::warn!(
                        "{} answered after {} s",
                        self.name,
                        asked.elapsed().as_secs()
                    );
                }
                state.answer = Some((answer, asked));
                state.asking = None;
                state.warned = false;
                drop(state);
                self.answered.notify_all();
            });
        if spawned.is_ok() {
            state.asking = Some(asked);
        }
    }

    fn warn_if_stuck(&self, state: &mut State) {
        if let Some(asking) = state.asking
            && !state.warned
            && asking.elapsed() >= STUCK
        {
            state.warned = true;
            log::warn!(
                "{} has not answered for {} s; reporting the last answer or unavailable",
                self.name,
                asking.elapsed().as_secs()
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};

    /// A question that answers at once, counting how often it was asked.
    static QUICK_ASKED: AtomicUsize = AtomicUsize::new(0);
    fn quick() -> &'static str {
        QUICK_ASKED.fetch_add(1, SeqCst);
        "granted"
    }
    static QUICK: Probe = Probe::new("quick", quick);

    #[test]
    fn an_answer_is_kept_until_it_is_older_than_the_limit() {
        assert_eq!(QUICK.latest(Duration::from_secs(60)), Some("granted"));
        let asked = QUICK_ASKED.load(SeqCst);
        for _ in 0..10 {
            assert_eq!(QUICK.latest(Duration::from_secs(60)), Some("granted"));
        }
        assert_eq!(QUICK_ASKED.load(SeqCst), asked);
        assert_eq!(
            QUICK.fresh(Duration::ZERO, Duration::from_secs(5)),
            Some("granted")
        );
        assert_eq!(QUICK_ASKED.load(SeqCst), asked + 1);
    }

    /// A question that does not answer until released.
    static HUNG_ASKED: AtomicUsize = AtomicUsize::new(0);
    static HUNG_RELEASE: AtomicBool = AtomicBool::new(false);
    fn hung() -> &'static str {
        HUNG_ASKED.fetch_add(1, SeqCst);
        while !HUNG_RELEASE.load(SeqCst) {
            thread::sleep(Duration::from_millis(5));
        }
        "granted"
    }
    static HUNG: Probe = Probe::new("hung", hung);

    #[test]
    fn a_question_that_never_answers_blocks_no_caller_and_is_asked_once() {
        assert_eq!(HUNG.latest(Duration::ZERO), None);
        // Only the first reader waits; the rest return without waiting.
        assert!(HUNG.state.lock().unwrap().waited);
        let readers: Vec<_> = (0..64)
            .map(|_| {
                thread::spawn(|| {
                    let started = Instant::now();
                    let answer = HUNG.latest(Duration::ZERO);
                    (answer, started.elapsed())
                })
            })
            .collect();
        for reader in readers {
            let (answer, took) = reader.join().unwrap();
            assert_eq!(answer, None);
            assert!(took < Duration::from_secs(2), "a reader waited {took:?}");
        }
        let started = Instant::now();
        assert_eq!(HUNG.fresh(Duration::ZERO, Duration::from_millis(200)), None);
        assert!(started.elapsed() < Duration::from_secs(1));
        assert_eq!(HUNG_ASKED.load(SeqCst), 1);
        // Once it answers, readers see it, and a waiting caller gets it.
        let waiter = thread::spawn(|| HUNG.fresh(Duration::ZERO, Duration::from_secs(5)));
        thread::sleep(Duration::from_millis(50));
        HUNG_RELEASE.store(true, SeqCst);
        assert_eq!(waiter.join().unwrap(), Some("granted"));
        assert_eq!(HUNG.latest(Duration::from_secs(60)), Some("granted"));
        assert_eq!(HUNG_ASKED.load(SeqCst), 1);
    }

    static STALL_RELEASE: AtomicBool = AtomicBool::new(false);
    fn stall() -> &'static str {
        while !STALL_RELEASE.load(SeqCst) {
            thread::sleep(Duration::from_millis(5));
        }
        "missing"
    }
    static STALL: Probe = Probe::new("stall", stall);

    /// The failure this guards against: every worker of a small runtime
    /// reading a question that never answers. A timer on the same runtime
    /// must still fire.
    #[test]
    fn a_runtime_whose_workers_read_a_hung_question_keeps_running() {
        let (done, finished) = std::sync::mpsc::channel();
        // A stalled runtime would never return, so it runs on a thread this
        // test can give up on.
        thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_time()
                .build()
                .unwrap();
            let answers = runtime.block_on(async {
                let readers: Vec<_> = (0..32)
                    .map(|_| tokio::spawn(async { STALL.latest(Duration::ZERO) }))
                    .collect();
                // Every reader has run once both workers took timer work.
                tokio::time::sleep(Duration::from_millis(20)).await;
                let mut answers = Vec::new();
                for reader in readers {
                    answers.push(reader.await.unwrap());
                }
                answers
            });
            let _ = done.send(answers);
        });
        let answers = finished
            .recv_timeout(Duration::from_secs(10))
            .expect("the runtime stalled");
        assert!(answers.iter().all(Option::is_none));
        STALL_RELEASE.store(true, SeqCst);
    }
}
