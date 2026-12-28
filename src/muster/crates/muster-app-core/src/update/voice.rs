use super::*;
use crate::daemon_text::Shown;
use muster_agent::voice::{self as rules, Format};
use muster_i18n::t;
use std::collections::HashMap;

/// Apple's server may recognize a language this device cannot recognize on
/// its own; every language it can stays on the device (ADR 0010).
const SERVER_FALLBACK: bool = true;

/// Voice input's state besides the settings themselves (ADR 0010).
#[derive(Debug, Default)]
pub struct Runtime {
    /// `State::voice_input` holds the runtime's answer, not the default a
    /// failed or missing request leaves.
    loaded: bool,
    /// The last request failed before the runtime ever answered: ask again
    /// when a chat opens or the app reconnects.
    retry: bool,
    /// The recordings the shell's own recognizer is working on, by effect.
    speech: HashMap<u64, Pending>,
    /// Recognition on Apple's server was already disclosed in this run.
    server_noticed: bool,
}

/// The conversation and recording one recognition answers.
#[derive(Debug)]
struct Pending {
    device: String,
    session: String,
    id: String,
    locale: String,
}

/// What the on-device recognizer heard.
#[derive(Debug, PartialEq)]
struct Heard {
    text: String,
    on_device: bool,
}

/// Voice input's settings (ADR 0010). They live with the runtime this shell
/// talks to: musterd on a desktop, the embedded core on a phone. The API key
/// goes out once and never comes back.
pub(super) fn request(state: &mut State, ctx: &Ctx, request: v1::VoiceInputRequest) {
    if state.voice_input.busy {
        // A refresh while a save or test runs is simply skipped.
        if request.action != v1::voice_input_request::Action::Get as i32 {
            state.toast(t!(voice::BUSY), true);
        }
        return;
    }
    let request = for_host(state, request);
    state.voice_input.busy = true;
    let client = ctx.backend.local().clone();
    spawn(
        ctx,
        async move { Msg::VoiceInput(call(&client, request).await) },
    );
}

/// "On" without a service, for a host that recognizes speech itself. The
/// runtime turns nothing on without a service and its key, so what it keeps
/// is the state of a new device, which counts as on ([`on_for_host`]).
pub(super) fn for_host(state: &State, request: v1::VoiceInputRequest) -> v1::VoiceInputRequest {
    let service = Format::parse(&request.api_format).is_ok_and(|f| !f.on_device());
    let nothing = request.base_url.trim().is_empty() && request.api_key.is_empty();
    let save = request.action == v1::voice_input_request::Action::Save as i32;
    if save && request.enabled && service && nothing && !rules::ON_DEVICE && gateway_asr(state) {
        return v1::VoiceInputRequest {
            action: request.action,
            api_format: request.api_format,
            ..Default::default()
        };
    }
    request
}

pub(super) async fn call(
    client: &Client,
    request: v1::VoiceInputRequest,
) -> Result<v1::VoiceInputStatus, Error> {
    match unary(client, Req::VoiceInput(request)).await {
        Ok(Resp::VoiceInput(status)) => Ok(status),
        Ok(_) => Err(unexpected()),
        Err(error) => Err(error),
    }
}

/// Asks for the settings again when the runtime has not answered yet: a
/// desktop's musterd may still be starting when the app's first request
/// goes out, and the composer shows no microphone until it answers.
pub(super) fn ensure_loaded(state: &mut State, ctx: &Ctx) {
    if wants_reload(state) {
        request(state, ctx, v1::VoiceInputRequest::default());
    }
}

fn wants_reload(state: &State) -> bool {
    state.voice_runtime.retry && !state.voice_input.busy
}

pub(super) fn apply_result(state: &mut State, result: Result<v1::VoiceInputStatus, Error>) {
    state.voice_input.busy = false;
    match result {
        Ok(status) => {
            state.voice_input = status;
            state.voice_runtime.loaded = true;
            state.voice_runtime.retry = false;
        }
        Err(error) => {
            // The last answer's own text would be shown in its place.
            state.voice_input.message = error.shown();
            state.voice_input.message_text = None;
            state.voice_runtime.retry = !state.voice_runtime.loaded;
        }
    }
}

/// The provider the runtime reported; an unknown name (a newer runtime's)
/// is a service.
fn format(state: &State) -> Option<Format> {
    Format::parse(&state.voice_input.api_format).ok()
}

pub(crate) fn gateway_asr(state: &State) -> bool {
    super::translation::asr(state).is_some()
}

/// Whether the recording is recognized by this device's shell (ADR 0010).
pub(crate) fn on_device(state: &State) -> bool {
    !gateway_asr(state) && rules::ON_DEVICE && format(state).is_some_and(Format::on_device)
}

/// Whether the owner has voice input on for a host that recognizes speech
/// itself. Without an on-device recognizer it starts off, and turning it on
/// needs a service of this device's own, which the host's route makes
/// unnecessary: only an owner who set one up can have turned it off.
fn on_for_host(state: &State) -> bool {
    let status = &state.voice_input;
    status.enabled || !rules::ON_DEVICE && status.base_url.is_empty()
}

/// Whether the open chat's composer offers the microphone.
pub(crate) fn available(state: &State) -> bool {
    if gateway_asr(state) {
        return on_for_host(state);
    }
    let status = &state.voice_input;
    let ready = match format(state) {
        Some(format) if format.on_device() => rules::ON_DEVICE,
        _ => status.key_stored && !super::translation::host_routed(state),
    };
    status.supported && status.enabled && ready
}

/// Whether this device could record but has no service set up yet: the
/// composer still shows the microphone, as the way into the voice settings
/// (ADR 0020), rather than hiding it until someone finds Settings. Not
/// where those settings cannot help: a chat whose host has no speech route,
/// on a device with no recognizer of its own.
pub(crate) fn needs_setup(state: &State) -> bool {
    let settings_help = rules::ON_DEVICE
        || super::translation::asr(state).is_some()
        || !super::translation::host_routed(state);
    state.voice_input.supported && !available(state) && settings_help
}

/// One recording from the open chat's composer. The answer is kept only
/// for the chat (and draft) it was recorded in.
pub(super) fn transcribe(state: &mut State, ctx: &Ctx, t: app::VoiceTranscribe) {
    let gateway = super::translation::asr(state);
    let on = available(state);
    let local = on_device(state);
    let locale = rules::recognition_locale(&state.voice_input.language, muster_i18n::locale());
    let Some(chat) = &mut state.chat else { return };
    if t.id.is_empty() || t.id.len() > 128 {
        return;
    }
    if !on {
        chat.voice = app::ComposerVoiceView {
            transcript_id: t.id,
            error: t!(voice::TURN_ON_FIRST),
            ..Default::default()
        };
        return;
    }
    if chat.voice.transcribing {
        chat.voice.error = t!(voice::STILL_TRANSCRIBING);
        return;
    }
    if t.audio.is_empty() || t.audio.len() > rules::MAX_AUDIO {
        chat.voice = app::ComposerVoiceView {
            transcript_id: t.id,
            error: t!(voice::RECORDING_EMPTY_OR_LONG),
            ..Default::default()
        };
        return;
    }
    let extension = if local {
        match rules::on_device_extension(&t.media_type) {
            Ok(extension) => Some(extension),
            Err(error) => {
                chat.voice = app::ComposerVoiceView {
                    transcript_id: t.id,
                    error: t!(voice::SPEECH_FAILED, error = error),
                    ..Default::default()
                };
                return;
            }
        }
    } else {
        None
    };
    chat.voice = app::ComposerVoiceView {
        transcribing: true,
        transcript_id: t.id.clone(),
        ..Default::default()
    };
    let (device, session) = (chat.device.clone(), chat.session.id.clone());
    if let Some(extension) = extension {
        // The shell's own recognizer, in the locale chosen here (ADR 0010).
        let effect_id = effect(
            state,
            ctx,
            EffectKind::Speech,
            app::effect::Ef::TranscribeSpeech(app::TranscribeSpeech {
                audio: t.audio,
                file_extension: extension.into(),
                locale: locale.clone(),
                server_fallback: SERVER_FALLBACK,
                timeout_ms: u32::try_from(rules::BUDGET.as_millis()).unwrap_or(u32::MAX),
            }),
        );
        state.voice_runtime.speech.insert(
            effect_id,
            Pending {
                device,
                session,
                id: t.id,
                locale,
            },
        );
        return;
    }
    let backend = ctx.backend.clone();
    let local_id = state.self_id.clone();
    let provider = chat.session.provider.clone();
    let id = t.id;
    spawn(ctx, async move {
        let recording = v1::TranscribeRequest {
            audio: t.audio,
            media_type: t.media_type,
        };
        let result = if let Some(revision) = gateway {
            async {
                let client = backend.client_for(&device, &local_id).await?;
                super::translation::call(
                    &client,
                    v1::LlmRequest {
                        action: v1::llm_request::Action::Transcribe as i32,
                        revision,
                        provider,
                        recording: Some(recording),
                        ..Default::default()
                    },
                )
                .await
                .map(|r| r.text)
            }
            .await
        } else {
            match unary(&backend.local(), Req::Transcribe(recording)).await {
                Ok(Resp::Transcript(transcript)) => Ok(transcript.text),
                Ok(_) => Err(unexpected()),
                Err(error) => Err(error),
            }
        };
        Msg::Transcript {
            device,
            session,
            id,
            result,
        }
    });
}

/// The shell's recognizer answered (Effect.transcribe_speech).
pub(super) fn speech_result(state: &mut State, effect_id: u64, result: app::EffectResult) {
    let Some(pending) = state.voice_runtime.speech.remove(&effect_id) else {
        return;
    };
    let outcome = speech_outcome(&pending.locale, SERVER_FALLBACK, &result);
    if let Ok(heard) = &outcome
        && !heard.on_device
        && !heard.text.is_empty()
        && !state.voice_runtime.server_noticed
    {
        // The audio left the device: say so, once per run (ADR 0010).
        state.voice_runtime.server_noticed = true;
        state.toast(
            t!(voice::SPEECH_ON_SERVER, language = pending.locale),
            false,
        );
    }
    settle(
        state,
        &pending.device,
        &pending.session,
        &pending.id,
        outcome.map(|heard| heard.text),
    );
}

/// What the recognizer's facts mean for the composer: the words (empty for
/// silence), or why there are none, in the app's language.
fn speech_outcome(
    locale: &str,
    server_fallback: bool,
    result: &app::EffectResult,
) -> Result<Heard, String> {
    use app::speech_facts::Authorization;
    let no_answer = || muster_i18n::text(muster_i18n::k::voice::SPEECH_NO_ANSWER).to_owned();
    if !result.ok {
        let error = if result.error.is_empty() {
            no_answer()
        } else {
            result.error.clone()
        };
        return Err(t!(voice::SPEECH_FAILED, error = error));
    }
    let Ok(facts) = app::SpeechFacts::decode(result.data.as_slice()) else {
        return Err(t!(voice::SPEECH_FAILED, error = no_answer()));
    };
    if facts.timed_out {
        return Err(t!(voice::SPEECH_TIMED_OUT));
    }
    match facts.authorization() {
        Authorization::Authorized => {}
        Authorization::Restricted => return Err(t!(voice::SPEECH_RESTRICTED)),
        // An adapter that could not even ask says why.
        Authorization::NotDetermined if !facts.error.is_empty() => {
            return Err(t!(voice::SPEECH_FAILED, error = facts.error));
        }
        Authorization::Denied | Authorization::NotDetermined => {
            return Err(t!(voice::SPEECH_NOT_ALLOWED));
        }
    }
    if !facts.recognizer {
        return Err(t!(voice::SPEECH_NO_RECOGNIZER, language = locale));
    }
    if !facts.supports_on_device && !server_fallback {
        return Err(t!(voice::SPEECH_NO_ON_DEVICE, language = locale));
    }
    if !facts.available {
        return Err(t!(voice::SPEECH_UNAVAILABLE));
    }
    if !facts.error_domain.is_empty() || !facts.error.is_empty() {
        let detail = match (facts.error.is_empty(), facts.error_domain.is_empty()) {
            (false, false) => format!(
                "{} ({} {})",
                facts.error, facts.error_domain, facts.error_code
            ),
            (false, true) => facts.error.clone(),
            (true, _) => format!("{} {}", facts.error_domain, facts.error_code),
        };
        return match (facts.error_domain.as_str(), facts.error_code) {
            // "No speech detected": silence, which the composer words itself.
            ("kAFAssistantErrorDomain", 1110) => Ok(Heard {
                text: String::new(),
                on_device: facts.on_device,
            }),
            // Siri and Dictation are off, which on-device recognition needs.
            ("kLSRErrorDomain", 201) => Err(t!(voice::SPEECH_DICTATION_OFF, error = detail)),
            _ => Err(t!(voice::SPEECH_FAILED, error = detail)),
        };
    }
    if !facts.recognized {
        return Err(t!(voice::SPEECH_FAILED, error = no_answer()));
    }
    Ok(Heard {
        text: rules::transcript(&facts.text),
        on_device: facts.on_device,
    })
}

pub(super) fn apply_transcript(
    state: &mut State,
    device: String,
    session: String,
    id: String,
    result: Result<String, Error>,
) {
    settle(
        state,
        &device,
        &session,
        &id,
        result.map_err(|error| error.shown()),
    );
}

/// The words (or why there are none) reach the composer that waits for
/// recording `id` in this conversation, and no other.
fn settle(
    state: &mut State,
    device: &str,
    session: &str,
    id: &str,
    result: Result<String, String>,
) {
    let Some(chat) = &mut state.chat else { return };
    let mode = chat.session.mode.clone();
    if !same_conversation(chat, device, session, &mode) || chat.voice.transcript_id != id {
        return;
    }
    chat.voice.transcribing = false;
    match result {
        Ok(text) if text.is_empty() => chat.voice.error = t!(voice::NO_SPEECH),
        Ok(text) => {
            chat.voice.text = text;
            chat.voice.error.clear();
        }
        Err(error) => chat.voice.error = error,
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
        assert!(!on_device(&state));
    }

    /// ADR 0010: Apple's recognizer needs no key; on a build whose shell
    /// has none it is never offered.
    #[test]
    fn the_on_device_recognizer_is_offered_without_a_key() {
        let mut state = State::new(false, Some("host".into()));
        state.voice_input = v1::VoiceInputStatus {
            supported: true,
            enabled: true,
            api_format: "apple".into(),
            ..Default::default()
        };
        assert_eq!(available(&state), rules::ON_DEVICE);
        assert_eq!(on_device(&state), rules::ON_DEVICE);
        assert_eq!(needs_setup(&state), !rules::ON_DEVICE);
        state.voice_input.enabled = false;
        assert!(!available(&state) && needs_setup(&state));
        // A provider this build does not know is a service: it needs a key.
        state.voice_input.enabled = true;
        state.voice_input.api_format = "whisper".into();
        assert!(!available(&state) && !on_device(&state));
    }

    fn facts(f: impl FnOnce(&mut app::SpeechFacts)) -> app::EffectResult {
        let mut facts = app::SpeechFacts {
            authorization: app::speech_facts::Authorization::Authorized as i32,
            recognizer: true,
            supports_on_device: true,
            available: true,
            on_device: true,
            recognized: true,
            text: "  你好 ".into(),
            ..Default::default()
        };
        f(&mut facts);
        app::EffectResult {
            ok: true,
            data: facts.encode_to_vec(),
            ..Default::default()
        }
    }

    /// Every outcome the shell reports is worded here, in the app's
    /// language; the shell only observes.
    #[test]
    fn the_recognizers_facts_are_worded_by_rust() {
        use app::speech_facts::Authorization;
        let outcome = |r: app::EffectResult| speech_outcome("zh-CN", true, &r);
        assert_eq!(
            outcome(facts(|_| {})),
            Ok(Heard {
                text: "你好".into(),
                on_device: true
            })
        );
        let server = outcome(facts(|f| {
            f.supports_on_device = false;
            f.on_device = false;
        }));
        assert!(!server.unwrap().on_device);
        for (authorization, expected) in [
            (Authorization::Denied, t!(voice::SPEECH_NOT_ALLOWED)),
            (Authorization::NotDetermined, t!(voice::SPEECH_NOT_ALLOWED)),
            (Authorization::Restricted, t!(voice::SPEECH_RESTRICTED)),
        ] {
            let r = facts(|f| f.authorization = authorization as i32);
            assert_eq!(outcome(r), Err(expected), "{authorization:?}");
        }
        assert_eq!(
            outcome(facts(|f| f.recognizer = false)),
            Err(t!(voice::SPEECH_NO_RECOGNIZER, language = "zh-CN"))
        );
        // Only a fallback Rust allowed may leave the device.
        let local_only = facts(|f| f.supports_on_device = false);
        assert_eq!(
            speech_outcome("zh-CN", false, &local_only),
            Err(t!(voice::SPEECH_NO_ON_DEVICE, language = "zh-CN"))
        );
        assert_eq!(
            outcome(facts(|f| f.available = false)),
            Err(t!(voice::SPEECH_UNAVAILABLE))
        );
        assert_eq!(
            outcome(facts(|f| f.timed_out = true)),
            Err(t!(voice::SPEECH_TIMED_OUT))
        );
        // Silence is no words, which the composer words as such.
        let silence = facts(|f| {
            f.recognized = false;
            f.error_domain = "kAFAssistantErrorDomain".into();
            f.error_code = 1110;
            f.error = "No speech detected".into();
        });
        assert_eq!(outcome(silence).unwrap().text, "");
        let dictation = outcome(facts(|f| {
            f.recognized = false;
            f.error_domain = "kLSRErrorDomain".into();
            f.error_code = 201;
            f.error = "Siri and Dictation are disabled".into();
        }))
        .unwrap_err();
        assert!(dictation.contains("Dictation") && dictation.contains("kLSRErrorDomain 201"));
        let other = outcome(facts(|f| {
            f.recognized = false;
            f.error_domain = "SFSpeechErrorDomain".into();
            f.error_code = 2;
            f.error = "Audio could not be read".into();
        }))
        .unwrap_err();
        assert_eq!(
            other,
            t!(
                voice::SPEECH_FAILED,
                error = "Audio could not be read (SFSpeechErrorDomain 2)"
            )
        );
        // The adapter could not ask, or did not answer.
        assert!(
            outcome(facts(|f| {
                f.authorization = Authorization::NotDetermined as i32;
                f.error = "no usage description".into();
            }))
            .unwrap_err()
            .contains("no usage description")
        );
        let refused = app::EffectResult {
            ok: false,
            error: "Requires macOS or iOS".into(),
            ..Default::default()
        };
        assert!(
            outcome(refused)
                .unwrap_err()
                .contains("Requires macOS or iOS")
        );
        assert_eq!(
            outcome(app::EffectResult {
                ok: true,
                data: vec![0xff, 0xff],
                ..Default::default()
            }),
            Err(t!(
                voice::SPEECH_FAILED,
                error = muster_i18n::text(muster_i18n::k::voice::SPEECH_NO_ANSWER)
            ))
        );
        assert_eq!(
            outcome(facts(|f| f.recognized = false)),
            Err(t!(
                voice::SPEECH_FAILED,
                error = muster_i18n::text(muster_i18n::k::voice::SPEECH_NO_ANSWER)
            ))
        );
    }

    /// A shell that keeps the effects it is asked to perform.
    #[derive(Default)]
    struct Recorder {
        effects: std::sync::Mutex<Vec<(u64, app::effect::Ef)>>,
    }

    impl crate::Shell for Recorder {
        fn on_view(&self, _: &[u8]) {}
        fn on_effect(&self, id: u64, effect: &[u8]) {
            let effect = app::Effect::decode(effect).unwrap();
            if let Some(ef) = effect.ef {
                self.effects.lock().unwrap().push((id, ef));
            }
        }
        fn hw_public_key(&self) -> Option<Vec<u8>> {
            None
        }
        fn hw_sign(&self, _: &[u8]) -> Option<Vec<u8>> {
            None
        }
    }

    async fn recording(
        dir: &std::path::Path,
    ) -> (Ctx, Arc<Recorder>, mpsc::UnboundedReceiver<Loop>) {
        let shell = Arc::new(Recorder::default());
        let config = crate::AppConfig {
            dir: dir.into(),
            mode: crate::Mode::Embedded {
                relay: None,
                name: "test".into(),
                kind: "phone".into(),
                bind: "127.0.0.1:0".parse().unwrap(),
                version: String::new(),
            },
            allow_loopback: true,
        };
        let backend = Arc::new(
            crate::backend::Backend::connect(&config, shell.clone())
                .await
                .unwrap(),
        );
        let (tx, rx) = mpsc::unbounded_channel();
        let ctx = Ctx {
            backend,
            shell: shell.clone(),
            tx,
            cache: Arc::new(crate::cache::Cache::new(dir.join("cache"))),
        };
        (ctx, shell, rx)
    }

    /// ADR 0010: a recording goes to the shell's recognizer as an effect,
    /// in the locale Rust chose, and the answer reaches the composer that
    /// waits for it; Apple's server is disclosed once per run.
    #[tokio::test]
    async fn a_recording_round_trips_through_the_speech_effect() {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, shell, _rx) = recording(dir.path()).await;
        let mut state = State::new(false, Some("host".into()));
        chat(&mut state);
        state.voice_input = v1::VoiceInputStatus {
            supported: true,
            enabled: true,
            api_format: "apple".into(),
            language: "zh".into(),
            ..Default::default()
        };
        if !rules::ON_DEVICE {
            // No shell recognizer here: the recording is not sent anywhere.
            transcribe(&mut state, &ctx, recording_of("r1"));
            assert!(shell.effects.lock().unwrap().is_empty());
            return;
        }
        let record = |state: &mut State, id: &str| {
            transcribe(state, &ctx, recording_of(id));
            let (effect_id, ef) = shell.effects.lock().unwrap().pop().unwrap();
            let app::effect::Ef::TranscribeSpeech(request) = ef else {
                panic!("not a speech effect: {ef:?}");
            };
            assert_eq!(request.file_extension, "wav");
            assert_eq!(request.locale, "zh-CN");
            assert!(request.server_fallback);
            assert_eq!(request.timeout_ms, 90_000);
            assert_eq!(request.audio, rules::silence_wav(100));
            assert_eq!(state.effects.get(&effect_id), Some(&EffectKind::Speech));
            assert!(state.chat.as_ref().unwrap().voice.transcribing);
            effect_id
        };
        let first = record(&mut state, "r1");
        // A second recording waits for the first.
        transcribe(&mut state, &ctx, recording_of("r2"));
        assert!(shell.effects.lock().unwrap().is_empty());
        effect_result(&mut state, &ctx, first, facts(|_| {}));
        let voice = &state.chat.as_ref().unwrap().voice;
        assert!(!voice.transcribing && voice.error.is_empty());
        assert_eq!(voice.text, "你好");
        assert!(state.toasts.is_empty() && state.effects.is_empty());

        // Recognized by Apple's server: said once, not for every recording.
        for id in ["r3", "r4"] {
            let effect_id = record(&mut state, id);
            effect_result(
                &mut state,
                &ctx,
                effect_id,
                facts(|f| {
                    f.supports_on_device = false;
                    f.on_device = false;
                }),
            );
            assert_eq!(state.chat.as_ref().unwrap().voice.text, "你好");
        }
        assert_eq!(state.toasts.len(), 1);
        assert_eq!(
            state.toasts[0].text,
            t!(voice::SPEECH_ON_SERVER, language = "zh-CN")
        );
        assert!(!state.toasts[0].error);

        // A refusal reaches the composer worded; a late answer for a chat
        // that moved on is dropped.
        let denied = record(&mut state, "r5");
        effect_result(
            &mut state,
            &ctx,
            denied,
            facts(|f| f.authorization = app::speech_facts::Authorization::Denied as i32),
        );
        assert_eq!(
            state.chat.as_ref().unwrap().voice.error,
            t!(voice::SPEECH_NOT_ALLOWED)
        );
        let late = record(&mut state, "r6");
        state.chat.as_mut().unwrap().session.id = "s2".into();
        effect_result(&mut state, &ctx, late, facts(|_| {}));
        assert!(state.chat.as_ref().unwrap().voice.transcribing);
        assert!(state.voice_runtime.speech.is_empty());
    }

    /// The shell learns of another conversation only with the next view. A
    /// recording that ends in between names the one it was made in.
    #[tokio::test]
    async fn a_recording_is_heard_only_in_its_own_conversation() {
        let dir = tempfile::tempdir().unwrap();
        let (mut state, ctx) = super::super::send_recovery::tests::fixture(dir.path()).await;
        let mut ended = |id: &str, key: &str| {
            let action = app::ComposerAction {
                draft: Some(app::ChatDraft {
                    key: key.into(),
                    ..Default::default()
                }),
                action: Some(Box::new(app::Intent {
                    it: Some(It::VoiceTranscribe(recording_of(id))),
                })),
            };
            let it = Some(It::ComposerAction(Box::new(action)));
            super::super::intent(&mut state, &ctx, app::Intent { it });
            state.chat.as_ref().unwrap().voice.transcript_id.clone()
        };
        assert_eq!(ended("r1", "another"), "");
        assert_eq!(ended("r2", "draft"), "r2");
    }

    fn recording_of(id: &str) -> app::VoiceTranscribe {
        app::VoiceTranscribe {
            id: id.into(),
            audio: rules::silence_wav(100),
            media_type: "audio/wav".into(),
        }
    }

    /// A settings request that failed at launch (musterd still starting)
    /// is asked again when a chat opens or the app reconnects, until the
    /// runtime answers; a request still running is not repeated.
    #[test]
    fn the_voice_settings_are_asked_again_until_the_runtime_answers() {
        let mut state = State::new(false, Some("host".into()));
        assert!(!wants_reload(&state), "nothing was asked yet");
        apply_result(&mut state, Err(Error::Unavailable("not running".into())));
        assert!(wants_reload(&state));
        state.voice_input.busy = true;
        assert!(!wants_reload(&state), "already asking");
        apply_result(
            &mut state,
            Ok(v1::VoiceInputStatus {
                supported: true,
                enabled: true,
                api_format: "apple".into(),
                ..Default::default()
            }),
        );
        assert!(!wants_reload(&state) && state.voice_runtime.loaded);
        assert_eq!(available(&state), rules::ON_DEVICE);
        // A later failure (a save, say) keeps the settings it had.
        apply_result(&mut state, Err(Error::Unavailable("busy".into())));
        assert!(!wants_reload(&state));
        assert_eq!(state.voice_input.api_format, "apple");
    }

    /// A refusal replaces the last answer on screen, in the app's language.
    #[test]
    fn a_refused_save_does_not_show_the_last_answer() {
        use muster_agent::display;
        let (message, message_text) = display!(settings_status::VOICE_SAVED_ON).split();
        let mut state = State::new(false, Some("host".into()));
        let saved = v1::VoiceInputStatus {
            supported: true,
            message,
            message_text,
            ..Default::default()
        };
        apply_result(&mut state, Ok(saved));
        let refusal = display!(daemon_errors::VOICE_KEY_FOR_SERVICE);
        let reason = refusal.english.clone();
        apply_result(&mut state, Err(Error::Invalid(refusal)));
        let mut vm = app::ViewModel {
            voice_input: Some(state.voice_input.clone()),
            ..Default::default()
        };
        crate::daemon_text::view(&mut vm);
        // Named text is shown without the English kind of the error.
        assert_eq!(vm.voice_input.unwrap().message, reason);
    }
}
