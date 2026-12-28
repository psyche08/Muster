//! Voice input (ADR 0010): the composer's recording, turned into
//! text by the device's own recognizer (in the app, as an effect) or by the
//! owner's own speech-to-text service (here). The configuration is
//! local-owner only; with nothing saved, a Mac or an iPhone uses Apple's
//! on-device recognizer. The API key is write-only and lives in this
//! platform's secret store: musterd's own login-keychain item on a Mac, a
//! sealed file of this daemon on Windows (ADR 0019), the app's keychain on a
//! phone whose core embeds this daemon. The rules
//! (providers, formats, endpoints, bounds, what an error says) are
//! `muster_agent::voice`. Neither the audio nor the key is logged, and the
//! audio is not stored. A key goes only to the service it was saved for.

use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

use muster_agent::display;
use muster_agent::display_text::Text;
use muster_agent::voice::{self as rules, Config, Format};
use muster_proto::v1;

use crate::{Daemon, Error};

const CONFIG_KEY: &str = "voice.config";
/// Includes the certificate check, in which Windows may wait 10 s for a
/// revocation list it cannot reach before it goes on without one.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(if cfg!(windows) { 20 } else { 10 });
/// Longest reply body kept; a transcript of two minutes is far smaller.
const MAX_BODY: usize = 1024 * 1024;
const MAX_KEY: usize = 4096;

/// The saved configuration, or what a device with nothing saved uses: the
/// on-device recognizer where the shell has one (ADR 0010).
pub fn config(daemon: &Daemon) -> Config {
    let saved: Config = daemon
        .store()
        .kv_get(CONFIG_KEY)
        .ok()
        .flatten()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_else(|| Config::initial(rules::ON_DEVICE));
    viewer_voice(saved, cfg!(target_os = "ios"))
}

// Preserve the microphone switch and language without using a legacy
// phone endpoint or changing the stored credential.
fn viewer_voice(saved: Config, mobile: bool) -> Config {
    if !mobile {
        return saved;
    }
    Config {
        enabled: saved.enabled,
        language: saved.language,
        ..Config::initial(true)
    }
}

fn save_config(daemon: &Daemon, config: &Config) -> Result<(), Error> {
    let bytes = serde_json::to_vec(config).map_err(|e| Error::Invalid(e.to_string().into()))?;
    daemon.store().kv_set(CONFIG_KEY, &bytes)?;
    Ok(())
}

/// The local owner's request: get, save, test, clear the key.
pub async fn request(
    daemon: &Daemon,
    r: v1::VoiceInputRequest,
) -> Result<v1::VoiceInputStatus, Error> {
    use v1::voice_input_request::Action;
    let action = Action::try_from(r.action).map_err(|_| {
        Error::Invalid(muster_agent::display!(
            daemon_errors::UNKNOWN_VOICE_INPUT_ACTION
        ))
    })?;
    if !key::SUPPORTED {
        let (message, message_text) = display!(settings_status::VOICE_NEEDS_KEYCHAIN).split();
        return Ok(v1::VoiceInputStatus {
            message,
            message_text,
            presets: presets(),
            ..Default::default()
        });
    }
    let message = match action {
        Action::Get => Text::default(),
        Action::Save => save(daemon, r).await?,
        Action::Test => test(daemon).await,
        Action::ClearKey => {
            stored(daemon, key::delete).await?;
            let mut config = config(daemon);
            if config.format.needs_key() {
                config.enabled = false;
                save_config(daemon, &config)?;
                display!(settings_status::VOICE_KEY_REMOVED)
            } else {
                // The on-device recognizer never used the key.
                display!(settings_status::VOICE_KEY_REMOVED_KEPT_ON)
            }
        }
    };
    Ok(status(daemon, message).await)
}

fn presets() -> Vec<v1::VoiceInputPreset> {
    rules::offered(rules::ON_DEVICE)
        .filter(|p| !cfg!(target_os = "ios") || p.format.on_device())
        .map(|p| {
            let (label, label_text) = p.label_text().split();
            let (hint, hint_text) = p.hint_text().split();
            v1::VoiceInputPreset {
                id: p.id.into(),
                label,
                api_format: p.format.name().into(),
                base_url: p.base_url.into(),
                model: p.model.into(),
                hint,
                label_text,
                hint_text,
                on_device: p.format.on_device(),
            }
        })
        .collect()
}

async fn status(daemon: &Daemon, message: Text) -> v1::VoiceInputStatus {
    let config = config(daemon);
    let (message, message_text) = message.split();
    let key_stored = !cfg!(target_os = "ios")
        && stored(daemon, |dir| Ok(key::exists(dir)))
            .await
            .unwrap_or(false);
    v1::VoiceInputStatus {
        supported: true,
        enabled: config.enabled,
        api_format: config.format.name().into(),
        key_base_url: if !key_stored {
            String::new()
        } else if !config.base_url.is_empty() && config.takes_stored_key() {
            // As the owner spelled it, which is what the form shows.
            config.base_url.trim_end_matches('/').into()
        } else {
            config.key_root()
        },
        base_url: config.base_url,
        model: config.model,
        language: config.language,
        key_stored,
        message,
        busy: false,
        presets: presets(),
        message_text,
    }
}

async fn save(daemon: &Daemon, r: v1::VoiceInputRequest) -> Result<Text, Error> {
    let format = Format::parse(&r.api_format).map_err(|e| Error::Invalid(e.into()))?;
    if format.on_device() && !rules::ON_DEVICE
        || cfg!(target_os = "ios") && (!format.on_device() || !r.api_key.is_empty())
    {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::VOICE_INPUT_NOT_AVAILABLE_DEVICE
        )));
    }
    let mut config = Config {
        enabled: r.enabled,
        format,
        // The on-device recognizer has no endpoint and no model, and
        // DeepSeek's tool takes neither a model nor a language: keep what
        // is stored honest.
        base_url: if format.on_device() {
            String::new()
        } else {
            r.base_url.trim().into()
        },
        model: if format == Format::OpenAi {
            r.model.trim().into()
        } else {
            String::new()
        },
        language: if format.takes_language() {
            r.language.trim().into()
        } else {
            String::new()
        },
        key_root: Some(config(daemon).key_root()),
    };
    let new_key = r.api_key.trim().to_owned();
    if !new_key.is_empty()
        && (new_key.len() > MAX_KEY || new_key.chars().any(|c| c.is_control() || c.is_whitespace()))
    {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::API_KEY_NOT_VALID
        )));
    }
    let has_key = format.needs_key() && stored(daemon, |dir| Ok(key::exists(dir))).await?;
    config
        .validate(!new_key.is_empty() || has_key)
        .map_err(|e| Error::Invalid(e.into()))?;
    if !new_key.is_empty() {
        let value = config.bound_key(&new_key);
        stored(daemon, move |dir| key::set(dir, &value)).await?;
        config.key_root = Some(config.root());
    } else if has_key && !config.root().is_empty() && !config.takes_stored_key() {
        // The stored key stays with its service. Without an address there is
        // none it could reach.
        return Err(Error::Invalid(display!(
            daemon_errors::VOICE_KEY_FOR_SERVICE
        )));
    }
    save_config(daemon, &config)?;
    Ok(if config.enabled {
        display!(settings_status::VOICE_SAVED_ON)
    } else {
        display!(settings_status::VOICE_SAVED_OFF)
    })
}

async fn test(daemon: &Daemon) -> Text {
    let config = Config {
        enabled: true,
        ..config(daemon)
    };
    if config.format.on_device() {
        return display!(settings_status::VOICE_ON_DEVICE_NO_TEST);
    }
    let result = async {
        let key = stored_key(daemon, &config).await?;
        let upload = rules::test_request(&config, &key, &boundary())?;
        let (status, body) = send(upload).await?;
        rules::reply(
            &key,
            &rules::Reply {
                status,
                body: &body,
            },
        )
    }
    .await;
    match result {
        Ok(text) if text.is_empty() => display!(settings_status::VOICE_ANSWERED_SILENCE),
        Ok(text) => display!(
            settings_status::VOICE_ANSWERED,
            answer = text.chars().take(80).collect::<String>()
        ),
        Err(error) => display!(settings_status::TEST_FAILED, error = error),
    }
}

/// One recording from the composer, as text.
pub async fn transcribe(
    daemon: &Daemon,
    r: v1::TranscribeRequest,
) -> Result<v1::Transcript, Error> {
    if !key::SUPPORTED {
        return Err(Error::Unavailable(muster_agent::display!(
            daemon_errors::VOICE_INPUT_NOT_AVAILABLE_DEVICE
        )));
    }
    let config = config(daemon);
    if !config.enabled {
        return Err(Error::Unavailable(muster_agent::display!(
            daemon_errors::TURN_VOICE_INPUT_SETTINGS_FIRST
        )));
    }
    if config.format.on_device() {
        // The app recognizes the recording itself (ADR 0010).
        return Err(Error::Unavailable(muster_agent::display!(
            daemon_errors::VOICE_INPUT_RECOGNIZED_IN_APP
        )));
    }
    let key = stored_key(daemon, &config)
        .await
        .map_err(|e| Error::Unavailable(e.into()))?;
    recognize(&config, &key, r).await
}

pub(super) async fn recognize(
    config: &Config,
    key: &str,
    r: v1::TranscribeRequest,
) -> Result<v1::Transcript, Error> {
    let upload = rules::request(
        config,
        key,
        &rules::Audio {
            bytes: &r.audio,
            media_type: &r.media_type,
        },
        &boundary(),
    )
    .map_err(|e| Error::Invalid(e.into()))?;
    let (status, body) = tokio::time::timeout(rules::BUDGET, send(upload))
        .await
        .map_err(|_| {
            Error::Unavailable(muster_agent::display!(
                daemon_errors::SPEECH_TEXT_SERVICE_TOOK_TOO_LONG
            ))
        })?
        .map_err(|e| Error::Unavailable(e.into()))?;
    let text = rules::reply(
        key,
        &rules::Reply {
            status,
            body: &body,
        },
    )
    .map_err(|e| Error::Unavailable(e.into()))?;
    Ok(v1::Transcript { text })
}

/// The key of the service `config` names.
async fn stored_key(daemon: &Daemon, config: &Config) -> Result<String, String> {
    config.validate(true)?;
    let value = stored(daemon, key::get).await.map_err(|e| e.to_string())?;
    value
        .and_then(|value| config.own_key(&value).map(str::to_owned))
        .ok_or_else(|| "enter an API key".to_owned())
}

/// A multipart boundary no recording is likely to contain; the rules
/// refuse one that it does.
fn boundary() -> String {
    format!("muster{}", hex::encode(rand::random::<[u8; 16]>()))
}

/// Runs `work` on the stored key, off the async threads: a secret store may
/// wait for the person or the disk.
async fn stored<T: Send + 'static>(
    daemon: &Daemon,
    work: impl FnOnce(&Path) -> Result<T, String> + Send + 'static,
) -> Result<T, Error> {
    let dir = daemon.config.dir.clone();
    tokio::task::spawn_blocking(move || work(&dir))
        .await
        .map_err(|e| Error::Unavailable(e.to_string().into()))?
        .map_err(|e| Error::Unavailable(e.into()))
}

pub(super) fn client() -> Result<&'static reqwest::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            // Plain HTTP only reaches a loopback endpoint: Shared Rust
            // checks every URL before a request is built.
            let builder = reqwest::Client::builder()
                .connect_timeout(CONNECT_TIMEOUT)
                .timeout(rules::BUDGET)
                .redirect(reqwest::redirect::Policy::none());
            crate::cloud_http::with_device_trust(builder)
                .and_then(|b| Ok(b.build()?))
                .map_err(|_| "the HTTPS client could not be set up".to_owned())
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// Never formats a reqwest error: the URL or a header could carry a secret.
async fn send(upload: rules::Upload) -> Result<(u16, String), String> {
    let mut builder = client()?.post(&upload.url);
    for (name, value) in &upload.headers {
        builder = builder.header(name, value);
    }
    let failed = |phase: &str, e: &reqwest::Error| {
        format!(
            "the speech-to-text {phase} failed: {}",
            crate::cloud_http::transport_cause(e)
        )
    };
    let response = builder
        .body(upload.body)
        .send()
        .await
        .map_err(|e| failed("request", &e))?;
    let status = response.status().as_u16();
    let bytes = response.bytes().await.map_err(|e| failed("reply", &e))?;
    if bytes.len() > MAX_BODY {
        return Err(format!(
            "the speech-to-text reply of {} bytes is too large",
            bytes.len()
        ));
    }
    Ok((status, String::from_utf8_lossy(&bytes).into_owned()))
}

/// musterd's own login-keychain item for the speech-to-text key.
#[cfg(target_os = "macos")]
mod key {
    use super::Path;
    use muster_platform::macos::keychain::Secret;

    pub const SUPPORTED: bool = true;

    fn secret() -> Secret {
        Secret::new(
            "dev.linsheng.musterd.voice",
            "api-key",
            "Muster voice input API key",
        )
    }
    pub fn exists(_: &Path) -> bool {
        secret().exists()
    }
    /// Transcription runs while the owner is at the composer, so a read
    /// that needs their consent may ask.
    pub fn get(_: &Path) -> Result<Option<String>, String> {
        secret().get(true)
    }
    pub fn set(_: &Path, key: &str) -> Result<(), String> {
        secret().set(key)
    }
    pub fn delete(_: &Path) -> Result<(), String> {
        secret().delete()
    }
}

/// A sealed file in this daemon's own directory (ADR 0019).
#[cfg(windows)]
mod key {
    use super::Path;
    use muster_platform::windows_secret::Secret;

    pub const SUPPORTED: bool = true;

    fn secret(dir: &Path) -> Secret {
        Secret::new(
            dir,
            "dev.linsheng.musterd.voice",
            "api-key",
            "Muster voice input API key",
        )
    }
    pub fn exists(dir: &Path) -> bool {
        secret(dir).exists()
    }
    pub fn get(dir: &Path) -> Result<Option<String>, String> {
        secret(dir).get(true)
    }
    pub fn set(dir: &Path, key: &str) -> Result<(), String> {
        secret(dir).set(key)
    }
    pub fn delete(dir: &Path) -> Result<(), String> {
        secret(dir).delete()
    }
}

/// The app's own keychain on an iPhone or iPad, whose core embeds this
/// daemon: a generic password readable only by this app.
#[cfg(target_os = "ios")]
mod key {
    use super::Path;
    use security_framework::passwords;

    pub const SUPPORTED: bool = true;
    const SERVICE: &str = "dev.linsheng.muster.voice";
    const ACCOUNT: &str = "api-key";
    /// errSecItemNotFound.
    const NOT_FOUND: i32 = -25300;

    pub fn exists(_: &Path) -> bool {
        passwords::get_generic_password(SERVICE, ACCOUNT).is_ok()
    }
    pub fn get(_: &Path) -> Result<Option<String>, String> {
        match passwords::get_generic_password(SERVICE, ACCOUNT) {
            Ok(bytes) => String::from_utf8(bytes)
                .map(Some)
                .map_err(|_| "the stored API key is not valid".into()),
            Err(e) if e.code() == NOT_FOUND => Ok(None),
            Err(e) => Err(format!("the keychain refused the read ({})", e.code())),
        }
    }
    pub fn set(_: &Path, key: &str) -> Result<(), String> {
        passwords::set_generic_password(SERVICE, ACCOUNT, key.as_bytes())
            .map_err(|e| format!("the keychain refused the key ({})", e.code()))
    }
    pub fn delete(_: &Path) -> Result<(), String> {
        match passwords::delete_generic_password(SERVICE, ACCOUNT) {
            Ok(()) => Ok(()),
            Err(e) if e.code() == NOT_FOUND => Ok(()),
            Err(e) => Err(format!("the keychain refused the removal ({})", e.code())),
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "ios", windows)))]
mod key {
    use super::Path;

    pub const SUPPORTED: bool = false;

    pub fn exists(_: &Path) -> bool {
        false
    }
    pub fn get(_: &Path) -> Result<Option<String>, String> {
        Ok(None)
    }
    pub fn set(_: &Path, _key: &str) -> Result<(), String> {
        Err("not supported on this platform".into())
    }
    pub fn delete(_: &Path) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    async fn windows_host(dir: &Path) -> std::sync::Arc<Daemon> {
        let mut config = crate::DaemonConfig::new(dir);
        config.listen = false;
        config.agent = None;
        config.cloud = false;
        config.bind = "127.0.0.1:0".parse().unwrap();
        let platform = std::sync::Arc::new(crate::DefaultPlatform);
        Daemon::start_with(config, platform, None).await.unwrap()
    }

    #[cfg(windows)]
    fn service(base_url: &str, api_key: &str) -> v1::VoiceInputRequest {
        v1::VoiceInputRequest {
            action: v1::voice_input_request::Action::Save as i32,
            enabled: true,
            api_format: "openai".into(),
            base_url: base_url.into(),
            model: "recognizer".into(),
            api_key: api_key.into(),
            ..Default::default()
        }
    }

    #[cfg(windows)]
    async fn kept(daemon: &Daemon) -> Option<String> {
        stored(daemon, key::get)
            .await
            .unwrap()
            .map(|value| value.split_once('\n').unwrap().1.to_owned())
    }

    /// ADR 0010: a key goes only to the service it was saved for. Another
    /// one needs its own, also with the microphone off and after the
    /// on-device recognizer, which names no service.
    #[cfg(windows)]
    #[tokio::test]
    async fn another_service_needs_its_own_key() {
        const ONE: &str = "https://one.example.invalid/v1";
        const TWO: &str = "https://two.example.invalid/v1";
        let dir = tempfile::tempdir().unwrap();
        let daemon = windows_host(dir.path()).await;
        let refused = |r: v1::VoiceInputRequest| {
            let daemon = daemon.clone();
            async move {
                let before = config(&daemon);
                let error = request(&daemon, r).await.unwrap_err();
                let named = error.named().map(|text| text.key);
                assert_eq!(
                    named.as_deref(),
                    Some("daemon_errors.voice_key_for_service"),
                    "{error:?}"
                );
                assert_eq!(config(&daemon), before);
                assert_eq!(kept(&daemon).await.as_deref(), Some("synthetic-one"));
            }
        };
        let status = request(&daemon, service(ONE, "synthetic-one"))
            .await
            .unwrap();
        assert_eq!(status.key_base_url, ONE);
        refused(service(TWO, "")).await;
        refused(v1::VoiceInputRequest {
            enabled: false,
            ..service(TWO, "")
        })
        .await;
        // Another spelling or model of the same service keeps the key.
        let same = v1::VoiceInputRequest {
            model: "other".into(),
            ..service("https://ONE.example.invalid/v1/", "")
        };
        let status = request(&daemon, same).await.unwrap();
        // The form compares the address with what it shows.
        assert_eq!(status.key_base_url, "https://ONE.example.invalid/v1");
        let own = stored_key(&daemon, &config(&daemon)).await;
        assert_eq!(own.unwrap(), "synthetic-one");

        // Without an address there is no service to send it to, and the
        // record of whose key it is stays.
        let none = v1::VoiceInputRequest {
            enabled: false,
            ..service("", "")
        };
        assert_eq!(request(&daemon, none).await.unwrap().key_base_url, ONE);
        refused(service(TWO, "")).await;
        // The same with the on-device recognizer, which Windows has not.
        let device = Config {
            key_root: Some(ONE.into()),
            ..Config::initial(true)
        };
        save_config(&daemon, &device).unwrap();
        refused(service(TWO, "")).await;
        assert!(request(&daemon, service(ONE, "")).await.unwrap().enabled);
        // Before the record, nobody knows whose key it was.
        save_config(&daemon, &Config::initial(true)).unwrap();
        refused(service(ONE, "")).await;

        let status = request(&daemon, service(TWO, "synthetic-two"))
            .await
            .unwrap();
        assert!(status.enabled && status.key_stored);
        assert_eq!(status.key_base_url, TWO);
        assert_eq!(kept(&daemon).await.as_deref(), Some("synthetic-two"));
        daemon.shutdown().await;
    }

    /// The stored value names the service of its key, so settings that name
    /// another one, for whatever reason, never get it.
    #[cfg(windows)]
    #[tokio::test]
    async fn no_settings_pair_a_key_with_another_service() {
        const ONE: &str = "https://one.example.invalid/v1";
        const TWO: &str = "https://two.example.invalid/v1";
        let dir = tempfile::tempdir().unwrap();
        let daemon = windows_host(dir.path()).await;
        request(&daemon, service(ONE, "synthetic-one"))
            .await
            .unwrap();
        let one = config(&daemon);
        assert_eq!(stored_key(&daemon, &one).await.unwrap(), "synthetic-one");
        // A recording that read the settings before the service changed, and
        // the same settings after a power loss brought them back.
        request(&daemon, service(TWO, "synthetic-two"))
            .await
            .unwrap();
        assert!(stored_key(&daemon, &one).await.is_err());

        // A new key that cannot be stored (no new file may appear beside the
        // old one) changes nothing.
        request(&daemon, service(ONE, "synthetic-one"))
            .await
            .unwrap();
        let denied = std::process::Command::new("icacls")
            .arg(dir.path().join("secrets"))
            .args(["/deny", "*S-1-1-0:(WD)"])
            .output()
            .unwrap();
        assert!(denied.status.success(), "{denied:?}");
        assert!(
            request(&daemon, service(TWO, "synthetic-two"))
                .await
                .is_err()
        );
        assert_eq!(config(&daemon), one);
        assert_eq!(stored_key(&daemon, &one).await.unwrap(), "synthetic-one");
        daemon.shutdown().await;
    }

    /// A key and settings from before the service was kept with the key.
    #[cfg(windows)]
    #[tokio::test]
    async fn an_older_key_belongs_to_the_service_of_its_settings() {
        const ONE: &str = "https://one.example.invalid/v1";
        const TWO: &str = "https://two.example.invalid/v1";
        let dir = tempfile::tempdir().unwrap();
        let daemon = windows_host(dir.path()).await;
        key::set(dir.path(), "synthetic-old").unwrap();
        let old = format!(r#"{{"enabled":true,"format":"openai","base_url":"{ONE}","model":"m"}}"#);
        daemon.store().kv_set(CONFIG_KEY, old.as_bytes()).unwrap();
        let config = || config(&daemon);
        let key = stored_key(&daemon, &config()).await;
        assert_eq!(key.unwrap(), "synthetic-old");
        assert!(request(&daemon, service(TWO, "")).await.is_err());
        // It keeps its service once the settings are saved again.
        request(&daemon, service(ONE, "")).await.unwrap();
        assert!(request(&daemon, service(TWO, "")).await.is_err());
        let key = stored_key(&daemon, &config()).await;
        assert_eq!(key.unwrap(), "synthetic-old");
        daemon.shutdown().await;
    }

    /// The Windows host's own store (ADR 0019): the key goes in once, is
    /// reported only as stored, and never comes back.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_windows_host_keeps_the_key_of_its_speech_service() {
        use v1::voice_input_request::Action;
        let dir = tempfile::tempdir().unwrap();
        let daemon = windows_host(dir.path()).await;
        let ask = |r: v1::VoiceInputRequest| request(&daemon, r);
        let first = ask(v1::VoiceInputRequest::default()).await.unwrap();
        assert!(first.supported && !first.enabled && !first.key_stored);

        let save = service("https://example.invalid/v1", "");
        assert!(ask(save.clone()).await.is_err(), "a service needs a key");
        let on = ask(v1::VoiceInputRequest {
            api_key: "synthetic-voice".into(),
            ..save.clone()
        })
        .await
        .unwrap();
        assert!(on.enabled && on.key_stored);
        assert!(!format!("{on:?}").contains("synthetic-voice"));
        assert!(ask(save).await.unwrap().enabled, "a blank key is kept");
        assert_eq!(kept(&daemon).await.as_deref(), Some("synthetic-voice"));

        let off = ask(v1::VoiceInputRequest {
            action: Action::ClearKey as i32,
            ..Default::default()
        })
        .await
        .unwrap();
        assert!(!off.enabled && !off.key_stored);
        daemon.shutdown().await;
    }

    #[test]
    fn phone_ignores_saved_cloud_voice_configuration() {
        let old = Config {
            enabled: false,
            language: "zh".into(),
            format: Format::OpenAi,
            model: "sample".into(),
            base_url: "https://example.com".into(),
            key_root: None,
        };
        let mobile = viewer_voice(old, true);
        assert!(mobile.format.on_device() && mobile.model.is_empty() && mobile.base_url.is_empty());
        assert!(!mobile.enabled);
        assert_eq!(mobile.language, "zh");
    }

    /// ADR 0010: the settings screen learns from Rust which preset is the
    /// device's own recognizer; a build without one does not offer it.
    #[test]
    fn the_presets_mark_the_on_device_recognizer() {
        let presets = presets();
        assert_eq!(presets.iter().any(|p| p.id == "apple"), rules::ON_DEVICE);
        for preset in &presets {
            assert_eq!(preset.on_device, preset.id == "apple", "{}", preset.id);
            assert!(preset.label_text.is_some() && preset.hint_text.is_some());
        }
        let first = if rules::ON_DEVICE {
            "apple"
        } else {
            "deepseek"
        };
        assert_eq!(presets[0].id, first);
        assert_eq!(
            Config::initial(rules::ON_DEVICE).format.on_device(),
            rules::ON_DEVICE
        );
    }
}
