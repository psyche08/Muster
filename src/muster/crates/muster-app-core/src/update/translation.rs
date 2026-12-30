//! A translator belongs to one host/provider/conversation. Only the host
//! gateway sees translation pairs. System translation stays on this device. No history, credentials or translated
//! replies are written into provider records by the viewer.
mod device;
pub(super) mod output;
mod prose;
use prose::Rule;
pub(super) const PREFERENCES: &str = "translation-preferences";
mod retry;
use super::*;
use std::collections::VecDeque;
use tokio_util::sync::DropGuard;
use v1::{LlmReply, LlmRequest, TranslationPair, llm_request::Action};

#[derive(Default)]
pub(crate) struct Runtime {
    // Only the desktop settings editor ever receives a full configuration.
    pub view: app::GatewayView,
    pub preferences: app::TranslationPreferences,
    pub(super) device_requests:
        std::collections::HashMap<u64, tokio::sync::oneshot::Sender<app::EffectResult>>,
    hosts: std::collections::HashMap<Host, Lookup>,
    sessions: VecDeque<Session>,
    pending: Option<Pending>,
    first_token: Option<String>,
    first_guard: Option<DropGuard>,
    pub(super) first_pair: Option<TranslationPair>,
    pub revision: u64,
    playing: Option<String>,
}

#[derive(Default)]
struct Session {
    preferences: app::TranslationPreferences,
    host: Host,
    id: String,
    history: VecDeque<TranslationPair>,
    rows: VecDeque<Row>,
    drafts: VecDeque<DraftPair>,
    active: Option<Output>,
    live: output::Live,
    term_revision: String,
}

struct Output {
    token: String,
    message: String,
    source: String,
    manual: bool,
    stale: CancellationToken,
    _guard: DropGuard,
}

struct DraftPair {
    after: Option<String>,
    pair: TranslationPair,
}

struct Row {
    id: String,
    pair: TranslationPair,
    error: String,
}

struct Pending {
    _guard: DropGuard,
    token: String,
    session: String,
    epoch: u64,
    draft: app::ChatDraft,
    send: app::AgentSend,
}

#[derive(Clone, Default, PartialEq, Eq, Hash)]
pub(crate) struct Host {
    device: String,
    provider: String,
    network: Option<String>,
}

#[derive(Default)]
struct Lookup {
    token: Option<String>,
    services: Option<v1::LlmServices>,
    error: String,
}

impl Host {
    pub(super) fn new(state: &State, device: &str, provider: &str) -> Self {
        Self {
            device: device.to_owned(),
            provider: provider.to_owned(),
            network: state.network.as_ref().map(|n| n.network_id.clone()),
        }
    }

    fn local(&self, state: &State) -> bool {
        !state.embedded && (self.device.is_empty() || self.device == state.self_id)
    }

    fn services(&self, state: &State) -> Option<v1::LlmServices> {
        if self.local(state) {
            state.translation.view.config.as_deref().map(Into::into)
        } else {
            state.translation.hosts.get(self)?.services.clone()
        }
    }

    // The device engine has no gateway or host revision dependency. Keep
    // speech and transcription bound to their actual routes.
    fn translation_revision(&self, state: &State) -> Option<String> {
        if state.translation.preferences.on_device {
            Some(String::new())
        } else {
            self.services(state)
                .filter(|c| c.translation)
                .map(|c| c.revision)
        }
    }

    fn busy(&self, state: &State) -> bool {
        if state.translation.preferences.on_device {
            return false;
        }
        if self.local(state) {
            state.translation.view.busy
        } else {
            state
                .translation
                .hosts
                .get(self)
                .is_some_and(|h| h.token.is_some())
        }
    }

    fn supported(&self, state: &State) -> bool {
        if self.local(state) {
            state.translation.view.supported
        } else {
            state.translation.hosts.contains_key(self)
        }
    }
}

/// Whether the person may still be waiting for a translation. macOS reports
/// the background once no window is left; Windows does so as soon as another
/// app is in front, while the conversation is still on screen and a prompt
/// they sent is still theirs.
pub(super) fn attended(state: &State) -> bool {
    state.foreground || cfg!(windows) && !state.embedded
}

/// Going to the background ends every running chat call, which `epoch`
/// numbered until then. A prompt that is still attended is not one of them:
/// its translation goes on, and it is sent when that arrives.
pub(super) fn keep(state: &mut State, epoch: u64) {
    if attended(state)
        && let Some(p) = &mut state.translation.pending
        && p.epoch == epoch
    {
        p.epoch = state.chat_call_epoch;
    }
}

pub(super) fn change_preference(
    state: &mut State,
    ctx: &Ctx,
    edit: app::TranslationPreferenceChange,
) {
    use app::translation_preference_change::Setting;
    let mut next = state.translation.preferences;
    match edit.setting {
        Some(Setting::OnDevice(on)) => next.on_device = on,
        Some(Setting::TranslationOnly(only)) => next.translation_only = only,
        Some(Setting::ExcludedLanguage(value)) => next.excluded_language = value,
        Some(Setting::ReplyToEnglish(english)) => next.reply_to_english = english,
        Some(Setting::DraftToChinese(chinese)) => next.draft_to_chinese = chinese,
        None => return,
    }
    preferences(state, ctx, next);
}

pub(super) fn preferences(state: &mut State, ctx: &Ctx, prefs: app::TranslationPreferences) {
    let apple = cfg!(any(target_os = "macos", target_os = "ios"));
    // Desktop gateway preferences are independent of Apple's device engine.
    // Never reinterpret an unsupported device request as a gateway request.
    if (!apple && (state.embedded || prefs.on_device))
        || app::translation_preferences::ExcludedLanguage::try_from(prefs.excluded_language)
            .is_err()
        || prefs == state.translation.preferences
    {
        return;
    }
    if ctx.cache.put_durable(PREFERENCES.into(), &prefs).is_err() {
        state.toast(t!(voice::TRANSLATION_NOT_SAVED), true);
    }
    let runtime = &mut state.translation;
    let engine_changed = runtime.preferences.on_device != prefs.on_device;
    let drafts_changed = Rule::draft(runtime.preferences) != Rule::draft(prefs);
    let replies_changed = Rule::reply(runtime.preferences) != Rule::reply(prefs);
    if engine_changed {
        runtime.sessions.clear();
    }
    for session in &mut runtime.sessions {
        session.preferences = prefs;
        if drafts_changed || replies_changed {
            session.history.clear();
            session.term_revision.clear();
        }
        if replies_changed {
            session.active = None;
            session.rows.clear();
            session.live = Default::default();
        }
    }
    if engine_changed || drafts_changed {
        runtime.pending = None;
        runtime.first_guard = None;
        if runtime.first_token.take().is_some() {
            state.agents.native_creating = false;
        }
    }
    runtime.preferences = prefs;
    runtime.revision += 1;
    if !prefs.on_device
        && let Some(host) = chat_host(state)
        && host.services(state).is_none()
    {
        refresh(state, ctx, &host.device, &host.provider);
    }
}

fn chat_host(state: &State) -> Option<Host> {
    let chat = state.chat.as_ref()?;
    Some(Host::new(state, &chat.device, &chat.session.provider))
}

pub(crate) enum Job {
    Services {
        host: Host,
        token: String,
    },
    Settings {
        term: Option<(String, String)>,
        edit: bool,
        voice: Option<Box<Result<v1::VoiceInputStatus, Error>>>,
    },
    Prompt(String),
    First {
        token: String,
        revision: String,
        network: Option<String>,
    },
    Output {
        session: String,
        token: String,
    },
    Speak {
        session: String,
        token: String,
    },
}

type ResultReply = Result<LlmReply, Error>;

pub(super) async fn call(client: &Client, request: LlmRequest) -> ResultReply {
    match client.call(Req::Llm(request)).await {
        Ok(Resp::Llm(reply)) => Ok(reply),
        Ok(_) => Err(unexpected()),
        Err(
            e @ muster_rpc::Error::Remote {
                code: v1::error::Code::Timeout,
                ..
            },
        ) => Err(Error::Unavailable(e.shown().into())),
        Err(e @ muster_rpc::Error::Protocol(_)) => Err(Error::Rpc(e.to_string().into())),
        Err(e) => Err(e.into()),
    }
}

fn start(
    state: &State,
    ctx: &Ctx,
    host: Host,
    job: Job,
    mut request: LlmRequest,
    control: Option<retry::Control>,
) {
    let control = control.map(|mut control| {
        control.preferences = state.translation.preferences;
        control
    });
    if state.translation.preferences.on_device
        && let Some(control) = control
    {
        let tx = ctx.tx.clone();
        spawn(ctx, async move {
            let result = retry::run(control, request, |request| {
                device::translate(tx.clone(), request)
            })
            .await;
            Msg::Gateway(job, result)
        });
        return;
    }
    let backend = ctx.backend.clone();
    let local = state.self_id.clone();
    if matches!(job, Job::Prompt(_)) {
        let Some(chat) = &state.chat else { return };
        request.translation_session = chat.session.id.clone();
    }
    request.provider = host.provider;
    spawn(ctx, async move {
        let attempt = |request| async {
            let client = backend.client_for(&host.device, &local).await?;
            call(&client, request).await
        };
        let result = match control {
            Some(control) => retry::run(control, request, attempt).await,
            None if matches!(job, Job::Services { .. }) => retry::probe(request, attempt).await,
            None => attempt(request).await,
        };
        Msg::Gateway(job, result)
    });
}

/// Recheck when opening a conversation or changing the new session target.
/// A stale reply can update neither another host nor a later lookup.
pub(super) fn refresh(state: &mut State, ctx: &Ctx, device: &str, provider: &str) {
    if !cfg!(any(target_os = "macos", target_os = "ios", windows))
        || !supported(provider)
        || device.is_empty()
    {
        return;
    }
    let host = Host::new(state, device, provider);
    if host.local(state) {
        if state.translation.view.config.is_none() {
            configure(state, ctx, None, None);
        }
        return;
    }
    if host.device == state.self_id {
        return;
    }
    let token = state.op_id();
    let hosts = &mut state.translation.hosts;
    hosts.retain(|h, _| h.network == host.network);
    hosts.entry(host.clone()).or_default().token = Some(token.clone());
    start(
        state,
        ctx,
        host.clone(),
        Job::Services { host, token },
        LlmRequest {
            action: Action::Services as i32,
            ..Default::default()
        },
        None,
    );
}

pub(super) fn configure(
    state: &mut State,
    ctx: &Ctx,
    mut edit: Option<app::GatewaySettings>,
    term: Option<(String, String)>,
) {
    if state.embedded || !cfg!(any(target_os = "macos", windows)) {
        return;
    }
    let voice = edit
        .as_mut()
        .filter(|e| e.provider_login.is_empty())
        .filter(|e| {
            !e.clear
                && !e.clear_diagnostics
                && e.config.is_some()
                && e.discover.is_empty()
                && e.test_route.is_empty()
        })
        .and_then(|e| e.voice.take())
        .filter(|r| r.action == v1::voice_input_request::Action::Save as i32);
    let view = &mut state.translation.view;
    if view.busy || voice.is_some() && state.voice_input.busy {
        if edit.is_some() {
            state.toast(t!(voice::BUSY), true);
        }
        return;
    }
    if voice.is_some() {
        state.voice_input.busy = true;
    }
    view.supported = true;
    view.error.clear();
    let edited = edit.as_ref().is_some_and(|e| {
        e.provider_login.is_empty()
            && (e.config.is_some() || e.clear)
            && !e.clear_diagnostics
            && e.discover.is_empty()
            && e.test_route.is_empty()
    });
    let cli_routes = |c: &v1::LlmConfig| {
        c.routes
            .iter()
            .any(|r| r.codex || r.claude || r.remote_cli || r.multica || r.paused)
    };
    let managed = |c: &v1::LlmConfig| {
        !c.routes.is_empty()
            || c.gateways.iter().any(|g| {
                g.device.is_some()
                    || g.keyless
                    || g.api_key_header
                    || !g.adapter.is_empty()
                    || g.disabled
            })
    };
    let request = match edit {
        None => LlmRequest::default(),
        Some(e) if !e.provider_login.is_empty() => LlmRequest {
            action: Action::ProviderLogin as i32,
            text: e.provider_login,
            revision: view
                .config
                .as_ref()
                .map(|c| c.revision.clone())
                .unwrap_or_default(),
            ..Default::default()
        },
        Some(e) if e.clear_diagnostics => LlmRequest {
            action: Action::ClearDiagnostics as i32,
            ..Default::default()
        },
        Some(e) if !edited && e.discover.is_empty() && e.test_route.is_empty() => {
            LlmRequest::default()
        }
        Some(e) if !edited => LlmRequest {
            action: if e.discover.is_empty() {
                Action::TestRoute
            } else {
                Action::DiscoverModels
            } as i32,
            text: if e.discover.is_empty() {
                e.test_route
            } else {
                e.discover
            },
            revision: view
                .config
                .as_ref()
                .map(|c| c.revision.clone())
                .unwrap_or_default(),
            ..Default::default()
        },
        Some(e) => LlmRequest {
            action: if e.clear {
                Action::Clear
            } else if e.config.as_deref().is_some_and(cli_routes)
                || view.config.as_deref().is_some_and(cli_routes)
            {
                Action::SaveCliRoutes
            } else if e.config.as_deref().is_some_and(managed)
                || view.config.as_deref().is_some_and(managed)
            {
                Action::SaveRoutes
            } else {
                Action::Save
            } as i32,
            keys: e.keys,
            config: e.config,
            ..Default::default()
        },
    };
    settings(state, ctx, term, edited, voice, request);
}

fn settings(
    state: &mut State,
    ctx: &Ctx,
    term: Option<(String, String)>,
    edit: bool,
    voice: Option<v1::VoiceInputRequest>,
    request: LlmRequest,
) {
    state.translation.view.busy = true;
    let client = ctx.backend.local().clone();
    spawn(ctx, async move {
        // Save a changed local recognizer before deselecting the gateway.
        // A failed voice save must never activate an older service instead.
        let voice = if let Some(r) = voice {
            Some(Box::new(super::voice::call(&client, r).await.and_then(
                |status| {
                    if status.supported {
                        Ok(status)
                    } else {
                        Err(unexpected())
                    }
                },
            )))
        } else {
            None
        };
        let result = if voice.as_deref().is_some_and(Result::is_err) {
            Err(unexpected())
        } else {
            call(&client, request).await
        };
        Msg::Gateway(Job::Settings { term, edit, voice }, result)
    });
}

/// Once a conversation uses host routing, an absent ASR route or
/// failed probe must not send audio to a standalone viewer endpoint.
pub(super) fn host_routed(state: &State) -> bool {
    chat_host(state).is_some_and(|host| state.translation.hosts.contains_key(&host))
}

pub(super) fn asr(state: &State) -> Option<String> {
    let host = chat_host(state)?;
    host.services(state).filter(|c| c.asr).map(|c| c.revision)
}

fn requested(provider: &str, choice: Option<bool>) -> bool {
    choice.unwrap_or(matches!(provider, "codex" | "claude" | "deepseek"))
}

fn supported(provider: &str) -> bool {
    matches!(
        provider,
        "codex" | "claude" | "codex-cli" | "claude-cli" | "deepseek"
    )
}

fn eligible(chat: &Chat) -> bool {
    supported(&chat.session.provider)
        && !chat.session.id.is_empty()
        && !muster_agent::side_chat::is_child(&chat.session.id)
}

pub(crate) fn switch(
    state: &State,
    device: &str,
    provider: &str,
    choice: Option<bool>,
) -> Option<app::AutoTranslation> {
    let host = Host::new(state, device, provider);
    let on_device = state.translation.preferences.on_device;
    if !supported(provider) || (!on_device && !host.supported(state)) {
        return None;
    }
    let available = host.translation_revision(state).is_some();
    let error = if available || host.busy(state) {
        String::new()
    } else if host.local(state) {
        state.translation.view.error.clone()
    } else {
        state
            .translation
            .hosts
            .get(&host)
            .map(|h| h.error.clone())
            .unwrap_or_default()
    };
    Some(app::AutoTranslation {
        available,
        on_device,
        error,
        // CLI transcripts were previously excluded. Only opt them in explicitly.
        enabled: available && requested(provider, choice),
        busy: host.busy(state),
    })
}

pub(crate) fn chat_switch(state: &State, chat: &Chat) -> Option<app::AutoTranslation> {
    if !eligible(chat) {
        return None;
    }
    switch(
        state,
        &chat.device,
        &chat.session.provider,
        chat.auto_translation,
    )
}

pub(crate) fn enabled(state: &State, chat: &Chat) -> bool {
    chat_switch(state, chat).is_some_and(|v| v.enabled)
}

fn preference_key(id: &str) -> String {
    format!("auto-translation-{id}")
}

pub(super) fn preference(
    state: &State,
    ctx: &Ctx,
    device: &str,
    session: &v1::AgentSession,
) -> Option<bool> {
    if !supported(&session.provider) {
        return None;
    }
    let id = session_key(state, device, &session.provider, &session.id);
    ctx.cache.get(&preference_key(&id))
}

fn session_key(state: &State, device: &str, provider: &str, session: &str) -> String {
    let history = agents::history_key(state, device, session);
    crate::cache::Cache::key(&[&history, device, provider, session])
}

fn save_choice(state: &mut State, ctx: &Ctx, id: &str, enabled: bool) {
    if ctx.cache.put_durable(preference_key(id), &enabled).is_err() {
        state.toast(t!(voice::TRANSLATION_NOT_SAVED), true);
    }
}

pub(super) fn created(
    state: &mut State,
    ctx: &Ctx,
    device: &str,
    provider: &str,
    session: &str,
    choice: Option<bool>,
    pair: Option<TranslationPair>,
) {
    if !supported(provider) || session.is_empty() {
        return;
    }
    let id = session_key(state, device, provider, session);
    if let Some(choice) = choice {
        save_choice(state, ctx, &id, choice);
    }
    let host = Host::new(state, device, provider);
    if requested(provider, choice)
        && host.translation_revision(state).is_some()
        && !muster_agent::side_chat::is_child(session)
    {
        state.translation.session(&id, &host).live.session = session.to_owned();
    }
    if let Some(pair) = pair {
        let remember = !state.translation.preferences.on_device;
        state
            .translation
            .session(&id, &host)
            .draft(None, pair, remember);
    }
}

/// The first prompt has no provider session yet. Keep the original draft
/// until the creation receipt identifies the session that owns this pair.
pub(super) fn intercept_first(state: &mut State, ctx: &Ctx, input: &app::NativeCreate) -> bool {
    state.translation.first_pair = None;
    if !supported(&input.provider)
        || !prose::needed(&input.prompt, Rule::draft(state.translation.preferences))
        || !requested(&input.provider, input.auto_translation)
    {
        return false;
    }
    let host = Host::new(state, &input.device_id, &input.provider);
    let translate = switch(
        state,
        &input.device_id,
        &input.provider,
        input.auto_translation,
    )
    .is_some_and(|v| v.enabled);
    if input.auto_translation == Some(true) && !translate
        || !state.translation.preferences.on_device
            && host.supported(state)
            && (host.busy(state) || host.services(state).is_none())
    {
        state.agents.native_creating = false;
        if !host.busy(state) && host.services(state).is_none() {
            refresh(state, ctx, &host.device, &host.provider);
        }
        state.toast(t!(voice::TRANSLATION_STOPPED), true);
        return true;
    }
    if !translate {
        return false;
    }
    let revision = host.translation_revision(state).unwrap();
    let token = state.op_id();
    let network = state.network.as_ref().map(|n| n.network_id.clone());
    let control = retry::Control::default();
    state.translation.first_guard = Some(control.guard());
    state.translation.first_token = Some(token.clone());
    start(
        state,
        ctx,
        host,
        Job::First {
            token,
            revision: revision.clone(),
            network,
        },
        LlmRequest {
            action: Rule::draft(state.translation.preferences).action() as i32,
            revision,
            text: input.prompt.clone(),
            translation_scope: crate::cache::Cache::key(&["new", &input.directory]),
            ..Default::default()
        },
        Some(control),
    );
    true
}

fn identity(chat: &Chat) -> String {
    crate::cache::Cache::key(&[
        &chat.cache_key,
        &chat.device,
        &chat.session.provider,
        &chat.session.id,
    ])
}

fn han(text: &str) -> bool {
    text.chars().any(is_han)
}

#[cfg(test)]
fn needs_chinese(text: &str) -> bool {
    prose::needed(text, false)
}

fn is_han(c: char) -> bool {
    matches!(c,'\u{3400}'..='\u{4dbf}'|'\u{4e00}'..='\u{9fff}'|'\u{f900}'..='\u{faff}'|'\u{20000}'..='\u{323af}')
}

fn can_speak(c: &v1::LlmServices) -> bool {
    cfg!(any(target_os = "ios", target_os = "macos")) || c.tts
}

// Keep digits, separators and whitespace with their surrounding speech.
// A leading number takes the voice of the first word.
fn device_speech(text: &str) -> Option<app::DeviceSpeech> {
    if text.trim().is_empty() || text.len() > 96 * 1024 {
        return None;
    }
    let mut runs = Vec::new();
    let mut start = 0;
    let mut current: Option<&str> = None;
    for (i, ch) in text.char_indices() {
        let locale = if is_han(ch) {
            "zh-CN"
        } else if ch.is_ascii_alphabetic() {
            "en-US"
        } else {
            continue;
        };
        if let Some(previous) = current
            && previous != locale
        {
            if runs.len() >= 511 {
                return None;
            }
            runs.push(app::device_speech::Run {
                locale: previous.into(),
                text: text[start..i].into(),
            });
            start = i;
        }
        current = Some(locale);
    }
    runs.push(app::device_speech::Run {
        locale: current.unwrap_or("en-US").into(),
        text: text[start..].into(),
    });
    Some(app::DeviceSpeech { runs })
}

impl Runtime {
    fn session(&mut self, id: &str, host: &Host) -> &mut Session {
        let entry = self
            .sessions
            .iter()
            .position(|s| s.id == id && s.host == *host)
            .and_then(|i| self.sessions.remove(i))
            .unwrap_or_else(|| Session {
                preferences: self.preferences,
                host: host.clone(),
                id: id.into(),
                ..Default::default()
            });
        self.sessions.push_front(entry);
        self.sessions.truncate(32);
        self.sessions.front_mut().unwrap()
    }
}

impl Session {
    fn request(&self, action: Action, revision: String, text: String) -> LlmRequest {
        LlmRequest {
            action: action as i32,
            revision,
            text,
            context: self.history.iter().cloned().collect(),
            translation_scope: self.term_revision.clone(),
            ..Default::default()
        }
    }
    fn draft(&mut self, after: Option<String>, pair: TranslationPair, remember: bool) {
        if remember {
            self.remember(&pair);
        }
        self.drafts.push_front(DraftPair { after, pair });
        self.drafts.truncate(32);
    }

    fn remember(&mut self, pair: &TranslationPair) {
        if pair.source.len() + pair.english.len() + pair.chinese.len() <= 8192 {
            if self.history.len() == 6 {
                self.history.pop_front();
            }
            self.history.push_back(pair.clone());
        }
    }
}

// Pair only an admitted local draft with the next matching user turn.
// An earlier identical prompt must never acquire a later draft.
pub(super) fn admitted(state: &mut State, source: &str, english: &str) {
    let Some(chat) = state.chat.as_ref() else {
        return;
    };
    let after = chat
        .messages
        .iter()
        .rev()
        .find(|m| m.role == "user")
        .map(|m| m.id.clone());
    let host = Host::new(state, &chat.device, &chat.session.provider);
    let remember = !state.translation.preferences.on_device;
    state.translation.session(&identity(chat), &host).draft(
        after,
        TranslationPair {
            source: source.to_owned(),
            english: english.to_owned(),
            ..Default::default()
        },
        remember,
    );
    state.translation.revision += 1;
}

pub(crate) fn translating(state: &State, chat: &Chat) -> bool {
    state
        .translation
        .pending
        .as_ref()
        .is_some_and(|p| p.session == identity(chat) && p.epoch == state.chat_call_epoch)
}

/// Intercept only explicit composer sends. A translation is not an operation
/// receipt and creates neither a pending delivery nor a retry token.
pub(super) fn intercept(state: &mut State, ctx: &Ctx, send: &app::AgentSend) -> bool {
    let Some(chat) = state.chat.as_ref() else {
        return false;
    };
    if translating(state, chat) {
        return true;
    }
    if !eligible(chat)
        || !requested(&chat.session.provider, chat.auto_translation)
        || !prose::needed(&send.text, Rule::draft(state.translation.preferences))
    {
        return false;
    }
    let host = Host::new(state, &chat.device, &chat.session.provider);
    if chat.auto_translation == Some(true) && !enabled(state, chat)
        || !state.translation.preferences.on_device
            && host.supported(state)
            && (host.busy(state) || host.services(state).is_none())
    {
        if !host.busy(state) && host.services(state).is_none() {
            refresh(state, ctx, &host.device, &host.provider);
        }
        state.toast(t!(voice::TRANSLATION_STOPPED), true);
        return true;
    }
    if !enabled(state, chat) {
        return false;
    }
    let session = identity(chat);
    let draft = chat.draft.clone();
    if let Err(error) = super::send_recovery::check_previous(state, ctx, &send.release_unconfirmed)
    {
        state.toast(error.shown(), true);
        return true;
    }
    let revision = host.translation_revision(state).unwrap();
    let token = state.op_id();
    let action = Rule::draft(state.translation.preferences).action();
    let request =
        state
            .translation
            .session(&session, &host)
            .request(action, revision, send.text.clone());
    let control = retry::Control::default();
    state.translation.pending = Some(Pending {
        _guard: control.guard(),
        token: token.clone(),
        session,
        epoch: state.chat_call_epoch,
        draft,
        send: send.clone(),
    });
    start(state, ctx, host, Job::Prompt(token), request, Some(control));
    true
}

fn prose(m: &v1::AgentMessage) -> bool {
    m.role == "assistant"
        && matches!(m.kind.as_str(), "" | "text")
        && m.questions.is_empty()
        && !m.id.is_empty()
        && !m.text.trim().is_empty()
        && !muster_proto::outline::is_compact_context(m)
}

pub(crate) fn observe(state: &mut State, ctx: &Ctx) {
    if state.translation.first_token.is_some()
        && (!attended(state) || !state.agents.native_creating)
    {
        state.translation.first_guard = None;
        state.translation.first_token = None;
        state.agents.native_creating = false;
    }
    if let Some(p) = &state.translation.pending
        && (!attended(state) || !p.current(state))
    {
        state.translation.pending = None;
    }
    let mut cancelled = Vec::new();
    state.translation.device_requests.retain(|id, reply| {
        if reply.is_closed() {
            state.effects.remove(id);
            cancelled.push(*id);
            false
        } else {
            true
        }
    });
    for id in cancelled {
        effect(
            state,
            ctx,
            EffectKind::Other,
            app::effect::Ef::CancelTranslation(id),
        );
    }
    output::observe(state, ctx);
}

fn dispatch_output(
    state: &mut State,
    ctx: &Ctx,
    id: String,
    message: String,
    source: String,
    refresh: bool,
) {
    let rule = Rule::reply(state.translation.preferences);
    if !prose::needed(&source, rule) {
        return;
    }
    let token = state.op_id();
    let (host, target) = if refresh {
        let Some(chat) = &state.chat else { return };
        let Some(host) = chat_host(state) else { return };
        (host, chat.session.id.clone())
    } else {
        let Some(s) = state.translation.sessions.iter().find(|s| s.id == id) else {
            return;
        };
        (s.host.clone(), s.live.session.clone())
    };
    let Some(revision) = host.translation_revision(state) else {
        return;
    };
    let session = state
        .translation
        .sessions
        .iter_mut()
        .find(|s| s.id == id && s.host == host);
    let session = match session {
        Some(s) => s,
        None if refresh => state.translation.session(&id, &host),
        None => return,
    };
    if let Some(active) = &session.active {
        if refresh && (active.message != message || active.source != source) {
            session.request_refresh(&message);
        }
        return;
    }
    if refresh {
        session.dequeue(&message);
        session
            .rows
            .retain(|row| row.id != message || row.error.is_empty());
    }
    let control = retry::Control::default();
    session.active = Some(Output {
        token: token.clone(),
        message,
        source: source.clone(),
        manual: refresh,
        stale: control.stale.clone(),
        _guard: control.guard(),
    });
    let mut request = session.request(rule.action(), revision, source);
    request.translation_session = target;
    request.refresh_translation = refresh;
    if refresh {
        state.translation.revision += 1;
    }
    start(
        state,
        ctx,
        host,
        Job::Output { session: id, token },
        request,
        Some(control),
    );
}

impl Pending {
    fn current(&self, state: &State) -> bool {
        self.epoch == state.chat_call_epoch
            && state.screen == Screen::Chat
            && state.chat.as_ref().is_some_and(|c| {
                self.session == identity(c)
                    && self.draft == c.draft
                    && !c.sending
                    && !c.session.read_only
            })
    }
}

/// A daemon from before the gateways answers any request it does not know
/// this way. It has none, unlike a host that could not be asked.
fn unknown_request(e: &Error) -> bool {
    matches!(e, Error::Invalid(text) if text.english == "empty request")
}

pub(super) fn finish(state: &mut State, ctx: &Ctx, job: Job, result: ResultReply) {
    match job {
        Job::Services { host, token } => {
            let current = chat_host(state).as_ref() == Some(&host);
            let Some(entry) = state.translation.hosts.get_mut(&host) else {
                return;
            };
            if entry.token.as_ref() != Some(&token) {
                return;
            }
            entry.token = None;
            entry.error = match &result {
                Err(e) if !unknown_request(e) => e.shown(),
                _ => String::new(),
            };
            let next = match result {
                Ok(reply) => reply.services,
                Err(e) if unknown_request(&e) => Some(v1::LlmServices::default()),
                Err(_) => None,
            };
            if entry.services != next {
                if entry.services.is_some() && !state.translation.preferences.on_device {
                    state.translation.sessions.retain(|s| s.host != host);
                    if current {
                        state.translation.pending = None;
                        state.translation.playing = None;
                    }
                }
                entry.services = next;
                state.translation.revision += 1;
            }
        }
        Job::Settings { term, edit, voice } => {
            if let Some(voice) = voice {
                let failed = voice.is_err();
                super::voice::apply_result(state, *voice);
                if failed {
                    state.translation.view.busy = false;
                    state
                        .translation
                        .view
                        .error
                        .clone_from(&state.voice_input.message);
                    return;
                }
            }
            let runtime = &mut state.translation;
            runtime.view.busy = false;
            match result {
                Ok(reply) => {
                    if reply.config != runtime.view.config && !runtime.preferences.on_device {
                        runtime.sessions.clear();
                        runtime.pending = None;
                        runtime.playing = None;
                        runtime.revision += 1;
                    }
                    runtime.view.inspection = reply.inspection;
                    runtime.view.config = reply.config;
                    if let Some((session, message)) = term {
                        state.toast(t!(voice::TERM_ADDED), false);
                        if let Some(m) = state
                            .chat
                            .as_ref()
                            .filter(|c| identity(c) == session && enabled(state, c))
                            .and_then(|c| {
                                c.visible_messages()
                                    .iter()
                                    .find(|m| m.id == message && prose(m))
                            })
                        {
                            dispatch_output(state, ctx, session, message, m.text.clone(), true);
                        }
                    }
                }
                Err(e) => {
                    runtime.view.error = e.shown();
                    if term.is_some() {
                        state.toast(e.shown(), true);
                    }
                    if edit && cfg!(windows) {
                        // Another window or an earlier save may have moved the
                        // revision, and every later save would be refused too.
                        // Read it once; the error stays until the next edit.
                        // The Apple form takes a new revision over the edit
                        // on screen, so there the edit stays unsaved instead.
                        settings(state, ctx, None, false, None, LlmRequest::default());
                    }
                }
            }
        }
        Job::First {
            token,
            revision,
            network,
        } => {
            if state.translation.first_token.as_ref() != Some(&token) {
                return;
            }
            state.translation.first_token = None;
            state.translation.first_guard = None;
            if !state.agents.native_creating {
                return;
            }
            state.agents.native_creating = false;
            let Some(mut input) = state.agents.native_create_draft.clone() else {
                return;
            };
            let host = Host::new(state, &input.device_id, &input.provider);
            if !attended(state)
                || host.busy(state)
                || state.network.as_ref().map(|n| n.network_id.clone()) != network
                || host.translation_revision(state).as_ref() != Some(&revision)
            {
                state.toast(t!(voice::TRANSLATION_STOPPED), true);
                return;
            }
            match result {
                Ok(r) if !r.text.trim().is_empty() && r.text.trim() != input.prompt.trim() => {
                    state.translation.first_pair = Some(TranslationPair {
                        source: std::mem::replace(&mut input.prompt, r.text.clone()),
                        english: r.text,
                        ..Default::default()
                    });
                    state.agents.native_creating = true;
                    native_create::dispatch(state, ctx, input);
                }
                Err(e) => state.toast(e.shown(), true),
                _ => state.toast(t!(voice::TRANSLATION_STOPPED), true),
            }
        }
        Job::Prompt(token) => {
            if state
                .translation
                .pending
                .as_ref()
                .is_none_or(|p| p.token != token)
            {
                return;
            }
            let p = state.translation.pending.take().unwrap();
            if !p.current(state)
                || !attended(state)
                || chat_host(state).is_some_and(|h| h.busy(state))
            {
                return;
            }
            let reply = match result {
                Ok(r) if !r.text.trim().is_empty() && r.text.trim() != p.send.text.trim() => r,
                Err(e) => {
                    state.toast(e.shown(), true);
                    return;
                }
                _ => {
                    state.toast(t!(voice::TRANSLATION_STOPPED), true);
                    return;
                }
            };
            agents::send_prepared(state, ctx, p.send, Some(reply.text));
        }
        Job::Output { session, token } => {
            let Some(s) =
                state.translation.sessions.iter_mut().find(|s| {
                    s.id == session && s.active.as_ref().is_some_and(|a| a.token == token)
                })
            else {
                return;
            };
            let Some(Output {
                message,
                source,
                stale,
                ..
            }) = s.active.take()
            else {
                return;
            };
            if stale.is_cancelled() && result.is_err() {
                return;
            }
            let (chinese, error) = match result {
                Ok(r) if !r.text.trim().is_empty() => (r.text, String::new()),
                Ok(_) => (String::new(), unexpected().shown()),
                Err(e) => (String::new(), e.shown()),
            };
            let pair = TranslationPair {
                source,
                chinese,
                ..Default::default()
            };
            if error.is_empty() && !stale.is_cancelled() && !state.translation.preferences.on_device
            {
                s.remember(&pair);
            }
            s.rows.retain(|r| r.id != message);
            s.rows.push_front(Row {
                id: message,
                pair,
                error,
            });
            // Keep long turns readable as later reasoning arrives. Bound the
            // resident pairs by bytes too, independently of the disk cache.
            let mut bytes = 0;
            s.rows.truncate(256);
            s.rows.retain(|row| {
                bytes += row.pair.source.len() + row.pair.chinese.len();
                bytes <= 8 * 1024 * 1024
            });
            state.translation.revision += 1;
        }
        Job::Speak { session, token } => {
            if state.translation.playing.as_ref() != Some(&token) {
                return;
            }
            state.translation.playing = None;
            if !attended(state)
                || state.screen != Screen::Chat
                || state.chat.as_ref().is_none_or(|c| identity(c) != session)
            {
                return;
            }
            match result {
                Ok(r) => {
                    effect(
                        state,
                        ctx,
                        EffectKind::Playback,
                        app::effect::Ef::PlaySpeech(r.audio),
                    );
                }
                Err(e) => state.toast(e.shown(), true),
            }
        }
    }
}

pub(crate) fn annotate(state: &State, chat: &Chat, blocks: &mut [app::ChatBlock]) {
    let services = Host::new(state, &chat.device, &chat.session.provider).services(state);
    if services.is_none() && !state.translation.preferences.on_device {
        return;
    }
    let c = services.unwrap_or_default();
    let translate = enabled(state, chat);
    let speak = can_speak(&c);
    if !translate && !speak {
        return;
    }
    let id = identity(chat);
    let session = state
        .translation
        .sessions
        .iter()
        .find(|s| translate && s.id == id);
    let mut drafts = std::collections::HashMap::new();
    if let Some(s) = session.filter(|s| !s.drafts.is_empty()) {
        let mut after = None;
        let provider = muster_agent::model::Provider::parse(&chat.session.provider);
        for m in chat.messages.iter().filter(|m| m.role == "user") {
            if let Some(d) = s.drafts.iter().find(|d| {
                // Codex can serialize inline backticks and hard line breaks
                // with escapes. Only accept its known, complete rewrites.
                let submitted = d.pair.english.trim();
                let observed = m.text.trim();
                d.after.as_deref() == after
                    && (submitted == observed
                        || provider.is_some_and(|p| {
                            muster_agent::receipt::text_matches(p, submitted, observed)
                        }))
            }) {
                drafts.insert(m.id.as_str(), (m.text.as_str(), d.pair.source.as_str()));
            }
            after = Some(m.id.as_str());
        }
    }
    fn visit(
        blocks: &mut [app::ChatBlock],
        session: Option<&Session>,
        drafts: &std::collections::HashMap<&str, (&str, &str)>,
        only: bool,
    ) {
        for block in blocks {
            visit(&mut block.children, session, drafts, only);
            for preview in &mut block.step_preview {
                if let Some(part) = block
                    .children
                    .iter()
                    .find(|c| c.id == preview.id)
                    .and_then(|child| child.parts.iter().find(|p| !p.chinese.is_empty()))
                {
                    if only {
                        preview.title.clear();
                    } else {
                        preview.title.push_str(" · ");
                    }
                    preview
                        .title
                        .push_str(&crate::timeline::compact_label(&part.chinese));
                }
            }
            let Some(m) = block.message.as_ref() else {
                continue;
            };
            if m.role == "user" {
                if !only
                    && let Some(&(observed, source)) = drafts.get(m.id.as_str())
                    && observed == m.text
                {
                    prose::display(&mut block.parts, source.trim(), false);
                }
                continue;
            }
            let Some(s) = session.filter(|_| prose(m)) else {
                continue;
            };
            let row = s
                .rows
                .iter()
                .find(|r| r.id == m.id && m.text.starts_with(&r.pair.source));
            let complete = row.is_some_and(|r| r.pair.source == m.text);
            if !complete && !prose::needed(&m.text, Rule::reply(s.preferences)) {
                continue;
            }
            // Keep original paragraph boundaries stable across arrival,
            // failure and retry. Never rebuild the source from translated text.
            block.translation_pending = !complete;
            prose::display(
                &mut block.parts,
                row.map_or("", |r| &r.pair.chinese),
                only && complete,
            );
            if let Some(row) = row.filter(|r| r.pair.source == m.text) {
                block.translation_error = row.error.clone();
            }
        }
    }
    visit(
        blocks,
        session,
        &drafts,
        state.translation.preferences.translation_only,
    );
    turn_actions(blocks, translate, speak, state.translation.preferences);
}

// Only the final top-level answer owns a turn's controls. In particular,
// expanded work, intermediate CLI prose and an unfinished tail never do.
fn turn_actions(
    blocks: &mut [app::ChatBlock],
    translate: bool,
    speak: bool,
    prefs: app::TranslationPreferences,
) {
    let mut assigned = false;
    for block in blocks.iter_mut().rev() {
        let Some(message) = block.message.as_ref() else {
            continue;
        };
        if muster_proto::outline::starts_turn(message) || muster_proto::outline::ends_turn(message)
        {
            assigned = false;
            continue;
        }
        if assigned
            || !block.completed
            || block.kind != "message"
            || !prose(message)
            || matches!(message.phase.as_str(), "commentary" | "reasoning")
        {
            continue;
        }
        block.can_speak = speak;
        block.can_adjust = translate && prose::needed(&message.text, Rule::reply(prefs));
        block.can_edit_terms = block.can_adjust && !prefs.on_device;
        assigned = true;
    }
}

fn upsert(glossary: &str, source: &str, target: &str, reply: bool) -> Option<String> {
    let (a, b) = if reply {
        (target.trim(), source.trim())
    } else {
        (source.trim(), target.trim())
    };
    if [a, b]
        .iter()
        .any(|s| s.is_empty() || s.contains(['=', '\r', '\n']) || s.len() > 256)
    {
        return None;
    }
    let mut lines: Vec<_> = glossary
        .lines()
        .filter(|s| {
            s.split_once('=')
                .is_none_or(|(k, v)| k.trim() != a && (!reply || v.trim() != b))
        })
        .collect();
    let term = format!("{a} = {b}");
    lines.push(&term);
    Some(lines.join("\n"))
}

pub(super) fn action(state: &mut State, ctx: &Ctx, a: app::TranslationAction) {
    use app::translation_action::Action as Intent;
    let Some(chat) = state
        .chat
        .as_ref()
        .filter(|c| c.device == a.device && c.session.id == a.session)
    else {
        return;
    };
    let host = Host::new(state, &chat.device, &chat.session.provider);
    if a.action == Intent::Reconnect as i32 {
        if !host.busy(state)
            && !state.translation.preferences.on_device
            && host.translation_revision(state).is_none()
        {
            if host.local(state) {
                configure(state, ctx, None, None);
            } else {
                refresh(state, ctx, &host.device, &host.provider);
            }
        }
        return;
    }
    let services = host.services(state);
    if services.is_none() && !state.translation.preferences.on_device {
        return;
    }
    let c = services.unwrap_or_default();
    let id = identity(chat);
    if a.action == Intent::SetEnabled as i32 {
        if !chat_switch(state, chat).is_some_and(|v| v.available && !v.busy) {
            return;
        }
        state.chat.as_mut().unwrap().auto_translation = Some(a.enabled);
        if !a.enabled {
            if state
                .translation
                .pending
                .as_ref()
                .is_some_and(|p| p.session == id)
            {
                state.translation.pending = None;
            }
            state.translation.sessions.retain(|s| s.id != id);
        }
        state.translation.revision += 1;
        save_choice(state, ctx, &id, a.enabled);
        return;
    }
    // Older history and newly opened work can lie outside the bounded live
    // scan. Resolve the ID to the original visible record, never viewer text.
    if a.action == Intent::Visible as i32 {
        if enabled(state, chat)
            && state.foreground
            && state.screen == Screen::Chat
            && let Some(m) = output::loaded(chat).find(|m| m.id == a.message_id && prose(m))
        {
            let s = state.translation.session(&id, &host);
            s.live.session.clone_from(&chat.session.id);
            s.enqueue_visible(&m.id, &m.text);
        }
        return;
    }
    let message = chat
        .visible_messages()
        .iter()
        .find(|m| m.id == a.message_id && prose(m) && m.phase != "reasoning");
    match Intent::try_from(a.action) {
        Ok(Intent::AddTerm) if !state.translation.preferences.on_device && enabled(state, chat) => {
            let reply = !a.message_id.is_empty();
            let target = if reply { &a.chinese } else { &a.english };
            let prefs = state.translation.preferences;
            let to_chinese = if reply {
                !prefs.reply_to_english
            } else {
                prefs.draft_to_chinese
            };
            // A remote correction is an example in this conversation only.
            // It must never save the viewer's settings or mutate the host.
            if !host.local(state) {
                if upsert("", &a.source, target, to_chinese).is_none() {
                    state.toast(t!(voice::TERM_INVALID), true);
                    return;
                }
                let retry = message.map(|m| (m.id.clone(), m.text.clone()));
                let session = state.translation.session(&id, &host);
                session.term_revision =
                    crate::cache::Cache::key(&[&session.term_revision, &a.source, target]);
                session.remember(&TranslationPair {
                    source: a.source,
                    english: a.english,
                    chinese: a.chinese,
                });
                session.active = None;
                state.toast(t!(voice::TERM_ADDED), false);
                if let Some((message, text)) = retry {
                    dispatch_output(state, ctx, id, message, text, true);
                }
                return;
            }
            let Some(mut c) = state.translation.view.config.as_deref().cloned() else {
                return;
            };
            let Some(glossary) = upsert(&c.glossary, &a.source, target, to_chinese) else {
                state.toast(t!(voice::TERM_INVALID), true);
                return;
            };
            c.glossary = glossary;
            configure(
                state,
                ctx,
                Some(app::GatewaySettings {
                    config: Some(Box::new(c)),
                    ..Default::default()
                }),
                Some((id, a.message_id)),
            );
        }
        Ok(Intent::Retry) if enabled(state, chat) => {
            if let Some(m) = message {
                dispatch_output(state, ctx, id, m.id.clone(), m.text.clone(), true);
            }
        }
        Ok(Intent::Speak) if can_speak(&c) && state.foreground && state.screen == Screen::Chat => {
            let Some(m) = message else { return };
            let text = state
                .translation
                .sessions
                .iter()
                .find(|s| s.id == id)
                .and_then(|s| {
                    s.rows.iter().find(|r| {
                        r.id == m.id && r.pair.source == m.text && !r.pair.chinese.is_empty()
                    })
                })
                .map_or_else(|| m.text.clone(), |r| r.pair.chinese.clone());
            if !c.tts {
                state.translation.playing = None;
                if let Some(request) = device_speech(&text) {
                    effect(
                        state,
                        ctx,
                        EffectKind::Playback,
                        app::effect::Ef::SpeakOnDevice(request),
                    );
                } else {
                    state.toast(t!(voice::PLAY_FAILED), true);
                }
                return;
            }
            let token = state.op_id();
            state.translation.playing = Some(token.clone());
            start(
                state,
                ctx,
                host,
                Job::Speak { session: id, token },
                LlmRequest {
                    action: Action::Speak as i32,
                    revision: c.revision,
                    text,
                    ..Default::default()
                },
                None,
            );
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_speech_switches_voices_without_dropping_text() {
        let text = "2026 年，Muster 3.1 已就绪。Ready!";
        let speech = device_speech(text).unwrap();
        let runs: Vec<_> = speech
            .runs
            .iter()
            .map(|r| (r.locale.as_str(), r.text.as_str()))
            .collect();
        assert_eq!(
            runs,
            [
                ("zh-CN", "2026 年，"),
                ("en-US", "Muster 3.1 "),
                ("zh-CN", "已就绪。"),
                ("en-US", "Ready!")
            ]
        );
        assert_eq!(device_speech("中文").unwrap().runs.len(), 1);
        assert_eq!(device_speech("Ready.").unwrap().runs[0].locale, "en-US");
        assert!(device_speech("  ").is_none());
        assert!(device_speech(&"a一".repeat(257)).is_none());
        assert!(device_speech(&"x".repeat(96 * 1024 + 1)).is_none());
    }

    fn configure_test(state: &mut State) {
        state.foreground = true;
        state.embedded = false;
        state.self_id = "mac".into();
        state.translation.view.supported = true;
        state.screen = Screen::Chat;
        let c = state.chat.as_mut().unwrap();
        c.session.provider = "claude".into();
        c.draft.text = "检查模块".into();
        state.translation.view.config = Some(Box::new(v1::LlmConfig {
            translation_gateway: "example".into(),
            translation_model: "translator".into(),
            revision: "r".into(),
            ..Default::default()
        }));
    }

    fn send(state: &mut State, ctx: &Ctx) -> String {
        agents::intent_agent_send(
            state,
            ctx,
            app::AgentSend {
                text: "检查模块".into(),
                draft_id: "draft".into(),
                ..Default::default()
            },
        );
        assert!(!state.chat.as_ref().unwrap().sending);
        state.translation.pending.as_ref().unwrap().token.clone()
    }

    fn answer() -> ResultReply {
        Ok(LlmReply {
            text: "Check the module".into(),
            ..Default::default()
        })
    }

    #[tokio::test]
    async fn failed_voice_edit_keeps_the_old_route_and_releases_both_editors() {
        let dir = tempfile::tempdir().unwrap();
        let (mut state, ctx) = send_recovery::tests::fixture(dir.path()).await;
        configure_test(&mut state);
        let config = state.translation.view.config.as_mut().unwrap();
        config.asr_gateway = "speech".into();
        config.asr_model = "model".into();
        state.voice_input.busy = true;
        state.translation.view.busy = true;
        finish(
            &mut state,
            &ctx,
            Job::Settings {
                term: None,
                edit: true,
                voice: Some(Box::new(Err(unexpected()))),
            },
            Err(unexpected()),
        );
        assert!(!state.voice_input.busy && !state.translation.view.busy);
        assert!(!state.translation.view.error.is_empty());
        assert_eq!(
            state.translation.view.config.as_ref().unwrap().asr_gateway,
            "speech"
        );
        assert!(super::super::voice::gateway_asr(&state));
    }

    #[tokio::test]
    async fn embedded_viewer_has_no_settings_and_uses_only_the_selected_host() {
        let dir = tempfile::tempdir().unwrap();
        let (mut state, ctx) = send_recovery::tests::fixture(dir.path()).await;
        configure(
            &mut state,
            &ctx,
            Some(app::GatewaySettings {
                clear: true,
                ..Default::default()
            }),
            None,
        );
        assert!(!state.translation.view.supported && !state.translation.view.busy);
        state.chat.as_mut().unwrap().session.provider = "codex".into();
        let a = Host::new(&state, "mac", "codex");
        let b = Host::new(&state, "other", "codex");
        state.translation.hosts.insert(
            a.clone(),
            Lookup {
                error: String::new(),
                token: Some("new".into()),
                services: None,
            },
        );
        let status = |token: &str| Job::Services {
            host: a.clone(),
            token: token.into(),
        };
        let reply = || {
            Ok(LlmReply {
                services: Some(v1::LlmServices {
                    revision: "host-a".into(),
                    translation: true,
                    asr: true,
                    tts: true,
                }),
                ..Default::default()
            })
        };
        finish(&mut state, &ctx, status("old"), reply());
        state.voice_input = v1::VoiceInputStatus {
            enabled: true,
            supported: true,
            key_stored: true,
            api_format: "openai".into(),
            ..Default::default()
        };
        assert!(a.busy(&state) && asr(&state).is_none());
        assert!(!super::super::voice::available(&state));
        // Only this device's own recognizer could serve such a chat, so a
        // device without one has nothing to set up.
        assert_eq!(
            super::super::voice::needs_setup(&state),
            muster_agent::voice::ON_DEVICE
        );
        let send = app::AgentSend {
            text: "检查模块".into(),
            ..Default::default()
        };
        assert!(intercept(&mut state, &ctx, &send));
        state.chat.as_mut().unwrap().session.provider = "codex-cli".into();
        assert!(!intercept(&mut state, &ctx, &send));
        state.chat.as_mut().unwrap().session.provider = "codex".into();
        finish(&mut state, &ctx, status("new"), reply());
        assert_eq!(asr(&state).as_deref(), Some("host-a"));
        assert!(super::super::voice::available(&state));
        // The owner's own switch still counts; "off" on a device that never
        // had a service of its own is only where it starts.
        state.voice_input.enabled = false;
        state.voice_input.base_url = "https://example.com/v1".into();
        assert!(!super::super::voice::available(&state));
        assert!(super::super::voice::needs_setup(&state));
        state.voice_input.base_url.clear();
        assert_eq!(
            super::super::voice::available(&state),
            !muster_agent::voice::ON_DEVICE
        );
        state.voice_input.enabled = true;
        assert!(enabled(&state, state.chat.as_ref().unwrap()));
        assert!(a.services(&state).unwrap().tts && state.translation.view.config.is_none());
        assert!(switch(&state, "other", "codex", None).is_none());
        assert!(switch(&state, "mac", "claude", None).is_none());
        state.translation.session("one", &a);
        state.translation.session("two", &b);
        state.chat.as_mut().unwrap().device = "other".into();
        state.embedded = false;
        state.translation.view.config = Some(Box::new(v1::LlmConfig {
            revision: "viewer".into(),
            asr_gateway: "viewer".into(),
            ..Default::default()
        }));
        assert!(asr(&state).is_none());
        state.translation.hosts.get_mut(&a).unwrap().token = Some("changed".into());
        finish(&mut state, &ctx, status("changed"), Err(unexpected()));
        assert!(a.services(&state).is_none());
        assert_eq!(state.translation.sessions.len(), 1);
        assert_eq!(state.translation.sessions[0].id, "two");
    }

    /// A host from before the gateways has none, so a draft goes to it as it
    /// is. One that could not be asked still stops the draft.
    #[tokio::test]
    async fn a_host_without_gateways_takes_the_draft_untranslated() {
        let dir = tempfile::tempdir().unwrap();
        let (mut state, ctx) = send_recovery::tests::fixture(dir.path()).await;
        let chat = state.chat.as_mut().unwrap();
        chat.session.provider = "codex".into();
        let host = chat_host(&state).unwrap();
        let send = app::AgentSend {
            text: "检查模块".into(),
            ..Default::default()
        };
        let asked = |state: &mut State, code, message: &str| {
            state.translation.hosts.insert(
                host.clone(),
                Lookup {
                    error: String::new(),
                    token: Some("t".into()),
                    services: None,
                },
            );
            let error = muster_rpc::Error::Remote {
                code,
                message: message.into(),
                text: None,
            };
            let job = Job::Services {
                host: host.clone(),
                token: "t".into(),
            };
            finish(state, &ctx, job, Err(error.into()));
            intercept(state, &ctx, &send)
        };
        use v1::error::Code;
        assert!(!asked(&mut state, Code::Invalid, "empty request"));
        assert!(asr(&state).is_none());
        assert!(asked(&mut state, Code::Unauthorized, "not a member"));
        assert!(asked(&mut state, Code::Invalid, "check the settings"));
    }

    /// Every edit names the revision it was made on, so a refusal re-reads
    /// the settings once and keeps saying why the edit was refused.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_refused_edit_reads_the_settings_again_and_keeps_its_error() {
        let dir = tempfile::tempdir().unwrap();
        let (mut state, ctx) = send_recovery::tests::fixture(dir.path()).await;
        configure_test(&mut state);
        let job = |edit| Job::Settings {
            term: None,
            edit,
            voice: None,
        };
        finish(&mut state, &ctx, job(true), Err(unexpected()));
        let refused = state.translation.view.error.clone();
        assert!(!refused.is_empty() && state.translation.view.busy);
        let reply = Ok(LlmReply {
            config: Some(Box::new(v1::LlmConfig {
                revision: "newer".into(),
                ..Default::default()
            })),
            ..Default::default()
        });
        finish(&mut state, &ctx, job(false), reply);
        let view = &state.translation.view;
        assert_eq!(view.config.as_ref().unwrap().revision, "newer");
        assert_eq!(view.error, refused);
        assert!(!view.busy);
        // A read that fails is not asked again.
        finish(&mut state, &ctx, job(false), Err(unexpected()));
        assert!(!state.translation.view.busy);
    }

    #[tokio::test]
    async fn switch_is_local_to_the_session_and_disabling_discards_inflight_results() {
        let dir = tempfile::tempdir().unwrap();
        let (mut state, ctx) = send_recovery::tests::fixture(dir.path()).await;
        configure_test(&mut state);
        let chat = state.chat.as_ref().unwrap();
        let device = chat.device.clone();
        let session = chat.session.clone();
        state.chat.as_mut().unwrap().cache_key = agents::history_key(&state, &device, &session.id);
        assert!(switch(&state, "mac", "codex", None).unwrap().enabled);
        assert!(!switch(&state, "mac", "claude-cli", None).unwrap().enabled);
        assert!(
            switch(&state, "mac", "claude-cli", Some(true))
                .unwrap()
                .enabled
        );
        assert!(switch(&state, "mac", "orca-ide", None).is_none());
        let token = send(&mut state, &ctx);
        let toggle = |enabled| app::TranslationAction {
            action: app::translation_action::Action::SetEnabled as i32,
            device: device.clone(),
            session: session.id.clone(),
            enabled,
            ..Default::default()
        };
        action(&mut state, &ctx, toggle(false));
        finish(&mut state, &ctx, Job::Prompt(token), answer());
        assert!(state.pending_drafts.is_empty());
        assert!(!enabled(&state, state.chat.as_ref().unwrap()));
        assert_eq!(preference(&state, &ctx, &device, &session), Some(false));
        assert_eq!(preference(&state, &ctx, "another", &session), None);
        assert!(state.translation.sessions.is_empty());
        action(&mut state, &ctx, toggle(true));
        assert!(enabled(&state, state.chat.as_ref().unwrap()));
        assert_eq!(preference(&state, &ctx, &device, &session), Some(true));
        state.translation.view.config = None;
        assert!(
            !switch(&state, "mac", "codex", Some(true))
                .unwrap()
                .available
        );
    }

    #[tokio::test]
    async fn first_message_uses_verified_translation_and_keeps_the_original_on_failure() {
        let dir = tempfile::tempdir().unwrap();
        let (mut state, ctx) = send_recovery::tests::fixture(dir.path()).await;
        configure_test(&mut state);
        let mut input = app::NativeCreate {
            provider: "codex".into(),
            device_id: "mac".into(),
            prompt: "检查模块".into(),
            auto_translation: Some(false),
            ..Default::default()
        };
        assert!(!intercept_first(&mut state, &ctx, &input));
        input.auto_translation = Some(true);
        state.agents.native_create_draft = Some(input.clone());
        state.agents.native_creating = true;
        assert!(intercept_first(&mut state, &ctx, &input));
        let job = Job::First {
            token: state.translation.first_token.clone().unwrap(),
            network: state.network.as_ref().map(|n| n.network_id.clone()),
            revision: "r".into(),
        };
        finish(&mut state, &ctx, job, Err(unexpected()));
        assert!(!state.agents.native_creating);
        assert_eq!(state.agents.native_create_draft.as_ref(), Some(&input));
        let session = v1::AgentSession {
            id: "created".into(),
            provider: "codex".into(),
            ..Default::default()
        };
        let pair = TranslationPair {
            source: input.prompt,
            english: "Check the module".into(),
            ..Default::default()
        };
        created(
            &mut state,
            &ctx,
            "host",
            "codex",
            &session.id,
            Some(true),
            Some(pair.clone()),
        );
        assert_eq!(preference(&state, &ctx, "host", &session), Some(true));
        assert_eq!(
            state.translation.sessions.front().unwrap().history.front(),
            Some(&pair)
        );
    }

    /// Alt-Tab during a translation: on Windows the prompt is still sent when
    /// its translation arrives. Leaving the conversation still ends it.
    #[tokio::test]
    async fn a_prompt_being_translated_survives_another_app_in_front() {
        let dir = tempfile::tempdir().unwrap();
        let (mut state, ctx) = send_recovery::tests::fixture(dir.path()).await;
        configure_test(&mut state);
        send(&mut state, &ctx);
        state.chat_call_epoch += 1; // the conversation changed in another way
        super::super::lifecycle(&mut state, &ctx, app::Lifecycle::Background);
        observe(&mut state, &ctx);
        assert!(state.translation.pending.is_none());

        state.foreground = true;
        let token = send(&mut state, &ctx);
        let epoch = state.chat_call_epoch;
        super::super::lifecycle(&mut state, &ctx, app::Lifecycle::Background);
        assert_ne!(state.chat_call_epoch, epoch, "chat calls are cancelled");
        observe(&mut state, &ctx);
        assert_eq!(state.translation.pending.is_some(), cfg!(windows));
        assert_eq!(
            translating(&state, state.chat.as_ref().unwrap()),
            cfg!(windows)
        );
        finish(&mut state, &ctx, Job::Prompt(token), answer());
        assert_eq!(state.chat.as_ref().unwrap().sending, cfg!(windows));
    }

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    #[tokio::test]
    async fn reply_controls_do_not_retarget_drafts_and_changed_draft_target_rejects_late_results() {
        let dir = tempfile::tempdir().unwrap();
        let (mut state, ctx) = send_recovery::tests::fixture(dir.path()).await;
        configure_test(&mut state);
        let token = send(&mut state, &ctx);
        let mut prefs = app::TranslationPreferences {
            reply_to_english: true,
            excluded_language: app::translation_preferences::ExcludedLanguage::English as i32,
            ..Default::default()
        };
        preferences(&mut state, &ctx, prefs);
        assert_eq!(state.translation.pending.as_ref().unwrap().token, token);
        prefs.draft_to_chinese = true;
        preferences(&mut state, &ctx, prefs);
        assert_eq!(
            ctx.cache.get::<app::TranslationPreferences>(PREFERENCES),
            Some(prefs)
        );
        finish(&mut state, &ctx, Job::Prompt(token), answer());
        assert!(state.translation.pending.is_none());
        assert!(state.pending_drafts.is_empty());
        let c = state.chat.as_mut().unwrap();
        assert_eq!(c.draft.text, "检查模块");
        assert!(!c.sending);
        c.draft.text = "Check the module".into();
        agents::intent_agent_send(
            &mut state,
            &ctx,
            app::AgentSend {
                text: "Check the module".into(),
                draft_id: "checked".into(),
                ..Default::default()
            },
        );
        let token = state.translation.pending.as_ref().unwrap().token.clone();
        finish(
            &mut state,
            &ctx,
            Job::Prompt(token),
            Ok(LlmReply {
                text: "检查模块".into(),
                ..Default::default()
            }),
        );
        let c = state.chat.as_ref().unwrap();
        assert!(c.sending);
        let key = agents::cache_key(&state, "pending-send-v1", &c.device, &c.session.id);
        let saved = ctx.cache.get::<app::PendingAgentSend>(&key).unwrap();
        assert_eq!(saved.draft.unwrap().text, "Check the module");
        assert_eq!(saved.request.unwrap().text, "检查模块");
    }

    #[tokio::test]
    async fn translation_precedes_delivery_and_keeps_the_original_draft_for_its_receipt() {
        let dir = tempfile::tempdir().unwrap();
        let (mut state, ctx) = send_recovery::tests::fixture(dir.path()).await;
        configure_test(&mut state);
        let token = send(&mut state, &ctx);
        assert_eq!(token, send(&mut state, &ctx));
        assert!(state.pending_drafts.is_empty());
        finish(&mut state, &ctx, Job::Prompt(token), Err(unexpected()));
        assert!(!state.chat.as_ref().unwrap().sending);
        assert_eq!(state.chat.as_ref().unwrap().draft.text, "检查模块");
        let stale = send(&mut state, &ctx);
        state.chat.as_mut().unwrap().session.id = "other".into();
        finish(&mut state, &ctx, Job::Prompt(stale), answer());
        assert!(!state.chat.as_ref().unwrap().sending);
        let c = state.chat.as_mut().unwrap();
        c.session.provider = "codex".into();
        let token = send(&mut state, &ctx);
        finish(&mut state, &ctx, Job::Prompt(token), answer());
        let c = state.chat.as_ref().unwrap();
        assert!(c.sending);
        assert_eq!(state.pending_drafts[&c.pending_draft_id].text, "检查模块");
        let key = agents::cache_key(&state, "pending-send-v1", &c.device, &c.session.id);
        let saved = ctx.cache.get::<app::PendingAgentSend>(&key).unwrap();
        assert_eq!(saved.draft.unwrap().text, "检查模块");
        let request = saved.request.unwrap();
        assert_eq!(request.text, "Check the module");
        let chat = state.chat.as_mut().unwrap();
        chat.sending = false;
        let retry = app::AgentSend {
            text: "检查模块".into(),
            ..Default::default()
        };
        assert!(intercept(&mut state, &ctx, &retry));
        assert!(state.translation.pending.is_none());
        assert!(state.chat.as_ref().unwrap().unconfirmed.is_some());
        assert_eq!(request.session, "other");
        let m = v1::AgentMessage {
            id: "sent".into(),
            role: "user".into(),
            kind: "text".into(),
            text: request.text,
            ..Default::default()
        };
        state.chat.as_mut().unwrap().messages.push(m.clone());
        let mut blocks = [app::ChatBlock {
            parts: muster_terminal::commands::parts(&m, false),
            message: Some(m),
            ..Default::default()
        }];
        annotate(&state, state.chat.as_ref().unwrap(), &mut blocks);
        assert_eq!(blocks[0].parts[0].text, "Check the module");
        assert_eq!(blocks[0].parts[0].chinese, "检查模块");
    }

    #[tokio::test]
    async fn codex_pairs_the_next_escaped_prompt_without_changing_the_record() {
        let dir = tempfile::tempdir().unwrap();
        let (mut state, _ctx) = send_recovery::tests::fixture(dir.path()).await;
        configure_test(&mut state);
        let chat = state.chat.as_mut().unwrap();
        chat.session.provider = "codex".into();
        let observed = r"Describe \`git status\`.";
        let message = |id: &str| v1::AgentMessage {
            id: id.into(),
            role: "user".into(),
            kind: "text".into(),
            text: observed.into(),
            ..Default::default()
        };
        chat.messages = vec![message("before")];
        admitted(&mut state, "说明 `git status`。", "Describe `git status`.");
        state.chat.as_mut().unwrap().messages.push(message("after"));
        let chat = state.chat.as_ref().unwrap();
        let mut blocks: Vec<_> = chat
            .messages
            .iter()
            .map(|m| app::ChatBlock {
                parts: muster_terminal::commands::parts(m, false),
                message: Some(m.clone()),
                ..Default::default()
            })
            .collect();
        annotate(&state, chat, &mut blocks);
        assert!(blocks[0].parts[0].chinese.is_empty());
        assert_eq!(blocks[1].parts[0].text, observed);
        assert_eq!(blocks[1].parts[0].chinese, "说明 `git status`。");
    }

    #[tokio::test]
    async fn non_chinese_inputs_bypass_translation_on_create_and_send() {
        let dir = tempfile::tempdir().unwrap();
        let (mut state, ctx) = send_recovery::tests::fixture(dir.path()).await;
        configure_test(&mut state);
        for provider in ["codex", "claude"] {
            state.chat.as_mut().unwrap().session.provider = provider.into();
            for text in ["Check the module", "Vérifiez le module", "모듈 확인"] {
                assert!(!intercept_first(
                    &mut state,
                    &ctx,
                    &app::NativeCreate {
                        provider: provider.into(),
                        prompt: text.into(),
                        ..Default::default()
                    }
                ));
                assert!(!intercept(
                    &mut state,
                    &ctx,
                    &app::AgentSend {
                        text: text.into(),
                        ..Default::default()
                    }
                ));
            }
        }
        assert!(state.translation.pending.is_none());
        assert!(state.translation.first_token.is_none());
    }

    #[test]
    fn one_action_row_per_finished_turn_keeps_work_and_streaming_prose_clear() {
        let block = |role: &str, kind: &str, phase: &str| app::ChatBlock {
            kind: "message".into(),
            completed: true,
            message: Some(v1::AgentMessage {
                id: "row".into(),
                role: role.into(),
                kind: kind.into(),
                phase: phase.into(),
                text: "Test prose".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut rows = vec![
            block("user", "text", ""),
            block("assistant", "text", "commentary"),
            block("assistant", "text", ""),
            block("assistant", "text", "final_answer"),
            block("system", "turn_summary", ""),
            block("user", "text", ""),
            app::ChatBlock {
                kind: "working".into(),
                children: vec![block("assistant", "text", "")],
                ..Default::default()
            },
            block("assistant", "text", ""),
            block("user", "text", ""),
            app::ChatBlock {
                completed: false,
                ..block("assistant", "text", "final_answer")
            },
        ];
        turn_actions(&mut rows, true, true, Default::default());
        assert_eq!(
            rows.iter()
                .enumerate()
                .filter_map(|(i, b)| (b.can_speak || b.can_adjust).then_some(i))
                .collect::<Vec<_>>(),
            [3, 7]
        );
        assert!(rows[3].can_speak && rows[3].can_adjust);
        assert!(!rows[6].children[0].can_speak);
    }

    #[tokio::test]
    async fn detached_agent_stream_forwards_prose_to_its_own_translation_rpc() {
        use tokio::sync::mpsc;
        struct HostFixture(mpsc::UnboundedSender<LlmRequest>);
        impl muster_rpc::Handler for HostFixture {
            fn call(
                &self,
                _: muster_rpc::Context,
                request: Req,
                events: muster_rpc::EventSink,
            ) -> muster_rpc::HandlerFuture<'_> {
                Box::pin(async move {
                    match request {
                        Req::AgentWatch(w) => {
                            assert_eq!(w.session, "session");
                            let state = v1::agent_event::Ev::State(v1::AgentSession {
                                id: w.session,
                                provider: "claude".into(),
                                ..Default::default()
                            });
                            let message = |kind: &str| {
                                v1::agent_event::Ev::Message(v1::AgentMessage {
                                    id: kind.into(),
                                    role: "assistant".into(),
                                    text: format!("Live {kind}"),
                                    kind: kind.into(),
                                    ..Default::default()
                                })
                            };
                            for ev in [
                                state,
                                message("tool_call"),
                                message("text"),
                                message("text"),
                            ] {
                                events
                                    .send(v1::event::Ev::AgentEvent(v1::AgentEvent {
                                        ev: Some(ev),
                                    }))
                                    .await
                                    .unwrap();
                            }
                            events.cancelled().cancelled().await;
                            Resp::Ack(v1::Ack {})
                        }
                        Req::AgentMessages(r) => Resp::AgentMessages(v1::AgentMessagePage {
                            session: r.session,
                            ..Default::default()
                        }),
                        Req::Llm(r) => {
                            self.0.send(r).unwrap();
                            Resp::Llm(LlmReply {
                                text: "实时内容".into(),
                                ..Default::default()
                            })
                        }
                        _ => Resp::Ack(v1::Ack {}),
                    }
                })
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let (mut state, mut ctx) = send_recovery::tests::fixture(dir.path()).await;
        configure_test(&mut state);
        let path = dir.path().join("live.sock");
        let listener = muster_local::Listener::bind(&path).unwrap();
        let (sent, mut requests) = mpsc::unbounded_channel();
        let handler = Arc::new(HostFixture(sent));
        let accept = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(muster_rpc::serve(
                    stream,
                    muster_rpc::Principal::Local,
                    handler.clone(),
                ));
            }
        });
        ctx.backend = Arc::new(
            crate::backend::Backend::connect(
                &crate::AppConfig {
                    dir: dir.path().into(),
                    mode: crate::Mode::Socket { path },
                    allow_loopback: true,
                },
                ctx.shell.clone(),
            )
            .await
            .unwrap(),
        );
        let (tx, mut rx) = mpsc::unbounded_channel();
        ctx.tx = tx;
        observe(&mut state, &ctx);
        state.chat = None;
        state.screen = Screen::Agents;
        observe(&mut state, &ctx);
        tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(item) = rx.recv().await {
                if let Loop::Msg(msg) = item {
                    super::super::msg(&mut state, &ctx, *msg);
                    observe(&mut state, &ctx);
                    if !state.translation.sessions[0].rows.is_empty() {
                        break;
                    }
                }
            }
        })
        .await
        .unwrap();
        let r = requests.try_recv().unwrap();
        assert_eq!(r.action(), Action::TranslateToChinese);
        assert_eq!(
            (r.provider.as_str(), r.translation_session.as_str()),
            ("claude", "session")
        );
        assert_eq!(r.text, "Live text");
        assert_eq!(
            state.translation.sessions[0].rows[0].pair.chinese,
            "实时内容"
        );
        assert!(requests.try_recv().is_err());
        state.cancel_all();
        accept.abort();
    }

    #[tokio::test]
    async fn live_events_survive_outline_compaction_background_and_navigation() {
        let dir = tempfile::tempdir().unwrap();
        let (mut state, ctx) = send_recovery::tests::fixture(dir.path()).await;
        configure_test(&mut state);
        let chat = state.chat.as_mut().unwrap();
        chat.history_browsing = true;
        let id = identity(chat);
        let device = chat.device.clone();
        let target = chat.session.id.clone();
        let message = v1::AgentMessage {
            id: "live".into(),
            role: "assistant".into(),
            kind: "text".into(),
            text: "Output before a view exists".into(),
            ..Default::default()
        };
        state.foreground = false;
        output::incoming(&mut state, &device, "other", &message);
        assert!(state.translation.sessions.is_empty());
        output::incoming(&mut state, &device, &target, &message);
        // No visible message, even during the first dispatch.
        observe(&mut state, &ctx);
        let s = &state.translation.sessions[0];
        assert_eq!(s.live.session, target);
        let active = s.active.as_ref().unwrap();
        assert_eq!(active.source, message.text);
        let token = active.token.clone();
        let cancel = active._guard.token().clone();
        state.chat = None;
        observe(&mut state, &ctx);
        assert!(!cancel.is_cancelled());
        finish(
            &mut state,
            &ctx,
            Job::Output { session: id, token },
            answer(),
        );
        assert_eq!(state.translation.sessions[0].rows[0].id, "live");
        output::remove(&mut state, &device, &[target]);
        assert!(state.translation.sessions.is_empty());
    }

    #[tokio::test]
    async fn earlier_answers_catch_up_and_a_manual_refresh_survives_a_busy_session() {
        let dir = tempfile::tempdir().unwrap();
        let (mut state, ctx) = send_recovery::tests::fixture(dir.path()).await;
        configure_test(&mut state);
        let chat = state.chat.as_mut().unwrap();
        let record = |id: &str, role: &str| v1::AgentMessage {
            id: id.into(),
            role: role.into(),
            kind: "text".into(),
            text: format!("{id} paragraph.\n\nNext paragraph."),
            ..Default::default()
        };
        chat.messages = vec![
            record("one", "assistant"),
            record("prompt", "user"),
            record("two", "assistant"),
            record("again", "user"),
            record("latest", "assistant"),
        ];
        let request = app::TranslationAction {
            device: chat.device.clone(),
            session: chat.session.id.clone(),
            message_id: "one".into(),
            action: app::translation_action::Action::Retry as i32,
            ..Default::default()
        };
        let session = identity(chat);
        observe(&mut state, &ctx);
        let first = state.translation.sessions[0].active.as_ref().unwrap();
        assert_eq!(first.message, "latest");
        let token = first.token.clone();
        action(&mut state, &ctx, request.clone());
        action(&mut state, &ctx, request);
        finish(
            &mut state,
            &ctx,
            Job::Output {
                session: session.clone(),
                token,
            },
            answer(),
        );
        observe(&mut state, &ctx);
        let next = state.translation.sessions[0].active.as_ref().unwrap();
        assert!(next.manual);
        assert_eq!(next.message, "one");
        let token = next.token.clone();
        finish(&mut state, &ctx, Job::Output { session, token }, answer());
        observe(&mut state, &ctx);
        let last = state.translation.sessions[0].active.as_ref().unwrap();
        assert_eq!(last.message, "two");
        assert!(!last.manual);
    }

    #[tokio::test]
    async fn visible_older_reasoning_uses_original_record_and_has_no_turn_actions() {
        use app::translation_action::Action as Intent;
        for provider in ["codex", "claude", "deepseek"] {
            let dir = tempfile::tempdir().unwrap();
            let (mut state, ctx) = send_recovery::tests::fixture(dir.path()).await;
            configure_test(&mut state);
            let chat = state.chat.as_mut().unwrap();
            chat.session.provider = provider.into();
            let thought = v1::AgentMessage {
                id: "older".into(),
                role: "assistant".into(),
                kind: "text".into(),
                phase: "reasoning".into(),
                text: "Inspecting the module.".into(),
                ..Default::default()
            };
            chat.messages = vec![thought.clone()];
            chat.messages.extend((0..100).map(|i| v1::AgentMessage {
                id: format!("later-{i}"),
                text: "已检查".into(),
                ..thought.clone()
            }));
            let session = identity(chat);
            let visible = app::TranslationAction {
                device: chat.device.clone(),
                session: chat.session.id.clone(),
                message_id: thought.id.clone(),
                action: Intent::Visible as i32,
                ..Default::default()
            };
            observe(&mut state, &ctx);
            let block = || app::ChatBlock {
                kind: "reasoning".into(),
                completed: true,
                parts: muster_terminal::commands::parts(&thought, true),
                message: Some(thought.clone()),
                ..Default::default()
            };
            let mut pending = [block()];
            annotate(&state, state.chat.as_ref().unwrap(), &mut pending);
            assert!(pending[0].translation_pending);
            assert!(state.translation.sessions[0].active.is_none());
            action(
                &mut state,
                &ctx,
                app::TranslationAction {
                    message_id: "not-loaded".into(),
                    ..visible.clone()
                },
            );
            assert!(state.translation.sessions[0].live.queued_ids().is_empty());
            action(&mut state, &ctx, visible.clone());
            action(&mut state, &ctx, visible);
            assert_eq!(state.translation.sessions[0].live.queued_ids(), ["older"]);
            observe(&mut state, &ctx);
            let active = state.translation.sessions[0].active.as_ref().unwrap();
            assert_eq!(active.source, thought.text);
            let token = active.token.clone();
            finish(
                &mut state,
                &ctx,
                Job::Output { session, token },
                Ok(LlmReply {
                    text: "正在检查模块。".into(),
                    ..Default::default()
                }),
            );
            let mut translated = [block()];
            annotate(&state, state.chat.as_ref().unwrap(), &mut translated);
            let b = &translated[0];
            assert_eq!(b.parts[0].chinese, "正在检查模块。");
            assert_eq!(b.message.as_ref(), Some(&thought));
            assert!(!b.translation_pending && !b.can_speak && !b.can_adjust);
        }
    }

    #[tokio::test]
    async fn loaded_work_catches_up_only_displayable_prose() {
        let dir = tempfile::tempdir().unwrap();
        let (mut state, ctx) = send_recovery::tests::fixture(dir.path()).await;
        configure_test(&mut state);
        let chat = state.chat.as_mut().unwrap();
        chat.messages = vec![v1::AgentMessage {
            id: "work".into(),
            kind: muster_proto::outline::KIND.into(),
            ..Default::default()
        }];
        let text = v1::AgentMessage {
            id: "prose".into(),
            role: "assistant".into(),
            kind: "text".into(),
            text: "Checking a module.".into(),
            ..Default::default()
        };
        chat.work.insert(
            "work".into(),
            crate::state::Work::Loaded {
                records: vec![
                    text.clone(),
                    v1::AgentMessage {
                        id: "thinking".into(),
                        phase: "reasoning".into(),
                        ..text.clone()
                    },
                    v1::AgentMessage {
                        id: "command".into(),
                        kind: "tool_call".into(),
                        ..text
                    },
                ],
                omitted: 0,
            },
        );
        observe(&mut state, &ctx);
        assert_eq!(
            state.translation.sessions[0]
                .active
                .as_ref()
                .unwrap()
                .message,
            "thinking"
        );
        assert_eq!(state.translation.sessions[0].live.queued_ids(), ["prose"]);
    }

    #[tokio::test]
    async fn hidden_history_still_uses_the_live_tail_and_respects_opt_out() {
        let dir = tempfile::tempdir().unwrap();
        let (mut state, ctx) = send_recovery::tests::fixture(dir.path()).await;
        configure_test(&mut state);
        let chat = state.chat.as_mut().unwrap();
        chat.history_browsing = true;
        chat.history_end = Some("old".into());
        chat.messages = vec![
            v1::AgentMessage {
                id: "old".into(),
                role: "assistant".into(),
                text: "Old answer".into(),
                ..Default::default()
            },
            v1::AgentMessage {
                id: "new".into(),
                role: "user".into(),
                text: "Next question".into(),
                ..Default::default()
            },
            v1::AgentMessage {
                id: "tail".into(),
                role: "assistant".into(),
                text: "Fresh answer".into(),
                ..Default::default()
            },
        ];
        let device = chat.device.clone();
        let target = chat.session.id.clone();
        let m = chat.messages.last().unwrap().clone();
        observe(&mut state, &ctx);
        let active = state.translation.sessions[0].active.as_ref().unwrap();
        assert_eq!(active.message, "tail");
        let cancel = active._guard.token().clone();
        action(
            &mut state,
            &ctx,
            app::TranslationAction {
                device: device.clone(),
                session: target.clone(),
                action: app::translation_action::Action::SetEnabled as i32,
                enabled: false,
                ..Default::default()
            },
        );
        output::incoming(&mut state, &device, &target, &m);
        observe(&mut state, &ctx);
        assert!(cancel.is_cancelled());
        assert!(state.translation.sessions.is_empty());
    }

    #[tokio::test]
    async fn superseded_failures_skip_the_error_row_and_release_the_latest_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let (mut state, ctx) = send_recovery::tests::fixture(dir.path()).await;
        configure_test(&mut state);
        let chat = state.chat.as_mut().unwrap();
        chat.messages = vec![
            v1::AgentMessage {
                id: "answer".into(),
                role: "assistant".into(),
                kind: "text".into(),
                text: "Checking".into(),
                ..Default::default()
            },
            v1::AgentMessage {
                id: "result".into(),
                role: "user".into(),
                kind: "tool_result".into(),
                text: "tool output".into(),
                ..Default::default()
            },
        ];
        let session = identity(chat);
        observe(&mut state, &ctx);
        let active = state.translation.sessions[0].active.as_ref().unwrap();
        let token = active.token.clone();
        let stale = active.stale.clone();
        state.chat.as_mut().unwrap().messages[0]
            .text
            .push_str(" the module");
        observe(&mut state, &ctx);
        assert!(stale.is_cancelled());
        finish(
            &mut state,
            &ctx,
            Job::Output { session, token },
            Err(unexpected()),
        );
        assert!(state.translation.sessions[0].rows.is_empty());
        observe(&mut state, &ctx);
        let active = state.translation.sessions[0].active.as_ref().unwrap();
        assert_eq!(active.source, "Checking the module");
        let cancel = active._guard.token().clone();
        state.foreground = false;
        observe(&mut state, &ctx);
        assert!(!cancel.is_cancelled());
        assert!(state.translation.sessions[0].active.is_some());
    }

    #[tokio::test]
    async fn chinese_output_drops_foreign_prefixes_and_bypasses_automatic_and_manual_work() {
        use app::translation_action::Action as Intent;
        for provider in ["codex", "claude", "deepseek"] {
            for on_device in [false, true] {
                let dir = tempfile::tempdir().unwrap();
                let (mut state, ctx) = send_recovery::tests::fixture(dir.path()).await;
                configure_test(&mut state);
                state.translation.preferences.on_device = on_device;
                let chat = state.chat.as_mut().unwrap();
                chat.session.provider = provider.into();
                let mut reply = v1::AgentMessage {
                    id: "answer".into(),
                    role: "assistant".into(),
                    kind: "text".into(),
                    text: "Muster".into(),
                    ..Default::default()
                };
                let mut thought = v1::AgentMessage {
                    id: "step".into(),
                    phase: "reasoning".into(),
                    text: "Checking".into(),
                    ..reply.clone()
                };
                let mut a = app::TranslationAction {
                    device: chat.device.clone(),
                    session: chat.session.id.clone(),
                    message_id: reply.id.clone(),
                    ..Default::default()
                };
                chat.messages = vec![thought.clone(), reply.clone()];
                let id = identity(chat);
                observe(&mut state, &ctx);
                let s = &state.translation.sessions[0];
                let active = s.active.as_ref().unwrap();
                let cancel = active._guard.token().clone();
                let token = active.token.clone();
                assert_eq!(s.live.queued_ids(), ["step"]);

                reply.text = "Muster 已支持 iOS 和 macOS。".into();
                thought.text = "已检查 API。".into();
                state.chat.as_mut().unwrap().messages = vec![thought, reply.clone()];
                observe(&mut state, &ctx);
                assert!(cancel.is_cancelled());
                finish(
                    &mut state,
                    &ctx,
                    Job::Output { session: id, token },
                    answer(),
                );
                for intent in [Intent::Visible, Intent::Retry] {
                    a.action = intent as i32;
                    action(&mut state, &ctx, a.clone());
                    observe(&mut state, &ctx);
                }
                let s = &state.translation.sessions[0];
                assert!(s.active.is_none() && s.live.queued_ids().is_empty());
                assert!(s.rows.is_empty() && s.history.is_empty());
                let mut blocks = [app::ChatBlock {
                    kind: "message".into(),
                    completed: true,
                    parts: muster_terminal::commands::parts(&reply, false),
                    message: Some(reply.clone()),
                    ..Default::default()
                }];
                annotate(&state, state.chat.as_ref().unwrap(), &mut blocks);
                let b = &blocks[0];
                assert!(!b.translation_pending && !b.can_adjust && !b.can_edit_terms);
                assert!(b.translation_error.is_empty());
                assert_eq!(b.parts[0].text, reply.text);
                assert!(b.parts[0].chinese.is_empty() && b.parts[0].raw_translation.is_empty());
            }
        }
    }

    #[tokio::test]
    async fn live_output_coalesces_and_never_replaces_the_source_or_crosses_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let (mut state, ctx) = send_recovery::tests::fixture(dir.path()).await;
        configure_test(&mut state);
        let c = state.chat.as_mut().unwrap();
        let reply = v1::AgentMessage {
            id: "reply".into(),
            role: "assistant".into(),
            kind: "text".into(),
            text: "Check".into(),
            ..Default::default()
        };
        c.messages = vec![
            reply.clone(),
            v1::AgentMessage {
                id: "tool".into(),
                kind: "tool_call".into(),
                ..reply.clone()
            },
        ];
        let session = identity(c);
        observe(&mut state, &ctx);
        let token = state.translation.sessions[0]
            .active
            .as_ref()
            .unwrap()
            .token
            .clone();
        state.chat.as_mut().unwrap().messages[0].text = "Check the module".into();
        observe(&mut state, &ctx);
        assert_eq!(
            state.translation.sessions[0]
                .active
                .as_ref()
                .map(|a| &a.token),
            Some(&token)
        );
        finish(
            &mut state,
            &ctx,
            Job::Output {
                session: session.clone(),
                token,
            },
            Ok(LlmReply {
                text: "检查模块".into(),
                ..Default::default()
            }),
        );
        observe(&mut state, &ctx);
        let token = state.translation.sessions[0]
            .active
            .as_ref()
            .unwrap()
            .token
            .clone();
        finish(
            &mut state,
            &ctx,
            Job::Output {
                session: session.clone(),
                token,
            },
            Ok(LlmReply {
                text: "检查模块".into(),
                ..Default::default()
            }),
        );
        let mut blocks = [app::ChatBlock {
            parts: muster_terminal::commands::parts(
                &state.chat.as_ref().unwrap().messages[0],
                false,
            ),
            message: Some(state.chat.as_ref().unwrap().messages[0].clone()),
            ..Default::default()
        }];
        annotate(&state, state.chat.as_ref().unwrap(), &mut blocks);
        assert_eq!(blocks[0].parts[0].chinese, "检查模块");
        assert_eq!(blocks[0].message.as_ref().unwrap().text, "Check the module");
        let mut working = [app::ChatBlock {
            children: vec![app::ChatBlock {
                id: "step".into(),
                parts: muster_terminal::commands::parts(blocks[0].message.as_ref().unwrap(), false),
                message: blocks[0].message.clone(),
                ..Default::default()
            }],
            step_preview: vec![app::ChatActivityRow {
                id: "step".into(),
                title: "Check the module".into(),
                ..Default::default()
            }],
            ..Default::default()
        }];
        annotate(&state, state.chat.as_ref().unwrap(), &mut working);
        assert_eq!(
            working[0].step_preview[0].title,
            "Check the module · 检查模块"
        );
        assert_eq!(
            state.translation.sessions.front().unwrap().history[0].chinese,
            "检查模块"
        );
        assert_eq!(state.translation.sessions.front().unwrap().history.len(), 1);
        state.chat.as_mut().unwrap().device = "another".into();
        let other = identity(state.chat.as_ref().unwrap());
        assert_ne!(session, other);
        assert!(state.translation.sessions.iter().all(|s| s.id != other));
        state.chat.as_mut().unwrap().session.provider = "orca".into();
        assert!(!enabled(&state, state.chat.as_ref().unwrap()));
    }

    #[tokio::test]
    async fn desktop_translation_preferences_compose_and_persist_without_changing_the_route() {
        use app::translation_preference_change::Setting;
        let dir = tempfile::tempdir().unwrap();
        let (mut state, ctx) = send_recovery::tests::fixture(dir.path()).await;
        state.embedded = false;
        let change = |s: &mut State, field| {
            change_preference(
                s,
                &ctx,
                app::TranslationPreferenceChange {
                    setting: Some(field),
                },
            )
        };
        let apple = cfg!(any(target_os = "macos", target_os = "ios"));
        change(&mut state, Setting::OnDevice(true));
        assert_eq!(state.translation.preferences.on_device, apple);
        change(&mut state, Setting::DraftToChinese(true));
        change(&mut state, Setting::ReplyToEnglish(true));
        change(&mut state, Setting::TranslationOnly(true));
        let excluded = app::translation_preferences::ExcludedLanguage::Japanese as i32;
        change(&mut state, Setting::ExcludedLanguage(excluded));
        let saved = app::TranslationPreferences {
            on_device: apple,
            translation_only: true,
            reply_to_english: true,
            draft_to_chinese: true,
            excluded_language: excluded,
        };
        assert_eq!(state.translation.preferences, saved);
        let revision = state.translation.revision;
        change(&mut state, Setting::ExcludedLanguage(-1));
        change(&mut state, Setting::ReplyToEnglish(true));
        change_preference(&mut state, &ctx, Default::default());
        assert_eq!(state.translation.revision, revision);
        assert_eq!(
            ctx.cache.get::<app::TranslationPreferences>(PREFERENCES),
            Some(saved)
        );
        change(&mut state, Setting::OnDevice(false));
        assert_eq!(
            state.translation.preferences,
            app::TranslationPreferences {
                on_device: false,
                ..saved
            }
        );
    }

    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    #[tokio::test]
    async fn unsupported_translation_preferences_leave_the_current_route_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let (mut state, ctx) = send_recovery::tests::fixture(dir.path()).await;
        state.embedded = true;
        let previous = state.translation.preferences;
        preferences(
            &mut state,
            &ctx,
            app::TranslationPreferences {
                on_device: true,
                translation_only: true,
                ..Default::default()
            },
        );
        assert_eq!(state.translation.preferences, previous);
        assert_eq!(
            ctx.cache.get::<app::TranslationPreferences>(PREFERENCES),
            None
        );
    }

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    #[tokio::test]
    async fn embedded_system_translation_works_without_a_gateway_and_new_route_drops_old_results() {
        let dir = tempfile::tempdir().unwrap();
        let (mut state, ctx) = send_recovery::tests::fixture(dir.path()).await;
        configure_test(&mut state);
        state.embedded = true;
        state.translation.view = Default::default();
        let message = v1::AgentMessage {
            id: "step".into(),
            role: "assistant".into(),
            kind: "text".into(),
            phase: "reasoning".into(),
            text: "**Choosing group slots**".into(),
            ..Default::default()
        };
        let chat = state.chat.as_mut().unwrap();
        chat.session.provider = "codex".into();
        chat.messages = vec![message.clone()];
        let session = identity(chat);
        let mut prefs = app::TranslationPreferences {
            on_device: true,
            translation_only: false,
            ..Default::default()
        };
        preferences(&mut state, &ctx, prefs);
        assert_eq!(
            ctx.cache.get::<app::TranslationPreferences>(PREFERENCES),
            Some(prefs)
        );
        assert!(enabled(&state, state.chat.as_ref().unwrap()));
        observe(&mut state, &ctx);
        let token = state.translation.sessions[0]
            .active
            .as_ref()
            .unwrap()
            .token
            .clone();
        finish(
            &mut state,
            &ctx,
            Job::Output { session, token },
            Ok(LlmReply {
                text: "**选择分组位置**".into(),
                ..Default::default()
            }),
        );
        let projected = |state: &State| {
            let mut blocks = [app::ChatBlock {
                parts: muster_terminal::commands::parts(&message, false),
                message: Some(message.clone()),
                ..Default::default()
            }];
            annotate(state, state.chat.as_ref().unwrap(), &mut blocks);
            blocks[0].parts[0].clone()
        };
        assert_eq!(projected(&state).chinese, "**选择分组位置**");
        assert!(!projected(&state).translation_only);
        prefs.translation_only = true;
        preferences(&mut state, &ctx, prefs);
        assert!(projected(&state).translation_only);
        assert_eq!(projected(&state).raw_translation, "**选择分组位置**");
        assert_eq!(projected(&state).text, message.text);
        assert!(state.translation.sessions[0].history.is_empty());
        preferences(&mut state, &ctx, Default::default());
        assert!(state.translation.sessions.is_empty());
        assert!(projected(&state).chinese.is_empty());
    }

    #[tokio::test]
    async fn visible_reasoning_gets_the_next_slot_even_when_the_live_queue_is_full() {
        let dir = tempfile::tempdir().unwrap();
        let (mut state, ctx) = send_recovery::tests::fixture(dir.path()).await;
        configure_test(&mut state);
        let chat = state.chat.as_mut().unwrap();
        chat.messages = (0..90)
            .map(|i| v1::AgentMessage {
                id: format!("step-{i}"),
                role: "assistant".into(),
                kind: "text".into(),
                phase: "reasoning".into(),
                text: format!("Choosing group slots {i}"),
                ..Default::default()
            })
            .collect();
        let chat = state.chat.as_ref().unwrap();
        let id = identity(chat);
        let visible = app::TranslationAction {
            device: chat.device.clone(),
            session: chat.session.id.clone(),
            message_id: "step-0".into(),
            action: app::translation_action::Action::Visible as i32,
            ..Default::default()
        };
        observe(&mut state, &ctx);
        let token = state.translation.sessions[0]
            .active
            .as_ref()
            .unwrap()
            .token
            .clone();
        let event = v1::AgentMessage {
            id: "latest".into(),
            role: "assistant".into(),
            kind: "text".into(),
            text: "Reviewing changes.".into(),
            ..Default::default()
        };
        output::incoming(&mut state, &visible.device, &visible.session, &event);
        assert_eq!(state.translation.sessions[0].live.queued_ids().len(), 64);
        action(&mut state, &ctx, visible);
        finish(
            &mut state,
            &ctx,
            Job::Output { session: id, token },
            answer(),
        );
        observe(&mut state, &ctx);
        assert_eq!(
            state.translation.sessions[0]
                .active
                .as_ref()
                .unwrap()
                .message,
            "step-0"
        );
    }

    #[test]
    fn glossary_updates_are_exact_and_single_line() {
        assert!(needs_chinese("All tests passed."));
        assert!(needs_chinese("La vérification a réussi."));
        assert!(needs_chinese("已完成。One step left."));
        assert!(!needs_chinese("检查已完成，共 12 项。"));
        assert!(!needs_chinese("42 ✅"));
        assert!(han("Read 模块.rs"));
        assert!(!han("Read module.rs"));
        assert_eq!(
            upsert("组件 = component\n模块 = unit", "模块", "module", false).unwrap(),
            "组件 = component\n模块 = module"
        );
        assert_eq!(
            upsert("单元 = module", "module", "模块", true).unwrap(),
            "模块 = module"
        );
        assert!(upsert("", "模块", "a\nb", false).is_none());
        assert!(upsert("", "=", "module", false).is_none());
    }
}
