//! Whether Flowbar is changing display brightness too (ADR 0432). Flowbar
//! stays installed on Macs where it hosts other services, and its own
//! brightness sync (`followBuiltInBrightness`) makes the external displays
//! follow the built-in one. While that sync is on and Flowbar runs, musterd
//! shows a notice and makes no automatic write, so the two do not fight.
//!
//! This module only reads what macOS reports: the preference through
//! `CFPreferences` (cfprefsd, the same store Flowbar's `UserDefaults` uses)
//! and the running processes through libproc. musterd decides what to do.

use std::collections::BTreeSet;
use std::path::Path;

use core_foundation::base::{CFType, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::bundle::CFBundle;
use core_foundation::number::CFNumber;
use core_foundation::string::CFString;
use core_foundation::url::CFURL;
use core_foundation_sys::bundle::CFBundleGetIdentifier;
use core_foundation_sys::preferences::{CFPreferencesAppSynchronize, CFPreferencesCopyAppValue};

/// Flowbar's bundle identifier and preferences domain.
pub const BUNDLE_ID: &str = "local.flowbar.Flowbar";
/// Flowbar's brightness sync switch in that domain.
pub const BRIGHTNESS_SYNC_KEY: &str = "followBuiltInBrightness";

/// Whether Flowbar runs with its brightness sync on. The preference is read
/// first, and the processes are listed only when it is on.
pub fn brightness_sync_running() -> bool {
    brightness_sync_on() && running()
}

/// Whether `followBuiltInBrightness` is true in Flowbar's preferences for
/// this user. A missing or non-boolean value is off.
pub fn brightness_sync_on() -> bool {
    let domain = CFString::new(BUNDLE_ID);
    let key = CFString::new(BRIGHTNESS_SYNC_KEY);
    // SAFETY: both strings are live CFStrings; the copied value follows the
    // create rule and is released by the wrapper.
    let value = unsafe {
        // Picks up a change Flowbar made since this process last read the
        // domain.
        CFPreferencesAppSynchronize(domain.as_concrete_TypeRef());
        let raw =
            CFPreferencesCopyAppValue(key.as_concrete_TypeRef(), domain.as_concrete_TypeRef());
        if raw.is_null() {
            return false;
        }
        CFType::wrap_under_create_rule(raw)
    };
    if let Some(flag) = value.downcast::<CFBoolean>() {
        return flag.into();
    }
    value
        .downcast::<CFNumber>()
        .and_then(|number| number.to_i64())
        .is_some_and(|number| number != 0)
}

/// Whether a process of an app bundle whose identifier is [`BUNDLE_ID`]
/// runs: Flowbar itself or one of its helpers inside it.
pub fn running() -> bool {
    // Every process inside an app bundle, each bundle once.
    let bundles: BTreeSet<_> = super::procs::pids_by_executable_suffix("")
        .into_iter()
        .filter_map(super::procs::process_bundle)
        .collect();
    bundles
        .iter()
        .any(|bundle| bundle_identifier(bundle).as_deref() == Some(BUNDLE_ID))
}

/// The `CFBundleIdentifier` of the bundle at `path`.
pub fn bundle_identifier(path: &Path) -> Option<String> {
    let bundle = CFBundle::new(CFURL::from_path(path, true)?)?;
    // SAFETY: the bundle is live; the identifier follows the get rule and
    // its wrapper retains it.
    let identifier = unsafe { CFBundleGetIdentifier(bundle.as_concrete_TypeRef()) };
    if identifier.is_null() {
        return None;
    }
    // SAFETY: a non-null CFString owned by the bundle, retained here.
    Some(unsafe { CFString::wrap_under_get_rule(identifier) }.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads a real bundle's identifier, and nothing from a path that is no
    /// bundle. No Flowbar is needed: the answer for this Mac is whatever it
    /// is, but reading it must not fail or hang.
    #[test]
    fn reads_bundle_identifiers_and_the_preference() {
        assert_eq!(
            bundle_identifier(Path::new("/System/Applications/Calculator.app")).as_deref(),
            Some("com.apple.calculator")
        );
        assert_eq!(
            bundle_identifier(Path::new("/nonexistent/Nothing.app")),
            None
        );
        let _ = brightness_sync_on();
        let _ = running();
    }
}
