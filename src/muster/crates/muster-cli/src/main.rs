//! muster: talk to the local musterd.

use std::path::PathBuf;

use clap::{Parser, Subcommand};
use muster_proto::v1::{self, request::Req, response::Resp};
use muster_rpc::Client;

/// `println!` for the command's own output. A reader that has gone away, as in
/// `muster info | head -1`, ends the command quietly, as other command-line
/// tools do; `println!` would panic with "failed printing to stdout".
macro_rules! out {
    () => {
        $crate::write_out(format_args!("\n"))
    };
    ($($arg:tt)*) => {
        $crate::write_out(format_args!("{}\n", format_args!($($arg)*)))
    };
}

/// Writes the command's output; see [`out!`].
fn write_out(text: std::fmt::Arguments<'_>) {
    use std::io::Write;
    if let Err(error) = std::io::stdout().lock().write_fmt(text) {
        if error.kind() == std::io::ErrorKind::BrokenPipe {
            std::process::exit(0);
        }
        panic!("failed printing to stdout: {error}");
    }
}

mod ax;
mod desk;
#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
mod tui;

#[derive(Parser, Debug)]
#[command(name = "muster", about = "Muster command line")]
#[cfg_attr(
    windows,
    command(version = option_env!("MUSTER_WINDOWS_VERSION").unwrap_or(env!("CARGO_PKG_VERSION")))
)]
struct Args {
    /// musterd socket (default: musterd.sock in $MUSTER_DIR or the platform's
    /// state directory, e.g. ~/Library/Application Support/Muster on macOS)
    #[arg(long)]
    socket: Option<PathBuf>,
    /// Address a member device (name, fingerprint or id prefix) instead of this one
    #[arg(long)]
    target: Option<String>,
    #[command(subcommand)]
    command: Command,
}

/// Keep positional text compatible, including a literal "-". The pipe
/// carries UTF-8 without trim, newline conversion or escape interpretation.
#[derive(clap::Args, Debug)]
struct LiteralInput {
    #[arg(required_unless_present = "stdin", conflicts_with = "stdin")]
    text: Option<String>,
    /// Read UTF-8 from stdin through EOF (max 64 KiB). Newlines are preserved.
    #[arg(long)]
    stdin: bool,
}

impl LiteralInput {
    fn read(self, reader: impl std::io::Read) -> anyhow::Result<String> {
        use std::io::Read;
        if let Some(text) = self.text {
            return Ok(text);
        }
        anyhow::ensure!(self.stdin, "Specify text or --stdin");
        const LIMIT: usize = 64 * 1024;
        let mut bytes = Vec::new();
        reader.take(LIMIT as u64 + 1).read_to_end(&mut bytes)?;
        anyhow::ensure!(
            !bytes.is_empty() && bytes.len() <= LIMIT,
            "Expected 1 to 65536 input bytes"
        );
        Ok(String::from_utf8(bytes)?)
    }
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Local Linux server dashboard (interactive terminal required).
    #[cfg(all(target_os = "linux", not(target_env = "ohos")))]
    Tui,
    /// Inspect a native question form through a signed, covered Locked Use lease.
    Inspect {
        session: String,
    },
    /// Call any shared daemon RPC from a JSON file (or - for stdin); emits JSON lines.
    Rpc {
        #[arg(long)]
        request: PathBuf,
        /// Total seconds, including read-only confirmation (60 for sends, 30 otherwise).
        #[arg(long)]
        timeout: Option<u64>,
    },
    /// Print the authoritative shared RPC schema without connecting to a daemon.
    Schema,

    /// OpenSSH AuthorizedKeysCommand. Pass %k for the offered public key.
    SshAuthorizedKey {
        blob: String,
    },
    /// This device
    Info,
    /// The AX agent: background commands in apps the owner listed, and the
    /// settings of its LLM endpoint (this Mac's owner only, ADR 0024)
    Ax {
        #[command(subcommand)]
        command: ax::AxCommand,
    },
    /// Keyboard and mouse sharing between Macs (the local owner's requests)
    Desk {
        #[command(subcommand)]
        command: desk::DeskCommand,
    },
    /// Network, members, link state
    Status,
    /// Select Basic or Advanced network access as the network admin.
    NetworkAccess {
        mode: String,
    },
    /// Atomically change the signed virtual address plan; restart desktop daemons afterwards.
    Readdress {
        cidr: String,
        /// Complete desktop/server assignments, for example Mac-A=192.168.13.11
        #[arg(long = "address", required = true)]
        addresses: Vec<String>,
    },
    /// Create a network on this device
    Create {
        name: String,
        #[arg(long, default_value = "")]
        cidr: String,
    },
    /// Print an invite (what the QR carries)
    Invite {
        #[arg(long, default_value_t = 0)]
        ttl: u32,
    },
    /// Join a network by invite text
    Join {
        invite: String,
        #[arg(long, default_value = "")]
        name: String,
        #[arg(long, default_value = "")]
        kind: String,
    },
    /// Joiners waiting for approval
    Pending,
    /// Approve a pending joiner (optionally with scopes)
    Approve {
        device: String,
        #[arg(long = "scope")]
        scopes: Vec<String>,
    },
    Reject {
        device: String,
        #[arg(long, default_value = "")]
        reason: String,
    },
    Remove {
        device: String,
    },
    /// Rename an active member, addressed by name, fingerprint or device ID
    Rename {
        device: String,
        name: String,
    },
    /// Replace a member's scopes (and role). Modules: chats, agents and
    /// terminals are device-level switches; chats:<provider> (chatgpt,
    /// claude) and agents:<provider> (codex, claude, deepseek, orca-ide) count only
    /// under their switch. Also locked.control, browser.view, browser.control,
    /// net:<proto>/<port>. Use --role admin to grant one mobile or desktop seat.
    Scopes {
        device: String,
        scopes: Vec<String>,
        #[arg(long, default_value = "")]
        role: String,
    },
    /// Inspect the desktop's registered public Presence candidate.
    Presence {
        /// Register a local shell's public candidate (base64 SEC1).
        #[arg(long)]
        register: Option<String>,
        /// Display the local candidate and its network enrollment on separate lines.
        #[arg(long)]
        summary: bool,
    },
    /// Approve/revoke a member's desktop Presence key as the network admin.
    EnrollPresence {
        device: String,
        #[arg(long, conflicts_with = "revoke")]
        grant_locked_control: bool,
        #[arg(long)]
        revoke: bool,
    },
    /// Show or change the local policy
    Policy {
        #[arg(long = "open-port")]
        open_ports: Vec<String>,
        #[arg(long)]
        allow_locked_control: Option<bool>,
        #[arg(long)]
        offer_agent: Option<bool>,
        #[arg(long)]
        offer_terminal: Option<bool>,
        /// Offer TCP and UDP access to this device over Muster.
        #[arg(long)]
        offer_network: Option<bool>,
        /// Receiver-owned Agents, Terminals and Network grant sets as a JSON file.
        #[arg(long)]
        service_grants: Option<PathBuf>,
        /// Offer this machine as an external task scheduler's runtime
        /// (`muster acp`). Off until set: it admits work this machine's owner
        /// did not start.
        #[arg(long)]
        offer_tasks: Option<bool>,
        /// Let the Accessibility controller drive this app (bundle id, e.g. com.openai.codex).
        /// Orca (com.stablyai.orca) needs no entry: its control is always
        /// on (ADR 0011).
        #[arg(long = "ax-allow")]
        ax_allow: Vec<String>,
        /// Stop the Accessibility controller from driving this app (bundle id)
        #[arg(long = "ax-remove")]
        ax_remove: Vec<String>,
        /// Lend this machine's browser to members for this one origin
        /// ("https://example.test"): they read through it with
        /// `browser.view` and act with `browser.control`.
        #[arg(long)]
        web_origin: Option<String>,
        /// Close the web window
        #[arg(long, conflicts_with = "web_origin")]
        close_web: bool,
    },
    /// A loopback port here standing for a port on a member's loopback. The
    /// port stays open until this command ends.
    Forward {
        /// Member: device id, fingerprint prefix or name
        device: String,
        /// The port on that member's loopback
        port: u16,
        /// The port to listen on here; 0 asks the operating system for one
        #[arg(long, default_value_t = 0)]
        local_port: u16,
    },
    /// A loopback port here standing for a member's web window onto one
    /// origin, read with that member's browser. Open it in a browser here;
    /// the port stays open until this command ends.
    Window {
        /// Member: device id, fingerprint prefix or name
        device: String,
        /// The origin of the member's window ("https://example.test")
        origin: String,
        /// The port to listen on here; 0 asks the operating system for one
        #[arg(long, default_value_t = 0)]
        local_port: u16,
    },
    /// Browser access through Muster Extension. Remote locked operations can be reviewed and authenticated in Muster.
    Browser {
        request: String,
        /// Open the exact request for review and hardware authentication in Muster (macOS).
        #[arg(long)]
        approve_in_app: bool,
    },
    /// Agent sessions
    Agents {
        #[arg(long, default_value = "")]
        provider: String,
    },
    /// Last messages of a session
    Messages {
        session: String,
        #[arg(long, default_value_t = 20)]
        tail: u32,
    },
    Send {
        session: String,
        #[command(flatten)]
        input: LiteralInput,
    },
    Respond {
        interaction: String,
        option: String,
        #[arg(default_value = "")]
        answer: String,
    },
    Interrupt {
        session: String,
    },
    /// Desktop Chat mode: the conversations the Claude or ChatGPT app lists
    /// (provider ChatGPT, codex or Claude); --all requests cached history, rebuilding when due
    Chats {
        #[arg(value_parser = chat_provider)]
        provider: String,
        #[arg(long)]
        all: bool,
    },
    /// Show a desktop chat (a session id from `chats`) in its app, or a new
    /// one when omitted; then `send` / `messages` work on the printed id
    ChatOpen {
        #[arg(value_parser = chat_provider)]
        provider: String,
        #[arg(default_value = "")]
        chat: String,
    },
    /// A desktop chat's model and effort choices (opens the pickers on the Mac)
    ChatOptions {
        session: String,
    },
    /// Choose a desktop chat's model and/or effort by name as offered
    ChatSet {
        session: String,
        #[arg(long, default_value = "")]
        model: String,
        #[arg(long, default_value = "")]
        effort: String,
    },
    /// Follow agent events (all sessions, or one)
    AgentWatch {
        #[arg(default_value = "")]
        session: String,
    },
    /// Terminal sessions
    Terminals,
    TermHistory {
        session: String,
        #[arg(default_value_t = 40)]
        lines: u32,
    },
    TermInput {
        session: String,
        #[command(flatten)]
        input: LiteralInput,
    },
    /// Point this daemon at a relay (host:port); remembered
    Relay {
        relay: String,
    },
    /// Ask macOS for Accessibility (drives the Claude desktop app); prints the state
    Accessibility,
    /// A platform diagnostic: ax-dump [pid|App], ax-windows "<pid|App> [x,y]", ax-sessions [pid|App], ax-chat [Claude|ChatGPT], ax-code [Codex|Claude] (Windows), ax-chat-mode "<Claude|ChatGPT> <chat|code>", procs <suffix>, locked-use, lock, lock-field, unlock-probe, unlock-key-probe, idle-compact [on|off|status], orca-start [on|off|status], key-route [auto|accessibility|process|status], ax-backend [auto|native|cua|status]
    Debug {
        what: String,
        #[arg(default_value = "")]
        arg: String,
    },
    /// Resize a terminal session (cols × rows)
    TermResize {
        session: String,
        cols: u32,
        rows: u32,
    },
    /// Follow device and network state
    Watch,
}

fn print_chat_options(o: &v1::AgentChatOptions) {
    out!("{}", o.session);
    for m in &o.models {
        out!(
            "  model  {} {} {}",
            if m.selected { "*" } else { " " },
            m.name,
            m.detail
        );
    }
    out!(
        "  effort {}",
        if o.effort.is_empty() { "-" } else { &o.effort }
    );
    for e in &o.efforts {
        out!("         {} {}", if e.selected { "*" } else { " " }, e.name);
    }
    if !o.note.is_empty() {
        out!("  note   {}", o.note);
    }
}

fn socket_path(args: &Args) -> PathBuf {
    let path = args
        .socket
        .clone()
        .or_else(|| muster_paths::state_dir().map(|d| muster_paths::socket_path(&d)))
        .unwrap_or_else(|| PathBuf::from("musterd.sock"));
    #[cfg(all(target_os = "linux", not(target_env = "ohos")))]
    if args.socket.is_none()
        && std::env::var_os("MUSTER_DIR").is_none()
        && matches!(path.try_exists(), Ok(false))
        && std::path::Path::new(tui::SYSTEM).exists()
    {
        return PathBuf::from(tui::SYSTEM);
    }
    path
}

fn op_id() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("cli-{nanos}-{}", std::process::id())
}

/// Holds a loopback port here for a member's `port`, or for its web window
/// onto `window` when that is set, until the call ends.
async fn forward(
    client: &Client,
    device: &str,
    local_port: u16,
    port: u32,
    window: String,
) -> anyhow::Result<()> {
    let device = resolve_device(client, device).await?;
    let what = if window.is_empty() {
        format!("127.0.0.1:{port}")
    } else {
        format!("its window onto {window}")
    };
    let mut call = client
        .start(Req::ForwardOpen(v1::ForwardOpenRequest {
            device: device.clone(),
            port,
            local_port: u32::from(local_port),
            window,
        }))
        .await?;
    while let Some(ev) = call.events.recv().await {
        if let v1::event::Ev::ForwardOpened(opened) = ev {
            out!(
                "127.0.0.1:{} stands for {what} on {}",
                opened.local_port,
                &device[..12]
            );
            break;
        }
    }
    // The port lives as long as this call: until the daemon stops or this
    // command is interrupted. A member's refusal is per connection.
    call.finish().await?;
    Ok(())
}

async fn resolve_device(client: &Client, text: &str) -> anyhow::Result<String> {
    if text.len() == 64 && text.chars().all(|c| c.is_ascii_hexdigit()) {
        return Ok(text.to_ascii_lowercase());
    }
    let mut candidates = Vec::new();
    if let Resp::NetworkStatus(status) = client
        .call(Req::NetworkStatus(v1::NetworkStatusRequest {}))
        .await?
    {
        for m in status.members {
            if m.device_id.starts_with(text) || m.fingerprint.starts_with(text) || m.name == text {
                candidates.push(m.device_id);
            }
        }
    }
    if let Resp::PendingJoins(pending) = client
        .call(Req::NetworkPending(v1::NetworkPendingRequest {}))
        .await?
    {
        for p in pending.joins {
            if p.device_id.starts_with(text) || p.fingerprint.starts_with(text) || p.name == text {
                candidates.push(p.device_id);
            }
        }
    }
    candidates.sort();
    candidates.dedup();
    match candidates.len() {
        1 => Ok(candidates.remove(0)),
        0 => anyhow::bail!("no device matches {text:?}"),
        _ => anyhow::bail!("{text:?} is ambiguous"),
    }
}

fn presence_summary(info: &v1::PresenceInfo) -> String {
    let candidate = if info.public_key.is_empty() {
        "Not registered"
    } else {
        "Registered"
    };
    let enrollment = if info.enrolled {
        "Enrolled"
    } else {
        "Not enrolled"
    };
    format!("Public candidate: {candidate}\nNetwork enrollment: {enrollment}")
}

fn print_status(s: &v1::NetworkStatus) {
    if !s.has_network {
        out!("no network (self {})", &s.self_id[..16]);
        out!("relay: {}", s.relay);
        return;
    }
    out!(
        "network {} ({}) vnet {}",
        s.name,
        &s.network_id[..16],
        s.vnet_cidr
    );
    if !s.access_mode.is_empty() {
        out!("network access: {}", s.access_mode);
    }
    out!(
        "relay: {}  reflected: {}  pending joins: {}",
        s.relay,
        s.reflected_addr,
        s.pending_joins
    );
    out!(
        "{:<18} {:<8} {:<7} {:<15} {:<9} {:<7} scopes",
        "device",
        "kind",
        "role",
        "vip",
        "link",
        "rtt"
    );
    for m in &s.members {
        let link = if m.is_self {
            "self".to_string()
        } else if m.connected {
            m.path.clone()
        } else {
            "-".into()
        };
        out!(
            "{:<18} {:<8} {:<7} {:<15} {:<9} {:<7} {}",
            format!(
                "{} {}",
                m.name,
                &m.fingerprint[..8.min(m.fingerprint.len())]
            ),
            m.kind,
            m.role,
            m.vip,
            link,
            if m.rtt_ms > 0 {
                format!("{}ms", m.rtt_ms)
            } else {
                String::new()
            },
            m.scopes.join(",")
        );
    }
}

fn print_op(resp: Resp) -> anyhow::Result<()> {
    match resp {
        Resp::OpResult(r) => {
            let status =
                v1::op_result::Status::try_from(r.status).unwrap_or(v1::op_result::Status::Unknown);
            match status {
                v1::op_result::Status::Applied => out!("ok {}", r.result_id),
                v1::op_result::Status::Duplicate => out!("already applied {}", r.result_id),
                v1::op_result::Status::Rejected => anyhow::bail!("rejected: {}", r.message),
                v1::op_result::Status::Unknown => anyhow::bail!("outcome unknown: {}", r.message),
                v1::op_result::Status::UserConfirmed => out!(
                    "user confirmed delivery (no provider receipt): {}",
                    r.message
                ),
            }
        }
        Resp::Ack(_) => out!("ok"),
        other => out!("{other:?}"),
    }
    Ok(())
}

fn chat_provider(label: &str) -> Result<String, String> {
    muster_core::apps::chat_app(label)
        .map(|app| app.provider.to_owned())
        .ok_or_else(|| {
            format!(
                "Choose a desktop chat provider ({})",
                muster_core::apps::chat_providers().join(", ")
            )
        })
}

// A remote deadline can expire after the submit press. Keep a real
// rejection distinct from a delayed acknowledgement.
fn send_response(result: Result<Resp, muster_rpc::Error>) -> Result<Resp, muster_rpc::Error> {
    match result {
        Err(muster_rpc::Error::Remote {
            code: v1::error::Code::Timeout,
            ..
        }) => Ok(Resp::OpResult(v1::OpResult {
            status: v1::op_result::Status::Unknown as i32,
            message: "Receipt pending; do not resend".into(),
            ..Default::default()
        })),
        other => other,
    }
}

/// A send may already have reached the provider. The only follow-up RPC
/// allowed here carries the same operation ID, session and complete body.
async fn follow_send(
    client: &Client,
    request: &v1::AgentSendRequest,
    original: Resp,
    deadline: tokio::time::Instant,
) -> Resp {
    use std::time::Duration;
    use v1::op_result::Status;
    if request.op_id.is_empty()
        || !matches!(&original, Resp::OpResult(r) if r.status == Status::Unknown as i32)
    {
        return original;
    }
    let poll = async {
        loop {
            match client.call(Req::AgentSendStatus(request.clone())).await {
                Ok(Resp::OpResult(r)) if r.status == Status::Unknown as i32 => {}
                Err(muster_rpc::Error::Remote {
                    code:
                        v1::error::Code::Timeout | v1::error::Code::Unavailable | v1::error::Code::Busy,
                    ..
                }) => {}
                Ok(Resp::OpResult(r)) => return Some(Resp::OpResult(r)),
                // A status lookup cannot turn a lost receipt into a rejection.
                _ => return None,
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    };
    let until = deadline.min(tokio::time::Instant::now() + Duration::from_secs(30));
    tokio::select! {
        biased;
        _ = tokio::time::sleep_until(until) => original,
        _ = tokio::signal::ctrl_c() => original,
        result = poll => result.unwrap_or(original),
    }
}

async fn json_rpc(
    client: &Client,
    path: &std::path::Path,
    timeout: Option<u64>,
) -> anyhow::Result<()> {
    use std::io::Read;
    anyhow::ensure!(
        timeout.is_none_or(|s| (1..=3600).contains(&s)),
        "timeout must be 1..3600 seconds"
    );
    let mut input: Box<dyn Read> = if path == std::path::Path::new("-") {
        Box::new(std::io::stdin())
    } else {
        Box::new(std::fs::File::open(path)?)
    };
    let mut bytes = Vec::new();
    input
        .by_ref()
        .take(8 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    anyhow::ensure!(bytes.len() <= 8 * 1024 * 1024, "JSON request exceeds 8 MiB");
    let request: Req = serde_json::from_slice(&bytes)?;
    let send = match &request {
        Req::AgentSend(r) if !r.op_id.is_empty() => Some(r.clone()),
        _ => None,
    };
    let timeout = timeout.unwrap_or(if send.is_some() { 60 } else { 30 });
    let mut call = client.start(request).await?;
    let deadline = tokio::time::sleep(std::time::Duration::from_secs(timeout));
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            event = call.events.recv() => match event {
                Some(event) => out!("{}", serde_json::json!({"event": event})),
                None => break,
            },
            _ = &mut deadline => {
                call.cancel().await;
                if let Some(r) = &send {
                    anyhow::bail!("receipt pending for {:?}; check agent_send_status with the original request, do not resend", r.op_id);
                }
                anyhow::bail!("RPC timed out and was cancelled; do not automatically retry a mutation");
            }
            _ = tokio::signal::ctrl_c() => {
                call.cancel().await;
                anyhow::bail!("RPC cancelled; a mutation may already have taken effect");
            }
        }
    }
    let result = call.finish().await;
    match if send.is_some() {
        send_response(result)
    } else {
        result
    } {
        Ok(response) => {
            let response = match &send {
                Some(r) => follow_send(client, r, response, deadline.deadline()).await,
                None => response,
            };
            out!("{}", serde_json::json!({"response": response}));
            if let Resp::OpResult(result) = response {
                if let Some(r) = &send
                    && result.status == v1::op_result::Status::Unknown as i32
                {
                    anyhow::bail!(
                        "receipt pending for {:?}; check agent_send_status with the original request, do not resend",
                        r.op_id
                    );
                }
                anyhow::ensure!(
                    matches!(result.status, 0 | 1),
                    "operation rejected or unconfirmed: {}",
                    result.message
                );
            }
            Ok(())
        }
        Err(error) => {
            out!("{}", serde_json::json!({"error": error.to_string()}));
            Err(error.into())
        }
    }
}

/// How `muster acp` was invoked.
///
/// An external scheduler launches this command with the launch arguments of
/// whichever protocol family the runtime profile names — `--no-auto-update
/// agent --always-approve stdio`, say — appended to whatever the profile
/// itself set. Those are the scheduler's, not Muster's, so this reads the
/// options it owns and ignores the rest instead of refusing to start.
struct AcpArgs {
    agent: String,
    report_version: Option<String>,
    auth_methods: Vec<String>,
    socket: Option<PathBuf>,
    print_version: bool,
    /// Name prefixes whose variables this process passes to each session's
    /// provider child. The scheduler injects its task variables into this
    /// process; the child is spawned by musterd and inherits the daemon's
    /// environment instead, so without forwarding the agent has no
    /// credential to read its own issue or post its result.
    forward_prefixes: Vec<String>,
    /// Also give the child this process's PATH, so a CLI reachable here is
    /// reachable there. Off by default: it replaces the daemon's PATH for
    /// that child.
    forward_path: bool,
}

/// The variables to hand a session, read from this process's environment.
fn forwarded_env(args: &AcpArgs) -> std::collections::HashMap<String, String> {
    let mut env: std::collections::HashMap<String, String> = std::env::vars()
        .filter(|(name, _)| {
            args.forward_prefixes
                .iter()
                .any(|prefix| name.starts_with(prefix))
        })
        .collect();
    if args.forward_path {
        if let Ok(path) = std::env::var("PATH") {
            env.insert("PATH".to_owned(), path);
        }
    }
    env
}

fn parse_acp_args(argv: &[String]) -> AcpArgs {
    let mut parsed = AcpArgs {
        agent: "claude".to_owned(),
        report_version: None,
        auth_methods: Vec::new(),
        socket: None,
        print_version: false,
        forward_prefixes: Vec::new(),
        forward_path: false,
    };
    let mut rest = argv.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--version" | "-V" => parsed.print_version = true,
            "--forward-env" => {
                if let Some(value) = rest.next() {
                    parsed.forward_prefixes.push(value.clone());
                }
            }
            "--forward-path" => parsed.forward_path = true,
            "--agent" => {
                if let Some(value) = rest.next() {
                    parsed.agent = value.clone();
                }
            }
            "--report-version" => parsed.report_version = rest.next().cloned(),
            "--auth-method" => {
                if let Some(value) = rest.next() {
                    parsed.auth_methods.push(value.clone());
                }
            }
            "--socket" => parsed.socket = rest.next().map(PathBuf::from),
            _ => {}
        }
    }
    if parsed.auth_methods.is_empty() {
        parsed.auth_methods.push("cached_token".to_owned());
    }
    parsed
}

/// Does this device offer itself as an external scheduler's task runtime?
///
/// The daemon owns the answer (`LocalPolicy::offer_tasks`); this only reads
/// it. A reply that is not a policy is treated as a refusal rather than
/// guessed at.
async fn offers_tasks(client: &muster_rpc::Client) -> anyhow::Result<bool> {
    match client.call(Req::PolicyGet(v1::PolicyGetRequest {})).await? {
        Resp::Policy(policy) => Ok(policy.offer_tasks),
        other => anyhow::bail!("unexpected reply to policy.get: {other:?}"),
    }
}

/// Serve ACP on stdio with every turn running in `musterd` (ADR 0014).
async fn serve_acp(argv: &[String]) -> anyhow::Result<()> {
    let parsed = parse_acp_args(argv);
    let identity = muster_acp::Identity {
        version: parsed
            .report_version
            .clone()
            .unwrap_or_else(|| muster_acp::VERSION.to_owned()),
        auth_methods: parsed.auth_methods.clone(),
    };
    let path = parsed
        .socket
        .clone()
        .or_else(|| muster_paths::state_dir().map(|d| muster_paths::socket_path(&d)))
        .unwrap_or_else(|| PathBuf::from("musterd.sock"));
    let stream = muster_local::connect(&path)
        .await
        .map_err(|e| anyhow::anyhow!("musterd at {}: {e}", path.display()))?;
    let client = muster_rpc::Client::new(stream);
    // Offering this machine as a scheduler's runtime is off until its owner
    // turns it on, so the probe and the server both ask first and both refuse
    // together: a version a scheduler can read is a runtime it will register
    // and then send work to. An unreachable or unreadable policy refuses too —
    // not knowing whether the owner allowed this is not permission.
    if !offers_tasks(&client).await? {
        anyhow::bail!(
            "this device does not offer itself as a task runtime; turn it on with \
             `muster policy --offer-tasks true`"
        );
    }
    if parsed.print_version {
        // The probe reads stdout, so nothing else may be printed here.
        out!("{}", identity.version);
        return Ok(());
    }
    let host = std::sync::Arc::new(muster_acp::RpcHost::new(
        client,
        muster_core::apps::native_cli(&parsed.agent).map_or(parsed.agent.as_str(), |cli| cli.agent),
        forwarded_env(&parsed),
    ));
    muster_acp::serve(tokio::io::stdin(), tokio::io::stdout(), host, identity).await
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let argv: Vec<String> = std::env::args().collect();
    // Handled before clap: see AcpArgs for why this subcommand must accept
    // arguments it does not own.
    if argv.get(1).map(String::as_str) == Some("acp") {
        return serve_acp(&argv[2..]).await;
    }
    #[cfg(all(target_os = "linux", not(target_env = "ohos")))]
    if argv.len() == 1 && tui::interactive() {
        return tui::run(None).await;
    }
    let args = Args::parse();
    #[cfg(all(target_os = "linux", not(target_env = "ohos")))]
    if matches!(args.command, Command::Tui) {
        anyhow::ensure!(args.target.is_none(), "tui uses only the local daemon");
        return tui::run(args.socket).await;
    }
    // A desk command or flag ADR 0017 removed fails as clap's own errors
    // do, naming what replaced it, before musterd is reached.
    if let Command::Desk { command } = &args.command {
        if let Some(removed) = command.removed() {
            <Args as clap::CommandFactory>::command()
                .error(clap::error::ErrorKind::ArgumentConflict, removed)
                .exit();
        }
    }
    if matches!(&args.command, Command::Schema) {
        write_out(format_args!(
            "{}",
            include_str!("../../muster-proto/proto/muster.proto")
        ));
        return Ok(());
    }
    if let Command::Browser {
        request,
        approve_in_app,
    } = &args.command
    {
        let typed: muster_browser::Request = serde_json::from_str(request)?;
        typed.validate()?;
        if args.target.is_none() && !approve_in_app {
            let result = muster_browser::call(&muster_browser::socket_path()?, &typed).await?;
            out!("{}", serde_json::to_string_pretty(&result)?);
            return Ok(());
        }
    }
    if matches!(&args.command, Command::SshAuthorizedKey { .. }) && args.target.is_some() {
        anyhow::bail!("SSH key authorization requires the local daemon");
    }
    let path = socket_path(&args);
    let stream = muster_local::connect(&path)
        .await
        .map_err(|e| anyhow::anyhow!("musterd at {}: {e}", path.display()))?;
    let local = Client::new(stream);
    let client = match &args.target {
        Some(target) => local.with_target(&resolve_device(&local, target).await?),
        None => local.clone(),
    };
    match args.command {
        #[cfg(all(target_os = "linux", not(target_env = "ohos")))]
        Command::Tui => unreachable!(),
        Command::Schema => unreachable!(),
        Command::SshAuthorizedKey { blob } => {
            let req = Req::AuthorizeLoginKey(v1::AuthorizeLoginKeyRequest { blob: blob.clone() });
            if !matches!(client.call(req).await?, Resp::Ack(_)) {
                anyhow::bail!("unexpected SSH authorization response");
            }
            out!("ecdsa-sha2-nistp256 {blob}");
        }
        Command::Rpc { request, timeout } => json_rpc(&client, &request, timeout).await?,
        Command::Desk { command } => desk::run(&client, command).await?,
        Command::Ax { command } => {
            // i18n: CLI diagnostic for the local owner's scripts
            anyhow::ensure!(args.target.is_none(), "muster ax acts only on this Mac");
            ax::run(&local, command).await?
        }
        Command::Inspect { session } => {
            let target = args
                .target
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("inspect requires --target"))?;
            let target = resolve_device(&local, target).await?;
            let arg = serde_json::json!({"target": target, "session": session, "op_id": op_id()})
                .to_string();
            match local
                .call(Req::DeviceDebug(v1::DeviceDebugRequest {
                    what: "locked-inspect".into(),
                    arg,
                }))
                .await?
            {
                Resp::DebugText(text) => out!("{}", text.text),
                other => anyhow::bail!("inspection did not return a diagnostic: {other:?}"),
            }
        }
        Command::Info => {
            if let Resp::DeviceInfo(info) = client
                .call(Req::DeviceInfo(v1::DeviceInfoRequest {}))
                .await?
            {
                out!("{} ({})", info.name, info.kind);
                out!("id: {}", info.device_id);
                out!("fingerprint: {}", info.fingerprint);
                out!(
                    "version {} on {}; services: {}",
                    info.version,
                    info.platform,
                    info.services.join(", ")
                );
                if let Some(state) = info.state {
                    out!(
                        "accessibility: {}",
                        if state.accessibility.is_empty() {
                            "unknown"
                        } else {
                            &state.accessibility
                        }
                    );
                    out!(
                        "locked: {}  console: {}  vip: {}  vnet: {}  relay: {}  uptime: {}s",
                        state.locked,
                        state.on_console,
                        state.vip,
                        state.vnet_up,
                        state.relay,
                        state.uptime_secs
                    );
                }
            }
        }
        Command::Status => {
            if let Resp::NetworkStatus(s) = client
                .call(Req::NetworkStatus(v1::NetworkStatusRequest {}))
                .await?
            {
                print_status(&s);
            }
        }
        Command::Create { name, cidr } => {
            if let Resp::NetworkStatus(s) = client
                .call(Req::NetworkCreate(v1::NetworkCreateRequest {
                    name,
                    vnet_cidr: cidr,
                }))
                .await?
            {
                print_status(&s);
            }
        }
        Command::Invite { ttl } => {
            if let Resp::InviteText(i) = client
                .call(Req::NetworkInvite(v1::NetworkInviteRequest {
                    ttl_secs: ttl,
                }))
                .await?
            {
                out!("{}", i.text);
                eprintln!("expires at unix {}", i.expires_unix);
            }
        }
        Command::Join { invite, name, kind } => {
            let mut call = client
                .start(Req::NetworkJoin(v1::NetworkJoinRequest {
                    invite_text: invite,
                    device_name: name,
                    device_kind: kind,
                }))
                .await?;
            while let Some(ev) = call.events.recv().await {
                if let v1::event::Ev::JoinProgress(p) = ev {
                    let phase = v1::join_progress::Phase::try_from(p.phase)
                        .unwrap_or(v1::join_progress::Phase::Failed);
                    eprintln!("{phase:?}: {}", p.message);
                }
            }
            if let Resp::NetworkStatus(s) = call.finish().await? {
                print_status(&s);
            }
        }
        Command::Pending => {
            if let Resp::PendingJoins(p) = client
                .call(Req::NetworkPending(v1::NetworkPendingRequest {}))
                .await?
            {
                if p.joins.is_empty() {
                    out!("no pending joins");
                }
                for j in p.joins {
                    out!(
                        "{} {} ({}) fingerprint {}",
                        &j.device_id[..16],
                        j.name,
                        j.kind,
                        j.fingerprint
                    );
                }
            }
        }
        Command::Approve { device, scopes } => {
            let device_id = resolve_device(&client, &device).await?;
            print_op(
                client
                    .call(Req::NetworkDecide(v1::NetworkDecideRequest {
                        device_id,
                        approve: true,
                        scopes,
                        reason: String::new(),
                    }))
                    .await?,
            )?;
        }
        Command::Reject { device, reason } => {
            let device_id = resolve_device(&client, &device).await?;
            print_op(
                client
                    .call(Req::NetworkDecide(v1::NetworkDecideRequest {
                        device_id,
                        approve: false,
                        scopes: Vec::new(),
                        reason,
                    }))
                    .await?,
            )?;
        }
        Command::Remove { device } => {
            let device_id = resolve_device(&client, &device).await?;
            if let Resp::NetworkStatus(s) = client
                .call(Req::NetworkRemove(v1::NetworkRemoveRequest { device_id }))
                .await?
            {
                print_status(&s);
            }
        }
        Command::Rename { device, name } => {
            let device_id = resolve_device(&client, &device).await?;
            let Resp::NetworkStatus(status) = client
                .call(Req::NetworkRename(v1::NetworkRenameRequest {
                    device_id,
                    name,
                }))
                .await?
            else {
                anyhow::bail!("unexpected rename reply")
            };
            print_status(&status);
        }
        Command::Scopes {
            device,
            scopes,
            role,
        } => {
            let device_id = resolve_device(&client, &device).await?;
            if let Resp::NetworkStatus(s) = client
                .call(Req::NetworkSetScopes(v1::NetworkSetScopesRequest {
                    device_id,
                    scopes,
                    role,
                }))
                .await?
            {
                print_status(&s);
            }
        }
        Command::Presence { register, summary } => {
            use base64::Engine;
            let public_key = register
                .map(|s| base64::engine::general_purpose::STANDARD.decode(s))
                .transpose()?
                .unwrap_or_default();
            let Resp::PresenceInfo(info) = client
                .call(Req::DevicePresence(v1::DevicePresenceRequest {
                    public_key,
                    ..Default::default()
                }))
                .await?
            else {
                anyhow::bail!("unexpected Presence reply");
            };
            if summary {
                out!("{}", presence_summary(&info));
            } else {
                out!(
                    "candidate_registered={} enrolled={}",
                    !info.public_key.is_empty(),
                    info.enrolled
                );
            }
        }
        Command::EnrollPresence {
            device,
            grant_locked_control,
            revoke,
        } => {
            let device_id = resolve_device(&client, &device).await?;
            let Resp::PresenceInfo(info) = client
                .call(Req::NetworkPresence(v1::NetworkPresenceRequest {
                    device_id,
                    grant_locked_control,
                    revoke,
                }))
                .await?
            else {
                anyhow::bail!("unexpected Presence reply");
            };
            out!(
                "Presence {}",
                if revoke {
                    "revoked"
                } else if info.enrolled {
                    "enrolled"
                } else {
                    "not enrolled"
                }
            );
        }
        Command::Policy {
            open_ports,
            allow_locked_control,
            offer_agent,
            offer_terminal,
            offer_network,
            service_grants,
            offer_tasks,
            ax_allow,
            ax_remove,
            web_origin,
            close_web,
        } => {
            let Resp::Policy(mut policy) =
                client.call(Req::PolicyGet(v1::PolicyGetRequest {})).await?
            else {
                anyhow::bail!("unexpected reply");
            };
            let change = !open_ports.is_empty()
                || allow_locked_control.is_some()
                || offer_agent.is_some()
                || offer_terminal.is_some()
                || offer_network.is_some()
                || service_grants.is_some()
                || offer_tasks.is_some()
                || !ax_allow.is_empty()
                || !ax_remove.is_empty()
                || web_origin.is_some()
                || close_web;
            if change {
                for bundle in ax_allow {
                    if !policy.ax_allowlist.contains(&bundle) {
                        policy.ax_allowlist.push(bundle);
                    }
                }
                policy.ax_allowlist.retain(|b| !ax_remove.contains(b));
                if !open_ports.is_empty() {
                    policy.open_ports = open_ports;
                }
                if let Some(v) = allow_locked_control {
                    policy.allow_locked_control = v;
                }
                if let Some(v) = offer_agent {
                    policy.offer_agent = v;
                }
                if let Some(v) = offer_terminal {
                    policy.offer_terminal = v;
                }
                if let Some(offer) = offer_network {
                    policy.offer_network = Some(offer);
                }
                if let Some(path) = service_grants {
                    policy.service_grants = Some(serde_json::from_slice(&std::fs::read(path)?)?);
                }
                if let Some(v) = offer_tasks {
                    policy.offer_tasks = v;
                }
                if close_web {
                    policy.web_window = None;
                } else if let Some(origin) = web_origin {
                    policy.web_window = Some(v1::WebWindow { origin });
                }
                if let Resp::Policy(p) = client
                    .call(Req::PolicySet(v1::PolicySetRequest {
                        policy: Some(policy.clone()),
                        expected: None,
                    }))
                    .await?
                {
                    policy = p;
                }
            }
            out!("open ports: {}", policy.open_ports.join(", "));
            out!(
                "offer network: {}",
                policy
                    .offer_network
                    .map_or("existing port policy", |on| if on { "on" } else { "off" })
            );
            if let Some(grants) = policy.service_grants {
                out!("service grants: {}", serde_json::to_string(&grants)?);
            }
            out!("allow locked control: {}", policy.allow_locked_control);
            out!(
                "offer agent: {}  offer terminal: {}  offer tasks: {}",
                policy.offer_agent,
                policy.offer_terminal,
                policy.offer_tasks
            );
            out!("ax allowlist: {}", policy.ax_allowlist.join(", "));
            match &policy.web_window {
                None => out!("web window: off"),
                Some(window) => {
                    out!(
                        "web window: {} through this machine's browser",
                        window.origin
                    );
                    out!(
                        "  members read with browser.view and act with browser.control{}",
                        if policy.allow_locked_control {
                            ", also while the screen is locked"
                        } else {
                            "; not while the screen is locked"
                        }
                    );
                    if !policy.offer_agent {
                        out!("  closed to members while offer agent is off");
                    }
                }
            }
        }
        Command::Forward {
            device,
            port,
            local_port,
        } => {
            forward(&client, &device, local_port, u32::from(port), String::new()).await?;
        }
        Command::Window {
            device,
            origin,
            local_port,
        } => {
            forward(&client, &device, local_port, 0, origin).await?;
        }
        Command::Browser {
            request,
            approve_in_app,
        } => {
            if approve_in_app {
                let target = args
                    .target
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("--approve-in-app requires --target"))?;
                let target = resolve_device(&local, target).await?;
                let mut url = url::Url::parse("muster://browser")?;
                url.query_pairs_mut()
                    .append_pair("device", &target)
                    .append_pair("request", &request);
                #[cfg(target_os = "macos")]
                {
                    anyhow::ensure!(
                        std::process::Command::new("/usr/bin/open")
                            .args(["-b", "dev.linsheng.muster", url.as_str()])
                            .status()?
                            .success(),
                        "could not open Muster"
                    );
                    out!(
                        "Review the browser request in Muster and choose Run & authenticate. The result appears there."
                    );
                }
                #[cfg(not(target_os = "macos"))]
                anyhow::bail!(
                    "Use the Muster app on your phone or Mac to authenticate browser operations while locked"
                );
            } else {
                let response = client
                    .call(Req::BrowserCall(v1::BrowserCallRequest {
                        op_id: op_id(),
                        json: request,
                    }))
                    .await?;
                match response {
                    Resp::OpResult(r)
                        if matches!(
                            v1::op_result::Status::try_from(r.status),
                            Ok(v1::op_result::Status::Applied | v1::op_result::Status::Duplicate)
                        ) =>
                    {
                        out!("{}", r.result_id)
                    }
                    other => print_op(other)?,
                }
            }
        }
        Command::Agents { provider } => {
            if let Resp::AgentSessions(page) = client
                .call(Req::AgentList(v1::AgentListRequest {
                    limit: 0,
                    provider,
                    ..Default::default()
                }))
                .await?
            {
                for s in page.sessions {
                    out!(
                        "{} {:<6} process={:<7} activity={:<16} {:<9} {}  [{}]",
                        &s.id[..8.min(s.id.len())],
                        s.provider,
                        if s.process_state.is_empty() {
                            "unknown"
                        } else {
                            &s.process_state
                        },
                        s.state,
                        s.controller,
                        s.title,
                        s.cwd
                    );
                }
            }
        }
        Command::Messages { session, tail } => {
            if let Resp::AgentMessages(page) = client
                .call(Req::AgentMessages(v1::AgentMessagesRequest {
                    session,
                    tail,
                    before_id: String::new(),
                    ..Default::default()
                }))
                .await?
            {
                for m in page.messages {
                    if let Some(u) = &m.usage {
                        out!(
                            "[turn_summary] end_unix={} model={} input={} output={} cache_read={} cache_hit={:.1}% tokens_known={} cost_usd={:.6} cost_known={} source={} pricing_date={} cache_hit_known={} requests={} first_hit={:.1}% first_hit_known={}",
                            m.ts_unix,
                            u.model,
                            u.input_tokens,
                            u.output_tokens,
                            u.cache_read_tokens,
                            u.cache_hit_percent,
                            u.tokens_known,
                            u.cost_usd,
                            u.cost_known,
                            u.cost_source,
                            u.pricing_date,
                            u.cache_hit_known,
                            u.request_count,
                            u.first_request_cache_hit_percent,
                            u.first_request_cache_hit_known
                        );
                        if let Some(expiry) = &u.cache_expiry {
                            out!(
                                "[cache_expiry] {} from_unix={} until_unix={} observed_gap_seconds={} {}",
                                expiry.label,
                                expiry.from_unix,
                                expiry.until_unix,
                                expiry.observed_gap_seconds,
                                expiry.detail
                            );
                        }
                        for change in &u.changes {
                            out!(
                                "[file_change] {} {} +{} -{} counts_known={} diff_bytes={} truncated={}",
                                change.kind,
                                change.path,
                                change.additions,
                                change.deletions,
                                change.counts_known,
                                change.diff.len(),
                                change.truncated
                            );
                        }
                    } else {
                        out!("[{}] {}: {}", m.kind, m.role, m.text);
                    }
                }
            }
        }
        Command::Chats { provider, all } => {
            if let Resp::AgentChats(catalog) = client
                .call(Req::AgentChats(v1::AgentChatsRequest {
                    provider,
                    full_history: all,
                    ..Default::default()
                }))
                .await?
            {
                if !catalog.app_running {
                    out!(
                        "{}",
                        muster_core::apps::chat_window_unavailable(&catalog.provider)
                    );
                } else if !catalog.chat_mode {
                    out!("the app is not in its Chat mode; `chat-open` switches it");
                }
                if !catalog.busy.is_empty() {
                    out!("in use by {} operation now", catalog.busy);
                }
                if catalog.agent_working {
                    out!("one of its agent sessions is running");
                }
                for chat in catalog.chats {
                    out!(
                        "{} {} {}",
                        if chat.current { "*" } else { " " },
                        chat.id,
                        chat.title
                    );
                }
                if all {
                    out!("history complete: {}", catalog.history_complete);
                    if !catalog.history_warning.is_empty() {
                        out!("{}", catalog.history_warning);
                    }
                }
                out!("new: {}", catalog.new_session);
            }
        }
        Command::ChatOpen { provider, chat } => {
            if let Resp::AgentSession(s) = client
                .call(Req::AgentChatOpen(v1::AgentChatOpenRequest {
                    provider,
                    chat,
                    ..Default::default()
                }))
                .await?
            {
                out!("{} {} activity={} {}", s.id, s.provider, s.state, s.title);
            }
        }
        Command::ChatOptions { session } => {
            if let Resp::AgentChatOptions(o) = client
                .call(Req::AgentChatOptions(v1::AgentChatOptionsRequest {
                    session,
                    ..Default::default()
                }))
                .await?
            {
                print_chat_options(&o);
            }
        }
        Command::ChatSet {
            session,
            model,
            effort,
        } => {
            if let Resp::AgentChatOptions(o) = client
                .call(Req::AgentChatSetOptions(v1::AgentChatSetOptionsRequest {
                    session,
                    model,
                    effort,
                    ..Default::default()
                }))
                .await?
            {
                print_chat_options(&o);
            }
        }
        Command::Send { session, input } => {
            let request = v1::AgentSendRequest {
                op_id: op_id(),
                session,
                text: input.read(std::io::stdin().lock())?,
                ..Default::default()
            };
            let response = send_response(client.call(Req::AgentSend(request.clone())).await)?;
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
            let response = follow_send(&client, &request, response, deadline).await;
            if matches!(&response, Resp::OpResult(r) if r.status == v1::op_result::Status::Unknown as i32)
            {
                anyhow::bail!("receipt pending for {:?}; do not resend", request.op_id);
            }
            print_op(response)?;
        }
        Command::Respond {
            interaction,
            option,
            answer,
        } => print_op(
            client
                .call(Req::AgentRespond(v1::AgentRespondRequest {
                    answers: Vec::new(),
                    op_id: op_id(),
                    interaction,
                    option,
                    answer,
                    session: String::new(),
                }))
                .await?,
        )?,
        Command::Interrupt { session } => print_op(
            client
                .call(Req::AgentInterrupt(v1::AgentInterruptRequest {
                    op_id: op_id(),
                    session,
                }))
                .await?,
        )?,
        Command::AgentWatch { session } => {
            let mut call = client
                .start(Req::AgentWatch(v1::AgentWatchRequest {
                    session,
                    ..Default::default()
                }))
                .await?;
            while let Some(ev) = call.events.recv().await {
                if let v1::event::Ev::AgentEvent(v1::AgentEvent { ev: Some(ev) }) = ev {
                    match ev {
                        v1::agent_event::Ev::InteractionResolved(id) => out!("resolved {id}"),
                        v1::agent_event::Ev::ListChanged(page) => {
                            out!("list: {} sessions", page.sessions.len())
                        }
                        v1::agent_event::Ev::Message(m) => {
                            out!("[{}] {}: {}", m.kind, m.role, m.text)
                        }
                        v1::agent_event::Ev::State(s) => out!(
                            "state: {} process={} activity={} ({}){}",
                            &s.id[..8.min(s.id.len())],
                            if s.process_state.is_empty() {
                                "unknown"
                            } else {
                                &s.process_state
                            },
                            s.state,
                            s.controller,
                            // ADR 0010: why there is none, too.
                            match (
                                s.composer_suggestion.is_empty(),
                                s.composer_suggestion_state.is_empty(),
                            ) {
                                (true, true) => String::new(),
                                (true, false) =>
                                    format!(" suggestion:{}", s.composer_suggestion_state),
                                (false, _) => format!(" suggestion={:?}", s.composer_suggestion),
                            }
                        ),
                        v1::agent_event::Ev::Interaction(i) => out!(
                            "interaction {} [{}]: {} options {:?}",
                            i.id,
                            i.kind,
                            i.prompt,
                            i.options
                        ),
                        v1::agent_event::Ev::Unavailable(u) => {
                            out!("unavailable: {}", u.sessions.join(", "))
                        }
                    }
                }
            }
        }
        Command::Terminals => {
            if let Resp::TerminalSessions(list) = client
                .call(Req::TerminalSessions(v1::TerminalSessionsRequest {
                    watch: false,
                }))
                .await?
            {
                for s in list.sessions {
                    out!("{} {}x{} {} [{}]", s.id, s.cols, s.rows, s.title, s.source);
                }
            }
        }
        Command::TermHistory { session, lines } => {
            if let Resp::TerminalLines(l) = client
                .call(Req::TerminalHistory(v1::TerminalHistoryRequest {
                    session,
                    lines,
                }))
                .await?
            {
                for line in l.lines {
                    out!("{}", line.text);
                }
            }
        }
        Command::TermInput { session, input } => print_op(
            client
                .call(Req::TerminalInput(v1::TerminalInputRequest {
                    op_id: op_id(),
                    session,
                    bytes: input.read(std::io::stdin().lock())?.into_bytes(),
                }))
                .await?,
        )?,
        Command::NetworkAccess { mode } => {
            let Resp::NetworkStatus(status) = client
                .call(Req::NetworkSetAccessMode(v1::NetworkSetAccessModeRequest {
                    mode,
                }))
                .await?
            else {
                anyhow::bail!("unexpected network access reply");
            };
            print_status(&status);
        }
        Command::Readdress { cidr, addresses } => {
            let mut resolved = std::collections::HashMap::new();
            for assignment in addresses {
                let (device, address) = assignment
                    .split_once('=')
                    .ok_or_else(|| anyhow::anyhow!("expected DEVICE=IP"))?;
                let id = resolve_device(&client, device).await?;
                anyhow::ensure!(
                    resolved.insert(id, address.to_owned()).is_none(),
                    "duplicate device"
                );
            }
            match client
                .call(Req::NetworkReaddress(v1::NetworkReaddressRequest {
                    vnet_cidr: cidr,
                    addresses: resolved,
                }))
                .await?
            {
                Resp::NetworkStatus(s) => {
                    print_status(&s);
                    out!("Restart desktop daemons to apply the virtual interfaces.");
                }
                other => anyhow::bail!("unexpected response {other:?}"),
            }
        }
        Command::Relay { relay } => match client
            .call(Req::DeviceSetRelay(v1::DeviceSetRelayRequest { relay }))
            .await?
        {
            Resp::DeviceInfo(info) => out!(
                "relay {} ({})",
                info.relay,
                info.state.map(|s| s.relay).unwrap_or_default()
            ),
            other => anyhow::bail!("unexpected response {other:?}"),
        },
        Command::Debug { what, arg } => match client
            .call(Req::DeviceDebug(v1::DeviceDebugRequest { what, arg }))
            .await?
        {
            Resp::DebugText(t) => out!("{}", t.text),
            other => anyhow::bail!("unexpected response {other:?}"),
        },
        Command::Accessibility => match client
            .call(Req::DeviceRequestAccessibility(
                v1::DeviceRequestAccessibilityRequest {},
            ))
            .await?
        {
            Resp::DeviceInfo(info) => out!(
                "accessibility: {}",
                info.state.map(|s| s.accessibility).unwrap_or_default()
            ),
            other => anyhow::bail!("unexpected response {other:?}"),
        },
        Command::TermResize {
            session,
            cols,
            rows,
        } => {
            client
                .call(Req::TerminalResize(v1::TerminalResizeRequest {
                    session,
                    cols,
                    rows,
                }))
                .await?;
            out!("resized to {cols}x{rows}");
        }
        Command::Watch => {
            let mut call = client
                .start(Req::DeviceWatch(v1::DeviceWatchRequest {}))
                .await?;
            while let Some(ev) = call.events.recv().await {
                match ev {
                    v1::event::Ev::DeviceState(s) => out!(
                        "device: locked={} vip={} vnet={} relay={} up={}s",
                        s.locked,
                        s.vip,
                        s.vnet_up,
                        s.relay,
                        s.uptime_secs
                    ),
                    v1::event::Ev::NetworkStatus(s) => print_status(&s),
                    _ => {}
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn pending_send_polls_only_the_identical_request_and_never_replays_it() {
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        use v1::op_result::Status;
        struct Server {
            expected: v1::AgentSendRequest,
            queries: AtomicUsize,
        }
        impl muster_rpc::Handler for Server {
            fn call(
                &self,
                _: muster_rpc::Context,
                req: Req,
                _: muster_rpc::EventSink,
            ) -> muster_rpc::HandlerFuture<'_> {
                Box::pin(async move {
                    let Req::AgentSendStatus(request) = req else {
                        panic!("only read-only status is allowed")
                    };
                    assert_eq!(request, self.expected);
                    let n = self.queries.fetch_add(1, Ordering::SeqCst);
                    Resp::OpResult(v1::OpResult {
                        status: if n == 0 {
                            Status::Unknown
                        } else {
                            Status::Applied
                        } as i32,
                        result_id: request.session,
                        ..Default::default()
                    })
                })
            }
        }
        let request = v1::AgentSendRequest {
            session: "example-session".into(),
            op_id: "example-operation".into(),
            text: "example message".into(),
            release_unconfirmed: "previous".into(),
            ..Default::default()
        };
        let server = Arc::new(Server {
            expected: request.clone(),
            queries: 0.into(),
        });
        let (a, b) = tokio::io::duplex(8192);
        let client = Client::new(a);
        let task = tokio::spawn(muster_rpc::serve(
            b,
            muster_rpc::Principal::Local,
            server.clone(),
        ));
        let end = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        let response = |status: Status| {
            Resp::OpResult(v1::OpResult {
                status: status as i32,
                ..Default::default()
            })
        };
        for status in [Status::Rejected, Status::Applied, Status::Duplicate] {
            let reply = follow_send(&client, &request, response(status), end).await;
            assert!(matches!(reply, Resp::OpResult(r) if r.status == status as i32));
        }
        assert_eq!(server.queries.load(Ordering::SeqCst), 0);
        let timed_out = send_response(Err(muster_rpc::Error::Remote {
            code: v1::error::Code::Timeout,
            message: "reply lost".into(),
            text: None,
        }))
        .unwrap();
        let reply = follow_send(&client, &request, timed_out, end).await;
        assert!(
            matches!(reply, Resp::OpResult(r) if r.status == Status::Applied as i32 && r.result_id == request.session)
        );
        assert_eq!(server.queries.load(Ordering::SeqCst), 2);
        task.abort();
    }

    #[test]
    fn agent_and_terminal_accept_one_literal_input_source() {
        let payload = "  中文 '\" $(value) \x60code\x60 \\n\r\n\t\\path\\\n";
        for name in ["send", "term-input"] {
            let parse = |args: &[&str]| {
                Args::try_parse_from(
                    ["muster", name, "session"]
                        .into_iter()
                        .chain(args.iter().copied()),
                )
                .map(|a| match a.command {
                    Command::Send { input, .. } | Command::TermInput { input, .. } => input,
                    _ => unreachable!(),
                })
            };
            assert!(parse(&[]).is_err());
            assert!(parse(&["--stdin", "text"]).is_err());
            assert_eq!(
                parse(&["--stdin"])
                    .unwrap()
                    .read(payload.as_bytes())
                    .unwrap(),
                payload
            );
            assert_eq!(parse(&["-"]).unwrap().read(&[][..]).unwrap(), "-");
            assert!(parse(&["--stdin"]).unwrap().read(&[0xff][..]).is_err());
            assert!(
                parse(&["--stdin"])
                    .unwrap()
                    .read(&vec![0; 65537][..])
                    .is_err()
            );
        }
    }

    #[test]
    fn presence_summary_reports_candidate_and_enrollment_separately() {
        for (public_key, enrolled, expected) in [
            (
                vec![],
                false,
                "Public candidate: Not registered\nNetwork enrollment: Not enrolled",
            ),
            (
                vec![4; 65],
                false,
                "Public candidate: Registered\nNetwork enrollment: Not enrolled",
            ),
            (
                vec![4; 65],
                true,
                "Public candidate: Registered\nNetwork enrollment: Enrolled",
            ),
        ] {
            let info = v1::PresenceInfo {
                public_key,
                enrolled,
                ..Default::default()
            };
            assert_eq!(presence_summary(&info), expected);
        }
    }

    #[test]
    fn desktop_chat_cli_resolves_the_app_label_and_preserves_the_wire_provider() {
        for (label, expected) in [
            ("ChatGPT", "codex"),
            ("codex", "codex"),
            ("Claude", "claude"),
        ] {
            for verb in ["chats", "chat-open"] {
                let args = Args::try_parse_from(["muster", verb, label]).unwrap();
                match args.command {
                    Command::Chats { provider, .. } | Command::ChatOpen { provider, .. } => {
                        assert_eq!(provider, expected)
                    }
                    _ => unreachable!(),
                }
            }
        }
        assert!(Args::try_parse_from(["muster", "chat-open", "orca"]).is_err());
    }

    #[test]
    fn rpc_json_rejects_unknown_fields_instead_of_dropping_mutation_parameters() {
        let request: Req = serde_json::from_str(r#"{"agent_respond":{"session":"s","interaction":"q","op_id":"one","answers":[{"question_id":"q1","option_ids":["a"]}]}}"#).unwrap();
        assert!(matches!(request, Req::AgentRespond(_)));
        assert!(serde_json::from_str::<Req>(r#"{"agent_respond":{"sessoin":"s"}}"#).is_err());
        assert!(
            serde_json::from_str::<Req>(
                r#"{"agent_inspect":{"session":"s","op_id":"one","answers":[]}}"#
            )
            .is_err()
        );
        assert!(serde_json::from_str::<Req>(r#"{"unknown_method":{}}"#).is_err());
    }

    #[test]
    fn rpc_json_names_one_scheduler_action() {
        let request: Req = serde_json::from_str(
            r#"{"agent_scheduler":{"action":{"operate":{"task_id":"t","op_id":"o","role":"producer","kind":"send","provider":"claude","directory":"/d","session":"s","text":"x"}}}}"#,
        )
        .unwrap();
        assert!(matches!(
            request,
            Req::AgentScheduler(muster_proto::v1::AgentSchedulerRequest {
                action: Some(muster_proto::v1::agent_scheduler_request::Action::Operate(
                    _
                ))
            })
        ));
        assert!(
            serde_json::from_str::<Req>(
                r#"{"agent_scheduler":{"action":{"operate":{"task_id":"t","sesion":"s"}}}}"#
            )
            .is_err()
        );
        let request: Req = serde_json::from_str(
            r#"{"agent_scheduler":{"action":{"adopt":{"task_id":"t","role":"producer","provider":"claude","directory":"/d","session":"s"}}}}"#,
        )
        .unwrap();
        assert!(matches!(
            request,
            Req::AgentScheduler(muster_proto::v1::AgentSchedulerRequest {
                action: Some(muster_proto::v1::agent_scheduler_request::Action::Adopt(_))
            })
        ));
    }

    /// A local service wraps the ordinary request in its dispatch grant (ADR 0004).
    #[test]
    fn rpc_json_wraps_a_request_in_a_dispatch_grant() {
        use muster_proto::v1::{AgentDispatchRequest, agent_dispatch_request::Action};
        let request: Req = serde_json::from_str(
            r#"{"agent_dispatch":{"action":{"create":{"grant":"svc","request":{"op_id":"o","provider":"claude","directory":"/d","prompt":"x","model":"m","effort":"high"}}}}}"#,
        )
        .unwrap();
        let Req::AgentDispatch(AgentDispatchRequest {
            action: Some(Action::Create(c)),
        }) = request
        else {
            panic!("{request:?}")
        };
        assert_eq!(c.grant, "svc");
        assert_eq!(c.request.unwrap().model, "m");
        let request: Req = serde_json::from_str(
            r#"{"agent_dispatch":{"action":{"send":{"grant":"svc","request":{"op_id":"o","session":"s","text":"/compact"}}}}}"#,
        )
        .unwrap();
        assert!(matches!(
            request,
            Req::AgentDispatch(AgentDispatchRequest {
                action: Some(Action::Send(_))
            })
        ));
        let request: Req = serde_json::from_str(
            r#"{"agent_dispatch":{"action":{"grant":{"name":"svc","providers":["claude","codex"],"roots":["/d"],"ttl_seconds":86400}}}}"#,
        )
        .unwrap();
        assert!(matches!(
            request,
            Req::AgentDispatch(AgentDispatchRequest {
                action: Some(Action::Grant(_))
            })
        ));
        assert!(
            serde_json::from_str::<Req>(
                r#"{"agent_dispatch":{"action":{"send":{"grant":"svc","sesion":"s"}}}}"#
            )
            .is_err()
        );
    }
}
