//! musterd's stored API keys on Windows: the LLM gateways and voice input
//! (ADR 0010, ADR 0019). Windows has no per-program keychain, and Credential
//! Manager caps an entry at 2,560 bytes, less than one gateway record may
//! need. Each secret is a file in the daemon's own directory, sealed with the
//! signed-in user's DPAPI key. Another program running as the same user can
//! open it, unlike the Mac keychain item; another account, a copied disk or a
//! backup cannot. The folder admits this user alone, so another account cannot
//! read the sealed bytes either.

use std::{
    fs,
    io::{ErrorKind, Read, Write},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    ptr,
};
use windows_sys::Win32::{
    Foundation::{GetLastError, LocalFree},
    Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    },
    Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT,
};

/// More than sixteen gateways with the longest keys need.
const LIMIT: usize = 1 << 20;

/// One secret of this daemon. The methods match the Mac keychain item's, so
/// callers do not differ by platform.
pub struct Secret {
    path: PathBuf,
    /// Binds the sealed bytes to this item: a file moved over another one
    /// does not open. It is not a secret.
    purpose: Vec<u8>,
    label: Vec<u16>,
}

impl Secret {
    pub fn new(dir: &Path, service: &str, account: &str, label: &str) -> Self {
        Self {
            path: dir
                .join("secrets")
                .join(format!("{service}.{account}.dpapi")),
            purpose: format!("{service}\0{account}").into_bytes(),
            label: label.encode_utf16().chain([0]).collect(),
        }
    }

    pub fn set(&self, secret: &str) -> Result<(), String> {
        if secret.is_empty() || secret.len() > LIMIT / 2 {
            return Err("the secret has an unusable length".into());
        }
        let sealed = self.convert(secret.as_bytes(), true)?;
        self.folder()?;
        // Readers see the old secret or the new one, never part of either.
        let part = self
            .path
            .with_extension(format!("{:016x}.part", rand::random::<u64>()));
        let written = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&part)
            .and_then(|mut file| {
                file.write_all(&sealed)?;
                file.sync_all()
            })
            .and_then(|()| fs::rename(&part, &self.path));
        written.map_err(|e| {
            let _ = fs::remove_file(&part);
            failed("write", &e)
        })
    }

    /// Makes the folder the first time. A link in its place would put the
    /// secret somewhere else.
    fn folder(&self) -> Result<(), String> {
        let dir = self.path.parent().expect("a secret lives in a folder");
        if let Some(root) = dir.parent() {
            fs::create_dir_all(root).map_err(|e| failed("write", &e))?;
        }
        match muster_local::create_private_directory(dir) {
            Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(failed("write", &e)),
            _ => {}
        }
        let found = fs::symlink_metadata(dir).map_err(|e| failed("write", &e))?;
        if !found.is_dir() || found.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err("the folder of the stored keys is not a plain folder".into());
        }
        Ok(())
    }

    pub fn exists(&self) -> bool {
        self.path.is_file()
    }

    /// The secret, or `None` when there is none. DPAPI never asks the person
    /// here, whatever `interactive` says.
    pub fn get(&self, _interactive: bool) -> Result<Option<String>, String> {
        let file = match fs::File::open(&self.path) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(failed("read", &e)),
        };
        let mut sealed = Vec::new();
        file.take(LIMIT as u64 + 1)
            .read_to_end(&mut sealed)
            .map_err(|e| failed("read", &e))?;
        if sealed.len() > LIMIT {
            return Err("the stored key is too large".into());
        }
        let plain = self.convert(&sealed, false)?;
        String::from_utf8(plain)
            .map(Some)
            .map_err(|_| "the stored key is not text".into())
    }

    /// Needs no readable secret, so a key that no longer opens (a reset
    /// Windows password) can still be removed.
    pub fn delete(&self) -> Result<(), String> {
        match fs::remove_file(&self.path) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(failed("remove", &e)),
            _ => Ok(()),
        }
    }

    fn convert(&self, input: &[u8], seal: bool) -> Result<Vec<u8>, String> {
        let source = blob(input)?;
        let purpose = blob(&self.purpose)?;
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: ptr::null_mut(),
        };
        // SAFETY: the blobs borrow live buffers the calls only read; `out`
        // receives a LocalAlloc buffer that `take` clears and frees.
        let done = unsafe {
            if seal {
                CryptProtectData(
                    &source,
                    self.label.as_ptr(),
                    &purpose,
                    ptr::null(),
                    ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut out,
                )
            } else {
                CryptUnprotectData(
                    &source,
                    ptr::null_mut(),
                    &purpose,
                    ptr::null(),
                    ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut out,
                )
            }
        };
        if done == 0 {
            // SAFETY: reads this thread's last error.
            let code = unsafe { GetLastError() };
            return Err(format!("Windows data protection error {code:#010x}"));
        }
        take(out).ok_or_else(|| "the stored key is empty".into())
    }
}

fn failed(action: &str, error: &std::io::Error) -> String {
    format!("could not {action} the stored key: {}", error.kind())
}

fn blob(bytes: &[u8]) -> Result<CRYPT_INTEGER_BLOB, String> {
    Ok(CRYPT_INTEGER_BLOB {
        cbData: bytes
            .len()
            .try_into()
            .map_err(|_| "the stored key is too large".to_owned())?,
        pbData: bytes.as_ptr().cast_mut(),
    })
}

fn take(out: CRYPT_INTEGER_BLOB) -> Option<Vec<u8>> {
    if out.pbData.is_null() {
        return None;
    }
    // SAFETY: DPAPI returned `cbData` bytes from LocalAlloc. The copy it
    // leaves behind may be the plain key, so it is cleared before the free.
    unsafe {
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        for offset in 0..out.cbData as usize {
            ptr::write_volatile(out.pbData.add(offset), 0);
        }
        LocalFree(out.pbData.cast());
        Some(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secret(dir: &Path, service: &str) -> Secret {
        Secret::new(dir, service, "api-key", "Synthetic key")
    }

    #[test]
    fn a_secret_survives_a_restart_and_never_reaches_the_disk_in_the_clear() {
        let dir = tempfile::tempdir().unwrap();
        let item = secret(dir.path(), "test.gateway");
        assert!(!item.exists());
        assert_eq!(item.get(false), Ok(None));
        // Longer than Credential Manager would take.
        let long = "synthetic-key-".repeat(5_000);
        item.set("synthetic-first").unwrap();
        item.set(&long).unwrap();
        let again = secret(dir.path(), "test.gateway");
        assert!(again.exists());
        assert_eq!(again.get(false).unwrap().as_deref(), Some(long.as_str()));
        let folder = dir.path().join("secrets");
        let files: Vec<_> = fs::read_dir(&folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(files.len(), 1, "no partial file is left: {files:?}");
        let bytes = fs::read(&files[0]).unwrap();
        assert!(!bytes.windows(9).any(|part| part == b"synthetic"));
        again.delete().unwrap();
        again.delete().unwrap();
        assert!(!item.exists());
    }

    #[test]
    fn a_moved_or_damaged_secret_does_not_open_but_can_be_removed() {
        let dir = tempfile::tempdir().unwrap();
        let (voice, gateway) = (
            secret(dir.path(), "test.voice"),
            secret(dir.path(), "test.gateway"),
        );
        voice.set("synthetic").unwrap();
        fs::copy(&voice.path, &gateway.path).unwrap();
        assert!(gateway.get(false).is_err());
        let mut bytes = fs::read(&voice.path).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(&voice.path, bytes).unwrap();
        assert!(voice.get(false).is_err());
        voice.delete().unwrap();
        assert_eq!(voice.get(false), Ok(None));
        assert!(voice.set("").is_err());
    }

    #[test]
    fn the_folder_is_private_and_never_a_link() {
        let dir = tempfile::tempdir().unwrap();
        let item = secret(dir.path(), "test.voice");
        item.set("synthetic").unwrap();
        let folder = dir.path().join("secrets");
        // Made for this user alone: nothing is inherited from the profile.
        let listed = std::process::Command::new("icacls")
            .arg(&folder)
            .output()
            .unwrap();
        let listed = String::from_utf8_lossy(&listed.stdout).into_owned();
        assert_eq!(listed.matches("(F)").count(), 1, "{listed}");
        assert!(!listed.contains("(I)"), "{listed}");

        fs::remove_dir_all(&folder).unwrap();
        let elsewhere = dir.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        // A junction needs no privilege, unlike a symbolic link.
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([&folder, &elsewhere])
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        assert!(item.set("synthetic").is_err());
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
        fs::remove_dir(&folder).unwrap();
    }
}
