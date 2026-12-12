//! The Linux device key (ADR 0404): a non-exportable ECDSA P-256 key inside
//! the TPM 2.0, reached through the kernel's resource manager (`/dev/tpmrm0`).
//!
//! The key is a *primary* key of the owner hierarchy. The TPM derives it from
//! its owner seed and the fixed template below, so the same key comes back on
//! every start and no key blob is stored anywhere. The template makes it a
//! signing key that never leaves the TPM (fixedTPM, fixedParent,
//! sensitiveDataOrigin). Clearing the TPM's owner hierarchy replaces the seed
//! and with it the key: the machine is then a different device and pairs
//! again. The owner hierarchy must have no authorization value, which is how
//! Linux distributions leave it.
//!
//! Only three commands are used (CreatePrimary, Sign, FlushContext, plus a
//! GetCapability for the log), encoded here by hand so the daemon needs no
//! TSS library. `Tpm::with_transport` takes any byte channel to a TPM; the
//! simulator test drives the same commands through swtpm's command port.

use std::io::{Read, Write};
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail, ensure};
use muster_core::{Error, HwSigner, PublicKey};
use p256::ecdsa::Signature;
use sha2::{Digest, Sha256};

/// The kernel's TPM resource manager: transient objects belong to the open
/// file, so the device key lives exactly as long as this signer.
pub const DEVICE: &str = "/dev/tpmrm0";

/// Carries one command to the TPM and returns its whole response.
pub trait Transport: Send {
    fn transact(&mut self, command: &[u8]) -> std::io::Result<Vec<u8>>;
}

/// A TPM character device. The kernel takes one whole command per write and
/// returns one whole response per read.
pub struct CharDevice(std::fs::File);

impl CharDevice {
    /// Only the kernel resource manager may back the service's device key.
    #[cfg(target_os = "linux")]
    pub fn from_service(file: std::fs::File) -> Result<Self> {
        use std::os::unix::fs::{FileTypeExt, MetadataExt};
        let actual = file.metadata()?;
        let expected = std::fs::metadata(DEVICE)?;
        ensure!(
            actual.file_type().is_char_device()
                && expected.file_type().is_char_device()
                && actual.rdev() == expected.rdev(),
            "the service did not receive the TPM resource manager"
        );
        Ok(Self(file))
    }

    pub fn open(path: &str) -> Result<Self> {
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
        {
            Ok(file) => Ok(Self(file)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => bail!(
                "no TPM: {path} does not exist. Muster on Linux requires a TPM 2.0; \
                 enable it in the firmware setup (often \"TPM\", \"Security Device Support\" \
                 or \"fTPM\") and check that the kernel lists it under /sys/class/tpm"
            ),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                bail!("cannot open {path}: {e}. Check the system service's OpenFile device handoff")
            }
            Err(e) => Err(anyhow!("open {path}: {e}")),
        }
    }
}

impl Transport for CharDevice {
    fn transact(&mut self, command: &[u8]) -> std::io::Result<Vec<u8>> {
        let written = self.0.write(command)?;
        if written != command.len() {
            return Err(std::io::Error::other("short write to the TPM"));
        }
        let mut response = vec![0u8; 4096];
        let read = self.0.read(&mut response)?;
        response.truncate(read);
        Ok(response)
    }
}

// TPM 2.0 Library, Part 2 (Structures).
const ST_NO_SESSIONS: u16 = 0x8001;
const ST_SESSIONS: u16 = 0x8002;
const ST_HASHCHECK: u16 = 0x8024;
const CC_CREATE_PRIMARY: u32 = 0x0000_0131;
const CC_SIGN: u32 = 0x0000_015D;
const CC_FLUSH_CONTEXT: u32 = 0x0000_0165;
const CC_GET_CAPABILITY: u32 = 0x0000_017A;
const RH_OWNER: u32 = 0x4000_0001;
const RH_NULL: u32 = 0x4000_0007;
const RS_PW: u32 = 0x4000_0009;
const ALG_SHA256: u16 = 0x000B;
const ALG_NULL: u16 = 0x0010;
const ALG_ECDSA: u16 = 0x0018;
const ALG_ECC: u16 = 0x0023;
const ECC_NIST_P256: u16 = 0x0003;
const CAP_TPM_PROPERTIES: u32 = 6;
const PT_MANUFACTURER: u32 = 0x105;

const FIXED_TPM: u32 = 1 << 1;
const FIXED_PARENT: u32 = 1 << 4;
const SENSITIVE_DATA_ORIGIN: u32 = 1 << 5;
const USER_WITH_AUTH: u32 = 1 << 6;
const NO_DA: u32 = 1 << 10;
const RESTRICTED: u32 = 1 << 16;
const DECRYPT: u32 = 1 << 17;
const SIGN: u32 = 1 << 18;
/// A key that never leaves this TPM, made inside it, used only to sign.
const ATTRIBUTES: u32 =
    FIXED_TPM | FIXED_PARENT | SENSITIVE_DATA_ORIGIN | USER_WITH_AUTH | NO_DA | SIGN;
const REQUIRED: u32 = FIXED_TPM | FIXED_PARENT | SENSITIVE_DATA_ORIGIN | SIGN;

/// Distinguishes Muster's primary key from any other key made from the
/// same owner seed. Changing it would make every Linux device a new device.
const UNIQUE_LABEL: &[u8] = b"MUSTER-LINUX-DEVICE-KEY-V1";

const RC_RETRY: u32 = 0x922;
const RC_YIELDED: u32 = 0x908;
const RC_TESTING: u32 = 0x90A;

/// A TPM response code that is not success.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResponseCode(pub u32);

impl ResponseCode {
    /// The error number of a format-one code, without the parameter, handle
    /// or session it names.
    fn base(self) -> u32 {
        if self.0 & 0x080 != 0 {
            0x080 | (self.0 & 0x03F)
        } else {
            self.0
        }
    }

    fn lost_object(self) -> bool {
        // TPM_RC_HANDLE, TPM_RC_REFERENCE_H0
        self.base() == 0x08B || self.0 == 0x910
    }
}

impl std::fmt::Display for ResponseCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "response code {:#05x}", self.0)?;
        match self.base() {
            // TPM_RC_AUTH_FAIL, TPM_RC_BAD_AUTH
            0x08E | 0x0A2 => write!(
                f,
                " (the owner hierarchy has an authorization value; Muster needs it empty, \
                 as Linux distributions leave it)"
            ),
            0x921 => write!(f, " (the TPM is in dictionary-attack lockout)"),
            0x101 => write!(f, " (the TPM is in failure mode)"),
            0x100 => write!(f, " (the TPM was not started)"),
            _ => Ok(()),
        }
    }
}

struct Out(Vec<u8>);

impl Out {
    fn command(tag: u16, code: u32) -> Self {
        let mut out = Self(Vec::with_capacity(128));
        out.u16(tag).u32(0).u32(code);
        out
    }

    fn u8(&mut self, value: u8) -> &mut Self {
        self.0.push(value);
        self
    }

    fn u16(&mut self, value: u16) -> &mut Self {
        self.0.extend_from_slice(&value.to_be_bytes());
        self
    }

    fn u32(&mut self, value: u32) -> &mut Self {
        self.0.extend_from_slice(&value.to_be_bytes());
        self
    }

    /// A TPM2B: a two-byte length, then the bytes.
    fn sized(&mut self, bytes: &[u8]) -> &mut Self {
        self.u16(bytes.len() as u16);
        self.0.extend_from_slice(bytes);
        self
    }

    /// The password session with an empty value: the owner hierarchy's for
    /// CreatePrimary, the key's own (it has none) for Sign.
    fn empty_password(&mut self) -> &mut Self {
        self.u32(9).u32(RS_PW).sized(&[]).u8(0).sized(&[])
    }

    fn finish(mut self) -> Vec<u8> {
        let size = self.0.len() as u32;
        self.0[2..6].copy_from_slice(&size.to_be_bytes());
        self.0
    }
}

struct In<'a> {
    bytes: &'a [u8],
}

impl<'a> In<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        ensure!(
            self.bytes.len() >= n,
            "TPM response is shorter than its fields"
        );
        let (head, rest) = self.bytes.split_at(n);
        self.bytes = rest;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into()?))
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into()?))
    }

    fn sized(&mut self) -> Result<&'a [u8]> {
        let n = self.u16()? as usize;
        self.take(n)
    }

    fn expect(&mut self, value: u16, what: &str) -> Result<()> {
        let got = self.u16()?;
        ensure!(
            got == value,
            "TPM returned {what} {got:#06x}, not {value:#06x}"
        );
        Ok(())
    }
}

/// Sends `command` and returns the response after its header. The TPM may
/// ask to be asked again while it tests itself or is busy.
fn call(transport: &mut dyn Transport, command: &[u8]) -> Result<Vec<u8>> {
    for attempt in 0..20u64 {
        let response = transport.transact(command).context("TPM transport")?;
        let mut header = In { bytes: &response };
        let _tag = header.u16()?;
        let size = header.u32()? as usize;
        let code = header.u32()?;
        ensure!(
            size == response.len(),
            "TPM response size {size} != {}",
            response.len()
        );
        match code {
            0 => return Ok(response[10..].to_vec()),
            RC_RETRY | RC_YIELDED | RC_TESTING => {
                std::thread::sleep(Duration::from_millis(20 * (attempt + 1)));
            }
            other => return Err(anyhow::Error::new(TpmError(ResponseCode(other)))),
        }
    }
    bail!("the TPM stayed busy")
}

#[derive(Debug)]
struct TpmError(ResponseCode);

impl std::fmt::Display for TpmError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for TpmError {}

fn response_code(error: &anyhow::Error) -> Option<ResponseCode> {
    error.downcast_ref::<TpmError>().map(|e| e.0)
}

fn template() -> Vec<u8> {
    let unique = Sha256::digest(UNIQUE_LABEL);
    let mut public = Out(Vec::new());
    public
        .u16(ALG_ECC)
        .u16(ALG_SHA256)
        .u32(ATTRIBUTES)
        .sized(&[]) // authPolicy
        .u16(ALG_NULL) // symmetric
        .u16(ALG_ECDSA)
        .u16(ALG_SHA256)
        .u16(ECC_NIST_P256)
        .u16(ALG_NULL) // kdf
        .sized(&unique)
        .sized(&[]);
    public.0
}

fn create_primary_command() -> Vec<u8> {
    let mut command = Out::command(ST_SESSIONS, CC_CREATE_PRIMARY);
    command
        .u32(RH_OWNER)
        .empty_password()
        .u16(4) // inSensitive: empty userAuth, empty data
        .sized(&[])
        .sized(&[])
        .sized(&template())
        .sized(&[]) // outsideInfo
        .u32(0); // creationPCR: none
    command.finish()
}

/// The key's uncompressed SEC1 point, from a TPMT_PUBLIC the TPM returned,
/// after checking that it is the key the template asked for.
fn parse_public(public: &[u8]) -> Result<[u8; 65]> {
    let mut p = In { bytes: public };
    p.expect(ALG_ECC, "key type")?;
    p.expect(ALG_SHA256, "name algorithm")?;
    let attributes = p.u32()?;
    ensure!(
        attributes & REQUIRED == REQUIRED && attributes & (RESTRICTED | DECRYPT) == 0,
        "TPM key attributes {attributes:#010x} are not a non-exportable signing key"
    );
    let _policy = p.sized()?;
    p.expect(ALG_NULL, "symmetric algorithm")?;
    p.expect(ALG_ECDSA, "signing scheme")?;
    p.expect(ALG_SHA256, "signing hash")?;
    p.expect(ECC_NIST_P256, "curve")?;
    p.expect(ALG_NULL, "key derivation")?;
    let x = p.sized()?;
    let y = p.sized()?;
    ensure!(
        !x.is_empty() && x.len() <= 32 && !y.is_empty() && y.len() <= 32,
        "TPM public point has coordinates of {} and {} bytes",
        x.len(),
        y.len()
    );
    let mut point = [0u8; 65];
    point[0] = 4;
    point[33 - x.len()..33].copy_from_slice(x);
    point[65 - y.len()..].copy_from_slice(y);
    Ok(point)
}

fn create_primary(transport: &mut dyn Transport) -> Result<(u32, [u8; 65])> {
    let response = call(transport, &create_primary_command()).context("TPM2_CreatePrimary")?;
    let mut r = In { bytes: &response };
    let handle = r.u32()?;
    let _parameters = r.u32()?;
    let point = parse_public(r.sized()?);
    if point.is_err() {
        flush(transport, handle);
    }
    Ok((handle, point?))
}

fn sign_command(handle: u32, digest: &[u8]) -> Vec<u8> {
    let mut command = Out::command(ST_SESSIONS, CC_SIGN);
    command
        .u32(handle)
        .empty_password()
        .sized(digest)
        .u16(ALG_ECDSA)
        .u16(ALG_SHA256)
        .u16(ST_HASHCHECK) // no ticket: the key is not restricted
        .u32(RH_NULL)
        .sized(&[]);
    command.finish()
}

/// A TPMT_SIGNATURE as the fixed-size r ‖ s pair.
fn parse_signature(response: &[u8]) -> Result<Signature> {
    let mut r = In { bytes: response };
    let _parameters = r.u32()?;
    r.expect(ALG_ECDSA, "signature algorithm")?;
    r.expect(ALG_SHA256, "signature hash")?;
    let mut bytes = [0u8; 64];
    for half in 0..2 {
        let scalar = r.sized()?;
        ensure!(
            scalar.len() <= 32,
            "TPM signature scalar of {} bytes",
            scalar.len()
        );
        bytes[32 * half + 32 - scalar.len()..32 * (half + 1)].copy_from_slice(scalar);
    }
    let signature = Signature::from_slice(&bytes).map_err(|e| anyhow!("TPM signature: {e}"))?;
    Ok(signature.normalize_s().unwrap_or(signature))
}

fn flush(transport: &mut dyn Transport, handle: u32) {
    let mut command = Out::command(ST_NO_SESSIONS, CC_FLUSH_CONTEXT);
    command.u32(handle);
    if let Err(error) = call(transport, &command.finish()) {
        log::debug!("TPM2_FlushContext {handle:#x}: {error:#}");
    }
}

fn manufacturer(transport: &mut dyn Transport) -> Result<String> {
    let mut command = Out::command(ST_NO_SESSIONS, CC_GET_CAPABILITY);
    command.u32(CAP_TPM_PROPERTIES).u32(PT_MANUFACTURER).u32(1);
    let response = call(transport, &command.finish())?;
    let mut r = In { bytes: &response };
    let _more = r.u8()?;
    ensure!(r.u32()? == CAP_TPM_PROPERTIES, "unexpected capability");
    ensure!(r.u32()? >= 1, "no TPM properties");
    ensure!(r.u32()? == PT_MANUFACTURER, "unexpected TPM property");
    let id = r.u32()?.to_be_bytes();
    Ok(String::from_utf8_lossy(&id)
        .trim_matches(|c: char| c == '\0' || c.is_whitespace())
        .to_string())
}

struct Session {
    transport: Box<dyn Transport>,
    handle: u32,
}

/// The device key in this machine's TPM.
pub struct Tpm {
    session: Mutex<Session>,
    public: PublicKey,
    manufacturer: String,
}

impl std::fmt::Debug for Tpm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tpm")
            .field("device", &self.public.device_id().short())
            .field("manufacturer", &self.manufacturer)
            .finish()
    }
}

impl Tpm {
    /// The device key of this machine's TPM, through the kernel's resource
    /// manager.
    pub fn open() -> Result<Self> {
        Self::with_transport(Box::new(CharDevice::open(DEVICE)?))
    }

    /// The device key of the TPM at the other end of `transport`, checked by
    /// signing and verifying a fresh challenge before it is used.
    pub fn with_transport(mut transport: Box<dyn Transport>) -> Result<Self> {
        let manufacturer =
            manufacturer(&mut *transport).context("TPM2_GetCapability: is this a TPM 2.0?")?;
        let (handle, point) = create_primary(&mut *transport)?;
        let public = match PublicKey::from_raw(&point) {
            Ok(public) => public,
            Err(error) => {
                flush(&mut *transport, handle);
                return Err(error.into());
            }
        };
        let tpm = Self {
            session: Mutex::new(Session { transport, handle }),
            public,
            manufacturer,
        };
        let mut challenge = b"MUSTER-LINUX-TPM-CHECK-V1\0".to_vec();
        challenge.extend_from_slice(
            &p256::elliptic_curve::rand_core::RngCore::next_u64(
                &mut p256::elliptic_curve::rand_core::OsRng,
            )
            .to_be_bytes(),
        );
        let signature = tpm.sign(&challenge)?;
        tpm.public
            .verify(&challenge, &signature)
            .context("the TPM's signature does not verify")?;
        Ok(tpm)
    }

    /// The TPM vendor's four-character ID (TPM_PT_MANUFACTURER), for logs.
    pub fn manufacturer(&self) -> &str {
        &self.manufacturer
    }

    fn sign_digest(&self, digest: &[u8]) -> Result<Signature> {
        let mut session = self.session.lock().unwrap();
        let Session { transport, handle } = &mut *session;
        match call(&mut **transport, &sign_command(*handle, digest)) {
            Ok(response) => parse_signature(&response),
            // The key is derived, not stored: if the TPM dropped the loaded
            // object, make it again and insist it is the same key.
            Err(error) if response_code(&error).is_some_and(ResponseCode::lost_object) => {
                log::warn!("TPM lost the device key object ({error:#}); recreating it");
                let (fresh, point) = create_primary(&mut **transport)?;
                *handle = fresh;
                ensure!(
                    &point == self.public.raw(),
                    "the TPM's device key changed: was its owner hierarchy cleared?"
                );
                parse_signature(&call(&mut **transport, &sign_command(*handle, digest))?)
            }
            Err(error) => Err(error),
        }
    }
}

impl Drop for Tpm {
    fn drop(&mut self) {
        let session = self.session.get_mut().unwrap_or_else(|e| e.into_inner());
        flush(&mut *session.transport, session.handle);
    }
}

impl HwSigner for Tpm {
    fn public_key(&self) -> PublicKey {
        self.public.clone()
    }

    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, Error> {
        let digest = Sha256::digest(message);
        self.sign_digest(&digest)
            .map(|signature| signature.to_der().as_bytes().to_vec())
            .map_err(|e| Error::Signature(format!("TPM sign: {e:#}")))
    }

    fn backend(&self) -> &'static str {
        "tpm"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_primary_encodes_the_owner_template() {
        let command = create_primary_command();
        assert_eq!(&command[..2], &ST_SESSIONS.to_be_bytes());
        assert_eq!(
            u32::from_be_bytes(command[2..6].try_into().unwrap()) as usize,
            command.len()
        );
        assert_eq!(&command[6..10], &CC_CREATE_PRIMARY.to_be_bytes());
        assert_eq!(&command[10..14], &RH_OWNER.to_be_bytes());
        // authorizationSize 9: TPM_RS_PW, empty nonce, attributes, empty password.
        assert_eq!(
            &command[14..27],
            &[0, 0, 0, 9, 0x40, 0, 0, 9, 0, 0, 0, 0, 0]
        );
        assert_eq!(&command[27..33], &[0, 4, 0, 0, 0, 0]);
        let template = template();
        assert_eq!(
            u16::from_be_bytes(command[33..35].try_into().unwrap()) as usize,
            template.len()
        );
        assert_eq!(&command[35..35 + template.len()], template.as_slice());
        assert_eq!(&command[35 + template.len()..], &[0, 0, 0, 0, 0, 0]);
    }

    fn public_for(point: &[u8; 65], attributes: u32) -> Vec<u8> {
        let mut out = Out(Vec::new());
        out.u16(ALG_ECC)
            .u16(ALG_SHA256)
            .u32(attributes)
            .sized(&[])
            .u16(ALG_NULL)
            .u16(ALG_ECDSA)
            .u16(ALG_SHA256)
            .u16(ECC_NIST_P256)
            .u16(ALG_NULL)
            .sized(&point[1..33])
            .sized(&point[33..]);
        out.0
    }

    #[test]
    fn public_point_is_checked_and_padded() {
        let signer = muster_core::SoftSigner::generate();
        let raw: [u8; 65] = *signer.public_key().raw();
        assert_eq!(parse_public(&public_for(&raw, ATTRIBUTES)).unwrap(), raw);
        assert!(parse_public(&public_for(&raw, ATTRIBUTES & !FIXED_TPM)).is_err());
        assert!(parse_public(&public_for(&raw, ATTRIBUTES | DECRYPT)).is_err());
        // A coordinate with a leading zero byte may come back one byte short.
        let mut short = Out(Vec::new());
        short
            .u16(ALG_ECC)
            .u16(ALG_SHA256)
            .u32(ATTRIBUTES)
            .sized(&[])
            .u16(ALG_NULL)
            .u16(ALG_ECDSA)
            .u16(ALG_SHA256)
            .u16(ECC_NIST_P256)
            .u16(ALG_NULL)
            .sized(&[7; 31])
            .sized(&[9; 32]);
        let point = parse_public(&short.0).unwrap();
        assert_eq!(point[1], 0);
        assert_eq!(&point[2..33], &[7; 31]);
    }

    /// The P-256 group order minus one: the highest valid s.
    const N_MINUS_ONE: [u8; 32] = [
        0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
        0xff, 0xbc, 0xe6, 0xfa, 0xad, 0xa7, 0x17, 0x9e, 0x84, 0xf3, 0xb9, 0xca, 0xc2, 0xfc, 0x63,
        0x25, 0x50,
    ];

    #[test]
    fn signature_scalars_are_padded_and_low_s() {
        use p256::elliptic_curve::scalar::IsHigh;
        let mut response = Out(Vec::new());
        response
            .u32(0)
            .u16(ALG_ECDSA)
            .u16(ALG_SHA256)
            .sized(&[1; 31])
            .sized(&N_MINUS_ONE);
        let signature = parse_signature(&response.0).unwrap();
        let bytes = signature.to_bytes();
        assert_eq!(bytes[0], 0);
        assert_eq!(&bytes[1..32], &[1; 31]);
        assert!(!bool::from(signature.s().is_high()));
        assert_eq!(bytes[63], 1, "n - (n - 1) = 1");
    }

    #[test]
    fn owner_password_failures_explain_themselves() {
        // TPM_RC_BAD_AUTH on session 1, as tpm2-tools reports it.
        assert!(
            ResponseCode(0x9a2)
                .to_string()
                .contains("authorization value")
        );
        assert!(
            ResponseCode(0x98e)
                .to_string()
                .contains("authorization value")
        );
        assert!(ResponseCode(0x18b).lost_object());
        assert!(!ResponseCode(0x9a2).lost_object());
    }
}
