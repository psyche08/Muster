//! The one authorization function (ARCHITECTURE §3.4):
//!
//!   allowed = roster.active(subject)
//!           && the applicable member scope or target-owned grant allows it
//!           && local_policy.allows(permission, target_state)
//!           && (!permission.high_risk || presence_proof)
//!
//! Service streams, forward streams and the vnet packet filter all call it.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::identity::DeviceId;
use crate::roster::{NetworkAccessMode, Role, State};
use crate::scope::{Proto, Scope};

/// What one request asks of its caller. The roster holds `Scope`s; this is
/// the question put to them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Permission {
    /// A desktop app's chats from `provider`; `None` asks for any provider
    /// (a listing, filtered per provider afterwards).
    Chat {
        provider: Option<String>,
    },
    /// Coding-agent sessions from `provider`; `None` asks for any provider.
    /// `control` sends, answers and interrupts.
    Agent {
        provider: Option<String>,
        control: bool,
    },
    Terminal {
        control: bool,
    },
    Desktop {
        mouse: bool,
    },
    Browser {
        control: bool,
    },
    Multica {
        workspace: Option<String>,
        control: bool,
    },
    LockedControl,
    NetworkAdmin,
    Net {
        proto: Proto,
        port: u16,
    },
    /// Keyboard-and-mouse sharing between Macs (ADR 0426). No roster scope
    /// grants it: only this Mac's own [`DeskPolicy`] entry for the subject,
    /// bound to the pairing it was stored under.
    Desk(DeskRight),
}

/// What a desk member may do on this Mac (ADR 0426).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeskRight {
    /// Keyboard and pointer, while this Mac is unlocked.
    Input,
    /// Placing the pointer on this Mac while it is locked, never typing.
    /// Derived from [`DeskGrant::input`]; it has no switch of its own.
    PointerPlacement,
    Clipboard,
    /// Brightness and dimming of this Mac's displays.
    Displays,
}

impl fmt::Display for DeskRight {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            DeskRight::Input => "input",
            DeskRight::PointerPlacement => "pointer",
            DeskRight::Clipboard => "clipboard",
            DeskRight::Displays => "displays",
        })
    }
}

impl Permission {
    /// High-risk permissions need an additional proof at use time (§3.4).
    /// Administering the network is the one that still does: the prompt
    /// belongs to joining and to changing who may do what. `locked.control`
    /// left this set in ADR 0120 — the admin's grant at join is its
    /// authorization, and the requesting device has already authenticated
    /// its own user.
    pub fn high_risk(&self) -> bool {
        matches!(self, Permission::NetworkAdmin)
    }

    /// Whether a member with `scopes` and `role` holds this permission.
    pub fn granted(&self, scopes: &BTreeSet<Scope>, role: Role) -> bool {
        let has = |scope: Scope| scopes.contains(&scope);
        match self {
            Permission::Chat { provider } => {
                module_grants(scopes, Scope::Chats, provider, Scope::chat_provider)
            }
            Permission::Agent { provider, control } => {
                module_grants(scopes, Scope::Agents, provider, Scope::agent_provider)
                    || (has(Scope::Agents)
                        && legacy_cli_grants(
                            scopes.iter().filter_map(Scope::agent_provider),
                            provider.as_deref(),
                        ))
                    || has(if *control {
                        Scope::AgentControl
                    } else {
                        Scope::AgentView
                    })
            }
            Permission::Terminal { control } => {
                has(Scope::Terminals)
                    || has(if *control {
                        Scope::TerminalControl
                    } else {
                        Scope::TerminalView
                    })
            }
            Permission::Desktop { mouse } => {
                has(Scope::DesktopMouse) || (!mouse && has(Scope::DesktopView))
            }
            Permission::Browser { control } => has(if *control {
                Scope::BrowserControl
            } else {
                Scope::BrowserView
            }),
            Permission::Multica { control, .. } => {
                has(Scope::MulticaView) && (!control || has(Scope::MulticaControl))
            }
            Permission::LockedControl => has(Scope::LockedControl),
            Permission::NetworkAdmin => role == Role::Admin || has(Scope::NetworkAdmin),
            Permission::Net { proto, port } => {
                let wanted = Scope::Net {
                    proto: *proto,
                    port: Some(*port),
                };
                scopes.iter().any(|s| s.covers(&wanted))
            }
            // Receiver-owned only: no scope, admin role included, grants it.
            Permission::Desk(_) => false,
        }
    }
}

/// A module's provider scopes count only under its device-level switch;
/// `None` asks whether any provider is on.
/// A signed pre-split aggregate covered only the two native workers. A
/// narrower explicit native selection for this subject supersedes it.
fn legacy_cli_grants<'a>(held: impl Iterator<Item = &'a str>, wanted: Option<&str>) -> bool {
    let Some(wanted) = wanted else { return false };
    if wanted != "orca" && crate::apps::native_cli(wanted).is_none() {
        return false;
    }
    let mut legacy = false;
    let mut explicit = false;
    for provider in held {
        legacy |= provider == "orca";
        explicit |= crate::apps::native_cli(provider).is_some();
    }
    if wanted == "orca" {
        legacy || explicit
    } else {
        legacy && !explicit
    }
}

fn module_grants(
    scopes: &BTreeSet<Scope>,
    switch: Scope,
    wanted: &Option<String>,
    provider_of: fn(&Scope) -> Option<&str>,
) -> bool {
    scopes.contains(&switch)
        && scopes
            .iter()
            .filter_map(provider_of)
            .any(|held| wanted.as_deref().is_none_or(|p| p == held))
}

impl fmt::Display for Permission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let verb = |control: bool| if control { "control" } else { "view" };
        match self {
            Permission::Chat { provider: None } => f.write_str("chats"),
            Permission::Chat { provider: Some(p) } => write!(f, "chats:{p}"),
            Permission::Agent {
                provider: None,
                control,
            } => write!(f, "agents ({})", verb(*control)),
            Permission::Agent {
                provider: Some(p),
                control,
            } => write!(f, "agents:{p} ({})", verb(*control)),
            Permission::Terminal { control } => write!(f, "terminals ({})", verb(*control)),
            Permission::Desktop { mouse } => f.write_str(if *mouse {
                "desktop.mouse"
            } else {
                "desktop.view"
            }),
            Permission::Browser { control } => write!(f, "browser.{}", verb(*control)),
            Permission::Multica { control, .. } => write!(f, "multica.{}", verb(*control)),
            Permission::LockedControl => f.write_str("locked.control"),
            Permission::NetworkAdmin => f.write_str("network.admin"),
            Permission::Net { proto, port } => write!(
                f,
                "{}",
                Scope::Net {
                    proto: *proto,
                    port: Some(*port)
                }
            ),
            Permission::Desk(right) => write!(f, "desk.{right}"),
        }
    }
}

/// Receiver-owned rules. Absence of a category preserves its legacy grants.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceGrants {
    pub agents: Option<GrantSet>,
    pub terminals: Option<GrantSet>,
    pub network: Option<GrantSet>,
    pub desktop: Option<GrantSet>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrantSet {
    pub all_devices: bool,
    pub rules: Vec<DeviceGrant>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceGrant {
    #[serde(default)]
    pub keyboard: bool,
    pub scope: Scope,
    pub devices: BTreeSet<DeviceId>,
}

impl ServiceGrants {
    fn for_permission(&self, wanted: &Permission) -> Option<&GrantSet> {
        match wanted {
            Permission::Agent { .. } => self.agents.as_ref(),
            Permission::Terminal { .. } => self.terminals.as_ref(),
            Permission::Net { .. } => self.network.as_ref(),
            Permission::Desktop { .. } => self.desktop.as_ref(),
            _ => None,
        }
    }
}

impl GrantSet {
    fn allows(&self, subject: &DeviceId, wanted: &Permission, mode: NetworkAccessMode) -> bool {
        self.all_devices
            || matches!(wanted, Permission::Agent { provider, .. } if legacy_cli_grants(
                self.rules.iter().filter(|r| r.devices.contains(subject)).filter_map(|r| r.scope.agent_provider()),
                provider.as_deref(),
            ))
            || self.rules.iter().any(|rule| {
                if !rule.devices.contains(subject) {
                    return false;
                }
                match (&rule.scope, wanted) {
                    (Scope::DesktopMouse, Permission::Desktop { .. })
                    | (Scope::DesktopView, Permission::Desktop { mouse: false })
                    | (Scope::Agents, Permission::Agent { .. })
                    | (Scope::Terminals, Permission::Terminal { .. })
                    | (Scope::TerminalView, Permission::Terminal { control: false })
                    | (Scope::TerminalControl, Permission::Terminal { control: true }) => true,
                    (Scope::AgentProvider(granted), Permission::Agent { provider, .. }) => {
                        provider.as_ref().is_none_or(|wanted| wanted == granted)
                    }
                    (
                        Scope::Net {
                            proto: Proto::Any,
                            port: None,
                        },
                        Permission::Net { .. },
                    ) => true,
                    (scope @ Scope::Net { .. }, Permission::Net { proto, port })
                        if mode == NetworkAccessMode::Advanced =>
                    {
                        scope.covers(&Scope::Net {
                            proto: *proto,
                            port: Some(*port),
                        })
                    }
                    _ => false,
                }
            })
    }
}

/// This machine's own say over what it offers. Local configuration, never
/// part of the roster.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalPolicy {
    /// Ports reachable over vnet and forward; empty means none.
    pub open_ports: Vec<PortRule>,
    /// None retains the stored port offer; Basic uses an explicit offer as a switch.
    #[serde(default)]
    pub offer_network: Option<bool>,
    #[serde(default)]
    pub service_grants: ServiceGrants,
    /// Pair admissions attached to explicitly assigned desktop viewers.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub desktop_pairings: std::collections::BTreeMap<DeviceId, DesktopPairing>,
    pub allow_locked_control: bool,
    /// Bundle identifiers the AX controller may drive.
    pub ax_allowlist: Vec<String>,
    pub offer_agent: bool,
    pub offer_terminal: bool,
    /// Whether this machine offers itself as an external task scheduler's
    /// runtime (`muster acp`, ADR 0009). Unlike the two above it starts off:
    /// it admits work this machine's owner did not start, so it is a decision
    /// the owner makes rather than a default they inherit.
    #[serde(default)]
    pub offer_tasks: bool,
    /// Local-owner-only, default-off Multica sharing. Empty workspace set offers nothing.
    #[serde(default)]
    pub offer_multica: bool,
    #[serde(default)]
    pub multica_workspaces: BTreeSet<String>,
    /// The web window (ADR 0049): the one foreign origin this machine serves
    /// on a loopback port, for members with no route to it. `None` is off,
    /// which is how a machine starts — it carries somebody else's site, so
    /// the owner says which one, if any.
    #[serde(default)]
    pub web_window: Option<WebWindow>,
    /// Keyboard-and-mouse sharing (ADR 0426). Written only through the
    /// local owner's desk requests; a whole-policy save carries it over.
    #[serde(default)]
    pub desk: DeskPolicy,
}

/// This Mac's own say over keyboard-and-mouse sharing (ADR 0426). It never
/// replicates: each Mac decides who may come in.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "StoredDeskPolicy")]
pub struct DeskPolicy {
    /// The owner's choice for "Share keyboard and mouse on this Mac"
    /// (ADR 0450). `None`, never chosen, is on: sharing is on by default,
    /// and admits nobody until the owner adds a Mac. Read it through
    /// [`DeskPolicy::enabled`]; write it through [`DeskPolicy::choose`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sharing: Option<bool>,
    pub follow_desk_locks: bool,
    pub allow_relay: bool,
    /// The sender's master switch for its own clipboard; never widens a grant.
    pub send_clipboard: bool,
    /// One entry per Mac allowed in, added one by one by this Mac's owner.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub grants: BTreeMap<DeviceId, DeskGrant>,
    /// Why sharing stopped by itself (a sticky local stop the owner clears).
    /// It keeps sharing off whatever `sharing` says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped_reason: Option<String>,
    /// Which interface this Mac's desk uses (ADR 0452), as
    /// `muster desk options --interface` stores it: `thunderbolt`, `wifi`,
    /// `ethernet`, `peerlink` or a BSD name. `None` is `auto`, the default,
    /// and is never stored. Read it through [`DeskPolicy::interface_choice`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interface: Option<String>,
}

/// [`DeskPolicy`] as stored, with the switch builds before ADR 0450 wrote.
#[derive(Default, Deserialize)]
#[serde(default)]
struct StoredDeskPolicy {
    sharing: Option<bool>,
    /// The switch before ADR 0450. It started off and every policy save
    /// wrote it, so a `false` there may never have been chosen.
    enabled: Option<bool>,
    follow_desk_locks: bool,
    allow_relay: bool,
    send_clipboard: bool,
    grants: BTreeMap<DeviceId, DeskGrant>,
    stopped_reason: Option<String>,
    interface: Option<String>,
}

impl From<StoredDeskPolicy> for DeskPolicy {
    /// Reads the switch written before ADR 0450 once (ADR 0450): an off
    /// with entries stored was very likely the owner's and stays off; an
    /// off with no entry, or an on, reads as never chosen. A stop stored
    /// then was written only while sharing was on, so it reads as the stop
    /// of an owner's on and stays sticky.
    fn from(stored: StoredDeskPolicy) -> Self {
        let sharing = match (stored.sharing, stored.enabled) {
            (Some(chosen), _) => Some(chosen),
            (None, None) => None,
            (None, Some(_)) if stored.stopped_reason.is_some() => Some(true),
            (None, Some(false)) if !stored.grants.is_empty() => Some(false),
            (None, Some(_)) => None,
        };
        DeskPolicy {
            sharing,
            follow_desk_locks: stored.follow_desk_locks,
            allow_relay: stored.allow_relay,
            send_clipboard: stored.send_clipboard,
            grants: stored.grants,
            stopped_reason: stored.stopped_reason,
            // An `auto` written by hand reads as the default it is.
            interface: stored
                .interface
                .filter(|text| !text.is_empty() && text != AUTO_INTERFACE),
        }
    }
}

/// [`DeskPolicy::interface`]'s default (ADR 0452).
pub const AUTO_INTERFACE: &str = "auto";

/// What one member may do on this Mac.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeskGrant {
    /// Keyboard and mouse; while this Mac is locked, pointer placement only.
    pub input: bool,
    pub clipboard: bool,
    /// Brightness and dimming of this Mac's displays.
    pub displays: bool,
    /// The pairing the entry was stored under. A member removed and added
    /// again, or a new network, voids the entry until the owner adds it
    /// again.
    pub pairing: DesktopPairing,
}

impl DeskGrant {
    /// A new entry's rights (owner decision 12): keyboard and mouse on,
    /// clipboard and displays off.
    pub fn new_entry(pairing: DesktopPairing) -> Self {
        Self {
            input: true,
            clipboard: false,
            displays: false,
            pairing,
        }
    }

    fn holds(&self, right: DeskRight) -> bool {
        match right {
            DeskRight::Input | DeskRight::PointerPlacement => self.input,
            DeskRight::Clipboard => self.clipboard,
            DeskRight::Displays => self.displays,
        }
    }
}

impl DeskPolicy {
    /// The interface this Mac's desk uses, as the owner chose it (ADR
    /// 0452): `auto` unless the owner chose another.
    pub fn interface_choice(&self) -> &str {
        self.interface.as_deref().unwrap_or(AUTO_INTERFACE)
    }

    /// Stores the owner's interface choice, already checked and in its
    /// canonical form; `auto` is stored as nothing. Whether it changed.
    pub fn set_interface(&mut self, choice: &str) -> bool {
        let next = (choice != AUTO_INTERFACE && !choice.is_empty()).then(|| choice.to_string());
        let changed = self.interface != next;
        self.interface = next;
        changed
    }

    /// "Share keyboard and mouse on this Mac" as stored (ADR 0450): on
    /// unless the owner turned it off or it stopped by itself.
    pub fn enabled(&self) -> bool {
        self.stopped_reason.is_none() && self.sharing != Some(false)
    }

    /// Whether this Mac shares now: [`DeskPolicy::enabled`], except that
    /// while the owner never chose, `held` (Flowbar's Universal Control
    /// runs) turns it off for as long as it lasts, with nothing written
    /// (ADR 0450).
    pub fn shares(&self, held: bool) -> bool {
        self.enabled() && !(held && self.sharing.is_none())
    }

    /// Records the owner's choice. Either choice clears a stop that came by
    /// itself: an off is the owner's from then on. Whether anything changed.
    pub fn choose(&mut self, on: bool) -> bool {
        let changed = self.sharing != Some(on) || self.stopped_reason.is_some();
        self.sharing = Some(on);
        self.stopped_reason = None;
        changed
    }

    /// Stops sharing by itself with `reason`, a sticky stop until the owner
    /// turns sharing on; the owner's choice is left as it is. Only sharing
    /// that is on stops. Whether it was on.
    pub fn stop(&mut self, reason: &str) -> bool {
        if !self.enabled() {
            return false;
        }
        self.stopped_reason = Some(reason.into());
        true
    }

    /// The local half of a desk decision, for a subject whose entry and
    /// pairing `authorize` has already checked. `allow_locked_control` plays
    /// no part: it must never let keys into a locked Mac.
    fn allows(&self, right: DeskRight, grant: &DeskGrant, target: &TargetState) -> bool {
        let sharing = self.shares(target.held) && target.run_active && !target.covered;
        grant.holds(right)
            && match right {
                DeskRight::Input | DeskRight::Clipboard => sharing && !target.locked,
                DeskRight::PointerPlacement => sharing && target.locked,
                // Locked handling is per display operation; a restore has
                // its own access path.
                DeskRight::Displays => !target.covered,
            }
    }
}

/// One origin this machine's browser fetches for members who cannot reach it.
/// Opening the window and letting a member through stay two decisions: the
/// member also needs `browser.view` to read through it and `browser.control`
/// to act, both under `offer_agent` and, while locked, `allow_locked_control`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebWindow {
    /// Scheme, host and port, no path: "https://example.test".
    pub origin: String,
}

impl Default for LocalPolicy {
    fn default() -> Self {
        Self {
            open_ports: vec![PortRule {
                proto: Proto::Tcp,
                port: Some(22),
            }],
            offer_network: None,
            service_grants: ServiceGrants::default(),
            desktop_pairings: Default::default(),
            allow_locked_control: false,
            // Every other app is allowed explicitly per target, not by default.
            ax_allowlist: vec![
                crate::apps::CLAUDE.bundle_id.into(),
                crate::apps::CODEX.bundle_id.into(),
            ],
            offer_agent: true,
            offer_terminal: true,
            offer_tasks: false,
            offer_multica: false,
            multica_workspaces: BTreeSet::new(),
            web_window: None,
            desk: DeskPolicy::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortRule {
    pub proto: Proto,
    /// `None` opens every port of the protocol.
    pub port: Option<u16>,
}

impl PortRule {
    pub fn matches(&self, proto: Proto, port: u16) -> bool {
        self.proto.covers(proto) && self.port.is_none_or(|p| p == port)
    }
}

impl LocalPolicy {
    pub fn port_open(&self, proto: Proto, port: u16) -> bool {
        self.open_ports.iter().any(|rule| rule.matches(proto, port))
    }

    /// `desk` is the subject's desk entry, looked up and pairing-checked by
    /// `authorize`; it is read only for `Permission::Desk`.
    fn allows(
        &self,
        wanted: &Permission,
        target: &TargetState,
        mode: NetworkAccessMode,
        desk: Option<&DeskGrant>,
    ) -> bool {
        // Desk rights return before the locked tail below.
        if let Permission::Desk(right) = wanted {
            return desk.is_some_and(|grant| self.desk.allows(*right, grant, target));
        }
        // Chats are desktop apps' own conversations, offered with Agent Halo.
        let offered = match wanted {
            Permission::Chat { .. } | Permission::Agent { .. } | Permission::Browser { .. } => {
                self.offer_agent
            }
            Permission::Desktop { .. } => !target.locked,
            Permission::Terminal { .. } => self.offer_terminal,
            Permission::Multica { workspace, .. } => {
                self.offer_multica
                    && !self.multica_workspaces.is_empty()
                    && workspace
                        .as_ref()
                        .is_none_or(|id| self.multica_workspaces.contains(id))
            }
            Permission::LockedControl => self.allow_locked_control,
            Permission::NetworkAdmin => true,
            Permission::Net { proto, port } => match self.offer_network {
                Some(false) => false,
                Some(true) if mode == NetworkAccessMode::Basic => true,
                _ => self.port_open(*proto, *port),
            },
            // Answered above.
            Permission::Desk(_) => false,
        };
        offered
            && (!target.locked
                || wanted.high_risk()
                || matches!(wanted, Permission::Net { .. })
                || self.allow_locked_control)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopPairing {
    pub network: crate::roster::EntryHash,
    pub host: crate::roster::EntryHash,
    pub viewer: crate::roster::EntryHash,
}

impl DesktopPairing {
    pub fn current(state: &State, host: DeviceId, peer: DeviceId) -> Option<Self> {
        let viewer = state.active(&peer)?;
        if peer == host
            || !matches!(
                viewer.record.kind,
                crate::roster::DeviceKind::Desktop | crate::roster::DeviceKind::Phone
            )
        {
            return None;
        }
        Some(Self {
            network: state.network_id?,
            host: state.active(&host)?.joined_at?,
            viewer: viewer.joined_at?,
        })
    }
}

/// What the target machine is doing right now, as far as authorization cares.
/// The defaults refuse every desk right, so callers that never ask for one
/// (the vnet filter, forwards) leave the desk fields alone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TargetState {
    pub locked: bool,
    /// The privacy cover, Locked Use or the blackout is up. Read by desk
    /// rights only: any of them makes this Mac unavailable to the desk.
    pub covered: bool,
    /// This machine's own id, which a desk entry's pairing is checked
    /// against. `None` refuses every desk right.
    pub host: Option<DeviceId>,
    /// This Mac's desk run register is active. False refuses keyboard,
    /// pointer placement and clipboard.
    pub run_active: bool,
    /// Flowbar's Universal Control runs on this Mac (ADR 0450). While the
    /// owner never chose to share, true refuses keyboard, pointer placement
    /// and clipboard, as sharing off does ([`DeskPolicy::shares`]).
    pub held: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    Allow,
    /// Allowed once a presence proof for this operation verifies.
    NeedsPresence,
    Deny(&'static str),
}

impl Decision {
    pub fn is_allow(&self) -> bool {
        matches!(self, Decision::Allow)
    }
}

pub fn authorize(
    state: &State,
    subject: &DeviceId,
    wanted: &Permission,
    policy: &LocalPolicy,
    target: &TargetState,
) -> Decision {
    let Some(member) = state.active(subject) else {
        return Decision::Deny("not an active member");
    };
    // Linux devices are controlled only: they serve, never act (ADR 0404).
    // The kind comes from the admin-signed roster, not from the caller.
    if member.record.kind.controlled_only() {
        return Decision::Deny("a controlled-only device cannot act on other devices");
    }
    if let Permission::Desk(_) = wanted {
        return authorize_desk(state, subject, member, wanted, policy, target);
    }
    let is_network = matches!(wanted, Permission::Net { .. });
    let mode = if is_network {
        state.network_access_mode()
    } else {
        NetworkAccessMode::Basic
    };
    let grants = policy.service_grants.for_permission(wanted);
    let member_granted = || {
        if is_network && mode == NetworkAccessMode::Basic {
            member.record.scopes.contains(&Scope::ALL_NET)
        } else {
            wanted.granted(&member.record.scopes, member.record.role)
        }
    };
    if (is_network || grants.is_none()) && !member_granted() {
        return Decision::Deny("scope not granted");
    }
    if matches!(wanted, Permission::Desktop { .. })
        && grants.is_some_and(|g| g.all_devices)
        && member.record.kind != crate::roster::DeviceKind::Desktop
    {
        return Decision::Deny("blanket desktop access covers desktops only");
    }
    if grants.is_some_and(|grants| !grants.allows(subject, wanted, mode)) {
        return Decision::Deny("device not assigned to this service");
    }
    if !policy.allows(wanted, target, mode, None) {
        return Decision::Deny("refused by local policy");
    }
    if wanted.high_risk() {
        return Decision::NeedsPresence;
    }
    Decision::Allow
}

/// The desk branch (ADR 0426): neither a scope nor `service_grants` can
/// grant it, and there is no blanket rule. Only this Mac's entry for the
/// subject, stored under the subject's current pairing with this Mac.
fn authorize_desk(
    state: &State,
    subject: &DeviceId,
    member: &crate::roster::Member,
    wanted: &Permission,
    policy: &LocalPolicy,
    target: &TargetState,
) -> Decision {
    // Phones and controlled-only devices are never desk members.
    if member.record.kind != crate::roster::DeviceKind::Desktop {
        return Decision::Deny("desk members are desktops only");
    }
    let Some(host) = target.host else {
        return Decision::Deny("desk access needs this device's identity");
    };
    let Some(grant) = policy.desk.grants.get(subject) else {
        return Decision::Deny("this device has not added the member");
    };
    if DesktopPairing::current(state, host, *subject) != Some(grant.pairing) {
        return Decision::Deny("the member was added under an earlier pairing");
    }
    if !policy.allows(wanted, target, NetworkAccessMode::Basic, Some(grant)) {
        return Decision::Deny("refused by local policy");
    }
    Decision::Allow
}

/// Convenience for the vnet packet filter and forward streams.
pub fn authorize_port(
    state: &State,
    subject: &DeviceId,
    policy: &LocalPolicy,
    proto: Proto,
    port: u16,
) -> Decision {
    authorize(
        state,
        subject,
        &Permission::Net { proto, port },
        policy,
        &TargetState::default(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::{HwSigner, SoftSigner};

    #[test]
    fn multica_is_independent_default_off_and_workspace_scoped() {
        let view = Permission::Multica {
            workspace: Some("workspace-a".into()),
            control: false,
        };
        let control = Permission::Multica {
            workspace: Some("workspace-a".into()),
            control: true,
        };
        let (roster, peer) = roster_with(&["multica.view"]);
        let mut policy = LocalPolicy::default();
        assert!(
            !authorize(
                roster.state(),
                &peer,
                &view,
                &policy,
                &TargetState::default()
            )
            .is_allow()
        );
        policy.offer_multica = true;
        assert!(
            !authorize(
                roster.state(),
                &peer,
                &view,
                &policy,
                &TargetState::default()
            )
            .is_allow()
        );
        policy.multica_workspaces.insert("workspace-a".into());
        assert!(
            authorize(
                roster.state(),
                &peer,
                &view,
                &policy,
                &TargetState::default()
            )
            .is_allow()
        );
        assert!(
            !authorize(
                roster.state(),
                &peer,
                &control,
                &policy,
                &TargetState::default()
            )
            .is_allow()
        );
        let other = Permission::Multica {
            workspace: Some("workspace-b".into()),
            control: false,
        };
        assert!(
            !authorize(
                roster.state(),
                &peer,
                &other,
                &policy,
                &TargetState::default()
            )
            .is_allow()
        );
        for scopes in [
            vec!["agents", "agents:deepseek", "network.admin"],
            vec!["multica.control"],
        ] {
            let (roster, peer) = roster_with(&scopes);
            assert!(
                !authorize(
                    roster.state(),
                    &peer,
                    &view,
                    &policy,
                    &TargetState::default()
                )
                .is_allow()
            );
            assert!(
                !authorize(
                    roster.state(),
                    &peer,
                    &control,
                    &policy,
                    &TargetState::default()
                )
                .is_allow()
            );
        }
        let (roster, peer) = roster_with(&["multica.view", "multica.control"]);
        assert!(
            authorize(
                roster.state(),
                &peer,
                &control,
                &policy,
                &TargetState::default()
            )
            .is_allow()
        );
    }

    /// Serving an external scheduler's tasks admits work this machine's owner
    /// did not start, so it waits to be switched on. The two services that
    /// only expose what the owner is already doing stay on.
    #[test]
    fn offering_this_machine_as_a_task_runtime_is_off_by_default() {
        let policy = LocalPolicy::default();
        assert!(!policy.offer_tasks);
        assert!(policy.offer_agent);
        assert!(policy.offer_terminal);
    }

    /// The window reuses the browser's own permission, so the browser's lock
    /// rule is the window's: viewing or acting while the screen is locked
    /// needs the owner to have offered control while locked.
    #[test]
    fn a_locked_machine_lends_its_browser_only_with_locked_control_on() {
        let (roster, phone) = roster_with(&["browser.view"]);
        let mut policy = LocalPolicy::default();
        assert!(policy.web_window.is_none());
        policy.web_window = Some(WebWindow {
            origin: "https://example.test".into(),
        });
        let read = Permission::Browser { control: false };
        let locked = TargetState {
            locked: true,
            ..TargetState::default()
        };

        assert!(
            authorize(
                roster.state(),
                &phone,
                &read,
                &policy,
                &TargetState::default()
            )
            .is_allow()
        );
        assert_eq!(
            authorize(roster.state(), &phone, &read, &policy, &locked),
            Decision::Deny("refused by local policy")
        );
        policy.allow_locked_control = true;
        assert!(authorize(roster.state(), &phone, &read, &policy, &locked).is_allow());
    }

    /// A stored policy written before the field existed must read as off, not
    /// as missing-and-therefore-whatever.
    #[test]
    fn a_policy_stored_without_the_field_reads_as_not_offering() {
        let stored = serde_json::json!({
            "open_ports": [],
            "allow_locked_control": false,
            "ax_allowlist": [],
            "offer_agent": true,
            "offer_terminal": true,
        });
        let policy: LocalPolicy = serde_json::from_value(stored).expect("older policy still loads");
        assert!(!policy.offer_tasks);
        assert!(policy.web_window.is_none());
    }

    /// CatDesk was removed (ADR 0447). A policy and a roster written while
    /// it was supported still load, and what they say of it is ignored: its
    /// allowlist entry names no app, its grants match no app, and every
    /// other provider keeps its answer.
    #[test]
    fn a_removed_app_left_in_a_stored_policy_and_roster_is_ignored() {
        assert!(crate::apps::app("catdesk").is_none());
        assert!(crate::apps::provider("catdesk").is_none());
        assert!(
            crate::apps::APPS
                .iter()
                .all(|app| app.bundle_id != "com.catpaw.cowork")
        );
        let (roster, phone) = roster_with(&["agents", "agents:codex", "agents:catdesk"]);
        let stored = serde_json::json!({
            "open_ports": [],
            "allow_locked_control": false,
            "ax_allowlist": [
                "com.anthropic.claudefordesktop",
                "com.openai.codex",
                "com.catpaw.cowork",
            ],
            "offer_agent": true,
            "offer_terminal": true,
            "service_grants": {
                "agents": {
                    "all_devices": false,
                    "rules": [
                        {"scope": "agents:catdesk", "devices": [phone]},
                        {"scope": "agents:codex", "devices": [phone]},
                    ],
                },
            },
        });
        let policy: LocalPolicy =
            serde_json::from_value(stored).expect("a policy naming CatDesk still loads");
        let saved = serde_json::to_value(&policy).unwrap();
        assert_eq!(
            serde_json::from_value::<LocalPolicy>(saved).unwrap(),
            policy
        );
        let decide = |wanted: &Permission| {
            authorize(
                roster.state(),
                &phone,
                wanted,
                &policy,
                &TargetState::default(),
            )
        };
        assert_eq!(decide(&agent(Some("codex"), true)), Decision::Allow);
        assert_eq!(decide(&agent(None, false)), Decision::Allow);
        assert!(!decide(&agent(Some("claude"), false)).is_allow());
    }

    use crate::roster::{Author, DeviceKind, DeviceRecord, Roster};
    use std::net::Ipv4Addr;

    /// A roster whose admin added one phone holding `scopes`.
    fn roster_with(scopes: &[&str]) -> (Roster, DeviceId) {
        let admin = SoftSigner::generate();
        let phone = SoftSigner::generate();
        let mut roster = Roster::new();
        let genesis = Author {
            roster: &roster,
            signer: &admin,
        }
        .genesis(
            "home",
            (Ipv4Addr::new(192, 168, 14, 0), 24),
            DeviceRecord::new(admin.public_key(), "a", DeviceKind::Desktop),
        )
        .unwrap();
        roster.insert(genesis).unwrap();
        let mut record = DeviceRecord::new(phone.public_key(), "p", DeviceKind::Phone);
        record
            .scopes
            .extend(scopes.iter().map(|s| s.parse::<Scope>().unwrap()));
        let add = Author {
            roster: &roster,
            signer: &admin,
        }
        .add(record)
        .unwrap();
        roster.insert(add).unwrap();
        (roster, phone.public_key().device_id())
    }

    /// ADR 0404: a Linux device is refused as a subject whatever its record
    /// holds and whatever the target's own service rules allow.
    #[test]
    fn controlled_only_subject_is_always_refused() {
        let (roster, _) = roster_with(&[]);
        let linux = SoftSigner::generate();
        let id = linux.public_key().device_id();
        // Role and scopes as an older admin could have signed them.
        let mut record = DeviceRecord::new(linux.public_key(), "spark", DeviceKind::Server);
        record.role = Role::Admin;
        record.scopes = ["net:*", "terminals", "agents", "network.admin"]
            .iter()
            .map(|s| s.parse().unwrap())
            .collect();
        let mut state = roster.state().clone();
        let hash = crate::roster::EntryHash([7; 32]);
        state.members.insert(
            id,
            crate::roster::Member {
                joined_at: Some(hash),
                record,
                removed: false,
                defined_by: hash,
                last_update: (9, hash),
                presence_epoch: None,
            },
        );
        let mut policy = LocalPolicy {
            open_ports: vec![PortRule {
                proto: Proto::Tcp,
                port: None,
            }],
            ..LocalPolicy::default()
        };
        policy.service_grants.terminals = Some(GrantSet {
            all_devices: true,
            rules: Vec::new(),
        });
        for wanted in [
            Permission::Net {
                proto: Proto::Tcp,
                port: 22,
            },
            Permission::Terminal { control: true },
            agent(None, false),
            Permission::NetworkAdmin,
            Permission::LockedControl,
        ] {
            assert_eq!(
                authorize(&state, &id, &wanted, &policy, &TargetState::default()),
                Decision::Deny("a controlled-only device cannot act on other devices"),
                "{wanted}"
            );
        }
        assert!(!state.is_admin(&id));
    }

    fn agent(provider: Option<&str>, control: bool) -> Permission {
        Permission::Agent {
            provider: provider.map(str::to_string),
            control,
        }
    }

    fn chat(provider: Option<&str>) -> Permission {
        Permission::Chat {
            provider: provider.map(str::to_string),
        }
    }

    #[test]
    fn old_cli_grants_cover_only_native_workers_until_narrowed() {
        let subject = DeviceId([1; 32]);
        let other = DeviceId([2; 32]);
        for (native, codex, claude) in [
            (vec!["orca"], true, true),
            (vec!["orca", "codex-cli"], true, false),
            (vec!["claude-cli"], false, true),
            (vec![], false, false),
        ] {
            let scopes = std::iter::once(Scope::Agents)
                .chain(native.iter().map(|id| Scope::AgentProvider((*id).into())))
                .collect();
            let mut grants = GrantSet {
                all_devices: false,
                rules: native
                    .iter()
                    .map(|id| DeviceGrant {
                        scope: Scope::AgentProvider((*id).into()),
                        devices: [subject].into(),
                        keyboard: false,
                    })
                    .collect(),
            };
            grants.rules.push(DeviceGrant {
                scope: Scope::AgentProvider("claude-cli".into()),
                devices: [other].into(),
                keyboard: false,
            });
            for (name, expected) in [
                ("codex-cli", codex),
                ("claude-cli", claude),
                ("orca-ide", false),
                ("codex", false),
            ] {
                let wanted = agent(Some(name), true);
                assert_eq!(wanted.granted(&scopes, Role::Member), expected);
                assert_eq!(
                    grants.allows(&subject, &wanted, NetworkAccessMode::Basic),
                    expected
                );
            }
        }
    }

    #[test]
    fn owner_assignments_gate_service_and_selector() {
        let (roster, peer) = roster_with(&["net:*"]);
        let grant = |scope: &str| GrantSet {
            all_devices: false,
            rules: vec![DeviceGrant {
                keyboard: false,
                scope: scope.parse().unwrap(),
                devices: BTreeSet::from([peer]),
            }],
        };
        let mut policy = LocalPolicy {
            offer_network: Some(true),
            service_grants: ServiceGrants {
                agents: Some(grant("agents:codex")),
                terminals: Some(grant("terminal.view")),
                network: Some(grant("net:*")),
                ..Default::default()
            },
            ..LocalPolicy::default()
        };
        let decide = |wanted: Permission| {
            authorize(
                roster.state(),
                &peer,
                &wanted,
                &policy,
                &TargetState::default(),
            )
        };
        assert!(decide(agent(Some("codex"), true)).is_allow());
        assert!(!decide(agent(Some("claude"), false)).is_allow());
        assert!(decide(Permission::Terminal { control: false }).is_allow());
        assert!(!decide(Permission::Terminal { control: true }).is_allow());
        assert!(
            !authorize(
                roster.state(),
                &SoftSigner::generate().public_key().device_id(),
                &agent(Some("codex"), false),
                &policy,
                &TargetState::default(),
            )
            .is_allow()
        );
        assert!(authorize_port(roster.state(), &peer, &policy, Proto::Udp, 2049).is_allow());
        policy.service_grants.network = Some(grant("net:udp/2049"));
        assert!(!authorize_port(roster.state(), &peer, &policy, Proto::Udp, 2049).is_allow());

        let mut advanced = roster.state().clone();
        advanced.network_access = Some(NetworkAccessMode::Advanced);
        policy.open_ports.push(PortRule {
            proto: Proto::Udp,
            port: Some(2049),
        });
        assert!(authorize_port(&advanced, &peer, &policy, Proto::Udp, 2049).is_allow());
        assert!(!authorize_port(&advanced, &peer, &policy, Proto::Tcp, 22).is_allow());
        policy.offer_network = Some(false);
        assert!(!authorize_port(&advanced, &peer, &policy, Proto::Udp, 2049).is_allow());
    }

    #[test]
    fn scope_policy_and_presence() {
        let (roster, phone_id) = roster_with(&["agent.view", "net:tcp/22", "locked.control"]);
        let policy = LocalPolicy::default();
        let unlocked = TargetState::default();
        let locked = TargetState {
            locked: true,
            ..TargetState::default()
        };
        let decide = |wanted: &Permission, policy: &LocalPolicy, target: &TargetState| {
            authorize(roster.state(), &phone_id, wanted, policy, target)
        };

        // Legacy grants keep their meaning: agent.view reads every provider.
        assert_eq!(
            decide(&agent(Some("codex"), false), &policy, &unlocked),
            Decision::Allow
        );
        assert_eq!(
            decide(&agent(None, false), &policy, &unlocked),
            Decision::Allow
        );
        assert_eq!(
            decide(&agent(Some("codex"), true), &policy, &unlocked),
            Decision::Deny("scope not granted")
        );
        assert_eq!(
            authorize_port(roster.state(), &phone_id, &policy, Proto::Tcp, 22),
            Decision::Allow
        );
        assert_eq!(
            authorize_port(roster.state(), &phone_id, &policy, Proto::Tcp, 5900),
            Decision::Deny("scope not granted")
        );
        // Granted but the target does not open it.
        let mut strict = policy.clone();
        strict.open_ports.clear();
        assert_eq!(
            authorize_port(roster.state(), &phone_id, &strict, Proto::Tcp, 22),
            Decision::Deny("refused by local policy")
        );
        // Locked screen: viewing is fine, locked control needs the local policy.
        assert_eq!(
            decide(&agent(Some("codex"), false), &policy, &locked),
            Decision::Deny("refused by local policy")
        );
        let mut lenient = policy.clone();
        lenient.allow_locked_control = true;
        assert_eq!(
            decide(&agent(Some("codex"), false), &lenient, &locked),
            Decision::Allow
        );
        // ADR 0120: the admin's grant is the authorization; no per-operation
        // signature. Administering the network still asks.
        assert_eq!(
            decide(&Permission::LockedControl, &lenient, &locked),
            Decision::Allow
        );
        assert_eq!(
            decide(&Permission::LockedControl, &policy, &locked),
            Decision::Deny("refused by local policy")
        );
        let (admin_roster, admin_id) = roster_with(&["network.admin"]);
        assert_eq!(
            authorize(
                admin_roster.state(),
                &admin_id,
                &Permission::NetworkAdmin,
                &policy,
                &unlocked
            ),
            Decision::NeedsPresence
        );
        assert!(matches!(
            authorize(
                roster.state(),
                &SoftSigner::generate().public_key().device_id(),
                &agent(None, false),
                &policy,
                &unlocked
            ),
            Decision::Deny(_)
        ));
    }

    #[test]
    fn modules_need_their_switch_and_a_provider() {
        let policy = LocalPolicy::default();
        let unlocked = TargetState::default();

        let (roster, phone) = roster_with(&["agents", "agents:codex", "chats:claude", "terminals"]);
        let decide =
            |wanted: &Permission| authorize(roster.state(), &phone, wanted, &policy, &unlocked);
        // Agents: switch on, Codex only; view and control alike.
        assert_eq!(decide(&agent(Some("codex"), false)), Decision::Allow);
        assert_eq!(decide(&agent(Some("codex"), true)), Decision::Allow);
        assert_eq!(decide(&agent(None, false)), Decision::Allow);
        assert!(!decide(&agent(Some("claude"), false)).is_allow());
        assert!(!decide(&agent(Some("claude"), true)).is_allow());
        // Chats: a provider without the switch grants nothing.
        assert!(!decide(&chat(Some("claude"))).is_allow());
        assert!(!decide(&chat(None)).is_allow());
        // Terminals: one switch for viewing and typing.
        assert!(decide(&Permission::Terminal { control: false }).is_allow());
        assert!(decide(&Permission::Terminal { control: true }).is_allow());
        // Nothing else rides along.
        assert!(!decide(&Permission::Browser { control: false }).is_allow());
        assert!(!decide(&Permission::LockedControl).is_allow());

        // The switch alone, with every provider off, opens nothing.
        let (roster, phone) = roster_with(&["agents", "chats", "chats:chatgpt"]);
        let decide =
            |wanted: &Permission| authorize(roster.state(), &phone, wanted, &policy, &unlocked);
        assert!(!decide(&agent(None, false)).is_allow());
        assert!(!decide(&agent(Some("codex"), false)).is_allow());
        assert!(decide(&chat(Some("chatgpt"))).is_allow());
        assert!(decide(&chat(None)).is_allow());
        assert!(!decide(&chat(Some("claude"))).is_allow());
        assert!(!decide(&Permission::Terminal { control: false }).is_allow());

        // A target that stops offering agents refuses chats too.
        let mut closed = policy.clone();
        closed.offer_agent = false;
        assert_eq!(
            authorize(
                roster.state(),
                &phone,
                &chat(Some("chatgpt")),
                &closed,
                &unlocked
            ),
            Decision::Deny("refused by local policy")
        );
    }

    // ------------------------------------------------------------- desk

    const DESK: [DeskRight; 4] = [
        DeskRight::Input,
        DeskRight::PointerPlacement,
        DeskRight::Clipboard,
        DeskRight::Displays,
    ];

    /// A roster whose admin, Mac-A (the host), added Mac-B, a desktop
    /// holding `scopes`.
    fn desk_roster(scopes: &[&str]) -> (Roster, SoftSigner, DeviceRecord) {
        let host = SoftSigner::generate();
        let peer = SoftSigner::generate();
        let mut roster = Roster::new();
        let genesis = Author {
            roster: &roster,
            signer: &host,
        }
        .genesis(
            "home",
            (Ipv4Addr::new(192, 168, 14, 0), 24),
            DeviceRecord::new(host.public_key(), "Mac-A", DeviceKind::Desktop),
        )
        .unwrap();
        roster.insert(genesis).unwrap();
        let mut record = DeviceRecord::new(peer.public_key(), "Mac-B", DeviceKind::Desktop);
        record
            .scopes
            .extend(scopes.iter().map(|s| s.parse::<Scope>().unwrap()));
        let add = Author {
            roster: &roster,
            signer: &host,
        }
        .add(record.clone())
        .unwrap();
        roster.insert(add).unwrap();
        (roster, host, record)
    }

    /// Sharing on as it starts, never chosen (ADR 0450), with an entry for
    /// `peer` under its current pairing.
    fn desk_policy(state: &State, host: DeviceId, peer: DeviceId, grant: DeskGrant) -> LocalPolicy {
        let mut policy = LocalPolicy::default();
        let pairing = DesktopPairing::current(state, host, peer).unwrap();
        policy
            .desk
            .grants
            .insert(peer, DeskGrant { pairing, ..grant });
        policy
    }

    fn rights(input: bool, clipboard: bool, displays: bool) -> DeskGrant {
        DeskGrant {
            input,
            clipboard,
            displays,
            // Replaced by `desk_policy` with the current pairing.
            pairing: DesktopPairing {
                network: crate::roster::EntryHash([0; 32]),
                host: crate::roster::EntryHash([0; 32]),
                viewer: crate::roster::EntryHash([0; 32]),
            },
        }
    }

    /// This Mac taking part in the desk, unlocked and uncovered.
    fn sharing(host: DeviceId) -> TargetState {
        TargetState {
            host: Some(host),
            run_active: true,
            ..TargetState::default()
        }
    }

    fn allowed(
        state: &State,
        peer: &DeviceId,
        policy: &LocalPolicy,
        target: &TargetState,
    ) -> Vec<DeskRight> {
        DESK.into_iter()
            .filter(|right| {
                authorize(state, peer, &Permission::Desk(*right), policy, target).is_allow()
            })
            .collect()
    }

    /// Flowbar's pairing-code test has no counterpart (there is no pairing
    /// code); what replaces it is that no roster scope, role or service rule
    /// grants a desk right.
    #[test]
    fn desk_not_granted_by_any_scope() {
        let every = [
            "agents",
            "agent.control",
            "terminals",
            "desktop.mouse",
            "browser.control",
            "locked.control",
            "network.admin",
            "net:*",
        ];
        let (roster, host, record) = desk_roster(&every);
        let (host, peer) = (host.public_key().device_id(), record.device_id);
        let scopes: BTreeSet<Scope> = every.iter().map(|s| s.parse().unwrap()).collect();
        for right in DESK {
            assert!(!Permission::Desk(right).granted(&scopes, Role::Admin));
            assert!(!Permission::Desk(right).high_risk());
        }
        let blanket = || GrantSet {
            all_devices: true,
            rules: Vec::new(),
        };
        let mut policy = LocalPolicy {
            allow_locked_control: true,
            service_grants: ServiceGrants {
                agents: Some(blanket()),
                terminals: Some(blanket()),
                network: Some(blanket()),
                desktop: Some(blanket()),
            },
            ..LocalPolicy::default()
        };
        policy.desk.choose(true);
        let locked = TargetState {
            locked: true,
            ..sharing(host)
        };
        for target in [sharing(host), locked] {
            assert!(allowed(roster.state(), &peer, &policy, &target).is_empty());
        }
        // This Mac is never a member of its own desk, entry or not.
        let mut own = policy.clone();
        own.desk.grants.insert(
            host,
            DeskGrant::new_entry(DesktopPairing {
                network: roster.state().network_id.unwrap(),
                host: roster.state().active(&host).unwrap().joined_at.unwrap(),
                viewer: roster.state().active(&host).unwrap().joined_at.unwrap(),
            }),
        );
        assert!(allowed(roster.state(), &host, &own, &sharing(host)).is_empty());
    }

    /// An entry is bound to the pairing it was stored under: a member removed
    /// and added again comes back with nothing until the owner adds it again.
    #[test]
    fn desk_grant_void_on_pairing_change() {
        let (mut roster, host_key, record) = desk_roster(&[]);
        let (host, peer) = (host_key.public_key().device_id(), record.device_id);
        let policy = desk_policy(roster.state(), host, peer, rights(true, true, true));
        assert_eq!(
            allowed(roster.state(), &peer, &policy, &sharing(host)),
            [DeskRight::Input, DeskRight::Clipboard, DeskRight::Displays]
        );
        for body in ["remove", "add"] {
            let author = Author {
                roster: &roster,
                signer: &host_key,
            };
            let entry = match body {
                "remove" => author.remove(peer),
                _ => author.add(record.clone()),
            }
            .unwrap();
            roster.insert(entry).unwrap();
        }
        assert!(roster.state().active(&peer).is_some());
        for right in DESK {
            assert_eq!(
                authorize(
                    roster.state(),
                    &peer,
                    &Permission::Desk(right),
                    &policy,
                    &sharing(host)
                ),
                Decision::Deny("the member was added under an earlier pairing"),
                "{right}"
            );
        }
        // Adding it again binds the new pairing.
        let again = desk_policy(roster.state(), host, peer, rights(true, false, false));
        assert_eq!(
            allowed(roster.state(), &peer, &again, &sharing(host)),
            [DeskRight::Input]
        );
    }

    /// An invite or a pairing never arms input: without this Mac's own entry
    /// every desk right is refused, whatever else holds.
    #[test]
    fn desk_without_grant_refused() {
        let (roster, host, record) = desk_roster(&["desktop.mouse", "locked.control"]);
        let (host, peer) = (host.public_key().device_id(), record.device_id);
        let mut policy = LocalPolicy::default();
        policy.desk.choose(true);
        let other = SoftSigner::generate().public_key().device_id();
        policy.desk.grants.insert(
            other,
            DeskGrant::new_entry(DesktopPairing::current(roster.state(), host, peer).unwrap()),
        );
        for right in DESK {
            assert_eq!(
                authorize(
                    roster.state(),
                    &peer,
                    &Permission::Desk(right),
                    &policy,
                    &sharing(host)
                ),
                Decision::Deny("this device has not added the member"),
                "{right}"
            );
        }
        // A non-member is refused before any entry is looked at.
        assert_eq!(
            authorize(
                roster.state(),
                &other,
                &Permission::Desk(DeskRight::Input),
                &policy,
                &sharing(host)
            ),
            Decision::Deny("not an active member")
        );
    }

    /// Phones never hold a desk grant, even a stored one.
    #[test]
    fn desk_members_are_desktops_only() {
        let (roster, phone) = roster_with(&["desktop.mouse"]);
        let host = roster
            .state()
            .active_members()
            .find(|m| m.record.kind == DeviceKind::Desktop)
            .unwrap()
            .record
            .device_id;
        let policy = desk_policy(roster.state(), host, phone, rights(true, true, true));
        for right in DESK {
            assert_eq!(
                authorize(
                    roster.state(),
                    &phone,
                    &Permission::Desk(right),
                    &policy,
                    &sharing(host)
                ),
                Decision::Deny("desk members are desktops only"),
                "{right}"
            );
        }
    }

    /// Agent Halo's `allow_locked_control` lets agents act on a locked Mac;
    /// it must never let keys or a clipboard into one.
    #[test]
    fn desk_exempt_from_allow_locked_control() {
        let (roster, host, record) = desk_roster(&["locked.control", "terminals"]);
        let (host, peer) = (host.public_key().device_id(), record.device_id);
        let mut policy = desk_policy(roster.state(), host, peer, rights(true, true, true));
        policy.allow_locked_control = true;
        let locked = TargetState {
            locked: true,
            ..sharing(host)
        };
        // The tail would let these through on a locked Mac.
        assert!(
            authorize(
                roster.state(),
                &peer,
                &Permission::LockedControl,
                &policy,
                &locked
            )
            .is_allow()
        );
        assert!(
            authorize(
                roster.state(),
                &peer,
                &Permission::Terminal { control: true },
                &policy,
                &locked
            )
            .is_allow()
        );
        assert_eq!(
            allowed(roster.state(), &peer, &policy, &locked),
            [DeskRight::PointerPlacement, DeskRight::Displays]
        );
    }

    #[test]
    fn desk_rights_independent() {
        let (roster, host, record) = desk_roster(&[]);
        let (host, peer) = (host.public_key().device_id(), record.device_id);
        let locked = TargetState {
            locked: true,
            ..sharing(host)
        };
        for (grant, unlocked_rights, locked_rights) in [
            (rights(false, false, false), vec![], vec![]),
            (
                rights(true, false, false),
                vec![DeskRight::Input],
                vec![DeskRight::PointerPlacement],
            ),
            (
                rights(false, true, false),
                vec![DeskRight::Clipboard],
                vec![],
            ),
            (
                rights(false, false, true),
                vec![DeskRight::Displays],
                vec![DeskRight::Displays],
            ),
        ] {
            let policy = desk_policy(roster.state(), host, peer, grant);
            assert_eq!(
                allowed(roster.state(), &peer, &policy, &sharing(host)),
                unlocked_rights,
                "{grant:?}"
            );
            assert_eq!(
                allowed(roster.state(), &peer, &policy, &locked),
                locked_rights,
                "{grant:?}"
            );
        }
    }

    #[test]
    fn pointer_placement_only_when_locked_and_input_granted() {
        let (roster, host, record) = desk_roster(&[]);
        let (host, peer) = (host.public_key().device_id(), record.device_id);
        let place = |policy: &LocalPolicy, target: TargetState| {
            authorize(
                roster.state(),
                &peer,
                &Permission::Desk(DeskRight::PointerPlacement),
                policy,
                &target,
            )
            .is_allow()
        };
        let input = desk_policy(roster.state(), host, peer, rights(true, false, false));
        let locked = TargetState {
            locked: true,
            ..sharing(host)
        };
        assert!(place(&input, locked));
        assert!(!place(&input, sharing(host)));
        assert!(!place(
            &input,
            TargetState {
                covered: true,
                ..locked
            }
        ));
        let without_input = desk_policy(roster.state(), host, peer, rights(false, true, true));
        assert!(!place(&without_input, locked));
    }

    #[test]
    fn desk_denied_without_host() {
        let (roster, host, record) = desk_roster(&[]);
        let (host, peer) = (host.public_key().device_id(), record.device_id);
        let policy = desk_policy(roster.state(), host, peer, rights(true, true, true));
        for locked in [false, true] {
            let target = TargetState {
                locked,
                host: None,
                ..sharing(host)
            };
            for right in DESK {
                assert_eq!(
                    authorize(
                        roster.state(),
                        &peer,
                        &Permission::Desk(right),
                        &policy,
                        &target
                    ),
                    Decision::Deny("desk access needs this device's identity"),
                    "{right}"
                );
            }
        }
        // `authorize_port` and every caller that never asks for desk keep the
        // default: no host.
        assert_eq!(TargetState::default().host, None);
    }

    /// Keyboard, pointer and clipboard need this Mac's switch and an active
    /// run; displays need neither. A cover refuses all four. A stop that
    /// came by itself is off whatever the owner chose, and Flowbar's hold
    /// turns off only a default the owner never chose (ADR 0450).
    #[test]
    fn desk_arms_need_run_active() {
        let (roster, host, record) = desk_roster(&[]);
        let (host, peer) = (host.public_key().device_id(), record.device_id);
        let policy = desk_policy(roster.state(), host, peer, rights(true, true, true));
        let mut off = policy.clone();
        off.desk.choose(false);
        let mut interrupted = policy.clone();
        assert!(interrupted.desk.stop("interrupted"));
        let mut chosen = policy.clone();
        chosen.desk.choose(true);
        let stopped = TargetState {
            run_active: false,
            ..sharing(host)
        };
        let locked = |target: TargetState| TargetState {
            locked: true,
            ..target
        };
        let held = TargetState {
            held: true,
            ..sharing(host)
        };
        assert_eq!(
            allowed(roster.state(), &peer, &chosen, &held),
            [DeskRight::Input, DeskRight::Clipboard, DeskRight::Displays]
        );
        for (policy, target) in [
            (&policy, stopped),
            (&policy, locked(stopped)),
            (&off, sharing(host)),
            (&off, locked(sharing(host))),
            (&interrupted, sharing(host)),
            (&policy, held),
            (&policy, locked(held)),
        ] {
            assert_eq!(
                allowed(roster.state(), &peer, policy, &target),
                [DeskRight::Displays],
                "{target:?}"
            );
        }
        let covered = TargetState {
            covered: true,
            ..sharing(host)
        };
        assert!(allowed(roster.state(), &peer, &policy, &covered).is_empty());
        assert!(allowed(roster.state(), &peer, &policy, &locked(covered)).is_empty());
    }

    /// New entries start with keyboard and mouse only; a Mac starts sharing
    /// by default with no entry (ADR 0450), with relay and lock-following
    /// off; a policy stored before the desk existed reads as that.
    #[test]
    fn desk_defaults_and_storage() {
        let pairing = DesktopPairing {
            network: crate::roster::EntryHash([1; 32]),
            host: crate::roster::EntryHash([2; 32]),
            viewer: crate::roster::EntryHash([3; 32]),
        };
        let entry = DeskGrant::new_entry(pairing);
        assert!(entry.input && !entry.clipboard && !entry.displays);
        let desk = LocalPolicy::default().desk;
        assert!(desk.enabled() && desk.sharing.is_none());
        assert!(!desk.allow_relay && !desk.follow_desk_locks);
        assert!(!desk.send_clipboard && desk.grants.is_empty());
        // ADR 0452: the interface is `auto` and stored as nothing.
        assert_eq!(desk.interface_choice(), "auto");
        assert!(desk.interface.is_none());
        let stored = serde_json::json!({
            "open_ports": [],
            "allow_locked_control": false,
            "ax_allowlist": [],
            "offer_agent": true,
            "offer_terminal": true,
        });
        let policy: LocalPolicy = serde_json::from_value(stored).unwrap();
        assert_eq!(policy.desk, DeskPolicy::default());
        let mut policy = LocalPolicy::default();
        policy.desk.choose(true);
        policy
            .desk
            .grants
            .insert(DeviceId([9; 32]), DeskGrant::new_entry(pairing));
        let text = serde_json::to_string(&policy).unwrap();
        assert_eq!(serde_json::from_str::<LocalPolicy>(&text).unwrap(), policy);
        assert!(!text.contains("\"interface\""), "{text}");

        // An explicit interface is stored and read back; `auto` again
        // stores nothing (ADR 0452).
        assert!(policy.desk.set_interface("bridge0"));
        assert!(!policy.desk.set_interface("bridge0"));
        assert_eq!(policy.desk.interface_choice(), "bridge0");
        let text = serde_json::to_string(&policy).unwrap();
        assert!(text.contains("\"interface\":\"bridge0\""), "{text}");
        let read = serde_json::from_str::<LocalPolicy>(&text).unwrap();
        assert_eq!(read.desk.interface_choice(), "bridge0");
        assert_eq!(read, policy);
        assert!(policy.desk.set_interface("auto"));
        assert!(policy.desk.interface.is_none());
        let text = serde_json::to_string(&policy).unwrap();
        assert!(!text.contains("\"interface\""), "{text}");
        // An `auto` stored by hand reads as the default.
        let mut value = serde_json::to_value(&policy).unwrap();
        value["desk"]["interface"] = serde_json::json!("auto");
        let read = serde_json::from_value::<LocalPolicy>(value).unwrap();
        assert!(read.desk.interface.is_none());
    }

    /// Sharing on by default (ADR 0450): a fresh policy is on and stores no
    /// choice; an explicit off is stored as `"sharing": false` and reads
    /// back off; the owner's choices and the stops follow §5.9; the switch
    /// builds before ADR 0450 wrote is read once (critic U1-2); and the
    /// Access page's whole-policy save keeps the choice.
    #[test]
    fn desk_sharing_default_and_storage() {
        let read = |desk: serde_json::Value| -> DeskPolicy {
            let stored = serde_json::json!({
                "open_ports": [],
                "allow_locked_control": false,
                "ax_allowlist": [],
                "offer_agent": true,
                "offer_terminal": true,
                "desk": desk,
            });
            serde_json::from_value::<LocalPolicy>(stored).unwrap().desk
        };
        let pairing = DesktopPairing {
            network: crate::roster::EntryHash([1; 32]),
            host: crate::roster::EntryHash([2; 32]),
            viewer: crate::roster::EntryHash([3; 32]),
        };
        let grants = serde_json::to_value(BTreeMap::from([(
            DeviceId([9; 32]),
            DeskGrant::new_entry(pairing),
        )]))
        .unwrap();

        // A fresh policy is on and stores no choice.
        let fresh = LocalPolicy::default();
        assert!(fresh.desk.enabled());
        let text = serde_json::to_value(&fresh).unwrap();
        assert!(text["desk"].get("sharing").is_none(), "{text}");
        assert!(text["desk"].get("enabled").is_none(), "{text}");

        // v1.6.x stored no desk key at all: on.
        assert_eq!(read(serde_json::json!({})), DeskPolicy::default());

        // Dev builds wrote `"enabled": false` on every save. Without an
        // entry it reads as never chosen; with one, as the owner's off.
        let never = read(serde_json::json!({ "enabled": false }));
        assert_eq!(never.sharing, None);
        assert!(never.enabled());
        let kept_off = read(serde_json::json!({ "enabled": false, "grants": grants }));
        assert_eq!(kept_off.sharing, Some(false));
        assert!(!kept_off.enabled() && kept_off.grants.len() == 1);
        assert_eq!(read(serde_json::json!({ "enabled": true })).sharing, None);
        // A stop stored then stays a sticky stop of an owner's on.
        for reason in ["flowbar", "interrupted"] {
            let stopped = read(serde_json::json!({
                "enabled": false,
                "stopped_reason": reason,
            }));
            assert_eq!(stopped.sharing, Some(true));
            assert_eq!(stopped.stopped_reason.as_deref(), Some(reason));
            assert!(!stopped.enabled());
        }

        // An explicit off is stored and reads back off; the old key is
        // never written again.
        let mut policy = LocalPolicy::default();
        assert!(policy.desk.choose(false));
        assert!(!policy.desk.choose(false));
        let text = serde_json::to_value(&policy).unwrap();
        assert_eq!(text["desk"]["sharing"], serde_json::json!(false));
        assert!(text["desk"].get("enabled").is_none(), "{text}");
        let back: LocalPolicy = serde_json::from_value(text).unwrap();
        assert_eq!(back, policy);
        assert!(!back.desk.enabled());
        // `sharing` wins over a stale old key.
        assert_eq!(
            read(serde_json::json!({ "sharing": false, "enabled": true })).sharing,
            Some(false)
        );

        // A stop keeps the choice and is sticky; only sharing that is on
        // stops. Either choice clears it, and writes.
        let mut desk = DeskPolicy::default();
        assert!(desk.stop("interrupted"));
        assert!(!desk.enabled() && desk.sharing.is_none());
        assert!(!desk.stop("flowbar"));
        assert_eq!(desk.stopped_reason.as_deref(), Some("interrupted"));
        assert!(desk.choose(true));
        assert!(desk.enabled() && desk.stopped_reason.is_none());
        assert!(!desk.choose(true));
        assert!(desk.stop("flowbar"));
        assert!(desk.choose(false));
        assert!(!desk.enabled() && desk.stopped_reason.is_none());
        assert!(!desk.stop("interrupted"));

        // Flowbar's hold turns off only a default never chosen.
        let unchosen = DeskPolicy::default();
        assert!(unchosen.shares(false) && !unchosen.shares(true));
        let mut on = DeskPolicy::default();
        on.choose(true);
        assert!(on.shares(true));

        // The Access page saves the whole policy with the desk carried
        // over: the choice survives the round trip through the store.
        let mut saved = LocalPolicy {
            allow_locked_control: true,
            ..LocalPolicy::default()
        };
        saved.desk = policy.desk.clone();
        let text = serde_json::to_string(&saved).unwrap();
        let back: LocalPolicy = serde_json::from_str(&text).unwrap();
        assert_eq!(back.desk.sharing, Some(false));
        assert!(back.allow_locked_control);
    }
}
