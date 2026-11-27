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

    /// One suggestion per completed turn of a watched Codex session: asked
    /// for once, kept while that turn stays the newest, dropped when a new
    /// turn starts.
    pub(crate) async fn refresh_prediction(self: &Arc<Self>, id: String) {
        let Some(predictor) = self.config.predictor.clone() else {
            return;
        };
        let rollout = {
            let inner = self.inner.lock().unwrap();
            match inner.catalog.get(&id) {
                Some(d)
                    if d.provider == crate::codex::PROVIDER
                        && !d.hidden
                        && inner.watching.contains_key(&id) =>
                {
                    d.path.clone()
                }
                _ => return,
            }
        };
        let prediction::Turn::Completed(turn) = Self::latest_turn(&rollout).await else {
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
                text: None,
            };
            if inner
                .predictions
                .insert(id.clone(), pending)
                .is_some_and(|p| p.text.is_some())
                && let Some(session) = Self::project_locked(&inner, &id)
            {
                let _ = self.events.send(Event::State(session));
            }
        }
        let service = self.clone();
        tokio::spawn(async move {
            let request = prediction::Request {
                thread: id.clone(),
                turn: turn.clone(),
                rollout: rollout.clone(),
            };
            let Some(text) = predictor.predict(request).await else {
                return;
            };
            // Kept only if no newer turn started meanwhile.
            let current = Self::latest_turn(&rollout).await;
            let session = {
                let mut inner = service.inner.lock().unwrap();
                if !inner.predictions.get(&id).is_some_and(|p| p.turn == turn) {
                    return;
                }
                if current != prediction::Turn::Completed(turn) {
                    inner.predictions.remove(&id);
                    return;
                }
                if let Some(entry) = inner.predictions.get_mut(&id) {
                    entry.text = Some(text);
                }
                Self::project_locked(&inner, &id)
            };
            if let Some(session) = session {
                let _ = service.events.send(Event::State(session));
            }
        });
    }

    pub(crate) async fn latest_turn(rollout: &std::path::Path) -> prediction::Turn {
        let rollout = rollout.to_owned();
        tokio::task::spawn_blocking(move || prediction::latest_turn(&rollout))
            .await
            .unwrap_or(prediction::Turn::Other)
    }

    pub(crate) fn drop_prediction(&self, id: &str) {
        let mut inner = self.inner.lock().unwrap();
        if inner
            .predictions
            .remove(id)
            .is_some_and(|p| p.text.is_some())
            && let Some(session) = Self::project_locked(&inner, id)
        {
            let _ = self.events.send(Event::State(session));
        }
    }
}
