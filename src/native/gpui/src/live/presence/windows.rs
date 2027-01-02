//! One provider call per short-lived process. No challenge, signature
//! or user-facing reason in process arguments, environment or logs.
use super::{Signing, Window};
use muster_proto::{Message, app};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    io::{Read, Write},
    os::windows::{ffi::OsStringExt, io::AsRawHandle},
    process::{Child, Command, Stdio},
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::CloseHandle,
    System::{
        Pipes::GetNamedPipeServerProcessId,
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
    },
    UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
};

pub(super) fn supported() -> bool {
    true
}

const ARG: &str = "--gpui-presence-worker";
pub(super) struct Prompt(Child);
impl Prompt {
    pub(super) fn start(w: &Window, request: Option<&Signing>) -> Option<Self> {
        let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(w).ok()?.as_raw()
        else {
            return None;
        };
        let mut input = handle.hwnd.get().to_le_bytes().to_vec();
        if let Some(signing) = request {
            input.push(1);
            input.extend(signing.public_key());
            signing.challenge().encode(&mut input).ok()?;
        } else {
            input.push(0)
        }
        let mut worker = Self(
            Command::new(std::env::current_exe().ok()?)
                .arg(ARG)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .ok()?,
        );
        let mut pipe = worker.0.stdin.take()?;
        // A large browser RPC must not block the window on pipe capacity.
        std::thread::Builder::new()
            .spawn(move || {
                let _ = pipe.write_all(&input);
            })
            .ok()?;
        Some(worker)
    }

    pub(super) fn poll(&mut self) -> Option<Result<Vec<u8>, ()>> {
        match self.0.try_wait() {
            Ok(None) => None,
            Ok(Some(status)) if status.success() => {
                let mut bytes = Vec::new();
                let read = self
                    .0
                    .stdout
                    .take()
                    .and_then(|out| out.take(81).read_to_end(&mut bytes).ok());
                Some(if matches!(read, Some(1..=80)) {
                    Ok(bytes)
                } else {
                    Err(())
                })
            }
            _ => Some(Err(())),
        }
    }
}
impl Drop for Prompt {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn owner(window: isize) -> bool {
    let mut parent = 0;
    let mut pid = 0;
    let mut image = vec![0u16; 32768];
    let mut len = image.len() as u32;
    // SAFETY: all output pointers refer to initialized local storage.
    // Check the pipe's creator, live foreground HWND and executable before
    // calling the provider. Close the process handle on every path.
    unsafe {
        if window == 0
            || GetForegroundWindow() as isize != window
            || GetNamedPipeServerProcessId(std::io::stdin().as_raw_handle(), &mut parent) == 0
            || GetWindowThreadProcessId(window as _, &mut pid) == 0
            || parent != pid
        {
            return false;
        }
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return false;
        }
        let ok = QueryFullProcessImageNameW(handle, 0, image.as_mut_ptr(), &mut len);
        CloseHandle(handle);
        ok != 0
            && std::env::current_exe().is_ok_and(|path| {
                path.as_os_str() == std::ffi::OsString::from_wide(&image[..len as usize])
            })
    }
}

fn run() -> Option<Vec<u8>> {
    use muster_windows_tpm::presence;
    let mut data = Vec::new();
    std::io::stdin()
        .take(1_100_001)
        .read_to_end(&mut data)
        .ok()?;
    if data.len() > 1_100_000 {
        return None;
    }
    let (handle, rest) = data.split_at_checked(size_of::<isize>())?;
    let hwnd = isize::from_le_bytes(handle.try_into().ok()?);
    if !owner(hwnd) {
        return None;
    }
    match rest.split_first()? {
        (0, []) => presence::candidate(hwnd).ok().map(Vec::from),
        (1, payload) => {
            let (expected, bytes) = payload.split_at_checked(65)?;
            let auth = app::Authenticate::decode(bytes).ok()?;
            if !muster_app_core::desktop_presence::signable(&auth) {
                return None;
            }
            presence::sign(hwnd, expected.try_into().ok()?, &auth.reason, &auth.message).ok()
        }
        _ => None,
    }
}

pub(crate) fn worker() {
    if std::env::args_os().nth(1).is_some_and(|v| v == ARG) {
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(30));
            std::process::exit(2);
        });
        let ok = run().is_some_and(|data| {
            let mut out = std::io::stdout().lock();
            out.write_all(&data).and_then(|_| out.flush()).is_ok()
        });
        std::process::exit(if ok { 0 } else { 1 })
    }
}
