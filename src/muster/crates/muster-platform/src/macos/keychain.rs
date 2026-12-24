//! musterd's own login-keychain items for the owner's API keys: voice
//! input (ADR 0010) and the AX agent (ADR 0024). Each feature names its own
//! item; musterd created it, so only musterd reads it back without a prompt.

use std::ffi::{CString, c_char};

unsafe extern "C" {
    fn muster_secret_free(buffer: *mut u8, len: usize);
    fn muster_secret_set(
        service: *const c_char,
        account: *const c_char,
        label: *const c_char,
        secret: *const u8,
        len: usize,
    ) -> i32;
    fn muster_secret_exists(service: *const c_char, account: *const c_char) -> i32;
    fn muster_secret_get(
        service: *const c_char,
        account: *const c_char,
        interactive: bool,
        out: *mut *mut u8,
        len: *mut usize,
    ) -> i32;
    fn muster_secret_delete(service: *const c_char, account: *const c_char) -> i32;
}

const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;

/// musterd's own generic password in the login keychain. `label` is the
/// name Keychain Access shows for it; each key names its own feature.
pub struct Secret {
    service: CString,
    account: CString,
    label: CString,
}

impl Secret {
    pub fn new(service: &str, account: &str, label: &str) -> Self {
        Self {
            service: CString::new(service).expect("service without NUL"),
            account: CString::new(account).expect("account without NUL"),
            label: CString::new(label).expect("label without NUL"),
        }
    }

    /// Stores the secret; an existing item also takes this label, which
    /// renames one an older build stored under another feature's name.
    pub fn set(&self, secret: &str) -> Result<(), String> {
        let status = unsafe {
            muster_secret_set(
                self.service.as_ptr(),
                self.account.as_ptr(),
                self.label.as_ptr(),
                secret.as_ptr(),
                secret.len(),
            )
        };
        check(status)
    }

    /// Whether the item exists; reading attributes never prompts.
    pub fn exists(&self) -> bool {
        unsafe { muster_secret_exists(self.service.as_ptr(), self.account.as_ptr()) == 0 }
    }

    /// The secret, or `None` when there is none. With `interactive` false a
    /// read that would need the person to allow it fails instead.
    pub fn get(&self, interactive: bool) -> Result<Option<String>, String> {
        let mut out = std::ptr::null_mut();
        let mut len = 0usize;
        let status = unsafe {
            muster_secret_get(
                self.service.as_ptr(),
                self.account.as_ptr(),
                interactive,
                &mut out,
                &mut len,
            )
        };
        let bytes = take(out, len);
        if status == ERR_SEC_ITEM_NOT_FOUND {
            return Ok(None);
        }
        check(status)?;
        let bytes = bytes.ok_or("the keychain item is empty")?;
        String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| "the keychain item is not text".into())
    }

    pub fn delete(&self) -> Result<(), String> {
        let status = unsafe { muster_secret_delete(self.service.as_ptr(), self.account.as_ptr()) };
        if status == ERR_SEC_ITEM_NOT_FOUND {
            return Ok(());
        }
        check(status)
    }
}

fn check(status: i32) -> Result<(), String> {
    match status {
        0 => Ok(()),
        -25308 => Err("the keychain is locked or needs permission".into()),
        -128 => Err("keychain access was denied".into()),
        other => Err(format!("keychain error {other}")),
    }
}

fn take(out: *mut u8, len: usize) -> Option<Vec<u8>> {
    if out.is_null() {
        return None;
    }
    // SAFETY: the shim returned `len` bytes it allocated; it clears and
    // frees them.
    let bytes = unsafe { std::slice::from_raw_parts(out, len) }.to_vec();
    unsafe { muster_secret_free(out, len) };
    Some(bytes)
}
