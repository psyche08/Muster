//! Child-only gateway configuration for a native coding session (ADR 0336).
use super::{Error, Path, PathBuf, Session, unavailable};
use tokio::process::Command;

pub(super) fn validate(model: &str, trust: bool) -> Result<(), Error> {
    if model.is_empty() {
        return Ok(());
    }
    if model.len() > 256
        || model.starts_with('-')
        || model.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(Error::Invalid(
            "Enter a CatBoss model ID from the gateway catalog".into(),
        ));
    }
    if trust {
        return Err(Error::Invalid("A CatBoss session uses its own CLI profile and cannot enroll trust in the personal profile".into()));
    }
    Ok(())
}

pub(super) struct Launch<'a> {
    home: PathBuf,
    base: String,
    model: &'a str,
}

impl<'a> Launch<'a> {
    pub(super) fn new(journal: &Path, session: &'a Session) -> Result<Self, Error> {
        let port = match std::env::var("MUSTER_CATBOSS_PORT") {
            Err(std::env::VarError::NotPresent) => 3425,
            configured => configured
                .ok()
                .and_then(|s| s.parse::<u16>().ok())
                .filter(|p| *p > 0)
                .ok_or_else(|| {
                    Error::Invalid("MUSTER_CATBOSS_PORT must be a port from 1 to 65535".into())
                })?,
        };
        let home = journal.join("catboss").join(&session.id);
        std::fs::create_dir_all(&home)
            .map_err(|_| unavailable("Cannot create the CatBoss session profile"))?;
        Ok(Self {
            home,
            base: format!("http://127.0.0.1:{port}"),
            model: &session.catboss_model,
        })
    }

    pub(super) fn configure(&self, cmd: &mut Command, claude: bool) {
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
            cmd.args(["--bare", "--setting-sources", "", "--model", self.model])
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
                cmd.env(key, self.model);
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
}
