//! Child-only gateway configuration for a native coding session (ADR 0008),
//! also used by a Multica task routed through Muster (ADR 0014).
use super::{Error, PathBuf, unavailable};
use tokio::process::Command;

pub(super) fn validate(model: &str, trust: bool) -> Result<(), Error> {
    if model.is_empty() {
        return Ok(());
    }
    model_id(model)?;
    if trust {
        return Err(Error::Invalid(crate::display!(
            agent_errors::GATEWAY_SESSION_USES_OWN_CLI_PROFILE
        )));
    }
    Ok(())
}

/// A model ID as the gateway catalog names it: one bounded token that cannot
/// be read as a CLI option.
pub fn model_id(model: &str) -> Result<(), Error> {
    if model.is_empty()
        || model.len() > 256
        || model.starts_with('-')
        || model.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(Error::Invalid(crate::display!(
            agent_errors::ENTER_GATEWAY_MODEL_ID_FROM_GATEWAY
        )));
    }
    Ok(())
}

/// Nonsecret, immutable identity of a host route and its original authorization.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub version: String,
    pub caller: String,
}

impl Binding {
    pub fn alias(&self) -> &str {
        self.version.split_once('.').map_or("", |v| v.0)
    }
}

#[async_trait::async_trait]
pub trait Broker: Send + Sync {
    async fn acquire(&self, agent: &str, binding: &Binding, home: PathBuf)
    -> Result<Launch, Error>;
}

pub struct Launch {
    home: PathBuf,
    base: String,
    model: String,
    token: String,
    pub(super) cancelled: tokio_util::sync::CancellationToken,
    close: Box<dyn Fn(&str) + Send + Sync>,
}

impl Drop for Launch {
    fn drop(&mut self) {
        (self.close)(&self.token);
    }
}

impl Launch {
    pub fn new(
        home: PathBuf,
        model: String,
        base: String,
        token: String,
        cancelled: tokio_util::sync::CancellationToken,
        close: impl Fn(&str) + Send + Sync + 'static,
    ) -> Result<Self, Error> {
        let launch = Self {
            home,
            model,
            base,
            token,
            cancelled,
            close: Box::new(close),
        };
        model_id(&launch.model)?;
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder
            .recursive(true)
            .create(&launch.home)
            .map_err(|_| unavailable("Cannot create private profile"))?;
        if launch.home.canonicalize().ok().as_ref() != Some(&launch.home) {
            return Err(unavailable("Invalid private profile"));
        }
        Ok(launch)
    }

    pub async fn revoked(&self) {
        self.cancelled.cancelled().await;
    }

    pub fn configure(&self, cmd: &mut Command, claude: bool) {
        // Clear personal credentials and alternate model routes after applying
        // the task environment. Keep sandbox and organization policy settings.
        for name in [
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "ANTHROPIC_BASE_URL",
            "ANTHROPIC_CUSTOM_HEADERS",
            "CLAUDE_CODE_OAUTH_TOKEN",
            "CLAUDE_CODE_OAUTH_TOKEN_FILE_DESCRIPTOR",
            "CLAUDE_CODE_API_KEY_FILE_DESCRIPTOR",
            "CLAUDE_CODE_USE_GATEWAY",
            "CLAUDE_CODE_USE_BEDROCK",
            "CLAUDE_CODE_USE_VERTEX",
            "CLAUDE_CODE_USE_FOUNDRY",
            "CLAUDE_CODE_USE_ANTHROPIC_AWS",
            "CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD",
            "CLAUDE_CODE_USE_MANTLE",
            "MUSTER_GATEWAY_TOKEN",
            "ANTHROPIC_MODEL",
            "OPENAI_API_KEY",
            "OPENAI_BASE_URL",
            "CODEX_API_KEY",
            "CODEX_HOME",
            "CLAUDE_CONFIG_DIR",
        ] {
            cmd.env_remove(name);
        }
        if claude {
            cmd.args(["--bare", "--setting-sources", "", "--model", &self.model])
                .env("CLAUDE_CONFIG_DIR", &self.home)
                .env("ANTHROPIC_BASE_URL", &self.base)
                .env("ANTHROPIC_API_KEY", &self.token);
            for key in [
                "ANTHROPIC_DEFAULT_OPUS_MODEL",
                "ANTHROPIC_DEFAULT_SONNET_MODEL",
                "ANTHROPIC_DEFAULT_HAIKU_MODEL",
                "ANTHROPIC_DEFAULT_FABLE_MODEL",
                "ANTHROPIC_SMALL_FAST_MODEL",
                "CLAUDE_CODE_SUBAGENT_MODEL",
            ] {
                cmd.env(key, &self.model);
            }
        } else {
            let provider = format!(
                r#"model_providers.muster={{name="Muster", base_url="{}/v1", wire_api="responses", requires_openai_auth=false, env_key="MUSTER_GATEWAY_TOKEN", supports_websockets=false}}"#,
                self.base
            );
            cmd.env("MUSTER_GATEWAY_TOKEN", &self.token)
                .env("CODEX_HOME", &self.home)
                .args([
                    "-c",
                    "cli_auth_credentials_store=\"file\"",
                    "-c",
                    "model_provider=\"muster\"",
                    "-c",
                    &provider,
                ]);
        }
    }

    /// Configure a child whose protocol Muster relays without reading it
    /// (ADR 0014). Codex cannot be given the model in `thread/start`, so it
    /// goes in argv; a model the relayed client names in its own request
    /// still wins. Claude gets it from [`Self::configure`]; pass its argv
    /// through [`without_model`] first so the route's model is the only one.
    pub fn configure_relayed(&self, cmd: &mut Command, claude: bool) {
        self.configure(cmd, claude);
        if !claude {
            // A JSON string is a valid TOML basic string for any model ID
            // `model_id` accepts.
            let model = serde_json::Value::from(self.model.as_str()).to_string();
            cmd.args(["-c", &format!("model={model}")]);
        }
    }
}

/// A relayed Claude argv without its own `--model`, so the route's Muster
/// model is the one the CLI uses (ADR 0014).
pub fn without_model(args: &[String]) -> Vec<String> {
    let mut kept = Vec::with_capacity(args.len());
    let mut skip = false;
    for arg in args {
        if std::mem::take(&mut skip) {
            continue;
        }
        if arg == "--model" {
            skip = true;
            continue;
        }
        if arg.starts_with("--model=") {
            continue;
        }
        kept.push(arg.clone());
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_ids_are_one_bounded_token() {
        assert!(model_id("example/coding-1").is_ok());
        for bad in ["", "-x", "a b", "a\nb", &"m".repeat(257)] {
            assert!(model_id(bad).is_err(), "{bad:?}");
        }
        // A session may leave the model unset; a route may not.
        assert!(validate("", false).is_ok());
        assert!(validate("example/coding", true).is_err());
    }

    #[test]
    fn a_relayed_claude_argv_loses_only_its_own_model() {
        let args = [
            "--print",
            "--model",
            "fixture-model",
            "--input-format",
            "stream-json",
            "--model=other",
        ]
        .map(String::from);
        assert_eq!(
            without_model(&args),
            ["--print", "--input-format", "stream-json"].map(String::from)
        );
        let plain = ["--input-format", "stream-json"].map(String::from);
        assert_eq!(without_model(&plain), plain);
    }
}
