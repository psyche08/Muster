//! The daemon's task-domain boundary, shared by local and remote callers.
use std::sync::{Arc, Mutex};

use crate::{Daemon, Error};
use muster_agent::native_identity::NativeRoots;
use muster_store::multica::{NativeSession, OwnerSet};

pub(crate) fn ordinary(daemon: &Daemon, session: &str) -> Result<(), Error> {
    Ownership::read(daemon)?.ordinary(daemon, session)
}

/// Ownership as of one read of the store, for checking many sessions in a
/// row: a catalog page, a session's children, a watch's shown sessions.
///
/// It holds the owner set at the current ownership revision. Ownership is
/// append-only, so that set answers exactly as the store would. Each
/// provider's native store is resolved once for the whole pass. Make one
/// for each pass, not one to keep: a later pass must read the revision
/// again (ADR 0009).
pub(crate) struct Ownership {
    owners: Arc<OwnerSet>,
    device: String,
    roots: Mutex<NativeRoots>,
}

impl Ownership {
    pub(crate) fn read(daemon: &Daemon) -> Result<Self, Error> {
        Ok(Self {
            owners: daemon.store().multica_owner_set()?,
            device: daemon.device_id().to_string(),
            roots: Mutex::default(),
        })
    }

    /// The ownership revision this pass was read at.
    pub(crate) fn revision(&self) -> u64 {
        self.owners.revision()
    }

    /// Whether `session` is an ordinary session, one no Multica task owns.
    pub(crate) fn ordinary(&self, daemon: &Daemon, session: &str) -> Result<(), Error> {
        let session = muster_agent::side_chat::parent(session).unwrap_or(session);
        let identities = daemon
            .agent()
            .map(|agent| agent.native_lineage_in(session, &mut self.roots.lock().unwrap()))
            .transpose()?
            .unwrap_or_default();
        let denied = || {
            Error::Unauthorized(muster_agent::display!(
                daemon_errors::TASK_SESSION_AVAILABLE_ONLY_THROUGH_MULTICA
            ))
        };
        // An undiscovered session cannot use a cached receipt to bypass ownership.
        // This fallback only denies: it never binds an unproven store to a task.
        if identities.is_empty() && self.owners.has_session(&self.device, session) {
            return Err(denied());
        }
        for identity in identities {
            let native = NativeSession {
                device: self.device.clone(),
                provider: identity.provider,
                store: identity.store,
                session: identity.session,
            };
            if self.owners.owned(&native)? {
                return Err(denied());
            }
        }
        Ok(())
    }
}
