//! Text a daemon names from the catalog (archived ADR 0412 slice 3). The daemon sends
//! a name and its English; this app shows the name in its own language, and
//! the English only when this build does not know the name.

use muster_agent::display_text::rendered;
use muster_proto::{app, v1};

fn put(plain: &mut String, text: Option<&v1::DisplayText>) {
    if let Some(shown) = rendered(text) {
        *plain = shown;
    }
}

/// What a person sees for an error: a message the daemon named, in this
/// app's language, otherwise the error's English as before.
pub(crate) trait Shown {
    fn shown(&self) -> String;
}

impl Shown for crate::Error {
    fn shown(&self) -> String {
        rendered(self.message().named.as_deref()).unwrap_or_else(|| self.to_string())
    }
}

impl Shown for muster_rpc::Error {
    fn shown(&self) -> String {
        match self {
            muster_rpc::Error::Remote {
                text: Some(text), ..
            } => rendered(Some(text)).unwrap_or_else(|| self.to_string()),
            _ => self.to_string(),
        }
    }
}

impl Shown for String {
    fn shown(&self) -> String {
        self.clone()
    }
}

/// The embedded daemon's error (phones run musterd in the app).
impl Shown for musterd::Error {
    fn shown(&self) -> String {
        rendered(self.named().as_ref()).unwrap_or_else(|| self.to_string())
    }
}

/// The agent service's error, raised in-process on phones.
impl Shown for muster_agent::Error {
    fn shown(&self) -> String {
        rendered(self.named().as_ref()).unwrap_or_else(|| self.to_string())
    }
}

/// Errors that carry no catalog text yet, shown as before.
macro_rules! shown_as_english {
    ($($error:ty),+) => {
        $(impl Shown for $error {
            fn shown(&self) -> String {
                self.to_string()
            }
        })+
    };
}
shown_as_english!(muster_core::Error, std::io::Error);

/// An operation's result, as toasts and cards quote it.
pub(crate) fn op_result(result: &mut v1::OpResult) {
    put(&mut result.message, result.text.as_ref());
}

/// A transcript message Muster wrote itself (a Claude card body). Rendered
/// before the timeline splits message text into parts.
pub(crate) fn message(message: &mut v1::AgentMessage) {
    put(&mut message.text, message.text_text.as_ref());
}

/// Every daemon message a view carries, rendered for this app. Applied to
/// the finished view, so app-core decides on the daemon's English and only
/// the shell sees the person's language.
pub(crate) fn view(vm: &mut app::ViewModel) {
    if let Some(chat) = &mut vm.chat {
        let queued = chat.queue.iter_mut().flat_map(|q| q.messages.iter_mut());
        for pending in chat.interactions.iter_mut().chain(queued) {
            questions(&mut pending.questions);
            actions(pending);
        }
        for block in &mut chat.timeline {
            for message in block.message.iter_mut().chain(block.activity.iter_mut()) {
                self::message(message);
                questions(&mut message.questions);
                if let Some(cache) = message.usage.as_mut().and_then(|u| u.cache_expiry.as_mut()) {
                    put(&mut cache.label, cache.label_text.as_ref());
                    put(&mut cache.detail, cache.detail_text.as_ref());
                }
            }
        }
        if let Some(options) = &mut chat.chat_options {
            put(&mut options.note, options.note_text.as_ref());
        }
    }
    if let Some(blackout) = vm.device_actions.as_mut().and_then(|d| d.blackout.as_mut()) {
        put(&mut blackout.status, blackout.status_text.as_ref());
    }
    if let Some(browser) = vm.browser.as_mut().and_then(|b| b.status.as_mut()) {
        put(&mut browser.message, browser.message_text.as_ref());
    }
    if let Some(vision) = &mut vm.vision {
        put(&mut vision.message, vision.message_text.as_ref());
    }
    if let Some(ax_agent) = &mut vm.ax_agent {
        put(&mut ax_agent.message, ax_agent.message_text.as_ref());
    }
    if let Some(voice) = &mut vm.voice_input {
        put(&mut voice.message, voice.message_text.as_ref());
        for preset in &mut voice.presets {
            put(&mut preset.label, preset.label_text.as_ref());
            put(&mut preset.hint, preset.hint_text.as_ref());
        }
    }
    if let Some(multica) = &mut vm.multica {
        put(&mut multica.message, multica.message_text.as_ref());
        if let Some(installation) = &mut multica.installation {
            put(&mut installation.stage, installation.stage_text.as_ref());
        }
        for route in &mut multica.routes {
            put(&mut route.effective, route.effective_text.as_ref());
            put(&mut route.message, route.message_text.as_ref());
            for choice in &mut route.choices {
                put(&mut choice.title, choice.title_text.as_ref());
                put(&mut choice.detail, choice.detail_text.as_ref());
            }
        }
    }
    if let Some(page) = &mut vm.multica_page {
        for choice in &mut page.status_choices {
            let name = format!("multica_daemon.status_{}", choice.key);
            if let Some(title) = muster_i18n::render(&name, &[]) {
                choice.title = title;
            }
        }
    }
    if let Some(workspace) = &mut vm.multica_workspace {
        let remote = workspace
            .devices
            .iter_mut()
            .filter_map(|d| d.service.as_mut());
        for service in remote.chain(workspace.local_service.as_mut()) {
            put(&mut service.message, service.message_text.as_ref());
        }
    }
}

/// The options a shell shows: the daemon's actions with their labels in this
/// app's language, or, from a daemon that sends none (and for options a
/// provider worded), each option as itself.
fn actions(pending: &mut v1::PendingInteraction) {
    if pending.actions.is_empty() {
        pending.actions = pending
            .options
            .iter()
            .map(|option| v1::InteractionAction {
                id: option.clone(),
                label: option.clone(),
                ..Default::default()
            })
            .collect();
    }
    for action in &mut pending.actions {
        put(&mut action.label, action.label_text.as_ref());
    }
}

fn questions(questions: &mut [v1::InteractionQuestion]) {
    for question in questions {
        put(&mut question.header, question.header_text.as_ref());
        for option in &mut question.options {
            put(&mut option.description, option.description_text.as_ref());
            let action = option.id.strip_prefix("action:");
            if let Some(key) = action.and_then(muster_agent::claude_cards::action_label) {
                option.label = muster_i18n::text(key).to_owned();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use muster_agent::display;

    #[test]
    fn views_show_named_text_and_keep_text_this_build_cannot_render() {
        let (note, note_text) = display!(chat_options::CLI_NO_EFFORT).split();
        let mut vm = app::ViewModel {
            chat: Some(app::ChatView {
                chat_options: Some(v1::AgentChatOptions {
                    note: "stale".into(),
                    note_text,
                    ..Default::default()
                }),
                interactions: vec![v1::PendingInteraction {
                    questions: vec![v1::InteractionQuestion {
                        header: "from a newer daemon".into(),
                        header_text: Some(v1::DisplayText {
                            key: "claude_cards.not_in_this_build".into(),
                            ..Default::default()
                        }),
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        };
        view(&mut vm);
        let chat = vm.chat.unwrap();
        assert_eq!(chat.chat_options.unwrap().note, note);
        assert_eq!(
            chat.interactions[0].questions[0].header,
            "from a newer daemon"
        );
    }

    #[test]
    fn voice_presets_show_their_named_label_and_hint() {
        let (hint, hint_text) = display!(voice::HINT_DEEPSEEK).split();
        let (label, label_text) = display!(voice::PRESET_CUSTOM).split();
        let mut vm = app::ViewModel {
            voice_input: Some(v1::VoiceInputStatus {
                presets: vec![
                    v1::VoiceInputPreset {
                        id: "deepseek".into(),
                        hint: "older wording".into(),
                        hint_text,
                        ..Default::default()
                    },
                    v1::VoiceInputPreset {
                        id: "custom".into(),
                        label: "older label".into(),
                        label_text,
                        hint: "from a daemon that names nothing".into(),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }),
            ..Default::default()
        };
        view(&mut vm);
        let presets = vm.voice_input.unwrap().presets;
        assert_eq!(presets[0].hint, hint);
        assert_eq!(presets[1].label, label);
        assert_eq!(presets[1].hint, "from a daemon that names nothing");
    }

    #[test]
    fn a_result_quotes_its_named_message() {
        let (message, text) = display!(send::USER_CONFIRMED_NO_RECEIPT).split();
        let mut result = v1::OpResult {
            message: "older wording".into(),
            text,
            ..Default::default()
        };
        op_result(&mut result);
        assert_eq!(result.message, message);
    }

    /// A refusal the daemon named shows in this app's language; the English
    /// stays what code compares, and an older daemon's refusal shows as before.
    #[test]
    fn a_named_refusal_shows_in_this_app() {
        let error: crate::Error = muster_rpc::Error::Remote {
            code: v1::error::Code::Invalid,
            message: "invalid: Empty terminal ID".into(),
            text: display!(daemon_errors::EMPTY_TERMINAL_ID)
                .display_text()
                .map(Box::new),
        }
        .into();
        assert!(matches!(&error, crate::Error::Invalid(_)));
        assert!(error.to_string().ends_with("invalid: Empty terminal ID"));
        assert_eq!(
            error.shown(),
            muster_i18n::t!(daemon_errors::EMPTY_TERMINAL_ID)
        );
        let older: crate::Error = muster_rpc::Error::Remote {
            code: v1::error::Code::Invalid,
            message: "invalid: Empty terminal ID".into(),
            text: None,
        }
        .into();
        assert_eq!(older.shown(), older.to_string());
    }

    /// Shells read only `actions`: named ones render in this app's
    /// language, and options a daemon sent alone become actions as worded.
    #[test]
    fn interaction_actions_show_in_this_app_and_fill_in_for_older_daemons() {
        let (label, label_text) = display!(interactions::QUEUE_DELETE).split();
        let mut named = v1::PendingInteraction {
            options: vec!["Delete".into()],
            actions: vec![v1::InteractionAction {
                id: "Delete".into(),
                label,
                role: v1::interaction_action::Role::Destructive as i32,
                label_text,
            }],
            ..Default::default()
        };
        actions(&mut named);
        assert_eq!(named.actions[0].id, "Delete");
        assert_eq!(
            named.actions[0].label,
            muster_i18n::t!(interactions::QUEUE_DELETE)
        );
        let mut worded = v1::PendingInteraction {
            options: vec!["Yes".into(), "No".into()],
            ..Default::default()
        };
        actions(&mut worded);
        let shown: Vec<(&str, &str)> = worded
            .actions
            .iter()
            .map(|a| (a.id.as_str(), a.label.as_str()))
            .collect();
        assert_eq!(shown, [("Yes", "Yes"), ("No", "No")]);
    }

    #[test]
    fn card_bodies_and_action_labels_show_in_this_app() {
        use muster_i18n::t;
        let (text, text_text) = muster_agent::display_text::keyed_with(
            muster_i18n::k::claude_cards::PROPOSAL_BODY,
            &[("detail", "Work".to_owned())],
            &[
                ("title", display!(claude_cards::TASK)),
                ("status", display!(claude_cards::PROPOSAL_WAITING)),
            ],
        )
        .split();
        let mut card = v1::AgentMessage {
            text,
            text_text,
            ..Default::default()
        };
        message(&mut card);
        assert_eq!(
            card.text,
            t!(
                claude_cards::PROPOSAL_BODY,
                title = t!(claude_cards::TASK),
                status = t!(claude_cards::PROPOSAL_WAITING),
                detail = "Work"
            )
        );
        let mut asked = vec![v1::InteractionQuestion {
            options: vec![
                v1::QuestionOption {
                    id: "action:commit".into(),
                    label: "Commit".into(),
                    ..Default::default()
                },
                v1::QuestionOption {
                    id: "0".into(),
                    label: "Wait here".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }];
        questions(&mut asked);
        assert_eq!(asked[0].options[0].label, t!(claude_cards::ACTION_COMMIT));
        assert_eq!(asked[0].options[1].label, "Wait here");
    }
}
