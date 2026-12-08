//! Apple Events permission observation in the responsible daemon process.
//!
//! The permission check waits on the target app, and an app that stopped
//! answering Apple Events once made it wait forever (ADR 0399). Every check
//! therefore runs through a [`Probe`]: on its own thread, one at a time per
//! question, with the caller waiting only as long as it chooses.
use crate::probe::Probe;
use core_foundation::{array::CFArray, base::TCFType, string::CFString, url::CFURL};
use core_foundation_sys::{array::CFArrayRef, base::CFRelease, string::CFStringRef};
use std::{ffi::c_void, time::Duration};

/// How old a permission answer may be before it is checked again. The
/// daemon's device watch reports the state every 2 s.
pub const MAX_AGE: Duration = Duration::from_secs(2);
/// How long an explicit setup request waits for the owner to answer the
/// consent dialog.
pub const ASK_WAIT: Duration = Duration::from_secs(60);

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn LSCopyApplicationURLsForBundleIdentifier(
        bundle: CFStringRef,
        error: *mut *const c_void,
    ) -> CFArrayRef;
}

const ITERM: &str = "com.googlecode.iterm2";

/// Launch Services also finds apps outside /Applications. Ignore stale entries
/// for bundles that have been removed. This launches nothing and asks no TCC.
pub fn installed(bundle: &str) -> Option<bool> {
    let bundle = CFString::new(bundle);
    let mut error = std::ptr::null();
    // SAFETY: CF objects are retained by the copy API and released exactly once.
    let raw = unsafe {
        LSCopyApplicationURLsForBundleIdentifier(bundle.as_concrete_TypeRef(), &mut error)
    };
    let not_found = if error.is_null() {
        false
    } else {
        // kLSApplicationNotFoundErr (-10814) means absent, not a TCC denial.
        let code = unsafe { core_foundation_sys::error::CFErrorGetCode(error.cast_mut().cast()) };
        unsafe {
            CFRelease(error);
        }
        code == -10814
    };
    if raw.is_null() {
        return if error.is_null() || not_found {
            Some(false)
        } else {
            None
        };
    }
    let urls: CFArray<CFURL> = unsafe { CFArray::wrap_under_create_rule(raw) };
    Some(
        urls.iter()
            .any(|url| url.to_path().is_some_and(|path| path.is_dir())),
    )
}

/// `AEDesc`: a descriptor type and an opaque data handle.
#[repr(C)]
pub(super) struct Descriptor {
    pub(super) kind: u32,
    pub(super) handle: *mut c_void,
}

impl Descriptor {
    pub(super) const fn null() -> Self {
        Self {
            kind: 0,
            handle: std::ptr::null_mut(),
        }
    }
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    pub(super) fn AECreateDesc(
        kind: u32,
        bytes: *const c_void,
        len: isize,
        out: *mut Descriptor,
    ) -> i16;
    pub(super) fn AEDisposeDesc(desc: *mut Descriptor) -> i16;
    fn AEDeterminePermissionToAutomateTarget(
        target: *const Descriptor,
        class: u32,
        event: u32,
        ask: u8,
    ) -> i32;
}

// iTerm2's scripting dictionary: request cookie, Itrm/rqck. No event is sent.
fn iterm_quiet() -> &'static str {
    permission(ITERM, *b"Itrm", *b"rqck", false)
}
fn iterm_asking() -> &'static str {
    permission(ITERM, *b"Itrm", *b"rqck", true)
}
static ITERM_QUIET: Probe = Probe::new("the Apple Events permission check for iTerm2", iterm_quiet);
static ITERM_ASK: Probe = Probe::new(
    "the Apple Events permission request for iTerm2",
    iterm_asking,
);

/// iTerm2's permission for display, never waiting on iTerm2: the latest
/// answer, or `unavailable` before the first.
pub fn iterm_status() -> &'static str {
    ITERM_QUIET.latest(MAX_AGE).unwrap_or("unavailable")
}

/// Asks the owner for iTerm2's permission, for a local user's explicit setup
/// action only, waiting at most [`ASK_WAIT`]. Blocks the calling thread.
pub fn iterm_request() -> &'static str {
    let Some(answer) = ITERM_ASK.fresh(Duration::ZERO, ASK_WAIT) else {
        return "unavailable";
    };
    // The reply to this request, and the app's reload after it, show it.
    ITERM_QUIET.record(answer);
    answer
}

/// Whether this process may send `bundle` the Apple Event `class`/`event`:
/// granted | missing | not_running | not_installed | unavailable. Without
/// `ask` it never prompts, so no consent dialog waits unseen (under a Locked
/// Use cover, or on a locked screen). It waits on the target app for as long
/// as that takes, so callers ask through a [`Probe`].
pub(super) fn permission(bundle: &str, class: [u8; 4], event: [u8; 4], ask: bool) -> &'static str {
    if installed(bundle) == Some(false) {
        return "not_installed";
    }
    let bundle = bundle.as_bytes();
    let mut target = Descriptor::null();
    // SAFETY: initialized AE descriptor and a valid, length-delimited bundle ID;
    // both APIs are synchronous and the descriptor is disposed exactly once.
    let status = unsafe {
        if AECreateDesc(
            u32::from_be_bytes(*b"bund"),
            bundle.as_ptr().cast(),
            bundle.len() as isize,
            &mut target,
        ) != 0
        {
            return "unavailable";
        }
        let status = AEDeterminePermissionToAutomateTarget(
            &target,
            u32::from_be_bytes(class),
            u32::from_be_bytes(event),
            u8::from(ask),
        );
        AEDisposeDesc(&mut target);
        status
    };
    match status {
        0 => "granted",
        -1743 | -1744 => "missing",
        -600 => "not_running",
        _ => "unavailable",
    }
}
