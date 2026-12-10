//! Text a daemon names from the catalog (ADR 0412 slice 3). The daemon sends
//! a name and its English; this app shows the name in its own language, and
//! the English only when this build does not know the name.

use muster_agent::display_text::rendered;
use muster_proto::{app, v1};

fn put(plain: &mut String, text: Option<&v1::DisplayText>) {
    if let Some(shown) = rendered(text) {
        *plain = shown;
    }
}

/// An operation's result, as toasts and cards quote it.
pub(crate) fn op_result(result: &mut v1::OpResult) {
    put(&mut result.message, result.text.as_ref());
}

/// Every daemon message a view carries, rendered for this app. Applied to
/// the finished view, so app-core decides on the daemon's English and only
/// the shell sees the person's language.
pub(crate) fn view(vm: &mut app::ViewModel) {
    if let Some(chat) = &mut vm.chat {
        let queued = chat.queue.iter_mut().flat_map(|q| q.messages.iter_mut());
        for pending in chat.interactions.iter_mut().chain(queued) {
            questions(&mut pending.questions);
        }
        for block in &mut chat.timeline {
            for message in block.message.iter_mut().chain(block.activity.iter_mut()) {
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

fn questions(questions: &mut [v1::InteractionQuestion]) {
    for question in questions {
        put(&mut question.header, question.header_text.as_ref());
        for option in &mut question.options {
            put(&mut option.description, option.description_text.as_ref());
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
}
