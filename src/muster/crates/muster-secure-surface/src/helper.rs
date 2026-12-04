//! The LocalSystem process that copies the UAC secure desktop into a frame
//! section readable by the enrolled account (ADR 0386).
//!
//! `MusterStream` starts it in the console session with a restricted copy of
//! its own token and hands it the connected pipe of the stream worker:
//! `muster-secure-surface.exe --serve <pipe> <enrolled SID> <session>`.
//! It has no network endpoint and never parses viewer data. It exits when
//! the worker closes the pipe, when the gate says so, or on any setup error.
use muster_secure_surface::{
    LOCAL_SYSTEM_SID, READY,
    frame::{self, Writer},
    gate::{self, Observation, Process, Verdict},
};
use std::{
    ffi::{OsString, c_void},
    io,
    os::windows::{
        ffi::OsStringExt,
        io::{AsHandle, AsRawHandle, FromRawHandle, OwnedHandle, RawHandle},
    },
    path::PathBuf,
    ptr::null_mut,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};
use windows::Win32::Graphics::{
    Direct3D::D3D_DRIVER_TYPE_UNKNOWN,
    Direct3D11::*,
    Dxgi::{
        Common::{
            DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_ROTATION_ROTATE90, DXGI_MODE_ROTATION_ROTATE270,
        },
        *,
    },
};
use windows_sys::Win32::{
    Foundation::{
        ERROR_ALREADY_EXISTS, GENERIC_ALL, GetLastError, HANDLE, HWND, INVALID_HANDLE_VALUE,
        LPARAM, LocalFree, POINT,
    },
    Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint},
    Security::{
        Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW, SECURITY_ATTRIBUTES,
    },
    Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType, ReadFile, WriteFile},
    System::{
        Memory::{
            CreateFileMappingW, FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
            PAGE_READWRITE, UnmapViewOfFile,
        },
        Pipes::GetNamedPipeClientProcessId,
        RemoteDesktop::{
            ProcessIdToSessionId, WTS_SESSIONSTATE_LOCK, WTS_SESSIONSTATE_UNLOCK, WTSActive,
            WTSFreeMemory, WTSGetActiveConsoleSessionId, WTSINFOEXW, WTSQuerySessionInformationW,
            WTSSessionInfoEx,
        },
        StationsAndDesktops::{
            CloseDesktop, DESKTOP_ENUMERATE, DESKTOP_READOBJECTS, EnumDesktopWindows,
            GetUserObjectInformationW, HDESK, OpenInputDesktop, SetThreadDesktop, UOI_NAME,
        },
        SystemInformation::{GetSystemDirectoryW, GetTickCount64},
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
    },
    UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId, IsWindowVisible},
};

const WORKER: &str = "muster-stream-worker.exe";

fn denied(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, what.to_owned())
}

struct Args {
    pipe: OwnedHandle,
    sid: String,
    session: u32,
}

fn decimal(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn parse(args: Vec<OsString>) -> io::Result<Args> {
    let args: Vec<String> = args
        .into_iter()
        .map(|a| a.into_string().map_err(|_| denied("argument")))
        .collect::<Result<_, _>>()?;
    let [flag, pipe, sid, session] = args.as_slice() else {
        return Err(denied("usage"));
    };
    let valid_sid = sid.len() <= 184
        && sid
            .strip_prefix("S-1-")
            .is_some_and(|rest| rest.split('-').all(decimal));
    if flag != "--serve" || !decimal(pipe) || !decimal(session) || !valid_sid {
        return Err(denied("usage"));
    }
    let raw: usize = pipe.parse().map_err(|_| denied("pipe"))?;
    let session: u32 = session.parse().map_err(|_| denied("session"))?;
    if raw == 0 || session == 0 {
        return Err(denied("usage"));
    }
    // The service passed exactly this inheritable handle.
    let pipe = unsafe { OwnedHandle::from_raw_handle(raw as RawHandle) };
    if unsafe { GetFileType(pipe.as_raw_handle()) } != FILE_TYPE_PIPE {
        return Err(denied("pipe"));
    }
    Ok(Args {
        pipe,
        sid: sid.clone(),
        session,
    })
}

fn session_of(pid: u32) -> Option<u32> {
    let mut session = 0;
    (unsafe { ProcessIdToSessionId(pid, &mut session) } != 0).then_some(session)
}

fn console_session() -> Option<u32> {
    let id = unsafe { WTSGetActiveConsoleSessionId() };
    (id != 0 && id != u32::MAX).then_some(id)
}

fn system_directory() -> io::Result<PathBuf> {
    let mut buf = vec![0u16; 32768];
    let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return Err(io::Error::last_os_error());
    }
    Ok(PathBuf::from(OsString::from_wide(&buf[..n])))
}

struct ProcessHandle(OwnedHandle);

impl ProcessHandle {
    fn open(pid: u32) -> Option<Self> {
        let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        (!raw.is_null()).then(|| Self(unsafe { OwnedHandle::from_raw_handle(raw) }))
    }
    fn image(&self) -> Option<String> {
        let mut buf = vec![0u16; 32768];
        let mut n = buf.len() as u32;
        (unsafe { QueryFullProcessImageNameW(self.0.as_raw_handle(), 0, buf.as_mut_ptr(), &mut n) }
            != 0)
            .then(|| String::from_utf16_lossy(&buf[..n as usize]))
    }
    fn sid(&self) -> Option<String> {
        muster_local::process_user_sid(self.0.as_handle()).ok()
    }
}

fn process(pid: u32) -> Option<Process> {
    let open = ProcessHandle::open(pid)?;
    Some(Process {
        image: open.image()?,
        session: session_of(pid)?,
        system: open.sid().as_deref() == Some(LOCAL_SYSTEM_SID),
    })
}

/// The pipe client must be the installed stream worker of the enrolled
/// account, running in the console session the service selected.
fn verify_worker(args: &Args) -> io::Result<()> {
    let mut pid = 0;
    if unsafe { GetNamedPipeClientProcessId(args.pipe.as_raw_handle(), &mut pid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let worker = ProcessHandle::open(pid).ok_or_else(|| denied("worker"))?;
    let expected = std::fs::canonicalize(std::env::current_exe()?.with_file_name(WORKER))?;
    let image = worker.image().ok_or_else(|| denied("worker"))?;
    if std::fs::canonicalize(image)? != expected
        || worker.sid().as_deref() != Some(args.sid.as_str())
        || session_of(pid) != Some(args.session)
    {
        return Err(denied("worker"));
    }
    Ok(())
}

struct Desktop(HDESK);

impl Desktop {
    fn input(access: u32) -> Option<Self> {
        let desk = unsafe { OpenInputDesktop(0, 0, access) };
        (!desk.is_null()).then_some(Self(desk))
    }
    fn name(&self) -> Option<String> {
        let mut buf = [0u16; 64];
        let mut bytes = 0;
        if unsafe {
            GetUserObjectInformationW(
                self.0,
                UOI_NAME,
                buf.as_mut_ptr().cast::<c_void>(),
                size_of_val(&buf) as u32,
                &mut bytes,
            )
        } == 0
        {
            return None;
        }
        let n = buf.iter().position(|&c| c == 0)?;
        String::from_utf16(&buf[..n]).ok()
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        unsafe { CloseDesktop(self.0) };
    }
}

fn unlocked(session: u32) -> Option<bool> {
    let mut buffer = null_mut();
    let mut size = 0;
    unsafe {
        if WTSQuerySessionInformationW(
            null_mut(),
            session,
            WTSSessionInfoEx,
            &mut buffer,
            &mut size,
        ) == 0
        {
            return None;
        }
        let mut result = None;
        if size as usize >= size_of::<WTSINFOEXW>() {
            let info = &*buffer.cast::<WTSINFOEXW>();
            let s = info.Data.WTSInfoExLevel1;
            if info.Level == 1
                && s.SessionId == session
                && s.SessionState == WTSActive
                && s.UserName[0] != 0
            {
                result = match s.SessionFlags as u32 {
                    WTS_SESSIONSTATE_UNLOCK => Some(true),
                    WTS_SESSIONSTATE_LOCK => Some(false),
                    _ => None,
                };
            }
        }
        WTSFreeMemory(buffer.cast());
        result
    }
}

struct LogonUiSearch<'a> {
    consent: &'a str,
    found: bool,
}

unsafe extern "system" fn find_logon_ui(hwnd: HWND, param: LPARAM) -> i32 {
    let search = unsafe { &mut *(param as *mut LogonUiSearch) };
    if unsafe { IsWindowVisible(hwnd) } != 0 {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        let image = ProcessHandle::open(pid).and_then(|p| p.image());
        if image.is_some_and(|i| gate::is_logon_ui(&i, search.consent)) {
            search.found = true;
            return 0;
        }
    }
    1
}

/// Read the current state. The caller's thread is attached to the secure
/// desktop, so `GetForegroundWindow` reports that desktop's window.
fn observe(session: u32, consent: &str) -> Observation {
    let mut o = Observation {
        own_session: session_of(std::process::id()).unwrap_or(0),
        lease_session: session,
        console_session: console_session(),
        unlocked: unlocked(session),
        ..Default::default()
    };
    let Some(input) = Desktop::input(DESKTOP_READOBJECTS | DESKTOP_ENUMERATE) else {
        return o;
    };
    o.input_desktop = input.name();
    let hwnd = unsafe { GetForegroundWindow() };
    if !hwnd.is_null() {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        o.foreground = if pid != 0 { process(pid) } else { None };
    }
    let mut search = LogonUiSearch {
        consent,
        found: false,
    };
    unsafe { EnumDesktopWindows(input.0, Some(find_logon_ui), (&raw mut search) as LPARAM) };
    o.logon_ui_visible = search.found;
    o
}

struct Output {
    adapter: IDXGIAdapter1,
    output: IDXGIOutput1,
    device: [u16; 32],
    width: u32,
    height: u32,
}

/// The DXGI output of the primary monitor, which Muster streams.
fn primary_output() -> windows::core::Result<Output> {
    let monitor = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1()? };
    for a in 0.. {
        let adapter = unsafe { factory.EnumAdapters1(a)? };
        for o in 0.. {
            let Ok(output) = (unsafe { adapter.EnumOutputs(o) }) else {
                break;
            };
            let desc = unsafe { output.GetDesc()? };
            if !std::ptr::eq(desc.Monitor.0, monitor) {
                continue;
            }
            let rect = desc.DesktopCoordinates;
            let (mut width, mut height) = (
                (rect.right - rect.left) as u32,
                (rect.bottom - rect.top) as u32,
            );
            // Duplication delivers the unrotated image.
            if desc.Rotation == DXGI_MODE_ROTATION_ROTATE90
                || desc.Rotation == DXGI_MODE_ROTATION_ROTATE270
            {
                std::mem::swap(&mut width, &mut height);
            }
            return Ok(Output {
                adapter,
                output: windows::core::Interface::cast(&output)?,
                device: desc.DeviceName,
                width,
                height,
            });
        }
    }
    Err(DXGI_ERROR_NOT_FOUND.into())
}

struct Duplication {
    context: ID3D11DeviceContext,
    device: ID3D11Device,
    dup: IDXGIOutputDuplication,
    staging: Option<(ID3D11Texture2D, u32, u32)>,
}

enum Step {
    Shown,
    Idle,
    Lost,
}

impl Duplication {
    fn new(target: &Output) -> windows::core::Result<Self> {
        let mut device = None;
        let mut context = None;
        unsafe {
            D3D11CreateDevice(
                &target.adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                Default::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        let missing = || windows::core::Error::from(DXGI_ERROR_NOT_FOUND);
        let device: ID3D11Device = device.ok_or_else(missing)?;
        let context = context.ok_or_else(missing)?;
        let dup = unsafe { target.output.DuplicateOutput(&device)? };
        Ok(Self {
            context,
            device,
            dup,
            staging: None,
        })
    }

    /// Acquire one frame and publish it only if `still_allowed` holds after the copy.
    fn next(&mut self, writer: &Writer, still_allowed: impl FnOnce() -> bool) -> Step {
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource = None;
        match unsafe { self.dup.AcquireNextFrame(33, &mut info, &mut resource) } {
            Ok(()) => {}
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Step::Idle,
            Err(_) => return Step::Lost,
        }
        // A pointer-only update carries no new image.
        let step = if info.LastPresentTime == 0 {
            Step::Idle
        } else {
            self.copy(writer, resource, still_allowed)
        };
        if unsafe { self.dup.ReleaseFrame() }.is_err() {
            return Step::Lost;
        }
        step
    }

    fn staging(&mut self, width: u32, height: u32) -> Option<ID3D11Texture2D> {
        if let Some((texture, w, h)) = &self.staging {
            if (*w, *h) == (width, height) {
                return Some(texture.clone());
            }
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut texture = None;
        unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut texture)) }.ok()?;
        let texture = texture?;
        self.staging = Some((texture.clone(), width, height));
        Some(texture)
    }

    fn copy(
        &mut self,
        writer: &Writer,
        resource: Option<IDXGIResource>,
        still_allowed: impl FnOnce() -> bool,
    ) -> Step {
        let Some(texture) =
            resource.and_then(|r| windows::core::Interface::cast::<ID3D11Texture2D>(&r).ok())
        else {
            return Step::Lost;
        };
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut desc) };
        if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
            writer.withhold();
            return Step::Idle;
        }
        let Some(staging) = self.staging(desc.Width, desc.Height) else {
            return Step::Lost;
        };
        unsafe { self.context.CopyResource(&staging, &texture) };
        if !still_allowed() {
            writer.withhold();
            return Step::Idle;
        }
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        if unsafe {
            self.context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
        }
        .is_err()
        {
            return Step::Lost;
        }
        let shown = unsafe {
            writer.publish(
                mapped.pData.cast::<u8>(),
                mapped.RowPitch as usize,
                desc.Width,
                desc.Height,
            )
        };
        unsafe { self.context.Unmap(&staging, 0) };
        if shown { Step::Shown } else { Step::Idle }
    }
}

struct Section {
    _handle: OwnedHandle,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
}

impl Drop for Section {
    fn drop(&mut self) {
        unsafe { UnmapViewOfFile(self.view) };
    }
}

/// Create the frame section. SYSTEM owns it; the enrolled account may only
/// map it for reading. A name that already exists is never reused.
fn create_section(sid: &str, bytes: usize) -> io::Result<Section> {
    let sddl: Vec<u16> = format!("O:SYG:SYD:P(A;;GA;;;SY)(A;;GR;;;{sid})")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let name: Vec<u16> = frame::SECTION_NAME.encode_utf16().chain(Some(0)).collect();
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
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let raw = CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            &attributes,
            PAGE_READWRITE,
            ((bytes as u64) >> 32) as u32,
            bytes as u32,
            name.as_ptr(),
        );
        let error = GetLastError();
        LocalFree(descriptor);
        if raw.is_null() {
            return Err(io::Error::from_raw_os_error(error as i32));
        }
        let handle = OwnedHandle::from_raw_handle(raw);
        if error == ERROR_ALREADY_EXISTS {
            return Err(denied("frame section already exists"));
        }
        let view = MapViewOfFile(raw, FILE_MAP_WRITE, 0, 0, bytes);
        if view.Value.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Section {
            _handle: handle,
            view,
        })
    }
}

fn write_byte(pipe: HANDLE, byte: u8) -> io::Result<()> {
    let mut written = 0;
    if unsafe { WriteFile(pipe, &byte, 1, &mut written, null_mut()) } == 0 || written != 1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Attach this thread to the secure desktop, report the result, then publish
/// frames until the gate ends the helper or `stop` is set.
fn capture(
    writer: Writer,
    target: Output,
    session: u32,
    consent: String,
    attached: mpsc::Sender<bool>,
    stop: Arc<AtomicBool>,
) {
    // The handle stays open while the thread uses the desktop.
    let desktop = Desktop::input(GENERIC_ALL).filter(|d| {
        d.name().is_some_and(|n| n.eq_ignore_ascii_case("Winlogon"))
            && unsafe { SetThreadDesktop(d.0) } != 0
    });
    let _ = attached.send(desktop.is_some());
    if desktop.is_none() {
        return;
    }
    let mut dup: Option<Duplication> = None;
    loop {
        if stop.load(Ordering::Acquire) {
            writer.withhold();
            return;
        }
        writer.heartbeat(unsafe { GetTickCount64() });
        match gate::evaluate(&observe(session, &consent), &consent) {
            Verdict::Exit => {
                writer.withhold();
                std::process::exit(0);
            }
            Verdict::Withhold => {
                dup = None;
                writer.withhold();
                std::thread::sleep(Duration::from_millis(50));
            }
            Verdict::Capture => {
                if dup.is_none() {
                    dup = Duplication::new(&target).ok();
                }
                let Some(d) = dup.as_mut() else {
                    writer.withhold();
                    std::thread::sleep(Duration::from_millis(100));
                    continue;
                };
                let allowed =
                    || gate::evaluate(&observe(session, &consent), &consent) == Verdict::Capture;
                match d.next(&writer, allowed) {
                    Step::Shown | Step::Idle => {}
                    Step::Lost => dup = None,
                }
            }
        }
    }
}

pub fn run(args: Vec<OsString>) -> io::Result<()> {
    let args = parse(args)?;
    let own = ProcessHandle::open(std::process::id()).ok_or_else(|| denied("self"))?;
    if own.sid().as_deref() != Some(LOCAL_SYSTEM_SID)
        || session_of(std::process::id()) != Some(args.session)
        || console_session() != Some(args.session)
    {
        return Err(denied(
            "the helper runs only as SYSTEM in the console session",
        ));
    }
    verify_worker(&args)?;
    let consent = system_directory()?
        .join("consent.exe")
        .to_string_lossy()
        .into_owned();
    let target = primary_output().map_err(|e| io::Error::other(e.message()))?;
    let bytes =
        frame::section_bytes(target.width, target.height).ok_or_else(|| denied("output size"))?;
    let section = create_section(&args.sid, bytes)?;
    let writer = unsafe {
        Writer::new(
            section.view.Value.cast::<u8>(),
            target.width,
            target.height,
            &target.device,
        )
    }
    .ok_or_else(|| denied("frame section"))?;
    writer.heartbeat(unsafe { GetTickCount64() });
    let (attached, attach_result) = mpsc::channel();
    let session = args.session;
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = stop.clone();
    let thread =
        std::thread::spawn(move || capture(writer, target, session, consent, attached, stopping));
    if attach_result.recv() != Ok(true) {
        return Err(denied("the input desktop is not the secure desktop"));
    }
    write_byte(args.pipe.as_raw_handle(), READY)?;
    // The worker never writes; a closed pipe ends the helper.
    let mut byte = 0u8;
    let mut read = 0;
    unsafe {
        ReadFile(
            args.pipe.as_raw_handle(),
            &mut byte,
            1,
            &mut read,
            null_mut(),
        )
    };
    // Withhold before exiting so that a reader holding the section open sees
    // no pixels; the section stays mapped until the process ends.
    stop.store(true, Ordering::Release);
    let _ = thread.join();
    let _keep = section;
    std::process::exit(0);
}
