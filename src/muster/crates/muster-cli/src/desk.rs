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
        /// Which interface the desk uses: auto (Thunderbolt when both Macs
        /// have it), thunderbolt, wifi, ethernet, peerlink (or vnet), or a
        /// BSD name such as bridge0. Any write forgets what was learned
        #[arg(long, value_name = "INTERFACE")]
        interface: Option<String>,
    },
    /// Place a Mac beside another, keeping its own arrangement of displays
    Place {
        /// The Mac to move: a name, fingerprint or device id prefix
        device: String,
        #[command(flatten)]
        beside: Beside,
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

/// Where `muster desk place` puts a Mac: exactly one side of another Mac
/// (ADR 0451).
#[derive(clap::Args, Debug)]
#[group(required = true, multiple = false)]
pub(crate) struct Beside {
    /// Put it right of MAC
    #[arg(long, value_name = "MAC")]
    right_of: Option<String>,
    /// Put it left of MAC
    #[arg(long, value_name = "MAC")]
    left_of: Option<String>,
    /// Put it above MAC
    #[arg(long, value_name = "MAC")]
    above: Option<String>,
    /// Put it below MAC
    #[arg(long, value_name = "MAC")]
    below: Option<String>,
}

impl Beside {
    /// The side and the Mac named.
    fn side(&self) -> Option<(v1::DeskSide, &str)> {
        [
            (v1::DeskSide::Right, &self.right_of),
            (v1::DeskSide::Left, &self.left_of),
            (v1::DeskSide::Above, &self.above),
            (v1::DeskSide::Below, &self.below),
        ]
        .into_iter()
        .find_map(|(side, of)| of.as_deref().map(|of| (side, of)))
    }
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

/// `set_options` with only the options given; the others keep their value.
/// musterd checks the interface (ADR 0452).
fn options(
    follow_locks: Option<Switch>,
    relay: Option<Switch>,
    send_clipboard: Option<Switch>,
    interface: Option<String>,
) -> v1::DeskOptions {
    v1::DeskOptions {
        follow_desk_locks: follow_locks.map(Switch::on),
        allow_relay: relay.map(Switch::on),
        send_clipboard: send_clipboard.map(Switch::on),
        interface,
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
            interface,
        } => {
            call(
                client,
                Op::SetOptions(options(follow_locks, relay, send_clipboard, interface)),
            )
            .await?
        }
        DeskCommand::Place { device, beside } => {
            let (side, of) = beside.side().ok_or_else(|| {
                anyhow::anyhow!("say where: --right-of, --left-of, --above or --below")
            })?;
            let device_id = crate::resolve_device(client, &device).await?;
            let of = crate::resolve_device(client, of).await?;
            call(
                client,
                Op::Place(v1::DeskPlace {
                    device_id,
                    side: side as i32,
                    of,
                }),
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

/// Member names by device id, for the text output, and this Mac's id
/// (empty if the network status is not available).
async fn names(client: &Client) -> (BTreeMap<String, String>, String) {
    match client
        .call(Req::NetworkStatus(v1::NetworkStatusRequest {}))
        .await
    {
        Ok(Resp::NetworkStatus(status)) => (
            status
                .members
                .into_iter()
                .map(|m| (m.device_id, m.name))
                .collect(),
            status.self_id,
        ),
        _ => (BTreeMap::new(), String::new()),
    }
}

/// The layout as the owner reads it (ADR 0451): every display's rectangle
/// in this Mac's coordinates, measured from this Mac's display at its
/// native origin (its main display), as macOS's Displays settings show this
/// Mac's own. Each display is labelled built-in or external with the start
/// of its UUID; this Mac's come first, then the others by name. Without a
/// display of this Mac at its native origin on the layout, desk coordinates
/// are shown as they are.
fn layout_lines(doc: &v1::DeskDocSummary, me: &str, name: impl Fn(&str) -> String) -> Vec<String> {
    let at_origin = |t: &&v1::DeskTile| {
        t.device_id == me && t.local.as_ref().is_some_and(|l| l.x == 0.0 && l.y == 0.0)
    };
    let origin = doc
        .tiles
        .iter()
        .find(at_origin)
        .and_then(|t| t.frame.as_ref())
        .map(|f| (f.x, f.y));
    let mut tiles: Vec<(bool, String, &v1::DeskTile)> = doc
        .tiles
        .iter()
        .map(|t| (t.device_id != me, name(&t.device_id), t))
        .collect();
    tiles.sort_by(|a, b| {
        let at = |t: &v1::DeskTile| t.frame.as_ref().map_or((0.0, 0.0), |f| (f.y, f.x));
        (a.0, &a.1)
            .cmp(&(b.0, &b.1))
            .then(at(a.2).0.total_cmp(&at(b.2).0))
            .then(at(a.2).1.total_cmp(&at(b.2).1))
    });
    let (dx, dy) = origin.unwrap_or((0.0, 0.0));
    let header = if origin.is_some() {
        "layout in this Mac's coordinates:"
    } else {
        "layout in desk coordinates:"
    };
    std::iter::once(header.to_owned())
        .chain(tiles.into_iter().filter_map(|(_, name, t)| {
            let f = t.frame.as_ref()?;
            let kind = if t.built_in { "built-in" } else { "external" };
            let uuid: String = t.uuid.chars().take(8).collect();
            Some(format!(
                "  {name} {kind} {uuid}: {}, {}, {}x{}",
                number(f.x - dx),
                number(f.y - dy),
                number(f.width),
                number(f.height)
            ))
        }))
        .collect()
}

/// A coordinate as the owner reads it: no "-0", no ".0".
fn number(value: f64) -> String {
    let value = if value == 0.0 { 0.0 } else { value };
    format!("{value}")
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

/// A `DeskLaneState` or `DeskInterfaceKind` name as the owner reads it.
fn lane_state(code: i32) -> String {
    v1::DeskLaneState::try_from(code).map_or_else(
        |_| format!("state {code}"),
        |state| {
            state
                .as_str_name()
                .trim_start_matches("DESK_LANE_STATE_")
                .to_ascii_lowercase()
                .replace('_', " ")
        },
    )
}

fn interface_kind(code: i32) -> String {
    v1::DeskInterfaceKind::try_from(code).map_or_else(
        |_| format!("kind {code}"),
        |kind| {
            kind.as_str_name()
                .trim_start_matches("DESK_INTERFACE_KIND_")
                .to_ascii_lowercase()
        },
    )
}

/// The PeerLink path as the owner reads it: "direct" or "relay".
fn path(code: i32) -> &'static str {
    match v1::DeskPath::try_from(code) {
        Ok(v1::DeskPath::Direct) => "direct",
        Ok(v1::DeskPath::Relay) => "relay",
        _ => "peerlink",
    }
}

/// The pair's desk lane (ADR 0452), for an entry's second line; nothing for
/// a pair that uses none, so a pair without Thunderbolt reads as before.
/// An `auto` pair that has not learned Thunderbolt and whose Thunderbolt
/// lane is not up says so and names the path it uses instead.
fn lane_line(name: &str, peer: &v1::DeskPeerStatus) -> Option<String> {
    use v1::DeskLaneState as L;
    let lane = peer.lane.as_ref()?;
    let state = L::try_from(lane.state).ok();
    if matches!(state, Some(L::NotUsed | L::Unknown)) && !lane.required {
        return None;
    }
    let waiting = matches!(
        state,
        Some(L::Connecting | L::Down | L::PeerDown | L::Unreachable)
    );
    if lane.binding == "auto" && !lane.required && waiting {
        return Some(format!(
            "    thunderbolt not connected; using {}",
            path(peer.path)
        ));
    }
    let mut line = format!("    lane {}", lane_state(lane.state));
    if !lane.interface.is_empty() {
        line.push_str(&format!(
            " on {} ({})",
            lane.interface,
            interface_kind(lane.kind)
        ));
    }
    if lane.rtt_us > 0 {
        line.push_str(&format!(", rtt {} us", lane.rtt_us));
    }
    line.push_str(&format!("; binding {}", lane.binding));
    if lane.learned {
        line.push_str(", learned");
    }
    if !lane.peer_binding.is_empty() || !lane.peer_interface.is_empty() {
        line.push_str(&format!("; {name}"));
        if !lane.peer_interface.is_empty() {
            line.push_str(&format!(" {}", lane.peer_interface));
        }
        if !lane.peer_binding.is_empty() {
            line.push_str(&format!(" binding {}", lane.peer_binding));
        }
    }
    Some(line)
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
    let lane = lane_line(name, peer);
    let interface_down = if peer
        .reasons
        .contains(&(v1::DeskReason::InterfaceDown as i32))
    {
        interface_hints(name, peer.lane.as_ref())
    } else {
        Vec::new()
    };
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
    std::iter::once(first)
        .chain(lane)
        .chain(interface_down)
        .chain(waiting)
        .collect()
}

/// What an owner can do about a pair bound to a lane that is down (ADR
/// 0452): only an owner can loosen a binding. This Mac's owner, when the
/// strictness is this Mac's (an explicit binding, or a learned pair) or
/// its cause is not shown; the peer's owner, named with its binding, when
/// the peer's binding is explicit, which nothing on this Mac changes.
fn interface_hints(name: &str, lane: Option<&v1::DeskLane>) -> Vec<String> {
    const HERE: &str = "    `muster desk options --interface auto` forgets what was learned; `--interface peerlink` uses PeerLink";
    let explicit = |binding: &str| !matches!(binding, "" | "auto" | "peerlink");
    let Some(lane) = lane else {
        return vec![HERE.to_owned()];
    };
    let here = explicit(lane.binding.as_str()) || lane.learned;
    let there = explicit(lane.peer_binding.as_str());
    let mut hints = Vec::new();
    if here || !there {
        hints.push(HERE.to_owned());
    }
    if there {
        hints.push(format!(
            "    {name} is bound to {}; its owner can choose `--interface auto` or `peerlink` there",
            lane.peer_binding
        ));
    }
    hints
}

/// This Mac's lane interfaces (ADR 0452), one line; nothing without any.
fn interfaces_line(interfaces: &[v1::DeskInterface]) -> Option<String> {
    if interfaces.is_empty() {
        return None;
    }
    let listed: Vec<String> = interfaces
        .iter()
        .map(|i| {
            let mut text = format!(
                "{} {} {}",
                i.name,
                interface_kind(i.kind),
                if i.up { "up" } else { "down" }
            );
            if i.lane_port != 0 {
                text.push_str(&format!(" (lane port {})", i.lane_port));
            }
            text
        })
        .collect();
    Some(format!("interfaces: {}", listed.join(", ")))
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
    let (names, me) = names(client).await;
    let name = |id: &str| {
        names
            .get(id)
            .cloned()
            .unwrap_or_else(|| id.chars().take(12).collect())
    };
    let policy = status.policy.clone().unwrap_or_default();
    println!("{}", mode_line(status));
    println!(
        "sharing: {}  follow desk locks: {}  relay: {}  send clipboard: {}  interface: {}",
        sharing(&policy),
        policy.follow_desk_locks,
        policy.allow_relay,
        policy.send_clipboard,
        if policy.interface.is_empty() {
            "auto"
        } else {
            policy.interface.as_str()
        },
    );
    if let Some(line) = interfaces_line(&status.interfaces) {
        println!("{line}");
    }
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
        for line in layout_lines(doc, &me, name) {
            println!("{line}");
        }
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
            interface,
        } = desk(&["options", "--send-clipboard", "on"]).unwrap()
        else {
            unreachable!()
        };
        assert_eq!(
            options(follow_locks, relay, send_clipboard, interface),
            v1::DeskOptions {
                follow_desk_locks: None,
                allow_relay: None,
                send_clipboard: Some(true),
                interface: None,
            }
        );
        assert!(desk(&["options", "--send-clipboard", "maybe"]).is_err());
    }

    /// `options --interface` passes what was typed; musterd checks it
    /// (ADR 0452).
    #[test]
    fn desk_options_interface_alone() {
        for typed in ["auto", "thunderbolt", "wifi", "peerlink", "vnet", "bridge0"] {
            let DeskCommand::Options {
                follow_locks,
                relay,
                send_clipboard,
                interface,
            } = desk(&["options", "--interface", typed]).unwrap()
            else {
                unreachable!()
            };
            assert_eq!(
                options(follow_locks, relay, send_clipboard, interface),
                v1::DeskOptions {
                    interface: Some(typed.into()),
                    ..v1::DeskOptions::default()
                }
            );
        }
        assert!(desk(&["options", "--interface"]).is_err());
    }

    fn lane(state: v1::DeskLaneState, required: bool) -> v1::DeskLane {
        v1::DeskLane {
            binding: "auto".into(),
            learned: required,
            state: state as i32,
            interface: "bridge0".into(),
            kind: v1::DeskInterfaceKind::Thunderbolt as i32,
            peer_interface: "bridge0".into(),
            peer_binding: "auto".into(),
            required,
            ..v1::DeskLane::default()
        }
    }

    /// An entry's lane line (ADR 0452): none for a pair that uses no lane;
    /// a learned pair's lane up, with its RTT; a learned pair whose lane is
    /// down is unavailable with INTERFACE_DOWN and the hint; an `auto` pair
    /// without a Thunderbolt lane says it uses its PeerLink path.
    #[test]
    fn entry_shows_the_lane() {
        use v1::{DeskAvailability as A, DeskLaneState as L, DeskReason as R};
        let grant = v1::DeskGrant {
            device_id: "ab".repeat(32),
            input: true,
            clipboard: false,
            displays: false,
        };
        let with = |lane: v1::DeskLane, availability: A, reasons: &[R]| v1::DeskPeerStatus {
            lane: Some(lane),
            ..peer(availability, reasons, true)
        };
        let first = "  Mac-B: input true clipboard false displays false; linked out true in false, available, rtt 1234 us";
        assert_eq!(
            entry_lines(
                "Mac-B",
                &grant,
                Some(&with(lane(L::NotUsed, false), A::Available, &[]))
            ),
            [first]
        );
        let up = v1::DeskLane {
            rtt_us: 210,
            ..lane(L::Up, true)
        };
        assert_eq!(
            entry_lines("Mac-B", &grant, Some(&with(up, A::Available, &[]))),
            [
                first,
                "    lane up on bridge0 (thunderbolt), rtt 210 us; binding auto, learned; Mac-B bridge0 binding auto",
            ]
        );
        let down = v1::DeskPeerStatus {
            linked_out: false,
            ..with(lane(L::Down, true), A::Unavailable, &[R::InterfaceDown])
        };
        assert_eq!(
            entry_lines("Mac-B", &grant, Some(&down)),
            [
                "  Mac-B: input true clipboard false displays false; linked out false in false, unavailable (interface_down), rtt 1234 us",
                "    lane down on bridge0 (thunderbolt); binding auto, learned; Mac-B bridge0 binding auto",
                "    `muster desk options --interface auto` forgets what was learned; `--interface peerlink` uses PeerLink",
            ]
        );
        let unplugged = v1::DeskPeerStatus {
            path: v1::DeskPath::Direct as i32,
            ..with(lane(L::Down, false), A::Available, &[])
        };
        assert_eq!(
            entry_lines("Mac-B", &grant, Some(&unplugged)),
            [first, "    thunderbolt not connected; using direct"]
        );
        let explicit = v1::DeskLane {
            binding: "wifi".into(),
            kind: v1::DeskInterfaceKind::Wifi as i32,
            interface: "en0".into(),
            peer_interface: String::new(),
            peer_binding: "peerlink".into(),
            ..lane(L::Unreachable, true)
        };
        assert_eq!(
            lane_line(
                "Mac-B",
                &with(explicit, A::Unavailable, &[R::InterfaceDown])
            ),
            Some(
                "    lane unreachable on en0 (wifi); binding wifi, learned; Mac-B binding peerlink"
                    .into()
            )
        );
    }

    /// The lane line in the states not shown above (ADR 0452): connecting,
    /// peer down and blocked on a learned pair; blocked and unsupported
    /// under `auto`; connecting and peer down under `auto` say the pair
    /// uses its PeerLink path.
    #[test]
    fn lane_line_in_each_other_state() {
        use v1::{DeskAvailability as A, DeskLaneState as L};
        let shown = |lane: v1::DeskLane, path: v1::DeskPath| {
            lane_line(
                "Mac-B",
                &v1::DeskPeerStatus {
                    lane: Some(lane),
                    path: path as i32,
                    ..peer(A::Available, &[], true)
                },
            )
        };
        for (state, text) in [
            (L::Connecting, "connecting"),
            (L::PeerDown, "peer down"),
            (L::Blocked, "blocked"),
        ] {
            assert_eq!(
                shown(lane(state, true), v1::DeskPath::Unknown).as_deref(),
                Some(
                    format!(
                        "    lane {text} on bridge0 (thunderbolt); binding auto, learned; Mac-B bridge0 binding auto"
                    )
                    .as_str()
                )
            );
        }
        assert_eq!(
            shown(lane(L::Blocked, false), v1::DeskPath::Direct).as_deref(),
            Some(
                "    lane blocked on bridge0 (thunderbolt); binding auto; Mac-B bridge0 binding auto"
            )
        );
        let older = v1::DeskLane {
            peer_interface: String::new(),
            peer_binding: String::new(),
            ..lane(L::Unsupported, false)
        };
        assert_eq!(
            shown(older, v1::DeskPath::Direct).as_deref(),
            Some("    lane unsupported on bridge0 (thunderbolt); binding auto")
        );
        for state in [L::Connecting, L::PeerDown] {
            assert_eq!(
                shown(lane(state, false), v1::DeskPath::Relay).as_deref(),
                Some("    thunderbolt not connected; using relay")
            );
        }
    }

    /// The `INTERFACE_DOWN` hint names the owner who can loosen the
    /// binding (ADR 0452): this Mac's for its own explicit binding or a
    /// learned pair, the peer's, with its binding, for the peer's explicit
    /// one, both when both are explicit, and this Mac's when nothing shown
    /// is strict (the peer's gate refused this Mac's link).
    #[test]
    fn interface_down_hint_names_the_binding_to_change() {
        use v1::{DeskAvailability as A, DeskLaneState as L, DeskReason as R};
        let grant = v1::DeskGrant {
            device_id: "ab".repeat(32),
            input: true,
            clipboard: false,
            displays: false,
        };
        let here = "    `muster desk options --interface auto` forgets what was learned; `--interface peerlink` uses PeerLink";
        let hints = |lane: v1::DeskLane| {
            let shown = v1::DeskPeerStatus {
                linked_out: false,
                lane: Some(lane),
                ..peer(A::Unavailable, &[R::InterfaceDown], true)
            };
            entry_lines("Mac-B", &grant, Some(&shown))
                .into_iter()
                .filter(|line| line.contains("--interface"))
                .collect::<Vec<_>>()
        };
        // This Mac is `peerlink` and Mac-B is bound to Wi-Fi: only Mac-B's
        // owner can help, and the lane line shows both bindings.
        let peerlink_here = v1::DeskLane {
            binding: "peerlink".into(),
            learned: false,
            interface: String::new(),
            kind: v1::DeskInterfaceKind::Unknown as i32,
            peer_interface: "en0".into(),
            peer_binding: "wifi".into(),
            ..lane(L::Unreachable, true)
        };
        let shown = v1::DeskPeerStatus {
            linked_out: false,
            lane: Some(peerlink_here),
            ..peer(A::Unavailable, &[R::InterfaceDown], true)
        };
        assert_eq!(
            entry_lines("Mac-B", &grant, Some(&shown)),
            [
                "  Mac-B: input true clipboard false displays false; linked out false in false, unavailable (interface_down), rtt 1234 us",
                "    lane unreachable; binding peerlink; Mac-B en0 binding wifi",
                "    Mac-B is bound to wifi; its owner can choose `--interface auto` or `peerlink` there",
            ]
        );
        assert_eq!(hints(lane(L::Down, true)), [here]);
        let both = v1::DeskLane {
            binding: "wifi".into(),
            peer_binding: "ethernet".into(),
            ..lane(L::Unreachable, true)
        };
        assert_eq!(
            hints(both),
            [
                here,
                "    Mac-B is bound to ethernet; its owner can choose `--interface auto` or `peerlink` there",
            ]
        );
        assert_eq!(hints(lane(L::PeerDown, false)), [here]);
    }

    #[test]
    fn interfaces_line_lists_each() {
        assert_eq!(interfaces_line(&[]), None);
        let interfaces = [
            v1::DeskInterface {
                name: "bridge0".into(),
                kind: v1::DeskInterfaceKind::Thunderbolt as i32,
                up: true,
                lane_port: 52011,
            },
            v1::DeskInterface {
                name: "en0".into(),
                kind: v1::DeskInterfaceKind::Wifi as i32,
                up: false,
                lane_port: 0,
            },
        ];
        assert_eq!(
            interfaces_line(&interfaces).unwrap(),
            "interfaces: bridge0 thunderbolt up (lane port 52011), en0 wifi down"
        );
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

    /// `muster desk place <mac>` takes exactly one of the four sides
    /// (ADR 0451).
    #[test]
    fn desk_place_takes_one_side() {
        for (flag, want) in [
            ("--right-of", v1::DeskSide::Right),
            ("--left-of", v1::DeskSide::Left),
            ("--above", v1::DeskSide::Above),
            ("--below", v1::DeskSide::Below),
        ] {
            let DeskCommand::Place { device, beside } =
                desk(&["place", "Mac-B", flag, "Mac-A"]).unwrap()
            else {
                unreachable!()
            };
            assert_eq!(device, "Mac-B");
            assert_eq!(beside.side(), Some((want, "Mac-A")));
        }
        assert!(desk(&["place", "Mac-B"]).is_err());
        assert!(desk(&["place", "Mac-B", "--right-of", "Mac-A", "--below", "Mac-A"]).is_err());
        assert!(desk(&["place", "--right-of", "Mac-A"]).is_err());
        // The side flags name the Mac given to them, which need not be the
        // Mac the command runs on.
        let help = desk(&["place", "--help"]).unwrap_err().to_string();
        for line in [
            "Put it right of MAC",
            "Put it left of MAC",
            "Put it above MAC",
            "Put it below MAC",
        ] {
            assert!(help.contains(line), "{help}");
        }
        assert!(!help.contains("this Mac"), "{help}");
    }

    fn tile(
        device: &str,
        uuid: &str,
        frame: (f64, f64, f64, f64),
        local: Option<(f64, f64)>,
        built_in: bool,
    ) -> v1::DeskTile {
        let (x, y, width, height) = frame;
        v1::DeskTile {
            device_id: device.into(),
            uuid: uuid.into(),
            frame: Some(v1::DeskRect {
                x,
                y,
                width,
                height,
            }),
            local: local.map(|(x, y)| v1::DeskRect {
                x,
                y,
                width,
                height,
            }),
            built_in,
        }
    }

    /// `muster desk status` prints the layout in this Mac's coordinates,
    /// from its display at the native origin, this Mac first, each display
    /// labelled built-in or external (ADR 0451). The same layout reads the
    /// same way from either Mac, each measuring from its own display.
    #[test]
    fn layout_prints_in_this_macs_coordinates() {
        let (a, b) = ("aa".repeat(32), "bb".repeat(32));
        let doc = v1::DeskDocSummary {
            tiles: vec![
                tile(
                    &b,
                    "B1000000-0001",
                    (3840.0, 0.0, 1728.0, 1117.0),
                    Some((0.0, 0.0)),
                    true,
                ),
                tile(
                    &b,
                    "B2000000-0002",
                    (3840.0, -1080.0, 1920.0, 1080.0),
                    Some((0.0, -1080.0)),
                    false,
                ),
                tile(
                    &a,
                    "A1000000-0001",
                    (2112.0, 0.0, 1728.0, 1117.0),
                    Some((0.0, 0.0)),
                    true,
                ),
                tile(
                    &a,
                    "A2000000-0002",
                    (1920.0, -1080.0, 1920.0, 1080.0),
                    Some((-192.0, -1080.0)),
                    false,
                ),
            ],
            ..v1::DeskDocSummary::default()
        };
        let name = |id: &str| {
            if id == a {
                "Mac-A".to_owned()
            } else {
                "Mac-B".to_owned()
            }
        };
        assert_eq!(
            layout_lines(&doc, &a, name),
            [
                "layout in this Mac's coordinates:",
                "  Mac-A external A2000000: -192, -1080, 1920x1080",
                "  Mac-A built-in A1000000: 0, 0, 1728x1117",
                "  Mac-B external B2000000: 1728, -1080, 1920x1080",
                "  Mac-B built-in B1000000: 1728, 0, 1728x1117",
            ]
        );
        assert_eq!(
            layout_lines(&doc, &b, name),
            [
                "layout in this Mac's coordinates:",
                "  Mac-B external B2000000: 0, -1080, 1920x1080",
                "  Mac-B built-in B1000000: 0, 0, 1728x1117",
                "  Mac-A external A2000000: -1920, -1080, 1920x1080",
                "  Mac-A built-in A1000000: -1728, 0, 1728x1117",
            ]
        );
        // Without this Mac's native origin on the layout (no `local` from
        // an older daemon), desk coordinates as they are.
        let older = v1::DeskDocSummary {
            tiles: vec![tile(
                &a,
                "A1000000-0001",
                (2112.0, 0.0, 1728.0, 1117.0),
                None,
                false,
            )],
            ..v1::DeskDocSummary::default()
        };
        assert_eq!(
            layout_lines(&older, &a, name),
            [
                "layout in desk coordinates:",
                "  Mac-A external A1000000: 2112, 0, 1728x1117",
            ]
        );
        assert_eq!(number(-0.0), "0");
        assert_eq!(number(-192.5), "-192.5");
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
                built_in: false,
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
