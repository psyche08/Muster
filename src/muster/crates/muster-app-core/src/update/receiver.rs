//! Receiver-owned services, distinct from signed member permissions (ADR 0003).
//! The caller edits one service. No intent accepts a Policy or a remote target.
use super::*;
use app::{
    ReceiverAction as Action, ReceiverAudience as Audience, ReceiverRow as Row,
    ReceiverService as Service, ReceiverView, receiver_action::Kind,
};
use muster_core::{Scope, apps};
use std::collections::BTreeMap;

#[cfg(test)]
mod tests;

const SERVICES: [Service; 5] = [
    Service::Agents,
    Service::Terminals,
    Service::Desktop,
    Service::Network,
    Service::Tasks,
];

#[derive(PartialEq)]
struct Source {
    page: u64,
    network: String,
    local: String,
    advanced: bool,
    members: BTreeMap<String, (String, String, String)>,
    policy: v1::Policy,
}

fn without_desk(mut policy: v1::Policy) -> v1::Policy {
    // The daemon ignores this read-only field in PolicySet (ADR 0017).
    policy.desk = None;
    policy
}

impl Source {
    fn read(s: &State) -> Option<Self> {
        let page = s.settings_section?;
        let net = s.network.as_ref()?;
        let policy = s.policy.as_ref()?;
        let local = net.members.iter().find(|m| m.is_self)?;
        if s.embedded
            || s.screen != Screen::Settings
            || page.section() != app::SettingsSection::Access
            || !net.has_network
            || net.network_id.is_empty()
            || local.device_id.is_empty()
            || local.device_id != s.self_id
            || !matches!(local.kind.as_str(), "desktop" | "server")
            || policy.service_grants.is_none()
            || !matches!(net.access_mode.as_str(), "basic" | "advanced")
        {
            return None;
        }
        let members = net
            .members
            .iter()
            .map(|m| {
                (
                    m.device_id.clone(),
                    (m.name.clone(), m.fingerprint.clone(), m.kind.clone()),
                )
            })
            .collect();
        Some(Self {
            page: page.id,
            network: net.network_id.clone(),
            local: s.self_id.clone(),
            advanced: net.access_mode == "advanced",
            members,
            policy: without_desk(policy.clone()),
        })
    }
    fn available(&self, service: Service) -> bool {
        SERVICES.contains(&service)
            && (service != Service::Desktop || self.members[&self.local].2 == "desktop")
    }
    fn eligible(&self, id: &str) -> bool {
        !id.is_empty()
            && id != self.local
            && self
                .members
                .get(id)
                .is_some_and(|(_, _, kind)| matches!(kind.as_str(), "desktop" | "phone"))
    }
    fn row(&self, service: Service) -> Row {
        let p = &self.policy;
        let offered = match service {
            Service::Agents => Some(p.offer_agent),
            Service::Terminals => Some(p.offer_terminal),
            Service::Network => p.offer_network,
            Service::Tasks => Some(p.offer_tasks),
            _ => None,
        };
        let audience = match service {
            Service::Tasks | Service::Unspecified => Audience::Unspecified,
            _ => match self.grants(service) {
                None => Audience::Inherit,
                Some(g) if g.all_devices => Audience::All,
                Some(_) => Audience::Assigned,
            },
        };
        Row {
            service: service as i32,
            offered,
            audience: audience as i32,
        }
    }
    fn grants(&self, service: Service) -> Option<&v1::GrantSet> {
        let g = self.policy.service_grants.as_ref()?;
        match service {
            Service::Agents => g.agents.as_ref(),
            Service::Terminals => g.terminals.as_ref(),
            Service::Desktop => g.desktop.as_ref(),
            Service::Network => g.network.as_ref(),
            _ => None,
        }
    }
}

pub(crate) struct Draft {
    base: Source,
    row: Row,
    rules: Vec<v1::DeviceGrant>,
    open_ports: Vec<String>,
    reviewing: bool,
    checking: bool,
    error: String,
}

impl Draft {
    fn new(base: Source, service: Service) -> Self {
        let row = base.row(service);
        let rules = base
            .grants(service)
            .map(|g| g.rules.clone())
            .unwrap_or_default();
        Self {
            open_ports: base.policy.open_ports.clone(),
            base,
            row,
            rules,
            reviewing: false,
            checking: false,
            error: String::new(),
        }
    }
    fn service(&self) -> Service {
        self.row.service()
    }
    fn custom(&self) -> bool {
        self.service() == Service::Network && self.base.advanced
    }
    fn visible(&self, scope: &str) -> bool {
        self.service() != Service::Network || self.base.advanced || scope == "net:*"
    }
    fn hidden(&self) -> usize {
        self.rules
            .iter()
            .filter(|r| !self.visible(&r.scope))
            .count()
    }
    fn choices(&self) -> Vec<app::AccessItem> {
        let choice = |scope: &str, label: String| app::AccessItem {
            scope: scope.into(),
            label,
            granted: self.rules.iter().any(|r| r.scope == scope),
            ..Default::default()
        };
        match self.service() {
            Service::Agents => std::iter::once(choice("agents", t!(access::AGENTS)))
                .chain(
                    apps::providers()
                        .map(|p| choice(&format!("agents:{}", p.provider), p.label.into())),
                )
                .collect(),
            Service::Terminals => vec![
                choice("terminals", t!(access::TERMINALS)),
                choice("terminal.view", t!(access::TERMINAL_VIEW)),
                choice("terminal.control", t!(access::TERMINAL_CONTROL)),
            ],
            Service::Desktop => vec![
                choice("desktop.view", t!(access::DESKTOP_VIEW)),
                choice("desktop.mouse", t!(access::DESKTOP_MOUSE)),
            ],
            Service::Network => vec![choice("net:*", t!(access::NETWORK_ALL))],
            _ => vec![],
        }
    }

    fn changed(&self) -> bool {
        self.row != self.base.row(self.service())
            || self.open_ports != self.base.policy.open_ports
            || self.row.audience() == Audience::Assigned
                && self
                    .base
                    .grants(self.service())
                    .is_some_and(|g| g.rules != self.rules)
    }
    fn scope(&self, input: &str) -> Option<String> {
        if self.choices().iter().any(|i| i.scope == input) {
            return Some(input.into());
        }
        if self.custom()
            && let Ok(scope @ Scope::Net { port, .. }) = input.trim().parse::<Scope>()
            && port != Some(0)
        {
            return Some(scope.to_string());
        }
        None
    }
    fn edit(&mut self, a: &Action) {
        self.error.clear();
        match a.kind() {
            Kind::Offer if self.row.offered.is_some() || self.service() == Service::Network => {
                self.row.offered = Some(a.enabled);
            }
            Kind::Audience
                if self.row.audience() != Audience::Unspecified
                    && a.audience() != Audience::Unspecified =>
            {
                // Returning to signed grants removes the set. Never remove
                // detailed selectors while they are hidden in Basic.
                if a.audience() != Audience::Inherit || self.hidden() == 0 {
                    self.row.audience = a.audience;
                }
            }
            Kind::OpenPort if self.custom() => {
                let text = a.scope.trim();
                // The daemon accepts a missing number as a wildcard. Require
                // an explicit '*' before advertising every port in the UI.
                let Ok(port) = musterd::network::parse_port_rule(text) else {
                    self.error = t!(access::INCOMING_INVALID_OPEN_PORT);
                    return;
                };
                let canonical = musterd::network::port_rule_str(&port);
                if text.ends_with('/') || port.port == Some(0) {
                    self.error = t!(access::INCOMING_INVALID_OPEN_PORT);
                } else if self.open_ports.contains(&canonical) {
                    self.error = t!(access::INCOMING_DUPLICATE);
                } else {
                    self.open_ports.push(canonical);
                }
            }
            Kind::ClosePort if self.custom() => self.open_ports.retain(|p| p != &a.scope),
            Kind::ClearSavedPorts if self.service() == Service::Network && !self.custom() => {
                self.open_ports = if a.enabled {
                    Vec::new()
                } else {
                    self.base.policy.open_ports.clone()
                };
            }
            Kind::Review if self.changed() => {
                if self.row.audience() == Audience::Assigned
                    && self
                        .rules
                        .iter()
                        .any(|r| self.visible(&r.scope) && r.device_ids.is_empty())
                {
                    self.error = t!(access::INCOMING_EMPTY);
                } else {
                    self.reviewing = true;
                }
            }
            _ if self.row.audience() != Audience::Assigned => {}
            Kind::Add => {
                let Some(scope) = self.scope(&a.scope) else {
                    if self.custom() {
                        self.error = t!(access::INCOMING_INVALID_PORT);
                    }
                    return;
                };
                if self.rules.iter().any(|r| r.scope == scope) {
                    self.error = t!(access::INCOMING_DUPLICATE);
                    return;
                }
                self.rules.push(v1::DeviceGrant {
                    scope,
                    ..Default::default()
                });
            }
            Kind::Remove if self.visible(&a.scope) => self.rules.retain(|r| r.scope != a.scope),
            Kind::Assign if self.visible(&a.scope) => {
                if a.enabled
                    && (!self.base.eligible(&a.device_id) || self.scope(&a.scope).is_none())
                {
                    return;
                }
                // Only coalesce the selector being edited. Historical CLI
                // grants can have several rows for the same selector.
                let Some(index) = self.rules.iter().position(|r| r.scope == a.scope) else {
                    return;
                };
                let mut ids: std::collections::BTreeSet<_> = self
                    .rules
                    .iter()
                    .filter(|r| r.scope == a.scope)
                    .flat_map(|r| r.device_ids.iter().cloned())
                    .collect();
                if ids.contains(&a.device_id) == a.enabled {
                    return;
                }
                if a.enabled {
                    ids.insert(a.device_id.clone());
                } else {
                    ids.remove(&a.device_id);
                }
                let mut rule = self.rules[index].clone();
                rule.device_ids = ids.into_iter().collect();
                self.rules.retain(|r| r.scope != a.scope);
                self.rules.insert(index, rule);
            }
            _ => {}
        }
    }
    fn policy(&self) -> v1::Policy {
        let mut p = self.base.policy.clone();
        let mut rules = if self.row.audience() == Audience::Assigned {
            self.rules.clone()
        } else {
            self.base
                .grants(self.service())
                .map(|g| g.rules.clone())
                .unwrap_or_default()
        };
        if self.service() == Service::Desktop {
            for r in &mut rules {
                r.keyboard = false
            }
        }
        let set = (self.row.audience() != Audience::Inherit).then_some(v1::GrantSet {
            all_devices: self.row.audience() == Audience::All,
            rules,
        });
        let g = p.service_grants.get_or_insert_default();
        g.manages_desktop = self.service() == Service::Desktop;
        match self.service() {
            Service::Agents => {
                p.offer_agent = self.row.offered.unwrap_or(p.offer_agent);
                g.agents = set;
            }
            Service::Terminals => {
                p.offer_terminal = self.row.offered.unwrap_or(p.offer_terminal);
                g.terminals = set;
            }
            Service::Desktop => g.desktop = set,
            Service::Network => {
                p.offer_network = self.row.offered;
                p.open_ports.clone_from(&self.open_ports);
                g.network = set;
            }
            Service::Tasks => p.offer_tasks = self.row.offered.unwrap_or(p.offer_tasks),
            Service::Unspecified => {}
        }
        p
    }
}

pub(crate) fn retire_stale(s: &mut State) {
    if let Some(d) = &s.receiver_draft
        && (Source::read(s).as_ref() != Some(&d.base) || s.application_access_draft.is_some())
    {
        s.receiver_draft = None;
        s.receiver_revision = s.receiver_revision.wrapping_add(1);
        if s.screen == Screen::Settings
            && s.settings_section
                .is_some_and(|p| p.section() == app::SettingsSection::Access)
        {
            s.toast(t!(access::INCOMING_CHANGED), true);
        }
    }
}

pub(crate) fn view(s: &State) -> Option<ReceiverView> {
    let source = Source::read(s)?;
    let mut out = ReceiverView {
        services: SERVICES
            .into_iter()
            .filter(|k| source.available(*k))
            .map(|k| source.row(k))
            .collect(),
        editable: s.application_access_draft.is_none() && s.busy == 0,
        revision: s.receiver_revision,
        ..Default::default()
    };
    if let Some(d) = s.receiver_draft.as_ref().filter(|d| d.base == source) {
        out.draft = Some(d.row);
        out.reviewing = d.reviewing;
        out.changed = d.changed();
        out.error = d.error.clone();
        out.retained_rules = d.hidden() as u32;
        out.custom_ports = d.custom();
        if d.custom() {
            out.open_ports.clone_from(&d.open_ports);
        } else if d.service() == Service::Network {
            out.saved_ports = d.base.policy.open_ports.len() as u32;
            out.clearing_saved_ports = out.saved_ports > 0 && d.open_ports.is_empty();
        }
        out.editable &= !d.checking;
        if d.row.audience() == Audience::Assigned {
            out.members = source
                .members
                .iter()
                .filter(|(id, _)| source.eligible(id))
                .map(|(id, (name, fp, _))| app::ReceiverMember {
                    device_id: id.clone(),
                    name: name.clone(),
                    fingerprint: fp.clone(),
                })
                .collect();
            out.choices = d.choices();
            for r in d.rules.iter().filter(|r| d.visible(&r.scope)) {
                if let Some(earlier) = out.rules.iter_mut().find(|row| row.scope == r.scope) {
                    for id in &r.device_ids {
                        if !earlier.device_ids.contains(id) {
                            earlier.device_ids.push(id.clone());
                        }
                    }
                } else {
                    out.rules.push(r.clone())
                }
            }
        }
    }
    Some(out)
}

pub(super) fn action(s: &mut State, ctx: &Ctx, a: Action) {
    retire_stale(s);
    if s.receiver_revision != a.revision || s.application_access_draft.is_some() {
        return;
    }
    if a.kind() == Kind::Begin && s.receiver_draft.is_none() && s.busy == 0 {
        let Some(source) = Source::read(s).filter(|b| b.available(a.service())) else {
            return;
        };
        s.receiver_draft = Some(Box::new(Draft::new(source, a.service())));
    } else {
        let Some(d) = s
            .receiver_draft
            .as_mut()
            .filter(|d| d.service() == a.service() && !d.checking)
        else {
            return;
        };
        match a.kind() {
            Kind::Cancel => s.receiver_draft = None,
            Kind::Edit if d.reviewing => {
                d.reviewing = false;
                d.error.clear();
            }
            Kind::Save if d.reviewing && d.changed() && s.busy == 0 => {
                d.checking = true;
                let revision = s.receiver_revision.wrapping_add(1);
                let c = ctx.backend.local();
                spawn(ctx, async move {
                    let result = match unary(&c, Req::PolicyGet(v1::PolicyGetRequest {})).await {
                        Ok(Resp::Policy(policy)) => Ok(policy),
                        Ok(_) => Err(unexpected()),
                        Err(e) => Err(e),
                    };
                    Msg::ReceiverCheck(revision, result)
                });
            }
            _ if d.reviewing => return,
            _ => d.edit(&a),
        }
    }
    s.receiver_revision = s.receiver_revision.wrapping_add(1);
}

pub(super) fn checked(s: &mut State, ctx: &Ctx, revision: u64, result: Result<v1::Policy, Error>) {
    retire_stale(s);
    if revision != s.receiver_revision {
        return;
    }
    let Some(d) = s
        .receiver_draft
        .as_mut()
        .filter(|d| d.checking && d.reviewing)
    else {
        return;
    };
    d.checking = false;
    match result {
        Err(e) => d.error = e.shown(),
        Ok(p) if without_desk(p.clone()) != d.base.policy => {
            s.policy = Some(p);
            retire_stale(s);
        }
        Ok(_) if s.busy == 0 => {
            let policy = d.policy();
            let expected = Some(Box::new(d.base.policy.clone()));
            s.receiver_draft = None;
            network::admin_request(
                s,
                ctx,
                "policy",
                s.self_id.clone(),
                Req::PolicySet(v1::PolicySetRequest {
                    policy: Some(policy),
                    expected,
                }),
            );
        }
        Ok(_) => d.error = t!(access::INCOMING_CHANGED),
    }
}
