//! Layout of the frame section the SYSTEM helper shares with the stream
//! engine. `addons/remote-desktop/vendor/sunshine/src/platform/windows/
//! muster_secure_surface.h` reads the same layout; change both together.
//!
//! The section is `HEADER_BYTES` of header followed by `width * height`
//! BGRA8 pixels, rows `width * 4` bytes apart. The helper creates it as
//! LocalSystem and grants the enrolled account read access only. A sequence
//! counter is odd while the helper writes and even otherwise, so a reader
//! retries when the counter moved during its copy.
use std::ptr;
use std::sync::atomic::{AtomicI64, Ordering, fence};

pub const SECTION_NAME: &str = r"Local\MusterSecureSurface-v1";
pub const HEADER_BYTES: usize = 4096;
/// `MSS1` in little-endian byte order.
pub const MAGIC: u32 = u32::from_le_bytes(*b"MSS1");
pub const VERSION: u32 = 1;
/// No pixels may be shown; the engine draws its own placeholder.
pub const WITHHELD: u32 = 0;
/// The pixels hold the current secure-desktop frame.
pub const FRAME: u32 = 1;
pub const MAX_SIDE: u32 = 16384;
/// UTF-16 code units for the DXGI output device name, NUL included.
pub const DEVICE_UNITS: usize = 32;

/// Byte offsets inside the header.
pub mod offset {
    pub const MAGIC: usize = 0;
    pub const VERSION: usize = 4;
    pub const SEQ: usize = 8;
    pub const STATE: usize = 16;
    pub const WIDTH: usize = 20;
    pub const HEIGHT: usize = 24;
    pub const PITCH: usize = 28;
    pub const HEARTBEAT: usize = 32;
    pub const DEVICE: usize = 40;
}

const _: () = assert!(offset::DEVICE + DEVICE_UNITS * 2 <= HEADER_BYTES);

/// Size of a section for one output, or `None` for an unsupported size.
pub fn section_bytes(width: u32, height: u32) -> Option<usize> {
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return None;
    }
    (width as usize)
        .checked_mul(4)?
        .checked_mul(height as usize)?
        .checked_add(HEADER_BYTES)
}

/// The helper's side of the section.
pub struct Writer {
    base: *mut u8,
    width: u32,
    height: u32,
}

// The writer is moved once, to the helper's capture thread.
unsafe impl Send for Writer {}

impl Writer {
    /// Initialize the header and start in the withheld state.
    ///
    /// # Safety
    /// `base` points to at least `section_bytes(width, height)` writable
    /// bytes aligned to 8 that stay mapped while the writer exists, and no
    /// other writer uses them.
    pub unsafe fn new(base: *mut u8, width: u32, height: u32, device: &[u16]) -> Option<Self> {
        section_bytes(width, height)?;
        if base.is_null() || (base as usize) % 8 != 0 {
            return None;
        }
        let writer = Self {
            base,
            width,
            height,
        };
        unsafe { ptr::write_bytes(base, 0, HEADER_BYTES) };
        writer.put(offset::VERSION, VERSION);
        writer.put(offset::WIDTH, width);
        writer.put(offset::HEIGHT, height);
        writer.put(offset::PITCH, width * 4);
        writer.put(offset::STATE, WITHHELD);
        let name: Vec<u16> = device
            .iter()
            .copied()
            .take_while(|&c| c != 0)
            .take(DEVICE_UNITS - 1)
            .collect();
        unsafe {
            ptr::copy_nonoverlapping(
                name.as_ptr(),
                base.add(offset::DEVICE).cast::<u16>(),
                name.len(),
            );
        }
        fence(Ordering::Release);
        writer.put(offset::MAGIC, MAGIC);
        Some(writer)
    }

    fn put(&self, at: usize, value: u32) {
        unsafe { ptr::write_volatile(self.base.add(at).cast::<u32>(), value) }
    }

    fn get(&self, at: usize) -> u32 {
        unsafe { ptr::read_volatile(self.base.add(at).cast::<u32>()) }
    }

    fn atomic(&self, at: usize) -> &AtomicI64 {
        unsafe { AtomicI64::from_ptr(self.base.add(at).cast()) }
    }

    fn update(&self, write: impl FnOnce()) {
        let seq = self.atomic(offset::SEQ);
        let start = seq.load(Ordering::Relaxed);
        seq.store(start + 1, Ordering::Relaxed);
        fence(Ordering::Release);
        write();
        seq.store(start + 2, Ordering::Release);
    }

    /// Record that the helper is alive; `now_ms` is a monotonic clock.
    pub fn heartbeat(&self, now_ms: u64) {
        self.atomic(offset::HEARTBEAT)
            .store(now_ms as i64, Ordering::Release);
    }

    /// Stop showing pixels until the next published frame.
    pub fn withhold(&self) {
        if self.get(offset::STATE) != WITHHELD {
            self.update(|| self.put(offset::STATE, WITHHELD));
        }
    }

    /// Publish one BGRA frame. A frame of another size is not shown.
    ///
    /// # Safety
    /// `pixels` points to `height` rows of at least `width * 4` bytes that
    /// start `pitch` bytes apart.
    pub unsafe fn publish(&self, pixels: *const u8, pitch: usize, width: u32, height: u32) -> bool {
        let row = self.width as usize * 4;
        if width != self.width || height != self.height || pitch < row {
            self.withhold();
            return false;
        }
        self.update(|| {
            for y in 0..height as usize {
                unsafe {
                    ptr::copy_nonoverlapping(
                        pixels.add(y * pitch),
                        self.base.add(HEADER_BYTES + y * row),
                        row,
                    );
                }
            }
            self.put(offset::STATE, FRAME);
        });
        true
    }
}

/// A consistent view of the section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub seq: i64,
    pub state: u32,
    pub width: u32,
    pub height: u32,
    pub heartbeat: i64,
    pub device: String,
}

/// Copy the section consistently. Pixels are copied only for [`FRAME`].
/// The engine's C++ reader follows the same steps.
///
/// # Safety
/// `base` points to `len` readable bytes aligned to 8 that stay mapped
/// during the call.
pub unsafe fn read(base: *const u8, len: usize, pixels: &mut Vec<u8>) -> Option<Snapshot> {
    if base.is_null() || len < HEADER_BYTES || (base as usize) % 8 != 0 {
        return None;
    }
    let get = |at: usize| unsafe { ptr::read_volatile(base.add(at).cast::<u32>()) };
    if get(offset::MAGIC) != MAGIC || get(offset::VERSION) != VERSION {
        return None;
    }
    fence(Ordering::Acquire);
    let (width, height) = (get(offset::WIDTH), get(offset::HEIGHT));
    if get(offset::PITCH) != width.checked_mul(4)? || section_bytes(width, height)? > len {
        return None;
    }
    let mut device = [0u16; DEVICE_UNITS];
    unsafe {
        ptr::copy_nonoverlapping(
            base.add(offset::DEVICE).cast::<u16>(),
            device.as_mut_ptr(),
            DEVICE_UNITS - 1,
        );
    }
    let device_len = device.iter().position(|&c| c == 0)?;
    let device = String::from_utf16(&device[..device_len]).ok()?;
    let seq = unsafe { AtomicI64::from_ptr(base.add(offset::SEQ).cast_mut().cast()) };
    let heartbeat = unsafe { AtomicI64::from_ptr(base.add(offset::HEARTBEAT).cast_mut().cast()) };
    let bytes = width as usize * 4 * height as usize;
    for _ in 0..64 {
        let start = seq.load(Ordering::Acquire);
        if start % 2 != 0 {
            std::hint::spin_loop();
            continue;
        }
        let state = get(offset::STATE);
        if state == FRAME {
            pixels.resize(bytes, 0);
            unsafe { ptr::copy_nonoverlapping(base.add(HEADER_BYTES), pixels.as_mut_ptr(), bytes) };
        }
        fence(Ordering::Acquire);
        if seq.load(Ordering::Relaxed) == start {
            return Some(Snapshot {
                seq: start,
                state,
                width,
                height,
                heartbeat: heartbeat.load(Ordering::Acquire),
                device,
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section(width: u32, height: u32) -> Vec<u64> {
        vec![0u64; section_bytes(width, height).unwrap().div_ceil(8)]
    }

    fn device() -> Vec<u16> {
        r"\\.\DISPLAY1".encode_utf16().collect()
    }

    #[test]
    fn a_published_frame_reads_back_with_its_rows_and_device() {
        let mut memory = section(3, 2);
        let len = memory.len() * 8;
        let base = memory.as_mut_ptr().cast::<u8>();
        let writer = unsafe { Writer::new(base, 3, 2, &device()) }.unwrap();
        let mut pixels = Vec::new();
        let first = unsafe { read(base, len, &mut pixels) }.unwrap();
        assert_eq!((first.state, first.width, first.height), (WITHHELD, 3, 2));
        assert_eq!(first.device, r"\\.\DISPLAY1");
        assert!(pixels.is_empty());

        // Source rows carry 4 bytes of padding that must not be copied.
        let source: Vec<u8> = (0..2 * 16).map(|i| i as u8).collect();
        assert!(unsafe { writer.publish(source.as_ptr(), 16, 3, 2) });
        writer.heartbeat(1234);
        let frame = unsafe { read(base, len, &mut pixels) }.unwrap();
        assert_eq!(frame.state, FRAME);
        assert_eq!(frame.heartbeat, 1234);
        assert!(frame.seq > first.seq && frame.seq % 2 == 0);
        assert_eq!(&pixels[..12], &source[..12]);
        assert_eq!(&pixels[12..], &source[16..28]);
    }

    #[test]
    fn withholding_changes_the_sequence_once_and_hides_pixels() {
        let mut memory = section(2, 2);
        let len = memory.len() * 8;
        let base = memory.as_mut_ptr().cast::<u8>();
        let writer = unsafe { Writer::new(base, 2, 2, &device()) }.unwrap();
        let source = [7u8; 16];
        assert!(unsafe { writer.publish(source.as_ptr(), 8, 2, 2) });
        let mut pixels = Vec::new();
        let shown = unsafe { read(base, len, &mut pixels) }.unwrap();
        writer.withhold();
        let hidden = unsafe { read(base, len, &mut pixels) }.unwrap();
        assert_eq!(hidden.state, WITHHELD);
        assert_eq!(hidden.seq, shown.seq + 2);
        writer.withhold();
        assert_eq!(
            unsafe { read(base, len, &mut pixels) }.unwrap().seq,
            hidden.seq
        );
    }

    #[test]
    fn a_frame_of_another_size_is_withheld() {
        let mut memory = section(2, 2);
        let len = memory.len() * 8;
        let base = memory.as_mut_ptr().cast::<u8>();
        let writer = unsafe { Writer::new(base, 2, 2, &device()) }.unwrap();
        let source = [1u8; 64];
        assert!(unsafe { writer.publish(source.as_ptr(), 8, 2, 2) });
        assert!(!unsafe { writer.publish(source.as_ptr(), 16, 4, 2) });
        assert!(!unsafe { writer.publish(source.as_ptr(), 4, 2, 2) });
        let mut pixels = Vec::new();
        assert_eq!(
            unsafe { read(base, len, &mut pixels) }.unwrap().state,
            WITHHELD
        );
    }

    #[test]
    fn malformed_sections_are_rejected() {
        assert_eq!(section_bytes(0, 1), None);
        assert_eq!(section_bytes(MAX_SIDE + 1, 1), None);
        let mut memory = section(2, 2);
        let len = memory.len() * 8;
        let base = memory.as_mut_ptr().cast::<u8>();
        let mut pixels = Vec::new();
        // Not yet initialized.
        assert!(unsafe { read(base, len, &mut pixels) }.is_none());
        unsafe { Writer::new(base, 2, 2, &device()) }.unwrap();
        assert!(unsafe { read(base, len - 1, &mut pixels) }.is_none());
        assert!(unsafe { read(base, HEADER_BYTES - 8, &mut pixels) }.is_none());
        // A header claiming more pixels than the mapping holds.
        unsafe { ptr::write_volatile(base.add(offset::HEIGHT).cast::<u32>(), 3) };
        assert!(unsafe { read(base, len, &mut pixels) }.is_none());
        assert!(unsafe { Writer::new(base.wrapping_add(4), 2, 2, &device()) }.is_none());
    }

    #[test]
    fn an_odd_sequence_is_never_returned() {
        let mut memory = section(1, 1);
        let len = memory.len() * 8;
        let base = memory.as_mut_ptr().cast::<u8>();
        unsafe { Writer::new(base, 1, 1, &device()) }.unwrap();
        unsafe { ptr::write_volatile(base.add(offset::SEQ).cast::<i64>(), 5) };
        let mut pixels = Vec::new();
        assert!(unsafe { read(base, len, &mut pixels) }.is_none());
    }

    #[test]
    fn layout_constants_match_the_engine_reader() {
        let header = include_str!(
            "../../../../../addons/remote-desktop/vendor/sunshine/src/platform/windows/muster_secure_surface.h"
        );
        let expected = [
            format!(
                r#"section_name[] = L"{}";"#,
                SECTION_NAME.replace('\\', r"\\")
            ),
            format!("std::size_t header_bytes = {HEADER_BYTES};"),
            format!("std::uint32_t magic = {MAGIC:#X};"),
            format!("std::uint32_t version = {VERSION};"),
            format!("std::uint32_t frame_state = {FRAME};"),
            format!("std::uint32_t max_side = {MAX_SIDE};"),
            format!("std::size_t device_units = {DEVICE_UNITS};"),
            format!("std::size_t magic = {};", offset::MAGIC),
            format!("std::size_t version = {};", offset::VERSION),
            format!("std::size_t seq = {};", offset::SEQ),
            format!("std::size_t state = {};", offset::STATE),
            format!("std::size_t width = {};", offset::WIDTH),
            format!("std::size_t height = {};", offset::HEIGHT),
            format!("std::size_t pitch = {};", offset::PITCH),
            format!("std::size_t heartbeat = {};", offset::HEARTBEAT),
            format!("std::size_t device = {};", offset::DEVICE),
        ];
        for line in expected {
            assert!(
                header.contains(&line),
                "muster_secure_surface.h lacks `{line}`"
            );
        }
    }
}
