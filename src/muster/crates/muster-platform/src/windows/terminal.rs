//! Console attachment is process-wide. Only the detached, single-threaded
//! terminal worker calls these functions, never the daemon or a UI thread.
use super::provider::{handle, integrity, start};
use std::{
    collections::HashMap,
    fs::File,
    io,
    os::windows::io::{AsHandle, AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle},
    path::Path,
};
use windows_sys::Win32::{
    Foundation::*,
    Storage::Packaging::Appx::*,
    System::{
        Console::*, Diagnostics::ToolHelp::*, RemoteDesktop::ProcessIdToSessionId, Threading::*,
    },
    UI::Input::KeyboardAndMouse::*,
};

fn session(pid: u32) -> Option<u32> {
    let mut id = 0;
    (unsafe { ProcessIdToSessionId(pid, &mut id) } != 0).then_some(id)
}

fn packaged_terminal(h: HANDLE) -> bool {
    let mut family = [0; 256];
    let mut n = family.len() as u32;
    let mut path = vec![0; 32768];
    let mut len = path.len() as u32;
    // Require both the Store package identity and its installed executable.
    unsafe {
        if GetPackageFamilyName(h, &mut n, family.as_mut_ptr()) != 0
            || n <= 1
            || !matches!(
                String::from_utf16_lossy(&family[..n as usize - 1]).as_str(),
                "Microsoft.WindowsTerminal_8wekyb3d8bbwe"
                    | "Microsoft.WindowsTerminalPreview_8wekyb3d8bbwe"
            )
            || QueryFullProcessImageNameW(h, 0, path.as_mut_ptr(), &mut len) == 0
        {
            return false;
        }
        let image = String::from_utf16_lossy(&path[..len as usize]).to_lowercase();
        let mut full = [0; 256];
        let mut n = full.len() as u32;
        let mut d = path.len() as u32;
        GetPackageFullName(h, &mut n, full.as_mut_ptr()) == 0
            && GetPackagePathByFullName(full.as_ptr(), &mut d, path.as_mut_ptr()) == 0
            && d > 1
            && Path::new(&image)
                .starts_with(String::from_utf16_lossy(&path[..d as usize - 1]).to_lowercase())
    }
}

pub struct Root {
    pub pid: u32,
    pub image: String,
    born: u64,
    // Retain the inspected process object through attachment and I/O.
    process: OwnedHandle,
}

pub fn roots(owned: impl Fn(BorrowedHandle<'_>) -> bool) -> io::Result<Vec<Root>> {
    let me = session(std::process::id()).ok_or_else(io::Error::last_os_error)?;
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as _,
        ..Default::default()
    };
    let mut hosts = HashMap::new();
    let mut processes = Vec::new();
    let ordinary = |pid| -> Option<(OwnedHandle, u64)> {
        let process = handle(pid).ok()?;
        if session(pid)? != me
            || !owned(process.as_handle())
            || integrity(process.as_raw_handle())? >= 0x3000
        {
            return None;
        }
        let born = start(process.as_raw_handle()).ok()?;
        Some((process, born))
    };
    let mut ok = unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) };
    while ok != 0 {
        let pid = entry.th32ProcessID;
        let end = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        let image = String::from_utf16_lossy(&entry.szExeFile[..end]);
        if image.eq_ignore_ascii_case("WindowsTerminal.exe") {
            if let Some((process, born)) = ordinary(pid)
                && packaged_terminal(process.as_raw_handle())
            {
                hosts.insert(pid, (process, born));
            }
        } else if !image.eq_ignore_ascii_case("OpenConsole.exe")
            && !image.eq_ignore_ascii_case("conhost.exe")
        {
            processes.push((pid, entry.th32ParentProcessID, image));
        }
        ok = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) };
    }
    Ok(processes
        .into_iter()
        .filter_map(|(pid, parent, image)| {
            let (_, host_start) = hosts.get(&parent)?;
            let (process, born) = ordinary(pid)?;
            (born >= *host_start).then_some(Root {
                pid,
                process,
                born,
                image,
            })
        })
        .collect())
}

pub struct Console<'a> {
    root: &'a Root,
    output: File,
    pub id: String,
    info: CONSOLE_SCREEN_BUFFER_INFO,
    _guard: Attachment,
}
struct Attachment;
impl Drop for Attachment {
    fn drop(&mut self) {
        unsafe {
            FreeConsole();
        }
    }
}
impl Root {
    pub fn attach(&self) -> io::Result<Console<'_>> {
        if unsafe { AttachConsole(self.pid) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let guard = Attachment;
        let window = unsafe { GetConsoleWindow() };
        let output = File::open("CONOUT$")?;
        let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
        if window.is_null()
            || unsafe { GetConsoleScreenBufferInfo(output.as_raw_handle(), &mut info) } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let console = Console {
            root: self,
            output,
            info,
            _guard: guard,
            id: format!("{}-{:x}-{:x}", self.pid, self.born, window as usize),
        };
        console.check()?;
        Ok(console)
    }
}

pub struct Screen {
    pub rows: Vec<Vec<(u16, u16)>>,
    pub x: u32,
    pub y: u32,
    pub hidden: bool,
}

impl Console<'_> {
    fn check(&self) -> io::Result<()> {
        let mut members = [0; 1024];
        let n =
            unsafe { GetConsoleProcessList(members.as_mut_ptr(), members.len() as u32) } as usize;
        let mut code = 0;
        if n > members.len()
            || !members[..n].contains(&self.root.pid)
            || unsafe { GetExitCodeProcess(self.root.process.as_raw_handle(), &mut code) } == 0
            || code != STILL_ACTIVE as u32
        {
            return Err(io::Error::other("Windows Terminal console changed"));
        }
        Ok(())
    }

    pub fn title(&self) -> String {
        let mut buf = [0; 1024];
        let n = unsafe { GetConsoleTitleW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
        let title = String::from_utf16_lossy(&buf[..n.min(buf.len())]);
        let title = title.trim();
        let title = if title.is_empty() {
            self.root.image.as_str()
        } else {
            title
        };
        format!("{title} · {}", self.root.pid)
    }

    pub fn size(&self) -> (u32, u32) {
        let rect = self.info.srWindow;
        (
            (rect.Right - rect.Left + 1) as u32,
            (rect.Bottom - rect.Top + 1) as u32,
        )
    }

    pub fn read(&self) -> io::Result<Screen> {
        let (cols, rows) = self.size();
        if !(1..=1024).contains(&cols) || !(1..=512).contains(&rows) {
            return Err(io::Error::other("Windows Terminal viewport too large"));
        }
        let output = self.output.as_raw_handle();
        let mut buf = vec![CHAR_INFO::default(); (cols * rows) as usize];
        let mut rect = self.info.srWindow;
        let size = COORD {
            X: cols as i16,
            Y: rows as i16,
        };
        if unsafe {
            ReadConsoleOutputW(output, buf.as_mut_ptr(), size, COORD::default(), &mut rect)
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        self.check()?;
        let mut cursor = CONSOLE_CURSOR_INFO::default();
        let x = self.info.dwCursorPosition.X - rect.Left;
        let y = self.info.dwCursorPosition.Y - rect.Top;
        Ok(Screen {
            rows: buf
                .chunks_exact(cols as usize)
                .map(|line| {
                    line.iter()
                        .map(|c| (unsafe { c.Char.UnicodeChar }, c.Attributes))
                        .collect()
                })
                .collect(),
            x: x.max(0) as u32,
            y: y.max(0) as u32,
            hidden: !(0..size.X).contains(&x)
                || !(0..size.Y).contains(&y)
                || unsafe { GetConsoleCursorInfo(output, &mut cursor) } == 0
                || cursor.bVisible == 0,
        })
    }

    pub fn input(&self, bytes: &[u8]) -> io::Result<()> {
        let keys = keys(bytes)?;
        let input = File::options().write(true).open("CONIN$")?;
        for batch in keys.chunks(1024) {
            self.check()?;
            let mut written = 0;
            if unsafe {
                WriteConsoleInputW(
                    input.as_raw_handle(),
                    batch.as_ptr(),
                    batch.len() as u32,
                    &mut written,
                )
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
            if written as usize != batch.len() {
                return Err(io::Error::other("Partial console input"));
            }
        }
        Ok(())
    }
}

// The input queue can coalesce several keys and text in one RPC.
fn keys(bytes: &[u8]) -> io::Result<Vec<INPUT_RECORD>> {
    let text = std::str::from_utf8(bytes).map_err(io::Error::other)?;
    let mut records = Vec::new();
    let mut key = |vk: u16, ch: u16, flags: u32| {
        for down in [1, 0] {
            records.push(INPUT_RECORD {
                EventType: KEY_EVENT as u16,
                Event: INPUT_RECORD_0 {
                    KeyEvent: KEY_EVENT_RECORD {
                        bKeyDown: down,
                        wRepeatCount: 1,
                        wVirtualKeyCode: vk,
                        wVirtualScanCode: unsafe {
                            MapVirtualKeyW(vk.into(), MAPVK_VK_TO_VSC) as u16
                        },
                        uChar: KEY_EVENT_RECORD_0 { UnicodeChar: ch },
                        dwControlKeyState: flags,
                    },
                },
            });
        }
    };
    let mut remaining = text;
    while !remaining.is_empty() {
        if let Some(sequence) = remaining
            .strip_prefix("\x1b[")
            .or_else(|| remaining.strip_prefix("\x1bO"))
            && let Some(end) = sequence.find(|c: char| c.is_ascii_alphabetic() || c == '~')
        {
            let rest = &sequence[..=end];
            remaining = &sequence[end + 1..];
            let (key_name, flags) = if let Some((code, tail)) = rest.split_once(';')
                && let [modifier @ b'2'..=b'8', end] = tail.as_bytes()
            {
                let m = modifier - b'1';
                let flags = (u32::from(m & 1) * SHIFT_PRESSED)
                    | (u32::from((m >> 1) & 1) * LEFT_ALT_PRESSED)
                    | (u32::from((m >> 2) & 1) * LEFT_CTRL_PRESSED);
                (
                    format!("{}{}", if code == "1" { "" } else { code }, *end as char),
                    flags,
                )
            } else {
                (rest.to_owned(), 0)
            };
            let vk = match key_name.as_str() {
                "A" => VK_UP,
                "B" => VK_DOWN,
                "C" => VK_RIGHT,
                "D" => VK_LEFT,
                "H" => VK_HOME,
                "F" => VK_END,
                "2~" => VK_INSERT,
                "3~" => VK_DELETE,
                "5~" => VK_PRIOR,
                "6~" => VK_NEXT,
                "P" => VK_F1,
                "Q" => VK_F2,
                "R" => VK_F3,
                "S" => VK_F4,
                "15~" => VK_F5,
                "17~" => VK_F6,
                "18~" => VK_F7,
                "19~" => VK_F8,
                "20~" => VK_F9,
                "21~" => VK_F10,
                "23~" => VK_F11,
                "24~" => VK_F12,
                "Z" => {
                    key(VK_TAB, 9, SHIFT_PRESSED);
                    continue;
                }
                _ => return Err(io::Error::other("Unsupported console key sequence")),
            };
            key(vk, 0, flags);
        } else {
            let (text, flags) = match remaining.strip_prefix('\x1b') {
                Some(rest) if !rest.is_empty() && !rest.starts_with('\x1b') => {
                    (rest, LEFT_ALT_PRESSED)
                }
                _ => (remaining, 0),
            };
            let ch = text.chars().next().unwrap();
            remaining = &text[ch.len_utf8()..];
            for &unit in ch.encode_utf16(&mut [0; 2]).iter() {
                let (vk, ch, modifiers) = match unit {
                    13 | 10 => (VK_RETURN, 13, 0),
                    9 => (VK_TAB, 9, 0),
                    27 => (VK_ESCAPE, 27, 0),
                    127 => (VK_BACK, 8, 0),
                    8 => (VK_BACK, 127, LEFT_CTRL_PRESSED),
                    0 => (VK_SPACE, 0, LEFT_CTRL_PRESSED),
                    1..=26 => (VK_A + unit - 1, unit, LEFT_CTRL_PRESSED),
                    _ => {
                        let mapped = unsafe { VkKeyScanW(unit) };
                        if mapped < 0 {
                            (0, unit, 0)
                        } else {
                            (
                                (mapped & 255) as u16,
                                unit,
                                if mapped & 256 != 0 { SHIFT_PRESSED } else { 0 },
                            )
                        }
                    }
                };
                key(vk, ch, flags | modifiers);
            }
        }
    }
    Ok(records)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn console_records_preserve_unicode_keys_and_modifiers() {
        let text = keys("中🙂\r".as_bytes()).unwrap();
        assert_eq!(text.len(), 8);
        assert_eq!(
            text.chunks_exact(2)
                .map(|pair| unsafe { pair[0].Event.KeyEvent.uChar.UnicodeChar })
                .collect::<Vec<_>>(),
            "中🙂\r".encode_utf16().collect::<Vec<_>>()
        );
        let arrow = unsafe { keys(b"\x1b[1;5D").unwrap()[0].Event.KeyEvent };
        assert_eq!(
            (arrow.wVirtualKeyCode, arrow.dwControlKeyState),
            (VK_LEFT, LEFT_CTRL_PRESSED)
        );
        let combined = keys(b"12\x1b[D3\r").unwrap();
        assert_eq!(combined.len(), 10);
        assert_eq!(
            unsafe { combined[4].Event.KeyEvent.wVirtualKeyCode },
            VK_LEFT
        );
        assert!(keys(&[0xff]).is_err());
    }
}
