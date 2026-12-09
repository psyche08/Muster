// Portions of this file are ported from Flowbar's
// Sources/Flowbar/Universal/DeskClipboardWorker.swift (every system
// pasteboard call isolated in a child process on its own main thread, so a
// pasteboard owner that stalls a read cannot stall input or the peer links),
// under the MIT License; the copyright notice and license text are in
// docs/third-party/flowbar-MIT.txt.

//! `muster-panel --desk-pasteboard` (ADR 0431): the desk's pasteboard
//! helper. A pasteboard owner can take seconds to hand over a lazily
//! provided value, so musterd never touches the pasteboard itself: this
//! helper makes every call on its own main thread, and musterd's client
//! ([`super::pasteboard_client`]) bounds each call and kills the helper when
//! one stalls. Its protocol and request loop are
//! [`crate::pasteboard_wire`]; the board calls are
//! `MusterMacShim/Sources/Desk/Pasteboard.m`.
//!
//! The helper starts no AppKit application and runs no event loop: it
//! writes every item's data at once, so it never has to serve a lazy value,
//! and it answers one request at a time from stdin until stdin closes.
//! musterd spawns it with ordinary responsibility, like the other panel
//! modes, so a pasteboard privacy prompt names musterd's responsible
//! identity (desk-and-displays §3, §14 item 5).
//!
//! [`NativeBoard`] is `muster_desk::clipboard::Board` over an
//! `NSPasteboard`: the general pasteboard in the helper, a private named one
//! in tests.

use std::ffi::{CStr, CString, c_char, c_void};
use std::ptr::NonNull;

use muster_desk::clipboard::{Board, Item};

pub use crate::pasteboard_wire::{BOARD_FLAG, FLAG};

type EachString = extern "C" fn(context: *mut c_void, utf8: *const c_char);
type GotBytes = extern "C" fn(context: *mut c_void, bytes: *const u8, length: usize);

unsafe extern "C" {
    fn muster_pasteboard_open(name: *const c_char) -> *mut c_void;
    fn muster_pasteboard_close(board: *mut c_void);
    fn muster_pasteboard_release_globally(board: *mut c_void);
    fn muster_pasteboard_change_count(board: *mut c_void) -> i64;
    fn muster_pasteboard_types(board: *mut c_void, each: EachString, context: *mut c_void);
    fn muster_pasteboard_item_count(board: *mut c_void) -> u32;
    fn muster_pasteboard_item_types(
        board: *mut c_void,
        item: u32,
        each: EachString,
        context: *mut c_void,
    ) -> bool;
    fn muster_pasteboard_data(
        board: *mut c_void,
        item: u32,
        uti: *const c_char,
        got: GotBytes,
        context: *mut c_void,
    ) -> bool;
    fn muster_pasteboard_write(
        board: *mut c_void,
        items: u32,
        counts: *const u32,
        utis: *const *const c_char,
        bytes: *const *const u8,
        lengths: *const usize,
    ) -> bool;
}

/// Runs the helper on this process's main thread until stdin closes.
/// `args` follow the mode flag: nothing for the general pasteboard, or
/// [`BOARD_FLAG`] and a name.
pub fn run(args: &[String]) -> anyhow::Result<()> {
    let mut board = match args {
        [] => NativeBoard::general(),
        [flag, name] if flag == BOARD_FLAG => NativeBoard::named(name),
        _ => anyhow::bail!("usage: muster-panel {FLAG} [{BOARD_FLAG} <name>]"),
    }
    .ok_or_else(|| anyhow::anyhow!("the pasteboard could not be opened"))?;
    let mut input = std::io::stdin().lock();
    let mut output = std::io::BufWriter::new(std::io::stdout().lock());
    crate::pasteboard_wire::serve(&mut board, std::process::id(), &mut input, &mut output)?;
    Ok(())
}

/// An `NSPasteboard`, retained while this value lives. Use it on one
/// thread.
pub struct NativeBoard {
    handle: NonNull<c_void>,
}

impl NativeBoard {
    /// The general pasteboard, the one Copy and Paste use.
    pub fn general() -> Option<NativeBoard> {
        // SAFETY: a null name asks for the general pasteboard.
        NativeBoard::from_raw(unsafe { muster_pasteboard_open(std::ptr::null()) })
    }

    /// The pasteboard of this name, created if no process has it yet.
    pub fn named(name: &str) -> Option<NativeBoard> {
        let name = CString::new(name).ok().filter(|n| !n.is_empty())?;
        // SAFETY: `name` is a NUL-terminated string that outlives the call.
        NativeBoard::from_raw(unsafe { muster_pasteboard_open(name.as_ptr()) })
    }

    fn from_raw(handle: *mut c_void) -> Option<NativeBoard> {
        NonNull::new(handle).map(|handle| NativeBoard { handle })
    }

    /// Frees a named pasteboard system-wide once every process released
    /// it; does nothing to the general pasteboard. Tests call it when done
    /// with their private board.
    pub fn release_globally(&self) {
        // SAFETY: `handle` is a retained pasteboard.
        unsafe { muster_pasteboard_release_globally(self.handle.as_ptr()) }
    }

    fn raw(&self) -> *mut c_void {
        self.handle.as_ptr()
    }
}

impl Drop for NativeBoard {
    fn drop(&mut self) {
        // SAFETY: releases the reference `muster_pasteboard_open` returned,
        // once.
        unsafe { muster_pasteboard_close(self.raw()) }
    }
}

extern "C" fn push_string(context: *mut c_void, utf8: *const c_char) {
    // SAFETY: `context` is the `Vec<String>` the caller passed, and the shim
    // passes a NUL-terminated string valid for this call.
    let (strings, utf8) = unsafe { (&mut *context.cast::<Vec<String>>(), CStr::from_ptr(utf8)) };
    strings.push(utf8.to_string_lossy().into_owned());
}

extern "C" fn copy_bytes(context: *mut c_void, bytes: *const u8, length: usize) {
    // SAFETY: `context` is the `Option<Vec<u8>>` the caller passed, and the
    // shim passes `length` readable bytes at `bytes`, valid for this call.
    let out = unsafe { &mut *context.cast::<Option<Vec<u8>>>() };
    *out = Some(if length == 0 || bytes.is_null() {
        Vec::new()
    } else {
        // SAFETY: as above.
        unsafe { std::slice::from_raw_parts(bytes, length) }.to_vec()
    });
}

impl Board for NativeBoard {
    fn change_count(&mut self) -> i64 {
        // SAFETY: `handle` is a retained pasteboard.
        unsafe { muster_pasteboard_change_count(self.raw()) }
    }

    fn types(&mut self) -> Vec<String> {
        let mut types: Vec<String> = Vec::new();
        // SAFETY: `push_string` receives `types` only during this call.
        unsafe {
            muster_pasteboard_types(self.raw(), push_string, (&raw mut types).cast::<c_void>());
        }
        types
    }

    fn item_count(&mut self) -> usize {
        // SAFETY: `handle` is a retained pasteboard.
        unsafe { muster_pasteboard_item_count(self.raw()) as usize }
    }

    fn item_types(&mut self, item: usize) -> Vec<String> {
        let mut types: Vec<String> = Vec::new();
        let Ok(item) = u32::try_from(item) else {
            return types;
        };
        // SAFETY: `push_string` receives `types` only during this call.
        unsafe {
            muster_pasteboard_item_types(
                self.raw(),
                item,
                push_string,
                (&raw mut types).cast::<c_void>(),
            );
        }
        types
    }

    fn data(&mut self, item: usize, uti: &str) -> Option<Vec<u8>> {
        let item = u32::try_from(item).ok()?;
        let uti = CString::new(uti).ok()?;
        let mut data: Option<Vec<u8>> = None;
        // SAFETY: `uti` outlives the call, and `copy_bytes` receives `data`
        // only during it.
        let found = unsafe {
            muster_pasteboard_data(
                self.raw(),
                item,
                uti.as_ptr(),
                copy_bytes,
                (&raw mut data).cast::<c_void>(),
            )
        };
        if found { data } else { None }
    }

    fn write(&mut self, items: &[Item]) -> bool {
        let Ok(count) = u32::try_from(items.len()) else {
            return false;
        };
        let mut counts = Vec::with_capacity(items.len());
        let mut utis = Vec::new();
        let mut bytes = Vec::new();
        let mut lengths = Vec::new();
        for item in items {
            let Ok(n) = u32::try_from(item.representations.len()) else {
                return false;
            };
            counts.push(n);
            for representation in &item.representations {
                let Ok(uti) = CString::new(representation.uti.as_str()) else {
                    return false;
                };
                utis.push(uti);
                bytes.push(representation.data.as_ptr());
                lengths.push(representation.data.len());
            }
        }
        let uti_pointers: Vec<*const c_char> = utis.iter().map(|uti| uti.as_ptr()).collect();
        // SAFETY: every array outlives the call; item i has counts[i]
        // entries in the others, which hold NUL-terminated types and
        // `lengths` readable bytes each.
        unsafe {
            muster_pasteboard_write(
                self.raw(),
                count,
                counts.as_ptr(),
                uti_pointers.as_ptr(),
                bytes.as_ptr(),
                lengths.as_ptr(),
            )
        }
    }
}
