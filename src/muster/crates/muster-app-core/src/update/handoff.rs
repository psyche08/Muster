//! Explicit composer transfer. Authority remains with the session host (ADR 0005).
use super::*;
use app::agent_handoff::Action;

fn peer<'a>(state: &'a State, chat: &Chat) -> Option<&'a v1::MemberView> {
    if chat.session.read_only
        || !muster_agent::cli::is_cli(&chat.session.id)
        || !muster_agent::catalog::listed(&chat.session)
        || state.offline(&chat.device)
        || !crate::render::host_services(state, &chat.device)?
            .1
            .iter()
            .any(|s| s == "agent.handoff.v1")
    {
        return None;
    }
    let network = state.network.as_ref()?;
    let me = network
        .members
        .iter()
        .find(|r| r.is_self && r.role == "admin")?;
    let mut other = network
        .members
        .iter()
        .filter(|r| !r.is_self && r.role == "admin");
    let target = other.next()?;
    (other.next().is_none()
        && !target.device_id.is_empty()
        && matches!(
            (me.kind.as_str(), target.kind.as_str()),
            ("desktop", "phone") | ("phone", "desktop")
        ))
    .then_some(target)
}

pub(crate) fn labels(state: &State, chat: &Chat) -> (String, String, String) {
    let Some(other) = peer(state, chat) else {
        return Default::default();
    };
    (
        other.device_id.clone(),
        t!(agents::HANDOFF_SAVE, device = &other.name),
        t!(agents::HANDOFF_RECEIVE, device = &other.name),
    )
}

pub struct Completion {
    id: u64,
    peer: String,
    draft: app::ChatDraft,
    save: bool,
    result: Result<v1::AgentHandoff, Error>,
}

pub(super) fn start(
    state: &mut State,
    ctx: &Ctx,
    action: app::AgentHandoff,
    draft: app::ChatDraft,
) {
    let Some(chat) = state.chat.as_ref() else {
        return;
    };
    if state.screen != Screen::Chat
        || chat.handoff.is_some()
        || chat.loading
        || chat.handoff_anchor.is_some()
        || chat.sending
        || chat.unconfirmed.is_some()
        || peer(state, chat).is_none_or(|p| p.device_id != action.peer)
    {
        state.toast(t!(agents::HANDOFF_UNAVAILABLE), true);
        return;
    }
    let save = match Action::try_from(action.action) {
        Ok(Action::Save) => true,
        Ok(Action::Receive) => false,
        _ => return,
    };
    if !save && !draft.text.is_empty() {
        state.toast(t!(agents::HANDOFF_NONEMPTY), true);
        return;
    }
    let anchor = chat
        .visible_messages()
        .last()
        .map(|m| m.id.clone())
        .unwrap_or_default();
    if save && (draft.text.len() > 65536 || (draft.text.is_empty() && anchor.is_empty())) {
        state.toast(t!(agents::HANDOFF_SIZE), true);
        return;
    }
    let device = chat.device.clone();
    let request = v1::AgentHandoffRequest {
        session: chat.session.id.clone(),
        provider: chat.session.provider.clone(),
        peer: action.peer.clone(),
        save: save.then(|| v1::AgentHandoff {
            text: draft.text.clone(),
            anchor,
        }),
    };
    if !capture_composer(state, ctx, draft.clone(), true)
        || state.chat.as_ref().is_none_or(|c| c.draft != draft)
    {
        return;
    }
    let id = crate::state::next_content_revision();
    state.chat.as_mut().unwrap().handoff = Some(id);
    let backend = ctx.backend.clone();
    let local = state.self_id.clone();
    let tx = ctx.tx.clone();
    tokio::spawn(async move {
        let work = async {
            let client = backend.client_for(&device, &local).await?;
            let Resp::AgentHandoff(data) = unary(&client, Req::AgentHandoff(request)).await? else {
                return Err(unexpected());
            };
            Ok(data)
        };
        let result = tokio::time::timeout(Duration::from_secs(12), work)
            .await
            .unwrap_or_else(|_| Err(Error::Unavailable(t!(agents::HANDOFF_UNAVAILABLE).into())));
        let _ = tx.send(loop_message(Msg::Handoff(Box::new(Completion {
            id,
            peer: action.peer,
            draft,
            save,
            result,
        }))));
    });
}

pub(super) fn finish(state: &mut State, ctx: &Ctx, done: Completion) {
    let Some(chat) = state.chat.as_ref().filter(|c| c.handoff == Some(done.id)) else {
        return;
    };
    let current = state.screen == Screen::Chat
        && chat.draft == done.draft
        && peer(state, chat).is_some_and(|p| p.device_id == done.peer);
    let chat = state.chat.as_mut().unwrap();
    chat.handoff = None;
    if !current {
        return;
    }
    let Ok(data) = done.result else {
        state.toast(t!(agents::HANDOFF_UNAVAILABLE), true);
        return;
    };
    if done.save {
        state.toast(t!(agents::HANDOFF_SAVED), false);
        return;
    }
    if !chat.draft.text.is_empty() || data.text.len() > 65536 || data.anchor.len() > 1024 {
        state.toast(t!(agents::HANDOFF_UNAVAILABLE), true);
        return;
    }
    let mut draft = done.draft;
    // An empty persisted revision is a tombstone after a send. A received
    // draft is a new edit, so a stale receipt cannot clear it.
    let previous = draft.revision.clone();
    draft.revision = crate::cache::Cache::key(&["handoff", &previous, &done.id.to_string()]);
    draft.text = data.text;
    if !capture_composer(state, ctx, draft, true) {
        return;
    }
    let chat = state.chat.as_mut().unwrap();
    chat.handoff_previous_revision = previous;
    if chat.restore_reading_page(&data.anchor) {
        state.toast(t!(agents::HANDOFF_RECEIVED), false);
    } else if !chat.loading
        && chat.has_earlier
        && !chat.messages.is_empty()
        && chat.watch.as_ref().is_some_and(|w| !w.token.is_cancelled())
    {
        chat.handoff_anchor = Some(data.anchor);
        agents::intent_agent_load_earlier(
            state,
            ctx,
            app::AgentLoadEarlier {
                all: true,
                ..Default::default()
            },
        );
    } else {
        state.toast(t!(agents::HANDOFF_MISSING_PAGE), true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn handoff_binds_the_editor_and_restores_the_original_reading_page() {
        let (_dir, ctx, mut state) = super::super::tests::phone().await;
        state.screen = Screen::Chat;
        state.network = Some(v1::NetworkStatus {
            has_network: true,
            network_id: "network".into(),
            members: vec![
                v1::MemberView {
                    device_id: "self".into(),
                    kind: "phone".into(),
                    is_self: true,
                    role: "admin".into(),
                    ..Default::default()
                },
                v1::MemberView {
                    device_id: "other".into(),
                    kind: "desktop".into(),
                    role: "admin".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        });
        state.manual_devices.insert(
            "desktop".into(),
            v1::DeviceInfo {
                services: vec!["agent.handoff.v1".into()],
                ..Default::default()
            },
        );
        let draft = app::ChatDraft {
            key: "input".into(),
            revision: "revision".into(),
            ..Default::default()
        };
        state.chat = Some(Chat {
            device: "desktop".into(),
            session: v1::AgentSession {
                id: "codex-cli:00ff:0a0b".into(),
                provider: "codex-cli".into(),
                ..Default::default()
            },
            draft: draft.clone(),
            handoff: Some(12),
            messages: (0..4)
                .map(|i| v1::AgentMessage {
                    id: i.to_string(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        });
        ctx.cache.put_durable(draft.key.clone(), &draft).unwrap();
        let offer = |id| Completion {
            id,
            peer: "other".into(),
            draft: draft.clone(),
            save: false,
            result: Ok(v1::AgentHandoff {
                text: "review".into(),
                anchor: "1".into(),
            }),
        };
        assert_eq!(labels(&state, state.chat.as_ref().unwrap()).0, "other");
        finish(&mut state, &ctx, offer(11));
        assert!(state.chat.as_ref().unwrap().draft.text.is_empty());
        finish(&mut state, &ctx, offer(12));
        let chat = state.chat.as_mut().unwrap();
        assert_eq!(chat.draft.text, "review");
        assert_ne!(chat.draft.revision, draft.revision);
        assert_eq!(chat.handoff_previous_revision, "revision");
        assert_eq!(chat.visible_messages().last().unwrap().id, "1");
        assert!(!chat.sending);
        chat.handoff_anchor = Some("previous".into());
        agents::msg_chat(
            &mut state,
            CancellationToken::new(),
            "desktop".into(),
            "codex-cli:00ff:0a0b".into(),
            true,
            false,
            false,
            Ok((
                vec![v1::AgentMessage {
                    id: "previous".into(),
                    ..Default::default()
                }],
                false,
            )),
        );
        let chat = state.chat.as_mut().unwrap();
        assert_eq!(chat.visible_messages().last().unwrap().id, "previous");
        assert!(chat.handoff_anchor.is_none());
        chat.handoff = Some(13);
        chat.draft.text = "local changes".into();
        finish(&mut state, &ctx, offer(13));
        assert_eq!(state.chat.as_ref().unwrap().draft.text, "local changes");
        state.network.as_mut().unwrap().members[1].role = "member".into();
        assert!(labels(&state, state.chat.as_ref().unwrap()).0.is_empty());
    }
}
