//! `muster ax`: the AX agent's background commands and settings (ADR 0024).
//! Every command is the local owner's request to this Mac's musterd and
//! prints one JSON object on stdout; a refusal exits non-zero with its
//! message on stderr and nothing on stdout. A write whose outcome was lost
//! after it was sent (the connection to musterd closed) exits with
//! [`LOST`]: it may have been done.

use std::io::Read;

use clap::Subcommand;
use muster_proto::v1::{
    self, ax_agent_request::Action, ax_outcome::Status, ax_request::Verb, request::Req,
    response::Resp,
};
use muster_rpc::Client;
use serde_json::{Value, json};

/// The longest text `set-value` reads from stdin.
const MAX_TEXT: u64 = 1024 * 1024;

/// The exit code of a write sent to musterd whose outcome never came back.
pub(crate) const LOST: i32 = 3;

#[derive(Subcommand, Debug)]
pub(crate) enum AxCommand {
    /// Running apps, each with whether the AX agent may drive it
    Apps,
    /// Read an app's focused window as numbered elements
    Snapshot {
        /// The app's bundle id
        app: String,
        /// At most this many elements (default 2000, at most 4000)
        #[arg(long, default_value_t = 0)]
        max_nodes: u32,
    },
    /// Press an element (its AXPress action)
    Press {
        /// An element reference from a snapshot, like c3.12
        reference: String,
        #[command(flatten)]
        write: Write,
    },
    /// Make an element the app's focused element
    Focus {
        reference: String,
        #[command(flatten)]
        write: Write,
    },
    /// Set an element's value; the text comes from stdin unless given
    SetValue {
        reference: String,
        #[arg(long)]
        text: Option<String>,
        #[command(flatten)]
        write: Write,
    },
    /// Send one key to the app while the element is focused: tab, space,
    /// left, right, up, down, return, escape or backspace
    Key {
        reference: String,
        key: String,
        #[command(flatten)]
        write: Write,
    },
    /// Open a session on musterd's loopback endpoint for the addon
    Session,
    /// End the session whose token is on stdin: its run is over
    EndSession,
    /// The AX agent's settings
    Status,
    /// Change the endpoint settings; the API key is read from stdin with --key-stdin
    Config {
        #[arg(long)]
        base_url: Option<String>,
        /// The model name; an empty string means the Agent SDK's default
        #[arg(long)]
        model: Option<String>,
        /// x-api-key or bearer
        #[arg(long)]
        auth: Option<String>,
        #[arg(long)]
        key_stdin: bool,
    },
    /// Let the AX agent drive these apps (bundle ids)
    Allow {
        #[arg(required = true)]
        apps: Vec<String>,
    },
    /// Stop the AX agent driving these apps (bundle ids)
    Remove {
        #[arg(required = true)]
        apps: Vec<String>,
    },
    /// Ask the endpoint whether the saved key works
    Test,
    /// Delete the saved API key; settings this version cannot read are
    /// reset to the defaults too
    ClearKey,
}

#[derive(clap::Args, Debug)]
pub(crate) struct Write {
    /// The app the reference belongs to (a check, not a choice)
    #[arg(long, default_value = "")]
    app: String,
    /// The operation id: a repeated id returns the first outcome and never
    /// acts twice
    #[arg(long, default_value = "")]
    op: String,
}

pub(crate) async fn run(client: &Client, command: AxCommand) -> anyhow::Result<()> {
    let out = match command {
        AxCommand::Apps => {
            let reply = ax(client, Verb::Apps, v1::AxRequest::default()).await?;
            json!({"apps": reply.apps.iter().map(app).collect::<Vec<_>>()})
        }
        AxCommand::Snapshot { app, max_nodes } => {
            let reply = ax(
                client,
                Verb::Snapshot,
                v1::AxRequest {
                    app,
                    max_nodes,
                    ..Default::default()
                },
            )
            .await?;
            snapshot(&reply.snapshot.unwrap_or_default())
        }
        AxCommand::Press { reference, write } => {
            act(client, Verb::Press, reference, write, |_| {}).await?
        }
        AxCommand::Focus { reference, write } => {
            act(client, Verb::Focus, reference, write, |_| {}).await?
        }
        AxCommand::SetValue {
            reference,
            text,
            write,
        } => {
            let text = match text {
                Some(text) => text,
                None => {
                    let mut text = String::new();
                    std::io::stdin()
                        .take(MAX_TEXT + 1)
                        .read_to_string(&mut text)?;
                    // i18n: CLI diagnostic for the local owner's scripts
                    anyhow::ensure!(
                        text.len() as u64 <= MAX_TEXT,
                        "the text on stdin is too long"
                    );
                    text
                }
            };
            act(client, Verb::SetValue, reference, write, move |r| {
                r.text = text
            })
            .await?
        }
        AxCommand::Key {
            reference,
            key,
            write,
        } => act(client, Verb::Key, reference, write, move |r| r.key = key).await?,
        AxCommand::Session => {
            let status = settings(client, Action::Session, v1::AxAgentRequest::default()).await?;
            // i18n: CLI diagnostic for the local owner's scripts
            let session = status
                .session
                .ok_or_else(|| anyhow::anyhow!("musterd opened no session: {}", status.message))?;
            json!({
                "base_url": session.base_url,
                "token": session.token,
                "model": session.model,
                "expires_unix": session.expires_unix,
            })
        }
        AxCommand::Status => status(&settings(client, Action::Get, Default::default()).await?),
        AxCommand::Config {
            base_url,
            model,
            auth,
            key_stdin,
        } => {
            let api_key = if key_stdin {
                let key = stdin_line(8192)?;
                // i18n: CLI diagnostic for the local owner's scripts
                anyhow::ensure!(!key.is_empty(), "no API key on stdin");
                key
            } else {
                String::new()
            };
            // Only the flags given: what another client saved meanwhile
            // stays.
            let request = v1::AxAgentRequest {
                base_url,
                model,
                auth,
                api_key,
                ..Default::default()
            };
            status(&settings(client, Action::Save, request).await?)
        }
        AxCommand::EndSession => {
            let session_token = stdin_line(1024)?;
            let request = v1::AxAgentRequest {
                session_token,
                ..Default::default()
            };
            status(&settings(client, Action::EndSession, request).await?)
        }
        // A list change names only its apps, so it never undoes another
        // change made since this command last read the settings.
        AxCommand::Allow { apps } => {
            let request = v1::AxAgentRequest {
                apps,
                ..Default::default()
            };
            status(&settings(client, Action::Allow, request).await?)
        }
        AxCommand::Remove { apps } => {
            let request = v1::AxAgentRequest {
                apps,
                ..Default::default()
            };
            status(&settings(client, Action::Remove, request).await?)
        }
        AxCommand::Test => status(&settings(client, Action::Test, Default::default()).await?),
        AxCommand::ClearKey => {
            status(&settings(client, Action::ClearKey, Default::default()).await?)
        }
    };
    out!("{out}");
    Ok(())
}

async fn ax(
    client: &Client,
    verb: Verb,
    mut request: v1::AxRequest,
) -> anyhow::Result<v1::AxReply> {
    request.verb = verb as i32;
    match client.call(Req::Ax(request)).await? {
        Resp::Ax(reply) => Ok(reply),
        // i18n: CLI diagnostic for the local owner's scripts
        other => anyhow::bail!("unexpected AX response: {other:?}"),
    }
}

async fn act(
    client: &Client,
    verb: Verb,
    reference: String,
    write: Write,
    fill: impl FnOnce(&mut v1::AxRequest),
) -> anyhow::Result<Value> {
    let mut request = v1::AxRequest {
        r#ref: reference,
        app: write.app,
        op_id: if write.op.is_empty() {
            crate::op_id()
        } else {
            write.op
        },
        ..Default::default()
    };
    fill(&mut request);
    let op_id = request.op_id.clone();
    request.verb = verb as i32;
    // A call that could not start was never sent: a plain error. Once it
    // is sent, a closed connection loses the outcome, not the write.
    let call = client.start(Req::Ax(request)).await?;
    let reply = match call.finish().await {
        Ok(Resp::Ax(reply)) => reply,
        // i18n: CLI diagnostic for the local owner's scripts
        Ok(other) => anyhow::bail!("unexpected AX response: {other:?}"),
        Err(error @ (muster_rpc::Error::Closed | muster_rpc::Error::Io(_))) => {
            // i18n: CLI diagnostic for the local owner's scripts
            eprintln!(
                "the outcome of operation {op_id} was lost ({error}); it may have been done, take a snapshot to see"
            );
            std::process::exit(LOST);
        }
        Err(error) => return Err(error.into()),
    };
    Ok(outcome(reply.outcome, &op_id))
}

/// A write's outcome. A reply without one, or with a status this build
/// does not know, reads as unknown: it may have been done.
fn outcome(outcome: Option<v1::AxOutcome>, op_id: &str) -> Value {
    let Some(outcome) = outcome else {
        return json!({
            "status": "unknown",
            "op_id": op_id,
            // i18n: CLI diagnostic for the local owner's scripts
            "message": "musterd sent no outcome; it may have been done, take a snapshot to see",
            "took_foreground": false,
            "value": "",
            "value_read": false,
            "repeated": false,
        });
    };
    let status = match Status::try_from(outcome.status) {
        Ok(Status::Applied) => "applied",
        Ok(Status::Rejected) => "rejected",
        Ok(Status::Unknown) | Err(_) => "unknown",
    };
    json!({
        "status": status,
        "op_id": outcome.op_id,
        "message": outcome.message,
        "took_foreground": outcome.took_foreground,
        "value": outcome.value,
        "value_read": outcome.value_read,
        "repeated": outcome.repeated,
    })
}

async fn settings(
    client: &Client,
    action: Action,
    mut request: v1::AxAgentRequest,
) -> anyhow::Result<v1::AxAgentStatus> {
    request.action = action as i32;
    match client.call(Req::AxAgent(request)).await? {
        Resp::AxAgent(status) => Ok(status),
        // i18n: CLI diagnostic for the local owner's scripts
        other => anyhow::bail!("unexpected AX agent response: {other:?}"),
    }
}

/// One secret from stdin, trimmed: never from argv, where other processes
/// can read it.
fn stdin_line(limit: u64) -> anyhow::Result<String> {
    let mut text = String::new();
    std::io::stdin().take(limit + 1).read_to_string(&mut text)?;
    // i18n: CLI diagnostic for the local owner's scripts
    anyhow::ensure!(text.len() as u64 <= limit, "stdin is too long");
    Ok(text.trim().to_owned())
}

fn app(app: &v1::AxApp) -> Value {
    json!({
        "pid": app.pid,
        "bundle_id": app.bundle_id,
        "name": app.name,
        "frontmost": app.frontmost,
        "allowed": app.allowed,
        "refused": app.refused,
    })
}

fn snapshot(snapshot: &v1::AxSnapshot) -> Value {
    json!({
        "pid": snapshot.pid,
        "bundle_id": snapshot.bundle_id,
        "capture": snapshot.capture,
        "window": snapshot.window,
        "complete": snapshot.complete,
        "nodes": snapshot.nodes.iter().map(|node| json!({
            "ref": node.r#ref,
            "depth": node.depth,
            "role": node.role,
            "subrole": node.subrole,
            "title": node.title,
            "description": node.description,
            "value": node.value,
            "identifier": node.identifier,
            "placeholder": node.placeholder,
            "enabled": node.enabled,
            "focused": node.focused,
            "selected": node.selected,
            "actions": node.actions,
            "secure": node.secure,
            "value_settable": node.value_settable,
        })).collect::<Vec<_>>(),
    })
}

fn status(status: &v1::AxAgentStatus) -> Value {
    use v1::ax_agent_status::Settings;
    // Unreadable settings come with empty fields, which are not the
    // defaults; "message" says why.
    let settings = match Settings::try_from(status.settings) {
        Ok(Settings::Readable) => "readable",
        Ok(Settings::StoreFailed) => "store_failed",
        Ok(Settings::UnknownForm) => "unknown_form",
        Err(_) => "unknown",
    };
    json!({
        "supported": status.supported,
        "base_url": status.base_url,
        "model": status.model,
        "auth": status.auth,
        "key_stored": status.key_stored,
        "apps": status.apps,
        "allowlist_enabled": status.allowlist_enabled,
        "message": status.message,
        "settings": settings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser, Debug)]
    struct Cli {
        #[command(subcommand)]
        command: AxCommand,
    }

    fn parse(args: &[&str]) -> AxCommand {
        Cli::try_parse_from(std::iter::once("ax").chain(args.iter().copied()))
            .unwrap_or_else(|e| panic!("{args:?}: {e}"))
            .command
    }

    fn keys(value: &Value) -> Vec<&str> {
        let mut keys: Vec<&str> = value
            .as_object()
            .expect("an object")
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        keys
    }

    // The argv the addon's muster.py builds.
    #[test]
    fn the_addon_argv_parses() {
        let AxCommand::Press { reference, write } = parse(&[
            "press",
            "c3.12",
            "--app",
            "com.example.notes",
            "--op",
            "op-1",
        ]) else {
            panic!("not press")
        };
        assert_eq!(reference, "c3.12");
        assert_eq!(write.app, "com.example.notes");
        assert_eq!(write.op, "op-1");

        let AxCommand::Key {
            reference,
            key,
            write,
        } = parse(&[
            "key",
            "c3.12",
            "return",
            "--app",
            "com.example.notes",
            "--op",
            "op-2",
        ])
        else {
            panic!("not key")
        };
        assert_eq!((reference.as_str(), key.as_str()), ("c3.12", "return"));
        assert_eq!(write.op, "op-2");

        let AxCommand::SetValue { text, write, .. } = parse(&[
            "set-value",
            "c3.4",
            "--app",
            "com.example.notes",
            "--op",
            "op-3",
        ]) else {
            panic!("not set-value")
        };
        assert_eq!(text, None, "the text comes from stdin");
        assert_eq!(write.app, "com.example.notes");

        assert!(matches!(
            parse(&[
                "focus",
                "c3.4",
                "--app",
                "com.example.notes",
                "--op",
                "op-4"
            ]),
            AxCommand::Focus { .. }
        ));
        let AxCommand::Snapshot { app, max_nodes } =
            parse(&["snapshot", "com.example.notes", "--max-nodes", "4000"])
        else {
            panic!("not snapshot")
        };
        assert_eq!((app.as_str(), max_nodes), ("com.example.notes", 4000));
        assert!(matches!(
            parse(&["snapshot", "com.example.notes"]),
            AxCommand::Snapshot { max_nodes: 0, .. }
        ));
        assert!(matches!(parse(&["apps"]), AxCommand::Apps));
        assert!(matches!(parse(&["session"]), AxCommand::Session));
        assert!(matches!(parse(&["end-session"]), AxCommand::EndSession));
    }

    #[test]
    fn config_carries_only_the_flags_given() {
        let AxCommand::Config {
            base_url,
            model,
            auth,
            key_stdin,
        } = parse(&["config", "--model", "m"])
        else {
            panic!("not config")
        };
        assert_eq!(model.as_deref(), Some("m"));
        assert_eq!((base_url, auth, key_stdin), (None, None, false));
        // An empty model is a value: the Agent SDK's default.
        assert!(matches!(
            parse(&["config", "--model", ""]),
            AxCommand::Config { model: Some(m), .. } if m.is_empty()
        ));
        assert!(Cli::try_parse_from(["ax", "allow"]).is_err());
        assert!(Cli::try_parse_from(["ax", "press"]).is_err());
    }

    #[test]
    fn a_missing_or_unknown_status_reads_as_unknown() {
        let missing = outcome(None, "op-1");
        assert_eq!(missing["status"], "unknown");
        assert_eq!(missing["op_id"], "op-1");
        assert!(!missing["message"].as_str().unwrap().is_empty());

        let unset = outcome(Some(v1::AxOutcome::default()), "op-1");
        assert_eq!(unset["status"], "unknown", "the zero value is never done");

        let future = outcome(
            Some(v1::AxOutcome {
                status: 99,
                ..Default::default()
            }),
            "op-1",
        );
        assert_eq!(future["status"], "unknown");

        for (status, shown) in [
            (Status::Applied, "applied"),
            (Status::Rejected, "rejected"),
            (Status::Unknown, "unknown"),
        ] {
            let reply = outcome(
                Some(v1::AxOutcome {
                    status: status as i32,
                    op_id: "op-2".into(),
                    ..Default::default()
                }),
                "op-1",
            );
            assert_eq!(reply["status"], shown);
            assert_eq!(reply["op_id"], "op-2", "the recorded op id");
        }
        assert_eq!(keys(&missing), keys(&unset));
    }

    // The keys the addon's muster.py reads.
    #[test]
    fn the_json_has_the_keys_the_addon_reads() {
        assert_eq!(
            keys(&outcome(None, "op")),
            [
                "message",
                "op_id",
                "repeated",
                "status",
                "took_foreground",
                "value",
                "value_read"
            ]
        );
        assert_eq!(
            keys(&app(&v1::AxApp::default())),
            [
                "allowed",
                "bundle_id",
                "frontmost",
                "name",
                "pid",
                "refused"
            ]
        );
        let shot = snapshot(&v1::AxSnapshot {
            nodes: vec![v1::AxNode::default()],
            ..Default::default()
        });
        assert_eq!(
            keys(&shot),
            ["bundle_id", "capture", "complete", "nodes", "pid", "window"]
        );
        assert_eq!(
            keys(&shot["nodes"][0]),
            [
                "actions",
                "depth",
                "description",
                "enabled",
                "focused",
                "identifier",
                "placeholder",
                "ref",
                "role",
                "secure",
                "selected",
                "subrole",
                "title",
                "value",
                "value_settable"
            ]
        );
        for mode in [None, Some(false), Some(true)] {
            let settings = status(&v1::AxAgentStatus {
                allowlist_enabled: mode,
                ..Default::default()
            });
            assert_eq!(settings["allowlist_enabled"], json!(mode));
        }
        assert_eq!(
            keys(&status(&v1::AxAgentStatus::default())),
            [
                "allowlist_enabled",
                "apps",
                "auth",
                "base_url",
                "key_stored",
                "message",
                "model",
                "settings",
                "supported"
            ]
        );
    }
}
