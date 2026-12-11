//! Voice input (ADR 0377): the owner's own speech-to-text service turns a
//! recording made in the composer into text.
//!
//! This module owns the rules: the two request formats, which endpoints are
//! acceptable, how a recording is bounded and packed, how a reply is read
//! and what of an error reaches the screen. The runtime the shell talks to
//! (musterd on a desktop, the embedded core on a phone) supplies the key
//! and the transport. Nothing here stores or logs the audio or the key.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::display_text::{self, Key, Text, k};
use crate::vision::{bounded, checked_base_url, redact};

/// The largest recording accepted. Two minutes of 16 kHz mono 16-bit WAV is
/// 3.84 MB; DeepSeek's ASR tool takes at most 8 MiB and 120 s.
pub const MAX_AUDIO: usize = 6 * 1024 * 1024;
/// The longest recording the shells make, in seconds.
pub const MAX_SECONDS: u32 = 120;
/// How long one transcription may take, connection to last byte.
pub const BUDGET: std::time::Duration = std::time::Duration::from_secs(90);
/// The longest transcript kept, in characters.
pub const MAX_TEXT: usize = 20_000;
const MAX_MODEL: usize = 200;

/// The request and reply format the endpoint speaks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    /// OpenAI-compatible `{base}/audio/transcriptions`: multipart `file`,
    /// `model`, `response_format=json` and an optional `language`.
    #[default]
    OpenAi,
    /// DeepSeek's ASR tool, `{base}/v1/tools/asr`: multipart `file` only;
    /// 16-bit PCM WAV or Ogg Opus, at most 120 s; the language is detected.
    DeepSeek,
}

impl Format {
    pub fn parse(text: &str) -> Result<Self, String> {
        match text.trim() {
            "" | "openai" => Ok(Self::OpenAi),
            "deepseek" => Ok(Self::DeepSeek),
            other => Err(format!("unknown API format {other:?}")),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::DeepSeek => "deepseek",
        }
    }
    fn suffix(self) -> &'static str {
        match self {
            Self::OpenAi => "/audio/transcriptions",
            Self::DeepSeek => "/v1/tools/asr",
        }
    }
    fn takes_model(self) -> bool {
        self == Self::OpenAi
    }
}

/// A starting point the settings screen offers. Its label and hint are
/// catalog text (ADR 0454): the settings screen shows them in the app's
/// language, which the daemon that sends them cannot know.
pub struct Preset {
    pub id: &'static str,
    pub label: Key,
    pub format: Format,
    pub base_url: &'static str,
    pub model: &'static str,
    /// One line under the picker: what this service takes and its limits.
    pub hint: Key,
}

impl Preset {
    pub fn label_text(&self) -> Text {
        display_text::keyed(self.label, &[])
    }
    pub fn hint_text(&self) -> Text {
        display_text::keyed(self.hint, &[])
    }
}

/// The presets, in the order they are offered; the first is the default
/// for a device with nothing saved (ADR 0389). DeepSeek's values are its
/// published ASR tool (api-docs.deepseek.com, "Speech to Text"); a 16 kHz
/// mono WAV sent to it in this multipart shape was transcribed on 2026-12-07.
pub const PRESETS: [Preset; 3] = [
    Preset {
        id: "deepseek",
        label: k::voice::PRESET_DEEPSEEK,
        format: Format::DeepSeek,
        base_url: "https://api.deepseek.com",
        model: "",
        hint: k::voice::HINT_DEEPSEEK,
    },
    Preset {
        id: "openai",
        label: k::voice::PRESET_OPENAI,
        format: Format::OpenAi,
        base_url: "https://api.openai.com/v1",
        model: "gpt-4o-mini-transcribe",
        hint: k::voice::HINT_OPENAI,
    },
    Preset {
        id: "custom",
        label: k::voice::PRESET_CUSTOM,
        format: Format::OpenAi,
        base_url: "",
        model: "",
        hint: k::voice::HINT_CUSTOM,
    },
];

/// The non-secret configuration, as stored.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    pub enabled: bool,
    #[serde(default)]
    pub format: Format,
    pub base_url: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub language: String,
}

impl Config {
    /// The endpoint a recording goes to; the base URL follows the vision
    /// rule (HTTPS, or HTTP to this machine; no credentials, query or
    /// fragment).
    pub fn endpoint(&self) -> Result<url::Url, String> {
        let url = checked_base_url(&self.base_url)?;
        let path = url.path().trim_end_matches('/');
        let mut endpoint = url.clone();
        endpoint.set_path(&format!("{path}{}", self.format.suffix()));
        Ok(endpoint)
    }

    /// A configuration that can be saved; turning it on also needs a key.
    pub fn validate(&self, has_key: bool) -> Result<(), String> {
        let model = self.model.trim();
        if model.chars().count() > MAX_MODEL || model.chars().any(char::is_control) {
            return Err("the model name is not valid".into());
        }
        let language = self.language.trim();
        let code =
            (2..=3).contains(&language.len()) && language.chars().all(|c| c.is_ascii_lowercase());
        if !language.is_empty() && !code {
            return Err("the language is an ISO-639-1 code such as zh or en".into());
        }
        if !self.enabled {
            if !self.base_url.trim().is_empty() {
                self.endpoint()?;
            }
            return Ok(());
        }
        self.endpoint()?;
        if self.format.takes_model() && model.is_empty() {
            return Err("choose a model".into());
        }
        if !has_key {
            return Err("enter an API key".into());
        }
        Ok(())
    }

    /// Whether the composer offers the microphone.
    pub fn usable(&self, has_key: bool) -> bool {
        self.enabled && has_key && self.validate(true).is_ok()
    }
}

/// One recording, as the shell made it.
pub struct Audio<'a> {
    pub bytes: &'a [u8],
    pub media_type: &'a str,
}

/// One multipart upload. Kept apart from `cloud::Request`, whose body is
/// text: a recording is binary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upload {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// The file name extension a media type is sent with; the service reads
/// the format from it (OpenAI) or from the content (DeepSeek).
fn extension(format: Format, media_type: &str) -> Result<&'static str, String> {
    let base = media_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let extension = match base.as_str() {
        "audio/wav" | "audio/x-wav" | "audio/wave" | "audio/vnd.wave" => "wav",
        "audio/ogg" | "audio/opus" => "ogg",
        "audio/mp4" | "audio/m4a" | "audio/x-m4a" | "audio/aac" => "m4a",
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/webm" => "webm",
        "audio/flac" | "audio/x-flac" => "flac",
        _ => return Err("this recording format is not supported".into()),
    };
    if format == Format::DeepSeek && !matches!(extension, "wav" | "ogg") {
        return Err("DeepSeek's ASR tool takes 16-bit PCM WAV or Ogg Opus only".into());
    }
    Ok(extension)
}

/// The request for one recording. `boundary` separates the parts; it is
/// refused when the recording happens to contain it.
pub fn request(
    config: &Config,
    key: &str,
    audio: &Audio<'_>,
    boundary: &str,
) -> Result<Upload, String> {
    if audio.bytes.is_empty() {
        return Err("the recording is empty".into());
    }
    if audio.bytes.len() > MAX_AUDIO {
        return Err(format!(
            "the recording is larger than {} MiB",
            MAX_AUDIO / (1024 * 1024)
        ));
    }
    if key.is_empty() || key.chars().any(|c| c.is_control() || c == ' ') {
        return Err("the stored API key is not valid".into());
    }
    if boundary.len() < 16
        || !boundary.chars().all(|c| c.is_ascii_alphanumeric())
        || contains(audio.bytes, boundary.as_bytes())
    {
        return Err("the upload could not be framed".into());
    }
    let url = config.endpoint()?.to_string();
    let extension = extension(config.format, audio.media_type)?;
    let mut body = Vec::with_capacity(audio.bytes.len() + 1024);
    let mut field = |name: &str, value: &str| {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
            )
            .as_bytes(),
        );
    };
    if config.format.takes_model() {
        field("model", config.model.trim());
        field("response_format", "json");
        let language = config.language.trim();
        if !language.is_empty() {
            field("language", language);
        }
    }
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"speech.{extension}\"\r\nContent-Type: {}\r\n\r\n",
            media_type_of(extension)
        )
        .as_bytes(),
    );
    body.extend_from_slice(audio.bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    Ok(Upload {
        url,
        headers: vec![
            ("authorization".to_owned(), format!("Bearer {key}")),
            (
                "content-type".to_owned(),
                format!("multipart/form-data; boundary={boundary}"),
            ),
        ],
        body,
    })
}

fn media_type_of(extension: &str) -> &'static str {
    match extension {
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "m4a" => "audio/mp4",
        "mp3" => "audio/mpeg",
        "webm" => "audio/webm",
        _ => "audio/flac",
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// A request that proves the endpoint, key and model answer: half a second
/// of silence, which a service transcribes as nothing (or a stray word).
pub fn test_request(config: &Config, key: &str, boundary: &str) -> Result<Upload, String> {
    let wav = silence_wav(500);
    request(
        config,
        key,
        &Audio {
            bytes: &wav,
            media_type: "audio/wav",
        },
        boundary,
    )
}

/// `ms` milliseconds of 16 kHz mono 16-bit PCM silence as a WAV file.
pub fn silence_wav(ms: u32) -> Vec<u8> {
    const RATE: u32 = 16_000;
    let samples = RATE * ms / 1000;
    let data = samples * 2;
    let mut wav = Vec::with_capacity(44 + data as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data.to_le_bytes());
    wav.resize(44 + data as usize, 0);
    wav
}

/// The reply to read: a status and a JSON body, as the transport saw it.
pub struct Reply<'a> {
    pub status: u16,
    pub body: &'a str,
}

/// The transcript, or why there is none. Error texts are bounded and have
/// the key removed: a provider may echo what it was sent.
pub fn reply(key: &str, response: &Reply<'_>) -> Result<String, String> {
    let parsed: Option<Value> = serde_json::from_str(response.body).ok();
    if !(200..300).contains(&response.status) {
        let detail = parsed
            .as_ref()
            .and_then(|v| {
                v.pointer("/error/message")
                    .or_else(|| v.pointer("/message"))
                    .or_else(|| v.pointer("/error"))
                    .and_then(Value::as_str)
            })
            .map(|m| format!(": {}", bounded(&redact(m, key), 160)))
            .unwrap_or_default();
        let what = match response.status {
            401 | 403 => "the speech-to-text service refused the API key",
            404 => {
                "the speech-to-text service has no such endpoint; check the API format and base URL"
            }
            413 => "the recording is too large for the speech-to-text service",
            429 => "the speech-to-text service is rate limiting this key",
            _ => "the speech-to-text service failed",
        };
        return Err(format!("{what} (HTTP {}){detail}", response.status));
    }
    let value = parsed.ok_or_else(|| "the speech-to-text reply is not JSON".to_owned())?;
    let text = value
        .get("text")
        .and_then(Value::as_str)
        .ok_or_else(|| "the speech-to-text reply has no text".to_owned())?;
    Ok(transcript(&redact(text, key)))
}

/// What the composer receives: printable text, bounded, trimmed.
fn transcript(text: &str) -> String {
    let clean: String = text
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .take(MAX_TEXT)
        .collect();
    clean.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOUNDARY: &str = "musterboundary0123456789";

    fn config(format: Format, base: &str) -> Config {
        Config {
            enabled: true,
            format,
            base_url: base.into(),
            model: if format == Format::OpenAi {
                "stt-model".into()
            } else {
                String::new()
            },
            language: String::new(),
        }
    }

    fn text(upload: &Upload) -> String {
        String::from_utf8_lossy(&upload.body).into_owned()
    }

    #[test]
    fn endpoints_follow_each_format() {
        assert_eq!(
            config(Format::OpenAi, "https://api.example.com/v1/")
                .endpoint()
                .unwrap()
                .as_str(),
            "https://api.example.com/v1/audio/transcriptions"
        );
        assert_eq!(
            config(Format::DeepSeek, "https://asr.example.com")
                .endpoint()
                .unwrap()
                .as_str(),
            "https://asr.example.com/v1/tools/asr"
        );
        assert!(
            config(Format::OpenAi, "http://127.0.0.1:9000/v1")
                .endpoint()
                .is_ok()
        );
        for base in [
            "",
            "http://api.example.com/v1",
            "https://user:pass@api.example.com/v1",
            "https://api.example.com/v1?key=abc",
        ] {
            assert!(config(Format::OpenAi, base).endpoint().is_err(), "{base}");
        }
        assert_eq!(Format::parse("").unwrap(), Format::OpenAi);
        assert_eq!(Format::parse("deepseek").unwrap(), Format::DeepSeek);
        assert!(Format::parse("whisper").is_err());
    }

    #[test]
    fn presets_are_valid_configurations() {
        for preset in &PRESETS {
            let config = Config {
                enabled: !preset.base_url.is_empty(),
                format: preset.format,
                base_url: preset.base_url.into(),
                model: preset.model.into(),
                language: String::new(),
            };
            assert!(config.validate(true).is_ok(), "{}", preset.id);
        }
        // A device with nothing saved starts from DeepSeek (ADR 0389).
        assert_eq!(PRESETS[0].id, "deepseek");
    }

    #[test]
    fn presets_send_their_label_and_hint_as_catalog_text() {
        use muster_i18n::{Locale, text_in};
        for preset in &PRESETS {
            for (key, text) in [
                (preset.label, preset.label_text()),
                (preset.hint, preset.hint_text()),
            ] {
                // The English for older clients, the name for newer ones.
                assert_eq!(text.english, text_in(Locale::En, key), "{}", preset.id);
                assert_eq!(text.named.unwrap().key, key.name(), "{}", preset.id);
            }
            // A Chinese screen shows Chinese under the picker (ADR 0454).
            let hint = text_in(Locale::ZhHans, preset.hint);
            assert!(
                hint.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)),
                "{}: {hint}",
                preset.id
            );
        }
        assert_eq!(text_in(Locale::ZhHans, k::voice::PRESET_CUSTOM), "自定义");
        let deepseek = text_in(Locale::En, PRESETS[0].hint);
        assert!(deepseek.contains("120 seconds") && !deepseek.contains("POST"));
    }

    #[test]
    fn turning_it_on_needs_an_endpoint_a_model_where_one_is_taken_and_a_key() {
        let on = config(Format::OpenAi, "https://api.example.com/v1");
        assert!(on.validate(true).is_ok());
        assert!(on.validate(false).is_err());
        assert!(on.usable(true) && !on.usable(false));
        let no_model = Config {
            model: " ".into(),
            ..on.clone()
        };
        assert!(no_model.validate(true).is_err());
        // DeepSeek's tool has no model to choose.
        assert!(
            config(Format::DeepSeek, "https://asr.example.com")
                .validate(true)
                .is_ok()
        );
        for language in ["zh", "en", "yue"] {
            let c = Config {
                language: language.into(),
                ..on.clone()
            };
            assert!(c.validate(true).is_ok(), "{language}");
        }
        for language in ["ZH", "zh-CN", "chinese", "z"] {
            let c = Config {
                language: language.into(),
                ..on.clone()
            };
            assert!(c.validate(true).is_err(), "{language}");
        }
        let bad_model = Config {
            model: "a\r\nb".into(),
            ..on
        };
        assert!(bad_model.validate(true).is_err());
        assert!(Config::default().validate(false).is_ok());
        assert!(!Config::default().usable(true));
    }

    #[test]
    fn openai_uploads_carry_the_key_model_language_and_file() {
        let c = Config {
            language: "zh".into(),
            ..config(Format::OpenAi, "https://api.example.com/v1")
        };
        let audio = Audio {
            bytes: b"RIFFfakeaudio",
            media_type: "audio/wav",
        };
        let upload = request(&c, "sk-test-0000", &audio, BOUNDARY).unwrap();
        assert_eq!(
            upload.url,
            "https://api.example.com/v1/audio/transcriptions"
        );
        assert!(
            upload
                .headers
                .contains(&("authorization".into(), "Bearer sk-test-0000".into()))
        );
        assert!(upload.headers.contains(&(
            "content-type".into(),
            format!("multipart/form-data; boundary={BOUNDARY}")
        )));
        let body = text(&upload);
        assert!(body.starts_with(&format!("--{BOUNDARY}\r\n")));
        assert!(body.contains("name=\"model\"\r\n\r\nstt-model\r\n"));
        assert!(body.contains("name=\"response_format\"\r\n\r\njson\r\n"));
        assert!(body.contains("name=\"language\"\r\n\r\nzh\r\n"));
        assert!(body.contains(
            "name=\"file\"; filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\nRIFFfakeaudio\r\n"
        ));
        assert!(body.ends_with(&format!("--{BOUNDARY}--\r\n")));
        // The key goes only in the header.
        assert!(!body.contains("sk-test"));
    }

    #[test]
    fn deepseek_uploads_carry_the_file_only_and_take_wav_or_ogg() {
        let c = config(Format::DeepSeek, "https://asr.example.com");
        let wav = silence_wav(100);
        let upload = request(
            &c,
            "sk-test-0000",
            &Audio {
                bytes: &wav,
                media_type: "audio/wav",
            },
            BOUNDARY,
        )
        .unwrap();
        assert_eq!(upload.url, "https://asr.example.com/v1/tools/asr");
        let body = text(&upload);
        assert!(!body.contains("name=\"model\""));
        assert!(!body.contains("name=\"language\""));
        assert!(body.contains("filename=\"speech.wav\""));
        let m4a = Audio {
            bytes: b"ftypM4A",
            media_type: "audio/mp4",
        };
        assert!(request(&c, "sk-test-0000", &m4a, BOUNDARY).is_err());
    }

    #[test]
    fn recordings_are_bounded_and_framed_safely() {
        let c = config(Format::OpenAi, "https://api.example.com/v1");
        let audio = |bytes: &'static [u8]| Audio {
            bytes,
            media_type: "audio/wav",
        };
        assert!(request(&c, "sk-test-0000", &audio(b""), BOUNDARY).is_err());
        let big = vec![0u8; MAX_AUDIO + 1];
        let too_big = Audio {
            bytes: &big,
            media_type: "audio/wav",
        };
        assert!(request(&c, "sk-test-0000", &too_big, BOUNDARY).is_err());
        let clash = format!("xx--{BOUNDARY}yy");
        let clash = Audio {
            bytes: clash.as_bytes(),
            media_type: "audio/wav",
        };
        assert!(request(&c, "sk-test-0000", &clash, BOUNDARY).is_err());
        assert!(request(&c, "sk-test-0000", &audio(b"x"), "short").is_err());
        assert!(request(&c, "", &audio(b"x"), BOUNDARY).is_err());
        assert!(request(&c, "two words", &audio(b"x"), BOUNDARY).is_err());
        let video = Audio {
            bytes: b"x",
            media_type: "video/mp4",
        };
        assert!(request(&c, "sk-test-0000", &video, BOUNDARY).is_err());
    }

    #[test]
    fn the_test_request_sends_a_valid_silent_wav() {
        let wav = silence_wav(500);
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(&wav[8..16], b"WAVEfmt ");
        assert_eq!(wav.len(), 44 + 16_000);
        assert_eq!(
            u32::from_le_bytes(wav[4..8].try_into().unwrap()),
            36 + 16_000
        );
        let c = config(Format::DeepSeek, "https://asr.example.com");
        let upload = test_request(&c, "sk-test-0000", BOUNDARY).unwrap();
        assert!(contains(&upload.body, &wav));
    }

    #[test]
    fn replies_and_errors_are_read_bounded_and_without_the_key() {
        let ok = |body: &'static str| Reply { status: 200, body };
        assert_eq!(
            reply("k", &ok(r#"{"text":"  你好，世界 \u0007"}"#)).unwrap(),
            "你好，世界"
        );
        assert_eq!(
            reply(
                "k",
                &ok(r#"{"request_id":"r1","text":"What is the weather like?","duration_ms":3200}"#)
            )
            .unwrap(),
            "What is the weather like?"
        );
        assert_eq!(reply("k", &ok(r#"{"text":""}"#)).unwrap(), "");
        assert!(reply("k", &ok(r#"{"result":"x"}"#)).is_err());
        assert!(reply("k", &ok("not json")).is_err());
        let key = "sk-test-secret-0000";
        let body = format!(r#"{{"error":{{"message":"invalid key {key}"}}}}"#);
        let error = reply(
            key,
            &Reply {
                status: 401,
                body: &body,
            },
        )
        .unwrap_err();
        assert!(error.contains("refused the API key") && error.contains("HTTP 401"));
        assert!(error.contains("[key]") && !error.contains(key));
        let missing = reply(
            key,
            &Reply {
                status: 404,
                body: "",
            },
        )
        .unwrap_err();
        assert!(missing.contains("no such endpoint"));
        let long = "x".repeat(MAX_TEXT + 50);
        let body = format!(r#"{{"text":"{long}"}}"#);
        assert_eq!(
            reply(
                key,
                &Reply {
                    status: 200,
                    body: &body
                }
            )
            .unwrap()
            .chars()
            .count(),
            MAX_TEXT
        );
    }
}
