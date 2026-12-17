//! Displays for a Remote viewer (ADR 0532). While every display sleeps, the
//! capture engine finds no active display and refuses to start, so the host
//! wakes one first with the same declared remote user activity Locked Use
//! uses for its lock-screen wake, and can name the reason when none comes up.

use core_foundation::base::TCFType;
use core_foundation::string::CFString;
use core_foundation_sys::string::CFStringRef;

const MAX: usize = 32;

/// `kIOPMUserActiveRemote`: a remote user is connected to this Mac.
const USER_ACTIVE_REMOTE: u32 = 1;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPMAssertionDeclareUserActivity(
        name: CFStringRef,
        user_type: u32,
        assertion: *mut u32,
    ) -> i32;
    fn IOPMAssertionRelease(assertion: u32) -> i32;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGGetActiveDisplayList(max: u32, displays: *mut u32, count: *mut u32) -> i32;
    fn CGGetOnlineDisplayList(max: u32, displays: *mut u32, count: *mut u32) -> i32;
}

/// How many displays are connected (online) and how many of them are awake
/// and drawable (active). A sleeping display is online but not active.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Displays {
    pub online: usize,
    pub active: usize,
}

impl Displays {
    /// What a capture engine can start on now.
    pub fn capturable(self) -> bool {
        self.active > 0
    }
}

/// The current display counts. A list that cannot be read counts as none.
pub fn displays() -> Displays {
    let count = |list: unsafe extern "C" fn(u32, *mut u32, *mut u32) -> i32| {
        let mut ids = [0u32; MAX];
        let mut count = 0u32;
        // SAFETY: the buffer holds MAX ids; `count` receives how many were set.
        if unsafe { list(MAX as u32, ids.as_mut_ptr(), &mut count) } != 0 {
            return 0;
        }
        (count as usize).min(MAX)
    };
    Displays {
        online: count(CGGetOnlineDisplayList),
        active: count(CGGetActiveDisplayList),
    }
}

/// Declared remote user activity: it wakes sleeping displays. Released on
/// drop; afterwards the displays follow the owner's own display-sleep
/// setting, and the capture engine holds its own display assertion while it
/// streams. It never keeps the Mac awake beyond that.
pub struct Wake(u32);

impl Wake {
    pub fn declare() -> Result<Self, String> {
        let name = CFString::new("Muster Remote viewer");
        let mut assertion = 0u32;
        // SAFETY: `name` outlives the call; `assertion` receives the id.
        let result = unsafe {
            IOPMAssertionDeclareUserActivity(
                name.as_concrete_TypeRef(),
                USER_ACTIVE_REMOTE,
                &mut assertion,
            )
        };
        if result != 0 || assertion == 0 {
            return Err(format!("cannot declare remote user activity ({result:#x})"));
        }
        Ok(Self(assertion))
    }
}

impl Drop for Wake {
    fn drop(&mut self) {
        // SAFETY: releases the assertion this value created, once.
        unsafe {
            IOPMAssertionRelease(self.0);
        }
    }
}
