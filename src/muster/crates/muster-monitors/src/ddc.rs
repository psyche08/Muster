// Portions of this file are ported from Flowbar's
// Sources/Flowbar/Displays/DDC.swift under the MIT License; the copyright
// notice and license text are in docs/third-party/flowbar-MIT.txt. The reply
// checksum and the MCDP29xx chip address come from Muster's own DDC adapter
// of archived ADR 0222
// (`git show 1826043a:src/native/apple/MusterMacShim/Sources/LockedUse/Dimming.m`).

//! DDC/CI frames for VCP 0x10 (luminance), checked in Rust.
//!
//! The monitors helper moves bytes over `IOAVService` I2C and nothing else:
//! it sends [`get_request`] or [`set_request`] to [`Chip::address`] with data
//! address [`HOST_ADDRESS`], waits [`REPLY_DELAY`], reads [`READ_LEN`] bytes
//! and hands them to [`parse_reply`]. A reply counts only when it echoes the
//! requested code with no error and a valid checksum.
//!
//! A request is `<0x80 | length> <opcode> <payload…> <checksum>`; its
//! checksum XORs the display's write address (0x6E) and the host address
//! (0x51) with every byte before it, because the I2C layer sends the
//! addresses itself. A reply is `0x6E <0x80 | length> 0x02 <result> <code>
//! <type> <max-hi> <max-lo> <cur-hi> <cur-lo> <checksum>`, whose checksum
//! starts from the virtual host address 0x50.

use std::time::Duration;

/// VCP code 0x10, luminance.
pub const LUMINANCE: u8 = 0x10;
/// The host's address on the DDC/CI bus, and the I2C data address the helper
/// writes to and reads from.
pub const HOST_ADDRESS: u8 = 0x51;
/// The spec asks for at least 40 ms between a request and reading its reply.
pub const REPLY_DELAY: Duration = Duration::from_millis(50);
/// Bytes the helper reads for a reply: room for the 11-byte feature reply
/// wherever the transport starts it.
pub const READ_LEN: usize = 12;

/// The display's write address, 0x37 shifted left; folded into a request's
/// checksum.
const DISPLAY_WRITE: u8 = 0x6E;
/// The virtual host address a reply's checksum starts from.
const REPLY_SEED: u8 = 0x50;
const GET_VCP: u8 = 0x01;
const VCP_REPLY: u8 = 0x02;
const SET_VCP: u8 = 0x03;
/// The length byte of a VCP feature reply: 8 bytes after it, flagged 0x80.
const REPLY_LENGTH: u8 = 0x88;
/// The reply body from the opcode to the current value.
const REPLY_BODY: usize = 8;

/// The I2C chip a display's DDC/CI answers on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Chip {
    /// The standard DDC/CI address, 0x37.
    Display,
    /// 0xB7: displays behind an MCDP29xx DisplayPort-to-HDMI bridge.
    Mcdp29xx,
}

impl Chip {
    /// The chip address passed to the I2C call.
    pub fn address(self) -> u8 {
        match self {
            Chip::Display => 0x37,
            Chip::Mcdp29xx => 0xB7,
        }
    }

    /// The chip for an AV service whose parent registry entry reports this
    /// `EPICProviderClass` (or none).
    pub fn for_provider(epic_provider_class: Option<&str>) -> Chip {
        match epic_provider_class {
            Some("AppleDCPMCDP29XX") => Chip::Mcdp29xx,
            _ => Chip::Display,
        }
    }
}

/// A VCP feature's current and maximum raw values.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Reading {
    pub current: u16,
    pub maximum: u16,
}

impl Reading {
    /// The current value as a fraction of the maximum.
    pub fn level(self) -> f32 {
        if self.maximum == 0 {
            return 0.0;
        }
        f32::from(self.current.min(self.maximum)) / f32::from(self.maximum)
    }
}

/// The raw value for `level` on a display whose maximum is `maximum`,
/// rounded to the nearest step. Verification compares raw values exactly.
pub fn raw_for(level: f32, maximum: u16) -> u16 {
    if !level.is_finite() {
        return 0;
    }
    let raw = (level.clamp(0.0, 1.0) * f32::from(maximum)).round();
    // Bounded by `maximum`, so the cast cannot truncate.
    (raw as u16).min(maximum)
}

/// Why a reply was not accepted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReplyError {
    /// No feature reply frame in the buffer.
    NoReply,
    /// A frame whose checksum does not match.
    BadChecksum,
    /// A valid frame for another VCP code.
    WrongCode,
    /// The display says the code is not supported.
    Unsupported,
    /// A maximum of zero, or a current value above the maximum.
    OutOfRange,
}

/// Get VCP Feature for `code`.
pub fn get_request(code: u8) -> [u8; 4] {
    let mut frame = [0x82, GET_VCP, code, 0];
    frame[3] = request_checksum(&frame[..3]);
    frame
}

/// Set VCP Feature `code` to `value`. Displays do not acknowledge it; read
/// the value back to verify.
pub fn set_request(code: u8, value: u16) -> [u8; 6] {
    let [high, low] = value.to_be_bytes();
    let mut frame = [0x84, SET_VCP, code, high, low, 0];
    frame[5] = request_checksum(&frame[..5]);
    frame
}

fn request_checksum(bytes: &[u8]) -> u8 {
    bytes
        .iter()
        .fold(DISPLAY_WRITE ^ HOST_ADDRESS, |check, byte| check ^ byte)
}

/// Finds the feature reply for `code` in a raw read.
///
/// Whether the transport's buffer starts at the source address, the length
/// byte or the opcode varies with the display and the macOS release, so the
/// opcode is located rather than assumed at a fixed index. Any bytes the
/// buffer has before the opcode must be the reply's own (`0x6E 0x88`), and
/// the checksum is always computed over the full reply.
pub fn parse_reply(buffer: &[u8], code: u8) -> Result<Reading, ReplyError> {
    let mut error = ReplyError::NoReply;
    let last_start = buffer.len().saturating_sub(REPLY_BODY + 1);
    for start in 0..=last_start {
        let Some(body) = buffer.get(start..start + REPLY_BODY) else {
            break;
        };
        let Some(&checksum) = buffer.get(start + REPLY_BODY) else {
            break;
        };
        if body[0] != VCP_REPLY {
            continue;
        }
        if start >= 1 && buffer[start - 1] != REPLY_LENGTH {
            continue;
        }
        if start >= 2 && buffer[start - 2] != DISPLAY_WRITE {
            continue;
        }
        let expected = body
            .iter()
            .fold(REPLY_SEED ^ DISPLAY_WRITE ^ REPLY_LENGTH, |check, byte| {
                check ^ byte
            });
        if checksum != expected {
            error = ReplyError::BadChecksum;
            continue;
        }
        if body[1] != 0 {
            return Err(ReplyError::Unsupported);
        }
        if body[2] != code {
            error = ReplyError::WrongCode;
            continue;
        }
        let maximum = u16::from_be_bytes([body[4], body[5]]);
        let current = u16::from_be_bytes([body[6], body[7]]);
        if maximum == 0 || current > maximum {
            return Err(ReplyError::OutOfRange);
        }
        return Ok(Reading { current, maximum });
    }
    Err(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `0x6E 0x88 0x02 0x00 0x10 0x00 0x00 0x64 0x00 0x32 0xF2`: luminance
    /// 50 of 100, checksum 0x50 ^ every byte before it.
    const REPLY: [u8; 11] = [
        0x6E, 0x88, 0x02, 0x00, 0x10, 0x00, 0x00, 0x64, 0x00, 0x32, 0xF2,
    ];

    #[test]
    fn requests_carry_the_address_folded_checksum() {
        // The well-known luminance packets, after the 0x6E 0x51 the I2C
        // layer sends: get is 82 01 10 AC, set to 50 is 84 03 10 00 32 9A.
        assert_eq!(get_request(LUMINANCE), [0x82, 0x01, 0x10, 0xAC]);
        assert_eq!(
            set_request(LUMINANCE, 50),
            [0x84, 0x03, 0x10, 0x00, 0x32, 0x9A]
        );
        let frame = set_request(LUMINANCE, 0x1234);
        assert_eq!(&frame[3..5], &[0x12, 0x34]);
        let fold = frame[..5]
            .iter()
            .fold(0x6E ^ 0x51, |check: u8, byte| check ^ byte);
        assert_eq!(frame[5], fold);
    }

    #[test]
    fn reply_is_found_wherever_the_buffer_starts() {
        let reading = Reading {
            current: 50,
            maximum: 100,
        };
        let expected = Ok(reading);
        // From the source address, as archived ADR 0222's adapter read it.
        let mut buffer = [0u8; READ_LEN];
        buffer[..11].copy_from_slice(&REPLY);
        assert_eq!(parse_reply(&buffer, LUMINANCE), expected);
        // From the length byte, and from the opcode (Flowbar's two others).
        assert_eq!(parse_reply(&REPLY[1..], LUMINANCE), expected);
        assert_eq!(parse_reply(&REPLY[2..], LUMINANCE), expected);
        // One stray byte before the source address.
        let mut shifted = vec![0xFF];
        shifted.extend_from_slice(&REPLY);
        assert_eq!(parse_reply(&shifted, LUMINANCE), expected);
        assert_eq!(reading.level(), 0.5);
    }

    #[test]
    fn reply_needs_checksum_code_and_result() {
        let mut bad = REPLY;
        bad[10] ^= 0x01;
        assert_eq!(parse_reply(&bad, LUMINANCE), Err(ReplyError::BadChecksum));
        // A valid frame for contrast (0x12) is not a luminance reading.
        let mut other = REPLY;
        other[4] = 0x12;
        other[10] ^= 0x10 ^ 0x12;
        assert_eq!(parse_reply(&other, LUMINANCE), Err(ReplyError::WrongCode));
        let mut unsupported = REPLY;
        unsupported[3] = 0x01;
        unsupported[10] ^= 0x01;
        assert_eq!(
            parse_reply(&unsupported, LUMINANCE),
            Err(ReplyError::Unsupported)
        );
        let mut above = REPLY;
        above[9] = 0x65; // current 101 of 100
        above[10] ^= 0x32 ^ 0x65;
        assert_eq!(parse_reply(&above, LUMINANCE), Err(ReplyError::OutOfRange));
        // Wrong bytes before the opcode: not this reply's frame.
        let mut framing = REPLY;
        framing[1] = 0x84;
        assert_eq!(parse_reply(&framing, LUMINANCE), Err(ReplyError::NoReply));
        assert_eq!(parse_reply(&[], LUMINANCE), Err(ReplyError::NoReply));
        assert_eq!(
            parse_reply(&[0; READ_LEN], LUMINANCE),
            Err(ReplyError::NoReply)
        );
        assert_eq!(
            parse_reply(&REPLY[..10], LUMINANCE),
            Err(ReplyError::NoReply)
        );
    }

    #[test]
    fn chip_follows_the_bridge() {
        assert_eq!(Chip::for_provider(None).address(), 0x37);
        assert_eq!(Chip::for_provider(Some("AppleDCPDPTX")).address(), 0x37);
        assert_eq!(Chip::for_provider(Some("AppleDCPMCDP29XX")), Chip::Mcdp29xx);
        assert_eq!(Chip::Mcdp29xx.address(), 0xB7);
    }

    #[test]
    fn raw_values_round_and_clamp() {
        assert_eq!(raw_for(0.5, 100), 50);
        assert_eq!(raw_for(0.556, 100), 56);
        assert_eq!(raw_for(0.554, 100), 55);
        assert_eq!(raw_for(1.0, 65535), 65535);
        assert_eq!(raw_for(1.5, 100), 100);
        assert_eq!(raw_for(-1.0, 100), 0);
        assert_eq!(raw_for(f32::NAN, 100), 0);
        let reading = Reading {
            current: 70,
            maximum: 100,
        };
        assert_eq!(raw_for(reading.level(), reading.maximum), 70);
    }
}
