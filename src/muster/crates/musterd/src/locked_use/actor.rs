//! The owner task: one console lease from challenge to relock, driven by
//! commands and a 50 ms tick. A lease runs one operation (and its provider
//! queue), keeps a terminal session open while its requester renews it, or
//! runs this Mac's own unattended `/compact` (ADR 0004) or one operation its
//! task scheduler grant reserved (ADR 0004).

use super::*;

// This binding exists only while the admitted actor worker is being polled.
// The display cover toggle and unrelated tasks cannot manufacture it.
tokio::task_local! { static COVERED_NAVIGATION: (); }

fn covered_worker<F>(
    check: Arc<dyn Fn() -> bool + Send + Sync>,
    operation: F,
) -> tokio::task::JoinHandle<F::Output>
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    muster_agent::control_guard::spawn_blocking_async(muster_agent::control_guard::scope(
        check,
        COVERED_NAVIGATION.scope((), operation),
    ))
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn navigation_is_covered() -> Result<bool, muster_agent::Error> {
    if COVERED_NAVIGATION.try_with(|_| ()).is_err() {
        return Ok(false);
    }
    muster_agent::control_guard::check()?;
    Ok(true)
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn run(
    owner: Arc<Owner>,
    weak: Weak<Daemon>,
    os: Arc<dyn LockedUseOs>,
    mut gate: Gate,
    started: Instant,
    challenge: Challenge,
    peer: DeviceId,
    request: Option<Req>,
    digest: [u8; 32],
    mut rx: mpsc::Receiver<Command>,
    mut desktop_turn: Option<Arc<tokio::sync::OwnedMutexGuard<()>>>,
    _write: OwnedRwLockWriteGuard<()>,
    work: muster_agent::control_guard::WorkQueue,
    provider: Option<String>,
    terminal: Option<TerminalLease>,
    local: Option<LocalJob>,
) {
    // A member's lease kept as the standing unlock becomes one (ADR 0004).
    let mut manual = gate.is_device();
    // Set once a member's lease is kept as the standing unlock: that
    // member's request has ended, and its withdrawal no longer ends the
    // lease (ADR 0004).
    let mut kept_standing = false;
    // A Remote viewer or a desktop update asked to end the standing unlock
    // (ADR 0016, ADR 0021): accept no new operation, and relock once the ones
    // in flight have finished.
    let mut ending_standing = false;
    let mut last_maintenance = Instant::now();
    let close_terminal = || {
        if let Some((_, _, active)) = owner
            .current
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|c| c.manual.as_ref())
        {
            active.store(false, std::sync::atomic::Ordering::SeqCst);
        }
        if let Some(t) = &terminal {
            t.live.store(false, std::sync::atomic::Ordering::SeqCst);
        }
    };
    // Terminal reads and writes hold this barrier; the cover outlasts them.
    let terminal_busy = || {
        terminal
            .as_ref()
            .is_some_and(|t| t.io.clone().try_write_owned().is_err())
    };
    let mut guard: Option<Box<dyn ConsoleGuard>> = None;
    // The monitors helper stays stopped from before the watchdog starts until
    // this transaction ends (desk-and-displays §7.4, ADR 0017).
    let mut monitors_hold = None;
    let mut pending: Option<Reply> = None;
    let mut cancel = CancellationToken::new();
    let mut unlock_started = false;
    let mut unlock: Option<UnlockJob> = None;
    let mut action: Option<tokio::task::JoinHandle<Result<Resp, Error>>> = None;
    let mut action_delivery: Option<muster_agent::control_guard::Delivery> = None;
    // Operations stopped mid-flight. Their result is decided only after the OS
    // work drains, when no late press can still change it.
    let mut stopped: Vec<Stopped> = Vec::new();
    let mut outcome: Option<Result<Resp, Error>> = None;
    let mut action_finished = false;
    let mut release_pending = false;
    // This transaction asked the OS to lock; its cover then waits for the
    // lock screen before it comes off (ADR 0004).
    let mut relocked = false;
    let mut lock_screen = LockScreenWait::default();
    let mut queue = std::collections::VecDeque::<Queued>::new();
    let mut completed: Vec<(Reply, Result<Resp, Error>)> = Vec::new();
    let mut action_reply: Option<Reply> = None;
    let mut action_cancel: Option<CancellationToken> = None;
    let mut accepted = 1usize;
    let live = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut interval = tokio::time::interval(Duration::from_millis(50));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_pulse = Instant::now();
    // Content-free evidence for a cover or watchdog stop: the newest watchdog
    // status age, the owner's OS sampling time and its pulse gap.
    let mut guard_evidence: Option<(Option<Duration>, bool, bool, Duration, Duration)> = None;
    loop {
        let Some(daemon) = weak.upgrade() else {
            live.store(false, std::sync::atomic::Ordering::SeqCst);
            close_terminal();
            stop_unlock(&mut unlock).await;
            if let Some(job) = action.take() {
                job.abort();
                let _ = job.await;
            }
            if let Some(g) = guard.as_mut() {
                owner.record_relock();
                g.lock();
                if os.observe().console == Some(challenge.console()) {
                    owner.record_relock();
                    os.lock();
                }
            }
            *owner.current.lock().unwrap() = None;
            return;
        };
        let command = tokio::select! {
            _ = interval.tick() => None,
            command = rx.recv() => command,
        };
        if unlock.as_ref().is_some_and(|job| job.is_finished()) {
            let result = unlock.take().unwrap().finish().await;
            if let Err(error) = result {
                log::warn!("Locked Use OS authorization: {error}");
                outcome.get_or_insert_with(|| Err(Error::Unavailable(error.into())));
                gate.stop(StopReason::ObservationLost, Instant::now());
            }
        }
        let sampling = Instant::now();
        let mut o = observation(&*os, None, !cancel.is_cancelled());
        let sampled_in = sampling.elapsed();
        if sampling.elapsed() > Duration::from_millis(100) {
            log::warn!(
                "Locked Use OS observation delayed {} ms phase={:?}",
                sampling.elapsed().as_millis(),
                gate.phase()
            );
        }
        if let Some(g) = guard.as_mut() {
            let gap = last_pulse.elapsed();
            if gap > Duration::from_millis(200) {
                log::warn!(
                    "Locked Use owner: pulse delayed {} ms phase={:?}",
                    gap.as_millis(),
                    gate.phase()
                );
            }
            last_pulse = Instant::now();
            let s = g.pulse();
            guard_evidence = Some((s.status_age, s.covered, s.alive, sampled_in, gap));
            if let Some(sample) = s.observed_unlock {
                let witness = Observation {
                    at: sample.at,
                    screen: sample.screen,
                    console: sample.console,
                    input_generation: sample.input_generation,
                    cover_nonce: None,
                    watchdog_nonce: None,
                    connected: false,
                };
                let accepted = gate
                    .witnessed_unlock(challenge.nonce(), witness, Instant::now())
                    .is_ok();
                log::info!(
                    "Locked Use: watchdog unlock witness accepted={accepted}; phase={:?}",
                    gate.phase()
                );
            }
            if s.failed && !release_pending && gate.phase() != Phase::Relocking {
                log::warn!("Locked Use: watchdog stopped; refusing authorization/execution");
                outcome.get_or_insert_with(|| {
                    Err(Error::Unavailable(muster_agent::display!(
                        daemon_errors::LOCKED_USE_DISPLAY_WATCHDOG_STOPPED_BEFORE
                    )))
                });
                gate.stop(StopReason::WatchdogLost, Instant::now());
            }
            if s.covered {
                o.cover_nonce = Some(*challenge.nonce());
            }
            if s.alive {
                o.watchdog_nonce = Some(*challenge.nonce());
            }
        }
        // A lease armed in this tick, by a signature or by this Mac itself.
        let mut armed = None;
        if let Some(command) = command {
            match command {
                Command::Enqueue(queued) => {
                    if (!manual && provider.is_none())
                        || (!manual && accepted >= 32)
                        || queue.len() >= 32
                        || release_pending
                        || ending_standing
                        || gate.phase() == Phase::Relocking
                    {
                        let _ = queued
                            .reply
                            .send(Ok(not_started("Locked Use queue closed or full")));
                    } else {
                        accepted = accepted.saturating_add(1);
                        queue.push_back(*queued);
                    }
                }
                Command::Execute {
                    peer: p,
                    challenge: c,
                    signature,
                    reply,
                    cancel: token,
                } => {
                    let result = gate.arm(
                        daemon.roster().read().unwrap().state(),
                        &daemon.policy().read().unwrap(),
                        p,
                        &c,
                        &signature,
                        Instant::now(),
                        o,
                    );
                    match &result {
                        Ok(_) => log::info!(
                            "Locked Use: operation signature verified; preparing display guard"
                        ),
                        Err(e) => log::warn!("Locked Use: operation signature rejected: {e}"),
                    }
                    armed = Some((result, reply, token));
                }
                Command::Unattended { reply } => {
                    // Each local lease is armed only as what it was issued as.
                    let result = if gate.is_standing() {
                        gate.arm_standing(
                            daemon.roster().read().unwrap().state(),
                            &daemon.policy().read().unwrap(),
                            Instant::now(),
                            o,
                        )
                    } else if gate.is_scheduled() {
                        gate.arm_scheduled(
                            daemon.roster().read().unwrap().state(),
                            &daemon.policy().read().unwrap(),
                            Instant::now(),
                            o,
                        )
                    } else {
                        gate.arm_unattended(
                            daemon.roster().read().unwrap().state(),
                            &daemon.policy().read().unwrap(),
                            Instant::now(),
                            o,
                        )
                    };
                    match &result {
                        Ok(_) => log::info!(
                            "Locked Use: unattended lease armed; preparing display guard"
                        ),
                        Err(e) => log::warn!("Locked Use: unattended lease refused: {e}"),
                    }
                    armed = Some((result, reply, CancellationToken::new()));
                }
                Command::Cancel {
                    peer: p,
                    nonce,
                    reason,
                } if p == peer && &nonce == challenge.nonce() => {
                    let reason = reason.map_or("reason not given", |r| r.as_str());
                    if kept_standing {
                        log::info!(
                            "Locked Use: requester withdrew the challenge ({reason}); the standing unlock holds"
                        );
                    } else {
                        log::info!(
                            "Locked Use: requester withdrew the challenge in {:?} ({reason})",
                            gate.phase(),
                        );
                        cancel.cancel();
                    }
                }
                Command::Cancel { .. } => {}
                Command::Shutdown => {
                    cancel.cancel();
                }
                Command::EndStanding { why } => {
                    if !ending_standing {
                        log::info!(
                            "Locked Use: {why} ends the standing unlock; relocking once its operations finish"
                        );
                    }
                    ending_standing = true;
                }
                Command::Renew {
                    peer: p,
                    nonce,
                    reply,
                } => {
                    let result = if terminal.is_none() || &nonce != challenge.nonce() {
                        Err(Error::Conflict(muster_agent::display!(
                            daemon_errors::NOT_TERMINAL_SESSION
                        )))
                    } else {
                        gate.renewal(p, Instant::now())
                            .map(|next| {
                                Resp::LockedUseChallenge(v1::LockedUseChallenge {
                                    challenge: next.encode(),
                                })
                            })
                            .map_err(Error::from)
                    };
                    let _ = reply.send(result);
                }
                Command::Extend {
                    peer: p,
                    challenge: next,
                    signature,
                    reply,
                } => {
                    let renewed = gate.renew(
                        daemon.roster().read().unwrap().state(),
                        &daemon.policy().read().unwrap(),
                        p,
                        &next,
                        &signature,
                        Instant::now(),
                        o,
                    );
                    let result = match renewed {
                        Ok(deadline) => {
                            // The independent watchdog keeps its own deadline:
                            // move it too, or end the session.
                            let ttl = deadline.saturating_duration_since(Instant::now());
                            match guard.as_mut().map(|g| g.extend(ttl)) {
                                Some(Ok(())) => Ok(Resp::Ack(v1::Ack {})),
                                failed => {
                                    let why = match failed {
                                        Some(Err(e)) => e,
                                        _ => "no display guard".into(),
                                    };
                                    log::warn!("Locked Use: watchdog extension failed: {why}");
                                    gate.stop(StopReason::WatchdogLost, Instant::now());
                                    Err(Error::Unavailable(why.into()))
                                }
                            }
                        }
                        Err(e) => {
                            log::warn!("Locked Use: terminal renewal refused: {e}");
                            Err(e.into())
                        }
                    };
                    let _ = reply.send(result);
                }
                Command::Input { peer: p } => gate.note_input(p, Instant::now()),
                Command::Consume { uid, reply } => {
                    o.connected = !cancel.is_cancelled();
                    let ok = o.console.filter(|c| c.uid == uid).is_some_and(|console| {
                        gate.consume(
                            challenge.nonce(),
                            console,
                            daemon.roster().read().unwrap().state(),
                            &daemon.policy().read().unwrap(),
                            Instant::now(),
                            o,
                        )
                        .is_ok()
                    });
                    log::info!("Locked Use: plugin consume admitted={ok}");
                    let _ = reply.send(ok.then_some(*challenge.nonce()));
                }
                Command::Terminal { nonce, allowed } => {
                    let accepted = gate
                        .plugin_finished(
                            &nonce,
                            if allowed {
                                PluginOutcome::Allowed
                            } else {
                                PluginOutcome::Denied
                            },
                            Instant::now(),
                        )
                        .is_ok();
                    log::info!("Locked Use: plugin terminal allowed={allowed} accepted={accepted}");
                }
            }
        }
        if let Some((result, reply, token)) = armed {
            match result {
                Ok(_) => {
                    cancel = token;
                    pending = Some(reply);
                    if monitors_hold.is_none() {
                        if let Some(monitors) = daemon.monitors() {
                            monitors_hold =
                                Some(monitors.raise(crate::monitors::Cover::LockedUse).await);
                        }
                    }
                    match os.guard(
                        *challenge.nonce(),
                        MAX_TTL.saturating_sub(started.elapsed()),
                        o.screen,
                    ) {
                        Ok(g) => {
                            last_pulse = Instant::now();
                            guard = Some(g);
                        }
                        Err(error) => {
                            outcome = Some(Err(Error::Unavailable(error.into())));
                            gate.stop(StopReason::WatchdogLost, Instant::now());
                        }
                    }
                }
                Err(e) => {
                    let _ = reply.send(Err(e.into()));
                }
            }
        }
        o.connected = !cancel.is_cancelled()
            && !action_cancel
                .as_ref()
                .is_some_and(CancellationToken::is_cancelled);
        if manual
            && gate.phase() == Phase::Active
            && last_maintenance.elapsed() >= Duration::from_secs(3)
        {
            let maintained = gate.maintain_device(
                daemon.roster().read().unwrap().state(),
                &daemon.policy().read().unwrap(),
                Instant::now(),
                o,
            );
            match maintained {
                Ok(deadline) => {
                    if !matches!(
                        guard
                            .as_mut()
                            .map(|g| g.extend(deadline.saturating_duration_since(Instant::now()))),
                        Some(Ok(()))
                    ) {
                        gate.stop(StopReason::WatchdogLost, Instant::now());
                    }
                }
                Err(_) => {
                    gate.stop(StopReason::AuthorizationChanged, Instant::now());
                }
            }
            last_maintenance = Instant::now();
        }
        let phase_before = gate.phase();
        let directive = if release_pending {
            Directive::ReleaseCover
        } else {
            gate.poll(
                daemon.roster().read().unwrap().state(),
                &daemon.policy().read().unwrap(),
                Instant::now(),
                o,
            )
        };
        if phase_before != gate.phase() {
            log::info!(
                "Locked Use: {:?} -> {:?}; directive={directive:?}; stop={}",
                phase_before,
                gate.phase(),
                gate.last_stop()
                    .map_or_else(|| "none".to_owned(), |r| format!("{r:?}"))
            );
            if let Directive::LockAndKeepCovered(
                reason @ (StopReason::CoverLost | StopReason::WatchdogLost),
            ) = directive
                && let Some((age, covered, alive, sampled, gap)) = guard_evidence
            {
                log::warn!(
                    "Locked Use: {reason:?} evidence: newest watchdog status age={:?} ms covered={covered} alive={alive}; owner OS sampling {} ms, pulse gap {} ms",
                    age.map(|a| a.as_millis()),
                    sampled.as_millis(),
                    gap.as_millis()
                );
            }
        }
        match directive {
            Directive::PrepareCoverAndWatchdog
                if o.cover_nonce.is_some() && o.watchdog_nonce.is_some() && !unlock_started =>
            {
                unlock_started = true;
                let os = os.clone();
                let check = unlock_check(
                    os.clone(),
                    o.console,
                    o.input_generation,
                    started + MAX_TTL,
                    cancel.clone(),
                );
                // Plugin invocation still needs the live owner to consume;
                // this OS task cannot manufacture authority after cancellation.
                unlock = Some(start_unlock(os, check));
            }
            Directive::ReadyForAction if action.is_none() && !action_finished => {
                let admitted = gate
                    .take_action(
                        peer,
                        challenge.turn(),
                        &digest,
                        daemon.roster().read().unwrap().state(),
                        &daemon.policy().read().unwrap(),
                        Instant::now(),
                        o,
                    )
                    .is_ok();
                if admitted && let Some(request) = &request {
                    log::info!("Locked Use: bound operation admitted after OS unlock");
                    live.store(true, std::sync::atomic::Ordering::SeqCst);
                    let (job, delivery) = start_action(
                        daemon.clone(),
                        request.clone(),
                        peer,
                        started,
                        os.clone(),
                        live.clone(),
                        o,
                        cancel.clone(),
                        work.clone(),
                        provider.clone(),
                    );
                    action = Some(job);
                    action_delivery = Some(delivery);
                } else if admitted && let Some(LocalJob::Scheduled { job }) = &local {
                    log::info!("Locked Use: scheduled operation admitted after OS unlock");
                    live.store(true, std::sync::atomic::Ordering::SeqCst);
                    let (handle, delivery) = start_scheduled(
                        daemon.clone(),
                        (**job).clone(),
                        started,
                        os.clone(),
                        live.clone(),
                        o,
                        cancel.clone(),
                        work.clone(),
                    );
                    action = Some(handle);
                    action_delivery = Some(delivery);
                } else if admitted && let Some(LocalJob::Compact(session)) = &local {
                    log::info!("Locked Use: unattended idle compaction admitted after OS unlock");
                    live.store(true, std::sync::atomic::Ordering::SeqCst);
                    let (job, delivery) = start_compact(
                        daemon.clone(),
                        session.clone(),
                        started,
                        os.clone(),
                        live.clone(),
                        o,
                        cancel.clone(),
                        work.clone(),
                    );
                    action = Some(job);
                    action_delivery = Some(delivery);
                } else if admitted && manual {
                    action_finished = true;
                    live.store(true, std::sync::atomic::Ordering::SeqCst);
                    if let Some(t) = &terminal {
                        t.live.store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                    cancel = CancellationToken::new();
                    if let Some((_, _, active)) = owner
                        .current
                        .lock()
                        .unwrap()
                        .as_ref()
                        .and_then(|c| c.manual.as_ref())
                    {
                        active.store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                    if let Some(reply) = pending.take() {
                        let _ = reply.send(Ok(Resp::OpResult(v1::OpResult::default())));
                    }
                } else if admitted && let Some(t) = &terminal {
                    log::info!("Locked Use: terminal session open under cover");
                    t.live.store(true, std::sync::atomic::Ordering::SeqCst);
                    // From here the session lives on signed renewals, not on
                    // the Execute call that opened it.
                    cancel = CancellationToken::new();
                    if let Some(reply) = pending.take() {
                        let _ = reply.send(Ok(Resp::OpResult(v1::OpResult::default())));
                    }
                }
            }
            Directive::LockAndKeepCovered(reason) => {
                if let Some(current) = owner.current.lock().unwrap().as_ref() {
                    current
                        .accepting
                        .store(false, std::sync::atomic::Ordering::SeqCst);
                }
                live.store(false, std::sync::atomic::Ordering::SeqCst);
                close_terminal();
                stop_unlock(&mut unlock).await;
                if let Some(job) = action.take() {
                    job.abort();
                    let _ = job.await;
                    log::warn!("Locked Use: stopping the running operation: {reason:?}");
                    stopped.push(Stopped {
                        reply: action_reply.take(),
                        delivery: action_delivery.take(),
                        reason,
                    });
                }
                for queued in queue.drain(..) {
                    completed.push((
                        queued.reply,
                        Ok(not_started(&format!("Locked Use stopped: {reason:?}"))),
                    ));
                }
                relocked = true;
                if o.console == Some(challenge.console()) {
                    owner.record_relock();
                    os.lock();
                }
                if let Some(g) = guard.as_mut() {
                    owner.record_relock();
                    g.lock();
                }
                if outcome.is_none() && !stopped.iter().any(|s| s.reply.is_none()) {
                    outcome = Some(Err(Error::Unavailable(muster_agent::display!(
                        daemon_errors::LOCKED_USE_STOPPED,
                        reason = format!("{:?}", reason)
                    ))));
                }
            }
            Directive::ReleaseCover => {
                release_pending = true;
                if let Some(current) = owner.current.lock().unwrap().as_ref() {
                    current
                        .accepting
                        .store(false, std::sync::atomic::Ordering::SeqCst);
                }
                rx.close();
                while let Ok(command) = rx.try_recv() {
                    match command {
                        Command::Enqueue(q) => {
                            completed.push((q.reply, Ok(not_started("Locked Use ended"))))
                        }
                        Command::Execute { reply, .. } | Command::Unattended { reply } => {
                            let _ = reply.send(Err(Error::Conflict(muster_agent::display!(
                                daemon_errors::LOCKED_USE_ENDED
                            ))));
                        }
                        Command::Consume { reply, .. } => {
                            let _ = reply.send(None);
                        }
                        Command::Renew { reply, .. } | Command::Extend { reply, .. } => {
                            let _ = reply.send(Err(Error::Conflict(muster_agent::display!(
                                daemon_errors::LOCKED_USE_ENDED
                            ))));
                        }
                        _ => {}
                    }
                }
                for q in queue.drain(..) {
                    completed.push((q.reply, Ok(not_started("Locked Use ended"))));
                }
                // Aborting an async task does not abort its blocking AX work.
                // Keep the console reservation and cover until every queued
                // OS call has actually exited, even after expiry/cancellation.
                close_terminal();
                if !work.is_idle() || terminal_busy() {
                    if o.console == Some(challenge.console()) {
                        owner.record_relock();
                        os.lock();
                    }
                    if let Some(g) = guard.as_mut() {
                        owner.record_relock();
                        g.lock();
                    }
                    continue;
                }
                // The console reads locked before the lock screen is drawn:
                // the cover stays until it shows, so the desktop never does
                // in between (ADR 0004). The watchdog keeps it meanwhile.
                if guard.is_some() && lock_screen.holds(&os, relocked, o.screen) {
                    continue;
                }
                resolve_stopped(&mut stopped, &mut outcome, &mut completed);
                // Join the OS task before releasing this transaction's cover
                // and console ownership. No delayed AX submit may outlive it.
                stop_unlock(&mut unlock).await;
                if let Some(g) = guard.as_mut() {
                    if let Err(e) = g.release() {
                        outcome.get_or_insert_with(|| Err(Error::Unavailable(e.into())));
                        log::warn!("Locked Use: display guard release failed");
                    } else {
                        log::info!("Locked Use: display guard released after gate cleanup");
                    }
                }
                if let Some(reply) = pending.take() {
                    let _ = reply.send(outcome.unwrap_or_else(|| {
                        Err(Error::Unavailable(muster_agent::display!(
                            daemon_errors::LOCKED_USE_ENDED_BEFORE_EXECUTION
                        )))
                    }));
                }
                for (reply, result) in completed {
                    let _ = reply.send(result);
                }
                // Also fence a delayed watchdog lock after the cover ends.
                owner.record_relock();
                *owner.current.lock().unwrap() = None;
                drop(owner);
                return;
            }
            _ => {}
        }
        if action.as_ref().is_some_and(|a| a.is_finished()) {
            action_finished = true;
            action_cancel = None;
            action_delivery = None;
            let result = match action.take().unwrap().await {
                Ok(result) => result,
                Err(e) => Ok(unknown_result(
                    format!("operation outcome unknown: {e}").into(),
                )),
            };
            log::info!("Locked Use: one provider operation finished; waiting for queue drain");
            if let Some(reply) = action_reply.take() {
                completed.push((reply, result));
            } else {
                outcome = Some(result);
            }
        }
        if action_finished
            && action.is_none()
            && work.is_idle()
            && !release_pending
            && gate.phase() == Phase::Active
            // Admission is withheld while the cover is unreported. Leave the
            // next operation in the queue instead of popping it to a refusal.
            && !gate.cover_quiet()
        {
            if let Some(next) = queue.pop_front() {
                if next.cancel.is_cancelled() {
                    completed.push((
                        next.reply,
                        Ok(not_started("request cancelled before execution")),
                    ));
                } else {
                    let actual = crate::handler::native_provider(&daemon, &next.request);
                    let provider = match actual {
                        Ok(p) => p,
                        Err(error) => {
                            completed.push((next.reply, Ok(not_started(&error.to_string()))));
                            continue;
                        }
                    };
                    match gate.take_queued_action(
                        next.peer,
                        &provider,
                        daemon.roster().read().unwrap().state(),
                        &daemon.policy().read().unwrap(),
                        Instant::now(),
                        o,
                    ) {
                        Ok(()) => {
                            action_cancel = Some(next.cancel.clone());
                            action_reply = Some(next.reply);
                            let (job, delivery) = start_action(
                                daemon.clone(),
                                next.request,
                                next.peer,
                                if manual { Instant::now() } else { started },
                                os.clone(),
                                live.clone(),
                                o,
                                next.cancel,
                                work.clone(),
                                Some(provider.clone()),
                            );
                            action = Some(job);
                            action_delivery = Some(delivery);
                        }
                        Err(error) => {
                            completed.push((next.reply, Ok(not_started(&error.to_string()))))
                        }
                    }
                }
            } else if !manual {
                // Atomic empty-queue barrier against RPC enqueue. Commands
                // already accepted into the mailbox must be handled first.
                let mut current = owner.current.lock().unwrap();
                // With the standing unlock on, the console stays unlocked
                // under the cover once the operations are done, until local
                // input (ADR 0004). A failed check stops the lease instead.
                let kept = rx.is_empty() && {
                    let policy = daemon.policy().read().unwrap();
                    muster_core::StandingUnlock::active_in(&policy)
                        && gate
                            .keep_standing(
                                daemon.roster().read().unwrap().state(),
                                &policy,
                                Instant::now(),
                                o,
                            )
                            .is_ok()
                };
                if kept {
                    log::info!(
                        "Locked Use: operations done; the console stays unlocked under cover as the standing unlock"
                    );
                    manual = true;
                    kept_standing = true;
                    // The member's request has ended; its connection no
                    // longer holds the lease up, nor does its withdrawal end it.
                    cancel = CancellationToken::new();
                    // Its answer goes now: the Mac stays unlocked by design,
                    // so there is no relock to wait for. Held back, the
                    // requester gave up and its withdrawal relocked the Mac
                    // (ADR 0004).
                    if outcome.is_some() {
                        if let Some(reply) = pending.take() {
                            let _ = reply.send(outcome.take().unwrap());
                        }
                    }
                    if let Some(current) = current.as_mut() {
                        current
                            .standing
                            .store(true, std::sync::atomic::Ordering::SeqCst);
                        // The signed operation and all its AX work have drained.
                        // Publish ordinary standing admission before waking FIFO
                        // waiters. The cover and exclusive console guard stay here.
                        current.desktop_turn = false;
                        drop(desktop_turn.take());
                    }
                } else if rx.is_empty() {
                    if let Some(current) = current.as_ref() {
                        current
                            .accepting
                            .store(false, std::sync::atomic::Ordering::SeqCst);
                    }
                    log::info!(
                        "Locked Use: provider queue and AX work drained; relocking under cover"
                    );
                    live.store(false, std::sync::atomic::Ordering::SeqCst);
                    gate.stop(StopReason::Completed, Instant::now());
                }
            }
        }
        // Return the failure promptly while the independent owner keeps
        // quarantining late authorization. Never abandon cleanup with the RPC.
        let idle = work.is_idle();
        if idle {
            resolve_stopped(&mut stopped, &mut outcome, &mut completed);
            if manual && gate.phase() == Phase::Active {
                for (reply, result) in completed.drain(..) {
                    let _ = reply.send(result);
                }
            }
        }
        if gate.phase() == Phase::Relocking && idle && outcome.is_some() && pending.is_some() {
            if let Some(Err(error)) = outcome.as_ref() {
                let _ = pending
                    .take()
                    .unwrap()
                    .send(Err(Error::Unavailable(error.to_string().into())));
            }
        }
        // Ending the standing unlock is a disconnect: the gate relocks under
        // the cover and only then releases it, as for any other end.
        if ending_standing && idle && action.is_none() && queue.is_empty() && !cancel.is_cancelled()
        {
            cancel.cancel();
        }
    }
}

pub(super) struct Stopped {
    reply: Option<Reply>,
    delivery: Option<muster_agent::control_guard::Delivery>,
    reason: StopReason,
}

/// Call only once the WorkQueue is idle: a stopped operation that never
/// reached a delivery-capable press was not sent; otherwise it is unknown.
pub(super) fn resolve_stopped(
    stopped: &mut Vec<Stopped>,
    outcome: &mut Option<Result<Resp, Error>>,
    completed: &mut Vec<(Reply, Result<Resp, Error>)>,
) {
    for s in stopped.drain(..) {
        let not_started_proven = s.delivery.as_ref().is_some_and(|d| d.not_started());
        let result = if not_started_proven {
            log::warn!(
                "Locked Use: operation stopped by {:?} before any provider submission; reported as not sent",
                s.reason
            );
            Ok(not_started(&format!(
                "Locked Use stopped before any provider submission ({:?}); nothing was sent, retry is safe",
                s.reason
            )))
        } else {
            log::warn!(
                "Locked Use: operation stopped by {:?} after a possible submission; outcome unknown",
                s.reason
            );
            Ok(unknown_result(
                format!(
                    "Locked Use stopped during execution: {:?}; check before retrying",
                    s.reason
                )
                .into(),
            ))
        };
        match s.reply {
            Some(reply) => completed.push((reply, result)),
            None => *outcome = Some(result),
        }
    }
}

pub(super) fn not_started(message: &str) -> Resp {
    Resp::OpResult(v1::OpResult {
        status: v1::op_result::Status::Rejected as i32,
        message: format!("{message}; operation not started"),
        ..Default::default()
    })
}
#[allow(clippy::too_many_arguments)]
pub(super) fn start_action(
    daemon: Arc<Daemon>,
    req: Req,
    peer: DeviceId,
    started: Instant,
    os: Arc<dyn LockedUseOs>,
    live: Arc<std::sync::atomic::AtomicBool>,
    observation: Observation,
    cancel: CancellationToken,
    work: muster_agent::control_guard::WorkQueue,
    provider: Option<String>,
) -> (
    tokio::task::JoinHandle<Result<Resp, Error>>,
    muster_agent::control_guard::Delivery,
) {
    let delivery = muster_agent::control_guard::Delivery::default();
    delivery.set_console_deadline(started + MAX_TTL);
    if matches!(&req, Req::AgentSend(r) if !r.op_id.is_empty() && muster_agent::desktop_chat::app_of(&r.session).is_none())
    {
        delivery.set_receipt_budget(Duration::from_millis(500));
    }
    let scoped = delivery.clone();
    let checked_daemon = daemon.clone();
    let checked_request = req.clone();
    let check = Arc::new(move || {
        let sample = os.observe();
        live.load(std::sync::atomic::Ordering::SeqCst)
            && !cancel.is_cancelled()
            && started.elapsed() < MAX_TTL
            && sample.console == observation.console
            && sample.input_generation == observation.input_generation
            && sample.screen == muster_core::locked_use::Screen::Unlocked
            && provider.as_ref().is_none_or(|p| {
                crate::handler::native_provider(&checked_daemon, &checked_request)
                    .as_ref()
                    .ok()
                    == Some(p)
            })
            && muster_core::authorize(
                checked_daemon.roster().read().unwrap().state(),
                &peer,
                &muster_core::Permission::LockedControl,
                &checked_daemon.policy().read().unwrap(),
                &crate::desk::target(&checked_daemon, true),
            )
            .is_allow()
            && crate::handler::locked_operation_permission(&checked_daemon, &checked_request)
                .is_ok_and(|permission| {
                    muster_core::authorize(
                        checked_daemon.roster().read().unwrap().state(),
                        &peer,
                        &permission,
                        &checked_daemon.policy().read().unwrap(),
                        &crate::desk::target(&checked_daemon, true),
                    ) == muster_core::Decision::Allow
                })
    });
    let job = tokio::spawn(muster_agent::control_guard::execution(
        Instant::now(),
        async move {
            // The delivery scope is inherited by the blocking worker, so presses
            // there are visible to the owner and to the operation's ledger row.
            scoped
            .scope(work.scope(async move {
                // Aborting this async caller must also cancel readiness/receipt
                // waits on the OS worker. A synchronous AX call still drains first,
                // and its WorkQueue permit keeps the cover in place until then.
                let (_cancel_worker, cancelled) = oneshot::channel::<()>();
                covered_worker(check, async move {
                    muster_agent::control_guard::check()?;
                    // Creation may be inside an OS call when cancellation arrives.
                    // Keep the work permit until it drains; the owner retains cover.
                    if matches!(&req, Req::TerminalCreate(_)) {
                        return crate::handler::locked_operation(&daemon, req).await;
                    }
                    tokio::select! {
                        biased;
                        _ = cancelled => Err(Error::Unavailable(muster_agent::display!(daemon_errors::NATIVE_OPERATION_CANCELLED))),
                        result = crate::handler::locked_operation(&daemon, req) => result,
                    }
                })
                .await
                .map_err(|error| {
                    Error::Unavailable(muster_agent::display!(daemon_errors::NATIVE_WORKER_FAILED, error = error))
                })?
            }))
            .await
        },
    ));
    (job, delivery)
}

/// This Mac's own `/compact` under its unattended lease (ADR 0004). Each OS
/// call is admitted only while the lease is live, inside its first window,
/// on the same console with no local input, unlocked, and while this Mac
/// still allows Locked Use, agent control and idle compaction.
#[allow(clippy::too_many_arguments)]
pub(super) fn start_compact(
    daemon: Arc<Daemon>,
    session: String,
    started: Instant,
    os: Arc<dyn LockedUseOs>,
    live: Arc<std::sync::atomic::AtomicBool>,
    observation: Observation,
    cancel: CancellationToken,
    work: muster_agent::control_guard::WorkQueue,
) -> (
    tokio::task::JoinHandle<Result<Resp, Error>>,
    muster_agent::control_guard::Delivery,
) {
    let delivery = muster_agent::control_guard::Delivery::default();
    // Claude records the command only after compacting, long after relock;
    // that late record clears the session's unconfirmed-write guard.
    delivery.set_receipt_budget(Duration::from_millis(500));
    let scoped = delivery.clone();
    let checked = daemon.clone();
    let check = Arc::new(move || {
        let sample = os.observe();
        live.load(std::sync::atomic::Ordering::SeqCst)
            && !cancel.is_cancelled()
            && started.elapsed() < MAX_TTL
            && sample.console == observation.console
            && sample.input_generation == observation.input_generation
            && sample.screen == muster_core::locked_use::Screen::Unlocked
            && checked
                .policy()
                .read()
                .is_ok_and(|p| p.allow_locked_control && p.offer_agent)
            && crate::idle_compact::enabled(&checked)
    });
    let job = tokio::spawn(muster_agent::control_guard::execution(
        Instant::now(),
        async move {
            scoped
            .scope(work.scope(async move {
                let (_cancel_worker, cancelled) = oneshot::channel::<()>();
                covered_worker(check, async move {
                    muster_agent::control_guard::check()?;
                    tokio::select! {
                        biased;
                        _ = cancelled => Err(Error::Unavailable(muster_agent::display!(daemon_errors::NATIVE_OPERATION_CANCELLED))),
                        result = crate::idle_compact::compact(&daemon, &session) => match result {
                            Ok(()) => Ok(Resp::OpResult(v1::OpResult {
                                status: v1::op_result::Status::Applied as i32,
                                ..Default::default()
                            })),
                            Err(Error::UnknownOutcome(message)) => Ok(unknown_result(message)),
                            Err(error) => Err(error),
                        },
                    }
                })
                .await
                .map_err(|error| {
                    Error::Unavailable(muster_agent::display!(daemon_errors::NATIVE_WORKER_FAILED, error = error))
                })?
            }))
            .await
        },
    ));
    (job, delivery)
}

/// One operation of a task scheduler grant (ADR 0004) or a local dispatch
/// grant (ADR 0004) under its scheduled lease. Each OS call is admitted only
/// while the lease is live, inside its first window, on the same console with
/// no local input, unlocked, while this Mac still allows Locked Use and agent
/// control of the app, and while the job's grant is neither revoked nor
/// expired.
#[allow(clippy::too_many_arguments)]
pub(super) fn start_scheduled(
    daemon: Arc<Daemon>,
    job: crate::scheduler::Job,
    started: Instant,
    os: Arc<dyn LockedUseOs>,
    live: Arc<std::sync::atomic::AtomicBool>,
    observation: Observation,
    cancel: CancellationToken,
    work: muster_agent::control_guard::WorkQueue,
) -> (
    tokio::task::JoinHandle<Result<Resp, Error>>,
    muster_agent::control_guard::Delivery,
) {
    let delivery = muster_agent::control_guard::Delivery::default();
    delivery.set_receipt_budget(Duration::from_millis(500));
    let scoped = delivery.clone();
    let checked = daemon.clone();
    let provider = job.provider().to_owned();
    let holder = job.holder().clone();
    let check = Arc::new(move || {
        let sample = os.observe();
        live.load(std::sync::atomic::Ordering::SeqCst)
            && !cancel.is_cancelled()
            && started.elapsed() < MAX_TTL
            && sample.console == observation.console
            && sample.input_generation == observation.input_generation
            && sample.screen == muster_core::locked_use::Screen::Unlocked
            && checked.policy().read().is_ok_and(|p| {
                p.allow_locked_control
                    && p.offer_agent
                    && muster_core::apps::app(&provider)
                        .is_some_and(|app| p.allows_app(app.bundle_id))
            })
            && holder.live(&checked)
    });
    let job = tokio::spawn(muster_agent::control_guard::execution(
        Instant::now(),
        async move {
            scoped
            .scope(work.scope(async move {
                let (_cancel_worker, cancelled) = oneshot::channel::<()>();
                covered_worker(check, async move {
                    muster_agent::control_guard::check()?;
                    tokio::select! {
                        biased;
                        _ = cancelled => Err(Error::Unavailable(muster_agent::display!(daemon_errors::NATIVE_OPERATION_CANCELLED))),
                        result = job.perform(&daemon, crate::scheduler::IN_LEASE_RECEIPT, true) => result,
                    }
                })
                .await
                .map_err(|error| {
                    Error::Unavailable(muster_agent::display!(daemon_errors::NATIVE_WORKER_FAILED, error = error))
                })?
            }))
            .await
        },
    ));
    (job, delivery)
}

pub(super) struct UnlockJob {
    cancel: CancellationToken,
    job: Option<tokio::task::JoinHandle<Result<(), String>>>,
}
impl UnlockJob {
    fn is_finished(&self) -> bool {
        self.job.as_ref().is_none_or(|job| job.is_finished())
    }
    async fn finish(mut self) -> Result<(), String> {
        match self.job.take().unwrap().await {
            Ok(result) => result,
            Err(error) => Err(format!("lock-screen submission outcome unknown: {error}")),
        }
    }
}
impl Drop for UnlockJob {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// AX queries in request_unlock are synchronous, including on a cold lock
/// screen. They must not run on the owner's single-thread heartbeat runtime.
/// Cancellation revokes every subsequent OS check; cleanup joins the worker
/// instead of detaching an in-flight native operation.
pub(super) fn start_unlock(os: Arc<dyn LockedUseOs>, check: UnlockCheck) -> UnlockJob {
    let cancel = CancellationToken::new();
    let stopped = cancel.clone();
    let checked = cancel.clone();
    let check: UnlockCheck = Arc::new(move || {
        if checked.is_cancelled() {
            return Err("lock-screen submission cancelled".into());
        }
        check()?;
        if checked.is_cancelled() {
            return Err("lock-screen submission cancelled".into());
        }
        Ok(())
    });
    let job = tokio::task::spawn_blocking(move || {
        owner_runtime().map_err(|e| e.to_string())?.block_on(async {
            tokio::select! {
                biased;
                _ = stopped.cancelled() => Err("lock-screen submission cancelled".into()),
                result = os.request_unlock(check) => result,
            }
        })
    });
    UnlockJob {
        cancel,
        job: Some(job),
    }
}

pub(super) async fn stop_unlock(job: &mut Option<UnlockJob>) {
    if let Some(job) = job.take() {
        job.cancel.cancel();
        let _ = job.finish().await;
    }
}

/// Keeps a cover the gate released on until the OS lock screen shows (ADR
/// 0004). The probe reads loginwindow through Accessibility, so it runs off
/// the owner's task, which keeps pulsing the watchdog meanwhile.
#[derive(Default)]
struct LockScreenWait {
    since: Option<Instant>,
    probe: Option<tokio::sync::oneshot::Receiver<bool>>,
    shown: bool,
}

impl LockScreenWait {
    fn holds(
        &mut self,
        os: &Arc<dyn LockedUseOs>,
        relocked: bool,
        screen: muster_core::locked_use::Screen,
    ) -> bool {
        use tokio::sync::oneshot::error::TryRecvError;
        let since = *self.since.get_or_insert_with(Instant::now);
        if let Some(probe) = self.probe.as_mut() {
            match probe.try_recv() {
                Ok(shown) => {
                    self.shown = shown;
                    self.probe = None;
                }
                Err(TryRecvError::Closed) => self.probe = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        let holds = muster_core::locked_use::cover_waits_for_lock_screen(
            relocked,
            screen,
            self.shown,
            since.elapsed(),
        );
        if holds {
            if self.probe.is_none() {
                let (tx, rx) = tokio::sync::oneshot::channel();
                let os = os.clone();
                tokio::task::spawn_blocking(move || {
                    let _ = tx.send(os.lock_screen_shown());
                });
                self.probe = Some(rx);
            }
        } else if relocked {
            log::info!(
                "Locked Use: cover released {} ms after the gate allowed it; lock screen shown={} screen={screen:?}",
                since.elapsed().as_millis(),
                self.shown
            );
        }
        holds
    }
}

#[cfg(test)]
mod covered_navigation_tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn only_the_admitted_worker_can_navigate_as_covered_while_live() {
        let live = Arc::new(AtomicBool::new(true));
        let checked = live.clone();
        let (entered, worker_ready) = oneshot::channel();
        let (resume, revoked) = oneshot::channel();
        let worker = covered_worker(
            Arc::new(move || checked.load(Ordering::SeqCst)),
            async move {
                assert!(navigation_is_covered().unwrap());
                // A separate request cannot borrow the active worker's lease.
                assert!(
                    !tokio::spawn(async { navigation_is_covered().unwrap() })
                        .await
                        .unwrap()
                );
                entered.send(()).unwrap();
                revoked.await.unwrap();
                assert!(navigation_is_covered().is_err());
                // Nested OS actions still inherit the revocable action check.
                assert!(
                    muster_agent::control_guard::spawn_blocking(muster_agent::control_guard::check)
                        .await
                        .unwrap()
                        .is_err()
                );
            },
        );
        worker_ready.await.unwrap();
        assert!(!navigation_is_covered().unwrap());
        live.store(false, Ordering::SeqCst);
        resume.send(()).unwrap();
        worker.await.unwrap();
    }
}
