// The frame reassembly follows Flowbar `Sources/Flowbar/Universal/
// DeskWire.swift` (`DeskFramer`), and the tests port parts of
// `Tests/FlowbarTests/UniversalControlTests.swift`, MIT License, Copyright
// (c) 2026 Sheng. The full MIT notice is in docs/third-party/flowbar-MIT.txt.

//! The `desk.v1` wire (ADR 0428; desk-and-displays §4.2, §4.3): framing,
//! frame bounds and the conversion between `muster_proto::desk::v1` and this
//! crate's types.
//!
//! **Framing.** Each frame is a `u32` big-endian length and a prost `Frame`.
//! A stream's first frame is its `Hello`, which names the stream's role; the
//! role sets the length limit of every later frame: control frames
//! ≤ 64 KiB, input frames ≤ 32 KiB (≤ 64 events, each ≤ 512 B encoded,
//! R28 item 11), clip frames one chunk of ≤ 1 MiB. [`Framer`] reassembles
//! frames from fragments and splits coalesced ones, with memory bounded by
//! the limit. A length over the limit is a protocol error after which the
//! stream cannot be resynchronized, so the stream closes.
//!
//! **Protocol errors** are malformed or over-limit frames and frames on the
//! wrong stream ([`WireError::is_protocol_error`]); eight on one link close
//! it ([`ProtocolErrors`]).
//!
//! **Forward compatibility.** A `Frame` whose variant this version does not
//! know, or that has none, is ignored and reported once per stream; it is
//! never a protocol error. A stream whose `Hello` names an unknown role is
//! reset without counting one ([`WireError::UnknownRole`]). An input event of
//! an unknown kind is ignored ([`EventError::UnknownBody`]); an unknown
//! reason code is dropped; unknown feature bits are kept and never acted on.
//!
//! **Documents.** A `DeskDoc` outside the bounds of [`DeskDoc::check_bounds`]
//! (stamps, at most 64 tiles, 64 applied tiles and 16 Macs, valid applied
//! tiles), with a field of the wrong length or with a missing rectangle, is
//! a protocol error and is dropped whole. Layout validation (overlap, sizes)
//! is the replica's, so that a stop in the run register is never held back
//! by a layout that cannot be adopted yet (ADR 0425).
//!
//! Nothing here panics on any input, and nothing allocates more than one
//! frame's worth beyond what the caller hands in.

use std::fmt;

use muster_core::DeviceId;
use muster_proto::Message;
use muster_proto::desk::v1 as proto;
use proto::frame::F;

use crate::admission::{Answer, Availability, Ended, Enter, Occupancy, Reason, SeatStatus};
use crate::doc::{
    AppliedTile, DeskDoc, DocError, Inventory, InventoryPanel, MAX_APPLIED, MAX_INVENTORY_PANELS,
    MAX_TILES, Stamp, StampError, Tile,
};
use crate::event::{
    Button, Delta, DeskBody, DeskEvent, DeskPoint, Epoch, KeyCode, KeyboardType, LayoutClass,
    Locks, Modifiers, MomentumPhase, ScrollPhase, SourceTime,
};
use crate::geometry::Rect;
use crate::keymap::macos;
use crate::run::{Run, RunReason};
use crate::validate::MAX_MESSAGE_BYTES;

/// `Hello.version` of this protocol.
pub const VERSION: u32 = 1;
/// The largest control frame, the first frame of every stream included.
pub const MAX_CONTROL_FRAME: usize = 64 * 1024;
/// The largest input frame (one `InputBatch`).
pub const MAX_INPUT_FRAME: usize = 32 * 1024;
/// Events per `InputBatch`.
pub const MAX_INPUT_EVENTS: usize = 64;
/// The largest encoded event (R28 item 11); the target engine drops larger
/// ones and counts them.
pub const MAX_EVENT_BYTES: usize = MAX_MESSAGE_BYTES;
/// The largest clipboard chunk.
pub const MAX_CLIP_CHUNK: usize = 1024 * 1024;
/// The largest clip frame: one chunk and its few bytes of message framing.
pub const MAX_CLIP_FRAME: usize = MAX_CLIP_CHUNK + 64;
/// Protocol errors on one link that close it.
pub const MAX_PROTOCOL_ERRORS: u32 = 8;

const LENGTH_BYTES: usize = 4;

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Why bytes or a frame were refused. Diagnostic, never display text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WireError {
    /// A frame length over the stream's limit. The stream cannot continue.
    TooLarge {
        len: usize,
        limit: usize,
    },
    /// An empty frame was to be sent; this side never sends one.
    EmptyFrame,
    /// The stream already failed and is closed.
    Closed,
    /// The bytes are not a protobuf `Frame`.
    Malformed,
    /// A frame this stream does not carry: input or clip frames on control,
    /// anything but input on an input stream, a second `Hello`.
    WrongStream,
    /// The first frame of a stream is not a `Hello`.
    NoHello,
    /// The stream's `Hello` names a role this version does not know: reset
    /// the stream without counting a protocol error.
    UnknownRole(i32),
    /// A required message field is absent.
    Missing(&'static str),
    /// A bytes field has the wrong length.
    Length {
        field: &'static str,
        len: usize,
    },
    /// A number is NaN or infinite.
    NonFinite(&'static str),
    /// More events in one batch than [`MAX_INPUT_EVENTS`].
    TooManyEvents(usize),
    Stamp(StampError),
    /// The document or inventory is outside its bounds.
    Doc(DocError),
}

impl WireError {
    /// Whether this counts toward the [`MAX_PROTOCOL_ERRORS`] that close a
    /// link (§4.2). An unknown role does not, and neither does reading from
    /// a stream that already failed (its error was counted).
    pub fn is_protocol_error(&self) -> bool {
        !matches!(
            self,
            WireError::UnknownRole(_) | WireError::Closed | WireError::EmptyFrame
        )
    }
}

impl From<StampError> for WireError {
    fn from(error: StampError) -> WireError {
        WireError::Stamp(error)
    }
}

impl From<DocError> for WireError {
    fn from(error: DocError) -> WireError {
        WireError::Doc(error)
    }
}

impl fmt::Display for WireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WireError::TooLarge { len, limit } => {
                write!(f, "frame of {len} bytes exceeds {limit}")
            }
            WireError::EmptyFrame => f.write_str("empty frame"),
            WireError::Closed => f.write_str("stream closed after an error"),
            WireError::Malformed => f.write_str("malformed frame"),
            WireError::WrongStream => f.write_str("frame on the wrong stream"),
            WireError::NoHello => f.write_str("stream does not start with Hello"),
            WireError::UnknownRole(role) => write!(f, "unknown stream role {role}"),
            WireError::Missing(field) => write!(f, "{field} is missing"),
            WireError::Length { field, len } => write!(f, "{field} has {len} bytes"),
            WireError::NonFinite(field) => write!(f, "{field} is not finite"),
            WireError::TooManyEvents(n) => {
                write!(f, "{n} events in a batch, more than {MAX_INPUT_EVENTS}")
            }
            WireError::Stamp(error) => write!(f, "{error}"),
            WireError::Doc(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for WireError {}

/// Protocol errors seen on one link.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProtocolErrors(u32);

impl ProtocolErrors {
    /// Records `error` if it is a protocol error. True once the link has
    /// seen [`MAX_PROTOCOL_ERRORS`]: close it and log the peer's short id.
    pub fn record(&mut self, error: &WireError) -> bool {
        if error.is_protocol_error() {
            self.0 = self.0.saturating_add(1);
        }
        self.0 >= MAX_PROTOCOL_ERRORS
    }

    pub fn count(&self) -> u32 {
        self.0
    }
}

// ---------------------------------------------------------------------------
// Streams and features
// ---------------------------------------------------------------------------

/// What a stream carries, from its `Hello` (§4.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StreamRole {
    /// Everything but input and clipboard bytes; one per link.
    Control,
    /// `InputBatch` only; one per link.
    Input,
    /// One clipboard transfer.
    Clip,
}

impl StreamRole {
    pub fn from_wire(role: i32) -> Option<StreamRole> {
        match proto::Role::try_from(role).ok()? {
            proto::Role::Control => Some(StreamRole::Control),
            proto::Role::Input => Some(StreamRole::Input),
            proto::Role::Clip => Some(StreamRole::Clip),
            proto::Role::Unknown => None,
        }
    }

    pub fn to_wire(self) -> proto::Role {
        match self {
            StreamRole::Control => proto::Role::Control,
            StreamRole::Input => proto::Role::Input,
            StreamRole::Clip => proto::Role::Clip,
        }
    }

    /// The length limit of every frame after the `Hello`.
    pub fn frame_limit(self) -> usize {
        match self {
            StreamRole::Control => MAX_CONTROL_FRAME,
            StreamRole::Input => MAX_INPUT_FRAME,
            StreamRole::Clip => MAX_CLIP_FRAME,
        }
    }

    /// Whether this stream carries `frame` after its `Hello`.
    pub fn carries(self, frame: &F) -> bool {
        match frame {
            F::Hello(_) => false,
            F::Input(_) => self == StreamRole::Input,
            F::ClipHeader(_) | F::ClipChunk(_) => self == StreamRole::Clip,
            F::Heartbeat(_)
            | F::Inventory(_)
            | F::Doc(_)
            | F::Status(_)
            | F::Enter(_)
            | F::Admit(_)
            | F::Refuse(_)
            | F::ReleaseAll(_)
            | F::Leave(_)
            | F::Revoke(_)
            | F::Lock(_)
            | F::Invite(_) => self == StreamRole::Control,
        }
    }
}

/// `Hello.features` (§4.1). A side never sends what the peer did not
/// declare: no `LockRequest` without [`Features::LOCK`], no clip stream
/// without [`Features::CLIP`], motion on the input stream without
/// [`Features::MOTION_DATAGRAM`]. Unknown bits are kept and never acted on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Features(u64);

impl Features {
    pub const NONE: Features = Features(0);
    /// Lock together (slice S10).
    pub const LOCK: Features = Features(1);
    /// Clipboard sharing (slice S11).
    pub const CLIP: Features = Features(2);
    /// The motion datagram (slice S21).
    pub const MOTION_DATAGRAM: Features = Features(4);

    pub fn from_bits(bits: u64) -> Features {
        Features(bits)
    }

    pub fn bits(self) -> u64 {
        self.0
    }

    /// Whether every bit of `feature` is declared.
    pub fn has(self, feature: Features) -> bool {
        feature.0 != 0 && self.0 & feature.0 == feature.0
    }

    #[must_use]
    pub fn with(self, feature: Features) -> Features {
        Features(self.0 | feature.0)
    }
}

// ---------------------------------------------------------------------------
// Framing
// ---------------------------------------------------------------------------

/// Reassembles length-prefixed frames from a byte stream (Flowbar
/// `DeskFramer`): fragments wait for the rest, coalesced frames are split.
/// A length over the limit fails the framer for good, because the stream
/// cannot be resynchronized. A zero length is an empty `Frame`, which
/// [`decode`] ignores (§4.2), not an error as in Flowbar.
#[derive(Clone, Debug, Default)]
pub struct Framer {
    limit: usize,
    buf: Vec<u8>,
    start: usize,
    failed: bool,
}

impl Framer {
    pub fn new(limit: usize) -> Framer {
        Framer {
            limit,
            ..Framer::default()
        }
    }

    pub fn limit(&self) -> usize {
        self.limit
    }

    /// The limit for the frames not read yet.
    pub fn set_limit(&mut self, limit: usize) {
        self.limit = limit;
    }

    /// Bytes held: at most one partial frame plus the last push.
    pub fn buffered(&self) -> usize {
        self.buf.len() - self.start
    }

    pub fn failed(&self) -> bool {
        self.failed
    }

    /// Appends received bytes. Read every complete frame with
    /// [`Framer::next_frame`] before the next push, which keeps the buffer
    /// within one frame and one push.
    pub fn push(&mut self, bytes: &[u8]) -> Result<(), WireError> {
        if self.failed {
            return Err(WireError::Closed);
        }
        if self.start > 0 {
            self.buf.drain(..self.start);
            self.start = 0;
        }
        self.buf.extend_from_slice(bytes);
        Ok(())
    }

    /// The next complete frame's payload, if one has arrived.
    pub fn next_frame(&mut self) -> Result<Option<Vec<u8>>, WireError> {
        if self.failed {
            return Err(WireError::Closed);
        }
        let pending = &self.buf[self.start..];
        let Some(header) = pending.first_chunk::<LENGTH_BYTES>() else {
            return Ok(None);
        };
        let len = u32::from_be_bytes(*header) as usize;
        if len > self.limit {
            self.failed = true;
            self.buf = Vec::new();
            self.start = 0;
            return Err(WireError::TooLarge {
                len,
                limit: self.limit,
            });
        }
        let Some(payload) = pending.get(LENGTH_BYTES..LENGTH_BYTES + len) else {
            return Ok(None);
        };
        let payload = payload.to_vec();
        self.start += LENGTH_BYTES + len;
        if self.start == self.buf.len() {
            self.buf.clear();
            self.start = 0;
        }
        Ok(Some(payload))
    }

    /// Pushes `bytes` and returns every complete frame (Flowbar `append`).
    pub fn feed(&mut self, bytes: &[u8]) -> Result<Vec<Vec<u8>>, WireError> {
        self.push(bytes)?;
        let mut frames = Vec::new();
        while let Some(frame) = self.next_frame()? {
            frames.push(frame);
        }
        Ok(frames)
    }
}

/// Prefixes `payload` with its length (Flowbar `DeskFramer.frame`): never
/// empty and never over `limit`.
pub fn frame_bytes(payload: &[u8], limit: usize) -> Result<Vec<u8>, WireError> {
    if payload.is_empty() {
        return Err(WireError::EmptyFrame);
    }
    if payload.len() > limit {
        return Err(WireError::TooLarge {
            len: payload.len(),
            limit,
        });
    }
    let len = u32::try_from(payload.len()).map_err(|_| WireError::TooLarge {
        len: payload.len(),
        limit,
    })?;
    let mut out = Vec::with_capacity(LENGTH_BYTES + payload.len());
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(payload);
    Ok(out)
}

/// Encodes one frame for a stream of `role`, with its length prefix. Refuses
/// an empty frame, a frame that stream does not carry (a `Hello` is the
/// first frame of any stream) and a frame over the stream's limit.
pub fn encode(frame: &proto::Frame, role: StreamRole) -> Result<Vec<u8>, WireError> {
    let Some(f) = &frame.f else {
        return Err(WireError::EmptyFrame);
    };
    let limit = match f {
        F::Hello(_) => MAX_CONTROL_FRAME,
        f if role.carries(f) => role.frame_limit(),
        _ => return Err(WireError::WrongStream),
    };
    let len = frame.encoded_len();
    let prefix = u32::try_from(len)
        .ok()
        .filter(|_| len <= limit)
        .ok_or(WireError::TooLarge { len, limit })?;
    let mut out = Vec::with_capacity(LENGTH_BYTES + len);
    out.extend_from_slice(&prefix.to_be_bytes());
    frame
        .encode(&mut out)
        .map_err(|_| WireError::TooLarge { len, limit })?;
    Ok(out)
}

/// Decodes one frame's payload. `None` is a frame this version cannot use,
/// an unknown variant or none at all: ignore it.
pub fn decode(payload: &[u8]) -> Result<Option<F>, WireError> {
    proto::Frame::decode(payload)
        .map(|frame| frame.f)
        .map_err(|_| WireError::Malformed)
}

/// What one stream delivered.
#[derive(Clone, Debug, PartialEq)]
pub enum Incoming {
    /// The stream's first frame.
    Hello(Hello),
    /// A frame the control or clip stream carries.
    Frame(F),
    /// The input stream's `InputBatch`, converted, with each event's size
    /// as received.
    Input(Batch),
    /// A frame of an unknown variant, or empty: ignored. `first` is true
    /// once per stream, for the one log line.
    Ignored { first: bool },
}

/// Reads one stream: its `Hello` first, then the frames its role carries,
/// each within the role's limit.
#[derive(Clone, Debug)]
pub struct Reader {
    framer: Framer,
    role: Option<StreamRole>,
    closed: bool,
    ignored: u64,
}

impl Default for Reader {
    fn default() -> Reader {
        Reader::new()
    }
}

impl Reader {
    pub fn new() -> Reader {
        Reader {
            framer: Framer::new(MAX_CONTROL_FRAME),
            role: None,
            closed: false,
            ignored: 0,
        }
    }

    /// The role from the stream's `Hello`, once it arrived.
    pub fn role(&self) -> Option<StreamRole> {
        self.role
    }

    /// The stream failed (an over-limit length, or a first frame that is
    /// not a usable `Hello`) and must be closed.
    pub fn closed(&self) -> bool {
        self.closed
    }

    /// Frames ignored as unknown or empty.
    pub fn ignored(&self) -> u64 {
        self.ignored
    }

    pub fn push(&mut self, bytes: &[u8]) -> Result<(), WireError> {
        if self.closed {
            return Err(WireError::Closed);
        }
        self.framer.push(bytes)
    }

    /// The next frame, if a complete one has arrived. After an error,
    /// [`Reader::closed`] says whether the stream can go on;
    /// [`ProtocolErrors::record`] counts it.
    pub fn read(&mut self) -> Result<Option<Incoming>, WireError> {
        if self.closed {
            return Err(WireError::Closed);
        }
        let payload = match self.framer.next_frame() {
            Ok(Some(payload)) => payload,
            Ok(None) => return Ok(None),
            Err(error) => {
                self.closed = true;
                return Err(error);
            }
        };
        let frame = decode(&payload);
        let Some(role) = self.role else {
            let hello = match frame {
                Ok(Some(F::Hello(hello))) => hello_from_wire(&hello),
                Ok(_) => Err(WireError::NoHello),
                Err(error) => Err(error),
            };
            return match hello {
                Ok(hello) => {
                    self.role = Some(hello.role);
                    self.framer.set_limit(hello.role.frame_limit());
                    Ok(Some(Incoming::Hello(hello)))
                }
                Err(error) => {
                    self.closed = true;
                    Err(error)
                }
            };
        };
        match frame? {
            None => {
                self.ignored = self.ignored.saturating_add(1);
                Ok(Some(Incoming::Ignored {
                    first: self.ignored == 1,
                }))
            }
            Some(F::Input(batch)) if role == StreamRole::Input => {
                let sizes = received_event_sizes(&payload);
                batch_from_wire(&batch, &sizes).map(|batch| Some(Incoming::Input(batch)))
            }
            Some(f) if role.carries(&f) => Ok(Some(Incoming::Frame(f))),
            Some(_) => Err(WireError::WrongStream),
        }
    }
}

// ---------------------------------------------------------------------------
// Hello
// ---------------------------------------------------------------------------

/// A stream's `Hello`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hello {
    pub version: u32,
    pub role: StreamRole,
    /// Random per link; binds input and clip streams to their control
    /// stream, and a new one from the same peer replaces its slot.
    pub link_nonce: u64,
    pub inventory_rev: u64,
    pub layout: Stamp,
    pub run: Stamp,
    pub features: Features,
}

pub fn hello_to_wire(hello: &Hello) -> proto::Hello {
    proto::Hello {
        version: hello.version,
        role: hello.role.to_wire() as i32,
        link_nonce: hello.link_nonce,
        inventory_rev: hello.inventory_rev,
        layout: Some(layout_stamp_to_wire(&hello.layout)),
        run: Some(run_stamp_to_wire(&hello.run)),
        features: hello.features.bits(),
    }
}

/// A received `Hello`; stamps out of bounds are protocol errors, an unknown
/// role is not.
pub fn hello_from_wire(hello: &proto::Hello) -> Result<Hello, WireError> {
    let role = StreamRole::from_wire(hello.role).ok_or(WireError::UnknownRole(hello.role))?;
    Ok(Hello {
        version: hello.version,
        role,
        link_nonce: hello.link_nonce,
        inventory_rev: hello.inventory_rev,
        layout: layout_stamp_from_wire(hello.layout.as_ref())?,
        run: run_stamp_from_wire(hello.run.as_ref())?,
        features: Features::from_bits(hello.features),
    })
}

// ---------------------------------------------------------------------------
// Codes
// ---------------------------------------------------------------------------

pub fn reason_to_wire(reason: Reason) -> i32 {
    reason.code() as i32
}

/// The reason for a wire code; `None` for a code this version does not know.
pub fn reason_from_wire(code: i32) -> Option<Reason> {
    u32::try_from(code).ok().and_then(Reason::from_code)
}

fn availability_to_wire(availability: Availability) -> proto::Availability {
    match availability {
        Availability::Available => proto::Availability::Available,
        Availability::PointerOnly => proto::Availability::PointerOnly,
        Availability::Unavailable => proto::Availability::Unavailable,
    }
}

/// An unknown or unset availability is unavailable.
fn availability_from_wire(code: i32) -> Availability {
    match proto::Availability::try_from(code) {
        Ok(proto::Availability::Available) => Availability::Available,
        Ok(proto::Availability::PointerOnly) => Availability::PointerOnly,
        _ => Availability::Unavailable,
    }
}

fn occupancy_to_wire(occupancy: Occupancy) -> proto::Occupancy {
    match occupancy {
        Occupancy::Free => proto::Occupancy::Free,
        Occupancy::LocalActive => proto::Occupancy::LocalActive,
        Occupancy::Remote => proto::Occupancy::Remote,
    }
}

/// An unknown occupancy reads as occupied: `Status` is advisory, and the
/// target's answer to `Enter` decides.
fn occupancy_from_wire(code: i32) -> Occupancy {
    match proto::Occupancy::try_from(code) {
        Ok(proto::Occupancy::Free) => Occupancy::Free,
        Ok(proto::Occupancy::LocalActive) => Occupancy::LocalActive,
        _ => Occupancy::Remote,
    }
}

fn run_reason_to_wire(reason: RunReason) -> i32 {
    match reason {
        RunReason::None => reason_to_wire(Reason::None),
        RunReason::Chord => reason_to_wire(Reason::Chord),
        RunReason::Other(code) => code as i32,
    }
}

fn run_reason_from_wire(code: i32) -> RunReason {
    match reason_from_wire(code) {
        Some(Reason::None) => RunReason::None,
        Some(Reason::Chord) => RunReason::Chord,
        _ => RunReason::Other(code as u32),
    }
}

// ---------------------------------------------------------------------------
// Values
// ---------------------------------------------------------------------------

fn rect_to_wire(rect: &Rect) -> proto::Rect {
    proto::Rect {
        x: rect.x,
        y: rect.y,
        w: rect.width,
        h: rect.height,
    }
}

fn rect_from_wire(rect: Option<&proto::Rect>, field: &'static str) -> Result<Rect, WireError> {
    rect.map(|r| Rect::new(r.x, r.y, r.w, r.h))
        .ok_or(WireError::Missing(field))
}

fn point_to_wire(point: DeskPoint) -> proto::Point {
    proto::Point {
        x: point.x,
        y: point.y,
    }
}

fn point_from_wire(
    point: Option<&proto::Point>,
    field: &'static str,
) -> Result<DeskPoint, WireError> {
    point
        .map(|p| DeskPoint { x: p.x, y: p.y })
        .ok_or(WireError::Missing(field))
}

fn device_from_wire(bytes: &[u8], field: &'static str) -> Result<DeviceId, WireError> {
    bytes
        .try_into()
        .map(DeviceId)
        .map_err(|_| WireError::Length {
            field,
            len: bytes.len(),
        })
}

pub fn epoch_to_wire(epoch: Epoch) -> Vec<u8> {
    epoch.0.to_vec()
}

/// A run epoch: exactly 16 bytes.
pub fn epoch_from_wire(bytes: &[u8]) -> Result<Epoch, WireError> {
    bytes.try_into().map(Epoch).map_err(|_| WireError::Length {
        field: "epoch",
        len: bytes.len(),
    })
}

pub fn layout_stamp_to_wire(stamp: &Stamp) -> proto::LayoutStamp {
    proto::LayoutStamp {
        lamport: stamp.lamport,
        author: stamp.author.0.to_vec(),
    }
}

pub fn run_stamp_to_wire(stamp: &Stamp) -> proto::RunStamp {
    proto::RunStamp {
        lamport: stamp.lamport,
        author: stamp.author.0.to_vec(),
    }
}

/// A received layout stamp; an absent one is the stamp nobody wrote.
pub fn layout_stamp_from_wire(stamp: Option<&proto::LayoutStamp>) -> Result<Stamp, StampError> {
    stamp.map_or(Ok(Stamp::ZERO), |s| Stamp::from_wire(s.lamport, &s.author))
}

/// A received run stamp; an absent one is the stamp nobody wrote.
pub fn run_stamp_from_wire(stamp: Option<&proto::RunStamp>) -> Result<Stamp, StampError> {
    stamp.map_or(Ok(Stamp::ZERO), |s| Stamp::from_wire(s.lamport, &s.author))
}

// ---------------------------------------------------------------------------
// Documents and inventories
// ---------------------------------------------------------------------------

pub fn run_to_wire(run: &Run) -> proto::Run {
    proto::Run {
        stamp: Some(run_stamp_to_wire(&run.stamp)),
        active: run.active,
        epoch: epoch_to_wire(run.epoch),
        reason: run_reason_to_wire(run.reason),
    }
}

/// A received run value; an absent one is the value nobody wrote.
pub fn run_from_wire(run: Option<&proto::Run>) -> Result<Run, WireError> {
    let Some(run) = run else {
        return Ok(Run::INITIAL);
    };
    Ok(Run {
        stamp: run_stamp_from_wire(run.stamp.as_ref())?,
        active: run.active,
        epoch: epoch_from_wire(&run.epoch)?,
        reason: run_reason_from_wire(run.reason),
    })
}

pub fn doc_to_wire(doc: &DeskDoc) -> proto::DeskDoc {
    proto::DeskDoc {
        layout: Some(layout_stamp_to_wire(&doc.layout)),
        tiles: doc
            .tiles
            .iter()
            .map(|t| proto::Tile {
                device: t.device.0.to_vec(),
                uuid: t.uuid.clone(),
                frame: Some(rect_to_wire(&t.frame)),
            })
            .collect(),
        run: Some(run_to_wire(&doc.run)),
        applied: doc
            .applied
            .iter()
            .map(|t| proto::AppliedTile {
                device: t.device.0.to_vec(),
                uuid: t.uuid.clone(),
                frame: Some(rect_to_wire(&t.frame)),
                local: Some(rect_to_wire(&t.local)),
            })
            .collect(),
    }
}

/// A received document, within [`DeskDoc::check_bounds`]. Anything else is
/// a protocol error and the frame is dropped whole.
pub fn doc_from_wire(doc: &proto::DeskDoc) -> Result<DeskDoc, WireError> {
    if doc.tiles.len() > MAX_TILES {
        return Err(DocError::TooManyTiles(doc.tiles.len()).into());
    }
    if doc.applied.len() > MAX_APPLIED {
        return Err(DocError::TooManyApplied(doc.applied.len()).into());
    }
    let tiles = doc
        .tiles
        .iter()
        .map(|t| {
            Ok(Tile {
                device: device_from_wire(&t.device, "tile.device")?,
                uuid: t.uuid.clone(),
                frame: rect_from_wire(t.frame.as_ref(), "tile.frame")?,
            })
        })
        .collect::<Result<Vec<_>, WireError>>()?;
    let applied = doc
        .applied
        .iter()
        .map(|t| {
            Ok(AppliedTile {
                device: device_from_wire(&t.device, "applied.device")?,
                uuid: t.uuid.clone(),
                frame: rect_from_wire(t.frame.as_ref(), "applied.frame")?,
                local: rect_from_wire(t.local.as_ref(), "applied.local")?,
            })
        })
        .collect::<Result<Vec<_>, WireError>>()?;
    let doc = DeskDoc {
        layout: layout_stamp_from_wire(doc.layout.as_ref())?,
        tiles,
        applied,
        run: run_from_wire(doc.run.as_ref())?,
    };
    doc.check_bounds()?;
    Ok(doc)
}

pub fn inventory_to_wire(inventory: &Inventory) -> proto::Inventory {
    proto::Inventory {
        rev: inventory.rev,
        panels: inventory
            .panels
            .iter()
            .map(|p| proto::Panel {
                uuid: p.uuid.clone(),
                name: p.name.clone(),
                local: Some(rect_to_wire(&p.local)),
                built_in: p.built_in,
            })
            .collect(),
    }
}

/// A received inventory: at most 16 displays, each with its rectangle.
/// [`Inventory::validate`] runs when the replica takes it.
pub fn inventory_from_wire(inventory: &proto::Inventory) -> Result<Inventory, WireError> {
    if inventory.panels.len() > MAX_INVENTORY_PANELS {
        return Err(DocError::InventoryTooLarge(inventory.panels.len()).into());
    }
    Ok(Inventory {
        rev: inventory.rev,
        panels: inventory
            .panels
            .iter()
            .map(|p| {
                Ok(InventoryPanel {
                    uuid: p.uuid.clone(),
                    name: p.name.clone(),
                    local: rect_from_wire(p.local.as_ref(), "panel.local")?,
                    built_in: p.built_in,
                })
            })
            .collect::<Result<Vec<_>, WireError>>()?,
    })
}

// ---------------------------------------------------------------------------
// Admission frames
// ---------------------------------------------------------------------------

pub fn enter_to_wire(enter: &Enter) -> proto::Enter {
    proto::Enter {
        request: enter.request,
        epoch: epoch_to_wire(enter.epoch),
        layout: Some(layout_stamp_to_wire(&enter.layout)),
        at: Some(point_to_wire(enter.at)),
        pointer_only: enter.pointer_only,
    }
}

/// A received `Enter`: a 16-byte epoch, a stamp in bounds and a finite
/// point.
pub fn enter_from_wire(enter: &proto::Enter) -> Result<Enter, WireError> {
    let at = point_from_wire(enter.at.as_ref(), "enter.at")?;
    if !(at.x.is_finite() && at.y.is_finite()) {
        return Err(WireError::NonFinite("enter.at"));
    }
    Ok(Enter {
        request: enter.request,
        epoch: epoch_from_wire(&enter.epoch)?,
        layout: layout_stamp_from_wire(enter.layout.as_ref())?,
        at,
        pointer_only: enter.pointer_only,
    })
}

/// The frame that answers an `Enter`: `Admit` or `Refuse`.
pub fn answer_to_wire(answer: &Answer) -> F {
    match *answer {
        Answer::Admit {
            request,
            generation,
            pointer_only,
        } => F::Admit(proto::Admit {
            request,
            generation,
            pointer_only,
        }),
        Answer::Refuse {
            request,
            reason,
            occupancy,
        } => F::Refuse(proto::Refuse {
            request,
            reason: reason_to_wire(reason),
            occupancy: occupancy_to_wire(occupancy) as i32,
        }),
    }
}

/// The `Revoke` for an admission this Mac ended, if it tells the source.
pub fn revoke_to_wire(ended: &Ended) -> Option<proto::Revoke> {
    ended.revoke().map(|reason| proto::Revoke {
        generation: ended.generation,
        reason: reason_to_wire(reason),
    })
}

/// What the target lets the receiving peer do (`Status.rights_for_you`);
/// informational only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rights {
    pub input: bool,
    pub clipboard: bool,
    pub displays: bool,
    pub relay: bool,
}

pub fn status_to_wire(status: &SeatStatus, rights: Rights) -> proto::Status {
    proto::Status {
        lock_token: 0,
        availability: availability_to_wire(status.availability) as i32,
        reasons: status.reasons.iter().map(|r| reason_to_wire(*r)).collect(),
        occupancy: occupancy_to_wire(status.occupancy) as i32,
        rights_for_you: Some(proto::Rights {
            input: rights.input,
            clipboard: rights.clipboard,
            displays: rights.displays,
            relay: rights.relay,
        }),
        accepts_placement: status.accepts_placement,
    }
}

/// A peer's `Status` as a source reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerStatus {
    pub availability: Availability,
    /// The known reasons, in the peer's order; unknown codes are dropped.
    pub reasons: Vec<Reason>,
    pub occupancy: Occupancy,
    pub rights: Rights,
    pub accepts_placement: bool,
}

pub fn status_from_wire(status: &proto::Status) -> PeerStatus {
    let rights = status.rights_for_you.as_ref();
    let right = |get: fn(&proto::Rights) -> bool| rights.is_some_and(get);
    PeerStatus {
        availability: availability_from_wire(status.availability),
        reasons: status
            .reasons
            .iter()
            .filter_map(|code| reason_from_wire(*code))
            .collect(),
        occupancy: occupancy_from_wire(status.occupancy),
        rights: Rights {
            input: right(|r| r.input),
            clipboard: right(|r| r.clipboard),
            displays: right(|r| r.displays),
            relay: right(|r| r.relay),
        },
        accepts_placement: status.accepts_placement,
    }
}

// ---------------------------------------------------------------------------
// Input
// ---------------------------------------------------------------------------

/// Why one input event was not converted. The target counts these per
/// reason; none is a protocol error.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EventError {
    /// An event kind this version does not know, or none: ignored.
    UnknownBody,
    Missing(&'static str),
    /// A button number above 255 (above 31 converts, and validation drops
    /// it, R28 item 5).
    Button(u32),
    /// A key code outside the 16-bit pages and usages (R17).
    Key {
        page: u32,
        usage: u32,
    },
    /// Modifier bits outside the defined set (R19).
    Modifiers(u32),
    /// A keyboard type above 255 (R27).
    KeyboardType(u32),
    /// A scroll phase that is not a `CGScrollPhase` value (R28 item 6).
    ScrollPhase(u32),
    /// A momentum phase that is not a `CGMomentumScrollPhase` value.
    MomentumPhase(u32),
    /// Sending only: `ReleaseAll` travels as its own frame (R32).
    ReleaseAll,
    /// Sending only: the events of one batch share its epoch and
    /// generation.
    Mixed,
    /// Sending only: more than [`MAX_INPUT_EVENTS`] events.
    TooMany(usize),
}

/// The keyboard layout class on the wire: the `KBGetLayoutType` four-char
/// code ('ANSI', 'ISO ', 'JIS '), 0 when unknown (R27).
fn layout_class_to_wire(class: LayoutClass) -> u32 {
    match class {
        LayoutClass::Ansi => macos::LAYOUT_ANSI,
        LayoutClass::Iso => macos::LAYOUT_ISO,
        LayoutClass::Jis => macos::LAYOUT_JIS,
        LayoutClass::Unknown => 0,
    }
}

/// The body of one event; `ReleaseAll` has none.
pub fn event_to_wire(event: &DeskEvent) -> Result<proto::Event, EventError> {
    use proto::event::Body;
    let body = match event.body {
        DeskBody::Motion { at, delta } => Body::Motion(proto::Motion {
            at: Some(point_to_wire(at)),
            dx: delta.dx,
            dy: delta.dy,
        }),
        DeskBody::Button { button, down, at } => Body::Button(proto::Button {
            button: u32::from(button.number()),
            down,
            at: Some(point_to_wire(at)),
        }),
        DeskBody::Scroll {
            at,
            continuous,
            lines,
            pixels,
            phase,
            momentum,
        } => Body::Scroll(proto::Scroll {
            at: Some(point_to_wire(at)),
            continuous,
            line_dx: lines.dx,
            line_dy: lines.dy,
            px_dx: pixels.dx,
            px_dy: pixels.dy,
            phase: u32::from(phase.raw()),
            momentum: u32::from(momentum.raw()),
        }),
        DeskBody::Key {
            code,
            down,
            repeat,
            mods,
            locks,
            kbd,
        } => Body::Key(proto::Key {
            page: u32::from(code.page),
            usage: u32::from(code.usage),
            down,
            repeat,
            mods: u32::from(mods.bits()),
            locks: Some(proto::Locks { caps: locks.caps }),
            kbd_raw: u32::from(kbd.raw),
            kbd_class: layout_class_to_wire(kbd.class),
        }),
        DeskBody::Lock { locks } => Body::Lock(proto::Locks { caps: locks.caps }),
        DeskBody::Held => Body::Held(proto::Held {}),
        DeskBody::ReleaseAll => return Err(EventError::ReleaseAll),
    };
    Ok(proto::Event {
        sequence: event.sequence,
        t_source: event.t_source.0,
        body: Some(body),
    })
}

/// One received event of a batch under `epoch` and `generation`.
pub fn event_from_wire(
    event: &proto::Event,
    epoch: Epoch,
    generation: u64,
) -> Result<DeskEvent, EventError> {
    use proto::event::Body;
    let point = |p: Option<&proto::Point>, field| {
        p.map(|p| DeskPoint { x: p.x, y: p.y })
            .ok_or(EventError::Missing(field))
    };
    let body = match event.body.as_ref().ok_or(EventError::UnknownBody)? {
        Body::Motion(m) => DeskBody::Motion {
            at: point(m.at.as_ref(), "motion.at")?,
            delta: Delta { dx: m.dx, dy: m.dy },
        },
        Body::Button(b) => {
            let number = u8::try_from(b.button).map_err(|_| EventError::Button(b.button))?;
            DeskBody::Button {
                button: Button::from_number(number).unwrap_or(Button::Extra(number)),
                down: b.down,
                at: point(b.at.as_ref(), "button.at")?,
            }
        }
        Body::Scroll(s) => DeskBody::Scroll {
            at: point(s.at.as_ref(), "scroll.at")?,
            continuous: s.continuous,
            lines: Delta {
                dx: s.line_dx,
                dy: s.line_dy,
            },
            pixels: Delta {
                dx: s.px_dx,
                dy: s.px_dy,
            },
            phase: u8::try_from(s.phase)
                .ok()
                .and_then(ScrollPhase::from_raw)
                .ok_or(EventError::ScrollPhase(s.phase))?,
            momentum: u8::try_from(s.momentum)
                .ok()
                .and_then(MomentumPhase::from_raw)
                .ok_or(EventError::MomentumPhase(s.momentum))?,
        },
        Body::Key(k) => {
            let code = match (u16::try_from(k.page), u16::try_from(k.usage)) {
                (Ok(page), Ok(usage)) => KeyCode::new(page, usage),
                _ => {
                    return Err(EventError::Key {
                        page: k.page,
                        usage: k.usage,
                    });
                }
            };
            let mods = u16::try_from(k.mods)
                .ok()
                .and_then(Modifiers::from_bits)
                .ok_or(EventError::Modifiers(k.mods))?;
            let kbd = KeyboardType::from_raw(k.kbd_raw, macos::layout_class(k.kbd_class))
                .ok_or(EventError::KeyboardType(k.kbd_raw))?;
            DeskBody::Key {
                code,
                down: k.down,
                repeat: k.repeat,
                mods,
                locks: Locks {
                    caps: k.locks.as_ref().is_some_and(|l| l.caps),
                },
                kbd,
            }
        }
        Body::Lock(l) => DeskBody::Lock {
            locks: Locks { caps: l.caps },
        },
        Body::Held(_) => DeskBody::Held,
    };
    Ok(DeskEvent {
        epoch,
        generation,
        sequence: event.sequence,
        t_source: SourceTime(event.t_source),
        body,
    })
}

/// The `InputBatch` for `events`, which share `epoch` and `generation`.
pub fn batch_to_wire(
    epoch: Epoch,
    generation: u64,
    events: &[DeskEvent],
) -> Result<proto::InputBatch, EventError> {
    if events.len() > MAX_INPUT_EVENTS {
        return Err(EventError::TooMany(events.len()));
    }
    let events = events
        .iter()
        .map(|e| {
            if e.epoch != epoch || e.generation != generation {
                return Err(EventError::Mixed);
            }
            event_to_wire(e)
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(proto::InputBatch {
        epoch: epoch_to_wire(epoch),
        generation,
        events,
    })
}

/// A received batch: each event converted on its own, with its encoded
/// size for R28 item 11 (the target engine drops larger ones).
#[derive(Clone, Debug, PartialEq)]
pub struct Batch {
    pub epoch: Epoch,
    pub generation: u64,
    pub events: Vec<Result<(DeskEvent, usize), EventError>>,
}

/// A received `InputBatch`: a 16-byte epoch and at most 64 events, or the
/// frame is a protocol error. `sizes` are the events' sizes as received
/// ([`Reader`] measures them); an event's size is never taken below its
/// encoded length.
pub fn batch_from_wire(batch: &proto::InputBatch, sizes: &[usize]) -> Result<Batch, WireError> {
    if batch.events.len() > MAX_INPUT_EVENTS {
        return Err(WireError::TooManyEvents(batch.events.len()));
    }
    let epoch = epoch_from_wire(&batch.epoch)?;
    Ok(Batch {
        epoch,
        generation: batch.generation,
        events: batch
            .events
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let size = sizes.get(i).copied().unwrap_or(0).max(e.encoded_len());
                event_from_wire(e, epoch, batch.generation).map(|d| (d, size))
            })
            .collect(),
    })
}

/// `Frame.input` and `InputBatch.events` in `desk.proto`.
const FRAME_INPUT_FIELD: u64 = 9;
const BATCH_EVENTS_FIELD: u64 = 3;

/// The size of each event of the `InputBatch` in a frame's payload, as
/// received and in order (R28 item 11). prost drops unknown fields when it
/// decodes, so the encoded length of the decoded event would hide padding.
fn received_event_sizes(payload: &[u8]) -> Vec<usize> {
    delimited(payload, FRAME_INPUT_FIELD)
        .into_iter()
        .flat_map(|batch| delimited(batch, BATCH_EVENTS_FIELD))
        .map(<[u8]>::len)
        .collect()
}

/// The payloads of every length-delimited occurrence of `field` at the top
/// level of a protobuf message, up to the first malformed byte.
fn delimited(bytes: &[u8], field: u64) -> Vec<&[u8]> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let Some(key) = varint(bytes, &mut at) else {
            break;
        };
        let end = match key & 7 {
            0 => match varint(bytes, &mut at) {
                Some(_) => at,
                None => break,
            },
            1 => at.saturating_add(8),
            2 => {
                let Some(len) = varint(bytes, &mut at).and_then(|l| usize::try_from(l).ok()) else {
                    break;
                };
                let end = at.saturating_add(len);
                let Some(value) = bytes.get(at..end) else {
                    break;
                };
                if key >> 3 == field {
                    found.push(value);
                }
                end
            }
            5 => at.saturating_add(4),
            _ => break,
        };
        at = end;
    }
    found
}

fn varint(bytes: &[u8], at: &mut usize) -> Option<u64> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = *bytes.get(*at)?;
        *at += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

#[cfg(test)]
mod tests;
