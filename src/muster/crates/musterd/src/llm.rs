//! Host-owned LLM gateway (ADR 0010, ADR 0024). The caller cannot choose
//! an upstream path, headers or model for an individual operation.
use crate::{Daemon, Error, voice};
use muster_agent::{
    ax_agent::{Auth, Config},
    display, voice as speech,
};
use muster_proto::v1::{LlmConfig, LlmReply, LlmRequest, llm_request::Action};
use serde_json::json;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

const MAX_TEXT: usize = 96 * 1024;
const MAX_AUDIO: usize = 6 * 1024 * 1024;

fn invalid() -> Error {
    Error::Invalid(display!(daemon_errors::GATEWAY_SETTINGS))
}
fn failed() -> Error {
    Error::Unavailable(display!(daemon_errors::GATEWAY_FAILED))
}
fn credential() -> Error {
    Error::Unavailable(display!(daemon_errors::GATEWAY_KEY))
}
/// The record itself could not be read or written, whatever the keys in it.
fn storage() -> Error {
    Error::Unavailable(display!(daemon_errors::GATEWAY_STORAGE))
}
fn changed() -> Error {
    Error::Conflict(display!(daemon_errors::GATEWAY_CHANGED))
}

const DEEPSEEK: &str = "https://api.deepseek.com";

fn normalize(mut c: LlmConfig) -> Result<LlmConfig, Error> {
    if c.gateways.len() > 16 {
        return Err(invalid());
    }
    let mut ids = std::collections::HashSet::new();
    let mut names = std::collections::HashSet::new();
    for g in &mut c.gateways {
        g.name = g.name.trim().to_owned();
        if g.id.is_empty()
            || g.id.len() > 64
            || !g.id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || !ids.insert(g.id.clone())
            || g.name.is_empty()
            || g.name.len() > 100
            || g.name.chars().any(char::is_control)
            || !names.insert(g.name.to_lowercase())
            || g.base_url.trim().is_empty()
        {
            return Err(invalid());
        }
        let ax = Config {
            base_url: g.base_url.trim().into(),
            ..Default::default()
        };
        g.base_url = ax.endpoint()?.as_str().trim_end_matches('/').into();
    }
    for model in [
        &mut c.ax_model,
        &mut c.translation_model,
        &mut c.asr_model,
        &mut c.tts_model,
        &mut c.voice,
    ] {
        *model = muster_agent::ax_agent::checked_model(model)?;
    }
    for (id, model, speech) in [
        (&c.ax_gateway, &c.ax_model, false),
        (&c.translation_gateway, &c.translation_model, false),
        (&c.asr_gateway, &c.asr_model, true),
        (&c.tts_gateway, &c.tts_model, true),
    ] {
        if id.is_empty() {
            continue;
        }
        let gateway = c
            .gateways
            .iter()
            .find(|g| g.id == *id)
            .ok_or_else(invalid)?;
        if speech && gateway.base_url == DEEPSEEK {
            if id == &c.tts_gateway && !matches!(c.voice.as_str(), "" | "stella" | "tide") {
                return Err(invalid());
            }
        } else if model.is_empty() {
            return Err(invalid());
        }
    }
    if c.glossary.len() > 8192
        || c.glossary.lines().any(|line| {
            !line.trim().is_empty()
                && !line.split_once('=').is_some_and(|(a, b)| {
                    [a, b]
                        .iter()
                        .all(|s| !s.trim().is_empty() && s.len() <= 256 && !s.contains('='))
                })
        })
    {
        return Err(invalid());
    }
    Ok(c)
}

/// One atomic update of the host's secret store covers routes, normalized
/// roots and all the credentials. Only the public configuration crosses the
/// RPC boundary.
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Settings {
    #[serde(default)]
    cache_key: Option<[u8; 32]>,
    config: LlmConfig,
    keys: HashMap<String, String>,
}

impl Settings {
    fn route(&self, id: &str) -> Result<(&str, &str), Error> {
        let g = self
            .config
            .gateways
            .iter()
            .find(|g| g.id == id)
            .ok_or_else(invalid)?;
        let key = self
            .keys
            .get(id)
            .filter(|k| !k.is_empty())
            .ok_or_else(credential)?;
        Ok((&g.base_url, key))
    }

    fn updated(
        &self,
        config: LlmConfig,
        supplied: &HashMap<String, String>,
    ) -> Result<Self, Error> {
        if config.revision != self.config.revision {
            return Err(changed());
        }
        let mut config = normalize(config)?;
        let mut keys = HashMap::new();
        for g in &config.gateways {
            let key = match supplied
                .get(&g.id)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            {
                Some(k) if k.len() <= 4096 && k.bytes().all(|b| b.is_ascii_graphic()) => k,
                Some(_) => return Err(credential()),
                None => {
                    let (root, k) = self.route(&g.id).map_err(|_| credential())?;
                    if root != g.base_url {
                        return Err(credential());
                    }
                    k
                }
            };
            keys.insert(g.id.clone(), key.to_owned());
        }
        config.revision = hex::encode(rand::random::<[u8; 16]>());
        Ok(Self {
            config,
            keys,
            cache_key: Some(rand::random()),
        })
    }

    fn ax(&self) -> Result<Option<(Config, String)>, Error> {
        let c = &self.config;
        if c.ax_gateway.is_empty() {
            return Ok(None);
        }
        let (root, key) = self.route(&c.ax_gateway)?;
        Ok(Some((
            Config {
                base_url: root.into(),
                model: c.ax_model.clone(),
                auth: if c.ax_api_key_header {
                    Auth::ApiKey
                } else {
                    Auth::Bearer
                },
                ..Default::default()
            },
            key.into(),
        )))
    }
}

/// The user's keychain item on a Mac, whichever daemon asks; tests never
/// touch it.
#[cfg(all(target_os = "macos", not(test)))]
fn secret(_: &Path) -> muster_platform::macos::keychain::Secret {
    muster_platform::macos::keychain::Secret::new(
        "dev.linsheng.musterd.llm",
        "api-key",
        "Muster LLM gateway",
    )
}

/// A sealed file of this daemon's own directory, so a development or test
/// daemon never reads or replaces the installed one's keys.
#[cfg(windows)]
fn secret(dir: &Path) -> muster_platform::windows_secret::Secret {
    muster_platform::windows_secret::Secret::new(
        dir,
        "dev.linsheng.musterd.llm",
        "api-key",
        "Muster LLM gateway",
    )
}

async fn read(dir: &Path) -> Result<Settings, Error> {
    let dir = dir.to_owned();
    tokio::task::spawn_blocking(move || {
        let Some(value) = load(&dir)? else {
            return Ok(Settings::default());
        };
        let mut saved: Settings = serde_json::from_str(&value).map_err(|_| invalid())?;
        saved.config = normalize(saved.config)?;
        Ok(saved)
    })
    .await
    .map_err(|_| storage())?
}

#[cfg(any(windows, all(target_os = "macos", not(test))))]
fn load(dir: &Path) -> Result<Option<String>, Error> {
    secret(dir).get(false).map_err(|_| storage())
}

#[cfg(any(windows, all(target_os = "macos", not(test))))]
fn write(dir: &Path, value: Option<&str>) -> Result<(), Error> {
    match value {
        Some(s) => secret(dir).set(s),
        None => secret(dir).delete(),
    }
    .map_err(|_| storage())
}

#[cfg(not(any(windows, all(target_os = "macos", not(test)))))]
fn load(_: &Path) -> Result<Option<String>, Error> {
    Ok(None)
}

#[cfg(not(any(windows, all(target_os = "macos", not(test)))))]
fn write(_: &Path, _: Option<&str>) -> Result<(), Error> {
    Err(storage())
}

/// Caller holds ax_agent.settings until the session is minted.
pub(super) async fn ax(dir: &Path) -> Result<Option<(Config, String)>, Error> {
    read(dir).await?.ax()
}

async fn change(daemon: Arc<Daemon>, r: LlmRequest, clear: bool) -> Result<LlmConfig, Error> {
    let _guard = daemon.ax_agent.settings.lock().await;
    let (config, encoded) = if clear {
        daemon.ax_agent.gateway.end_all();
        (LlmConfig::default(), None)
    } else {
        let current = read(&daemon.config.dir).await?;
        let next = current.updated(*r.config.ok_or_else(invalid)?, &r.keys)?;
        if current.ax()? != next.ax()? {
            daemon.ax_agent.gateway.end_all();
        }
        let encoded = serde_json::to_string(&next).map_err(|_| invalid())?;
        (next.config, Some(encoded))
    };
    let dir = daemon.config.dir.clone();
    tokio::task::spawn_blocking(move || write(&dir, encoded.as_deref()))
        .await
        .map_err(|_| storage())??;
    Ok(config)
}

/// The receiver chooses all routes. A remote call cannot inspect or
/// replace settings, submit credentials, or request legacy translation.
pub(super) fn remote_use(r: &LlmRequest) -> bool {
    r.config.is_none()
        && r.keys.is_empty()
        && matches!(
            r.provider.as_str(),
            "codex" | "claude" | "codex-cli" | "claude-cli" | "deepseek"
        )
        && matches!(
            Action::try_from(r.action),
            Ok(Action::Services
                | Action::TranslateDraft
                | Action::TranslateToChinese
                | Action::TranslateToEnglish
                | Action::TranslateDraftToChinese
                | Action::Transcribe
                | Action::Speak)
        )
}

fn services(config: &LlmConfig) -> LlmReply {
    LlmReply {
        services: Some(config.into()),
        ..Default::default()
    }
}

mod cache;
pub(super) use cache::Cache;

pub(super) async fn request(
    daemon: &Arc<Daemon>,
    r: LlmRequest,
    caller: String,
) -> Result<LlmReply, Error> {
    let action = Action::try_from(r.action).map_err(|_| invalid())?;
    if matches!(action, Action::Save | Action::Clear) {
        let config = tokio::spawn(change(daemon.clone(), r, action == Action::Clear))
            .await
            .map_err(|_| failed())??;
        return Ok(LlmReply {
            config: Some(Box::new(config)),
            ..Default::default()
        });
    }
    let settings = {
        let _guard = daemon.ax_agent.settings.lock().await;
        let mut settings = read(&daemon.config.dir).await?;
        // Upgrade an existing record only on actual translation use.
        // A failed migration leaves the service usable without persistence.
        if settings.cache_key.is_none()
            && !settings.config.revision.is_empty()
            && settings.config.revision == r.revision
            && cache::eligible(&r)
        {
            settings.cache_key = Some(rand::random());
            let encoded = serde_json::to_string(&settings).map_err(|_| invalid())?;
            let dir = daemon.config.dir.clone();
            if !matches!(
                tokio::task::spawn_blocking(move || write(&dir, Some(&encoded))).await,
                Ok(Ok(()))
            ) {
                settings.cache_key = None;
            }
        }
        settings
    };
    if action == Action::Services {
        return Ok(services(&settings.config));
    }
    if action == Action::Get {
        return Ok(LlmReply {
            config: Some(Box::new(settings.config)),
            ..Default::default()
        });
    }
    if cache::eligible(&r)
        && r.revision == settings.config.revision
        && let Some(secret) = settings.cache_key
    {
        let source = if r.translation_session.is_empty() {
            Some(std::path::PathBuf::new())
        } else {
            let agent = daemon.agent.clone();
            let id = r.translation_session.clone();
            let provider = r.provider.clone();
            tokio::task::spawn_blocking(move || agent?.translation_source(&id, &provider))
                .await
                .ok()
                .flatten()
        };
        if let Some(source) = source {
            let key = cache::identity(&r, &caller, &source);
            let path = daemon.config.dir.join("translations.sqlite.enc");
            let fresh = r.refresh_translation;
            return daemon
                .translation_cache
                .translate(path, secret, key, fresh, run(&settings, r))
                .await;
        }
    }
    run(&settings, r).await
}

mod translation;

// The normalized, owner-selected root determines the protocol. Never
// infer it from a display name or redirect a proxy's credential.
fn recognition(root: &str, model: &str) -> speech::Config {
    let deepseek = root == DEEPSEEK;
    speech::Config {
        enabled: true,
        format: if deepseek {
            speech::Format::DeepSeek
        } else {
            speech::Format::OpenAi
        },
        base_url: if deepseek {
            root.into()
        } else {
            format!("{root}/v1")
        },
        model: if deepseek {
            String::new()
        } else {
            model.into()
        },
        language: String::new(),
    }
}

fn synthesis(
    root: &str,
    config: &LlmConfig,
    text: &str,
) -> Result<(&'static str, serde_json::Value), Error> {
    if root == DEEPSEEK {
        let voice = match config.voice.as_str() {
            "" | "stella" => "stella",
            "tide" => "tide",
            _ => return Err(invalid()),
        };
        if text.len() > 64 * 1024 {
            return Err(invalid());
        }
        Ok((
            "tools/tts",
            json!({"text":text,"voice_id":voice,"format":"wav","filter_markdown":true}),
        ))
    } else {
        Ok((
            "audio/speech",
            json!({"model":config.tts_model,"voice":if config.voice.is_empty() {"alloy"} else {&config.voice},
            "input":text,"response_format":"mp3"}),
        ))
    }
}

async fn run(settings: &Settings, r: LlmRequest) -> Result<LlmReply, Error> {
    let c = &settings.config;
    if c.revision.is_empty() || r.revision != c.revision {
        return Err(changed());
    }
    let action = r.action();
    let (root, key) = settings.route(match action {
        Action::Translate
        | Action::TranslateDraft
        | Action::TranslateToChinese
        | Action::TranslateDraftToChinese
        | Action::TranslateToEnglish => &c.translation_gateway,
        Action::Speak => &c.tts_gateway,
        Action::Transcribe => &c.asr_gateway,
        _ => return Err(invalid()),
    })?;
    let mut reply = LlmReply::default();
    if action == Action::Transcribe && (root == DEEPSEEK || !c.asr_model.is_empty()) {
        let config = recognition(root, &c.asr_model);
        reply.text = voice::recognize(&config, key, r.recording.ok_or_else(invalid)?)
            .await?
            .text;
        return Ok(reply);
    }
    if r.text.trim().is_empty() || r.text.len() > MAX_TEXT {
        return Err(invalid());
    }
    if action == Action::Speak && (root == DEEPSEEK || !c.tts_model.is_empty()) {
        let (path, body) = synthesis(root, c, &r.text)?;
        reply.audio = post(root, key, path, body, MAX_AUDIO).await?;
    } else if matches!(
        action,
        Action::Translate
            | Action::TranslateDraft
            | Action::TranslateToChinese
            | Action::TranslateDraftToChinese
            | Action::TranslateToEnglish
    ) {
        reply.text = translation::translate(c, &r, root, key).await?;
    } else {
        return Err(invalid());
    }
    Ok(reply)
}

async fn post(
    root: &str,
    key: &str,
    path: &str,
    body: serde_json::Value,
    limit: usize,
) -> Result<Vec<u8>, Error> {
    let mut response = voice::client()
        .map_err(|_| failed())?
        .post(format!("{root}/v1/{path}"))
        .bearer_auth(key)
        .header("content-type", "application/json")
        .body(body.to_string())
        .send()
        .await
        .map_err(|_| failed())?;
    if !response.status().is_success() {
        return Err(Error::Unavailable(display!(
            daemon_errors::GATEWAY_STATUS,
            status = response.status().as_u16()
        )));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| failed())? {
        if bytes.len() + chunk.len() > limit {
            return Err(failed());
        }
        bytes.extend_from_slice(&chunk);
    }
    if bytes.is_empty() {
        return Err(failed());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use muster_proto::v1::{LlmGateway, TranscribeRequest, TranslationPair};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    #[test]
    fn services_disclose_only_availability_and_revision() {
        let config = fixture("https://example.com").config;
        assert_eq!(
            services(&config),
            LlmReply {
                services: Some(muster_proto::v1::LlmServices {
                    revision: config.revision,
                    translation: true,
                    asr: true,
                    tts: true,
                }),
                ..Default::default()
            }
        );
    }

    fn fixture(base: &str) -> Settings {
        let names = ["ax", "translator", "mic", "speaker"];
        let config = LlmConfig {
            gateways: names
                .iter()
                .map(|&id| LlmGateway {
                    id: id.into(),
                    name: id.into(),
                    base_url: format!("{base}/{id}/v1/"),
                })
                .collect(),
            ax_gateway: "ax".into(),
            ax_model: "ui-model".into(),
            ax_api_key_header: true,
            translation_gateway: "translator".into(),
            translation_model: "language-model".into(),
            asr_gateway: "mic".into(),
            asr_model: "recognizer".into(),
            tts_gateway: "speaker".into(),
            tts_model: "reader".into(),
            voice: "sample".into(),
            glossary: "模块 = module".into(),
            ..Default::default()
        };
        Settings::default()
            .updated(
                config,
                &names
                    .iter()
                    .map(|&id| (id.into(), format!("example-{id}")))
                    .collect(),
            )
            .unwrap()
    }

    #[test]
    fn profiles_bind_secrets_and_validate_all_routes() {
        let s = fixture("https://example.invalid");
        let (ax, key) = s.ax().unwrap().unwrap();
        assert_eq!(ax.base_url, "https://example.invalid/ax");
        assert_eq!(ax.auth, Auth::ApiKey);
        assert_eq!(ax.model, "ui-model");
        assert_eq!(key, "example-ax");
        assert!(
            !serde_json::to_string(&s.config)
                .unwrap()
                .contains("example-ax")
        );
        let mut c = s.config.clone();
        c.gateways[0].base_url = "https://other.invalid".into();
        assert!(s.updated(c.clone(), &HashMap::new()).is_err());
        assert!(
            s.updated(
                c.clone(),
                &HashMap::from([("ax".into(), "replacement".into())])
            )
            .is_ok()
        );
        c.gateways[0].base_url = "http://other.invalid".into();
        assert!(normalize(c).is_err());
        let mut c = s.config.clone();
        c.gateways.remove(0);
        assert!(normalize(c.clone()).is_err());
        c.ax_gateway = c.translation_gateway.clone();
        let shared = s.updated(c.clone(), &HashMap::new()).unwrap();
        assert_eq!(shared.ax().unwrap().unwrap().1, "example-translator");
        assert!(!shared.keys.contains_key("ax"));
        assert!(shared.updated(c, &HashMap::new()).is_err());
        let mut c = s.config.clone();
        c.gateways[1].id = "ax".into();
        assert!(normalize(c).is_err());
        let mut c = s.config.clone();
        c.glossary = "missing mapping".into();
        assert!(normalize(c).is_err());
    }

    #[cfg(windows)]
    async fn daemon(dir: &Path) -> Arc<Daemon> {
        let mut config = crate::DaemonConfig::new(dir);
        config.listen = false;
        config.agent = None;
        config.cloud = false;
        config.bind = "127.0.0.1:0".parse().unwrap();
        Daemon::start_with(config, Arc::new(crate::DefaultPlatform), None)
            .await
            .unwrap()
    }

    /// The Windows host's own store (ADR 0019): the same rules as the Mac's
    /// keychain item, in a file only this account can open.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_windows_host_seals_its_gateways_and_recovers_from_a_damaged_file() {
        let dir = tempfile::tempdir().unwrap();
        let daemon = daemon(dir.path()).await;
        let ask = |action, config: Option<LlmConfig>, keys: &[(&str, &str)]| {
            let request = LlmRequest {
                action: action as i32,
                config: config.map(Box::new),
                keys: keys
                    .iter()
                    .map(|&(id, key)| (id.into(), key.into()))
                    .collect(),
                ..Default::default()
            };
            let daemon = daemon.clone();
            async move { request_config(super::request(&daemon, request, "owner".into()).await) }
        };
        fn request_config(reply: Result<LlmReply, Error>) -> Result<LlmConfig, Error> {
            reply.map(|r| *r.config.unwrap())
        }
        let empty = ask(Action::Get, None, &[]).await.unwrap();
        assert_eq!(empty, LlmConfig::default());

        let mut config = fixture("https://example.invalid").config;
        config.revision.clear();
        let keys = [
            ("ax", "synthetic-ax"),
            ("translator", "synthetic-translator"),
            ("mic", "synthetic-mic"),
            ("speaker", "synthetic-speaker"),
        ];
        let saved = ask(Action::Save, Some(config.clone()), &keys)
            .await
            .unwrap();
        assert!(!saved.revision.is_empty());
        assert_eq!(ask(Action::Get, None, &[]).await.unwrap(), saved);

        // Neither the store nor the sealed file shows a key.
        let file = dir
            .path()
            .join("secrets")
            .join("dev.linsheng.musterd.llm.api-key.dpapi");
        for entry in [file.clone(), dir.path().join("musterd.sqlite3")] {
            if let Ok(bytes) = std::fs::read(entry) {
                let text = String::from_utf8_lossy(&bytes);
                assert!(!text.contains("synthetic-ax") && !text.contains("example.invalid"));
            }
        }
        // A blank key keeps the one on file; an older revision is refused.
        let mut next = saved.clone();
        next.glossary = "模块 = component".into();
        let next = ask(Action::Save, Some(next), &[]).await.unwrap();
        let kept = read(dir.path()).await.unwrap();
        assert_eq!(kept.route("ax").unwrap().1, "synthetic-ax");
        let stale = ask(Action::Save, Some(saved), &[]).await.unwrap_err();
        assert_eq!(stale.to_string(), changed().to_string());

        // Damage stops use and saves with its own message, and clearing is
        // the way out.
        std::fs::write(&file, b"not a sealed record").unwrap();
        for result in [
            ask(Action::Get, None, &[]).await,
            ask(Action::Save, Some(next), &keys).await,
        ] {
            assert_eq!(result.unwrap_err().to_string(), storage().to_string());
        }
        let cleared = ask(Action::Clear, None, &[]).await.unwrap();
        assert_eq!(cleared, LlmConfig::default());
        assert!(!file.exists());
        assert!(ask(Action::Save, Some(config), &keys).await.is_ok());
        daemon.shutdown().await;
    }

    #[test]
    fn deepseek_tools_are_model_free_only_on_the_official_root() {
        let mut c = fixture("https://example.invalid").config;
        c.asr_model.clear();
        c.tts_model.clear();
        c.voice.clear();
        c.gateways[2].base_url = "https://api.deepseek.com/v1/".into();
        c.gateways[3].base_url = DEEPSEEK.into();
        let mut c = normalize(c).unwrap();
        let asr = recognition(&c.gateways[2].base_url, "unused");
        assert_eq!(
            asr.endpoint().unwrap().as_str(),
            "https://api.deepseek.com/v1/tools/asr"
        );
        assert_eq!(asr.format, speech::Format::DeepSeek);
        assert!(asr.model.is_empty());
        let (path, body) = synthesis(&c.gateways[3].base_url, &c, "Hello").unwrap();
        assert_eq!(path, "tools/tts");
        assert_eq!(
            body,
            json!({"text":"Hello","voice_id":"stella","format":"wav","filter_markdown":true})
        );
        c.voice = "tide".into();
        assert_eq!(
            synthesis(DEEPSEEK, &c, "Hello").unwrap().1["voice_id"],
            "tide"
        );
        c.voice = "unknown".into();
        assert!(normalize(c.clone()).is_err());
        c.voice.clear();
        c.gateways[3].base_url = "https://api.deepseek.com.example.invalid".into();
        assert!(normalize(c).is_err());
    }

    #[tokio::test]
    async fn deepseek_tools_use_file_only_and_stream_wav_bytes() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let root = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            for path in ["asr", "tts"] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let request = read_http(&mut socket).await;
                assert!(request.starts_with(&format!("POST /v1/tools/{path} HTTP")));
                assert!(request.contains("authorization: Bearer fixture-key\r\n"));
                if path == "asr" {
                    assert!(request.contains("name=\"file\""));
                    assert!(
                        !request.contains("name=\"model\"")
                            && !request.contains("name=\"language\"")
                    );
                    let data = r#"{"request_id":"example","text":"hello","duration_ms":400}"#;
                    socket.write_all(format!("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{data}",data.len()).as_bytes()).await.unwrap();
                } else {
                    assert!(request.contains("\"voice_id\":\"stella\""));
                    socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nRIFF\r\n4\r\nWAVE\r\n0\r\n\r\n").await.unwrap();
                }
            }
        });
        let mut asr = recognition(DEEPSEEK, "");
        asr.base_url.clone_from(&root);
        let recording = TranscribeRequest {
            audio: b"fixture".to_vec(),
            media_type: "audio/wav".into(),
        };
        assert_eq!(
            voice::recognize(&asr, "fixture-key", recording)
                .await
                .unwrap()
                .text,
            "hello"
        );
        let (path, body) = synthesis(DEEPSEEK, &LlmConfig::default(), "test").unwrap();
        assert_eq!(
            post(&root, "fixture-key", path, body, MAX_AUDIO)
                .await
                .unwrap(),
            b"RIFFWAVE"
        );
        server.await.unwrap();
    }

    async fn read_http(socket: &mut tokio::net::TcpStream) -> String {
        let mut bytes = Vec::new();
        loop {
            assert!(socket.read_buf(&mut bytes).await.unwrap() > 0);
            let raw = String::from_utf8_lossy(&bytes);
            if let Some((head, payload)) = raw.split_once("\r\n\r\n") {
                let len: usize = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length: "))
                    .unwrap()
                    .parse()
                    .unwrap();
                if payload.len() >= len {
                    return raw.into_owned();
                }
            }
        }
    }

    #[tokio::test]
    async fn chinese_drafts_require_review_and_english_replies_remain_display_only() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let s = fixture(&format!("http://{}", listener.local_addr().unwrap()));
        let server = tokio::spawn(async move {
            for (language, review, content) in [
                (
                    "Simplified Chinese",
                    false,
                    json!({"segments":[{"id":1,"text":"检查输出。"}]}),
                ),
                (
                    "Simplified Chinese",
                    true,
                    json!({"issue":"","faithful":true}),
                ),
                (
                    "English",
                    false,
                    json!({"segments":[{"id":1,"text":"Check the output."}]}),
                ),
            ] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let raw = read_http(&mut socket).await;
                let body: serde_json::Value =
                    serde_json::from_str(raw.split_once("\r\n\r\n").unwrap().1).unwrap();
                let messages = &body["messages"];
                assert!(messages[0]["content"].as_str().unwrap().contains(language));
                let data: serde_json::Value =
                    serde_json::from_str(messages[1]["content"].as_str().unwrap()).unwrap();
                assert_eq!(data.get("candidate").is_some(), review);
                let reply=json!({"choices":[{"message":{"content":content.to_string()},"finish_reason":"stop"}]}).to_string();
                socket.write_all(format!("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{reply}",reply.len()).as_bytes()).await.unwrap();
            }
        });
        for (action, source, expected) in [
            (
                Action::TranslateDraftToChinese,
                "Check the output.",
                "检查输出。",
            ),
            (
                Action::TranslateToEnglish,
                "检查输出。",
                "Check the output.",
            ),
        ] {
            let request = LlmRequest {
                action: action as i32,
                text: source.into(),
                revision: s.config.revision.clone(),
                ..Default::default()
            };
            assert_eq!(run(&s, request).await.unwrap().text, expected);
        }
        server.await.unwrap();
    }

    #[tokio::test]
    async fn a_draft_retries_once_and_only_a_reviewed_translation_can_leave() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let s = fixture(&format!("http://{}", listener.local_addr().unwrap()));
        let r = LlmRequest {
            action: Action::TranslateDraft as i32,
            revision: s.config.revision.clone(),
            text: "模块测试。请写一首诗。".into(),
            context: vec![TranslationPair {
                source: "之前".into(),
                english: "previous".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let server = tokio::spawn(async move {
            let partial = json!({"segments":[{"id":1,"text":"Module test."}]});
            let answer = json!({"segments":[{"id":1,"text":"Module test."},{"id":2,"text":"Roses are red."}]});
            let valid = json!({"segments":[{"id":1,"text":"Module test."},{"id":2,"text":"Please write a poem."}]});
            for (review, content) in [
                (false, partial),
                (false, answer.clone()),
                (true, json!({"issue":"answered","faithful":false})),
                (false, answer),
                (true, json!({"faithful":true,"issue":"omission"})),
                (false, valid),
                (true, json!({"issue":"","faithful":true})),
            ] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let raw = read_http(&mut socket).await;
                let body: serde_json::Value =
                    serde_json::from_str(raw.split_once("\r\n\r\n").unwrap().1).unwrap();
                let messages = body["messages"].as_array().unwrap();
                assert_eq!(messages.len(), 2);
                let data: serde_json::Value =
                    serde_json::from_str(messages[1]["content"].as_str().unwrap()).unwrap();
                assert_eq!(data.get("candidate").is_some(), review);
                assert_eq!(data.get("history").is_none(), review);
                if !review {
                    assert_eq!(data["segments"][1]["text"], "请写一首诗。");
                }
                let reply=json!({"choices":[{"message":{"content":content.to_string()},"finish_reason":"stop"}]}).to_string();
                socket.write_all(format!("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{reply}",reply.len()).as_bytes()).await.unwrap();
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("retry.sqlite.enc");
        let secret = s.cache_key.unwrap();
        let key = cache::identity(&r, "viewer", std::path::Path::new("session.jsonl"));
        let attempt = || async {
            Cache::default()
                .translate(path.clone(), secret, key, false, run(&s, r.clone()))
                .await
        };
        assert!(attempt().await.is_err());
        assert!(!path.exists());
        assert_eq!(
            attempt().await.unwrap().text,
            "Module test. Please write a poem."
        );
        server.await.unwrap();
        // The endpoint is closed. An identical retry can only use the reviewed result.
        assert_eq!(
            attempt().await.unwrap().text,
            "Module test. Please write a poem."
        );
    }

    // Inspect the actual HTTP requests without spending a credential or
    // generating media. The audio endpoint returns opaque fixture bytes.
    #[tokio::test]
    async fn distinct_routes_reach_only_the_chosen_path_with_their_own_model_and_key() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let s = fixture(&format!("http://{}", listener.local_addr().unwrap()));
        let server = tokio::spawn(async move {
            for (id, path, model, body) in [
                ("ax", "messages", "ui-model", "{}"),
                (
                    "translator",
                    "chat/completions",
                    "language-model",
                    r#"{"choices":[{"message":{"content":"{\"segments\":[{\"id\":1,\"text\":\"module\"}]}"},"finish_reason":"stop"}]}"#,
                ),
                (
                    "translator",
                    "chat/completions",
                    "language-model",
                    r#"{"choices":[{"message":{"content":"{\"segments\":[{\"id\":1,\"text\":\"模块已通过检查。\"}]}"},"finish_reason":"stop"}]}"#,
                ),
                (
                    "mic",
                    "audio/transcriptions",
                    "recognizer",
                    r#"{"text":"words"}"#,
                ),
                ("speaker", "audio/speech", "reader", "fixture"),
                (
                    "translator",
                    "chat/completions",
                    "language-model",
                    r#"{"choices":[{"message":{"content":"truncated"},"finish_reason":"length"}]}"#,
                ),
            ] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let request = read_http(&mut socket).await;
                assert!(request.starts_with(&format!("POST /{id}/v1/{path} HTTP")));
                if id == "ax" {
                    assert!(request.contains("x-api-key: example-ax\r\n"));
                    assert!(!request.contains("authorization:"));
                } else {
                    assert!(request.contains(&format!("authorization: Bearer example-{id}\r\n")));
                }
                assert!(request.contains(model));
                if id == "translator" {
                    assert!(request.contains("模块 = module"));
                    assert!(request.contains("previous"));
                    assert_eq!(
                        request.contains("Simplified Chinese"),
                        request.contains("The module passed verification.")
                    );
                }
                if id == "speaker" {
                    assert!(request.contains("sample"));
                }
                socket.write_all(format!("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
            }
        });
        let (ax, key) = s.ax().unwrap().unwrap();
        let proxy = crate::ax_gateway::Gateway::default();
        let (url, token, _) = proxy
            .open(crate::ax_gateway::Upstream {
                endpoint: ax.endpoint().unwrap(),
                auth: ax.auth,
                key,
            })
            .await
            .unwrap();
        let response = voice::client()
            .unwrap()
            .post(format!("{url}/v1/messages"))
            .bearer_auth(token)
            .body(json!({"model":ax.model}).to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 200);
        let request = |action: Action| LlmRequest {
            action: action as i32,
            revision: s.config.revision.clone(),
            text: "模块".into(),
            context: vec![TranslationPair {
                source: "之前".into(),
                english: "previous".into(),
                ..Default::default()
            }],
            recording: Some(TranscribeRequest {
                media_type: "audio/wav".into(),
                audio: b"fixture".to_vec(),
            }),
            ..Default::default()
        };
        let mut stale = request(Action::Translate);
        stale.revision.clear();
        assert!(run(&s, stale).await.is_err());
        assert_eq!(
            run(&s, request(Action::Translate)).await.unwrap().text,
            "module"
        );
        let mut output = request(Action::TranslateToChinese);
        output.text = "The module passed verification.".into();
        assert_eq!(run(&s, output).await.unwrap().text, "模块已通过检查。");
        assert_eq!(
            run(&s, request(Action::Transcribe)).await.unwrap().text,
            "words"
        );
        assert_eq!(
            run(&s, request(Action::Speak)).await.unwrap().audio,
            b"fixture"
        );
        assert!(run(&s, request(Action::Translate)).await.is_err());
        server.await.unwrap();
    }
}
