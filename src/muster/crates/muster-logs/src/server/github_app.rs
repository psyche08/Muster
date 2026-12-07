//! Problem reports filed as a GitHub App (ADR 0395). The owner creates the
//! App from a manifest ([`super::setup`]), and GitHub hands its id and
//! private key straight to the collector, which keeps them in
//! `<root>/github-app.json` (mode 0600). No token passes through a person.
//!
//! Before filing, the collector signs a short JWT with the key, looks up
//! the App's installation on the repository and takes an installation
//! token for that repository alone ([`super::github`]). GitHub's tokens last
//! an hour; the collector reuses one for 50 minutes.

use std::fmt;
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

use reqwest::header::HeaderValue;
use ring::signature::{RSA_PKCS1_SHA256, RsaKeyPair};
use rustls::pki_types::PrivateKeyDer;
use serde::{Deserialize, Serialize};
use serde_json::json;

/// The App's credentials, under the collector's root.
pub const CREDENTIALS: &str = "github-app.json";
/// How long an installation token is reused (GitHub's last an hour).
pub const TOKEN_REUSE: Duration = Duration::from_secs(50 * 60);
/// A JWT's life. GitHub allows ten minutes at most; `iat` is set a minute
/// back for clock drift.
const JWT_LIFE: u64 = 9 * 60;

/// What GitHub returns when it converts a manifest, as kept on disk. The
/// client secret and webhook secret it also returns are not kept.
#[derive(Clone, Serialize, Deserialize)]
pub struct Credentials {
    pub id: u64,
    pub slug: String,
    pub pem: String,
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credentials")
            .field("id", &self.id)
            .field("slug", &self.slug)
            .finish_non_exhaustive()
    }
}

/// The saved credentials, if any. A damaged file is an error, not "none":
/// setting up again over it would need the owner to remove it first.
pub fn load(root: &Path) -> io::Result<Option<Credentials>> {
    match std::fs::read(root.join(CREDENTIALS)) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Saves the credentials (mode 0600). Never replaces saved ones: a second
/// setup fails with `AlreadyExists`.
pub fn save(root: &Path, credentials: &Credentials) -> io::Result<()> {
    let path = root.join(CREDENTIALS);
    let temp = root.join(format!("{CREDENTIALS}.tmp"));
    match std::fs::remove_file(&temp) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let bytes = serde_json::to_vec_pretty(credentials).map_err(io::Error::other)?;
    super::reports::write_private(&temp, &bytes)?;
    // A hard link is created only if the name is free, so a racing setup
    // cannot replace the first one's key.
    let linked = std::fs::hard_link(&temp, &path);
    let _ = std::fs::remove_file(&temp);
    linked
}

/// An App's identity and signing key, and the installation token in use.
pub struct App {
    id: u64,
    slug: String,
    key: RsaKeyPair,
    pub(super) token: tokio::sync::Mutex<Option<(HeaderValue, Instant)>>,
}

impl fmt::Debug for App {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("App")
            .field("id", &self.id)
            .field("slug", &self.slug)
            .finish_non_exhaustive()
    }
}

impl App {
    pub fn new(credentials: &Credentials) -> Result<Self, String> {
        if !valid_slug(&credentials.slug) {
            return Err(format!(
                "GitHub App slug {:?}: not a slug",
                credentials.slug
            ));
        }
        Ok(Self {
            id: credentials.id,
            slug: credentials.slug.clone(),
            key: key_pair(&credentials.pem)?,
            token: tokio::sync::Mutex::new(None),
        })
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn slug(&self) -> &str {
        &self.slug
    }

    /// An RS256 JWT naming the App, valid from a minute before `now`
    /// (Unix seconds) for the next nine minutes.
    pub fn jwt(&self, now: u64) -> Result<String, String> {
        let header = base64url(br#"{"alg":"RS256","typ":"JWT"}"#);
        let claims = json!({
            "iat": now.saturating_sub(60),
            "exp": now + JWT_LIFE,
            "iss": self.id,
        });
        let input = format!("{header}.{}", base64url(claims.to_string().as_bytes()));
        let mut signature = vec![0; self.key.public().modulus_len()];
        self.key
            .sign(
                &RSA_PKCS1_SHA256,
                &ring::rand::SystemRandom::new(),
                input.as_bytes(),
                &mut signature,
            )
            .map_err(|_| "GitHub App key: signing failed".to_owned())?;
        Ok(format!("{input}.{}", base64url(&signature)))
    }
}

/// The RSA key in a PEM, PKCS#1 (as GitHub issues it) or PKCS#8.
pub(super) fn key_pair(pem: &str) -> Result<RsaKeyPair, String> {
    let der = rustls_pemfile::private_key(&mut pem.as_bytes())
        .map_err(|e| format!("GitHub App key: {e}"))?
        .ok_or("GitHub App key: no private key in the PEM")?;
    match &der {
        PrivateKeyDer::Pkcs1(key) => RsaKeyPair::from_der(key.secret_pkcs1_der()),
        PrivateKeyDer::Pkcs8(key) => RsaKeyPair::from_pkcs8(key.secret_pkcs8_der()),
        _ => return Err("GitHub App key: not an RSA key".into()),
    }
    .map_err(|e| format!("GitHub App key: {e}"))
}

/// An App slug as GitHub makes them: lowercase letters, digits and dashes.
pub fn valid_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= 100
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Base64url without padding (RFC 4648 §5), as JWTs use.
pub(super) fn base64url(bytes: &[u8]) -> String {
    super::github::base64(bytes)
        .trim_end_matches('=')
        .chars()
        .map(|c| match c {
            '+' => '-',
            '/' => '_',
            c => c,
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::OnceLock;

    use ring::signature::{RSA_PKCS1_2048_8192_SHA256, UnparsedPublicKey};

    use super::*;

    /// A throwaway RSA key, made once per test run by the `openssl` CLI.
    /// Source control holds no private key (docs/PUBLIC_CONTENT.md).
    pub(crate) fn test_pem() -> &'static str {
        static PEM: OnceLock<String> = OnceLock::new();
        PEM.get_or_init(|| {
            let out = std::process::Command::new("openssl")
                .args(["genrsa", "2048"])
                .stderr(std::process::Stdio::null())
                .output()
                .expect("these tests need the openssl CLI to make a throwaway RSA key");
            assert!(out.status.success(), "openssl genrsa failed");
            String::from_utf8(out.stdout).unwrap()
        })
    }

    pub(crate) fn credentials() -> Credentials {
        Credentials {
            id: 4242,
            slug: "muster-reports-fixture".into(),
            pem: test_pem().into(),
        }
    }

    /// Base64url without padding, decoded.
    pub(crate) fn unbase64url(text: &str) -> Option<Vec<u8>> {
        let mut bits = 0u32;
        let mut held = 0;
        let mut out = Vec::new();
        for c in text.bytes() {
            let value = match c {
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'-' => 62,
                b'_' => 63,
                _ => return None,
            };
            bits = (bits << 6) | u32::from(value);
            held += 6;
            if held >= 8 {
                held -= 8;
                out.push((bits >> held) as u8);
            }
        }
        Some(out)
    }

    /// The claims of a JWT whose RS256 signature `pem`'s key made.
    pub(crate) fn verify(jwt: &str, pem: &str) -> Option<serde_json::Value> {
        let (input, signature) = jwt.rsplit_once('.')?;
        let (header, claims) = input.split_once('.')?;
        let header: serde_json::Value = serde_json::from_slice(&unbase64url(header)?).ok()?;
        if header["alg"] != "RS256" {
            return None;
        }
        let public = key_pair(pem).ok()?.public().as_ref().to_vec();
        UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, public)
            .verify(input.as_bytes(), &unbase64url(signature)?)
            .ok()?;
        serde_json::from_slice(&unbase64url(claims)?).ok()
    }

    #[test]
    fn base64url_drops_padding_and_swaps_symbols() {
        assert_eq!(base64url(b""), "");
        assert_eq!(base64url(b"f"), "Zg");
        assert_eq!(base64url(b"foob"), "Zm9vYg");
        assert_eq!(base64url(&[0xfb, 0xff, 0xbf]), "-_-_");
        assert_eq!(unbase64url("-_-_").unwrap(), [0xfb, 0xff, 0xbf]);
        assert_eq!(unbase64url("Zm9vYg").unwrap(), b"foob");
    }

    #[test]
    fn the_jwt_is_rs256_names_the_app_and_lives_nine_minutes() {
        let app = App::new(&credentials()).unwrap();
        let now = 1_796_601_600;
        let jwt = app.jwt(now).unwrap();
        let claims = verify(&jwt, test_pem()).expect("signature verifies");
        assert_eq!(claims["iss"], 4242);
        assert_eq!(claims["iat"], now - 60);
        assert_eq!(claims["exp"], now + 540);
        let mut forged = jwt.clone();
        forged.insert_str(jwt.find('.').unwrap() + 1, "e30");
        assert!(verify(&forged, test_pem()).is_none());
    }

    #[test]
    fn keys_and_slugs_are_checked_and_the_key_is_never_shown() {
        let mut bad = credentials();
        bad.pem = "not a key".into();
        assert!(App::new(&bad).is_err());
        let mut bad = credentials();
        bad.slug = "Muster Reports".into();
        assert!(App::new(&bad).is_err());
        assert!(valid_slug("muster-reports-0a1b2c") && !valid_slug("a/b") && !valid_slug(""));
        let app = App::new(&credentials()).unwrap();
        for shown in [format!("{app:?}"), format!("{:?}", credentials())] {
            assert!(shown.contains("muster-reports-fixture"), "{shown}");
            assert!(!shown.contains("PRIVATE KEY"), "{shown}");
        }
    }

    #[test]
    fn credentials_are_saved_private_and_never_replaced() {
        let root = tempfile::tempdir().unwrap();
        assert!(load(root.path()).unwrap().is_none());
        save(root.path(), &credentials()).unwrap();
        let loaded = load(root.path()).unwrap().unwrap();
        assert_eq!((loaded.id, loaded.pem.as_str()), (4242, test_pem()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(root.path().join(CREDENTIALS))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let mut other = credentials();
        other.id = 1;
        let again = save(root.path(), &other).unwrap_err();
        assert_eq!(again.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(load(root.path()).unwrap().unwrap().id, 4242);
        assert!(!root.path().join(format!("{CREDENTIALS}.tmp")).exists());
        std::fs::write(root.path().join(CREDENTIALS), "{").unwrap();
        assert!(load(root.path()).is_err());
    }
}
