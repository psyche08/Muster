//! A choice for this PC that only an administrator can turn on.
//!
//! The switch is a registry key under `HKLM`: no key means off. Its ACL lets
//! every account read it and the enrolled account delete it, so turning it off
//! never needs an approval.
use std::{
    ffi::OsStr,
    io,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{
        ERROR_CANCELLED, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, LocalFree, WAIT_OBJECT_0,
    },
    Security::{
        Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW, SECURITY_ATTRIBUTES,
    },
    System::{
        Registry::{
            HKEY, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_READ, KEY_WOW64_64KEY,
            REG_OPTION_NON_VOLATILE, RegCloseKey, RegCreateKeyExW, RegDeleteKeyExW, RegOpenKeyExW,
        },
        Threading::{GetExitCodeProcess, WaitForSingleObject},
    },
    UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW},
};

/// How long the elevated program may take after the approval.
const CHANGE_LIMIT_MS: u32 = 30_000;

pub struct AdminSwitch {
    root: HKEY,
    path: &'static str,
}

// The root is one of Windows' predefined constants, valid in every thread.
unsafe impl Sync for AdminSwitch {}

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(Some(0)).collect()
}

fn check(status: u32) -> io::Result<()> {
    match status {
        0 => Ok(()),
        status => Err(io::Error::from_raw_os_error(status as i32)),
    }
}

/// A SID in its text form, which has no character an access list gives a
/// meaning to.
fn plain_sid(sid: &str) -> bool {
    sid.strip_prefix("S-1-")
        .is_some_and(|rest| rest.bytes().all(|b| b.is_ascii_digit() || b == b'-'))
}

/// SYSTEM and administrators may do everything, every account may read, and
/// the enrolled account may also delete.
fn access_list(account: &str) -> String {
    format!("D:P(A;;KA;;;SY)(A;;KA;;;BA)(A;;KR;;;BU)(A;;KRSD;;;{account})")
}

impl AdminSwitch {
    /// `path` is the key below `HKLM`, in the 64-bit view.
    pub const fn new(path: &'static str) -> Self {
        Self {
            root: HKEY_LOCAL_MACHINE,
            path,
        }
    }

    /// Whether the switch is on. An error is not an answer: trust nothing and
    /// show nothing on it.
    pub fn state(&self) -> io::Result<bool> {
        let mut key = null_mut();
        let access = KEY_QUERY_VALUE | KEY_WOW64_64KEY;
        match unsafe { RegOpenKeyExW(self.root, wide(self.path).as_ptr(), 0, access, &mut key) } {
            0 => {
                unsafe { RegCloseKey(key) };
                Ok(true)
            }
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(false),
            status => Err(io::Error::from_raw_os_error(status as i32)),
        }
    }

    /// Turns the switch on, which needs elevation. `account` is the SID that
    /// may turn it off without.
    pub fn turn_on(&self, account: &str) -> io::Result<()> {
        if !plain_sid(account) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        self.create(&access_list(account))
    }

    pub fn turn_off(&self) -> io::Result<()> {
        match unsafe { RegDeleteKeyExW(self.root, wide(self.path).as_ptr(), KEY_WOW64_64KEY, 0) } {
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(()),
            status => check(status),
        }
    }

    fn create(&self, access_list: &str) -> io::Result<()> {
        unsafe {
            let mut descriptor = null_mut();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide(access_list).as_ptr(),
                1,
                &mut descriptor,
                null_mut(),
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            let attributes = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor,
                bInheritHandle: 0,
            };
            let mut key = null_mut();
            // An existing key keeps the access list it was made with.
            let status = RegCreateKeyExW(
                self.root,
                wide(self.path).as_ptr(),
                0,
                null(),
                REG_OPTION_NON_VOLATILE,
                KEY_READ | KEY_WOW64_64KEY,
                &attributes,
                &mut key,
                null_mut(),
            );
            LocalFree(descriptor);
            check(status)?;
            RegCloseKey(key);
        }
        Ok(())
    }

    /// Turns the switch on or off for an ordinary process, and asks Windows for
    /// an approval only when it must: then `program` runs elevated with
    /// `option` and `on` or `off`, and turns the switch itself. Returns the
    /// state afterwards, which stays as it was when the person declines. Blocks
    /// while the approval is on screen.
    pub fn request(&self, on: bool, program: &Path, option: &str) -> io::Result<bool> {
        if self.state()? == on || (!on && self.turn_off().is_ok()) {
            return self.state();
        }
        let directory = program.parent().map(wide).unwrap_or_default();
        let file = wide(program);
        let arguments = wide(format!("{option} {}", if on { "on" } else { "off" }));
        let process = unsafe {
            let mut info = SHELLEXECUTEINFOW {
                cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
                fMask: SEE_MASK_NOCLOSEPROCESS,
                lpVerb: windows_sys::core::w!("runas"),
                lpFile: file.as_ptr(),
                lpParameters: arguments.as_ptr(),
                lpDirectory: directory.as_ptr(),
                ..Default::default()
            };
            if ShellExecuteExW(&mut info) == 0 || info.hProcess.is_null() {
                let error = io::Error::last_os_error();
                return match error.raw_os_error() {
                    Some(code) if code == ERROR_CANCELLED as i32 => self.state(),
                    _ => Err(error),
                };
            }
            OwnedHandle::from_raw_handle(info.hProcess)
        };
        let mut code = 1;
        let ended = unsafe {
            WaitForSingleObject(process.as_raw_handle(), CHANGE_LIMIT_MS) == WAIT_OBJECT_0
                && GetExitCodeProcess(process.as_raw_handle(), &mut code) != 0
        };
        let now = self.state()?;
        if now == on {
            return Ok(now);
        }
        Err(io::Error::other(if ended {
            format!("{} ended with code {code}", program.display())
        } else {
            format!("{} did not finish", program.display())
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::io::BorrowedHandle;
    use windows_sys::Win32::{
        Foundation::ERROR_ACCESS_DENIED,
        System::{
            Registry::{HKEY_CURRENT_USER, KEY_CREATE_SUB_KEY, KEY_SET_VALUE},
            Threading::GetCurrentProcess,
        },
    };

    /// A key of one test alone, below `HKCU`: never a real switch.
    struct Scratch(AdminSwitch);
    impl Scratch {
        fn new(name: &str) -> Self {
            let id = std::process::id();
            let path = format!(r"Software\MusterSwitchTest-{id}-{name}");
            Self(AdminSwitch {
                root: HKEY_CURRENT_USER,
                path: path.leak(),
            })
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = self.0.turn_off();
        }
    }

    fn sid() -> String {
        let process = unsafe { BorrowedHandle::borrow_raw(GetCurrentProcess()) };
        crate::process_user_sid(process).unwrap()
    }

    #[test]
    fn the_account_can_read_and_delete_the_switch_but_not_make_it_its_own() {
        let Scratch(switch) = &Scratch::new("account");
        assert!(!switch.state().unwrap());
        // The account's own entry only: a test run may itself be elevated.
        let list = access_list(&sid());
        let own = format!("D:P{}", &list[list.rfind('(').unwrap()..]);
        switch.create(&own).unwrap();
        assert!(switch.state().unwrap());
        for access in [KEY_SET_VALUE, KEY_CREATE_SUB_KEY] {
            let mut key = null_mut();
            let path = wide(switch.path);
            let status = unsafe { RegOpenKeyExW(switch.root, path.as_ptr(), 0, access, &mut key) };
            assert_eq!(status, ERROR_ACCESS_DENIED);
        }
        // Off needs no approval, and off again is no error.
        switch.turn_off().unwrap();
        assert!(!switch.state().unwrap());
        switch.turn_off().unwrap();
    }

    #[test]
    fn an_unreadable_switch_is_an_error_and_not_off() {
        let Scratch(switch) = &Scratch::new("unreadable");
        // Delete only, so that the test can clean up.
        switch.create(&format!("D:P(A;;SD;;;{})", sid())).unwrap();
        let error = switch.state().unwrap_err();
        assert_eq!(error.raw_os_error(), Some(ERROR_ACCESS_DENIED as i32));
    }

    #[test]
    fn a_state_that_already_holds_needs_no_program() {
        let Scratch(switch) = &Scratch::new("request");
        let nowhere = Path::new(r"C:\nowhere\no-program.exe");
        assert!(!switch.request(false, nowhere, "--switch").unwrap());
        switch
            .turn_on(&sid())
            .expect("the account may write its own HKCU");
        assert!(switch.request(true, nowhere, "--switch").unwrap());
        // The account turns it off itself, without the elevated program.
        assert!(!switch.request(false, nowhere, "--switch").unwrap());
    }

    #[test]
    fn only_system_and_administrators_get_full_access() {
        assert_eq!(
            access_list("S-1-5-21-1-2-3-1001"),
            "D:P(A;;KA;;;SY)(A;;KA;;;BA)(A;;KR;;;BU)(A;;KRSD;;;S-1-5-21-1-2-3-1001)"
        );
        let Scratch(switch) = &Scratch::new("invalid");
        for bad in ["", "BU", "S-1-1-0)(A;;KA;;;WD", "S-2-1"] {
            assert!(switch.turn_on(bad).is_err(), "{bad}");
            assert!(!switch.state().unwrap());
        }
    }
}
