//! Public Presence candidate registration and explicit administrator enrollment.
use crate::{Daemon, Error};
use muster_core::presence::Binding;
use muster_core::{Author, DeviceId, DeviceUpdate, Entry, PublicKey, Scope};
use muster_proto::{
    Message,
    v1::{self, request::Req, response::Resp},
};
use muster_rpc::Client;
use std::sync::Arc;
use std::time::Duration;
const CANDIDATE: &str = "presence.candidate.v1";

// Start real loopback daemons with the library's isolated credential backends.
#[cfg(test)]
mod tests;

impl Daemon {
    pub(crate) fn presence_candidate(&self) -> Result<Option<PublicKey>, Error> {
        Ok(self
            .store()
            .meta(CANDIDATE)?
            .map(|raw| PublicKey::from_raw(&raw))
            .transpose()?
            .or_else(|| self.config.presence_key.clone()))
    }
    pub(crate) fn presence_info(&self) -> Result<v1::PresenceInfo, Error> {
        let candidate = self.presence_candidate()?;
        let enrolled = candidate.as_ref().is_some_and(|key| {
            self.roster()
                .read()
                .unwrap()
                .state()
                .active(&self.device_id())
                .is_some_and(|member| member.record.presence_key.as_ref() == Some(key))
        });
        Ok(v1::PresenceInfo {
            enrolled,
            supports_register_if_absent: true,
            public_key: candidate.map(|key| key.raw().to_vec()).unwrap_or_default(),
            enrollment: self.export_presence(),
        })
    }
    pub(crate) fn register_presence(
        &self,
        request: v1::DevicePresenceRequest,
    ) -> Result<v1::PresenceInfo, Error> {
        if !request.register_if_absent.is_empty() {
            if !request.public_key.is_empty() {
                return Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::CONFLICTING_PRESENCE_REGISTRATION
                )));
            }
            let key = PublicKey::from_raw(&request.register_if_absent)?;
            // The immutable configured key is a candidate even without a DB row.
            if self.config.presence_key.is_none() {
                self.store().insert_meta_if_absent(CANDIDATE, key.raw())?;
            }
        } else if !request.public_key.is_empty() {
            let key = PublicKey::from_raw(&request.public_key)?;
            self.store().set_meta(CANDIDATE, key.raw())?;
        }
        self.presence_info()
    }
    pub(crate) fn export_presence(&self) -> Option<v1::PresenceEnrollment> {
        let roster = self.roster().read().unwrap();
        let binding = roster.presence_binding(&self.device_id())?;
        Some(v1::PresenceEnrollment {
            binding: binding.encode(),
            roster_entries: roster.entries().map(Entry::encode).collect(),
        })
    }
    pub(crate) fn import_presence(
        &self,
        expected: DeviceId,
        proof: &v1::PresenceEnrollment,
    ) -> Result<(), Error> {
        if proof.encoded_len() > 1024 * 1024 || proof.roster_entries.len() > 4096 {
            return Err(Error::Invalid(muster_agent::display!(
                daemon_errors::PRESENCE_ENROLLMENT_PROOF_TOO_LARGE
            )));
        }
        let binding = Binding::decode(&proof.binding)?;
        if binding.device != expected {
            return Err(Error::Unauthorized(muster_agent::display!(
                daemon_errors::PRESENCE_ENROLLMENT_NAMES_ANOTHER_DEVICE
            )));
        }
        if expected == self.device_id() && self.presence_candidate()?.as_ref() != Some(&binding.key)
        {
            return Err(Error::Conflict(muster_agent::display!(
                daemon_errors::DESKTOP_PRESENCE_CANDIDATE_CHANGED_ENROLL_CURREN
            )));
        }
        // The binding already installed needs no roster evidence: compare
        // before decoding it, since older daemons attach it to every call.
        if self.roster().read().unwrap().presence_binding(&expected) == Some(&binding) {
            return Ok(());
        }
        let entries = proof
            .roster_entries
            .iter()
            .map(|bytes| Entry::decode(bytes))
            .collect::<Result<Vec<_>, _>>()?;
        {
            let roster = self.roster().read().unwrap();
            if roster.presence_binding(&expected) == Some(&binding) {
                return Ok(());
            }
            if roster.network_id() != Some(binding.network) {
                return Err(Error::Unauthorized(muster_agent::display!(
                    daemon_errors::PRESENCE_ENROLLMENT_BELONGS_ANOTHER_NETWORK
                )));
            }
            let mut checked = roster.clone();
            for entry in &entries {
                checked.insert(entry.clone())?;
            }
            checked.verify_presence_binding(&binding)?;
        }
        // Use Node's normal publication path, including live member revocation.
        self.node().absorb_entries(entries);
        let mut roster = self.roster().write().unwrap();
        roster.verify_presence_binding(&binding)?;
        self.store()
            .append_entries(&roster.entries().cloned().collect::<Vec<_>>())?;
        self.store().save_presence_binding(&binding)?;
        roster.install_presence_binding(binding)?;
        log::info!("Presence enrollment installed: device={}", expected.short());
        Ok(())
    }
    async fn presence_client(&self, device: DeviceId) -> Result<Client, Error> {
        let (send, recv) = tokio::time::timeout(
            Duration::from_secs(5),
            self.node()
                .open(device, crate::SERVICE, crate::SERVICE_VERSION),
        )
        .await
        .map_err(|_| {
            Error::Unavailable(muster_agent::display!(
                daemon_errors::PRESENCE_ENROLLMENT_TARGET_CONNECTION_TIMED_OUT
            ))
        })?
        .map_err(|error| Error::Unavailable(error.to_string().into()))?;
        Ok(Client::new(tokio::io::join(recv, send)))
    }
    pub(crate) async fn enroll_presence(
        self: &Arc<Self>,
        request: v1::NetworkPresenceRequest,
    ) -> Result<v1::PresenceInfo, Error> {
        let device = DeviceId::from_hex(&request.device_id)?;
        let remote = if request.revoke || device == self.device_id() {
            None
        } else {
            Some(self.presence_client(device).await?)
        };
        let candidate = if request.revoke {
            Vec::new()
        } else if let Some(client) = &remote {
            let result = tokio::time::timeout(
                Duration::from_secs(5),
                client.call(Req::DevicePresence(Default::default())),
            )
            .await
            .map_err(|_| {
                Error::Unavailable(muster_agent::display!(
                    daemon_errors::PRESENCE_CANDIDATE_RESPONSE_TIMED_OUT
                ))
            })?
            .map_err(|error| Error::Unavailable(error.to_string().into()))?;
            let Resp::PresenceInfo(info) = result else {
                return Err(Error::Unavailable(muster_agent::display!(
                    daemon_errors::UPDATE_TARGET_DESKTOP_PRESENCE_SUPPORT
                )));
            };
            info.public_key
        } else {
            self.presence_info()?.public_key
        };
        let key = if request.revoke {
            None
        } else {
            Some(PublicKey::from_raw(&candidate).map_err(|_| {
                Error::Invalid(muster_agent::display!(
                    daemon_errors::OPEN_UPDATED_DESKTOP_MUSTER_APP_REGISTER
                ))
            })?)
        };
        let _serial = self.network_config.lock().await;
        // Only an active admin can author the epoch, even over the local socket.
        if !self
            .roster()
            .read()
            .unwrap()
            .state()
            .is_admin(&self.device_id())
        {
            return Err(Error::Unauthorized(muster_agent::display!(
                daemon_errors::PRESENCE_ENROLLMENT_REQUIRES_ADMINISTRATOR
            )));
        }
        if request.revoke && request.grant_locked_control {
            return Err(Error::Invalid(muster_agent::display!(
                daemon_errors::REVOKE_CANNOT_GRANT_LOCKED_CONTROL
            )));
        }
        let (entries, binding, existing) = {
            let roster = self.roster().read().unwrap();
            let member = roster.state().active(&device).ok_or_else(|| {
                Error::Invalid(muster_agent::display!(
                    daemon_errors::NO_ACTIVE_ENROLLMENT_TARGET
                ))
            })?;
            if member.record.kind == muster_core::DeviceKind::Phone {
                return Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::ENROLLMENT_DESKTOP_SERVER_PRESENCE
                )));
            }
            if member.record.presence_key.is_some() && roster.presence_binding(&device).is_none() {
                return Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::PRESENCE_ALREADY_PART_MEMBER_ORIGINAL_PAIRING
                )));
            }
            let existing = !request.revoke
                && roster
                    .presence_binding(&device)
                    .is_some_and(|binding| Some(&binding.key) == key.as_ref())
                && (!request.grant_locked_control
                    || member.record.scopes.contains(&Scope::LockedControl));
            let mut checked = roster.clone();
            let mut entries = Vec::new();
            if !existing
                && request.grant_locked_control
                && !member.record.scopes.contains(&Scope::LockedControl)
            {
                let mut scopes = member.record.scopes.clone();
                scopes.insert(Scope::LockedControl);
                let entry = Author {
                    roster: &checked,
                    signer: self.signer().as_ref(),
                }
                .update(
                    device,
                    DeviceUpdate {
                        scopes: Some(scopes),
                        ..Default::default()
                    },
                )?;
                checked.insert(entry.clone())?;
                entries.push(entry);
            }
            let binding = if existing {
                roster.presence_binding(&device).cloned()
            } else {
                let epoch = Author {
                    roster: &checked,
                    signer: self.signer().as_ref(),
                }
                .update(device, DeviceUpdate::default())?;
                checked.insert(epoch.clone())?;
                entries.push(epoch.clone());
                let network = checked.network_id().ok_or(Error::NoNetwork)?;
                key.map(|key| {
                    Binding::issue(network, device, epoch.hash(), key, self.signer().as_ref())
                })
                .transpose()?
            };
            (entries, binding, existing)
        };
        for entry in entries {
            self.store().append_entries(std::slice::from_ref(&entry))?;
            self.node().publish(entry)?;
        }
        if let Some(binding) = binding {
            let proof = v1::PresenceEnrollment {
                binding: binding.encode(),
                roster_entries: self
                    .roster()
                    .read()
                    .unwrap()
                    .entries()
                    .map(Entry::encode)
                    .collect(),
            };
            self.import_presence(device, &proof)?;
            if let Some(client) = &remote {
                tokio::time::timeout(
                    Duration::from_secs(5),
                    client.call(Req::DeviceInstallPresence(
                        v1::DeviceInstallPresenceRequest {
                            enrollment: Some(proof.clone()),
                        },
                    )),
                )
                .await
                .map_err(|_| {
                    Error::Unavailable(muster_agent::display!(
                        daemon_errors::PRESENCE_APPROVED_DELIVERY_TIMED_OUT_REPEAT
                    ))
                })?
                .map_err(|error| {
                    Error::Unavailable(muster_agent::display!(
                        daemon_errors::PRESENCE_DELIVERY_FAILED,
                        error = error
                    ))
                })?;
            }
            log::info!(
                "Presence enrollment approved: device={} reused={existing}",
                device.short()
            );
            Ok(v1::PresenceInfo {
                enrolled: true,
                public_key: candidate,
                enrollment: Some(proof),
                ..Default::default()
            })
        } else {
            log::info!("Presence enrollment revoked: device={}", device.short());
            Ok(v1::PresenceInfo::default())
        }
    }
}
