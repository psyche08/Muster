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

fn availability(code: i32) -> Option<String> {
    match v1::DeskAvailability::try_from(code) {
        Ok(v1::DeskAvailability::Unknown) => None,
        Ok(known) => Some(
            known
                .as_str_name()
                .trim_start_matches("DESK_AVAILABILITY_")
                .to_ascii_lowercase()
                .replace('_', " "),
        ),
        Err(_) => Some(format!("availability {code}")),
    }
}

/// One of this Mac's entries: what it lets `name` do here, then this
/// Mac's links with it and what its last `Status` to this Mac said. While
/// that `Status` shows `name` would admit this Mac but for its grant (the
/// capture wall), a second line says this Mac waits for it (ADR 0449). A
/// paused Mac reports no right whatever it granted, so for one the line
/// names both things that may be missing.
fn entry_lines(
    name: &str,
    grant: &v1::DeskGrant,
    peer: Option<&v1::DeskPeerStatus>,
) -> Vec<String> {
    let mut first = format!(
        "  {name}: input {} clipboard {} displays {}",
        grant.input, grant.clipboard, grant.displays
    );
    let Some(peer) = peer else {
        return vec![first];
    };
    first.push_str(&format!(
        "; linked out {} in {}",
        peer.linked_out, peer.linked_in
    ));
    if let Some(availability) = availability(peer.availability) {
        first.push_str(&format!(", {availability}"));
        if !peer.reasons.is_empty() {
            first.push_str(&format!(" ({})", reasons(&peer.reasons)));
        }
    }
    if peer.rtt_us > 0 {
        first.push_str(&format!(", rtt {} us", peer.rtt_us));
    }
    let input = peer.rights_for_you.as_ref().is_some_and(|r| r.input);
    let paused = peer.availability == v1::DeskAvailability::Unavailable as i32
        && peer.reasons.contains(&(v1::DeskReason::Paused as i32));
    let waiting = if input {
        None
    } else if peer.availability == v1::DeskAvailability::Available as i32 {
        Some(format!("    waiting for {name} to allow this Mac"))
    } else if paused {
        Some(format!(
            "    waiting for {name} to turn sharing on and, if it has not, to allow this Mac"
        ))
    } else {
        None
    };
    std::iter::once(first).chain(waiting).collect()
}

/// The `stopped_reason` of musterd's Flowbar guard (ADR 0429).
const FLOWBAR_STOPPED: &str = "flowbar";

/// The first line: the mode and its reasons. With no desk service the
/// policy still reads, on by default, and nothing runs (ADR 0450).
fn mode_line(status: &v1::DeskStatus) -> String {
    if status.mode == v1::DeskMode::Off as i32 {
        return format!(
            "desk: {} (no desk service on this device)",
            mode(status.mode)
        );
    }
    format!(
        "desk: {}{}",
        mode(status.mode),
        if status.reasons.is_empty() {
            String::new()
        } else {
            format!(" ({})", reasons(&status.reasons))
        }
    )
}

/// "Share keyboard and mouse on this Mac" (ADR 0450): on by default or by
/// the owner's choice; off by the owner's choice; held off while Flowbar's
/// Universal Control is connected, which ends by itself; or stopped by
/// itself until the owner turns it on.
fn sharing(policy: &v1::DeskPolicy) -> String {
    let reason = policy.stopped_reason.as_str();
    match (policy.enabled, policy.enabled_by_default) {
        (true, true) => "on (default)".into(),
        (true, false) => "on".into(),
        (false, _) if reason.is_empty() => "off".into(),
        (false, true) if reason == FLOWBAR_STOPPED => "off (flowbar connected)".into(),
        (false, _) => format!("off (stopped: {reason})"),
    }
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
    println!("{}", mode_line(status));
    println!(
        "sharing: {}  follow desk locks: {}  relay: {}  send clipboard: {}",
        sharing(&policy),
        policy.follow_desk_locks,
        policy.allow_relay,
        policy.send_clipboard,
    );
    for grant in &policy.grants {
        let peer = status.peers.iter().find(|p| p.device_id == grant.device_id);
        for line in entry_lines(&name(&grant.device_id), grant, peer) {
            println!("{line}");
        }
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

    fn peer(
        availability: v1::DeskAvailability,
        reasons: &[v1::DeskReason],
        input: bool,
    ) -> v1::DeskPeerStatus {
        v1::DeskPeerStatus {
            device_id: "ab".repeat(32),
            entry: true,
            linked_out: true,
            linked_in: false,
            availability: availability as i32,
            reasons: reasons.iter().map(|r| *r as i32).collect(),
            rights_for_you: Some(v1::DeskRights {
                input,
                ..v1::DeskRights::default()
            }),
            rtt_us: 1_234,
            ..v1::DeskPeerStatus::default()
        }
    }

    /// Before Mac-B allows this Mac, its entry says this Mac waits for it,
    /// with Mac-B's availability and reasons; once allowed, it does not
    /// (ADR 0449). A paused Mac-B reports no right whether or not it
    /// allowed this Mac, so its line names both.
    #[test]
    fn entry_waits_for_the_peer_to_allow() {
        use v1::{DeskAvailability as A, DeskReason as R};
        let grant = v1::DeskGrant {
            device_id: "ab".repeat(32),
            input: true,
            clipboard: false,
            displays: false,
        };
        assert_eq!(
            entry_lines("Mac-B", &grant, Some(&peer(A::Available, &[], false))),
            [
                "  Mac-B: input true clipboard false displays false; linked out true in false, available, rtt 1234 us",
                "    waiting for Mac-B to allow this Mac",
            ]
        );
        assert_eq!(
            entry_lines("Mac-B", &grant, Some(&peer(A::Available, &[], true))),
            [
                "  Mac-B: input true clipboard false displays false; linked out true in false, available, rtt 1234 us"
            ]
        );
        assert_eq!(
            entry_lines(
                "Mac-B",
                &grant,
                Some(&peer(A::Unavailable, &[R::Paused], false))
            ),
            [
                "  Mac-B: input true clipboard false displays false; linked out true in false, unavailable (paused), rtt 1234 us",
                "    waiting for Mac-B to turn sharing on and, if it has not, to allow this Mac",
            ]
        );
        // A locked Mac-B lets the pointer in only, whatever it granted.
        assert_eq!(
            entry_lines(
                "Mac-B",
                &grant,
                Some(&peer(A::PointerOnly, &[R::Locked], false))
            )
            .len(),
            1
        );
        // Asleep: offline, nothing to wait for from its owner.
        assert_eq!(
            entry_lines(
                "Mac-B",
                &grant,
                Some(&peer(A::Unavailable, &[R::Asleep], false))
            )
            .len(),
            1
        );
        assert_eq!(
            entry_lines("Mac-B", &grant, None),
            ["  Mac-B: input true clipboard false displays false"]
        );
    }

    /// The sharing line of `muster desk status` (ADR 0450): on by default
    /// with no command run, the owner's on and off, Flowbar's hold of the
    /// default, and a stop that came by itself; with no desk service the
    /// first line says so.
    #[test]
    fn status_prints_sharing_and_no_service() {
        let policy = |enabled: bool, by_default: bool, reason: &str| v1::DeskPolicy {
            enabled,
            enabled_by_default: by_default,
            stopped_reason: reason.into(),
            ..v1::DeskPolicy::default()
        };
        assert_eq!(sharing(&policy(true, true, "")), "on (default)");
        assert_eq!(sharing(&policy(true, false, "")), "on");
        assert_eq!(sharing(&policy(false, false, "")), "off");
        assert_eq!(
            sharing(&policy(false, true, "flowbar")),
            "off (flowbar connected)"
        );
        assert_eq!(
            sharing(&policy(false, false, "flowbar")),
            "off (stopped: flowbar)"
        );
        assert_eq!(
            sharing(&policy(false, true, "interrupted")),
            "off (stopped: interrupted)"
        );

        let off = v1::DeskStatus {
            mode: v1::DeskMode::Off as i32,
            policy: Some(policy(true, true, "")),
            ..v1::DeskStatus::default()
        };
        assert_eq!(
            mode_line(&off),
            "desk: off (no desk service on this device)"
        );
        let paused = v1::DeskStatus {
            mode: v1::DeskMode::Paused as i32,
            reasons: vec![v1::DeskReason::Paused as i32],
            ..v1::DeskStatus::default()
        };
        assert_eq!(mode_line(&paused), "desk: paused (paused)");
    }

    /// What `muster desk layout` prints, `--apply` reads back unchanged.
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
