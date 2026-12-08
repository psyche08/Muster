//! The device key against a TPM simulator (ADR 0404). Start one and name its
//! command port, then run the tests:
//!
//!   swtpm socket --tpm2 --server type=tcp,port=2321 --ctrl type=tcp,port=2322 \
//!     --flags not-need-init,startup-clear --tpmstate dir=$(mktemp -d)
//!   MUSTER_TPM_SIMULATOR=127.0.0.1:2321 cargo test -p muster-linux-tpm
//!
//! Without the variable the tests return early. `MUSTER_TPM_DEVICE=1` runs
//! the same checks against this machine's /dev/tpmrm0 instead.

use std::io::{Read, Write};

use muster_core::HwSigner;
use muster_linux_tpm::{CharDevice, DEVICE, Tpm, Transport};

/// The TCG simulator's command channel (swtpm, ms-tpm-20-ref).
struct Simulator(std::net::TcpStream);

impl Transport for Simulator {
    fn transact(&mut self, command: &[u8]) -> std::io::Result<Vec<u8>> {
        let mut frame = Vec::with_capacity(9 + command.len());
        frame.extend_from_slice(&8u32.to_be_bytes()); // TPM_SEND_COMMAND
        frame.push(0); // locality
        frame.extend_from_slice(&(command.len() as u32).to_be_bytes());
        frame.extend_from_slice(command);
        self.0.write_all(&frame)?;
        let mut len = [0u8; 4];
        self.0.read_exact(&mut len)?;
        let mut response = vec![0u8; u32::from_be_bytes(len) as usize];
        self.0.read_exact(&mut response)?;
        let mut ack = [0u8; 4];
        self.0.read_exact(&mut ack)?;
        Ok(response)
    }
}

fn transport() -> Option<Box<dyn Transport>> {
    if std::env::var_os("MUSTER_TPM_DEVICE").is_some() {
        return Some(Box::new(CharDevice::open(DEVICE).unwrap()));
    }
    let address = std::env::var("MUSTER_TPM_SIMULATOR").ok()?;
    Some(Box::new(Simulator(
        std::net::TcpStream::connect(address).unwrap(),
    )))
}

#[test]
fn the_device_key_is_stable_and_signs() {
    let Some(first) = transport() else {
        eprintln!("no MUSTER_TPM_SIMULATOR or MUSTER_TPM_DEVICE: skipped");
        return;
    };
    let tpm = Tpm::with_transport(first).unwrap();
    let id = tpm.public_key().device_id();
    eprintln!("TPM {} device {}", tpm.manufacturer(), id.fingerprint());
    assert_eq!(tpm.backend(), "tpm");
    let started = std::time::Instant::now();
    for n in 0..8u8 {
        let message = [b"muster" as &[u8], &[n]].concat();
        let signature = tpm.sign(&message).unwrap();
        tpm.public_key().verify(&message, &signature).unwrap();
        assert!(tpm.public_key().verify(b"other", &signature).is_err());
    }
    eprintln!("8 signatures in {:?}", started.elapsed());
    drop(tpm);
    // Derived from the owner seed, not stored: the same key on every open.
    let again = Tpm::with_transport(transport().unwrap()).unwrap();
    assert_eq!(again.public_key().device_id(), id);
}

/// Two daemons' worth of opens at once: the resource manager gives each its
/// own object. (swtpm serves one connection at a time, so device only.)
#[test]
fn two_open_signers_share_the_key() {
    if std::env::var_os("MUSTER_TPM_DEVICE").is_none() {
        return;
    }
    let (Some(a), Some(b)) = (transport(), transport()) else {
        return;
    };
    let a = Tpm::with_transport(a).unwrap();
    let b = Tpm::with_transport(b).unwrap();
    assert_eq!(a.public_key(), b.public_key());
    let signature = b.sign(b"from b").unwrap();
    a.public_key().verify(b"from b", &signature).unwrap();
}
