//! OpenSSH checks the offered device key against live TCP/22 authorization.

use std::io::{BufRead, BufReader};
use std::path::Path;

use muster_core::Proto;
use muster_core::policy::authorize_port;

use crate::{Daemon, Error};

pub(crate) fn authorize(daemon: &Daemon, blob: &str) -> Result<(), Error> {
    let denied = || {
        Error::Unauthorized(muster_agent::display!(
            daemon_errors::SSH_DEVICE_KEY_NOT_AUTHORIZED_TCP
        ))
    };
    let peer = muster_terminal::ssh::login_device_id(blob).ok_or_else(denied)?;
    let roster = daemon.roster().read().unwrap();
    let policy = daemon.policy().read().unwrap();
    if peer == daemon.device_id()
        || !authorize_port(roster.state(), &peer, &policy, Proto::Tcp, 22).is_allow()
    {
        return Err(denied());
    }
    Ok(())
}

/// Older service units pass this path at startup. A stale export would
/// let sshd accept the key before consulting AuthorizedKeysCommand.
pub(crate) fn retire_export(path: &Path) -> anyhow::Result<()> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    anyhow::ensure!(
        meta.is_file(),
        "expected a regular Muster key export at {}",
        path.display()
    );
    let mut lines = BufReader::new(std::fs::File::open(path)?).lines();
    anyhow::ensure!(
        lines.next().transpose()?.as_deref()
            == Some("# managed by musterd: members that may reach tcp/22 here"),
        "unrecognized SSH key file at {}; migrate it manually",
        path.display()
    );
    drop(lines);
    std::fs::remove_file(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn locked_target_checks_current_policy_for_each_login() {
        use muster_core::{Author, DeviceKind, DeviceRecord, HwSigner, SoftSigner};
        use muster_proto::v1::{self, request::Req, response::Resp};
        use std::sync::Arc;

        struct Locked;
        impl muster_platform::Platform for Locked {
            fn locked(&self) -> bool {
                true
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let mut config = crate::DaemonConfig::new(dir.path());
        config.agent = None;
        config.cloud = false;
        config.vnet = false;
        config.bind = "127.0.0.1:0".parse().unwrap();
        let daemon = Daemon::start_with(
            config,
            Arc::new(Locked),
            Some(Arc::new(SoftSigner::generate())),
        )
        .await
        .unwrap();
        daemon
            .create_network("test", "192.168.14.0/24")
            .await
            .unwrap();
        let peer = SoftSigner::generate().public_key();
        let mut phone = DeviceRecord::new(peer.clone(), "Phone", DeviceKind::Phone);
        phone.scopes.insert("net:tcp/22".parse().unwrap());
        let entry = Author {
            roster: &daemon.roster().read().unwrap(),
            signer: &**daemon.signer(),
        }
        .add(phone)
        .unwrap();
        daemon.node().publish(entry).unwrap();
        let client =
            muster_rpc::Client::new(muster_local::connect(&daemon.socket_path()).await.unwrap());
        let key = muster_terminal::ssh::authorized_key_line(&peer, "").unwrap();
        let lookup = Req::AuthorizeLoginKey(v1::AuthorizeLoginKeyRequest {
            blob: key.split_ascii_whitespace().nth(1).unwrap().into(),
        });
        let mut policy = daemon.policy_view();
        policy.open_ports = vec!["tcp/22".into()];
        assert!(!policy.allow_locked_control);
        daemon.set_policy(&policy).unwrap();
        assert!(matches!(
            client.call(lookup.clone()).await.unwrap(),
            Resp::Ack(_)
        ));
        policy.open_ports.clear();
        daemon.set_policy(&policy).unwrap();
        assert!(matches!(
            client.call(lookup.clone()).await,
            Err(muster_rpc::Error::Remote {
                code: v1::error::Code::Unauthorized,
                ..
            })
        ));
        policy.open_ports.push("tcp/22".into());
        daemon.set_policy(&policy).unwrap();
        assert!(matches!(
            client.call(lookup.clone()).await.unwrap(),
            Resp::Ack(_)
        ));
        daemon.remove_member(&peer.device_id().to_hex()).unwrap();
        assert!(matches!(
            client.call(lookup).await,
            Err(muster_rpc::Error::Remote {
                code: v1::error::Code::Unauthorized,
                ..
            })
        ));
        daemon.shutdown().await;
    }

    #[test]
    fn retires_only_a_managed_export_and_can_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("authorized_keys");
        std::fs::write(&path, "other keys\n").unwrap();
        assert!(retire_export(&path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "other keys\n");
        std::fs::write(
            &path,
            "# managed by musterd: members that may reach tcp/22 here\nold key\n",
        )
        .unwrap();
        retire_export(&path).unwrap();
        assert!(!path.exists());
        retire_export(&path).unwrap();
    }
}
