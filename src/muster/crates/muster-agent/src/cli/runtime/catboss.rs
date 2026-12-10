//! Child-only gateway configuration for a native coding session (ADR 0336),
//! also used by a Multica task routed through CatBoss (ADR 0374).
use super::{Error, Path, PathBuf, Session, unavailable};
use tokio::process::Command;

pub(super) fn validate(model: &str, trust: bool) -> Result<(), Error> {
    if model.is_empty() {
        return Ok(());
    }
    model_id(model)?;
    if trust {
        return Err(Error::Invalid(crate::display!(
            agent_errors::CATBOSS_SESSION_USES_OWN_CLI_PROFILE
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
            agent_errors::ENTER_CATBOSS_MODEL_ID_FROM_GATEWAY
        )));
    }
    Ok(())
}

/// The loopback port the host's gateway listens on: `MUSTER_CATBOSS_PORT`,
/// or 3425 when the daemon has no such variable.
pub fn port() -> Result<u16, Error> {
    match std::env::var("MUSTER_CATBOSS_PORT") {
        Err(std::env::VarError::NotPresent) => Ok(3425),
        configured => configured
            .ok()
            .and_then(|s| s.parse::<u16>().ok())
            .filter(|p| *p > 0)
            .ok_or_else(|| {
                Error::Invalid(crate::display!(
                    agent_errors::MUSTER_CATBOSS_PORT_MUST_PORT_FROM
                ))
            }),
    }
}

pub struct Launch {
    home: PathBuf,
    base: String,
    model: String,
}

impl Launch {
    pub(super) fn new(journal: &Path, session: &Session) -> Result<Self, Error> {
        Self::with_profile(
            journal.join("catboss").join(&session.id),
            session.catboss_model.clone(),
        )
    }

    /// A launch whose private CLI profile is `home`. The caller chooses a
    /// directory no other session, and nothing outside the host, writes.
    pub fn with_profile(home: PathBuf, model: String) -> Result<Self, Error> {
        let base = format!("http://127.0.0.1:{}", port()?);
        std::fs::create_dir_all(&home)
            .map_err(|_| unavailable("Cannot create the CatBoss session profile"))?;
        Ok(Self { home, base, model })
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
                .env("ANTHROPIC_API_KEY", "catboss-muster");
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
                r#"model_providers.catboss={{name="CatBoss", base_url="{}/v1", wire_api="responses", requires_openai_auth=false, experimental_bearer_token="catboss-muster"}}"#,
                self.base
            );
            cmd.env("CODEX_HOME", &self.home).args([
                "-c",
                "cli_auth_credentials_store=\"file\"",
                "-c",
                "model_provider=\"catboss\"",
                "-c",
                &provider,
            ]);
        }
    }

    /// Configure a child whose protocol Muster relays without reading it
    /// (ADR 0374). Codex cannot be given the model in `thread/start`, so it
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

/// A relayed Claude argv without its own `--model`, so the route's CatBoss
/// model is the one the CLI uses (ADR 0374).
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
