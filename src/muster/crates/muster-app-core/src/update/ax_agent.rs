//! Settings › Integrations › AX agent (ADR 0534 D5): the LLM endpoint the
//! AX agent addon reaches through musterd's loopback gateway, and the apps
//! it may drive. The settings live with this Mac's musterd, as the vision
//! settings do (ADR 0116): the API key goes out once in SAVE and never comes
//! back, and a shell never asks for a session, whose token is the addon's.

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
    let client = ctx.backend.local().clone();
    spawn(ctx, async move {
        let result = match unary(&client, Req::AxAgent(request)).await {
            Ok(Resp::AxAgent(status)) => Ok(status),
            Ok(_) => Err(unexpected()),
            Err(error) => Err(error),
        };
        Msg::AxAgent(result)
    });
}

/// The request to send to the local musterd, or None. An embedded (phone)
/// core has no AX agent, and SESSION is the addon's, through `muster ax
/// session`: a token never reaches the app. A refresh while a request runs
/// is skipped; any other request says to wait.
fn admit(state: &mut State, mut request: v1::AxAgentRequest) -> Option<v1::AxAgentRequest> {
    if state.embedded {
        return None;
    }
    let action = Action::try_from(request.action).ok()?;
    if action == Action::Session {
        return None;
    }
    if state.ax_agent.busy {
        if action != Action::Get {
            state.toast(t!(ax_agent::BUSY), true);
        }
        return None;
    }
    if action == Action::Save && request.replace_apps {
        request.apps = listed(&request.apps);
    }
    Some(request)
}

/// The owner's app list as typed: trimmed, without blanks or repeats, in
/// the owner's order. musterd decides which bundle ids it accepts.
fn listed(apps: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    apps.iter()
        .map(|app| app.trim())
        .filter(|app| !app.is_empty() && seen.insert(*app))
        .map(str::to_owned)
        .collect()
}

pub(super) fn apply_result(state: &mut State, result: Result<v1::AxAgentStatus, Error>) {
    state.ax_agent.busy = false;
    match result {
        Ok(mut status) => {
            status.busy = false;
            // Only SESSION answers with a token, and this core never asks
            // for one; the view carries none whatever musterd sends.
            status.session = None;
            state.ax_agent = status;
        }
        Err(error) => {
            // The failure replaces the last answer's text, which would
            // otherwise be rendered over it (daemon_text::view).
            state.ax_agent.message = error.shown();
            state.ax_agent.message_text = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::menu_bar::tests as fixtures;

    fn save(apps: &[&str], replace_apps: bool) -> v1::AxAgentRequest {
        v1::AxAgentRequest {
            action: Action::Save as i32,
            base_url: "https://api.anthropic.com".into(),
            auth: "x-api-key".into(),
            apps: apps.iter().map(|&app| app.into()).collect(),
            replace_apps,
            ..Default::default()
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

    /// Saving the list sends the whole list, as typed but trimmed, without
    /// blanks or repeats; the endpoint fields and the key pass unchanged.
    #[test]
    fn a_list_save_sends_the_whole_cleaned_list() {
        let mut state = fixtures::desktop();
        let mut typed = save(
            &[
                " com.example.notes ",
                "",
                "com.example.editor",
                "com.example.notes",
                "  ",
            ],
            true,
        );
        typed.api_key = "sk-test".into();
        let sent = admit(&mut state, typed).expect("sent");
        assert_eq!(sent.apps, ["com.example.notes", "com.example.editor"]);
        assert!(sent.replace_apps);
        assert_eq!(sent.base_url, "https://api.anthropic.com");
        assert_eq!(sent.auth, "x-api-key");
        assert_eq!(sent.api_key, "sk-test");

        // Without replace_apps the list is musterd's to keep: untouched.
        let sent = admit(&mut state, save(&[" a "], false)).expect("sent");
        assert_eq!(sent.apps, [" a "]);
        // An empty list is a list: every app removed.
        let sent = admit(&mut state, save(&[], true)).expect("sent");
        assert!(sent.apps.is_empty() && sent.replace_apps);
    }

    /// A phone's embedded core has no AX agent, and no shell may ask for a
    /// session token, nor send an action this build does not know.
    #[test]
    fn embedded_cores_session_and_unknown_actions_send_nothing() {
        let mut phone = State::new(true, Some("phone".into()));
        assert!(admit(&mut phone, v1::AxAgentRequest::default()).is_none());
        assert!(admit(&mut phone, save(&["com.example.notes"], true)).is_none());

        let mut state = fixtures::desktop();
        let session = v1::AxAgentRequest {
            action: Action::Session as i32,
            ..Default::default()
        };
        assert!(admit(&mut state, session).is_none());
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
        apply_result(&mut state, Ok(answer));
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

    fn open_integrations(state: &mut State, ctx: &Ctx) {
        crate::update::intent(
            state,
            ctx,
            app::Intent {
                it: Some(It::OpenSettings(app::OpenSettings {
                    section: app::SettingsSection::Integrations as i32,
                })),
            },
        );
    }

    /// Opening Settings asks this Mac's musterd for the page, as the vision
    /// settings do, and the shell's intent reaches the same request: a save
    /// while that GET runs is asked to wait. A phone never asks.
    #[tokio::test]
    async fn opening_settings_asks_musterd_for_the_page() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = fixtures::context(dir.path()).await;

        let mut state = fixtures::desktop();
        state.screen = Screen::Agents;
        open_integrations(&mut state, &ctx);
        assert_eq!(state.screen, Screen::Settings);
        assert!(state.ax_agent.busy, "a GET is outstanding");
        assert!(crate::render::view_model(&state).ax_agent.unwrap().busy);
        crate::update::intent(
            &mut state,
            &ctx,
            app::Intent {
                it: Some(It::AxAgent(save(&["com.example.notes"], true))),
            },
        );
        assert_eq!(state.toasts.len(), 1);

        let mut phone = State::new(true, Some("phone".into()));
        phone.screen = Screen::Agents;
        open_integrations(&mut phone, &ctx);
        assert_eq!(phone.screen, Screen::Settings);
        assert!(!phone.ax_agent.busy);
    }
}
