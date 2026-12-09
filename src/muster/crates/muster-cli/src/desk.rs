//! `muster desk`: the desk's acceptance commands (ADR 0428). Every one is
//! the local owner's `DeskRequest`; none reaches another device.

use std::collections::BTreeMap;
use std::path::PathBuf;

use clap::{Subcommand, ValueEnum};
use muster_proto::v1::{self, desk_request::Op, request::Req, response::Resp};
use muster_rpc::Client;

#[derive(Subcommand, Debug)]
pub(crate) enum DeskCommand {
    /// The desk: mode, members, invites, layout
    Status {
        /// Print the whole DeskStatus, diagnostics included, as JSON
        #[arg(long)]
        json: bool,
        /// After printing, start a new diagnostics window
        #[arg(long, requires = "json")]
        reset: bool,
    },
    /// Add a Mac to this Mac's desk and send it an invite
    Add {
        device: String,
        #[command(flatten)]
        rights: Rights,
    },
    /// Accept a Mac's invite: it alone gets the rights given here
    Allow {
        device: String,
        #[command(flatten)]
        rights: Rights,
    },
    /// Decline a Mac's invite
    Decline { device: String },
    /// Remove a Mac from this Mac's desk
    Remove { device: String },
    /// Change what an added Mac may do on this Mac
    Rights {
        device: String,
        #[arg(long)]
        input: Option<Switch>,
        #[arg(long)]
        clipboard: Option<Switch>,
        #[arg(long)]
        displays: Option<Switch>,
    },
    /// Take this Mac back from the Mac using it; sharing stays on
    Release,
    /// Run the desk again after a release chord stopped it
    Resume,
    /// Turn "Share keyboard and mouse on this Mac" on or off
    Sharing { switch: Switch },
    /// Set this Mac's desk options
    Options {
        #[arg(long)]
        follow_locks: Option<Switch>,
        #[arg(long)]
        relay: Option<Switch>,
        /// Send this Mac's clipboard to shared Macs that let it in
        #[arg(long)]
        send_clipboard: Option<Switch>,
    },
    /// Print the layout as JSON, or apply one from a JSON file (- for stdin)
    Layout {
        #[arg(long)]
        apply: Option<PathBuf>,
        /// Apply even if the layout changed since the file was printed
        #[arg(long, requires = "apply")]
        force: bool,
    },
}

#[derive(clap::Args, Debug)]
pub(crate) struct Rights {
    /// Do not let it use this Mac's keyboard and mouse
    #[arg(long)]
    no_input: bool,
    /// Let it share the clipboard with this Mac
    #[arg(long)]
    clipboard: bool,
    /// Let it dim and restore this Mac's displays
    #[arg(long)]
    displays: bool,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub(crate) enum Switch {
    On,
    Off,
}

impl Switch {
    fn on(self) -> bool {
        matches!(self, Switch::On)
    }
}

async fn call(client: &Client, op: Op) -> anyhow::Result<v1::DeskStatus> {
    match client
        .call(Req::Desk(v1::DeskRequest { op: Some(op) }))
        .await?
    {
        Resp::Desk(status) => Ok(status),
        other => anyhow::bail!("unexpected desk response: {other:?}"),
    }
}

/// `set_options` with only the switches given; the others keep their value.
fn options(
    follow_locks: Option<Switch>,
    relay: Option<Switch>,
    send_clipboard: Option<Switch>,
) -> v1::DeskOptions {
    v1::DeskOptions {
        follow_desk_locks: follow_locks.map(Switch::on),
        allow_relay: relay.map(Switch::on),
        send_clipboard: send_clipboard.map(Switch::on),
    }
}

fn grant(device_id: String, rights: &Rights) -> v1::DeskGrant {
    v1::DeskGrant {
        device_id,
        input: !rights.no_input,
        clipboard: rights.clipboard,
        displays: rights.displays,
    }
}

pub(crate) async fn run(client: &Client, command: DeskCommand) -> anyhow::Result<()> {
    let status = match command {
        DeskCommand::Status { json, reset } => {
            let status = call(client, Op::Watch(false)).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&status)?);
                if reset {
                    call(client, Op::ResetDiagnostics(true)).await?;
                    eprintln!("diagnostics reset");
                }
                return Ok(());
            }
            status
        }
        DeskCommand::Add { device, rights } => {
            let id = crate::resolve_device(client, &device).await?;
            call(client, Op::AddMember(grant(id, &rights))).await?
        }
        DeskCommand::Allow { device, rights } => {
            let id = crate::resolve_device(client, &device).await?;
            call(client, Op::AcceptInvite(grant(id, &rights))).await?
        }
        DeskCommand::Decline { device } => {
            let id = crate::resolve_device(client, &device).await?;
            call(client, Op::DeclineInvite(id)).await?
        }
        DeskCommand::Remove { device } => {
            let id = crate::resolve_device(client, &device).await?;
            call(client, Op::RemoveMember(id)).await?
        }
        DeskCommand::Rights {
            device,
            input,
            clipboard,
            displays,
        } => {
            let id = crate::resolve_device(client, &device).await?;
            let current = call(client, Op::Watch(false)).await?;
            let mut entry = current
                .policy
                .unwrap_or_default()
                .grants
                .into_iter()
                .find(|g| g.device_id == id)
                .ok_or_else(|| anyhow::anyhow!("this Mac has not added {device}"))?;
            if let Some(input) = input {
                entry.input = input.on();
            }
            if let Some(clipboard) = clipboard {
                entry.clipboard = clipboard.on();
            }
            if let Some(displays) = displays {
                entry.displays = displays.on();
            }
            call(client, Op::SetRights(entry)).await?
        }
        DeskCommand::Release => call(client, Op::Release(true)).await?,
        DeskCommand::Resume => call(client, Op::Resume(true)).await?,
        DeskCommand::Sharing { switch } => call(client, Op::SetEnabled(switch.on())).await?,
        DeskCommand::Options {
            follow_locks,
            relay,
            send_clipboard,
        } => {
            call(
                client,
                Op::SetOptions(options(follow_locks, relay, send_clipboard)),
            )
            .await?
        }
        DeskCommand::Layout { apply: None, .. } => {
            let status = call(client, Op::Watch(false)).await?;
            let doc = status.doc.unwrap_or_default();
            let layout = v1::DeskLayoutApply {
                tiles: doc.tiles,
                base: doc.layout,
                force: false,
            };
            println!("{}", serde_json::to_string_pretty(&layout)?);
            return Ok(());
        }
        DeskCommand::Layout {
            apply: Some(path),
            force,
        } => {
            let text = if path.as_os_str() == "-" {
                std::io::read_to_string(std::io::stdin())?
            } else {
                std::fs::read_to_string(&path)?
            };
            let mut layout: v1::DeskLayoutApply = serde_json::from_str(&text)?;
            layout.force |= force;
            call(client, Op::ApplyLayout(layout)).await?
        }
    };
    print_status(client, &status).await;
    Ok(())
}

/// Member names by device id, for the text output.
async fn names(client: &Client) -> BTreeMap<String, String> {
    match client
        .call(Req::NetworkStatus(v1::NetworkStatusRequest {}))
        .await
    {
        Ok(Resp::NetworkStatus(status)) => status
            .members
            .into_iter()
            .map(|m| (m.device_id, m.name))
            .collect(),
        _ => BTreeMap::new(),
    }
}

fn mode(code: i32) -> String {
    v1::DeskMode::try_from(code).map_or_else(
        |_| format!("mode {code}"),
        |m| {
            m.as_str_name()
                .trim_start_matches("DESK_MODE_")
                .to_ascii_lowercase()
                .replace('_', " ")
        },
    )
}

fn reasons(codes: &[i32]) -> String {
    let names: Vec<String> = codes
        .iter()
        .map(|code| {
            v1::DeskReason::try_from(*code).map_or_else(
                |_| format!("reason {code}"),
                |r| {
                    r.as_str_name()
                        .trim_start_matches("DESK_REASON_")
                        .to_ascii_lowercase()
                },
            )
        })
        .collect();
    names.join(", ")
}

async fn print_status(client: &Client, status: &v1::DeskStatus) {
    let names = names(client).await;
    let name = |id: &str| {
        names
            .get(id)
            .cloned()
            .unwrap_or_else(|| id.chars().take(12).collect())
    };
    let policy = status.policy.clone().unwrap_or_default();
    println!(
        "desk: {}{}",
        mode(status.mode),
        if status.reasons.is_empty() {
            String::new()
        } else {
            format!(" ({})", reasons(&status.reasons))
        }
    );
    println!(
        "sharing: {}  follow desk locks: {}  relay: {}  send clipboard: {}{}",
        if policy.enabled { "on" } else { "off" },
        policy.follow_desk_locks,
        policy.allow_relay,
        policy.send_clipboard,
        if policy.stopped_reason.is_empty() {
            String::new()
        } else {
            format!("  stopped: {}", policy.stopped_reason)
        }
    );
    for grant in &policy.grants {
        let peer = status.peers.iter().find(|p| p.device_id == grant.device_id);
        println!(
            "  {}: input {} clipboard {} displays {}{}",
            name(&grant.device_id),
            grant.input,
            grant.clipboard,
            grant.displays,
            peer.map_or(String::new(), |p| format!(
                "; linked out {} in {}{}",
                p.linked_out,
                p.linked_in,
                if p.rtt_us > 0 {
                    format!(", rtt {} us", p.rtt_us)
                } else {
                    String::new()
                }
            ))
        );
    }
    for invite in &status.invites {
        println!(
            "  invite from {} (expires at unix ms {})",
            name(&invite.device_id),
            invite.expires_unix_ms
        );
    }
    if let Some(doc) = &status.doc {
        let run = doc.run.clone().unwrap_or_default();
        println!(
            "layout: revision {}, {} displays{}; run {}",
            doc.layout.as_ref().map_or(0, |l| l.lamport),
            doc.tiles.len(),
            if doc.offline.is_empty() {
                String::new()
            } else {
                format!(", {} offline", doc.offline.len())
            },
            if run.active { "active" } else { "stopped" }
        );
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;
    use crate::{Args, Command};

    fn desk(argv: &[&str]) -> Result<DeskCommand, clap::Error> {
        let argv = ["muster", "desk"].iter().chain(argv).copied();
        match Args::try_parse_from(argv)?.command {
            Command::Desk { command } => Ok(command),
            _ => unreachable!(),
        }
    }

    #[test]
    fn desk_commands_parse_and_reset_needs_json() {
        assert!(matches!(
            desk(&["status", "--json", "--reset"]).unwrap(),
            DeskCommand::Status {
                json: true,
                reset: true
            }
        ));
        assert!(desk(&["status", "--reset"]).is_err());
        let DeskCommand::Add { device, rights } = desk(&["add", "Mac-B", "--clipboard"]).unwrap()
        else {
            unreachable!()
        };
        let grant = grant(device, &rights);
        assert!(grant.input && grant.clipboard && !grant.displays);
        assert!(matches!(
            desk(&["rights", "Mac-B", "--input", "off"]).unwrap(),
            DeskCommand::Rights {
                input: Some(Switch::Off),
                clipboard: None,
                displays: None,
                ..
            }
        ));
        assert!(desk(&["layout", "--force"]).is_err());
        for verb in ["release", "resume"] {
            desk(&[verb]).unwrap();
        }
    }

    /// What `muster desk layout` prints, `--apply` reads back unchanged.
    /// `options --send-clipboard` sets the sender's switch alone (ADR 0431).
    #[test]
    fn desk_options_send_clipboard_alone() {
        let DeskCommand::Options {
            follow_locks,
            relay,
            send_clipboard,
        } = desk(&["options", "--send-clipboard", "on"]).unwrap()
        else {
            unreachable!()
        };
        assert_eq!(
            options(follow_locks, relay, send_clipboard),
            v1::DeskOptions {
                follow_desk_locks: None,
                allow_relay: None,
                send_clipboard: Some(true),
            }
        );
        assert!(desk(&["options", "--send-clipboard", "maybe"]).is_err());
    }

    #[test]
    fn printed_layout_applies_as_is() {
        let layout = v1::DeskLayoutApply {
            tiles: vec![v1::DeskTile {
                device_id: "ab".repeat(32),
                uuid: "Mac-B-display".into(),
                frame: Some(v1::DeskRect {
                    x: 1000.0,
                    y: 0.0,
                    width: 1000.0,
                    height: 700.0,
                }),
                local: None,
            }],
            base: Some(v1::DeskStamp {
                lamport: 7,
                author: "cd".repeat(32),
            }),
            force: false,
        };
        let text = serde_json::to_string_pretty(&layout).unwrap();
        let read: v1::DeskLayoutApply = serde_json::from_str(&text).unwrap();
        assert_eq!(read, layout);
    }
}
