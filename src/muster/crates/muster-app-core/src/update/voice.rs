use super::*;

/// Voice input's settings (ADR 0377). They live with the runtime this shell
/// talks to: musterd on a desktop, the embedded core on a phone. The API key
/// goes out once and never comes back.
pub(super) fn request(state: &mut State, ctx: &Ctx, request: v1::VoiceInputRequest) {
    if state.voice_input.busy {
        // A refresh while a save or test runs is simply skipped.
        if request.action != v1::voice_input_request::Action::Get as i32 {
            state.toast("正在处理上一个请求，请稍候", true);
        }
        return;
    }
    state.voice_input.busy = true;
    let client = ctx.backend.local().clone();
    spawn(ctx, async move {
        let result = match unary(&client, Req::VoiceInput(request)).await {
            Ok(Resp::VoiceInput(status)) => Ok(status),
            Ok(_) => Err(unexpected()),
            Err(error) => Err(error),
        };
        Msg::VoiceInput(result)
    });
}

pub(super) fn apply_result(state: &mut State, result: Result<v1::VoiceInputStatus, Error>) {
    state.voice_input.busy = false;
    match result {
        Ok(status) => state.voice_input = status,
        Err(error) => state.voice_input.message = error.to_string(),
    }
}

/// Whether the open chat's composer offers the microphone.
pub(crate) fn available(state: &State) -> bool {
    let status = &state.voice_input;
    status.supported && status.enabled && status.key_stored
}

/// Whether this device could record but has no service set up yet: the
/// composer still shows the microphone, as the way into the voice settings
/// (ADR 0389), rather than hiding it until someone finds Settings.
pub(crate) fn needs_setup(state: &State) -> bool {
    state.voice_input.supported && !available(state)
}

/// One recording from the open chat's composer. The answer is kept only
/// for the chat (and draft) it was recorded in.
pub(super) fn transcribe(state: &mut State, ctx: &Ctx, t: app::VoiceTranscribe) {
    let on = available(state);
    let Some(chat) = &mut state.chat else { return };
    if t.id.is_empty() || t.id.len() > 128 {
        return;
    }
    if !on {
        chat.voice = app::ComposerVoiceView {
            transcript_id: t.id,
            error: "Turn voice input on in Settings first".into(),
            ..Default::default()
        };
        return;
    }
    if chat.voice.transcribing {
        chat.voice.error = "Still transcribing the last recording".into();
        return;
    }
    if t.audio.is_empty() || t.audio.len() > muster_agent::voice::MAX_AUDIO {
        chat.voice = app::ComposerVoiceView {
            transcript_id: t.id,
            error: "The recording is empty or too long".into(),
            ..Default::default()
        };
        return;
    }
    chat.voice = app::ComposerVoiceView {
        transcribing: true,
        transcript_id: t.id.clone(),
        ..Default::default()
    };
    let (device, session) = (chat.device.clone(), chat.session.id.clone());
    let client = ctx.backend.local().clone();
    let id = t.id;
    spawn(ctx, async move {
        let request = Req::Transcribe(v1::TranscribeRequest {
            audio: t.audio,
            media_type: t.media_type,
        });
        let result = match unary(&client, request).await {
            Ok(Resp::Transcript(transcript)) => Ok(transcript.text),
            Ok(_) => Err(unexpected()),
            Err(error) => Err(error),
        };
        Msg::Transcript {
            device,
            session,
            id,
            result,
        }
    });
}

pub(super) fn apply_transcript(
    state: &mut State,
    device: String,
    session: String,
    id: String,
    result: Result<String, Error>,
) {
    let Some(chat) = &mut state.chat else { return };
    let mode = chat.session.mode.clone();
    if !same_conversation(chat, &device, &session, &mode) || chat.voice.transcript_id != id {
        return;
    }
    chat.voice.transcribing = false;
    match result {
        Ok(text) if text.is_empty() => chat.voice.error = "No speech was recognized".into(),
        Ok(text) => {
            chat.voice.text = text;
            chat.voice.error.clear();
        }
        Err(error) => chat.voice.error = error.to_string(),
    }
}

/// The voice slot a chat opened again keeps: its own conversation's, so a
/// transcript in flight still reaches the composer that waits for it.
pub(super) fn carried(
    state: &State,
    device: &str,
    session: &str,
    mode: &str,
) -> app::ComposerVoiceView {
    state
        .chat
        .as_ref()
        .filter(|chat| same_conversation(chat, device, session, mode))
        .map(|chat| chat.voice.clone())
        .unwrap_or_default()
}

/// The same session on the same host; a desktop Chat is one conversation
/// on whichever Mac shows it.
fn same_conversation(chat: &crate::state::Chat, device: &str, session: &str, mode: &str) -> bool {
    chat.session.id == session && (chat.device == device || mode == "chat")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(state: &mut State) {
        state.chat = Some(crate::state::Chat {
            device: "dev".into(),
            session: v1::AgentSession {
                id: "s1".into(),
                ..Default::default()
            },
            ..Default::default()
        });
    }

    #[test]
    fn a_transcript_reaches_only_the_recording_it_answers() {
        let mut state = State::new(false, Some("host".into()));
        chat(&mut state);
        state.chat.as_mut().unwrap().voice = app::ComposerVoiceView {
            transcribing: true,
            transcript_id: "r1".into(),
            ..Default::default()
        };
        // Another chat's or an older recording's answer is dropped.
        apply_transcript(
            &mut state,
            "dev".into(),
            "s2".into(),
            "r1".into(),
            Ok("x".into()),
        );
        apply_transcript(
            &mut state,
            "dev".into(),
            "s1".into(),
            "r0".into(),
            Ok("x".into()),
        );
        assert!(state.chat.as_ref().unwrap().voice.transcribing);
        apply_transcript(
            &mut state,
            "dev".into(),
            "s1".into(),
            "r1".into(),
            Ok("你好".into()),
        );
        let voice = &state.chat.as_ref().unwrap().voice;
        assert!(!voice.transcribing);
        assert_eq!(voice.text, "你好");
        assert!(voice.error.is_empty());
        let mut state2 = State::new(false, Some("host".into()));
        chat(&mut state2);
        state2.chat.as_mut().unwrap().voice.transcript_id = "r2".into();
        apply_transcript(
            &mut state2,
            "dev".into(),
            "s1".into(),
            "r2".into(),
            Err(Error::Unavailable(
                "the speech-to-text service refused the API key".into(),
            )),
        );
        assert!(
            state2
                .chat
                .as_ref()
                .unwrap()
                .voice
                .error
                .contains("refused")
        );
    }

    /// Reopening the same chat keeps a recording in flight, so its words
    /// still arrive; another chat starts with an empty slot.
    #[test]
    fn a_reopened_chat_keeps_its_recording_in_flight() {
        let mut state = State::new(false, Some("host".into()));
        chat(&mut state);
        state.chat.as_mut().unwrap().voice = app::ComposerVoiceView {
            transcribing: true,
            transcript_id: "r1".into(),
            ..Default::default()
        };
        assert_eq!(carried(&state, "dev", "s1", "agent").transcript_id, "r1");
        assert!(
            carried(&state, "dev", "s2", "agent")
                .transcript_id
                .is_empty()
        );
        assert!(
            carried(&state, "other", "s1", "agent")
                .transcript_id
                .is_empty()
        );
        // A desktop Chat moved to another Mac is the same conversation.
        assert_eq!(carried(&state, "other", "s1", "chat").transcript_id, "r1");
        let moved = state.chat.as_mut().unwrap();
        moved.session.mode = "chat".into();
        moved.device = "other".into();
        apply_transcript(
            &mut state,
            "dev".into(),
            "s1".into(),
            "r1".into(),
            Ok("hi".into()),
        );
        assert_eq!(state.chat.as_ref().unwrap().voice.text, "hi");
    }

    #[test]
    fn the_microphone_is_offered_only_when_voice_input_is_configured() {
        let mut state = State::new(false, Some("host".into()));
        assert!(!available(&state));
        state.voice_input = v1::VoiceInputStatus {
            supported: true,
            enabled: true,
            key_stored: false,
            ..Default::default()
        };
        assert!(!available(&state));
        state.voice_input.key_stored = true;
        assert!(available(&state));
    }
}
