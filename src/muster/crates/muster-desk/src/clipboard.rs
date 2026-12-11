// Portions of this file are ported from Flowbar `Sources/Flowbar/Universal/
// DeskClipboard.swift` (the types a desk sends, the 8 MiB and 32-item
// bounds, the in-order reassembly of a transfer, and the pasteboard watcher
// that keeps every representation, skips concealed and transient copies and
// never echoes a remote write), and its tests from `Tests/FlowbarTests/
// UniversalControlTests.swift` (copyPreservesRepresentationsAndRemoteWrite
// DoesNotEcho, chunkingRejectsMissingChunksAndUnsupportedTypes), MIT
// License, Copyright (c) 2026 Sheng. The full MIT notice is in
// docs/third-party/flowbar-MIT.txt.

//! Clipboard sharing (ADR 0431; desk-and-displays §4.2, §4.3, §6.3, §10):
//! what a clip is, which copies a Mac sends, how one travels, and the two
//! halves of the gate around it. Pure: the pasteboard is a [`Board`] the
//! caller supplies (the helper `muster-panel --desk-pasteboard` on macOS, a
//! fake in tests), and every fact comes from the caller.
//!
//! **A clip** is up to [`MAX_ITEMS`] pasteboard items, each with one or more
//! representations of the [`SUPPORTED`] types (text, RTF, HTML, PNG, TIFF, a
//! URL), at most [`MAX_DATA`] bytes in all ([`Clip::check`]). File URLs,
//! file promises and application-private types are never sent.
//!
//! **Copies a Mac sends** ([`read`], [`Watcher`]). A board that carries a
//! concealed, transient or auto-generated marker (the nspasteboard.org
//! conventions password managers use) or this desk's own [`REMOTE_MARKER`]
//! is never read further and never sent. Otherwise every supported
//! representation of each item is kept, in the board's order. A copy that
//! changed while it was read waits for the next poll, and the same copy is
//! sent once. While nothing this Mac copies could be sent, the board is not
//! read at all, and a copy made meanwhile is never sent later.
//!
//! **No echo.** A clip received from another Mac is written with
//! [`REMOTE_MARKER`] on every item ([`marked`]), and the watcher takes the
//! board's change count after its own write, so the Mac that applied it
//! never sends it on: a remote write is not a copy.
//!
//! **A transfer** is one clip stream (§4.2): a [`Header`] naming the
//! sender's run epoch, then [`Chunk`]s whose data, in offset order, is the
//! clip encoded as a `ClipPayload` ([`Clip::encode`]) of exactly
//! `total_len` bytes. [`Sender`] cuts it into chunks of [`CHUNK`] bytes;
//! [`Receiver`] reassembles it, refusing a gap, an overlap, an overrun, a
//! misplaced `last` and anything after the end, and checks the clip once it
//! is complete.
//!
//! **The gate** (§6.3), both halves:
//! - the sender exports to a peer only while [`SendGate::allows`]: this Mac
//!   takes part and is neither locked nor covered, it shares with the peer
//!   (`authorize(peer, Desk(Clipboard))`, ADR 0455), the peer declared
//!   [`Features::CLIP`], and the peer's latest `Status` is `AVAILABLE` and
//!   grants this Mac the clipboard (it shares back), and over a relayed
//!   path also admits over one;
//! - the receiver checks its [`Fence`] at the header, before any chunk is
//!   buffered, and again at every chunk: `authorize(peer, Desk(Clipboard))`,
//!   its own `run.active`, `ClipHeader.epoch == run.epoch`, a path that is
//!   not relayed unless this Mac allows relaying, and a peer whose last
//!   `Status` is not paused or stopped. A fence that fails ends the
//!   transfer and drops what was buffered.
//!
//! Pause, the chord, a received `run.active = false` and the interruption
//! stop also end the pasteboard helper and abort transfers both ways; that
//! is the daemon's, with [`helper_wanted`] and [`Receiver::abort`].

use std::fmt;

use muster_proto::Message;
use muster_proto::desk::v1 as proto;

use crate::admission::{Availability, Reason};
use crate::event::Epoch;
use crate::run::Run;
use crate::wire::{Features, MAX_CLIP_CHUNK, PeerStatus};

/// Items in one clip (Flowbar's bound).
pub const MAX_ITEMS: usize = 32;
/// The bytes of every representation of one clip together (Flowbar's
/// bound).
pub const MAX_DATA: usize = 8 * 1024 * 1024;
/// The most a clip's encoding adds to [`MAX_DATA`]: ≤ 32 items of
/// ≤ 6 representations, each a short type name and two length prefixes,
/// is under 8 KiB.
pub const MAX_ENCODING: usize = 64 * 1024;
/// The largest `ClipHeader.total_len`: one encoded clip.
pub const MAX_PAYLOAD: usize = MAX_DATA + MAX_ENCODING;
/// The data of each chunk a [`Sender`] cuts, the last excepted; within
/// [`MAX_CLIP_CHUNK`]. A transfer aborts between chunks, so smaller chunks
/// stop sooner.
pub const CHUNK: usize = 256 * 1024;
/// Items whose types [`read`] inspects for a marker. A board with more is
/// not sent.
pub const MAX_SCAN_ITEMS: usize = 1024;

/// `NSPasteboardTypeString`.
pub const STRING: &str = "public.utf8-plain-text";
/// `NSPasteboardTypeRTF`.
pub const RTF: &str = "public.rtf";
/// `NSPasteboardTypeHTML`.
pub const HTML: &str = "public.html";
/// `NSPasteboardTypePNG`.
pub const PNG: &str = "public.png";
/// `NSPasteboardTypeTIFF`.
pub const TIFF: &str = "public.tiff";
/// `NSPasteboardTypeURL`.
pub const URL: &str = "public.url";
/// The pasteboard types a desk sends: finite, in-memory values only.
pub const SUPPORTED: [&str; 6] = [STRING, RTF, HTML, PNG, TIFF, URL];

/// nspasteboard.org: a password or other secret.
pub const CONCEALED: &str = "org.nspasteboard.ConcealedType";
/// nspasteboard.org: a value meant to be gone after one paste.
pub const TRANSIENT: &str = "org.nspasteboard.TransientType";
/// nspasteboard.org: a value an app copied on its own, not the person.
pub const AUTO_GENERATED: &str = "org.nspasteboard.AutoGeneratedType";
/// Written on every item of a clip applied from another Mac: a remote write
/// is never sent on.
pub const REMOTE_MARKER: &str = "dev.linsheng.muster.desk.remote-clip";
/// Any of these anywhere on the board, and nothing on it is sent.
pub const EXCLUDED: [&str; 4] = [CONCEALED, TRANSIENT, AUTO_GENERATED, REMOTE_MARKER];

/// Whether a desk sends values of this pasteboard type.
pub fn supported(uti: &str) -> bool {
    SUPPORTED.contains(&uti)
}

/// Whether this type on a board means nothing on it is sent.
pub fn excluded(uti: &str) -> bool {
    EXCLUDED.contains(&uti)
}

// ---------------------------------------------------------------------------
// Clips
// ---------------------------------------------------------------------------

/// One representation of a pasteboard item: its type and bytes.
#[derive(Clone, PartialEq, Eq)]
pub struct Representation {
    /// The pasteboard type, a uniform type identifier.
    pub uti: String,
    pub data: Vec<u8>,
}

impl Representation {
    pub fn new(uti: impl Into<String>, data: impl Into<Vec<u8>>) -> Representation {
        Representation {
            uti: uti.into(),
            data: data.into(),
        }
    }
}

impl fmt::Debug for Representation {
    // The bytes may be anything the person copied: lengths only.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}[{} bytes]", self.uti, self.data.len())
    }
}

/// One pasteboard item: the same value in one or more types.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Item {
    pub representations: Vec<Representation>,
}

impl Item {
    pub fn new(representations: Vec<Representation>) -> Item {
        Item { representations }
    }

    /// The bytes of this item's `uti` representation.
    pub fn get(&self, uti: &str) -> Option<&[u8]> {
        self.representations
            .iter()
            .find(|r| r.uti == uti)
            .map(|r| r.data.as_slice())
    }
}

/// What one copy puts on the pasteboard, as a desk sends it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Clip {
    pub items: Vec<Item>,
}

impl Clip {
    pub fn new(items: Vec<Item>) -> Clip {
        Clip { items }
    }

    /// One item with one plain-text representation.
    pub fn text(text: &str) -> Clip {
        Clip::new(vec![Item::new(vec![Representation::new(
            STRING,
            text.as_bytes(),
        )])])
    }

    /// The bytes of every representation together.
    pub fn data_len(&self) -> usize {
        self.items
            .iter()
            .flat_map(|item| &item.representations)
            .map(|r| r.data.len())
            .fold(0, usize::saturating_add)
    }

    /// Whether a desk sends or applies this clip (Flowbar
    /// `DeskClipboard.valid`): 1 to [`MAX_ITEMS`] items, each with at least
    /// one representation, only [`SUPPORTED`] types and each at most once
    /// per item, and at most [`MAX_DATA`] bytes in all.
    pub fn check(&self) -> Result<(), ClipError> {
        if self.items.is_empty() {
            return Err(ClipError::NoItems);
        }
        if self.items.len() > MAX_ITEMS {
            return Err(ClipError::TooManyItems(self.items.len()));
        }
        for (index, item) in self.items.iter().enumerate() {
            if item.representations.is_empty() {
                return Err(ClipError::EmptyItem(index));
            }
            for (n, representation) in item.representations.iter().enumerate() {
                if !supported(&representation.uti) {
                    return Err(ClipError::Unsupported(representation.uti.clone()));
                }
                if item.representations[..n]
                    .iter()
                    .any(|r| r.uti == representation.uti)
                {
                    return Err(ClipError::DuplicateType(representation.uti.clone()));
                }
            }
        }
        let len = self.data_len();
        if len > MAX_DATA {
            return Err(ClipError::TooLarge(len));
        }
        Ok(())
    }

    /// The clip as one `ClipPayload`: what a transfer's chunks carry and
    /// what musterd and the pasteboard helper exchange.
    pub fn encode(&self) -> Vec<u8> {
        self.to_wire().encode_to_vec()
    }

    /// A clip from its `ClipPayload` encoding, checked. At most
    /// [`MAX_PAYLOAD`] bytes are decoded.
    pub fn decode(bytes: &[u8]) -> Result<Clip, ClipError> {
        if bytes.len() > MAX_PAYLOAD {
            return Err(ClipError::Malformed);
        }
        let payload = proto::ClipPayload::decode(bytes).map_err(|_| ClipError::Malformed)?;
        let clip = Clip::from_wire(payload);
        clip.check()?;
        Ok(clip)
    }

    fn to_wire(&self) -> proto::ClipPayload {
        proto::ClipPayload {
            items: self
                .items
                .iter()
                .map(|item| proto::ClipItem {
                    representations: item
                        .representations
                        .iter()
                        .map(|r| proto::ClipRepresentation {
                            uti: r.uti.clone(),
                            data: r.data.clone(),
                        })
                        .collect(),
                })
                .collect(),
        }
    }

    fn from_wire(payload: proto::ClipPayload) -> Clip {
        Clip {
            items: payload
                .items
                .into_iter()
                .map(|item| Item {
                    representations: item
                        .representations
                        .into_iter()
                        .map(|r| Representation {
                            uti: r.uti,
                            data: r.data,
                        })
                        .collect(),
                })
                .collect(),
        }
    }
}

/// Why a clip, a header or a chunk was refused. Diagnostic, never display
/// text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClipError {
    NoItems,
    TooManyItems(usize),
    /// The item at this index has no representation.
    EmptyItem(usize),
    /// A type a desk never sends.
    Unsupported(String),
    /// A type twice in one item.
    DuplicateType(String),
    /// More than [`MAX_DATA`] bytes.
    TooLarge(usize),
    /// Not a `ClipPayload`, or a header field of the wrong length.
    Malformed,
    /// `total_len` is 0 or over [`MAX_PAYLOAD`], or `item_count` is 0 or
    /// over [`MAX_ITEMS`].
    HeaderBounds,
    /// The receiver's fence failed: the transfer ended and nothing it sent
    /// is kept.
    Refused(Reason),
    /// A chunk with no transfer open: before the header, or after the
    /// transfer ended.
    NoTransfer,
    /// A second header on a stream that carries one transfer.
    SecondHeader,
    /// A chunk that does not start where the data received so far ends.
    OutOfOrder {
        expected: u64,
        offset: u64,
    },
    /// Data past `total_len`, or a chunk over [`MAX_CLIP_CHUNK`].
    Overrun,
    /// A chunk with no data.
    EmptyChunk,
    /// `last` on a chunk that does not end the data, or missing on the one
    /// that does.
    Last,
    /// The payload's items are not the header's `item_count`.
    ItemCount {
        header: u32,
        payload: usize,
    },
}

impl fmt::Display for ClipError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClipError::NoItems => f.write_str("a clip without items"),
            ClipError::TooManyItems(n) => write!(f, "{n} items, more than {MAX_ITEMS}"),
            ClipError::EmptyItem(i) => write!(f, "item {i} has no representation"),
            ClipError::Unsupported(uti) => write!(f, "unsupported type {uti}"),
            ClipError::DuplicateType(uti) => write!(f, "type {uti} twice in one item"),
            ClipError::TooLarge(n) => write!(f, "{n} bytes, more than {MAX_DATA}"),
            ClipError::Malformed => f.write_str("a malformed clip"),
            ClipError::HeaderBounds => f.write_str("a clip header out of bounds"),
            ClipError::Refused(reason) => write!(f, "clip refused ({reason:?})"),
            ClipError::NoTransfer => f.write_str("a clip chunk without an open transfer"),
            ClipError::SecondHeader => f.write_str("a second clip header"),
            ClipError::OutOfOrder { expected, offset } => {
                write!(f, "a clip chunk at {offset}, expected {expected}")
            }
            ClipError::Overrun => f.write_str("clip data past its length"),
            ClipError::EmptyChunk => f.write_str("an empty clip chunk"),
            ClipError::Last => f.write_str("a clip chunk's last flag is wrong"),
            ClipError::ItemCount { header, payload } => {
                write!(f, "{payload} items, the header said {header}")
            }
        }
    }
}

impl std::error::Error for ClipError {}

// ---------------------------------------------------------------------------
// The pasteboard
// ---------------------------------------------------------------------------

/// A pasteboard: `NSPasteboard` in the helper, a fake in tests. Items are
/// numbered from 0 in the board's order.
pub trait Board {
    /// Changes whenever the board's owner changes; a write changes it.
    fn change_count(&mut self) -> i64;
    /// The types the board itself lists.
    fn types(&mut self) -> Vec<String>;
    fn item_count(&mut self) -> usize;
    /// One item's types, in the board's order; empty past the last item.
    fn item_types(&mut self, item: usize) -> Vec<String>;
    /// One representation's bytes, if the item has it and its owner hands
    /// it over.
    fn data(&mut self, item: usize, uti: &str) -> Option<Vec<u8>>;
    /// Replaces the board's contents with exactly these items.
    fn write(&mut self, items: &[Item]) -> bool;
}

/// What [`read`] found on the board.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    /// A copy to send.
    Clip(Clip),
    /// A concealed, transient, auto-generated or remote copy: never sent.
    Excluded,
    /// Nothing of a supported type, or more than [`MAX_SCAN_ITEMS`] items.
    Unsupported,
    /// Supported representations of more than [`MAX_DATA`] bytes in all.
    TooLarge,
}

/// One reading of the board, between two change counts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Read {
    pub before: i64,
    /// Not `before`: the board changed while it was read, and the next poll
    /// reads it again.
    pub after: i64,
    pub content: Content,
}

/// Reads what a copy put on the board (Flowbar `DeskPasteboard.poll`). The
/// markers are looked for on the board and on every item before any data is
/// read, so a concealed value is never even read. Then each of the first
/// [`MAX_ITEMS`] items keeps its supported representations in the board's
/// order; a representation over [`MAX_DATA`] on its own is left out, and
/// representations over [`MAX_DATA`] together are not sent.
pub fn read(board: &mut impl Board) -> Read {
    let before = board.change_count();
    let content = read_content(board);
    Read {
        before,
        after: board.change_count(),
        content,
    }
}

fn read_content(board: &mut impl Board) -> Content {
    let count = board.item_count();
    if count > MAX_SCAN_ITEMS {
        return Content::Unsupported;
    }
    let item_types: Vec<Vec<String>> = (0..count).map(|i| board.item_types(i)).collect();
    let marked = board
        .types()
        .iter()
        .chain(item_types.iter().flatten())
        .any(|uti| excluded(uti));
    if marked {
        return Content::Excluded;
    }
    let mut total = 0usize;
    let mut items = Vec::new();
    for (index, types) in item_types.iter().enumerate().take(MAX_ITEMS) {
        let mut representations: Vec<Representation> = Vec::new();
        for uti in types {
            if !supported(uti) || representations.iter().any(|r| r.uti == *uti) {
                continue;
            }
            let Some(data) = board.data(index, uti) else {
                continue;
            };
            if data.len() > MAX_DATA {
                continue;
            }
            total = total.saturating_add(data.len());
            if total > MAX_DATA {
                return Content::TooLarge;
            }
            representations.push(Representation::new(uti.clone(), data));
        }
        if !representations.is_empty() {
            items.push(Item::new(representations));
        }
    }
    if items.is_empty() {
        Content::Unsupported
    } else {
        Content::Clip(Clip::new(items))
    }
}

/// The items to write for a clip received from another Mac: the clip's
/// own, each with [`REMOTE_MARKER`] added.
pub fn marked(clip: &Clip) -> Vec<Item> {
    clip.items
        .iter()
        .map(|item| {
            let mut item = item.clone();
            item.representations
                .push(Representation::new(REMOTE_MARKER, vec![1]));
            item
        })
        .collect()
}

/// Turns board readings into copies to send, and never a remote write
/// (Flowbar `DeskPasteboard`). The caller polls the board's change count
/// and reads the board when [`Watcher::changed`] says so, or uses
/// [`Watcher::poll`] and [`Watcher::apply`] on a board in this process.
///
/// **Reading** ([`Watcher::set_reading`], §6.3). While nothing this Mac
/// copies could be sent (its owner turned "Send this Mac's clipboard" off,
/// it is locked or covered, or no peer takes a clip now), the caller turns
/// reading off. The watcher then follows the change count alone: a changed
/// board is taken as seen and never read, so the person's copies are not
/// fetched for nothing. When reading turns back on, the first poll takes
/// the board as seen too, so a copy made while reading was off is never
/// sent later.
#[derive(Clone, Debug)]
pub struct Watcher {
    observed: i64,
    last: Option<Clip>,
    reading: bool,
    /// Reading turned back on, and the board was not polled since.
    resumed: bool,
    copied: u64,
    applied: u64,
}

impl Watcher {
    /// Starts at the board's current change count: what is on the board
    /// already is not a copy. Reading is on.
    pub fn new(change: i64) -> Watcher {
        Watcher {
            observed: change,
            last: None,
            reading: true,
            resumed: false,
            copied: 0,
            applied: 0,
        }
    }

    /// Turns reading on or off.
    pub fn set_reading(&mut self, reading: bool) {
        self.resumed |= reading && !self.reading;
        self.reading = reading;
    }

    /// Whether a copy made now would be read: reading is on, and the board
    /// was polled since it turned on.
    pub fn reading(&self) -> bool {
        self.reading && !self.resumed
    }

    /// Whether the board changed since it was last seen: read it. A change
    /// while reading is off, or the first poll's after it turned back on,
    /// is taken as seen instead, and what was on the board is forgotten.
    pub fn changed(&mut self, change: i64) -> bool {
        let resumed = std::mem::take(&mut self.resumed);
        if change == self.observed {
            return false;
        }
        if !self.reading || resumed {
            self.observed = change;
            self.last = None;
            return false;
        }
        true
    }

    /// A reading of the board: the clip to send, if it is a new copy.
    pub fn read(&mut self, read: Read) -> Option<Clip> {
        self.observed = read.before;
        if read.after != read.before {
            return None;
        }
        let Content::Clip(clip) = read.content else {
            return None;
        };
        if clip.check().is_err() || self.last.as_ref() == Some(&clip) {
            return None;
        }
        self.last = Some(clip.clone());
        self.copied += 1;
        Some(clip)
    }

    /// A clip from another Mac was written ([`marked`]); `change` is the
    /// board's change count after the write. Neither it nor the same value
    /// copied again is sent on.
    pub fn wrote(&mut self, clip: &Clip, ok: bool, change: i64) {
        self.last = Some(clip.clone());
        if ok {
            self.applied += 1;
        }
        self.observed = change;
    }

    /// Reads `board` if it changed and reading is on.
    pub fn poll(&mut self, board: &mut impl Board) -> Option<Clip> {
        if !self.changed(board.change_count()) {
            return None;
        }
        self.read(read(board))
    }

    /// Writes a clip from another Mac to `board`. False if the clip is not
    /// one a desk applies or the board refused it.
    pub fn apply(&mut self, board: &mut impl Board, clip: &Clip) -> bool {
        if clip.check().is_err() {
            return false;
        }
        let ok = board.write(&marked(clip));
        let change = board.change_count();
        self.wrote(clip, ok, change);
        ok
    }

    /// Copies this watcher turned into clips to send.
    pub fn copied(&self) -> u64 {
        self.copied
    }

    /// Clips from other Macs written to the board.
    pub fn applied(&self) -> u64 {
        self.applied
    }
}

// ---------------------------------------------------------------------------
// Transfers
// ---------------------------------------------------------------------------

/// A clip stream's `ClipHeader`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    /// The sender's transfer number; diagnostic only.
    pub id: u64,
    /// The bytes of the encoded clip the chunks carry.
    pub total_len: u64,
    pub item_count: u32,
    /// The sender's run epoch.
    pub epoch: Epoch,
}

impl Header {
    fn check(&self) -> Result<(), ClipError> {
        let len_ok = (1..=MAX_PAYLOAD as u64).contains(&self.total_len);
        let items_ok = (1..=MAX_ITEMS as u32).contains(&self.item_count);
        if len_ok && items_ok {
            Ok(())
        } else {
            Err(ClipError::HeaderBounds)
        }
    }
}

pub fn header_to_wire(header: &Header) -> proto::ClipHeader {
    proto::ClipHeader {
        id: header.id,
        total_len: header.total_len,
        item_count: header.item_count,
        epoch: header.epoch.0.to_vec(),
    }
}

/// A received header; an epoch that is not 16 bytes is malformed. Bounds
/// are the [`Receiver`]'s.
pub fn header_from_wire(header: &proto::ClipHeader) -> Result<Header, ClipError> {
    let epoch = <[u8; 16]>::try_from(header.epoch.as_slice()).map_err(|_| ClipError::Malformed)?;
    Ok(Header {
        id: header.id,
        total_len: header.total_len,
        item_count: header.item_count,
        epoch: Epoch(epoch),
    })
}

/// A clip stream's `ClipChunk`.
#[derive(Clone, PartialEq, Eq)]
pub struct Chunk {
    pub offset: u64,
    pub data: Vec<u8>,
    /// The chunk that ends the data.
    pub last: bool,
}

impl fmt::Debug for Chunk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Chunk")
            .field("offset", &self.offset)
            .field("len", &self.data.len())
            .field("last", &self.last)
            .finish()
    }
}

pub fn chunk_to_wire(chunk: Chunk) -> proto::ClipChunk {
    proto::ClipChunk {
        offset: chunk.offset,
        data: chunk.data,
        last: chunk.last,
    }
}

pub fn chunk_from_wire(chunk: proto::ClipChunk) -> Chunk {
    Chunk {
        offset: chunk.offset,
        data: chunk.data,
        last: chunk.last,
    }
}

/// One outgoing transfer: its header, then its chunks in order.
#[derive(Clone, Debug)]
pub struct Sender {
    header: Header,
    payload: Vec<u8>,
    sent: usize,
    chunk: usize,
}

impl Sender {
    /// Encodes `clip` under this Mac's run `epoch`, in [`CHUNK`]s.
    pub fn new(id: u64, epoch: Epoch, clip: &Clip) -> Result<Sender, ClipError> {
        Sender::with_chunk(id, epoch, clip, CHUNK)
    }

    /// As [`Sender::new`], in chunks of `chunk` bytes (1 to
    /// [`MAX_CLIP_CHUNK`]).
    pub fn with_chunk(
        id: u64,
        epoch: Epoch,
        clip: &Clip,
        chunk: usize,
    ) -> Result<Sender, ClipError> {
        clip.check()?;
        let payload = clip.encode();
        let header = Header {
            id,
            total_len: payload.len() as u64,
            item_count: clip.items.len() as u32,
            epoch,
        };
        header.check()?;
        Ok(Sender {
            header,
            payload,
            sent: 0,
            chunk: chunk.clamp(1, MAX_CLIP_CHUNK),
        })
    }

    /// The stream's first frame after its `Hello`.
    pub fn header(&self) -> Header {
        self.header
    }

    /// Every chunk was taken.
    pub fn finished(&self) -> bool {
        self.sent == self.payload.len()
    }
}

impl Iterator for Sender {
    type Item = Chunk;

    /// The next chunk, in order; `None` after the one marked `last`.
    fn next(&mut self) -> Option<Chunk> {
        if self.finished() {
            return None;
        }
        let end = self.payload.len().min(self.sent + self.chunk);
        let chunk = Chunk {
            offset: self.sent as u64,
            data: self.payload[self.sent..end].to_vec(),
            last: end == self.payload.len(),
        };
        self.sent = end;
        Some(chunk)
    }
}

/// The receiver's half of the gate (§6.3), as it stands for one peer now.
#[derive(Clone, Copy, Debug)]
pub struct Fence<'a> {
    /// `authorize(peer, Desk(Clipboard))` on this Mac, with a fresh
    /// `TargetState`: this Mac's grant for the peer has `clipboard`, and
    /// this Mac is on, running, unlocked and uncovered.
    pub authorized: bool,
    /// This Mac's run register.
    pub run: Run,
    /// The peer's last `Status` on this Mac's link to it, if one came.
    pub peer: Option<&'a PeerStatus>,
    /// The clip came over PeerLink on a relayed path, or one not known to
    /// be direct; a desk lane is never relayed (ADR 0452, ADR 0455).
    pub relayed: bool,
    /// This Mac's `allow_relay`.
    pub allow_relay: bool,
}

impl Fence<'_> {
    /// Whether a transfer under the sender's `epoch` may go on: refused
    /// with [`Reason::Stopped`] while this Mac's desk is stopped,
    /// [`Reason::StaleEpoch`] for another run's clip,
    /// [`Reason::NotGranted`] without the right, [`Reason::RelayPath`] over
    /// a relayed path this Mac does not allow, and [`Reason::Paused`] or
    /// [`Reason::Stopped`] while the peer says it is paused or stopped.
    pub fn check(&self, epoch: Epoch) -> Result<(), Reason> {
        if !self.run.active {
            return Err(Reason::Stopped);
        }
        if epoch != self.run.epoch {
            return Err(Reason::StaleEpoch);
        }
        if !self.authorized {
            return Err(Reason::NotGranted);
        }
        if self.relayed && !self.allow_relay {
            return Err(Reason::RelayPath);
        }
        if let Some(peer) = self.peer {
            for reason in [Reason::Paused, Reason::Stopped] {
                if peer.reasons.contains(&reason) {
                    return Err(reason);
                }
            }
        }
        Ok(())
    }
}

/// One incoming clip stream: it carries one transfer. Nothing is buffered
/// before the header passed the fence, and any refusal ends the transfer
/// and drops what was buffered.
#[derive(Clone, Debug, Default)]
pub struct Receiver {
    state: State,
}

#[derive(Clone, Debug, Default)]
enum State {
    #[default]
    Waiting,
    Receiving {
        header: Header,
        bytes: Vec<u8>,
    },
    Ended,
}

impl Receiver {
    pub fn new() -> Receiver {
        Receiver::default()
    }

    /// The stream's header: its bounds, then the fence for its epoch.
    pub fn header(&mut self, header: &Header, fence: &Fence<'_>) -> Result<(), ClipError> {
        if !matches!(self.state, State::Waiting) {
            self.state = State::Ended;
            return Err(ClipError::SecondHeader);
        }
        let admitted = header
            .check()
            .and_then(|()| fence.check(header.epoch).map_err(ClipError::Refused));
        match admitted {
            Ok(()) => {
                self.state = State::Receiving {
                    header: *header,
                    bytes: Vec::with_capacity((header.total_len as usize).min(CHUNK)),
                };
                Ok(())
            }
            Err(error) => {
                self.state = State::Ended;
                Err(error)
            }
        }
    }

    /// The next chunk, after the fence is checked again: the clip once the
    /// last one arrived and the clip checks.
    pub fn chunk(&mut self, chunk: Chunk, fence: &Fence<'_>) -> Result<Option<Clip>, ClipError> {
        let result = self.take(chunk, fence);
        if !matches!(result, Ok(None)) {
            self.state = State::Ended;
        }
        result
    }

    fn take(&mut self, chunk: Chunk, fence: &Fence<'_>) -> Result<Option<Clip>, ClipError> {
        let State::Receiving { header, bytes } = &mut self.state else {
            return Err(ClipError::NoTransfer);
        };
        fence.check(header.epoch).map_err(ClipError::Refused)?;
        let expected = bytes.len() as u64;
        if chunk.offset != expected {
            return Err(ClipError::OutOfOrder {
                expected,
                offset: chunk.offset,
            });
        }
        if chunk.data.is_empty() {
            return Err(ClipError::EmptyChunk);
        }
        let end = expected.saturating_add(chunk.data.len() as u64);
        if chunk.data.len() > MAX_CLIP_CHUNK || end > header.total_len {
            return Err(ClipError::Overrun);
        }
        if chunk.last != (end == header.total_len) {
            return Err(ClipError::Last);
        }
        bytes.extend_from_slice(&chunk.data);
        if !chunk.last {
            return Ok(None);
        }
        let clip = Clip::decode(bytes)?;
        if clip.items.len() != header.item_count as usize {
            return Err(ClipError::ItemCount {
                header: header.item_count,
                payload: clip.items.len(),
            });
        }
        Ok(Some(clip))
    }

    /// Ends the transfer and drops what was buffered: a pause, the chord, a
    /// stopped run, an interruption stop, a lost `clipboard` right.
    pub fn abort(&mut self) {
        self.state = State::Ended;
    }

    /// The transfer is open: its header passed and its last chunk has not
    /// come.
    pub fn receiving(&self) -> bool {
        matches!(self.state, State::Receiving { .. })
    }

    /// The open transfer's header.
    pub fn transfer(&self) -> Option<Header> {
        match &self.state {
            State::Receiving { header, .. } => Some(*header),
            _ => None,
        }
    }

    /// Bytes held for the open transfer.
    pub fn buffered(&self) -> usize {
        match &self.state {
            State::Receiving { bytes, .. } => bytes.len(),
            _ => 0,
        }
    }
}

/// The sender's half of the gate (§6.3) for one peer, as it stands now.
#[derive(Clone, Copy, Debug)]
pub struct SendGate<'a> {
    /// `DeskPolicy.enabled`: "Share with other Macs" (ADR 0455).
    pub enabled: bool,
    /// This Mac's run register's `active`.
    pub run_active: bool,
    /// `DeskPolicy.stopped_reason` is set (the interruption stop).
    pub stopped: bool,
    pub locked: bool,
    /// The privacy cover, Locked Use or the blackout.
    pub covered: bool,
    /// `authorize(peer, Desk(Clipboard))` on this Mac: its entry for the
    /// peer shares (ADR 0455).
    pub granted: bool,
    /// The peer's `Hello.features`.
    pub peer_features: Features,
    /// The peer's latest `Status`, if one came.
    pub peer: Option<&'a PeerStatus>,
    /// This Mac's link to the peer is on PeerLink over a relayed path, or
    /// one not known to be direct; a desk lane is never relayed (ADR 0452).
    pub relayed: bool,
}

impl SendGate<'_> {
    /// Whether this Mac may send a copy to the peer now. The peer must
    /// share back (ADR 0455): its `Status` grants this Mac the clipboard,
    /// which a Mac that does not share with this one, or an older Mac whose
    /// own clipboard right is off, does not, and whose fence would refuse
    /// the clip. Over a relayed path the peer must also admit over one.
    pub fn allows(&self) -> bool {
        self.enabled
            && self.run_active
            && !self.stopped
            && !self.locked
            && !self.covered
            && self.granted
            && self.peer_features.has(Features::CLIP)
            && self.peer.is_some_and(|peer| {
                peer.availability == Availability::Available
                    && peer.rights.clipboard
                    && (!self.relayed || peer.rights.relay)
            })
    }
}

/// Whether this Mac runs its pasteboard helper (desk-and-displays §3): only
/// while it takes part in the desk (on, running, with no stop reason) and
/// it shares with at least one Mac it added (ADR 0455). Each direction of a
/// pair needs this Mac's entry for the other to share, as sender or as
/// receiver, so without one no clip goes either way.
pub fn helper_wanted(
    enabled: bool,
    run_active: bool,
    stopped: bool,
    any_shared_entry: bool,
) -> bool {
    enabled && run_active && !stopped && any_shared_entry
}

#[cfg(test)]
mod tests;
