//! The Network service: create, invite, join, approve, remove, scopes and
//! policy. Every mutation authors a roster entry (or answers a pairing) and
//! persists it; the link learns of it through the shared roster.

use std::collections::BTreeSet;
use std::net::Ipv4Addr;
use std::sync::Arc;

use muster_core::roster::{Author, DeviceUpdate, NetworkAccessMode, Role};
use muster_core::{DeviceId, Invite, LocalPolicy, PortRule, Proto, Scope};
use muster_net::pair::Verdict;
use muster_proto::v1;

use crate::{Daemon, Error, kind_str};

pub const DEFAULT_CIDR: (Ipv4Addr, u8) = (Ipv4Addr::new(192, 168, 13, 0), 24);
pub const DEFAULT_INVITE_TTL: u64 = 600;

impl Daemon {
    pub fn readdress_network(
        &self,
        cidr: &str,
        addresses: &std::collections::HashMap<String, String>,
    ) -> Result<(), Error> {
        let cidr = parse_cidr(cidr)?;
        let addresses = addresses
            .iter()
            .map(|(id, ip)| {
                Ok((
                    DeviceId::from_hex(id).map_err(|e| Error::Invalid(e.to_string().into()))?,
                    ip.parse::<Ipv4Addr>()
                        .map_err(|e| Error::Invalid(e.to_string().into()))?,
                ))
            })
            .collect::<Result<std::collections::BTreeMap<_, _>, Error>>()?;
        let entry = {
            let roster = self.roster().read().unwrap();
            let entry = Author {
                roster: &roster,
                signer: self.signer().as_ref(),
            }
            .readdress(cidr, addresses)?;
            let mut checked = roster.clone();
            checked.insert(entry.clone())?;
            entry
        };
        // Persist before publication so a successful migration survives restart.
        self.store().append_entries(std::slice::from_ref(&entry))?;
        self.node().publish(entry.clone())?;
        self.persist(&[entry]);
        self.stop_stale_vnet();
        Ok(())
    }
    pub async fn set_network_access_mode(&self, mode: NetworkAccessMode) -> Result<(), Error> {
        let snapshot = self.roster().read().unwrap().state().clone();
        if !snapshot.is_admin(&self.device_id()) {
            return Err(Error::Unauthorized(muster_agent::display!(
                daemon_errors::ONLY_NETWORK_ADMIN_CAN_CHOOSE_ACCESS
            )));
        }
        if snapshot.network_access == Some(mode) {
            return Ok(());
        }
        let checks = async {
            for member in snapshot.active_members() {
                let peer = member.record.device_id;
                if peer != self.device_id() {
                    muster_net::scope_compat::probe_network_access(&self.node(), peer).await?;
                }
            }
            Ok::<_, muster_net::Error>(())
        };
        if !matches!(
            tokio::time::timeout(std::time::Duration::from_secs(10), checks).await,
            Ok(Ok(()))
        ) {
            return Err(Error::Unavailable(muster_agent::display!(
                daemon_errors::ALL_PAIRED_DEVICES_MUST_ONLINE_SUPPORT
            )));
        }
        let entry = {
            let roster = self.roster().read().unwrap();
            if roster.state() != &snapshot {
                return Err(Error::Conflict(muster_agent::display!(
                    daemon_errors::MEMBERSHIP_CHANGED_DURING_COMPATIBILITY_CHECKS_R
                )));
            }
            Author {
                roster: &roster,
                signer: self.signer().as_ref(),
            }
            .set_network_access(mode)?
        };
        let published = self.node().publish_if_current(entry, &snapshot, |entry| {
            self.store()
                .append_entries(std::slice::from_ref(entry))
                .map(|_| ())
                .map_err(|error| muster_net::Error::Io(error.to_string()))
        })?;
        if !published {
            return Err(Error::Conflict(muster_agent::display!(
                daemon_errors::MEMBERSHIP_CHANGED_DURING_COMPATIBILITY_CHECKS_R
            )));
        }
        let _ = self.changed.send(());
        Ok(())
    }

    /// This device is an active member of a network.
    pub fn has_network(&self) -> bool {
        let roster = self.roster().read().unwrap();
        !roster.is_empty() && roster.state().active(&self.device_id()).is_some()
    }

    /// A roster this device was removed from is dropped before it creates
    /// or joins again (clean re-pair, D2).
    fn drop_dead_roster(&self) -> Result<(), Error> {
        let dead = {
            let roster = self.roster().read().unwrap();
            !roster.is_empty() && roster.state().active(&self.device_id()).is_none()
        };
        if dead {
            log::info!("dropping the roster this device was removed from");
            self.store().clear_roster()?;
            *self.roster().write().unwrap() = muster_core::roster::Roster::new();
            let _ = self.changed.send(());
        }
        Ok(())
    }

    pub(crate) fn local_network_status(&self) -> v1::NetworkStatus {
        let mut status = self.network_status();
        self.desktop_permissions.project(self, &mut status);
        status
    }

    pub fn network_status(&self) -> v1::NetworkStatus {
        let node = self.node();
        let peers = node.peers();
        let me = self.device_id();
        let roster = self.roster().read().unwrap();
        let state = roster.state();
        let members = state
            .active_members()
            .map(|m| {
                let peer = peers.iter().find(|p| p.id == m.record.device_id);
                let build = if m.record.device_id == me {
                    Some(node.build())
                } else {
                    peer.and_then(|p| p.build.clone())
                };
                let mut view = v1::MemberView {
                    device_id: m.record.device_id.to_hex(),
                    fingerprint: m.record.device_id.fingerprint(),
                    name: m.record.name.clone(),
                    kind: kind_str(m.record.kind).into(),
                    role: match m.record.role {
                        Role::Admin => "admin".into(),
                        Role::Member => "member".into(),
                    },
                    vip: m.record.vip.map(|v| v.to_string()).unwrap_or_default(),
                    scopes: m.record.scopes.iter().map(|s| s.to_string()).collect(),
                    is_self: m.record.device_id == me,
                    // Online from evidence: a link lost inside its retries
                    // is not a disconnection (muster_net::presence).
                    connected: peer.is_some_and(|p| p.presence.online()),
                    presence: peer
                        .map(|p| p.presence.as_str().to_owned())
                        .unwrap_or_default(),
                    connection_status: peer
                        .map(|p| p.connection_status.clone())
                        .unwrap_or_default(),
                    path: peer
                        .and_then(|p| p.path.as_ref())
                        .map(|path| {
                            if path.direct.is_some() {
                                "direct"
                            } else {
                                "relay"
                            }
                        })
                        .unwrap_or("")
                        .into(),
                    rtt_ms: peer
                        .and_then(|p| p.rtt)
                        .map(|d| d.as_millis() as u32)
                        .unwrap_or(0),
                    version: build
                        .as_ref()
                        .map(|b| b.version.clone())
                        .unwrap_or_default(),
                    commit: build.map(|b| b.commit).unwrap_or_default(),
                    presence_enrolled: m.joined_at.and_then(|id| {
                        if m.record.kind == muster_core::DeviceKind::Phone {
                            return None;
                        }
                        let original = match &roster.get(&id)?.body {
                            muster_core::Body::Genesis { creator, .. } => creator,
                            muster_core::Body::Add(record) => record,
                            _ => return None,
                        };
                        original
                            .presence_key
                            .is_none()
                            .then_some(m.record.presence_key.is_some())
                    }),
                    desktop_access: 0,
                    link: String::new(),
                };
                view.link = link_label(&view);
                view
            })
            .collect();
        v1::NetworkStatus {
            has_network: !roster.is_empty() && state.active(&me).is_some(),
            access_mode: state.network_access_mode().as_str().into(),
            network_id: roster.network_id().map(|n| n.to_hex()).unwrap_or_default(),
            name: state.name.clone(),
            vnet_cidr: state
                .vnet_cidr
                .map(|(ip, bits)| format!("{ip}/{bits}"))
                .unwrap_or_default(),
            self_id: me.to_hex(),
            members,
            relay: format!("{:?}", node.relay_state()).to_ascii_lowercase(),
            reflected_addr: node.reflected().map(|a| a.to_string()).unwrap_or_default(),
            pending_joins: self.pending.lock().unwrap().len() as u32,
        }
    }

    pub fn device_state(&self) -> v1::DeviceState {
        let vip = self
            .roster()
            .read()
            .unwrap()
            .state()
            .active(&self.device_id())
            .and_then(|m| m.record.vip)
            .map(|v| v.to_string())
            .unwrap_or_default();
        let (manual_locked_use_owner, manual_locked_use_nonce, manual_locked_use_active) =
            self.locked_use.manual_status();
        let (desktop_host_available, desktop_viewer_available) =
            crate::desktop_session::available();
        v1::DeviceState {
            desktop_host_available,
            desktop_viewer_available,
            manual_locked_use_owner,
            manual_locked_use_nonce,
            manual_locked_use_active,
            locked: self.platform().locked(),
            on_console: self.platform().on_console(),
            covered: self.covered(),
            blackout: self.blackout.as_ref().map(|b| b.view()),
            iterm2_automation: {
                #[cfg(target_os = "macos")]
                {
                    // Never waits on iTerm2 (ADR 0018).
                    muster_platform::macos::automation::iterm_status().into()
                }
                #[cfg(not(target_os = "macos"))]
                {
                    String::new()
                }
            },
            iterm2_api_available: self
                .terminals()
                .any(|t| t.source() == "iterm2" && t.available()),
            terminal_source: self
                .terminal()
                .map(|t| t.source().to_owned())
                .unwrap_or_default(),
            ghostty_automation: {
                #[cfg(target_os = "macos")]
                {
                    if self.terminals().any(|t| t.source() == "ghostty") {
                        muster_platform::macos::ghostty::status().into()
                    } else {
                        String::new()
                    }
                }
                #[cfg(not(target_os = "macos"))]
                {
                    String::new()
                }
            },
            locked_use_setup: if cfg!(target_os = "macos") {
                match self.plugin_setup.load(std::sync::atomic::Ordering::Relaxed) {
                    1 => "checking",
                    2 if std::path::Path::new(
                        "/Library/Security/SecurityAgentPlugins/MusterLockedUse.bundle",
                    )
                    .is_dir() =>
                    {
                        "ready"
                    }
                    2 | 3 => "needs_installation",
                    _ => "unavailable",
                }
                .into()
            } else {
                String::new()
            },
            screen_recording: {
                #[cfg(target_os = "macos")]
                {
                    if muster_platform::macos::screen_recording::allowed() {
                        "granted".to_string()
                    } else {
                        "missing".to_string()
                    }
                }
                #[cfg(not(target_os = "macos"))]
                {
                    String::new()
                }
            },
            accessibility: match self.platform().accessibility() {
                None => String::new(),
                Some(true) => "granted".into(),
                Some(false) => "missing".into(),
            },
            // As the desk input adapter read them for musterd itself
            // (ADR 0017; input-spec R102).
            input_monitoring: crate::desk::device_permission(self, |p| p.input_monitoring),
            post_event: crate::desk::device_permission(self, |p| p.post_event),
            vip,
            vnet_up: self.vnet().is_some(),
            can_retry_vnet: self.can_retry_vnet(),
            relay: format!("{:?}", self.node().relay_state()).to_ascii_lowercase(),
            uptime_secs: self.uptime_secs(),
        }
    }

    pub fn device_info(&self) -> v1::DeviceInfo {
        let id = self.device_id();
        let mut services = Vec::new();
        if cfg!(target_os = "macos") {
            services.push("locked.device.v1".to_string());
        }
        // Only while the desk service runs with an adapter that takes
        // visitors: the macOS input adapter, or a test adapter (ADR 0017).
        if self.desk.advertises() {
            services.push(muster_proto::DESK.to_string());
        }
        if self.agent().is_some() {
            services.push("agent".to_string());
            #[cfg(any(unix, windows))]
            services.push(muster_proto::TERMINAL_RUN_HISTORY.to_string());
            if self.agent().is_some_and(|a| a.cli_source().is_ok()) {
                services.push("agent.orca.v1".to_string());
                #[cfg(any(target_os = "macos", windows))]
                services.push(muster_proto::CLI_GATEWAY.to_string());
                services.push(muster_proto::CLI_MODEL_OPTIONS.to_string());
                services.push(muster_proto::CLI_CREATE_MODEL.to_string());
                services.extend(
                    muster_core::apps::NATIVE_CLIS
                        .iter()
                        .map(|c| format!("agent.{}.v1", c.provider)),
                );
            }
            // Older clients need this runtime capability to show Orca controls.
            // Each operation still requires the receiver's permission.
            services.push(muster_proto::ORCA_IDE_CONTROL.to_string());
            // Folder names for a new session's directory (ADR 0020).
            services.push(muster_proto::AGENT_DIRECTORIES.to_string());
            // Problem reports about this device's sessions (ADR 0022).
            if self.config.report_url.is_some() {
                services.push(muster_proto::REPORTS.to_string());
            }
            services.push("agent.side_chat.v1".to_string());
            services.push("agent.attachments".to_string());
            services.push("agent.send.status.v1".to_string());
            services.push("agent.handoff.v1".to_string());
            services.push("agent.send.confirm.v1".to_string());
            services.push("agent.questions.v1".to_string());
            // A send or side chat on a session whose process exited is
            // resumed, not refused as ended (ADR 0007).
            services.push(muster_proto::AGENT_SEND_EXITED.to_string());
            if crate::agent_bridge::drives_desktop(self.platform().as_ref()) {
                // Desktop Chat mode (Claude / ChatGPT apps through Accessibility).
                services.push("agent.chat".to_string());
                services.push("agent.chat.catalog.v1".to_string());
                services.push("agent.chat.dots.v1".to_string());
                services.push("agent.chat.options".to_string());
                #[cfg(windows)]
                services.push("agent.chat.interactive.v1".to_string());
            }
            // What desktop agent sessions take beyond a prompt here (ADR
            // 0005): everything, or on a Windows host the answers to a
            // Codex thread's question cards.
            services.extend(
                crate::handler::HOST_SERVICES
                    .iter()
                    .map(|service| service.to_string()),
            );
            if cfg!(target_os = "macos") {
                services.push("agent.options.v1".to_string());
                services.push("agent.completion.v1".to_string());
                services.push("agent.chat.locked.v1".to_string());
                services.push("agent.approvals.locked.v1".to_string());
                // Remote desktop (Code mode) session creation (ADR 0007).
                services.push("agent.native_create.v1".to_string());
                // Its model and effort, chosen before the first message (ADR 0007).
                services.push("agent.native_create.options.v1".to_string());
                services.push(muster_proto::ORCA_AGENT_CREATE.to_string());
                if self
                    .config
                    .agent
                    .as_ref()
                    .is_some_and(|agent| agent.deepseek_home.is_some())
                {
                    services.push(muster_proto::DSH_CREATE.to_string());
                }
                // Only where Orca keeps its data, so a Mac without Orca is
                // not offered for it (ADR 0011).
                if self
                    .config
                    .agent
                    .as_ref()
                    .is_some_and(|agent| agent.orca.home.is_some())
                {
                    services.push(muster_proto::ORCA_IDE_CREATE.to_string());
                }
            }
        }
        if self.terminal().is_some() {
            services.push("terminal".to_string());
            services.push("terminal.create.locked.v1".to_string());
        }
        #[cfg(any(windows, target_os = "macos"))]
        services.push(crate::desktop_session::FIXED_KEYBOARD_SERVICE.to_string());
        services.push("presence.enrollment.v1".to_string());
        services.push("roster.multica.v1".to_string());
        if cfg!(target_os = "macos") && self.agent().is_some() {
            services.push("multica.service.v1".to_string());
        }
        services.push("forward".to_string());
        if self.vnet().is_some() {
            services.push("vnet".to_string());
        }
        v1::DeviceInfo {
            device_id: id.to_hex(),
            fingerprint: id.fingerprint(),
            name: self.name(),
            kind: kind_str(self.kind()).into(),
            version: self.build().version,
            commit: self.build().commit,
            platform: std::env::consts::OS.into(),
            state: Some(self.device_state()),
            services,
            relay: self.relay_text().unwrap_or_default(),
            key_backend: self.signer().backend().into(),
            key_label: key_label(self.signer().backend()).into(),
        }
    }

    pub async fn create_network(self: &Arc<Self>, name: &str, cidr: &str) -> Result<(), Error> {
        if self.kind().controlled_only() {
            return Err(Error::Invalid(muster_agent::display!(
                daemon_errors::CONTROLLED_ONLY_LINUX_DEVICE_CANNOT_CREATE
            )));
        }
        if self.has_network() {
            return Err(Error::Conflict(muster_agent::display!(
                daemon_errors::DEVICE_ALREADY_NETWORK
            )));
        }
        self.drop_dead_roster()?;
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::Invalid(muster_agent::display!(
                daemon_errors::NETWORK_NAME_REQUIRED
            )));
        }
        let cidr = if cidr.trim().is_empty() {
            DEFAULT_CIDR
        } else {
            parse_cidr(cidr)?
        };
        let record = self.own_record();
        let entry = {
            let roster = self.roster().read().unwrap();
            Author {
                roster: &roster,
                signer: self.signer().as_ref(),
            }
            .genesis(name, cidr, record)?
        };
        // Through the node like every other entry: it learns the vnet prefix
        // (never a direct-path candidate) and deposits the genesis in the
        // relay mailbox.
        self.node().publish(entry.clone())?;
        self.persist(&[entry]);
        log::info!("created network {name} ({}/{})", cidr.0, cidr.1);
        if self.config.vnet {
            self.maybe_start_vnet().await;
        }
        Ok(())
    }

    pub fn make_invite(&self, ttl_secs: u32) -> Result<Invite, Error> {
        let (network_id, name) = {
            let roster = self.roster().read().unwrap();
            let Some(network_id) = roster.network_id() else {
                return Err(Error::NoNetwork);
            };
            (network_id, roster.state().name.clone())
        };
        if !self
            .roster()
            .read()
            .unwrap()
            .state()
            .is_admin(&self.device_id())
        {
            return Err(Error::Unauthorized(muster_agent::display!(
                daemon_errors::ONLY_ADMIN_CAN_INVITE
            )));
        }
        let Some(relay) = self.relay_text() else {
            return Err(Error::Invalid(muster_agent::display!(
                daemon_errors::NO_RELAY_CONFIGURED_START_MUSTERD_RELAY
            )));
        };
        let ttl = if ttl_secs == 0 {
            DEFAULT_INVITE_TTL
        } else {
            ttl_secs as u64
        };
        let invite = Invite::new(network_id, &name, self.signer().public_key(), &relay, ttl);
        self.node().open_invite(invite.clone());
        *self.invite.lock().unwrap() = Some(invite.clone());
        Ok(invite)
    }

    /// Joins by invite text; `progress` is told each phase.
    pub async fn join(
        self: &Arc<Self>,
        invite_text: &str,
        device_name: &str,
        device_kind: &str,
        progress: &(dyn Fn(v1::join_progress::Phase, String) + Send + Sync),
    ) -> Result<(), Error> {
        if self.has_network() {
            return Err(Error::Conflict(muster_agent::display!(
                daemon_errors::DEVICE_ALREADY_NETWORK
            )));
        }
        self.drop_dead_roster()?;
        let invite = Invite::decode(invite_text.trim()).map_err(|e| {
            Error::Invalid(muster_agent::display!(daemon_errors::INVITE_INVALID, e = e))
        })?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if invite.expired(now) {
            return Err(Error::Invalid(muster_agent::display!(
                daemon_errors::INVITE_HAS_EXPIRED
            )));
        }
        let kind = if device_kind.is_empty() {
            self.kind()
        } else {
            crate::parse_kind(device_kind).ok_or_else(|| {
                Error::Invalid(muster_agent::display!(
                    daemon_errors::KIND_MUST_DESKTOP_PHONE_SERVER
                ))
            })?
        };
        if let Some(fixed) = self.config.fixed_kind
            && kind != fixed
        {
            return Err(Error::Invalid(muster_agent::display!(
                daemon_errors::LINUX_JOIN_FIXED,
                kind = crate::kind_str(fixed)
            )));
        }
        self.set_identity_labels(device_name, kind);
        if self.relay_text().as_deref() != Some(invite.relay.as_str()) {
            progress(
                v1::join_progress::Phase::Connecting,
                format!("connecting to relay {}", invite.relay),
            );
            self.restart_node(&invite.relay).await?;
        }
        progress(
            v1::join_progress::Phase::Connecting,
            format!("reaching {}", invite.admin_id.short()),
        );
        let record = self.own_record();
        // Pairing has no separate "waiting" callback: the admin's approval
        // is what completes it, so report that phase once we are connected.
        progress(
            v1::join_progress::Phase::WaitingApproval,
            "waiting for the admin to approve".into(),
        );
        let node = self.node();
        node.join(&invite, record).await?;
        let all: Vec<_> = self.roster().read().unwrap().entries().cloned().collect();
        self.persist(&all);
        progress(
            v1::join_progress::Phase::Joined,
            format!("joined {}", invite.network_name),
        );
        if self.config.vnet {
            self.maybe_start_vnet().await;
        }
        Ok(())
    }

    pub fn pending_joins(&self) -> v1::PendingJoins {
        let pending = self.pending.lock().unwrap();
        let mut joins: Vec<_> = pending
            .values()
            .map(|p| v1::PendingJoin {
                invite_id: hex::encode(p.candidate.invite_id),
                device_id: p.candidate.record.device_id.to_hex(),
                fingerprint: p.candidate.record.device_id.fingerprint(),
                name: p.candidate.record.name.clone(),
                kind: kind_str(p.candidate.record.kind).into(),
            })
            .collect();
        joins.sort_by(|a, b| a.device_id.cmp(&b.device_id));
        v1::PendingJoins { joins }
    }

    pub fn decide(
        &self,
        device_id: &str,
        approve: bool,
        scopes: &[String],
        reason: &str,
    ) -> Result<(), Error> {
        let id = DeviceId::from_hex(device_id).map_err(|e| {
            Error::Invalid(muster_agent::display!(
                daemon_errors::DEVICE_ID_INVALID,
                e = e
            ))
        })?;
        let mut pending = self.pending.lock().unwrap();
        let Some(join) = pending.get(&id) else {
            return Err(Error::NotFound(muster_agent::display!(
                daemon_errors::NO_PENDING_JOIN,
                device = id.short()
            )));
        };
        // Validate before consuming the pending request, so an unsupported
        // grant can be corrected without making the device pair again.
        let approved_record = if approve {
            let mut record = join.candidate.record.clone();
            if !scopes.is_empty() {
                record.scopes = parse_scopes(scopes)?;
            }
            // A Linux device serves and never acts: it joins with no access
            // to other devices, whatever the approval offered (ADR 0003).
            if record.kind.controlled_only() {
                record.scopes.clear();
            }
            if record
                .scopes
                .iter()
                .any(|s| matches!(s, Scope::MulticaView | Scope::MulticaControl))
            {
                return Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::JOIN_WITHOUT_MULTICA_PERMISSIONS_THEN_GRANT
                )));
            }
            if record.scopes.iter().any(Scope::is_desktop)
                && join.candidate.version < muster_net::pair::VERSION
            {
                return Err(Error::Unavailable(muster_agent::display!(
                    daemon_errors::UPDATE_JOINING_DEVICE_BEFORE_GRANTING_DESKTOP
                )));
            }
            Some(record)
        } else {
            None
        };
        let mut join = pending.remove(&id).expect("validated pending request");
        let reply = join.reply.take().expect("reply present until decided");
        let verdict = if let Some(record) = approved_record {
            log::info!(
                "approved {} ({}) with {:?}",
                record.name,
                id.short(),
                record.scopes
            );
            Verdict::Approve(record)
        } else {
            log::info!("rejected {}: {reason}", id.short());
            Verdict::Reject(if reason.is_empty() {
                "rejected by admin".into()
            } else {
                reason.to_string()
            })
        };
        let _ = reply.send(verdict);
        drop(pending);
        let _ = self.changed.send(());
        Ok(())
    }

    pub fn rename_member(&self, device_id: &str, name: &str) -> Result<(), Error> {
        let id = DeviceId::from_hex(device_id).map_err(|e| {
            Error::Invalid(muster_agent::display!(
                daemon_errors::DEVICE_ID_INVALID,
                e = e
            ))
        })?;
        if name.chars().any(char::is_control) {
            return Err(Error::Invalid(muster_agent::display!(
                daemon_errors::DEVICE_NAMES_CANNOT_CONTAIN_CONTROL_CHARACTERS
            )));
        }
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 128 {
            return Err(Error::Invalid(muster_agent::display!(
                daemon_errors::ENTER_DEVICE_NAME_1_128_CHARACTERS
            )));
        }
        let entry = {
            let roster = self.roster().read().unwrap();
            if !roster.state().is_admin(&self.device_id()) {
                return Err(Error::Unauthorized(muster_agent::display!(
                    daemon_errors::ONLY_NETWORK_ADMINISTRATOR_CAN_RENAME_DEVICES
                )));
            }
            let member = roster.state().active(&id).ok_or_else(|| {
                Error::NotFound(muster_agent::display!(
                    daemon_errors::DEVICE_NOT_ACTIVE_MEMBER
                ))
            })?;
            if member.record.name == name {
                return Ok(());
            }
            Author {
                roster: &roster,
                signer: self.signer().as_ref(),
            }
            .update(
                id,
                DeviceUpdate {
                    name: Some(name.into()),
                    role: None,
                    scopes: None,
                    vip: None,
                },
            )?
        };
        self.store().append_entries(std::slice::from_ref(&entry))?;
        self.node().publish(entry)?;
        let _ = self.changed.send(());
        Ok(())
    }

    pub fn remove_member(self: &Arc<Self>, device_id: &str) -> Result<(), Error> {
        let id = DeviceId::from_hex(device_id).map_err(|e| {
            Error::Invalid(muster_agent::display!(
                daemon_errors::DEVICE_ID_INVALID,
                e = e
            ))
        })?;
        if id == self.device_id() {
            return Err(Error::Invalid(muster_agent::display!(
                daemon_errors::DEVICE_CANNOT_REMOVE_ITSELF
            )));
        }
        let entry = {
            let roster = self.roster().read().unwrap();
            if roster.state().active(&id).is_none() {
                return Err(Error::NotFound(muster_agent::display!(
                    daemon_errors::NOT_ACTIVE_MEMBER_DEVICE,
                    device = id.short()
                )));
            }
            Author {
                roster: &roster,
                signer: self.signer().as_ref(),
            }
            .remove(id)?
        };
        self.node().publish(entry.clone())?;
        self.persist(&[entry]);
        log::info!("removed {}", id.short());
        Ok(())
    }

    /// Phase two: every active consumer must answer on its authenticated link.
    /// Offline or old members block new-scope issuance, even when not sharing.
    pub async fn set_scopes_checked(
        self: &Arc<Self>,
        device_id: &str,
        scopes: &[String],
        role: &str,
    ) -> Result<(), Error> {
        let parsed = parse_scopes(scopes)?;
        let multica = parsed
            .iter()
            .any(|s| matches!(s, Scope::MulticaView | Scope::MulticaControl));
        let desktop = parsed.iter().any(Scope::is_desktop);
        let snapshot = self.roster().read().unwrap().state().clone();
        // Some clients echo the current role on every scope edit. Keep
        // that edit compatible and bind the comparison to this snapshot.
        let requested = match role {
            "admin" => Some(Role::Admin),
            "member" => Some(Role::Member),
            _ => None,
        };
        let mut effective = role;
        if let Some(requested) = requested
            && let Ok(id) = DeviceId::from_hex(device_id)
            && let Some(member) = snapshot.active(&id)
        {
            if member.record.role == requested {
                effective = "";
            } else if !snapshot.can_set_role(id, requested) {
                return Err(Error::Conflict(muster_agent::display!(
                    daemon_errors::PAIRED_ADMIN_LIMIT
                )));
            }
        }
        let activate = !effective.is_empty() && !snapshot.paired_admins;
        if !multica && !desktop && role.is_empty() {
            return self.set_scopes(device_id, scopes, role);
        }
        let checks = async {
            for member in snapshot.active_members() {
                let peer = member.record.device_id;
                if peer == self.device_id() {
                    continue;
                }
                if activate {
                    muster_net::scope_compat::probe_paired_admins(&self.node(), peer)
                        .await
                        .map_err(|_| {
                            Error::Unavailable(muster_agent::display!(
                                daemon_errors::PAIRED_ADMIN_UPGRADE
                            ))
                        })?;
                }
                if desktop {
                    muster_net::scope_compat::probe_desktop(&self.node(), peer)
                        .await
                        .map_err(|_| {
                            Error::Unavailable(muster_agent::display!(
                                daemon_errors::ALL_ACTIVE_MEMBERS_MUST_SUPPORT_DESKTOP
                            ))
                        })?;
                }
                if !multica {
                    continue;
                }
                muster_net::scope_compat::probe(&self.node(), peer)
                    .await
                    .map_err(|_| {
                        Error::Unavailable(muster_agent::display!(
                            daemon_errors::ALL_ACTIVE_MEMBERS_MUST_CONNECTED_SUPPORT
                        ))
                    })?;
            }
            Ok::<_, Error>(())
        };
        tokio::time::timeout(std::time::Duration::from_secs(10), checks)
            .await
            .map_err(|_| {
                Error::Unavailable(muster_agent::display!(
                    daemon_errors::MEMBERS_ONLINE_AND_UPGRADED
                ))
            })??;
        self.set_scopes_inner(device_id, scopes, effective, Some(&snapshot))
    }

    pub fn set_scopes(
        self: &Arc<Self>,
        device_id: &str,
        scopes: &[String],
        role: &str,
    ) -> Result<(), Error> {
        self.set_scopes_inner(device_id, scopes, role, None)
    }

    fn set_scopes_inner(
        self: &Arc<Self>,
        device_id: &str,
        scopes: &[String],
        role: &str,
        compatibility: Option<&muster_core::roster::State>,
    ) -> Result<(), Error> {
        let parsed = parse_scopes(scopes)?;
        if parsed.contains(&Scope::MulticaControl) && !parsed.contains(&Scope::MulticaView) {
            return Err(Error::Invalid(muster_agent::display!(
                daemon_errors::MULTICA_CONTROL_ALSO_REQUIRES_MULTICA_VIEW
            )));
        }
        if parsed
            .iter()
            .any(|s| s.is_desktop() || matches!(s, Scope::MulticaView | Scope::MulticaControl))
            && compatibility.is_none()
        {
            return Err(Error::Unavailable(muster_agent::display!(
                daemon_errors::PERMISSION_ISSUANCE_REQUIRES_NETWORK_COMPATIBILI
            )));
        }
        let id = DeviceId::from_hex(device_id).map_err(|e| {
            Error::Invalid(muster_agent::display!(
                daemon_errors::DEVICE_ID_INVALID,
                e = e
            ))
        })?;
        let role = match role {
            "" => None,
            "admin" => Some(Role::Admin),
            "member" => Some(Role::Member),
            other => {
                return Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::ROLE_ADMIN_OR_MEMBER,
                    role = format!("{:?}", other)
                )));
            }
        };
        let update = DeviceUpdate {
            name: None,
            role,
            scopes: Some(parse_scopes(scopes)?),
            vip: None,
        };
        let entry = {
            let roster = self.roster().read().unwrap();
            if compatibility.is_some_and(|snapshot| snapshot != roster.state()) {
                return Err(Error::Conflict(muster_agent::display!(
                    daemon_errors::MEMBERSHIP_CHANGED_DURING_COMPATIBILITY_CHECKS_R
                )));
            }
            if roster.state().active(&id).is_none() {
                return Err(Error::NotFound(muster_agent::display!(
                    daemon_errors::NOT_ACTIVE_MEMBER_DEVICE,
                    device = id.short()
                )));
            }
            Author {
                roster: &roster,
                signer: self.signer().as_ref(),
            }
            .update(id, update)?
        };
        if let Some(expected) = compatibility {
            if !self.node().publish_if_current(entry, expected, |e| {
                self.store()
                    .append_entries(std::slice::from_ref(e))
                    .map(|_| ())
                    .map_err(|error| muster_net::Error::Io(error.to_string()))
            })? {
                return Err(Error::Conflict(muster_agent::display!(
                    daemon_errors::MEMBERSHIP_CHANGED_DURING_COMPATIBILITY_CHECKS
                )));
            }
            let _ = self.changed.send(());
        } else {
            self.node().publish(entry.clone())?;
            self.persist(&[entry]);
        }
        Ok(())
    }

    pub fn policy_view(&self) -> v1::Policy {
        let policy = self.policy().read().unwrap();
        let mut view = Self::writable_policy(&policy);
        view.desk = Some(Box::new(crate::desk::view(&policy.desk, self.desk.held())));
        view
    }

    fn writable_policy(policy: &LocalPolicy) -> v1::Policy {
        v1::Policy {
            open_ports: policy.open_ports.iter().map(port_rule_str).collect(),
            allow_locked_control: policy.allow_locked_control,
            ax_allowlist: policy.ax_allowlist.clone(),
            offer_agent: policy.offer_agent,
            offer_terminal: policy.offer_terminal,
            offer_tasks: policy.offer_tasks,
            offer_network: policy.offer_network,
            service_grants: Some(crate::service_access::view(&policy.service_grants)),
            web_window: policy.web_window.as_ref().map(|window| v1::WebWindow {
                origin: window.origin.clone(),
            }),
            desk: None,
            standing: Some(v1::StandingUnlock {
                enabled: policy.standing.enabled,
                delay_seconds: policy.standing.delay_secs,
            }),
        }
    }

    /// The policy as `principal` may read it. This Mac's desk grants are its
    /// owner's alone (ADR 0017): every other member, a network admin
    /// included, reads them as absent, as it cannot ask for `DeskStatus`.
    pub fn policy_view_for(&self, principal: muster_rpc::Principal) -> v1::Policy {
        let mut view = self.policy_view();
        if principal != muster_rpc::Principal::Local {
            view.desk = None;
        }
        view
    }

    pub fn set_policy(&self, view: &v1::Policy) -> Result<(), Error> {
        self.set_policy_if_current(view, None)
    }

    pub(crate) fn set_policy_if_current(
        &self,
        view: &v1::Policy,
        expected: Option<&v1::Policy>,
    ) -> Result<(), Error> {
        let roster = self.roster().read().unwrap();
        let mut current = self.policy().write().unwrap();
        if let Some(expected) = expected {
            let mut baseline = expected.clone();
            baseline.desk = None;
            if Self::writable_policy(&current) != baseline {
                return Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::POLICY_CHANGED_BEFORE_SAVE
                )));
            }
        }
        let mut service_grants = view
            .service_grants
            .as_ref()
            .map(crate::service_access::parse)
            .transpose()?
            .unwrap_or_else(|| current.service_grants.clone());
        if !view
            .service_grants
            .as_ref()
            .is_some_and(|g| g.manages_desktop)
        {
            service_grants.desktop = current.service_grants.desktop.clone();
        }
        let desktop_changed = service_grants.desktop != current.service_grants.desktop;
        let mut desktop_pairings = current.desktop_pairings.clone();
        if desktop_changed {
            let assigned: BTreeSet<_> = service_grants
                .desktop
                .iter()
                .flat_map(|g| &g.rules)
                .flat_map(|r| r.devices.iter().copied())
                .collect();
            desktop_pairings.retain(|id, _| assigned.contains(id));
            for peer in assigned {
                if let std::collections::btree_map::Entry::Vacant(entry) =
                    desktop_pairings.entry(peer)
                {
                    let pairing = muster_core::policy::DesktopPairing::current(
                        roster.state(),
                        self.device_id(),
                        peer,
                    )
                    .ok_or_else(|| {
                        Error::Invalid(muster_agent::display!(
                            daemon_errors::ASSIGN_CURRENT_PAIRED_VIEWING_DEVICE
                        ))
                    })?;
                    entry.insert(pairing);
                }
            }
        }
        let policy = LocalPolicy {
            desktop_pairings,
            open_ports: view
                .open_ports
                .iter()
                .map(|s| parse_port_rule(s))
                .collect::<Result<_, _>>()?,
            allow_locked_control: view.allow_locked_control,
            ax_allowlist: view.ax_allowlist.clone(),
            offer_agent: view.offer_agent,
            offer_terminal: view.offer_terminal,
            offer_tasks: view.offer_tasks,
            offer_network: view.offer_network.or(current.offer_network),
            service_grants,
            web_window: view
                .web_window
                .as_ref()
                .map(|window| -> Result<_, Error> {
                    // Refused here rather than logged later: whoever sets the
                    // policy is the one who can correct it.
                    window
                        .origin
                        .parse::<muster_web::Origin>()
                        .map_err(|error| {
                            Error::Invalid(muster_agent::display!(
                                daemon_errors::WEB_WINDOW_FAILED,
                                error = error
                            ))
                        })?;
                    Ok(muster_core::policy::WebWindow {
                        origin: window.origin.clone(),
                    })
                })
                .transpose()?,
            offer_multica: current.offer_multica,
            multica_workspaces: current.multica_workspaces.clone(),
            // Desk grants are written only through DeskRequest (ADR 0017): a
            // whole-policy save, whatever its copy says, keeps the stored ones
            // and leaves the desk lease generation alone.
            desk: current.desk.clone(),
            // Absent keeps the stored one; the delay is kept in range.
            standing: view.standing.as_ref().map_or(current.standing, |standing| {
                muster_core::StandingUnlock {
                    enabled: standing.enabled,
                    delay_secs: standing.delay_seconds.clamp(
                        muster_core::StandingUnlock::MIN_DELAY_SECS,
                        muster_core::StandingUnlock::MAX_DELAY_SECS,
                    ),
                }
            }),
        };
        self.store().set_policy(&policy)?;
        if desktop_changed {
            self.desktop_permissions.changed();
        }
        *current = policy;
        let _ = self.changed.send(());
        Ok(())
    }

    /// Opens, moves or closes the web window so that it matches the policy.
    /// Called when the daemon starts and whenever the policy changes.
    pub async fn sync_web_window(&self) -> Result<(), Error> {
        let wanted = self.policy().read().unwrap().web_window.clone();
        let mut held = self.web.lock().await;
        let Some(wanted) = wanted else {
            if held.take().is_some() {
                log::info!("web window closed");
            }
            return Ok(());
        };
        let origin = wanted
            .origin
            .parse::<muster_web::Origin>()
            .map_err(|error| Error::Invalid(error.to_string().into()))?;
        if held.as_ref().is_some_and(|open| open.origin() == &origin) {
            return Ok(());
        }
        // The old window holds its socket until it is dropped.
        held.take();
        // The browser fetches, not the daemon: the session for the site is
        // the person's, held in Chrome (ADR 0024).
        let upstream = crate::web::Browser::new(muster_browser::socket_in(&self.config.dir));
        let window =
            muster_web::Window::open(origin, &crate::web::socket_in(&self.config.dir), upstream)
                .await
                .map_err(|error| {
                    Error::Unavailable(muster_agent::display!(
                        daemon_errors::WEB_WINDOW_FAILED,
                        error = error
                    ))
                })?;
        *held = Some(Arc::new(window));
        Ok(())
    }
}

/// The link as a member list shows it: "direct · 12 ms", "relay",
/// "connecting", "not connected"; nothing for this device.
fn link_label(member: &v1::MemberView) -> String {
    if member.is_self {
        return String::new();
    }
    match member.presence.as_str() {
        "reconnecting" => return "reconnecting".into(),
        "offline" => return "offline".into(),
        "unreachable" => return "unreachable".into(),
        "local_offline" => return "this device is offline".into(),
        _ => {}
    }
    if !member.connected {
        return if member.connection_status.is_empty() {
            "not connected".into()
        } else {
            member.connection_status.clone()
        };
    }
    let path = if member.path.is_empty() {
        "connected"
    } else {
        member.path.as_str()
    };
    if member.rtt_ms > 0 {
        format!("{path} · {} ms", member.rtt_ms)
    } else {
        path.into()
    }
}

/// How a signer backend is shown.
fn key_label(backend: &str) -> &str {
    match backend {
        "sep" => "Secure Enclave",
        "tpm" if cfg!(windows) => "Windows TPM",
        "tpm" => "TPM 2.0",
        "soft" => "software (development)",
        "platform" => "platform keystore",
        "" => "not reported",
        other => other,
    }
}

pub fn parse_cidr(text: &str) -> Result<(Ipv4Addr, u8), Error> {
    let (ip, bits) = text.trim().split_once('/').ok_or_else(|| {
        Error::Invalid(muster_agent::display!(
            daemon_errors::CIDR_MUST_LOOK_LIKE_192_168
        ))
    })?;
    let ip: Ipv4Addr = ip
        .parse()
        .map_err(|_| Error::Invalid(muster_agent::display!(daemon_errors::CIDR_BAD_ADDRESS)))?;
    let bits: u8 = bits
        .parse()
        .map_err(|_| Error::Invalid(muster_agent::display!(daemon_errors::CIDR_BAD_PREFIX)))?;
    if !(8..=30).contains(&bits) {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::CIDR_PREFIX_MUST_BETWEEN_8_30
        )));
    }
    Ok((ip, bits))
}

pub fn parse_scopes(scopes: &[String]) -> Result<BTreeSet<Scope>, Error> {
    scopes
        .iter()
        .map(|s| {
            s.parse::<Scope>().map_err(|e| {
                Error::Invalid(muster_agent::display!(
                    daemon_errors::SCOPE_INVALID,
                    scope = format!("{:?}", s),
                    e = e
                ))
            })
        })
        .collect()
}

pub fn parse_port_rule(text: &str) -> Result<PortRule, Error> {
    let (proto, port) = text.trim().split_once('/').ok_or_else(|| {
        Error::Invalid(muster_agent::display!(
            daemon_errors::PORT_RULE_TCP22_UDP,
            rule = format!("{:?}", text)
        ))
    })?;
    let proto = match proto.to_ascii_lowercase().as_str() {
        "tcp" => Proto::Tcp,
        "udp" => Proto::Udp,
        "any" | "*" => Proto::Any,
        _ => {
            return Err(Error::Invalid(muster_agent::display!(
                daemon_errors::PORT_RULE_PROTO,
                rule = format!("{:?}", text)
            )));
        }
    };
    let port = match port {
        "*" | "" => None,
        p => Some(p.parse::<u16>().map_err(|_| {
            Error::Invalid(muster_agent::display!(
                daemon_errors::PORT_RULE_BAD_PORT,
                rule = format!("{:?}", text)
            ))
        })?),
    };
    Ok(PortRule { proto, port })
}

pub fn port_rule_str(rule: &PortRule) -> String {
    let proto = match rule.proto {
        Proto::Tcp => "tcp",
        Proto::Udp => "udp",
        Proto::Any => "any",
    };
    match rule.port {
        Some(port) => format!("{proto}/{port}"),
        None => format!("{proto}/*"),
    }
}

#[cfg(test)]
mod label_tests {
    use super::*;

    #[tokio::test]
    async fn conditional_policy_save_rejects_stale_settings_without_overwriting() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = crate::DaemonConfig::new(dir.path());
        config.listen = false;
        config.agent = None;
        config.cloud = false;
        config.bind = "127.0.0.1:0".parse().unwrap();
        let daemon = Daemon::start_with(
            config,
            Arc::new(crate::DefaultPlatform),
            Some(Arc::new(muster_core::SoftSigner::generate())),
        )
        .await
        .unwrap();
        let mut before = daemon.policy_view();
        let mut current = before.clone();
        current.offer_terminal = !before.offer_terminal;
        before.desk = None;
        daemon
            .set_policy_if_current(&current, Some(&before))
            .unwrap();
        let mut stale = before.clone();
        stale.offer_agent = !before.offer_agent;
        assert!(daemon.set_policy_if_current(&stale, Some(&before)).is_err());
        assert_eq!(daemon.policy_view(), current);
        current.offer_tasks = !current.offer_tasks;
        daemon.set_policy(&current).unwrap();
        assert_eq!(daemon.policy_view(), current);
        daemon.shutdown().await;
    }

    #[test]
    fn member_links_read_as_the_lists_show_them() {
        let member = |is_self, connected, path: &str, rtt_ms, status: &str| v1::MemberView {
            is_self,
            connected,
            path: path.into(),
            rtt_ms,
            connection_status: status.into(),
            ..Default::default()
        };
        assert_eq!(link_label(&member(true, true, "direct", 3, "")), "");
        assert_eq!(
            link_label(&member(false, true, "direct", 12, "")),
            "direct · 12 ms"
        );
        assert_eq!(link_label(&member(false, true, "relay", 0, "")), "relay");
        assert_eq!(link_label(&member(false, true, "", 0, "")), "connected");
        assert_eq!(
            link_label(&member(false, false, "", 0, "connecting")),
            "connecting"
        );
        assert_eq!(
            link_label(&member(false, false, "", 0, "")),
            "not connected"
        );
        assert_eq!(
            key_label("tpm"),
            if cfg!(windows) {
                "Windows TPM"
            } else {
                "TPM 2.0"
            }
        );
        assert_eq!(key_label("sep"), "Secure Enclave");
        assert_eq!(key_label(""), "not reported");
    }
}
