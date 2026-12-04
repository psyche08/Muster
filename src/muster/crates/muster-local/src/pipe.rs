use sha2::{Digest, Sha256};
use std::os::windows::{
    ffi::OsStrExt,
    io::{AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle},
};
use std::{ffi::c_void, io, path::Path, ptr::null_mut};
use tokio::net::windows::named_pipe::{
    ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
};
use windows_sys::Win32::{
    Foundation::LocalFree, Security::Authorization::*, Security::*, System::Threading::*,
};

struct Local(*mut c_void);
impl Drop for Local {
    fn drop(&mut self) {
        unsafe {
            LocalFree(self.0);
        }
    }
}

// Win32 allocates a NUL-terminated SID string on success.
fn sid_string(sid: PSID) -> io::Result<String> {
    unsafe {
        let mut wide = null_mut();
        if ConvertSidToStringSidW(sid, &mut wide) == 0 {
            return Err(io::Error::last_os_error());
        }
        let _allocation = Local(wide.cast());
        let mut n = 0;
        while *wide.add(n) != 0 {
            n += 1;
        }
        Ok(String::from_utf16_lossy(std::slice::from_raw_parts(
            wide, n,
        )))
    }
}

fn current_sid() -> io::Result<String> {
    process_user_sid(unsafe { BorrowedHandle::borrow_raw(GetCurrentProcess()) })
}

pub fn process_user_sid(process: BorrowedHandle<'_>) -> io::Result<String> {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(process.as_raw_handle(), TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = OwnedHandle::from_raw_handle(token);
        let mut bytes = 0;
        GetTokenInformation(token.as_raw_handle(), TokenUser, null_mut(), 0, &mut bytes);
        if bytes == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut storage = vec![0usize; (bytes as usize).div_ceil(size_of::<usize>())];
        let info = storage.as_mut_ptr().cast::<TOKEN_USER>();
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            info.cast(),
            bytes,
            &mut bytes,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        sid_string((*info).User.Sid)
    }
}

/// Resolve the fully qualified console account reported by WTS to a user SID.
pub fn account_user_sid(account: &str) -> io::Result<String> {
    let name: Vec<_> = account.encode_utf16().chain(Some(0)).collect();
    let mut sid = [0u32; SECURITY_MAX_SID_SIZE as usize / 4];
    let mut domain = [0u16; 256];
    let mut sid_bytes = size_of_val(&sid) as u32;
    let mut domain_units = domain.len() as u32;
    let mut kind = 0;
    unsafe {
        if LookupAccountNameW(
            std::ptr::null(),
            name.as_ptr(),
            sid.as_mut_ptr().cast(),
            &mut sid_bytes,
            domain.as_mut_ptr(),
            &mut domain_units,
            &mut kind,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        if kind != SidTypeUser {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "expected a user account",
            ));
        }
        sid_string(sid.as_ptr().cast_mut().cast())
    }
}

fn pipe_name(path: &Path, sid: &str) -> io::Result<String> {
    let path = std::path::absolute(path)?;
    let mut hash = Sha256::new();
    for unit in path.as_os_str().encode_wide() {
        hash.update(unit.to_le_bytes());
    }
    Ok(format!(
        r"\\.\pipe\Muster-{sid}-{}",
        hex::encode(hash.finalize())
    ))
}

pub struct Listener {
    name: String,
    sid: String,
    allow_elevated_client: bool,
    pending: tokio::sync::Mutex<NamedPipeServer>,
}

fn instance(
    name: &str,
    sid: &str,
    first: bool,
    allow_elevated_client: bool,
) -> io::Result<NamedPipeServer> {
    let admin = if allow_elevated_client {
        "(A;;GRGW;;;BA)"
    } else {
        ""
    };
    let sddl: Vec<u16> = format!("O:{sid}D:P(A;;GA;;;{sid}){admin}")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    unsafe {
        let mut descriptor = null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1,
            &mut descriptor,
            null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let allocation = Local(descriptor);
        let mut sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as _,
            lpSecurityDescriptor: allocation.0,
            bInheritHandle: 0,
        };
        ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(name, (&mut sa as *mut SECURITY_ATTRIBUTES).cast())
    }
}

impl Listener {
    pub fn bind(path: impl AsRef<Path>) -> io::Result<Self> {
        Self::bind_with_access(path.as_ref(), false)
    }
    /// Used only for a random, per-launch adapter pipe. The server must check
    /// the client PID against its UAC-launched helper before exchanging packets.
    pub fn bind_for_elevated_helper(path: &Path) -> io::Result<Self> {
        Self::bind_with_access(path, true)
    }
    pub fn owner_sid(&self) -> &str {
        &self.sid
    }
    fn bind_with_access(path: &Path, allow_elevated_client: bool) -> io::Result<Self> {
        let sid = current_sid()?;
        let name = pipe_name(path, &sid)?;
        let pending = instance(&name, &sid, true, allow_elevated_client)?.into();
        Ok(Self {
            name,
            sid,
            pending,
            allow_elevated_client,
        })
    }
    pub async fn accept(&self) -> io::Result<(NamedPipeServer, ())> {
        let mut pending = self.pending.lock().await;
        pending.connect().await?;
        let next = instance(&self.name, &self.sid, false, self.allow_elevated_client)?;
        Ok((std::mem::replace(&mut *pending, next), ()))
    }
}

pub async fn connect(path: &Path) -> io::Result<NamedPipeClient> {
    connect_to_owner(path, &current_sid()?).await
}

/// Check the actual pipe owner before using an endpoint across a UAC account switch.
pub async fn connect_to_owner(path: &Path, sid: &str) -> io::Result<NamedPipeClient> {
    valid_sid(sid)?;
    connect_named_pipe_owned_by(&pipe_name(path, sid)?, sid).await
}

fn valid_sid(sid: &str) -> io::Result<()> {
    if sid.len() > 184
        || !sid.strip_prefix("S-1-").is_some_and(|suffix| {
            !suffix.is_empty()
                && suffix
                    .split('-')
                    .all(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
        })
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid owner SID",
        ));
    }
    Ok(())
}

/// Open a fixed-name pipe and require that `sid` owns the pipe object, for
/// example a service endpoint owned by LocalSystem (ADR 0386).
pub async fn connect_named_pipe_owned_by(name: &str, sid: &str) -> io::Result<NamedPipeClient> {
    valid_sid(sid)?;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
    let pipe = loop {
        match ClientOptions::new().open(name) {
            Ok(pipe) => break pipe,
            Err(e)
                if e.raw_os_error()
                    == Some(windows_sys::Win32::Foundation::ERROR_PIPE_BUSY as i32)
                    && tokio::time::Instant::now() < deadline =>
            {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            Err(e) => return Err(e),
        }
    };
    // Check the opened object before sending anything, even if another account
    // pre-created the predictable pipe name before the daemon started.
    unsafe {
        let mut owner = null_mut();
        let mut descriptor = null_mut();
        let status = GetSecurityInfo(
            pipe.as_raw_handle(),
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut descriptor,
        );
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as _));
        }
        let _allocation = Local(descriptor);
        if sid_string(owner)? != sid {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "pipe owner differs from the expected account",
            ));
        }
    }
    Ok(pipe)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn local_owner_round_trip_and_exclusive_server() {
        let name = std::env::temp_dir().join(format!("muster-pipe-test-{}", std::process::id()));
        let listener = Listener::bind(&name).unwrap();
        assert!(Listener::bind(&name).is_err());
        let mut client = connect(&name).await.unwrap();
        let (mut server, ()) = listener.accept().await.unwrap();
        client.write_all(b"hello").await.unwrap();
        let mut data = [0; 5];
        server.read_exact(&mut data).await.unwrap();
        assert_eq!(&data, b"hello");
    }

    #[tokio::test]
    async fn a_fixed_name_pipe_must_belong_to_the_expected_owner() {
        let path = std::env::temp_dir().join(format!("muster-owned-test-{}", std::process::id()));
        let listener = Listener::bind(&path).unwrap();
        let name = pipe_name(&path, listener.owner_sid()).unwrap();
        assert!(connect_named_pipe_owned_by(&name, "S-1-5-x").await.is_err());
        let _accepted = connect_named_pipe_owned_by(&name, listener.owner_sid())
            .await
            .unwrap();
        let _first = listener.accept().await.unwrap();
        // The next instance has the same owner, which is not LocalSystem.
        let denied = connect_named_pipe_owned_by(&name, "S-1-5-18")
            .await
            .unwrap_err();
        assert_eq!(denied.kind(), io::ErrorKind::PermissionDenied);
    }
}

/// Create the credential directory with a protected, inheritable user-only DACL.
pub fn create_private_directory(path: &Path) -> io::Result<()> {
    let sid = current_sid()?;
    let sddl: Vec<_> = format!("O:{sid}D:P(A;OICI;FA;;;{sid})")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let path: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        let mut descriptor = null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1,
            &mut descriptor,
            null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let allocation = Local(descriptor);
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as _,
            lpSecurityDescriptor: allocation.0,
            bInheritHandle: 0,
        };
        if windows_sys::Win32::Storage::FileSystem::CreateDirectoryW(path.as_ptr(), &sa) == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}
