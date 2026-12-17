//! `muster ax`: the AX agent's background commands and settings (ADR 0534).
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
    /// Delete the saved API key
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
    println!("{out}");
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
    let outcome = reply.outcome.unwrap_or_default();
    let status = match Status::try_from(outcome.status) {
        Ok(Status::Applied) => "applied",
        Ok(Status::Rejected) => "rejected",
        _ => "unknown",
    };
    Ok(json!({
        "status": status,
        "op_id": outcome.op_id,
        "message": outcome.message,
        "took_foreground": outcome.took_foreground,
        "value": outcome.value,
        "value_read": outcome.value_read,
        "repeated": outcome.repeated,
    }))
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
    json!({
        "supported": status.supported,
        "base_url": status.base_url,
        "model": status.model,
        "auth": status.auth,
        "key_stored": status.key_stored,
        "apps": status.apps,
        "message": status.message,
    })
}
