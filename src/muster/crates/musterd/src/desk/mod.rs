//! Keyboard-and-mouse sharing between Macs: this Mac's receiver-owned desk
//! grants (ADR 0426). Each Mac decides who may come in, one Mac at a time;
//! no roster scope grants a desk right, and the grants never replicate.
//!
//! The desk service that uses them arrives later. This module holds what
//! authorization needs about this Mac ([`target`]) and the local owner's
//! `DeskRequest` operations.

pub(crate) mod store;

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use muster_core::policy::{DeskGrant, DeskPolicy, DesktopPairing, TargetState};
use muster_core::{DeviceId, DeviceKind};
use muster_proto::v1::{self, desk_request::Op};
use muster_rpc::EventSink;

use crate::{Daemon, Error};
use store::DeskStore;

/// The desk lease generation. Every desk policy write bumps it, so a lease
/// resolved before the write no longer matches, as the remote desktop's
/// grant generation does.
#[derive(Default)]
pub(crate) struct Desk {
    generation: AtomicU64,
}

impl Desk {
    /// Bumps the generation and returns the new one.
    fn changed(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::AcqRel) + 1
    }

    #[cfg(test)]
    pub(crate) fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    /// This Mac's run register. It arrives with the desk service; until
    /// then this Mac never takes part, so keyboard, pointer placement and
    /// clipboard are refused.
    fn run_active(&self) -> bool {
        false
    }
}

/// Whether the privacy cover, Locked Use or the blackout is up. Any of them
/// keeps the desk out of this Mac.
pub(crate) fn covered(daemon: &Daemon) -> bool {
    daemon.covered()
        || daemon.locked_use.active()
        || daemon.blackout.as_ref().is_some_and(|b| b.enabled())
}

/// This Mac as authorization sees it, with the screen `locked` as the caller
/// judges it. Every `authorize` call in musterd builds its target here, so a
/// desk right never sees a stale `covered` or a missing host.
pub(crate) fn target(daemon: &Daemon, locked: bool) -> TargetState {
    TargetState {
        locked,
        covered: covered(daemon),
        host: Some(daemon.device_id()),
        run_active: daemon.desk.run_active(),
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// The desk policy as the wire shows it: no pairing binding.
pub(crate) fn view(desk: &DeskPolicy) -> v1::DeskPolicy {
    v1::DeskPolicy {
        enabled: desk.enabled,
        follow_desk_locks: desk.follow_desk_locks,
        allow_relay: desk.allow_relay,
        send_clipboard: desk.send_clipboard,
        grants: desk
            .grants
            .iter()
            .map(|(peer, grant)| v1::DeskGrant {
                device_id: peer.to_hex(),
                input: grant.input,
                clipboard: grant.clipboard,
                displays: grant.displays,
            })
            .collect(),
        stopped_reason: desk.stopped_reason.clone().unwrap_or_default(),
    }
}

pub(crate) fn status(daemon: &Daemon) -> Result<v1::DeskStatus, Error> {
    let kv = DeskStore::new(daemon.store());
    let mut invites: Vec<_> = kv.invites(now_ms())?.into_iter().collect();
    invites.sort_by_key(|(peer, invite)| (invite.received_unix_ms, *peer));
    Ok(v1::DeskStatus {
        policy: Some(view(&daemon.policy().read().unwrap().desk)),
        invites: invites
            .into_iter()
            .map(|(peer, invite)| v1::DeskInvite {
                device_id: peer.to_hex(),
                received_unix_ms: invite.received_unix_ms,
                expires_unix_ms: invite.expires_unix_ms(),
            })
            .collect(),
        color_slots: kv
            .color_slots()?
            .into_iter()
            .map(|(peer, slot)| (peer.to_hex(), slot))
            .collect(),
    })
}

/// Streams the status on every change until the caller cancels.
pub(crate) async fn watch(daemon: &Daemon, events: &EventSink) -> Result<(), Error> {
    let mut changes = daemon.subscribe_changes();
    let mut last = None;
    loop {
        let status = status(daemon)?;
        // An invite expiring changes the status without any write.
        let expiry = status
            .invites
            .iter()
            .map(|invite| invite.expires_unix_ms)
            .min()
            .map(|at| Duration::from_millis(at.saturating_sub(now_ms()).max(1)));
        if last.as_ref() != Some(&status) {
            events.send(v1::event::Ev::Desk(status.clone())).await?;
            last = Some(status);
        }
        tokio::select! {
            _ = events.cancelled().cancelled() => break,
            _ = tokio::time::sleep(expiry.unwrap_or_default()), if expiry.is_some() => {}
            r = changes.recv() => {
                if matches!(r, Err(tokio::sync::broadcast::error::RecvError::Closed)) {
                    break;
                }
            }
        }
    }
    Ok(())
}

/// One of the local owner's writes. `Watch` is the caller's.
pub(crate) fn apply(daemon: &Daemon, op: Op) -> Result<(), Error> {
    let kv = DeskStore::new(daemon.store());
    let edited = match op {
        Op::Watch(_) => return Err(Error::Invalid("watch is not a write".into())),
        Op::AddMember(grant) => {
            let peer = device(&grant.device_id)?;
            let pairing = candidate(daemon, peer)?;
            write(daemon, |desk| {
                desk.grants.insert(peer, rights(&grant, pairing));
                Ok(true)
            })?;
            kv.assign_color_slot(peer)?;
            // Adding the Mac answers its invite, if it sent one.
            kv.take_invite(peer, now_ms())?;
            true
        }
        Op::AcceptInvite(grant) => {
            let peer = device(&grant.device_id)?;
            let pairing = candidate(daemon, peer)?;
            if !kv.invites(now_ms())?.contains_key(&peer) {
                return Err(Error::NotFound("no pending invite from this device".into()));
            }
            // Only the inviting Mac: the other Macs it shares with stay out
            // until this Mac's owner adds them one by one.
            write(daemon, |desk| {
                desk.grants.insert(peer, rights(&grant, pairing));
                Ok(true)
            })?;
            kv.assign_color_slot(peer)?;
            kv.take_invite(peer, now_ms())?;
            true
        }
        Op::SetRights(grant) => {
            let peer = device(&grant.device_id)?;
            write(daemon, |desk| {
                let entry = desk
                    .grants
                    .get_mut(&peer)
                    .ok_or_else(|| Error::NotFound("this device has not added it".into()))?;
                // The pairing stays the one the entry was added under.
                let next = rights(&grant, entry.pairing);
                let edited = *entry != next;
                *entry = next;
                Ok(edited)
            })?
        }
        Op::RemoveMember(id) => {
            let peer = device(&id)?;
            let removed = write(daemon, |desk| Ok(desk.grants.remove(&peer).is_some()))?;
            kv.release_color_slot(peer)?;
            removed
        }
        Op::DeclineInvite(id) => kv.take_invite(device(&id)?, now_ms())?,
    };
    if edited {
        let _ = daemon.changed.send(());
    }
    Ok(())
}

fn device(hex: &str) -> Result<DeviceId, Error> {
    DeviceId::from_hex(hex).map_err(|e| Error::Invalid(e.to_string()))
}

fn rights(grant: &v1::DeskGrant, pairing: DesktopPairing) -> DeskGrant {
    DeskGrant {
        input: grant.input,
        clipboard: grant.clipboard,
        displays: grant.displays,
        pairing,
    }
}

/// The pairing an entry for `peer` is bound to. Only another active desktop
/// of this network can be a desk member: never a phone, a controlled-only
/// device or this Mac itself.
fn candidate(daemon: &Daemon, peer: DeviceId) -> Result<DesktopPairing, Error> {
    let roster = daemon.roster().read().unwrap();
    let state = roster.state();
    let member = state
        .active(&peer)
        .ok_or_else(|| Error::NotFound("not an active member".into()))?;
    if member.record.kind != DeviceKind::Desktop {
        return Err(Error::Invalid(
            "only a paired desktop can share keyboard and mouse".into(),
        ));
    }
    DesktopPairing::current(state, daemon.device_id(), peer)
        .ok_or_else(|| Error::Invalid("this device cannot add itself".into()))
}

/// Applies `edit` to the desk policy and, when it changed something,
/// persists the whole policy and bumps the lease generation. The caller
/// tells watchers once its other records are written too.
fn write(
    daemon: &Daemon,
    edit: impl FnOnce(&mut DeskPolicy) -> Result<bool, Error>,
) -> Result<bool, Error> {
    let mut current = daemon.policy().write().unwrap();
    let mut next = current.clone();
    if !edit(&mut next.desk)? {
        return Ok(false);
    }
    daemon.store().set_policy(&next)?;
    *current = next;
    drop(current);
    let generation = daemon.desk.changed();
    log::info!("desk grants changed; lease generation {generation}");
    Ok(true)
}

#[cfg(test)]
mod tests;
