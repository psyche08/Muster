//! Interactive key, separate from the daemon's device key. Match the
//! installed Windows client's name and protection checks. Use only from
//! the desktop's time-limited provider worker.
use super::*;
use windows_sys::Win32::Foundation::{NTE_SILENT_CONTEXT, NTE_UI_REQUIRED};
use windows_sys::core::PCWSTR;
const NAME: PCWSTR = w!("Muster.Desktop.Presence.P256.v1");

fn set(key: usize, field: PCWSTR, bytes: &[u8]) -> Result<()> {
    // SAFETY: live key, constant property name and valid input slice.
    check(
        unsafe { NCryptSetProperty(key, field, bytes.as_ptr(), bytes.len().try_into()?, 0) },
        "set Presence property",
    )
}

fn get(key: usize, field: PCWSTR) -> Result<Vec<u8>> {
    let mut size = 0;
    // SAFETY: size first, then initialized storage. Never dereference
    // returned UI policy pointers.
    unsafe {
        check(
            NCryptGetProperty(key, field, null_mut(), 0, &mut size, NCRYPT_SILENT_FLAG),
            "size Presence property",
        )?;
        ensure!((1..=65536).contains(&size), "invalid property length");
        let mut bytes = vec![0; size as usize];
        check(
            NCryptGetProperty(
                key,
                field,
                bytes.as_mut_ptr(),
                size,
                &mut size,
                NCRYPT_SILENT_FLAG,
            ),
            "read Presence property",
        )?;
        ensure!(size as usize == bytes.len(), "property changed");
        Ok(bytes)
    }
}

fn validate(key: usize) -> Result<PublicKey> {
    ensure!(
        get(key, NCRYPT_KEY_USAGE_PROPERTY)? == NCRYPT_ALLOW_SIGNING_FLAG.to_le_bytes(),
        "wrong usage"
    );
    ensure!(
        get(key, NCRYPT_EXPORT_POLICY_PROPERTY)? == 0u32.to_le_bytes(),
        "exportable key"
    );
    let ui = get(key, NCRYPT_UI_POLICY_PROPERTY)?;
    ensure!(
        ui.len() >= std::mem::size_of::<NCRYPT_UI_POLICY>()
            && ui[..4] == 1u32.to_le_bytes()
            && u32::from_le_bytes(ui[4..8].try_into()?) & NCRYPT_UI_FORCE_HIGH_PROTECTION_FLAG != 0,
        "missing UI protection"
    );
    let mut blob = [0; 72];
    let mut size = 0;
    // SAFETY: public ECC header and two 32-byte coordinates.
    check(
        unsafe {
            NCryptExportKey(
                key,
                0,
                BCRYPT_ECCPUBLIC_BLOB,
                null(),
                blob.as_mut_ptr(),
                72,
                &mut size,
                NCRYPT_SILENT_FLAG,
            )
        },
        "read Presence point",
    )?;
    ensure!(
        size == 72 && blob[4..8] == 32u32.to_le_bytes(),
        "wrong key size"
    );
    if blob[..4] == BCRYPT_ECDSA_PUBLIC_GENERIC_MAGIC.to_le_bytes() {
        let p256: Vec<u8> = "nistP256\0"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        ensure!(
            get(key, NCRYPT_ECC_CURVE_NAME_PROPERTY)? == p256,
            "wrong curve"
        );
    } else {
        ensure!(
            blob[..4] == BCRYPT_ECDSA_PUBLIC_P256_MAGIC.to_le_bytes(),
            "wrong type"
        );
    }
    let mut point = [4; 65];
    point[1..].copy_from_slice(&blob[8..]);
    Ok(PublicKey::from_raw(&point)?)
}

fn create(provider: usize, hwnd: isize) -> Result<()> {
    let mut key = Handle::default();
    // SAFETY: no replacement flag. Strings inside the policy have
    // static storage and the policy lives through finalization.
    unsafe {
        check(
            NCryptCreatePersistedKey(
                provider,
                &mut key.0,
                NCRYPT_ECDSA_P256_ALGORITHM,
                NAME,
                0,
                0,
            ),
            "create Presence key",
        )?;
        set(key.0, NCRYPT_WINDOW_HANDLE_PROPERTY, &hwnd.to_ne_bytes())?;
        set(
            key.0,
            NCRYPT_KEY_USAGE_PROPERTY,
            &NCRYPT_ALLOW_SIGNING_FLAG.to_le_bytes(),
        )?;
        set(key.0, NCRYPT_EXPORT_POLICY_PROPERTY, &0u32.to_le_bytes())?;
        let policy = NCRYPT_UI_POLICY {
            dwVersion: 1,
            dwFlags: NCRYPT_UI_FORCE_HIGH_PROTECTION_FLAG,
            pszCreationTitle: w!("Muster"),
            pszFriendlyName: w!("Muster Presence"),
            pszDescription: w!("Muster Presence"),
        };
        check(
            NCryptSetProperty(
                key.0,
                NCRYPT_UI_POLICY_PROPERTY,
                (&raw const policy).cast(),
                std::mem::size_of_val(&policy) as u32,
                0,
            ),
            "protect Presence key",
        )?;
        check(NCryptFinalizeKey(key.0, 0), "finalize Presence key")
    }
}

fn open(hwnd: isize, allow_create: bool) -> Result<Tpm> {
    ensure!(hwnd != 0, "missing window");
    let mut provider = Handle::default();
    let mut key = Handle::default();
    // SAFETY: handles stay live and owned. The probe must fail for a
    // UI-specific reason even when a provider ignores policy flags.
    unsafe {
        check(
            NCryptOpenStorageProvider(&mut provider.0, MS_PLATFORM_CRYPTO_PROVIDER, 0),
            "open TPM",
        )?;
        let status = NCryptOpenKey(provider.0, &mut key.0, NAME, 0, NCRYPT_SILENT_FLAG);
        if status == NTE_BAD_KEYSET && allow_create {
            create(provider.0, hwnd)?;
            check(
                NCryptOpenKey(provider.0, &mut key.0, NAME, 0, NCRYPT_SILENT_FLAG),
                "reopen Presence key",
            )?;
        } else {
            check(status, "open Presence key")?;
        }
        let public = validate(key.0)?;
        let mut nonce = [0; 32];
        OsRng
            .try_fill_bytes(&mut nonce)
            .map_err(|_| anyhow::anyhow!("probe unavailable"))?;
        let mut size = 0;
        let status = NCryptSignHash(
            key.0,
            null(),
            nonce.as_ptr(),
            32,
            [0; 64].as_mut_ptr(),
            64,
            &mut size,
            NCRYPT_SILENT_FLAG,
        );
        ensure!(
            matches!(status, NTE_SILENT_CONTEXT | NTE_UI_REQUIRED),
            "unverified protection"
        );
        Ok(Tpm {
            key,
            _provider: provider,
            public,
            flags: NCRYPT_SILENT_FLAG,
        })
    }
}

/// Explicit registration only.
pub fn candidate(hwnd: isize) -> Result<[u8; 65]> {
    Ok(*open(hwnd, true)?.public.raw())
}

/// Open an independent interactive handle and check it against both
/// the silent probe and the enrolled candidate. Never provision here.
pub fn sign(hwnd: isize, expected: &[u8; 65], reason: &str, message: &[u8]) -> Result<Vec<u8>> {
    ensure!(
        !reason.trim().is_empty() && !reason.contains('\0'),
        "invalid context"
    );
    let mut tpm = open(hwnd, false)?;
    ensure!(tpm.public.raw() == expected, "candidate changed");
    let mut key = Handle::default();
    // SAFETY: provider and output live through the call. Permit CNG UI.
    check(
        unsafe { NCryptOpenKey(tpm._provider.0, &mut key.0, NAME, 0, 0) },
        "interactive Presence key",
    )?;
    ensure!(validate(key.0)? == tpm.public, "key changed");
    set(key.0, NCRYPT_WINDOW_HANDLE_PROPERTY, &hwnd.to_ne_bytes())?;
    let context: Vec<u8> = reason
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    set(key.0, NCRYPT_USE_CONTEXT_PROPERTY, &context)?;
    tpm.key = key;
    tpm.flags = 0;
    let signature = tpm.sign(message)?;
    tpm.public.verify(message, &signature)?;
    Ok(signature)
}
