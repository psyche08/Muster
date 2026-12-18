//! Volatile, single-use handoffs for an already authorized CLI session (ADR 0005).
use crate::{Daemon, Error};
use muster_core::{
    DeviceId, DeviceKind,
    roster::{EntryHash, State},
};
use muster_proto::v1::{AgentHandoff, AgentHandoffRequest};
use muster_rpc::{Context, Principal};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

const TTL: Duration = Duration::from_secs(600);

#[derive(Default)]
pub(crate) struct Transfers(std::sync::Arc<Mutex<Queue>>);
#[derive(Default)]
struct Queue {
    items: Vec<Transfer>,
    expiring: bool,
}

#[derive(PartialEq, Eq)]
struct Pair {
    network: EntryHash,
    from: (DeviceId, EntryHash),
    to: (DeviceId, EntryHash),
}

struct Transfer {
    pair: Pair,
    session: String,
    provider: String,
    data: AgentHandoff,
    at: Instant,
}

fn denied() -> Error {
    Error::Unauthorized(muster_agent::display!(daemon_errors::HANDOFF_DENIED))
}

fn pair(state: &State, caller: DeviceId, peer: &str, save: bool) -> Result<Pair, Error> {
    let me = state
        .active(&caller)
        .filter(|m| m.is_admin())
        .ok_or_else(denied)?;
    let mut others = state
        .active_members()
        .filter(|m| m.is_admin() && m.record.device_id != caller);
    let other = others.next().ok_or_else(denied)?;
    if others.next().is_some()
        || other.record.device_id.to_hex() != peer
        || (other.record.kind == DeviceKind::Phone) == (me.record.kind == DeviceKind::Phone)
    {
        return Err(denied());
    }
    let me = (caller, me.defined_by);
    let other = (other.record.device_id, other.defined_by);
    let (from, to) = if save { (me, other) } else { (other, me) };
    Ok(Pair {
        network: state.network_id.ok_or_else(denied)?,
        from,
        to,
    })
}

pub(crate) fn exchange(
    daemon: &Daemon,
    ctx: &Context,
    req: AgentHandoffRequest,
) -> Result<AgentHandoff, Error> {
    // The normal AgentSession control check and Multica ownership check
    // have already run. Rebind the exact target and roster before taking.
    let caller = match ctx.principal {
        Principal::Local => daemon.device_id(),
        Principal::Remote(id) => id,
    };
    let row = daemon
        .agent()
        .and_then(|a| a.session(&req.session))
        .ok_or_else(denied)?;
    if !muster_agent::cli::is_cli(&row.id)
        || row.id != req.session
        || row.provider != req.provider
        || row.read_only
        || !muster_agent::catalog::listed(&row)
    {
        return Err(denied());
    }
    let roster = daemon.roster().read().unwrap();
    let pair = pair(roster.state(), caller, &req.peer, req.save.is_some())?;
    let save = req.save.is_some();
    let reply = daemon.handoffs.exchange(pair, req, Instant::now())?;
    if save {
        // Even an idle host drops expired text without another request.
        daemon.handoffs.expire_when_idle();
    }
    Ok(reply)
}

impl Transfers {
    fn expire_when_idle(&self) {
        let mut queue = self.0.lock().unwrap();
        if queue.expiring {
            return;
        }
        queue.expiring = true;
        let weak = std::sync::Arc::downgrade(&self.0);
        tokio::spawn(async move {
            loop {
                let delay = {
                    let Some(shared) = weak.upgrade() else { return };
                    let mut queue = shared.lock().unwrap();
                    queue.items.retain(|i| i.at.elapsed() < TTL);
                    let Some(delay) = queue
                        .items
                        .iter()
                        .map(|i| TTL.saturating_sub(i.at.elapsed()))
                        .min()
                    else {
                        queue.expiring = false;
                        return;
                    };
                    delay
                };
                tokio::time::sleep(delay).await;
            }
        });
    }
    fn exchange(
        &self,
        pair: Pair,
        req: AgentHandoffRequest,
        now: Instant,
    ) -> Result<AgentHandoff, Error> {
        let mut queue = self.0.lock().unwrap();
        let items = &mut queue.items;
        items.retain(|i| now.saturating_duration_since(i.at) < TTL);
        let matches =
            |i: &Transfer| i.session == req.session && i.provider == req.provider && i.pair == pair;
        if let Some(data) = req.save {
            if data.text.len() > 65536
                || data.anchor.len() > 1024
                || (data.anchor.is_empty() && data.text.is_empty())
            {
                return Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::HANDOFF_SIZE
                )));
            }
            items.retain(|i| !matches(i));
            if items.len() >= 32 {
                return Err(Error::Conflict(muster_agent::display!(
                    daemon_errors::HANDOFF_LIMIT
                )));
            }
            items.push(Transfer {
                pair,
                session: req.session,
                provider: req.provider,
                data,
                at: now,
            });
            Ok(AgentHandoff::default())
        } else {
            let index = items.iter().position(matches).ok_or_else(|| {
                Error::NotFound(muster_agent::display!(daemon_errors::HANDOFF_MISSING))
            })?;
            Ok(items.swap_remove(index).data)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use muster_core::{
        HwSigner, Role, SoftSigner,
        roster::{DeviceRecord, Member},
    };
    #[test]
    fn only_the_other_current_admin_can_take_a_live_handoff_once() {
        let mut state = State {
            network_id: Some(EntryHash([1; 32])),
            paired_admins: true,
            ..Default::default()
        };
        let mut add = |kind, role| {
            let mut record = DeviceRecord::new(SoftSigner::generate().public_key(), "test", kind);
            record.role = role;
            let id = record.device_id;
            state.members.insert(
                id,
                Member {
                    record,
                    joined_at: None,
                    removed: false,
                    defined_by: EntryHash([2; 32]),
                    last_update: (1, EntryHash([2; 32])),
                    presence_epoch: None,
                },
            );
            id
        };
        let a = add(DeviceKind::Desktop, Role::Admin);
        let b = add(DeviceKind::Phone, Role::Admin);
        let c = add(DeviceKind::Desktop, Role::Member);
        assert!(pair(&state, c, &b.to_hex(), false).is_err());
        assert!(pair(&state, a, &c.to_hex(), true).is_err());
        let request = |save: bool| AgentHandoffRequest {
            session: "s".into(),
            provider: "codex-cli".into(),
            peer: if save { b } else { a }.to_hex(),
            save: save.then(|| AgentHandoff {
                text: "draft".into(),
                anchor: "m1".into(),
            }),
        };
        let outgoing = || pair(&state, a, &b.to_hex(), true).unwrap();
        let incoming = || pair(&state, b, &a.to_hex(), false).unwrap();
        let items = Transfers::default();
        let now = Instant::now();
        items.exchange(outgoing(), request(true), now).unwrap();
        assert!(
            items
                .exchange(
                    pair(&state, a, &b.to_hex(), false).unwrap(),
                    request(false),
                    now
                )
                .is_err()
        );
        let mut stale = incoming();
        stale.to.1 = EntryHash([3; 32]);
        assert!(items.exchange(stale, request(false), now).is_err());
        let mut wrong = request(false);
        wrong.session = "other".into();
        assert!(items.exchange(incoming(), wrong, now).is_err());
        assert_eq!(
            items
                .exchange(incoming(), request(false), now)
                .unwrap()
                .text,
            "draft"
        );
        assert!(items.exchange(incoming(), request(false), now).is_err());
        items.exchange(outgoing(), request(true), now).unwrap();
        assert!(
            items
                .exchange(incoming(), request(false), now + TTL)
                .is_err()
        );
    }
}
