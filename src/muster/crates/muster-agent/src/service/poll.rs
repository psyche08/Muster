//! The poll loop over open transcripts.

use crate::service::watch::watch_homes;
use crate::*;

// An unavailable directory needs discovery, but rebuilding every healthy
// watcher on every fallback scan creates unnecessary work. Root changes
// bypass this delay, including replacement of an existing directory.
fn watch_retry_interval(scan: Duration, failures: u32) -> Duration {
    scan.saturating_mul(1 << failures.min(6))
        .min(Duration::from_secs(300))
        .max(scan)
}

impl AgentService {
    /// Live content progresses independently of one bounded discovery worker.
    /// Healthy watchers replace periodic full scans with path invalidations.
    pub(crate) async fn poll_loop(
        self: Arc<Self>,
        mut wake: mpsc::Receiver<()>,
        keep: mpsc::Sender<()>,
        pending: Arc<Mutex<discovery::Changes>>,
        mut watcher: Option<notify::RecommendedWatcher>,
        mut complete: bool,
    ) {
        // Revalidate the visible roots first. The following complete inventory
        // also consumes any startup file notifications, including deletes.
        let first = self.first_scan().await;
        let mut dirty = if first.full {
            discovery::Changes::default()
        } else {
            discovery::Changes::full()
        };
        let mut scan = Some(Box::pin(self.refresh_sources(first)));
        let mut last_scan = Instant::now();
        let mut last_watch = last_scan;
        let mut failed_watches = 0u32;
        let mut followup: Option<(Instant, discovery::Changes)> = None;
        loop {
            let mut wait = self.config.poll;
            if scan.is_none() {
                if !dirty.is_empty() {
                    wait = wait.min(Duration::from_millis(500).saturating_sub(last_scan.elapsed()));
                }
                if let Some((at, _)) = &followup {
                    wait = wait.min(at.saturating_duration_since(Instant::now()));
                }
                if !complete {
                    wait = wait.min(self.config.rescan.saturating_sub(last_scan.elapsed()));
                }
            }
            tokio::select! {
                _ = async { scan.as_mut().expect("active scan").await }, if scan.is_some() => {
                    scan = None;
                    last_scan = Instant::now();
                    continue;
                }
                _ = tokio::time::sleep(wait) => {}
                _ = wake.recv() => {
                    tokio::time::sleep(Duration::from_millis(30)).await;
                    while wake.try_recv().is_ok() {}
                    let changes = std::mem::take(&mut *pending.lock().unwrap());
                    if changes.full || changes.watch_root_changed(&self.config) {
                        (watcher, complete) = watch_homes(&self.config, keep.clone(), pending.clone());
                        last_watch = Instant::now();
                        failed_watches = 0;
                    }
                    if !changes.is_empty() {
                        let (_, later) = followup.get_or_insert_with(|| (Instant::now(), discovery::Changes::default()));
                        later.merge(changes.clone());
                        followup.as_mut().unwrap().0 = Instant::now() + Duration::from_millis(500);
                        dirty.merge(changes);
                    }
                }
            }
            self.poll_open().await;
            if scan.is_some() {
                continue;
            }
            if followup
                .as_ref()
                .is_some_and(|(at, _)| Instant::now() >= *at)
            {
                dirty.merge(followup.take().unwrap().1);
            }
            if let Ok(mut sources) = self.sources.try_lock() {
                dirty.paths.extend(sources.due(&self.config));
            }
            if !complete && last_scan.elapsed() >= self.config.rescan {
                dirty.merge(discovery::Changes::full());
                if last_watch.elapsed() >= watch_retry_interval(self.config.rescan, failed_watches)
                {
                    (watcher, complete) = watch_homes(&self.config, keep.clone(), pending.clone());
                    last_watch = Instant::now();
                    failed_watches = failed_watches.saturating_add(1);
                }
            }
            if !dirty.is_empty()
                && last_scan.elapsed() >= Duration::from_millis(500).min(self.config.rescan)
            {
                scan = Some(Box::pin(self.refresh_sources(std::mem::take(&mut dirty))));
            }
            let _ = &watcher;
        }
    }

    pub(crate) async fn poll_open(self: &Arc<Self>) {
        let service = self.clone();
        if let Err(error) = tokio::task::spawn_blocking(move || {
            let ids = {
                let mut inner = service.inner.lock().unwrap();
                // An attached controller is not a request to re-read an
                // entire application transcript forever.
                let Inner {
                    open,
                    watching,
                    rpc,
                    catalog,
                    controllers,
                    ..
                } = &mut *inner;
                open.retain(|id, row| {
                    row.last_used.elapsed() < service.config.idle_evict
                        || watching.contains_key(id)
                        || (!rpc.contains_key(id) && controllers.contains_key(id))
                });
                let subscribed = service.watched();
                open.iter()
                    .filter(|(id, row)| {
                        // An unopened client cannot consume shared-WAL changes.
                        // Keep the prior stamp: ensure_open polls synchronously
                        // on entry, and an event subscriber resumes on the next tick.
                        watching.contains_key(*id)
                            || row.last_used.elapsed() <= Duration::from_secs(3)
                            || (!rpc.contains_key(*id)
                                && (subscribed
                                    || controllers.contains_key(*id)
                                    || !catalog.get(*id).is_some_and(codex_history::is)))
                    })
                    .map(|(id, _)| id.clone())
                    .collect()
            };
            service.poll_transcripts(ids);
            service.poll_queues();
        })
        .await
        {
            log::warn!("session polling worker failed: {error}");
        }
    }

    pub(crate) fn poll_transcripts(&self, ids: Vec<String>) {
        for id in ids {
            let (mut viewer, generation, prior, source) = {
                let mut inner = self.inner.lock().unwrap();
                let retained =
                    inner.controllers.contains_key(&id) || inner.watching.contains_key(&id);
                let Some(source) = inner.catalog.get(&id).cloned() else {
                    continue;
                };
                let Some(open) = inner.open.get_mut(&id) else {
                    continue;
                };
                if open.last_used.elapsed() > self.config.idle_evict && !retained {
                    inner.open.remove(&id);
                    continue;
                }
                let Some(viewer) = open.viewer.take() else {
                    continue;
                };
                (viewer, open.generation.clone(), open.stat, source)
            };
            // No await occurs while the viewer is leased out: cancellation
            // cannot strand it. Metadata and cached history remain readable.
            let result = viewer.changed_stamp(prior).and_then(|change| match change {
                Some(stat) => viewer.poll().map(|mut polled| {
                    attachments::project(
                        self.config.attachment_root.as_deref(),
                        &id,
                        &mut polled.messages,
                    );
                    (stat, Some(polled))
                }),
                None => Ok((prior, None)),
            });
            let time = if result.as_ref().is_ok_and(|(_, p)| p.is_some()) {
                if codex_history::is(&source) {
                    codex_history::last_message_time(&source.path, &id).ok()
                } else if !app_rpc::is(&source) && source.provider.file_transcripts() {
                    recency::last_message_time_scoped(
                        &source.path,
                        source.provider,
                        source.parent_id.is_some(),
                    )
                    .ok()
                } else {
                    None
                }
            } else {
                None
            };
            let mut emitted = Vec::new();
            let mut predict = false;
            {
                let mut inner = self.inner.lock().unwrap();
                let Some(current) = inner
                    .catalog
                    .get(&id)
                    .filter(|d| d.path == source.path && d.provider == source.provider)
                else {
                    continue;
                };
                let unchanged = current.modified == source.modified && current.size == source.size;
                let Some(open) = inner
                    .open
                    .get_mut(&id)
                    .filter(|o| Arc::ptr_eq(&o.generation, &generation))
                else {
                    continue;
                };
                open.meta = viewer.meta().clone();
                open.custom_title = viewer.custom_title();
                open.notice = viewer.transcript_notice().to_owned();
                // Token counts can arrive without a message (Codex
                // `token_count`); a changed count is news of its own.
                let progress = viewer.progress();
                let progressed = open.progress != progress;
                open.progress = progress;
                open.viewer = Some(viewer);
                match result {
                    Ok((stat, Some(polled))) => {
                        open.stat = stat;
                        if polled.reset {
                            emitted.push(Event::Reset {
                                session: id.clone(),
                            });
                            open.messages.clear();
                            open.history_index.clear();
                            open.outline.clear();
                        }
                        for m in &polled.messages {
                            emitted.push(Event::Message {
                                session: id.clone(),
                                message: Box::new(m.to_proto()),
                            });
                        }
                        let turn_changed = polled
                            .messages
                            .iter()
                            .any(|m| m.kind == MessageKind::TurnSummary || m.role == Role::User);
                        open.messages.extend(polled.messages);
                        let touched = !emitted.is_empty() || polled.meta_changed || progressed;
                        let (title, custom) = (open.meta.title.clone(), open.custom_title);
                        if let Some(d) = inner.catalog.get_mut(&id).filter(|_| unchanged) {
                            if !app_rpc::is(d) {
                                Self::refine_catalog_title(d, title, custom);
                            }
                            if let Some(time) = time {
                                d.meta.updated_unix = time;
                                if !codex_history::is(d) {
                                    d.modified = stat.0;
                                    d.size = stat.1;
                                }
                            }
                        }
                        if touched {
                            if let Some(session) = Self::project_locked(&inner, &id) {
                                emitted.push(Event::State(Box::new(session)));
                            }
                            emitted.push(Event::ListChanged);
                        }
                        predict = turn_changed
                            && inner.watching.contains_key(&id)
                            && source.provider.driver().predicts();
                    }
                    Ok((_, None)) => {}
                    Err(error) => log::debug!("poll {id}: {error}"),
                }
            }
            for event in emitted {
                let _ = self.events.send(event);
            }
            if predict {
                self.want_prediction(&id);
            }
        }
    }
}

#[cfg(test)]
mod coverage_tests {
    use super::*;

    #[test]
    fn watcher_retry_is_bounded_independently_of_fallback_discovery() {
        let delays = [0, 1, 2, 3, 4, 5, 6, u32::MAX]
            .map(|n| watch_retry_interval(Duration::from_secs(5), n).as_secs());
        assert_eq!(delays, [5, 10, 20, 40, 80, 160, 300, 300]);
    }
}
