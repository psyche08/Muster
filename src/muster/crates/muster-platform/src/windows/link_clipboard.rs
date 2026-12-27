//! Read one provider Copy deeplink result. Keep the existing formats as opaque
//! copies and do not restore over another clipboard owner.
use muster_agent::{Error, native_code_send};
use std::{
    ptr, thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{GetLastError, GlobalFree, HANDLE, HWND, SetLastError},
    System::{DataExchange::*, Memory::*, Ole::OleDuplicateData},
    UI::WindowsAndMessaging::*,
};

fn unavailable() -> Error {
    Error::Unavailable("Cannot safely use the clipboard to verify the Codex thread".into())
}

struct Hidden(HWND);
impl Drop for Hidden {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}
struct Open;
impl Open {
    fn new(hwnd: HWND) -> Result<Self, Error> {
        let deadline = Instant::now() + Duration::from_millis(400);
        loop {
            if unsafe { OpenClipboard(hwnd) } != 0 {
                return Ok(Self);
            }
            if Instant::now() >= deadline {
                return Err(unavailable());
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}
struct Saved(u32, HANDLE);
impl Drop for Saved {
    fn drop(&mut self) {
        if !self.1.is_null() {
            unsafe {
                GlobalFree(self.1);
            }
        }
    }
}
fn formats() -> Result<Vec<u32>, Error> {
    let mut formats = Vec::new();
    let mut format = 0;
    loop {
        unsafe {
            SetLastError(0);
            format = EnumClipboardFormats(format);
        }
        if format == 0 {
            return if unsafe { GetLastError() } == 0 {
                Ok(formats)
            } else {
                Err(unavailable())
            };
        }
        formats.push(format);
    }
}
/// Count and classify format IDs only. Availability and size of the data
/// are checked by save() immediately before a copy
/// (`muster debug ax-code`; ADR 0005).
pub(super) fn borrowable() -> Result<(usize, bool), Error> {
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            windows_sys::w!("STATIC"),
            ptr::null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
        )
    };
    if hwnd.is_null() {
        return Err(unavailable());
    }
    let window = Hidden(hwnd);
    let _open = Open::new(window.0)?;
    let formats = formats()?;
    Ok((
        formats.len(),
        native_code_send::restorable_clipboard(&formats).is_some(),
    ))
}
/// Copies of the clipboard's memory formats, or nothing when one of its
/// formats cannot be put back faithfully (ADR 0005).
fn save() -> Result<Vec<Saved>, Error> {
    let kept = native_code_send::restorable_clipboard(&formats()?).ok_or_else(unavailable)?;
    let mut total = 0usize;
    kept.into_iter()
        .map(|format| duplicate(format, unsafe { GetClipboardData(format) }, &mut total))
        .collect()
}
/// The most clipboard data copied to put it back: a 4K screenshot's PNG and
/// both DIBs fit.
const MOST: usize = 128 * 1024 * 1024;
fn duplicate(format: u32, original: HANDLE, total: &mut usize) -> Result<Saved, Error> {
    if original.is_null() {
        return Err(unavailable());
    }
    let size = unsafe { GlobalSize(original) };
    *total = total.saturating_add(size);
    if size == 0 || *total > MOST {
        return Err(unavailable());
    }
    let copy = unsafe { OleDuplicateData(original, format as u16, 0) };
    if copy.is_null() {
        return Err(unavailable());
    }
    Ok(Saved(format, copy))
}
fn link() -> Result<String, Error> {
    let data = unsafe { GetClipboardData(13) };
    if data.is_null() {
        return Err(unavailable());
    }
    let size = unsafe { GlobalSize(data) };
    if !(2..=2048).contains(&size) || size % 2 != 0 {
        return Err(unavailable());
    }
    let ptr = unsafe { GlobalLock(data) } as *const u16;
    if ptr.is_null() {
        return Err(unavailable());
    }
    let units = unsafe { std::slice::from_raw_parts(ptr, size / 2) };
    let result = units
        .iter()
        .position(|v| *v == 0)
        .and_then(|n| String::from_utf16(&units[..n]).ok());
    unsafe {
        GlobalUnlock(data);
    }
    result
        .filter(|v| v.starts_with("codex://threads/"))
        .ok_or_else(unavailable)
}
pub(super) fn copied(
    pid: u32,
    invoke: impl FnOnce() -> Result<(), Error>,
) -> Result<String, Error> {
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            windows_sys::w!("STATIC"),
            ptr::null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
        )
    };
    if hwnd.is_null() {
        return Err(unavailable());
    }
    let window = Hidden(hwnd);
    let (sequence, mut saved) = {
        let _open = Open::new(window.0)?;
        let saved = save().map_err(|_| {
            Error::Unavailable(
                "Cannot back up every Windows clipboard format. Preserve your clipboard, then copy plain text and retry.".into(),
            )
        })?;
        (unsafe { GetClipboardSequenceNumber() }, saved)
    };
    if sequence == 0 || sequence != unsafe { GetClipboardSequenceNumber() } {
        return Err(unavailable());
    }
    // The provider may have copied before reporting a UIA error.
    let input = super::chat::target_input_generation(pid);
    let action = invoke();
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if unsafe { GetClipboardSequenceNumber() } != sequence {
            let _open = Open::new(window.0)?;
            let owner = unsafe { GetClipboardOwner() };
            let mut actual = 0;
            unsafe {
                GetWindowThreadProcessId(owner, &mut actual);
            }
            if actual != pid || owner.is_null() {
                return Err(unavailable());
            }
            let value = link();
            // Input may have made the owner's own copy in Codex: that copy is
            // kept. Windows may count Muster's own press as input, too (ADR
            // 0006), so input says nothing about a clipboard that holds the
            // thread link: that is put back, and the caller checks for input
            // in Codex.
            if value.is_err() && super::chat::target_input_generation(pid) != input {
                return Err(unavailable());
            }
            if unsafe { EmptyClipboard() } == 0 {
                return Err(unavailable());
            }
            let mut restored = true;
            for slot in &mut saved {
                if unsafe { SetClipboardData(slot.0, slot.1) }.is_null() {
                    restored = false;
                } else {
                    slot.1 = ptr::null_mut();
                }
            }
            if !restored {
                return Err(unavailable());
            }
            action?;
            return value;
        }
        if Instant::now() >= deadline {
            return Err(unavailable());
        }
        thread::sleep(Duration::from_millis(15));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::StationsAndDesktops::*;

    // Run in a child process with an independent clipboard. Never open the
    // interactive window station's clipboard, including when setup fails.
    #[test]
    fn copies_memory_formats_and_refuses_handles() {
        assert_eq!(native_code_send::restorable_clipboard(&[2]), None);
        assert_eq!(
            native_code_send::restorable_clipboard(&[0xc000]),
            Some(vec![0xc000])
        );
        let data = unsafe { GlobalAlloc(GMEM_MOVEABLE, 64) };
        assert!(!data.is_null());
        let original = Saved(13, data);
        let mut total = 0;
        let block = unsafe { GlobalLock(original.1) }.cast::<u16>();
        assert!(!block.is_null());
        unsafe {
            *block = 0x4e00;
            *block.add(1) = 0;
            GlobalUnlock(original.1);
        }
        let backup = duplicate(13, original.1, &mut total).unwrap();
        drop(original);
        let block = unsafe { GlobalLock(backup.1) }.cast::<u16>();
        assert!(!block.is_null());
        unsafe {
            assert_eq!(*block, 0x4e00);
            assert_eq!(*block.add(1), 0);
            GlobalUnlock(backup.1);
        }
        let mut too_large = MOST;
        assert!(duplicate(13, backup.1, &mut too_large).is_err());
    }

    #[test]
    #[ignore = "requires permission to create a private window station"]
    fn restores_text_on_private_window_station() {
        const CHILD: &str = "MUSTER_TEST_PRIVATE_CLIPBOARD";
        if std::env::var_os(CHILD).is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "windows::link_clipboard::tests::restores_text_on_private_window_station",
                    "--ignored",
                    "--test-threads=1",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        unsafe {
            let name: Vec<u16> = format!("Muster-clipboard-test-{}", std::process::id())
                .encode_utf16()
                .chain(Some(0))
                .collect();
            let station = CreateWindowStationW(name.as_ptr(), 0, 0x02000000, ptr::null());
            assert!(!station.is_null() && SetProcessWindowStation(station) != 0);
            let desk = CreateDesktopW(
                windows_sys::w!("Fixture"),
                ptr::null(),
                ptr::null(),
                0,
                0x02000000,
                ptr::null(),
            );
            assert!(!desk.is_null() && SetThreadDesktop(desk) != 0);
            assert!(GetProcessWindowStation() == station);
        }
        let hwnd = Hidden(unsafe {
            CreateWindowExW(
                0,
                windows_sys::w!("STATIC"),
                ptr::null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            )
        });
        assert!(!hwnd.0.is_null());
        let write = |text: &str| {
            let _open = Open::new(hwnd.0).unwrap();
            let units: Vec<_> = text.encode_utf16().chain(Some(0)).collect();
            unsafe {
                assert_ne!(EmptyClipboard(), 0);
                let data = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2);
                assert!(!data.is_null());
                let target = GlobalLock(data).cast::<u16>();
                assert!(!target.is_null());
                ptr::copy_nonoverlapping(units.as_ptr(), target, units.len());
                GlobalUnlock(data);
                assert!(!SetClipboardData(13, data).is_null());
            }
        };
        let original = "codex://threads/original-fixture";
        let target = "codex://threads/test-fixture";
        write(original);
        let result = copied(std::process::id(), || {
            write(target);
            Ok(())
        })
        .unwrap();
        assert_eq!(result, target);
        {
            let _open = Open::new(hwnd.0).unwrap();
            assert_eq!(link().unwrap(), original);
        }
        assert!(
            copied(std::process::id(), || {
                write("unrecognized provider link");
                Ok(())
            })
            .is_err()
        );
        {
            let _open = Open::new(hwnd.0).unwrap();
            assert_eq!(link().unwrap(), original);
        }
        // An app's registered format (a browser's HTML) is put back with
        // the text (ADR 0005).
        const FIXTURE: &[u8] = c"fixture".to_bytes_with_nul();
        let other =
            unsafe { RegisterClipboardFormatW(windows_sys::w!("Muster fixture custom data")) };
        {
            let _open = Open::new(hwnd.0).unwrap();
            let h = unsafe { GlobalAlloc(GMEM_MOVEABLE, 8) };
            assert!(!h.is_null());
            unsafe {
                let bytes = GlobalLock(h).cast::<u8>();
                assert!(!bytes.is_null());
                ptr::copy_nonoverlapping(FIXTURE.as_ptr(), bytes, 8);
                GlobalUnlock(h);
            }
            assert!(!unsafe { SetClipboardData(other, h) }.is_null());
        }
        let result = copied(std::process::id(), || {
            write(target);
            Ok(())
        })
        .unwrap();
        assert_eq!(result, target);
        {
            let _open = Open::new(hwnd.0).unwrap();
            assert_eq!(link().unwrap(), original);
            let h = unsafe { GetClipboardData(other) };
            assert!(!h.is_null());
            unsafe {
                let bytes = GlobalLock(h).cast::<u8>();
                assert!(!bytes.is_null());
                assert_eq!(std::slice::from_raw_parts(bytes, 8), FIXTURE);
                GlobalUnlock(h);
            }
        }
        // A private-range format cannot be put back: the link is not read.
        {
            let _open = Open::new(hwnd.0).unwrap();
            let h = unsafe { GlobalAlloc(GMEM_MOVEABLE, 8) };
            assert!(!h.is_null() && !unsafe { SetClipboardData(0x200, h) }.is_null());
        }
        assert!(
            copied(std::process::id(), || panic!(
                "a format that cannot be put back must refuse before copy"
            ))
            .is_err()
        );
    }
}
