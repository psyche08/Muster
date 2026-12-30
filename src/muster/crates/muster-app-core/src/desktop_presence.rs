//! Public candidate status and one-shot desktop Presence signing. Use the
//! same local connection as the viewer. Never use the daemon device key.
use crate::{AppCore, app};
use muster_core::PublicKey;
use muster_proto::{
    Message,
    v1::{self, request::Req, response::Resp},
};
use std::time::Duration;

#[derive(Clone)]
pub struct Desktop {
    local: muster_rpc::Client,
    runtime: tokio::runtime::Handle,
}

impl AppCore {
    pub fn desktop_presence(&self) -> Option<Desktop> {
        if self.backend.is_embedded() {
            return None;
        }
        let runtime = self
            .runtime
            .as_ref()
            .map(|r| r.handle().clone())
            .or_else(|| tokio::runtime::Handle::try_current().ok())?;
        Some(Desktop {
            local: self.backend.local(),
            runtime,
        })
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Problem {
    Unavailable,
    UpdateDaemon,
    Missing,
    NotEnrolled,
    Changed,
    Invalid,
    Cancelled,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Status {
    Missing,
    MissingOnOlderDaemon,
    Registered(String),
    Enrolled(String),
}

#[derive(PartialEq, Eq)]
struct Candidate {
    key: PublicKey,
    enrolled: bool,
}

struct Snapshot {
    candidate: Option<Candidate>,
    supports_registration: bool,
}

impl Snapshot {
    fn status(&self) -> Status {
        match &self.candidate {
            Some(candidate) => candidate.status(),
            None if self.supports_registration => Status::Missing,
            None => Status::MissingOnOlderDaemon,
        }
    }
}

impl Candidate {
    fn parse(info: v1::PresenceInfo) -> Result<Option<Self>, Problem> {
        if info.public_key.is_empty() && !info.enrolled {
            return Ok(None);
        }
        let key = PublicKey::from_raw(&info.public_key).map_err(|_| Problem::Invalid)?;
        Ok(Some(Self {
            key,
            enrolled: info.enrolled,
        }))
    }

    fn status(&self) -> Status {
        let fingerprint = self.key.device_id().fingerprint();
        if self.enrolled {
            Status::Enrolled(fingerprint)
        } else {
            Status::Registered(fingerprint)
        }
    }
}

impl Desktop {
    async fn exchange(&self, register_if_absent: Vec<u8>) -> Result<Snapshot, Problem> {
        let local = self.local.clone();
        let reply = self
            .runtime
            .spawn(async move {
                // Keep the original replacement field empty even if the daemon
                // changed versions while the system prompt was open.
                let request = Req::DevicePresence(v1::DevicePresenceRequest {
                    register_if_absent,
                    ..Default::default()
                });
                tokio::time::timeout(Duration::from_secs(3), local.call(request)).await
            })
            .await
            .ok()
            .and_then(Result::ok)
            .and_then(Result::ok);
        let Some(Resp::PresenceInfo(info)) = reply else {
            return Err(Problem::Unavailable);
        };
        Ok(Snapshot {
            supports_registration: info.supports_register_if_absent,
            candidate: Candidate::parse(info)?,
        })
    }

    /// Read only the daemon's own candidate and its verified enrollment.
    pub async fn status(&self) -> Result<Status, Problem> {
        Ok(self.exchange(vec![]).await?.status())
    }

    /// Check again before creating a hardware key.
    pub async fn check_registration(&self) -> Result<(), Problem> {
        match self.status().await? {
            Status::Missing => Ok(()),
            Status::MissingOnOlderDaemon => Err(Problem::UpdateDaemon),
            _ => Err(Problem::Changed),
        }
    }

    /// An explicit registration publishes a public point, never an approval.
    /// Do not retry an ambiguous write or rotate a known different candidate.
    pub async fn register(&self, public: Vec<u8>) -> Result<Status, Problem> {
        let key = PublicKey::from_raw(&public).map_err(|_| Problem::Invalid)?;
        let before = self.exchange(vec![]).await?;
        let current = match before.candidate {
            Some(current) => current,
            None if !before.supports_registration => return Err(Problem::UpdateDaemon),
            None => {
                let result = self.exchange(public).await?;
                if !result.supports_registration {
                    return Err(Problem::UpdateDaemon);
                }
                result.candidate.ok_or(Problem::Changed)?
            }
        };
        if current.key != key {
            return Err(Problem::Changed);
        }
        Ok(current.status())
    }

    pub async fn prepare(&self, auth: app::Authenticate) -> Result<Signing, Problem> {
        if !signable(&auth) {
            return Err(Problem::Invalid);
        }
        let candidate = self
            .exchange(vec![])
            .await?
            .candidate
            .ok_or(Problem::Missing)?;
        if !candidate.enrolled {
            return Err(Problem::NotEnrolled);
        }
        Ok(Signing { candidate, auth })
    }

    /// Check both the signed request and the daemon's current candidate
    /// after the OS prompt. The remote host still verifies its own roster.
    pub async fn finish(&self, signing: Signing, der: Vec<u8>) -> Result<Vec<u8>, Problem> {
        signing
            .candidate
            .key
            .verify(&signing.auth.message, &der)
            .map_err(|_| Problem::Invalid)?;
        if self.exchange(vec![]).await?.candidate.as_ref() != Some(&signing.candidate) {
            return Err(Problem::Changed);
        }
        Ok(der)
    }
}

/// A GPUI signer receives only canonical administration and browser RPCs.
/// Local Locked Use checks have a different effect and cannot reach it.
pub fn signable(auth: &app::Authenticate) -> bool {
    if auth.reason.trim().is_empty()
        || auth.reason.len() > 4096
        || auth.reason.contains('\0')
        || auth.message.len() > 1024 * 1024
    {
        return false;
    }
    canonical_rpc(&auth.message).is_some_and(|op| {
        matches!(op, Req::BrowserCall(_)) || musterd::handler::needs_presence(&op)
    })
}

pub(crate) fn canonical_rpc(message: &[u8]) -> Option<Req> {
    let (id, body) = message
        .strip_prefix(b"MUSTER-PRESENCE-V1")?
        .split_at_checked(8)?;
    let op = v1::Request::decode(body).ok()?.req?;
    (muster_proto::presence_message(u64::from_be_bytes(id.try_into().ok()?), &op) == message)
        .then_some(op)
}

pub struct Signing {
    candidate: Candidate,
    auth: app::Authenticate,
}

impl Signing {
    pub fn challenge(&self) -> &app::Authenticate {
        &self.auth
    }
    pub fn public_key(&self) -> &[u8; 65] {
        self.candidate.key.raw()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use muster_core::{HwSigner, SoftSigner};

    #[test]
    fn desktop_presence_distinguishes_registration_from_enrollment() {
        assert!(matches!(
            Candidate::parse(v1::PresenceInfo::default()),
            Ok(None)
        ));
        let mut info = v1::PresenceInfo {
            enrolled: true,
            ..Default::default()
        };
        assert!(matches!(
            Candidate::parse(info.clone()),
            Err(Problem::Invalid)
        ));
        info.public_key = vec![4; 65];
        assert!(matches!(
            Candidate::parse(info.clone()),
            Err(Problem::Invalid)
        ));
        let key = SoftSigner::generate().public_key();
        info.public_key = key.raw().to_vec();
        let status = |info| Candidate::parse(info).unwrap().unwrap().status();
        assert_eq!(
            status(info.clone()),
            Status::Enrolled(key.device_id().fingerprint())
        );
        info.enrolled = false;
        assert_eq!(
            status(info),
            Status::Registered(key.device_id().fingerprint())
        );
    }

    #[test]
    fn desktop_presence_only_accepts_canonical_protected_requests() {
        let make = |op| app::Authenticate {
            reason: "Confirm".into(),
            message: muster_proto::presence_message(7, &op),
        };
        assert!(signable(&make(Req::NetworkDecide(Default::default()))));
        assert!(!signable(&make(Req::DeviceInfo(Default::default()))));
        let mut auth = make(Req::BrowserCall(Default::default()));
        assert!(signable(&auth));
        auth.message.push(0);
        assert!(!signable(&auth));
        auth.message.pop();
        auth.reason.clear();
        assert!(!signable(&auth));
    }
}
