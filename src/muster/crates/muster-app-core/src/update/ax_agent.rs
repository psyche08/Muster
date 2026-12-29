//! Settings › Agent › AX Agent (archived ADR 0534 D5): the LLM endpoint the
//! AX agent addon reaches through musterd's loopback gateway, and the apps
//! it may drive. The settings live with this Mac's musterd, as the voice
//! input settings do (ADR 0010): the API key goes out once in SAVE and never
//! comes back, and a shell never asks for a session, whose token is the
//! addon's.

use super::*;
use crate::daemon_text::Shown;
use muster_i18n::t;
use std::collections::HashSet;
use v1::ax_agent_request::Action;

pub(super) fn request(state: &mut State, ctx: &Ctx, request: v1::AxAgentRequest) {
    let Some(request) = admit(state, request) else {
        return;
    };
    state.ax_agent.busy = true;
    let get = request.action == Action::Get as i32;
    let client = ctx.backend.local().clone();
    spawn(ctx, async move {
        let result = call(&client, request).await;
        // A change that failed may still have changed something: musterd
        // deletes a key before it writes a new API root (archived ADR 0534 D3). The
        // settings are read again, so the page shows what musterd holds
        // next to the failure.
        let now = match &result {
            Err(_) if !get => call(&client, v1::AxAgentRequest::default()).await.ok(),
            _ => None,
        };
        Msg::AxAgent(result, now)
    });
}

async fn call(client: &Client, request: v1::AxAgentRequest) -> Result<v1::AxAgentStatus, Error> {
    match unary(client, Req::AxAgent(request)).await {
        Ok(Resp::AxAgent(status)) => Ok(status),
        Ok(_) => Err(unexpected()),
        Err(error) => Err(error),
    }
}

/// The request to send to the local musterd, or None. An embedded (phone)
/// core has no AX agent, and SESSION and END_SESSION are the addon's,
/// through `muster ax session`: a token never reaches or leaves the app. A
/// refresh while a request runs is skipped; any other request says to wait.
fn admit(state: &mut State, request: v1::AxAgentRequest) -> Option<v1::AxAgentRequest> {
    if state.embedded {
        return None;
    }
    let action = Action::try_from(request.action).ok()?;
    if matches!(action, Action::Session | Action::EndSession) {
        return None;
    }
    if state.ax_agent.busy {
        if action != Action::Get {
            state.toast(t!(ax_agent::BUSY), true);
        }
        return None;
    }
    if matches!(action, Action::Allow | Action::Remove) {
        // Only the apps: nothing else of a list change reaches musterd.
        return Some(v1::AxAgentRequest {
            action: request.action,
            apps: listed(&request.apps),
            ..Default::default()
        });
    }
    Some(request)
}

/// The bundle ids of an ALLOW or REMOVE as typed: trimmed, without blanks
/// or repeats, in the owner's order. musterd decides which it accepts.
fn listed(apps: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    apps.iter()
        .map(|app| app.trim())
        .filter(|app| !app.is_empty() && seen.insert(*app))
        .map(str::to_owned)
        .collect()
}

/// A request's answer, and after a failed change the settings as musterd
/// holds them then, if it answered.
pub(super) fn apply_result(
    state: &mut State,
    result: Result<v1::AxAgentStatus, Error>,
    now: Option<v1::AxAgentStatus>,
) {
    let take = |state: &mut State, mut status: v1::AxAgentStatus| {
        status.busy = false;
        // Only SESSION answers with a token, and this core never asks for
        // one; the view carries none whatever musterd sends.
        status.session = None;
        state.ax_agent = status;
    };
    state.ax_agent.busy = false;
    match result {
        Ok(status) => take(state, status),
        Err(error) => {
            if let Some(now) = now {
                take(state, now);
            }
            // The failure replaces the last answer's text, which would
            // otherwise be rendered over it (daemon_text::view).
            state.ax_agent.message = error.shown();
            state.ax_agent.message_text = None;
        }
    }
}

/// Fills in an AX agent that was never set up from a gateway running on
/// this Mac, Magpie (ADR 0024 §5), once per run.
pub(super) fn fill_from_gateway(state: &mut State, ctx: &Ctx) {
    if let Some(fill) = gateway_fill(state) {
        request(state, ctx, fill);
    }
}

/// The USE_GATEWAY to send, or None. Only for settings musterd could read
/// that hold no key and the default endpoint, and only once: musterd
/// checks again under its lock (`if_unset`) and never fills settings in a
/// second time, so an owner who moved away is not moved back.
fn gateway_fill(state: &mut State) -> Option<v1::AxAgentRequest> {
    let status = &state.ax_agent;
    let unset = status.supported
        && status.settings == v1::ax_agent_status::Settings::Readable as i32
        && !status.key_stored
        && !status.busy
        && status.base_url == muster_agent::ax_agent::DEFAULT_BASE_URL;
    if state.embedded || state.ax_agent_gateway_asked || !unset {
        return None;
    }
    let gateway = status
        .gateways
        .iter()
        .find(|g| g.name == "magpie")?
        .name
        .clone();
    state.ax_agent_gateway_asked = true;
    Some(v1::AxAgentRequest {
        action: Action::UseGateway as i32,
        gateway,
        if_unset: true,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::menu_bar::tests as fixtures;

    fn save() -> v1::AxAgentRequest {
        v1::AxAgentRequest {
            action: Action::Save as i32,
            base_url: Some("https://api.anthropic.com".into()),
            auth: Some("x-api-key".into()),
            ..Default::default()
        }
    }

    fn change(action: Action, apps: &[&str]) -> v1::AxAgentRequest {
        // Endpoint fields and a key a list change must not carry on.
        v1::AxAgentRequest {
            action: action as i32,
            apps: apps.iter().map(|&app| app.into()).collect(),
            base_url: Some("https://gateway.example.com".into()),
            model: Some("model-1".into()),
            auth: Some("bearer".into()),
            api_key: "sk-test".into(),
            session_token: "token".into(),
            gateway: "magpie".into(),
            if_unset: true,
            allowlist_enabled: Some(true),
            recovery_images: Some(true),
        }
    }

    fn supported() -> v1::AxAgentStatus {
        v1::AxAgentStatus {
            supported: true,
            base_url: "https://api.anthropic.com".into(),
            auth: "x-api-key".into(),
            key_stored: true,
            apps: vec!["com.example.notes".into()],
            ..Default::default()
        }
    }

    /// Settings never set up are filled in from the first gateway found,
    /// once; set-up settings, unreadable ones and a phone never are.
    #[test]
    fn a_found_gateway_fills_in_unset_settings_once() {
        let catboss = v1::AxAgentGateway {
            name: "catboss".into(),
            label: "CatBoss".into(),
            base_url: "http://127.0.0.1:3425".into(),
        };
        let magpie = v1::AxAgentGateway {
            name: "magpie".into(),
            label: "Magpie".into(),
            base_url: "http://127.0.0.1:4000".into(),
        };
        let unset = v1::AxAgentStatus {
            key_stored: false,
            apps: Vec::new(),
            gateways: vec![catboss.clone(), magpie],
            ..supported()
        };
        let mut state = fixtures::desktop();
        state.ax_agent = unset.clone();
        assert_eq!(
            gateway_fill(&mut state),
            Some(v1::AxAgentRequest {
                action: Action::UseGateway as i32,
                gateway: "magpie".into(),
                if_unset: true,
                ..Default::default()
            })
        );
        assert_eq!(gateway_fill(&mut state), None);

        let set_up = [
            v1::AxAgentStatus {
                key_stored: true,
                ..unset.clone()
            },
            v1::AxAgentStatus {
                base_url: "https://gateway.example.com".into(),
                ..unset.clone()
            },
            v1::AxAgentStatus {
                settings: v1::ax_agent_status::Settings::StoreFailed as i32,
                ..unset.clone()
            },
            v1::AxAgentStatus {
                gateways: Vec::new(),
                ..unset.clone()
            },
            v1::AxAgentStatus {
                busy: true,
                ..unset.clone()
            },
            v1::AxAgentStatus {
                supported: false,
                ..unset.clone()
            },
        ];
        for status in set_up {
            let mut state = fixtures::desktop();
            state.ax_agent = status.clone();
            assert_eq!(gateway_fill(&mut state), None, "{status:?}");
            assert!(!state.ax_agent_gateway_asked);
        }
        let mut phone = State::new(true, Some("phone".into()));
        phone.ax_agent = unset;
        assert_eq!(gateway_fill(&mut phone), None);
    }

    /// ALLOW and REMOVE send only the apps named, as typed but trimmed,
    /// without blanks or repeats, and no endpoint fields.
    #[test]
    fn allow_and_remove_send_the_cleaned_apps() {
        let mut state = fixtures::desktop();
        let typed = [
            " com.example.notes ",
            "",
            "com.example.editor",
            "com.example.notes",
            "  ",
        ];
        for action in [Action::Allow, Action::Remove] {
            let sent = admit(&mut state, change(action, &typed)).expect("sent");
            assert_eq!(
                sent,
                v1::AxAgentRequest {
                    action: action as i32,
                    apps: vec!["com.example.notes".into(), "com.example.editor".into()],
                    ..Default::default()
                }
            );
        }
    }

    /// SAVE carries the endpoint, model, auth and key unchanged; the list
    /// is not its to change.
    #[test]
    fn a_save_passes_the_endpoint_and_key_unchanged() {
        let mut state = fixtures::desktop();
        let mut typed = save();
        typed.model = Some("claude-test".into());
        typed.api_key = "sk-test".into();
        let sent = admit(&mut state, typed.clone()).expect("sent");
        assert_eq!(sent, typed);
    }

    /// A phone's embedded core has no AX agent, and no shell may ask for a
    /// session token or end a session, nor send an action this build does
    /// not know.
    #[test]
    fn embedded_cores_sessions_and_unknown_actions_send_nothing() {
        let mut phone = State::new(true, Some("phone".into()));
        assert!(admit(&mut phone, v1::AxAgentRequest::default()).is_none());
        assert!(admit(&mut phone, save()).is_none());
        assert!(admit(&mut phone, change(Action::Allow, &["com.example.notes"])).is_none());

        let mut state = fixtures::desktop();
        let session = v1::AxAgentRequest {
            action: Action::Session as i32,
            ..Default::default()
        };
        assert!(admit(&mut state, session).is_none());
        let end_session = v1::AxAgentRequest {
            action: Action::EndSession as i32,
            session_token: "token".into(),
            ..Default::default()
        };
        assert!(admit(&mut state, end_session).is_none());
        let unknown = v1::AxAgentRequest {
            action: 99,
            ..Default::default()
        };
        assert!(admit(&mut state, unknown).is_none());
        assert!(state.toasts.is_empty());
        assert!(admit(&mut state, v1::AxAgentRequest::default()).is_some());
    }

    /// While a request runs, a refresh is skipped quietly and anything else
    /// says to wait; the outstanding request stays the only one.
    #[test]
    fn a_busy_page_skips_refreshes_and_asks_to_wait() {
        let mut state = fixtures::desktop();
        state.ax_agent.busy = true;
        assert!(admit(&mut state, v1::AxAgentRequest::default()).is_none());
        assert!(state.toasts.is_empty());
        let test = v1::AxAgentRequest {
            action: Action::Test as i32,
            ..Default::default()
        };
        assert!(admit(&mut state, test).is_none());
        assert_eq!(state.toasts.len(), 1);
        assert_eq!(state.toasts[0].text, t!(ax_agent::BUSY));
        assert!(state.ax_agent.busy);
    }

    /// The view carries musterd's answer with busy cleared and no session,
    /// and its message in the app's language.
    #[test]
    fn the_answer_is_projected_without_a_session() {
        let mut state = fixtures::desktop();
        state.ax_agent.busy = true;
        let (message, message_text) =
            muster_agent::display!(common::FAILED_WITH, error = "HTTP 401").split();
        let answer = v1::AxAgentStatus {
            message,
            message_text,
            busy: true,
            session: Some(v1::AxAgentSession {
                base_url: "http://127.0.0.1:1".into(),
                token: "token".into(),
                ..Default::default()
            }),
            ..supported()
        };
        apply_result(&mut state, Ok(answer), None);
        assert!(!state.ax_agent.busy);
        assert!(state.ax_agent.session.is_none());

        let view = crate::render::view_model(&state)
            .ax_agent
            .expect("projected");
        assert!(view.supported && view.key_stored && !view.busy);
        assert!(view.session.is_none());
        assert_eq!(view.apps, ["com.example.notes"]);
        assert_eq!(view.message, t!(common::FAILED_WITH, error = "HTTP 401"));
    }

    /// A failed request keeps the last settings, clears busy, and shows the
    /// failure rather than the last answer's message.
    #[test]
    fn a_failure_keeps_the_settings_and_replaces_the_message() {
        let mut state = fixtures::desktop();
        let (message, message_text) =
            muster_agent::display!(common::FAILED_WITH, error = "HTTP 401").split();
        state.ax_agent = v1::AxAgentStatus {
            message,
            message_text,
            busy: true,
            ..supported()
        };
        apply_result(
            &mut state,
            Err(Error::Unavailable("musterd is not running".into())),
            None,
        );
        let view = crate::render::view_model(&state)
            .ax_agent
            .expect("projected");
        assert!(view.supported && !view.busy);
        assert_eq!(view.apps, ["com.example.notes"]);
        assert!(
            view.message.contains("musterd is not running"),
            "{}",
            view.message
        );
        assert!(view.message_text.is_none());
    }

    /// A failed change shows the settings musterd holds after it: a key
    /// deleted before the failure no longer reads as saved.
    #[test]
    fn a_failed_change_shows_what_musterd_holds_now() {
        let mut state = fixtures::desktop();
        state.ax_agent = v1::AxAgentStatus {
            busy: true,
            ..supported()
        };
        let now = v1::AxAgentStatus {
            key_stored: false,
            base_url: "https://gateway.example.com".into(),
            message: "read".into(),
            session: Some(v1::AxAgentSession::default()),
            ..supported()
        };
        apply_result(
            &mut state,
            Err(Error::Unavailable("the keychain refused".into())),
            Some(now),
        );
        assert!(!state.ax_agent.busy && !state.ax_agent.key_stored);
        assert!(state.ax_agent.session.is_none());
        assert_eq!(state.ax_agent.base_url, "https://gateway.example.com");
        assert!(
            state.ax_agent.message.contains("the keychain refused"),
            "{}",
            state.ax_agent.message
        );
        assert!(state.ax_agent.message_text.is_none());
    }

    /// Every core projects the page's status; only a macOS musterd sets
    /// `supported`, and an embedded core never asks.
    #[test]
    fn an_unanswered_page_is_projected_unsupported() {
        for state in [fixtures::desktop(), State::new(true, Some("phone".into()))] {
            let view = crate::render::view_model(&state)
                .ax_agent
                .expect("projected");
            assert!(!view.supported && !view.busy && view.session.is_none());
        }
    }

    fn open_ax_agent(state: &mut State, ctx: &Ctx) {
        crate::update::intent(
            state,
            ctx,
            app::Intent {
                it: Some(It::OpenSettings(app::OpenSettings {
                    section: app::SettingsSection::AxAgent as i32,
                })),
            },
        );
    }

    /// Opening Settings asks this Mac's musterd for the page, as the voice
    /// input settings do, and the shell's intent reaches the same request: a save
    /// while that GET runs is asked to wait. A phone never asks.
    #[tokio::test]
    async fn opening_settings_asks_musterd_for_the_page() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = fixtures::context(dir.path()).await;

        let mut state = fixtures::desktop();
        state.screen = Screen::Agents;
        open_ax_agent(&mut state, &ctx);
        assert_eq!(state.screen, Screen::Settings);
        assert!(state.ax_agent.busy, "a GET is outstanding");
        assert!(crate::render::view_model(&state).ax_agent.unwrap().busy);
        crate::update::intent(
            &mut state,
            &ctx,
            app::Intent {
                it: Some(It::AxAgent(save())),
            },
        );
        assert_eq!(state.toasts.len(), 1);

        let mut phone = State::new(true, Some("phone".into()));
        phone.screen = Screen::Agents;
        open_ax_agent(&mut phone, &ctx);
        assert_eq!(phone.screen, Screen::Settings);
        assert!(!phone.ax_agent.busy);
    }
}
