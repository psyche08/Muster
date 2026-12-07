//! muster-logs: the log collector (ADR 0228), behind nginx and Cloudflare as
//! muster-logs-cdn.linsheng.dev (ADR 0394).
//!
//!   muster-logs serve --plain --root /var/lib/muster-logs   (127.0.0.1:9180, behind nginx)
//!   muster-logs serve --listen 0.0.0.0:9444 --cert fullchain.pem --key privkey.pem --root …
//!   muster-logs check-config --cert fullchain.pem --key privkey.pem
//!
//! Problem reports (ADR 0391) are filed in the private GitHub repository
//! that `MUSTER_LOGS_GITHUB_REPO` (`owner/name`) names, as the GitHub App
//! saved in `<root>/github-app.json` (ADR 0395). Until the owner sets the
//! App up at `/setup/github` (loopback only, over an SSH tunnel), a
//! `MUSTER_LOGS_GITHUB_TOKEN` is used if there is one; otherwise
//! `POST /v1/reports` answers 503. `MUSTER_LOGS_GITHUB_API` and
//! `MUSTER_LOGS_GITHUB_WEB` replace `https://api.github.com` and
//! `https://github.com`, for GitHub Enterprise.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};
use muster_logs::server::github::{self, GitHub};
use muster_logs::server::github_app::{self, App};
use muster_logs::server::setup::{self, Setup};
use muster_logs::server::{self, Collector, Options};

#[derive(Parser)]
#[command(name = "muster-logs", about = "Muster log collector")]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Take uploads until stopped.
    Serve {
        #[arg(long, default_value = "127.0.0.1:9180")]
        listen: SocketAddr,
        #[arg(long, required_unless_present = "plain")]
        cert: Option<PathBuf>,
        #[arg(long, required_unless_present = "plain")]
        key: Option<PathBuf>,
        /// Plain HTTP for a TLS proxy on this host, which names the client
        /// in `X-Real-IP`; loopback addresses only.
        #[arg(long, conflicts_with_all = ["cert", "key"])]
        plain: bool,
        #[arg(long, default_value = "/var/lib/muster-logs")]
        root: PathBuf,
        #[arg(long, default_value_t = 30)]
        retention_days: u64,
        /// Compressed MiB one device may add per day.
        #[arg(long, default_value_t = 128)]
        device_daily_mib: u64,
    },
    /// Check that the certificate chain and key load and match.
    CheckConfig {
        #[arg(long)]
        cert: PathBuf,
        #[arg(long)]
        key: PathBuf,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    match Args::parse().command {
        Command::CheckConfig { cert, key } => {
            server::tls_config(&cert, &key)?;
            println!("ok");
            Ok(())
        }
        Command::Serve {
            listen,
            cert,
            key,
            plain,
            root,
            retention_days,
            device_daily_mib,
        } => {
            let tls = match (cert, key) {
                (Some(cert), Some(key)) => Some(Arc::new(server::tls_config(&cert, &key)?)),
                _ if plain && listen.ip().is_loopback() => None,
                _ => bail!("--plain listens on a loopback address only"),
            };
            std::fs::create_dir_all(&root)?;
            let mut options = Options::new(root);
            options.retention_days = retention_days.max(1);
            options.device_daily_bytes = device_daily_mib.max(1) << 20;
            let (github, setup) = github_from_env(&options.root, listen);
            options.github = github.map(Arc::new);
            options.setup = setup.map(Arc::new);
            let collector = Arc::new(Collector::new(options));
            let sweeper = collector.clone();
            tokio::spawn(async move {
                loop {
                    let collector = sweeper.clone();
                    match tokio::task::spawn_blocking(move || collector.sweep(SystemTime::now()))
                        .await
                    {
                        Ok(Ok(0)) => {}
                        Ok(Ok(removed)) => {
                            log::info!("retention: removed {removed} day directories")
                        }
                        Ok(Err(error)) => log::warn!("retention: {error}"),
                        Err(error) => log::warn!("retention task: {error}"),
                    }
                    tokio::time::sleep(Duration::from_secs(3600)).await;
                }
            });
            let listener = tokio::net::TcpListener::bind(listen).await?;
            log::info!(
                "muster-logs on {listen} ({}), root {}",
                if tls.is_some() {
                    "https"
                } else {
                    "http, behind a proxy"
                },
                collector.options().root.display()
            );
            server::serve(listener, tls, collector).await
        }
    }
}

fn var(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

/// The report publisher and the App setup, as the environment and the
/// saved App configure them. A missing or wrong setting turns reports off
/// (503) and leaves log uploads running.
fn github_from_env(root: &Path, listen: SocketAddr) -> (Option<GitHub>, Option<Setup>) {
    let token = var("MUSTER_LOGS_GITHUB_TOKEN");
    let Some(repo) = var("MUSTER_LOGS_GITHUB_REPO") else {
        if token.is_some() || root.join(github_app::CREDENTIALS).exists() {
            log::warn!("problem reports off: MUSTER_LOGS_GITHUB_REPO is not set");
        } else {
            log::info!("problem reports off: no MUSTER_LOGS_GITHUB_REPO");
        }
        return (None, None);
    };
    let api = var("MUSTER_LOGS_GITHUB_API").unwrap_or_else(|| github::DEFAULT_API.into());
    let web = var("MUSTER_LOGS_GITHUB_WEB").unwrap_or_else(|| setup::DEFAULT_WEB.into());
    let setup = match Setup::new(&api, &web, &repo) {
        Ok(setup) => setup,
        Err(error) => {
            log::error!("problem reports off: {error}");
            return (None, None);
        }
    };
    let app = match github_app::load(root) {
        Ok(Some(credentials)) => {
            match App::new(&credentials).and_then(|app| GitHub::with_app(&api, &repo, app)) {
                Ok(github) => Some(github),
                Err(error) => {
                    log::error!("problem reports: {}: {error}", github_app::CREDENTIALS);
                    None
                }
            }
        }
        Ok(None) => None,
        Err(error) => {
            log::error!("problem reports: {}: {error}", github_app::CREDENTIALS);
            None
        }
    };
    let github = app.or_else(|| match token {
        Some(token) => GitHub::new(&api, &repo, &token)
            .inspect_err(|error| log::error!("problem reports: token: {error}"))
            .ok(),
        None => None,
    });
    match &github {
        Some(github) => log::info!(
            "problem reports: filed in {} via {} {}",
            github.repo(),
            github.api(),
            github.app().map_or_else(
                || "with a token".to_owned(),
                |app| format!("as GitHub App {}", app.slug())
            )
        ),
        None => log::info!(
            "problem reports off (503) until the GitHub App is set up: forward a port to {listen} \
             over SSH and open /setup/github"
        ),
    }
    (github, Some(setup))
}
