//! The suggested next message after a completed turn.

use crate::*;

impl AgentService {
    /// Asks the prediction loop to bring a session's suggestion up to date.
    pub(crate) fn want_prediction(&self, session: &str) {
        if let Some(predict) = &self.predict {
            let _ = predict.send(session.to_owned());
        }
    }

    pub(crate) async fn prediction_loop(
        self: Arc<Self>,
        mut wanted: mpsc::UnboundedReceiver<String>,
    ) {
        while let Some(session) = wanted.recv().await {
            self.refresh_prediction(session).await;
        }
    }

    /// One suggestion per completed turn of a watched session whose provider
    /// predicts (Codex, Claude): asked for once, kept while that turn stays
    /// the newest, dropped when a new turn starts (ADR 0413).
    pub(crate) async fn refresh_prediction(self: &Arc<Self>, id: String) {
        let Some(predictor) = self.config.predictor.clone() else {
            return;
        };
        let source = {
            let inner = self.inner.lock().unwrap();
            match inner.catalog.get(&id) {
                // A conversation in Orca's own Claude Code folder runs on
                // Orca's model route; a fork would use this host's login
                // (ADR 0462).
                Some(d)
                    if d.provider.driver().predicts()
                        && !d.hidden
                        && !self.config.in_orca_claude_home(&d.path)
                        && inner.watching.contains_key(&id) =>
                {
                    d.clone()
                }
                _ => return,
            }
        };
        let prediction::Turn::Completed(turn) = Self::latest_turn(&source).await else {
            self.drop_prediction(&id);
            return;
        };
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.predictions.get(&id).is_some_and(|p| p.turn == turn) {
                return;
            }
            let pending = Prediction {
                turn: turn.clone(),
                outcome: None,
            };
            inner.predictions.insert(id.clone(), pending);
            if let Some(session) = Self::project_locked(&inner, &id) {
                let _ = self.events.send(Event::State(Box::new(session)));
            }
        }
        let service = self.clone();
        tokio::spawn(async move {
            let request = prediction::Request {
                provider: source.provider.as_str().to_owned(),
                thread: id.clone(),
                turn: turn.clone(),
                // A paginated Codex thread is forked by id: its catalog path
                // is the shared history database, not a rollout.
                rollout: (source.provider == crate::codex::PROVIDER && !codex_history::is(&source))
                    .then(|| source.path.clone()),
                cwd: source.meta.cwd.clone(),
            };
            let outcome = predictor.predict(request).await;
            if let Err(class) = outcome {
                // Once per turn, never with any text.
                log::info!(
                    "composer suggestion unavailable for {} session {id} turn {turn}: {class}",
                    source.provider.as_str()
                );
            }
            // Kept only if no newer turn started meanwhile.
            let current = Self::latest_turn(&source).await;
            let session = {
                let mut inner = service.inner.lock().unwrap();
                if !inner.predictions.get(&id).is_some_and(|p| p.turn == turn) {
                    return;
                }
                if current != prediction::Turn::Completed(turn) {
                    inner.predictions.remove(&id);
                } else if let Some(entry) = inner.predictions.get_mut(&id) {
                    entry.outcome = Some(outcome);
                }
                Self::project_locked(&inner, &id)
            };
            if let Some(session) = session {
                let _ = service.events.send(Event::State(Box::new(session)));
            }
        });
    }

    pub(crate) async fn latest_turn(source: &Discovered) -> prediction::Turn {
        let source = source.clone();
        tokio::task::spawn_blocking(move || prediction::session_turn(&source))
            .await
            .unwrap_or(prediction::Turn::Other)
    }

    pub(crate) fn drop_prediction(&self, id: &str) {
        let mut inner = self.inner.lock().unwrap();
        if inner.predictions.remove(id).is_some()
            && let Some(session) = Self::project_locked(&inner, id)
        {
            let _ = self.events.send(Event::State(Box::new(session)));
        }
    }
}
