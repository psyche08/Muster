//! Bind provider control to the Windows process that owns a unique Electron window.
use muster_agent::desktop_chat::ChatApp;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use windows_sys::Win32::{
    Foundation::*,
    Security::{Cryptography::*, WinTrust::*},
    Storage::Packaging::Appx::*,
    System::Threading::*,
    UI::WindowsAndMessaging::*,
};

pub(super) fn handle(pid: u32) -> std::io::Result<OwnedHandle> {
    let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if raw.is_null() {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
    }
}
pub(super) fn start(h: HANDLE) -> std::io::Result<u64> {
    let mut time = [FILETIME::default(); 4];
    let [a, b, c, d] = &mut time;
    if unsafe { GetProcessTimes(h, a, b, c, d) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok((u64::from(a.dwHighDateTime) << 32) | u64::from(a.dwLowDateTime))
}
pub(crate) fn observe_process_start(pid: u32) -> std::io::Result<Option<u64>> {
    match handle(pid) {
        Ok(h) => start(h.as_raw_handle()).map(Some),
        Err(e) if e.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) => Ok(None),
        Err(e) => Err(e),
    }
}
pub(crate) fn process_start(pid: u32) -> Option<u64> {
    observe_process_start(pid).ok().flatten()
}

unsafe extern "system" fn collect(hwnd: HWND, context: LPARAM) -> i32 {
    let mut class = [0; 64];
    unsafe {
        if GetWindow(hwnd, GW_OWNER).is_null() {
            let len = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
            if class[..len.max(0) as usize]
                .iter()
                .copied()
                .eq("Chrome_WidgetWin_1".encode_utf16())
            {
                let mut pid = 0;
                GetWindowThreadProcessId(hwnd, &mut pid);
                (*(context as *mut Vec<(u32, isize, bool)>)).push((
                    pid,
                    hwnd as isize,
                    IsWindowVisible(hwnd) != 0,
                ));
            }
        }
    }
    1
}
/// Every top-level Electron window: its pid, its handle and whether it is
/// shown. An app closed to the notification area keeps hidden ones.
fn all_windows() -> Vec<(u32, isize, bool)> {
    let mut result: Vec<(u32, isize, bool)> = Vec::new();
    unsafe {
        EnumWindows(Some(collect), &mut result as *mut _ as isize);
    }
    result
}
fn windows() -> Vec<(u32, isize)> {
    all_windows()
        .into_iter()
        .filter_map(|(pid, hwnd, shown)| shown.then_some((pid, hwnd)))
        .collect()
}
/// Whether the window is reduced to its taskbar button.
pub(super) fn minimized(hwnd: isize) -> bool {
    // SAFETY: a plain call on a window handle.
    unsafe { IsIconic(hwnd as HWND) != 0 }
}

/// How long the hang probe waits for a window's message loop (ADR 0006).
const HANG_PROBE_MS: u32 = 500;

/// Whether the window's thread is not answering: a `WM_NULL` round trip
/// that timed out, or a window Windows already marks hung (ADR 0006, after
/// Orca's probe). Other failures, a closed window or UIPI refusing an
/// elevated target, are not hangs.
pub(super) fn hung(hwnd: isize) -> bool {
    let window = hwnd as HWND;
    let mut result = 0usize;
    // SAFETY: a window handle and an out-pointer; WM_NULL carries no data.
    let answered = unsafe {
        SendMessageTimeoutW(
            window,
            WM_NULL,
            0,
            0,
            SMTO_ABORTIFHUNG,
            HANG_PROBE_MS,
            &mut result,
        )
    } != 0;
    // SAFETY: plain calls on a window handle.
    !answered
        && (unsafe { GetLastError() } == ERROR_TIMEOUT || unsafe { IsHungAppWindow(window) } != 0)
}

/// The process that owns the foreground window, if any.
pub(super) fn foreground_pid() -> Option<u32> {
    // SAFETY: plain calls; a null window yields no process.
    let window = unsafe { GetForegroundWindow() };
    if window.is_null() {
        return None;
    }
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, &mut pid) };
    (pid != 0).then_some(pid)
}

/// The mandatory integrity level of `pid` (its RID, such as 0x2000 for
/// medium or 0x3000 for high), or `None` when it cannot be read.
pub(super) fn integrity(process: HANDLE) -> Option<u32> {
    use windows_sys::Win32::Security::*;
    // SAFETY: a process handle opened for limited query; the token and the
    // buffer are released before returning.
    unsafe {
        let mut raw = std::ptr::null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut raw) == 0 {
            return None;
        }
        let token = OwnedHandle::from_raw_handle(raw);
        let mut buffer = [0u64; 16];
        let mut length = 0;
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenIntegrityLevel,
            buffer.as_mut_ptr().cast(),
            size_of_val(&buffer) as u32,
            &mut length,
        ) == 0
        {
            return None;
        }
        let label = &*(buffer.as_ptr() as *const TOKEN_MANDATORY_LABEL);
        let sid = label.Label.Sid;
        let count = *GetSidSubAuthorityCount(sid);
        if count == 0 {
            return None;
        }
        Some(*GetSidSubAuthority(sid, u32::from(count) - 1))
    }
}

/// Whether `pid` runs at a higher integrity level than this daemon, so
/// UIPI drops the input Muster would send it (ADR 0006). Unknown levels
/// count as not elevated, as before.
pub(crate) fn elevated(pid: u32) -> bool {
    let Ok(target) = handle(pid) else {
        return false;
    };
    // SAFETY: the pseudo-handle of this process needs no release.
    let own = integrity(unsafe { GetCurrentProcess() });
    matches!(
        (integrity(target.as_raw_handle()), own),
        (Some(target), Some(own)) if target > own
    )
}

pub(super) fn window(pid: u32) -> Option<isize> {
    let list = windows();
    let mut matches = list.iter().filter(|(p, _)| *p == pid);
    let first = matches.next()?.1;
    matches.next().is_none().then_some(first)
}

// Verify the executable signature and obtain the organization from the very
// certificate WinVerifyTrust chose for that signature.
pub(super) fn signed_by(path: &[u16], expected: &str) -> bool {
    unsafe {
        let mut file = WINTRUST_FILE_INFO {
            cbStruct: size_of::<WINTRUST_FILE_INFO>() as _,
            pcwszFilePath: path.as_ptr(),
            ..Default::default()
        };
        let mut data = WINTRUST_DATA {
            cbStruct: size_of::<WINTRUST_DATA>() as _,
            dwUIChoice: WTD_UI_NONE,
            dwUnionChoice: WTD_CHOICE_FILE,
            Anonymous: WINTRUST_DATA_0 { pFile: &mut file },
            dwStateAction: WTD_STATEACTION_VERIFY,
            dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL,
            ..Default::default()
        };
        let mut policy = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let ok = WinVerifyTrust(
            std::ptr::null_mut(),
            &mut policy,
            (&mut data as *mut WINTRUST_DATA).cast(),
        ) == 0
            && (|| {
                let state = WTHelperProvDataFromStateData(data.hWVTStateData);
                if state.is_null() {
                    return None;
                }
                let signer = WTHelperGetProvSignerFromChain(state, 0, 0, 0).as_ref()?;
                if signer.csCertChain == 0 {
                    return None;
                }
                let cert = signer.pasCertChain.as_ref()?.pCert;
                let mut org = [0; 256];
                let len = CertGetNameStringW(
                    cert,
                    CERT_NAME_ATTR_TYPE,
                    0,
                    c"2.5.4.10".as_ptr().cast_mut().cast(),
                    org.as_mut_ptr(),
                    org.len() as _,
                );
                (len > 1).then(|| String::from_utf16_lossy(&org[..(len - 1) as usize]))
            })()
            .is_some_and(|org| org == expected);
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(
            std::ptr::null_mut(),
            &mut policy,
            (&mut data as *mut WINTRUST_DATA).cast(),
        );
        ok
    }
}

/// Use the package registered for this user, then check the actual CLI
/// signature as a package family name alone does not prove its publisher.
pub fn signed_codex_cli() -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStrExt;
    let path = muster_agent::codex_writer::packaged_cli()?;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    signed_by(&wide, "OpenAI OpCo, LLC").then_some(path)
}

pub(super) fn is_provider(h: HANDLE, app: ChatApp) -> bool {
    let mut path = vec![0u16; 32768];
    let mut len = path.len() as u32;
    if unsafe { QueryFullProcessImageNameW(h, 0, path.as_mut_ptr(), &mut len) } == 0 {
        return false;
    }
    path.truncate(len as usize);
    let image = String::from_utf16_lossy(&path);
    path.push(0);
    let (name, org) = match app {
        ChatApp::Claude => ("Claude.exe", "Anthropic, PBC"),
        ChatApp::ChatGpt => ("ChatGPT.exe", "OpenAI, L.L.C."),
    };
    if !Path::new(&image)
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case(name))
    {
        return false;
    }
    if app == ChatApp::ChatGpt {
        // Store releases may use a catalog signature. Verify both the package
        // identity and that the executable resides in its registered directory.
        let mut family = [0; 256];
        let mut n = family.len() as u32;
        if unsafe { GetPackageFamilyName(h, &mut n, family.as_mut_ptr()) } == 0
            && n > 1
            && matches!(
                String::from_utf16_lossy(&family[..n as usize - 1]).as_str(),
                "OpenAI.Codex_2p2nqsd0c76g0" | "OpenAI.ChatGPT-Desktop_2p2nqsd0c76g0"
            )
        {
            let mut full = [0; 256];
            let mut n = full.len() as u32;
            let mut dir = vec![0; 32768];
            let mut d = dir.len() as u32;
            if unsafe { GetPackageFullName(h, &mut n, full.as_mut_ptr()) } == 0
                && unsafe { GetPackagePathByFullName(full.as_ptr(), &mut d, dir.as_mut_ptr()) } == 0
                && d > 1
            {
                return Path::new(&image.to_lowercase())
                    .starts_with(String::from_utf16_lossy(&dir[..d as usize - 1]).to_lowercase());
            }
        }
    }
    signed_by(&path, org)
}
pub(crate) fn process(app: ChatApp) -> Option<(u32, u64)> {
    let mut found = None;
    for (pid, _) in windows() {
        let Ok(h) = handle(pid) else { continue };
        if is_provider(h.as_raw_handle(), app) {
            if found.is_some() {
                return None;
            }
            found = Some((pid, start(h.as_raw_handle()).ok()?));
        }
    }
    found
}

pub(super) const CODE_PACKAGE: &str = "OpenAI.Codex_2p2nqsd0c76g0";

/// The package of the official Claude desktop app. The part after the
/// underscore is derived from the publisher that signs the package.
pub(super) const CLAUDE_PACKAGE: &str = "Claude_pzs8sxrjxfjjc";

/// A verified official Claude process that owns top-level windows.
pub(super) struct ClaudeApp {
    pub(super) pid: u32,
    pub(super) start: u64,
    /// How many of its windows are shown; none when it was closed to the
    /// notification area.
    pub(super) windows: usize,
    pub(super) family: Option<String>,
}

/// The package family of the process, `None` for a program installed
/// without a package.
pub(super) fn package_family(pid: u32) -> Option<String> {
    let process = handle(pid).ok()?;
    let mut name = [0u16; 256];
    let mut len = name.len() as u32;
    // SAFETY: a process handle and a buffer of the stated length.
    let read =
        unsafe { GetPackageFamilyName(process.as_raw_handle(), &mut len, name.as_mut_ptr()) };
    (read == 0 && len > 1).then(|| String::from_utf16_lossy(&name[..len as usize - 1]))
}

/// The running official Claude apps, each process once.
pub(super) fn claude_app() -> Vec<ClaudeApp> {
    let mut found: std::collections::BTreeMap<u32, usize> = Default::default();
    for (pid, _, shown) in all_windows() {
        *found.entry(pid).or_default() += usize::from(shown);
    }
    found
        .into_iter()
        .filter_map(|(pid, windows)| {
            let process = handle(pid).ok()?;
            let h = process.as_raw_handle();
            is_provider(h, ChatApp::Claude).then_some(())?;
            Some(ClaudeApp {
                pid,
                start: start(h).ok()?,
                windows,
                family: package_family(pid),
            })
        })
        .collect()
}

/// One entry per visible top-level window of a verified official Codex
/// process: its pid and that process's start time.
pub(super) fn code_windows() -> Vec<(u32, u64)> {
    windows()
        .into_iter()
        .filter_map(|(pid, _)| {
            let process = handle(pid).ok()?;
            let h = process.as_raw_handle();
            if package_family(pid).as_deref() != Some(CODE_PACKAGE)
                || !is_provider(h, ChatApp::ChatGpt)
            {
                return None;
            }
            Some((pid, start(h).ok()?))
        })
        .collect()
}
