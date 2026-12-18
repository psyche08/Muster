// The applied layer follows Flowbar `Sources/Flowbar/Universal/
// UniversalController.swift` (`applyLayout`, `reconcilePanels`), MIT License,
// Copyright (c) 2026 Sheng. The full MIT notice is in
// docs/third-party/flowbar-MIT.txt.

//! The desk's shared layout document (ADR 0017).
//!
//! There is no arbiter. Every Mac keeps a [`Replica`] of one replicated
//! document, [`DeskDoc`]: the layout (tiles in desk coordinates, plus the
//! applied layer) and the run register ([`crate::run`]), each
//! last-writer-wins on its own [`Stamp`] `(lamport, author)`.
//!
//! **Members and entries.** The members are the roster's desk candidates:
//! only their tiles may appear, and only their inventories are kept. The
//! entries are the members this Mac's owner added, its own half of each
//! pair. A member is *accountable* in a layout if this Mac holds an entry
//! for it or the layout places it; another candidate that happens to be
//! connected (it added this Mac, say) neither has to appear nor is added.
//!
//! **Inventory authority.** Each Mac is authoritative about its own displays
//! only: it sends an [`Inventory`] on every link, and a receiver keeps the
//! most recent one each device sent on its current link. A received layout
//! is adopted only if it validates and every accountable member that is
//! connected and synced has exactly its own displays on it (same displays,
//! same sizes). So a member can move other Macs' displays but never add or
//! resize one, and it can leave out a connected Mac's displays only all
//! together and only where nobody added that Mac. A connected member whose
//! inventory has not arrived on the current link yet is not synced: its
//! tiles are not checked and not shown. The persisted inventory of a
//! disconnected member is used only for that member's own tiles. Tiles of
//! devices that are not desk members are dropped from the effective
//! topology. The layout never authorizes anything.
//!
//! **The applied layer** remembers every tile of an Apply with its native
//! rectangle, including displays that later go away. Only
//! [`Replica::apply_layout`] replaces it, and only for the Macs in the
//! applied layout; automatic re-arranges copy it unchanged. It is exempt
//! from the inventory and overlap checks but keeps the bounds, the 64-tile
//! cap and the member filter, so it cannot change another Mac's live tiles.
//!
//! **Convergence.** A Mac re-arranges and publishes one lamport above
//! everything it has seen when its own displays changed since it last wrote
//! the layout, when the layout it holds misrepresents them, or when it
//! refused a newer layout because a connected Mac's displays are not on it
//! as that Mac sent them. In the last case nobody else may be able to
//! correct the layout, so this Mac does, starting from the refused layout:
//! it is the newest, and it keeps what its writer knew of the Macs this Mac
//! cannot see. A re-arrange is `arrange(peers, remembered: [applied,
//! tiles])`, followed by the held layout's applied layer and tiles when it
//! starts from a refused one. An arrangement that places fewer than two
//! Macs is left out of `remembered` (ADR 0017): it says nothing about where
//! Macs are relative to each other, so two Macs that meet with layouts of
//! their own are both placed afresh, the lower `DeviceId` at its native
//! coordinates, and both compute the same layout. The arranger is
//! deterministic and idempotent, so concurrent re-arranges converge, and a
//! display that is unplugged and plugged back in returns to where it was
//! applied.
//!
//! **Placement.** Where the Macs sit relative to each other is the owner's
//! choice: [`Replica::place`] puts one Mac on a side of another and commits
//! it as an Apply, so the applied layer keeps it through later re-arranges
//! (ADR 0017). The automatic placement is only a starting point.
//!
//! **Bounds.** Stamps have `lamport < 2^62` and an author exactly a
//! `DeviceId` long; local stamps use `checked_add` and are never written at
//! the ceiling. At most 64 tiles, 64 applied tiles and 16 Macs. The author is
//! an unauthenticated tie-break, never an identity.
//!
//! The sender of a document is the authenticated connection peer; the
//! caller has already checked that it is a desk candidate holding an entry
//! on this Mac.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use muster_core::DeviceId;

use crate::arrange::{self, Peer};
use crate::event::Epoch;
use crate::geometry::{
    GeometryError, MAX_PANEL_ID, MAX_PANELS, MAX_PANELS_PER_DEVICE, Panel, Rect, Topology,
};
use crate::run::{Delivery, Run, RunError, RunMerge, RunRegister};

/// Lamport values of every stamp stay below this; a received stamp at or
/// above it is a protocol error.
pub const LAMPORT_CEILING: u64 = 1 << 62;
/// The length of a stamp author: exactly a `DeviceId`.
pub const AUTHOR_LEN: usize = std::mem::size_of::<DeviceId>();
/// Tiles per document (the desk's panel limit).
pub const MAX_TILES: usize = MAX_PANELS;
/// Applied tiles per document.
pub const MAX_APPLIED: usize = MAX_PANELS;
/// Macs per document, in the tiles and in the applied layer.
pub const MAX_DEVICES: usize = 16;
/// Displays per inventory (R72).
pub const MAX_INVENTORY_PANELS: usize = MAX_PANELS_PER_DEVICE;
/// Longest display UUID, in characters, so that the panel id
/// `<device hex>:<uuid>` fits the geometry limit.
pub const MAX_DISPLAY_UUID: usize = MAX_PANEL_ID - 2 * AUTHOR_LEN - 1;

/// A last-writer-wins stamp. The derived order is the LWW order: lamport
/// first, then author bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Stamp {
    pub lamport: u64,
    /// An unauthenticated tie-break, never shown as who did something.
    pub author: DeviceId,
}

impl Stamp {
    /// The stamp of a register nobody has written.
    pub const ZERO: Stamp = Stamp {
        lamport: 0,
        author: DeviceId([0; AUTHOR_LEN]),
    };

    /// A received stamp: the author must be exactly a `DeviceId` long and
    /// the lamport below the ceiling, or the frame is a protocol error.
    pub fn from_wire(lamport: u64, author: &[u8]) -> Result<Stamp, StampError> {
        let author: [u8; AUTHOR_LEN] = author
            .try_into()
            .map_err(|_| StampError::AuthorLength(author.len()))?;
        let stamp = Stamp {
            lamport,
            author: DeviceId(author),
        };
        stamp.check()?;
        Ok(stamp)
    }

    /// Whether the lamport is below the ceiling.
    pub fn check(&self) -> Result<(), StampError> {
        if self.lamport < LAMPORT_CEILING {
            Ok(())
        } else {
            Err(StampError::AboveCeiling(self.lamport))
        }
    }

    /// The stamp of a local write after `highest_seen`. A Mac never writes
    /// at the ceiling.
    pub fn next(highest_seen: u64, author: DeviceId) -> Result<Stamp, StampError> {
        highest_seen
            .checked_add(1)
            .filter(|lamport| *lamport < LAMPORT_CEILING)
            .map(|lamport| Stamp { lamport, author })
            .ok_or(StampError::CeilingReached)
    }
}

/// A stamp outside its bounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StampError {
    /// A received author of this many bytes (protocol error).
    AuthorLength(usize),
    /// A received lamport at or above `2^62` (protocol error).
    AboveCeiling(u64),
    /// A local write would reach the ceiling, so it is not made.
    CeilingReached,
}

impl fmt::Display for StampError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StampError::AuthorLength(n) => {
                write!(f, "stamp author has {n} bytes, not {AUTHOR_LEN}")
            }
            StampError::AboveCeiling(lamport) => {
                write!(f, "stamp lamport {lamport} is not below 2^62")
            }
            StampError::CeilingReached => f.write_str("no stamp left below 2^62"),
        }
    }
}

impl std::error::Error for StampError {}

/// One display of one Mac on the desk, in desk coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    pub device: DeviceId,
    /// The stable display UUID.
    pub uuid: String,
    pub frame: Rect,
}

/// A tile as it was at an Apply, with its native rectangle.
#[derive(Clone, Debug, PartialEq)]
pub struct AppliedTile {
    pub device: DeviceId,
    pub uuid: String,
    pub frame: Rect,
    pub local: Rect,
}

/// One display in a Mac's own inventory, in that Mac's local coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct InventoryPanel {
    pub uuid: String,
    pub name: String,
    pub local: Rect,
    pub built_in: bool,
}

/// A Mac's own displays, as it sent them (`Inventory{rev, panels}`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Inventory {
    /// The owner's persisted counter. It only drops duplicates within one
    /// link and is never compared across links.
    pub rev: u64,
    pub panels: Vec<InventoryPanel>,
}

impl Inventory {
    /// At most 16 displays with valid, unique UUIDs, valid rectangles and
    /// no two overlapping in local coordinates. No displays at all is valid.
    pub fn validate(&self, device: &DeviceId) -> Result<(), DocError> {
        if self.panels.len() > MAX_INVENTORY_PANELS {
            return Err(DocError::InventoryTooLarge(self.panels.len()));
        }
        if self.panels.is_empty() {
            return Ok(());
        }
        if let Some(i) = self.panels.iter().position(|p| !valid_uuid(&p.uuid)) {
            return Err(DocError::InvalidInventory(GeometryError::InvalidPanel(i)));
        }
        Topology::new(
            self.panels
                .iter()
                .map(|p| panel(device, &p.uuid, &p.name, p.local, p.local))
                .collect(),
        )
        .validate()
        .map_err(DocError::InvalidInventory)
    }

    fn panel(&self, uuid: &str) -> Option<&InventoryPanel> {
        self.panels.iter().find(|p| p.uuid == uuid)
    }
}

/// The replicated document (`DeskDoc`): the layout register (stamp, tiles,
/// applied layer) and the run register.
#[derive(Clone, Debug, PartialEq)]
pub struct DeskDoc {
    pub layout: Stamp,
    pub tiles: Vec<Tile>,
    pub applied: Vec<AppliedTile>,
    pub run: Run,
}

impl Default for DeskDoc {
    fn default() -> DeskDoc {
        DeskDoc {
            layout: Stamp::ZERO,
            tiles: Vec::new(),
            applied: Vec::new(),
            run: Run::INITIAL,
        }
    }
}

impl DeskDoc {
    /// The bounds every document must keep, whoever wrote it. A received
    /// document outside them is a protocol error and is dropped whole.
    pub fn check_bounds(&self) -> Result<(), DocError> {
        self.layout.check()?;
        self.run.stamp.check()?;
        if self.tiles.len() > MAX_TILES {
            return Err(DocError::TooManyTiles(self.tiles.len()));
        }
        if self.applied.len() > MAX_APPLIED {
            return Err(DocError::TooManyApplied(self.applied.len()));
        }
        let devices: BTreeSet<DeviceId> = self.tiles.iter().map(|t| t.device).collect();
        if devices.len() > MAX_DEVICES {
            return Err(DocError::TooManyDevices(devices.len()));
        }
        let devices: BTreeSet<DeviceId> = self.applied.iter().map(|t| t.device).collect();
        if devices.len() > MAX_DEVICES {
            return Err(DocError::TooManyDevices(devices.len()));
        }
        let mut seen = BTreeSet::new();
        for (i, tile) in self.applied.iter().enumerate() {
            let valid = valid_uuid(&tile.uuid)
                && tile.frame.is_valid()
                && tile.local.is_valid()
                && tile.frame.width == tile.local.width
                && tile.frame.height == tile.local.height
                && seen.insert((tile.device, tile.uuid.as_str()));
            if !valid {
                return Err(DocError::InvalidApplied(i));
            }
        }
        Ok(())
    }

    /// Layout validation of the tiles: 1 to 64 uniquely identified tiles,
    /// at most 16 per Mac, valid rectangles, no two overlapping.
    pub fn validate_tiles(&self) -> Result<(), GeometryError> {
        validate_tiles(&self.tiles)
    }
}

/// Why a document, an inventory or a local write was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DocError {
    Stamp(StampError),
    TooManyTiles(usize),
    TooManyApplied(usize),
    TooManyDevices(usize),
    /// The applied tile at this index has an invalid UUID or rectangles, or
    /// repeats another.
    InvalidApplied(usize),
    InventoryTooLarge(usize),
    InvalidInventory(GeometryError),
    /// A layout this Mac was asked to write does not validate.
    Invalid(GeometryError),
    /// The device is not a desk member (or is this Mac where a peer is
    /// meant).
    NotMember(DeviceId),
    /// The device is connected but has not sent its inventory on the
    /// current link yet.
    NotSynced(DeviceId),
    /// Nothing is known about the device's displays.
    NoInventory(DeviceId),
    /// The layout adds, drops or resizes a display of this device.
    Misrepresents(DeviceId),
    /// The arrangement has no tiles.
    Empty,
    /// The device has no tiles on the layout, so nothing can be placed
    /// beside it (ADR 0017).
    NotPlaced(DeviceId),
    /// A Mac cannot be placed beside itself.
    NextToItself(DeviceId),
    /// The placement would leave some display that no shared edge reaches.
    Unreachable,
}

impl From<StampError> for DocError {
    fn from(error: StampError) -> DocError {
        DocError::Stamp(error)
    }
}

impl fmt::Display for DocError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DocError::Stamp(error) => write!(f, "{error}"),
            DocError::TooManyTiles(n) => write!(f, "{n} tiles, more than {MAX_TILES}"),
            DocError::TooManyApplied(n) => {
                write!(f, "{n} applied tiles, more than {MAX_APPLIED}")
            }
            DocError::TooManyDevices(n) => write!(f, "{n} Macs, more than {MAX_DEVICES}"),
            DocError::InvalidApplied(i) => write!(f, "applied tile {i} is invalid"),
            DocError::InventoryTooLarge(n) => {
                write!(f, "{n} displays, more than {MAX_INVENTORY_PANELS}")
            }
            DocError::InvalidInventory(error) => write!(f, "invalid inventory: {error}"),
            DocError::Invalid(error) => write!(f, "invalid layout: {error}"),
            DocError::NotMember(device) => write!(f, "{device:?} is not a desk member"),
            DocError::NotSynced(device) => write!(f, "{device:?} has not sent its displays"),
            DocError::NoInventory(device) => write!(f, "no displays known for {device:?}"),
            DocError::Misrepresents(device) => {
                write!(f, "the layout does not match the displays of {device:?}")
            }
            DocError::Empty => f.write_str("the arrangement has no displays"),
            DocError::NotPlaced(device) => write!(f, "{device:?} is not on the layout"),
            DocError::NextToItself(device) => {
                write!(f, "{device:?} cannot be placed beside itself")
            }
            DocError::Unreachable => {
                f.write_str("the placement would leave a display that no edge reaches")
            }
        }
    }
}

impl std::error::Error for DocError {}

/// Why a received layout was not adopted although the frame was in bounds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rejection {
    Invalid(GeometryError),
    /// It adds, drops or resizes a display of this connected member.
    Misrepresents(DeviceId),
}

/// What happened to the layout half of a received document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayoutMerge {
    /// The received stamp is lower; this Mac keeps its layout.
    Older,
    Same,
    Adopted,
    Rejected(Rejection),
}

/// What a received document changed. The two registers merge
/// independently: a layout that cannot be adopted yet never holds back a
/// stop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Received {
    pub layout: LayoutMerge,
    pub run: RunMerge,
}

/// What happened to a received inventory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InventoryMerge {
    /// It replaced what this Mac knew of the device, cache included.
    Applied,
    /// Its `rev` is not above the last one on this link.
    Duplicate,
    /// It came on a link that is not the device's current one.
    OtherLink,
}

/// What this Mac knows of one other Mac.
#[derive(Clone, Debug, Default)]
struct Known {
    /// The device's current control link, while connected.
    link: Option<u64>,
    /// `inventory` arrived on `link`.
    synced: bool,
    /// The most recent inventory: from `link` when synced, otherwise the
    /// persisted cache.
    inventory: Option<Inventory>,
}

/// How far this Mac can trust what it knows of a device's displays.
enum Displays<'a> {
    /// This Mac's own inventory, or a connected member's sent on the
    /// current link.
    Live(&'a Inventory),
    /// A disconnected member, with its persisted inventory if any.
    Cached(Option<&'a Inventory>),
    /// A connected member whose inventory has not arrived on this link.
    Unsynced,
    /// This Mac before its own inventory is known.
    Unknown,
    NotMember,
}

/// What the store keeps of a [`Replica`] across daemon restarts
/// ([`Replica::stored`], [`Replica::restore`]). The inventories of other
/// Macs are kept apart ([`Replica::cached_inventory`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Stored {
    pub doc: DeskDoc,
    /// [`Replica::own_basis`].
    pub own_basis: Option<Inventory>,
    /// [`RunRegister::delivered_by`].
    pub run_delivery: Delivery,
}

/// This Mac's replica of the desk document, with the inventories and
/// membership it is checked against.
#[derive(Clone, Debug)]
pub struct Replica {
    this: DeviceId,
    layout: Stamp,
    tiles: Vec<Tile>,
    applied: Vec<AppliedTile>,
    run: RunRegister,
    /// The highest layout lamport seen in any in-bounds document.
    highest: u64,
    /// The desk members other than this Mac: the roster's desk candidates,
    /// whose tiles may appear on the desk.
    members: BTreeSet<DeviceId>,
    /// The members this Mac holds an entry for.
    entries: BTreeSet<DeviceId>,
    peers: BTreeMap<DeviceId, Known>,
    own: Option<Inventory>,
    /// The own inventory this Mac's tiles were last laid out against: a
    /// tile carries no native rectangle, so re-arranging after a native
    /// change must remember the one the tiles were placed with. A
    /// re-arrange is due while it differs from `own`.
    own_basis: Option<Inventory>,
    /// The newest received layout that was newer than the held one but
    /// refused because it misrepresents a connected member's displays.
    /// While it is set, this Mac re-arranges from it.
    refused: Option<DeskDoc>,
}

impl Replica {
    /// A Mac with no document yet.
    pub fn new(this: DeviceId) -> Replica {
        Replica {
            this,
            layout: Stamp::ZERO,
            tiles: Vec::new(),
            applied: Vec::new(),
            run: RunRegister::new(),
            highest: 0,
            members: BTreeSet::new(),
            entries: BTreeSet::new(),
            peers: BTreeMap::new(),
            own: None,
            own_basis: None,
            refused: None,
        }
    }

    /// The replica as the store last held it. A document, basis or run
    /// value outside its bounds is refused. Without a stored basis, the
    /// first own inventory is taken as the one the tiles were laid out
    /// against.
    pub fn restore(this: DeviceId, stored: Stored) -> Result<Replica, DocError> {
        let Stored {
            doc,
            own_basis,
            run_delivery,
        } = stored;
        doc.check_bounds()?;
        if !doc.tiles.is_empty() {
            validate_tiles(&doc.tiles).map_err(DocError::Invalid)?;
        }
        if let Some(basis) = &own_basis {
            basis.validate(&this)?;
        }
        let mut replica = Replica::new(this);
        replica.run = RunRegister::restore(doc.run, run_delivery)?;
        replica.highest = doc.layout.lamport;
        replica.layout = doc.layout;
        replica.tiles = doc.tiles;
        replica.applied = doc.applied;
        replica.own_basis = own_basis;
        Ok(replica)
    }

    /// What to persist, after every change of [`Replica::doc`].
    pub fn stored(&self) -> Stored {
        Stored {
            doc: self.doc(),
            own_basis: self.own_basis.clone(),
            run_delivery: self.run.delivered_by(),
        }
    }

    pub fn this(&self) -> DeviceId {
        self.this
    }

    /// The whole document, to persist or to send.
    pub fn doc(&self) -> DeskDoc {
        DeskDoc {
            layout: self.layout,
            tiles: self.tiles.clone(),
            applied: self.applied.clone(),
            run: *self.run.run(),
        }
    }

    /// The layout revision an `Enter` pins.
    pub fn layout_stamp(&self) -> Stamp {
        self.layout
    }

    pub fn run(&self) -> &RunRegister {
        &self.run
    }

    pub fn members(&self) -> &BTreeSet<DeviceId> {
        &self.members
    }

    /// The desk members other than this Mac: the roster's desk candidates,
    /// whose tiles may appear and whose inventories are kept.
    pub fn set_members(&mut self, members: impl IntoIterator<Item = DeviceId>) {
        self.members = members.into_iter().filter(|d| *d != self.this).collect();
    }

    pub fn entries(&self) -> &BTreeSet<DeviceId> {
        &self.entries
    }

    /// The Macs this Mac's owner added to the desk (this Mac's half of each
    /// pair). While connected and synced, their displays must be on every
    /// layout this Mac adopts or writes, and a re-arrange places them. Only
    /// those that are also members count.
    pub fn set_entries(&mut self, entries: impl IntoIterator<Item = DeviceId>) {
        self.entries = entries.into_iter().filter(|d| *d != self.this).collect();
    }

    /// The own inventory this Mac's tiles were last laid out against, to
    /// persist with the document ([`Replica::stored`]).
    pub fn own_basis(&self) -> Option<&Inventory> {
        self.own_basis.as_ref()
    }

    /// This Mac's own displays changed (or are first known).
    pub fn set_own_inventory(&mut self, inventory: Inventory) -> Result<(), DocError> {
        inventory.validate(&self.this)?;
        if self.own_basis.is_none() {
            // Nothing records what the tiles were laid out against.
            self.own_basis = Some(inventory.clone());
        }
        self.own = Some(inventory);
        Ok(())
    }

    /// A new current control link to `device`. Until the device's
    /// inventory arrives on it, the device is not synced.
    pub fn link_up(&mut self, device: DeviceId, link: u64) {
        let known = self.peers.entry(device).or_default();
        if known.link != Some(link) {
            known.link = Some(link);
            known.synced = false;
        }
    }

    /// The link ended; what it delivered stays as the cache.
    pub fn link_down(&mut self, device: DeviceId, link: u64) {
        if let Some(known) = self.peers.get_mut(&device) {
            if known.link == Some(link) {
                known.link = None;
                known.synced = false;
            }
        }
    }

    /// The persisted inventory of a device, loaded at start. A device
    /// already synced on a link keeps what the link sent.
    pub fn restore_cache(
        &mut self,
        device: DeviceId,
        inventory: Inventory,
    ) -> Result<(), DocError> {
        inventory.validate(&device)?;
        let known = self.peers.entry(device).or_default();
        if !known.synced {
            known.inventory = Some(inventory);
        }
        Ok(())
    }

    /// An inventory `device` itself sent on `link`. The most recent one on
    /// the current link replaces whatever this Mac knew, the persisted cache
    /// included, whatever its `rev`: an owner that restarted with a lower
    /// counter still wins. Within one link a `rev` not above the last one
    /// is a duplicate.
    pub fn receive_inventory(
        &mut self,
        device: DeviceId,
        link: u64,
        inventory: Inventory,
    ) -> Result<InventoryMerge, DocError> {
        if device == self.this || !self.members.contains(&device) {
            return Err(DocError::NotMember(device));
        }
        inventory.validate(&device)?;
        let known = self.peers.entry(device).or_default();
        if known.link != Some(link) {
            return Ok(InventoryMerge::OtherLink);
        }
        if known.synced
            && known
                .inventory
                .as_ref()
                .is_some_and(|last| inventory.rev <= last.rev)
        {
            return Ok(InventoryMerge::Duplicate);
        }
        known.inventory = Some(inventory);
        known.synced = true;
        Ok(InventoryMerge::Applied)
    }

    /// What to persist for `device`: the most recent inventory it sent.
    pub fn cached_inventory(&self, device: &DeviceId) -> Option<&Inventory> {
        self.peers.get(device)?.inventory.as_ref()
    }

    /// Merges a document from `peer`, the authenticated connection peer
    /// (already gated by the caller as a candidate with an entry here).
    /// A frame outside the bounds is an error and changes nothing; otherwise
    /// the run and layout registers merge independently. A newer layout
    /// refused because it misrepresents a connected member makes a
    /// re-arrange due ([`Replica::rearrange_due`]).
    pub fn receive(&mut self, peer: DeviceId, doc: DeskDoc) -> Result<Received, DocError> {
        if !self.members.contains(&peer) {
            return Err(DocError::NotMember(peer));
        }
        doc.check_bounds()?;
        let run = self.run.merge(peer, doc.run)?;
        let layout = self.merge_layout(&doc);
        match layout {
            LayoutMerge::Adopted => {
                self.layout = doc.layout;
                self.tiles = doc.tiles;
                self.applied = doc.applied;
                if self
                    .refused
                    .as_ref()
                    .is_some_and(|refused| refused.layout <= self.layout)
                {
                    self.refused = None;
                }
            }
            LayoutMerge::Rejected(Rejection::Misrepresents(_)) => {
                if self
                    .refused
                    .as_ref()
                    .is_none_or(|refused| refused.layout < doc.layout)
                {
                    self.refused = Some(doc);
                }
            }
            LayoutMerge::Older | LayoutMerge::Same | LayoutMerge::Rejected(_) => {}
        }
        Ok(Received { layout, run })
    }

    fn merge_layout(&mut self, doc: &DeskDoc) -> LayoutMerge {
        self.highest = self.highest.max(doc.layout.lamport);
        match doc.layout.cmp(&self.layout) {
            std::cmp::Ordering::Less => return LayoutMerge::Older,
            std::cmp::Ordering::Equal => return LayoutMerge::Same,
            std::cmp::Ordering::Greater => {}
        }
        if let Err(error) = validate_tiles(&doc.tiles) {
            return LayoutMerge::Rejected(Rejection::Invalid(error));
        }
        for device in self.accountable(&doc.tiles) {
            if let Displays::Live(inventory) = self.displays(&device) {
                if !matches(&tiles_in(&doc.tiles, &device), inventory) {
                    return LayoutMerge::Rejected(Rejection::Misrepresents(device));
                }
            }
        }
        LayoutMerge::Adopted
    }

    /// Whether this Mac must re-arrange and publish: its own displays
    /// changed since it last wrote the layout, the layout it holds
    /// misrepresents them, or it refused a newer layout that misrepresents
    /// a connected member (nobody else may correct that one). Only the
    /// displays and their native rectangles count: a new name or built-in
    /// flag moves no tile, so it writes no new layout revision (ADR 0017).
    pub fn rearrange_due(&self) -> bool {
        let Some(own) = &self.own else {
            return false;
        };
        self.refused.is_some()
            || self
                .own_basis
                .as_ref()
                .is_some_and(|basis| !same_geometry(basis, own))
            || !matches(&tiles_in(&self.tiles, &self.this), own)
    }

    /// An automatic re-arrange: `arrange(peers, remembered)` over this
    /// Mac's own displays, the live displays of every accountable synced
    /// member and the current tiles of every other accountable member,
    /// published one lamport above everything seen. The base tiles and
    /// applied layer come from the refused layout if there is one (it is
    /// newer), otherwise from the held one; the applied layer is copied
    /// unchanged.
    ///
    /// The remembered arrangements are, in order, the base applied layer,
    /// the base tiles and, when the base is a refused layout, the held
    /// applied layer and tiles, so a pair the held layout arranged keeps its
    /// place beside a newer layout that left it out. An arrangement that
    /// places fewer than two Macs records nothing about where Macs are
    /// relative to each other and is left out (ADR 0017): two Macs that
    /// meet with layouts of their own are both newcomers, the one with the
    /// lower `DeviceId` keeps its native coordinates and the other joins
    /// it, so both compute the same layout whichever of theirs was newer. A
    /// lone Mac re-arranges to its native coordinates.
    pub fn rearrange(&mut self) -> Result<DeskDoc, DocError> {
        if self.own.is_none() {
            return Err(DocError::NoInventory(self.this));
        }
        let (base_tiles, base_applied, held) = match &self.refused {
            Some(refused) => (
                &refused.tiles,
                &refused.applied,
                Some((&self.tiles, &self.applied)),
            ),
            None => (&self.tiles, &self.applied, None),
        };
        let mut devices = self.accountable(base_tiles);
        devices.insert(self.this);
        let mut peers = Vec::new();
        for device in &devices {
            let panels: Vec<Panel> = match self.displays(device) {
                Displays::Live(inventory) => inventory
                    .panels
                    .iter()
                    .map(|p| panel(device, &p.uuid, &p.name, p.local, p.local))
                    .collect(),
                // Without a live inventory, keep the tiles the layout has:
                // the arranger never drops or resizes another Mac's displays.
                Displays::Cached(cache) => tile_panels(device, cache, base_tiles),
                Displays::Unsynced => tile_panels(device, None, base_tiles),
                Displays::Unknown | Displays::NotMember => continue,
            };
            if !panels.is_empty() {
                peers.push(Peer {
                    device: *device,
                    panels,
                });
            }
        }
        let mut sources = vec![
            self.applied_panels(base_applied),
            self.remembered_tiles(base_tiles),
        ];
        if let Some((tiles, applied)) = held {
            sources.push(self.applied_panels(applied));
            sources.push(self.remembered_tiles(tiles));
        }
        sources.retain(|source| relates_macs(source));
        let remembered: Vec<&[Panel]> = sources.iter().map(Vec::as_slice).collect();
        let arranged = arrange::arrange(&peers, &remembered);
        let tiles = arranged
            .panels
            .iter()
            .map(|p| Tile {
                device: p.device,
                uuid: display_uuid(p).to_owned(),
                frame: p.frame,
            })
            .collect();
        let applied = base_applied.clone();
        self.write_layout(tiles, applied)
    }

    /// Apply from the arrangement editor: `draft` becomes the layout, and
    /// the applied layer of every Mac in it is replaced by its draft tiles
    /// with their native rectangles; other Macs' applied tiles stay.
    ///
    /// The draft is the whole layout, held to the rule peers apply: it
    /// places every display this Mac knows live and must show (its own and
    /// every connected entry's), and each Mac in it with exactly its
    /// displays: this Mac's and a synced member's live ones, or a
    /// disconnected member's as the layout (or else its cached inventory)
    /// has them. An entry that is connected but not synced yet cannot be
    /// placed, so the Apply waits for it (`NotSynced`).
    pub fn apply_layout(&mut self, draft: &[Tile]) -> Result<DeskDoc, DocError> {
        validate_tiles(draft).map_err(DocError::Invalid)?;
        let devices: BTreeSet<DeviceId> = draft.iter().map(|t| t.device).collect();
        let mut fresh = Vec::new();
        for device in &devices {
            let reference: Vec<(String, Rect)> = match self.displays(device) {
                Displays::Live(inventory) => inventory
                    .panels
                    .iter()
                    .map(|p| (p.uuid.clone(), p.local))
                    .collect(),
                Displays::Cached(cache) => {
                    let tiles = tile_panels(device, cache, &self.tiles);
                    if !tiles.is_empty() {
                        tiles
                            .iter()
                            .map(|p| (display_uuid(p).to_owned(), p.local))
                            .collect()
                    } else if let Some(cache) = cache {
                        cache
                            .panels
                            .iter()
                            .map(|p| (p.uuid.clone(), p.local))
                            .collect()
                    } else {
                        return Err(DocError::NoInventory(*device));
                    }
                }
                Displays::Unsynced => return Err(DocError::NotSynced(*device)),
                Displays::Unknown => return Err(DocError::NoInventory(*device)),
                Displays::NotMember => return Err(DocError::NotMember(*device)),
            };
            let mine: Vec<&Tile> = draft.iter().filter(|t| t.device == *device).collect();
            if mine.len() != reference.len() {
                return Err(DocError::Misrepresents(*device));
            }
            for tile in mine {
                let Some((_, local)) = reference.iter().find(|(uuid, _)| *uuid == tile.uuid) else {
                    return Err(DocError::Misrepresents(*device));
                };
                if local.width != tile.frame.width || local.height != tile.frame.height {
                    return Err(DocError::Misrepresents(*device));
                }
                fresh.push(AppliedTile {
                    device: *device,
                    uuid: tile.uuid.clone(),
                    frame: tile.frame,
                    local: *local,
                });
            }
        }
        // Nothing this Mac must show may be left out (Flowbar refuses an
        // Apply whose display list changed).
        let required = std::iter::once(self.this).chain(
            self.entries
                .iter()
                .copied()
                .filter(|d| self.members.contains(d)),
        );
        for device in required {
            if devices.contains(&device) {
                continue;
            }
            match self.displays(&device) {
                Displays::Live(inventory) if !inventory.panels.is_empty() => {
                    return Err(DocError::Misrepresents(device));
                }
                Displays::Unsynced => return Err(DocError::NotSynced(device)),
                _ => {}
            }
        }
        let mut applied: Vec<AppliedTile> = self
            .applied
            .iter()
            .filter(|a| !devices.contains(&a.device) && self.is_member(&a.device))
            .cloned()
            .collect();
        applied.extend(fresh);
        if applied.len() > MAX_APPLIED {
            return Err(DocError::TooManyApplied(applied.len()));
        }
        self.write_layout(draft.to_vec(), applied)
    }

    /// Places `device` on `side` of `of` (ADR 0017), the owner's one
    /// arrangement action. `device` keeps its native arrangement and moves
    /// as a whole so that its anchor display touches `of`'s anchor display
    /// on that side ([`arrange::place`]), sliding further along the same
    /// axis only as far as clears the other displays. Every other Mac keeps
    /// its tiles. A Mac's anchor is its only built-in display; else its
    /// display at the native origin (its main display); else its first by
    /// (y, x).
    ///
    /// The result is committed as an Apply ([`Replica::apply_layout`]), so
    /// the applied layer keeps it through later re-arranges, and it is
    /// refused as an Apply would be. `of` must have tiles on the layout
    /// (`NotPlaced`), and a placement that would leave a display no shared
    /// edge reaches is refused (`Unreachable`). Returns the document to
    /// publish and how far `device` slid.
    pub fn place(
        &mut self,
        device: DeviceId,
        side: arrange::Side,
        of: DeviceId,
    ) -> Result<(DeskDoc, f64), DocError> {
        let (draft, slid) = self.placement(device, side, of)?;
        let doc = self.apply_layout(&draft)?;
        Ok((doc, slid))
    }

    /// Whether the held layout has `device` where [`Replica::place`] would
    /// put it now, within half a point. When no placement can be computed
    /// there is nothing to put right, so the answer is yes.
    pub fn placement_holds(&self, device: DeviceId, side: arrange::Side, of: DeviceId) -> bool {
        let Ok((draft, _)) = self.placement(device, side, of) else {
            return true;
        };
        let want = tiles_in(&draft, &device);
        let have = tiles_in(&self.tiles, &device);
        want.len() == have.len()
            && want.iter().all(|w| {
                have.iter()
                    .any(|h| h.uuid == w.uuid && close(&h.frame, &w.frame))
            })
    }

    /// The draft [`Replica::place`] applies, and how far `device` slid.
    fn placement(
        &self,
        device: DeviceId,
        side: arrange::Side,
        of: DeviceId,
    ) -> Result<(Vec<Tile>, f64), DocError> {
        if device == of {
            return Err(DocError::NextToItself(device));
        }
        let other = self.placing(&of)?;
        if other.iter().all(|d| d.frame.is_none()) {
            return Err(DocError::NotPlaced(of));
        }
        // An anchor without a tile: the layout does not show `of`'s
        // displays as they are yet.
        let beside = anchor(&other)
            .and_then(|d| d.frame)
            .ok_or(DocError::Misrepresents(of))?;
        let moving = self.placing(&device)?;
        let Some(moving_anchor) = anchor(&moving) else {
            return Err(DocError::NoInventory(device));
        };
        let moving_anchor = Panel::id_for(&device, &moving_anchor.uuid);
        let moving: Vec<Panel> = moving
            .iter()
            .map(|d| panel(&device, &d.uuid, &d.name, d.local, d.local))
            .collect();
        let mut draft: Vec<Tile> = self
            .tiles
            .iter()
            .filter(|t| t.device != device && self.is_member(&t.device))
            .cloned()
            .collect();
        let fixed: Vec<Panel> = draft
            .iter()
            .map(|t| panel(&t.device, &t.uuid, "", t.frame, t.frame))
            .collect();
        let (moved, slid) = arrange::place(&fixed, &moving, &moving_anchor, &beside, side);
        draft.extend(moved.iter().map(|p| Tile {
            device,
            uuid: display_uuid(p).to_owned(),
            frame: p.frame,
        }));
        let desk: Vec<Panel> = fixed.into_iter().chain(moved).collect();
        if !arrange::is_connected(&desk) {
            return Err(DocError::Unreachable);
        }
        Ok((draft, slid))
    }

    /// A Mac's displays for [`Replica::place`]: live, or for a disconnected
    /// member as [`Replica::apply_layout`] takes them (its tiles, else its
    /// cached inventory), each with its frame on the held tiles if it has
    /// one.
    fn placing(&self, device: &DeviceId) -> Result<Vec<Placing>, DocError> {
        let frame = |uuid: &str| {
            tiles_in(&self.tiles, device)
                .into_iter()
                .find(|t| t.uuid == uuid)
                .map(|t| t.frame)
        };
        match self.displays(device) {
            Displays::Live(inventory) => Ok(inventory
                .panels
                .iter()
                .map(|p| Placing {
                    uuid: p.uuid.clone(),
                    name: p.name.clone(),
                    local: p.local,
                    built_in: p.built_in,
                    frame: frame(&p.uuid),
                })
                .collect()),
            Displays::Cached(cache) => {
                let built_in = |uuid: &str| {
                    cache
                        .and_then(|c| c.panel(uuid))
                        .is_some_and(|p| p.built_in)
                };
                let tiles = tile_panels(device, cache, &self.tiles);
                if !tiles.is_empty() {
                    Ok(tiles
                        .iter()
                        .map(|p| Placing {
                            uuid: display_uuid(p).to_owned(),
                            name: p.name.clone(),
                            local: p.local,
                            built_in: built_in(display_uuid(p)),
                            frame: Some(p.frame),
                        })
                        .collect())
                } else if let Some(cache) = cache {
                    Ok(cache
                        .panels
                        .iter()
                        .map(|p| Placing {
                            uuid: p.uuid.clone(),
                            name: p.name.clone(),
                            local: p.local,
                            built_in: p.built_in,
                            frame: None,
                        })
                        .collect())
                } else {
                    Err(DocError::NoInventory(*device))
                }
            }
            Displays::Unsynced => Err(DocError::NotSynced(*device)),
            Displays::Unknown => Err(DocError::NoInventory(*device)),
            Displays::NotMember => Err(DocError::NotMember(*device)),
        }
    }

    /// The release chord on this Mac: the run register stops the desk.
    /// Returns the document to publish.
    pub fn chord(&mut self) -> Result<DeskDoc, StampError> {
        self.run.chord(self.this)?;
        Ok(self.doc())
    }

    /// Resume after a stop in the newly minted epoch `fresh`. Returns the
    /// document to publish.
    pub fn resume(&mut self, fresh: Epoch) -> Result<DeskDoc, RunError> {
        self.run.resume(self.this, fresh)?;
        Ok(self.doc())
    }

    /// The effective topology: the layout's tiles of this Mac, of synced
    /// members (only tiles that match their live displays) and of
    /// disconnected members (with their cached native rectangles when the
    /// cache matches). Unsynced members and non-members are left out.
    pub fn topology(&self) -> Topology {
        let devices: BTreeSet<DeviceId> = self.tiles.iter().map(|t| t.device).collect();
        let mut panels = Vec::new();
        for device in &devices {
            match self.displays(device) {
                Displays::Live(inventory) => {
                    for tile in tiles_in(&self.tiles, device) {
                        if let Some(p) = inventory.panel(&tile.uuid) {
                            if same_size(&p.local, &tile.frame) {
                                panels
                                    .push(panel(device, &tile.uuid, &p.name, p.local, tile.frame));
                            }
                        }
                    }
                }
                Displays::Cached(cache) => panels.extend(tile_panels(device, cache, &self.tiles)),
                Displays::Unsynced | Displays::Unknown | Displays::NotMember => {}
            }
        }
        Topology::new(panels)
    }

    /// Members with tiles in the layout and no current link: offline tiles.
    pub fn disconnected(&self) -> BTreeSet<DeviceId> {
        self.tiles
            .iter()
            .map(|t| t.device)
            .filter(|d| matches!(self.displays(d), Displays::Cached(_)))
            .collect()
    }

    fn is_member(&self, device: &DeviceId) -> bool {
        *device == self.this || self.members.contains(device)
    }

    /// The members other than this Mac whose live displays a layout with
    /// `tiles` must show exactly: those this Mac holds an entry for and
    /// those the layout places.
    fn accountable(&self, tiles: &[Tile]) -> BTreeSet<DeviceId> {
        self.entries
            .iter()
            .copied()
            .chain(tiles.iter().map(|t| t.device))
            .filter(|d| *d != self.this && self.members.contains(d))
            .collect()
    }

    fn displays(&self, device: &DeviceId) -> Displays<'_> {
        if *device == self.this {
            return self.own.as_ref().map_or(Displays::Unknown, Displays::Live);
        }
        if !self.members.contains(device) {
            return Displays::NotMember;
        }
        match self.peers.get(device) {
            None => Displays::Cached(None),
            Some(Known {
                link: Some(_),
                synced: true,
                inventory: Some(inventory),
            }) => Displays::Live(inventory),
            Some(Known { link: Some(_), .. }) => Displays::Unsynced,
            Some(Known {
                link: None,
                inventory,
                ..
            }) => Displays::Cached(inventory.as_ref()),
        }
    }

    /// An applied layer as remembered panels, members only.
    fn applied_panels(&self, applied: &[AppliedTile]) -> Vec<Panel> {
        applied
            .iter()
            .filter(|a| self.is_member(&a.device))
            .map(|a| panel(&a.device, &a.uuid, "", a.local, a.frame))
            .collect()
    }

    /// Layout tiles as remembered panels, members only, each with the
    /// native rectangle it was laid out against.
    fn remembered_tiles(&self, tiles: &[Tile]) -> Vec<Panel> {
        let devices: BTreeSet<DeviceId> = tiles.iter().map(|t| t.device).collect();
        let mut out = Vec::new();
        for device in &devices {
            match self.displays(device) {
                Displays::Live(inventory) => {
                    let basis = if *device == self.this {
                        self.own_basis.as_ref().unwrap_or(inventory)
                    } else {
                        inventory
                    };
                    for tile in tiles_in(tiles, device) {
                        if let Some(p) = basis.panel(&tile.uuid) {
                            out.push(panel(device, &tile.uuid, "", p.local, tile.frame));
                        }
                    }
                }
                Displays::Cached(cache) => out.extend(tile_panels(device, cache, tiles)),
                Displays::Unsynced => out.extend(tile_panels(device, None, tiles)),
                Displays::Unknown | Displays::NotMember => {}
            }
        }
        out
    }

    fn write_layout(
        &mut self,
        tiles: Vec<Tile>,
        applied: Vec<AppliedTile>,
    ) -> Result<DeskDoc, DocError> {
        if tiles.is_empty() {
            return Err(DocError::Empty);
        }
        validate_tiles(&tiles).map_err(DocError::Invalid)?;
        let candidate = DeskDoc {
            layout: Stamp::next(self.highest, self.this)?,
            tiles,
            applied,
            run: *self.run.run(),
        };
        candidate.check_bounds()?;
        self.highest = candidate.layout.lamport;
        self.layout = candidate.layout;
        self.tiles = candidate.tiles;
        self.applied = candidate.applied;
        self.own_basis = self.own.clone();
        self.refused = None;
        Ok(self.doc())
    }
}

/// One display of a Mac being placed or placed beside (ADR 0017).
struct Placing {
    uuid: String,
    name: String,
    /// Its native rectangle.
    local: Rect,
    built_in: bool,
    /// Its frame on the held tiles, if it has one.
    frame: Option<Rect>,
}

/// The display a Mac is placed by: its only built-in display; else its
/// display at the native origin, its main display; else its first by
/// (y, x).
fn anchor(displays: &[Placing]) -> Option<&Placing> {
    let mut built_in = displays.iter().filter(|d| d.built_in);
    if let (Some(only), None) = (built_in.next(), built_in.next()) {
        return Some(only);
    }
    displays
        .iter()
        .find(|d| d.local.x == 0.0 && d.local.y == 0.0)
        .or_else(|| {
            displays.iter().min_by(|a, b| {
                a.local
                    .y
                    .total_cmp(&b.local.y)
                    .then(a.local.x.total_cmp(&b.local.x))
            })
        })
}

/// Two frames within half a point of each other.
fn close(a: &Rect, b: &Rect) -> bool {
    const TOLERANCE: f64 = 0.5;
    (a.x - b.x).abs() <= TOLERANCE
        && (a.y - b.y).abs() <= TOLERANCE
        && (a.width - b.width).abs() <= TOLERANCE
        && (a.height - b.height).abs() <= TOLERANCE
}

/// Whether `panels` place at least two Macs: only then do they record
/// where Macs are relative to each other (ADR 0017).
fn relates_macs(panels: &[Panel]) -> bool {
    panels
        .first()
        .is_some_and(|first| panels.iter().any(|p| p.device != first.device))
}

fn tiles_in<'t>(tiles: &'t [Tile], device: &DeviceId) -> Vec<&'t Tile> {
    tiles.iter().filter(|t| t.device == *device).collect()
}

/// A device's `tiles` as desk panels, for a device without a live
/// inventory. The native rectangles come from `cache` when it matches every
/// tile; otherwise each tile's desk frame stands in for it (all or nothing,
/// so they never overlap).
fn tile_panels(device: &DeviceId, cache: Option<&Inventory>, tiles: &[Tile]) -> Vec<Panel> {
    let tiles = tiles_in(tiles, device);
    let cache = cache.filter(|c| matches(&tiles, c));
    tiles
        .iter()
        .map(|tile| match cache.and_then(|c| c.panel(&tile.uuid)) {
            Some(p) => panel(device, &tile.uuid, &p.name, p.local, tile.frame),
            None => panel(device, &tile.uuid, "", tile.frame, tile.frame),
        })
        .collect()
}

fn valid_uuid(uuid: &str) -> bool {
    !uuid.is_empty() && uuid.chars().count() <= MAX_DISPLAY_UUID
}

fn same_size(a: &Rect, b: &Rect) -> bool {
    a.width == b.width && a.height == b.height
}

fn panel(device: &DeviceId, uuid: &str, name: &str, local: Rect, frame: Rect) -> Panel {
    Panel {
        id: Panel::id_for(device, uuid),
        device: *device,
        name: name.to_owned(),
        local,
        frame,
    }
}

/// The display UUID of a panel built by [`panel`].
fn display_uuid(panel: &Panel) -> &str {
    let prefix_len = 2 * AUTHOR_LEN + 1;
    panel.id.get(prefix_len..).unwrap_or("")
}

/// Whether two inventories of one Mac have the same displays at the same
/// native rectangles, in any order; names and built-in flags aside. UUIDs
/// are unique within a validated inventory.
fn same_geometry(a: &Inventory, b: &Inventory) -> bool {
    a.panels.len() == b.panels.len()
        && a.panels
            .iter()
            .all(|p| b.panel(&p.uuid).is_some_and(|q| q.local == p.local))
}

/// Whether `tiles` are exactly the displays of `inventory`: the same UUIDs,
/// each the same size. Both sides are validated, so UUIDs are unique.
fn matches(tiles: &[&Tile], inventory: &Inventory) -> bool {
    tiles.len() == inventory.panels.len()
        && tiles.iter().all(|tile| {
            inventory
                .panel(&tile.uuid)
                .is_some_and(|p| same_size(&p.local, &tile.frame))
        })
}

fn validate_tiles(tiles: &[Tile]) -> Result<(), GeometryError> {
    if let Some(i) = tiles.iter().position(|t| !valid_uuid(&t.uuid)) {
        return Err(GeometryError::InvalidPanel(i));
    }
    Topology::new(
        tiles
            .iter()
            .map(|t| panel(&t.device, &t.uuid, "", t.frame, t.frame))
            .collect(),
    )
    .validate()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arrange::Side;
    use crate::run::{RunReason, Transition, mint_epoch};

    // Mac-A (this Mac unless a test says otherwise), Mac-B, Mac-C, and Mac-D,
    // which is not a desk member.
    const A: DeviceId = DeviceId([1; 32]);
    const B: DeviceId = DeviceId([2; 32]);
    const C: DeviceId = DeviceId([3; 32]);
    const D: DeviceId = DeviceId([4; 32]);

    fn display(uuid: &str, x: f64, width: f64) -> InventoryPanel {
        InventoryPanel {
            uuid: uuid.to_owned(),
            name: uuid.to_owned(),
            local: Rect::new(x, 0.0, width, 100.0),
            built_in: false,
        }
    }

    fn inventory(rev: u64, panels: &[InventoryPanel]) -> Inventory {
        Inventory {
            rev,
            panels: panels.to_vec(),
        }
    }

    fn tile(device: DeviceId, uuid: &str, x: f64, width: f64) -> Tile {
        Tile {
            device,
            uuid: uuid.to_owned(),
            frame: Rect::new(x, 0.0, width, 100.0),
        }
    }

    fn layout(author: DeviceId, lamport: u64, tiles: Vec<Tile>) -> DeskDoc {
        DeskDoc {
            layout: Stamp { lamport, author },
            tiles,
            applied: Vec::new(),
            run: Run::INITIAL,
        }
    }

    /// Mac `this` with desk members `members` and entries `entries`, linked
    /// on link 1 to `linked` and synced with them. Every Mac has one
    /// 100-point display (`a1`, `b1`, ...).
    fn replica(
        this: DeviceId,
        members: &[DeviceId],
        entries: &[DeviceId],
        linked: &[DeviceId],
    ) -> Replica {
        let mut replica = Replica::new(this);
        replica.set_members(members.iter().copied());
        replica.set_entries(entries.iter().copied());
        replica
            .set_own_inventory(inventory(1, &[display(&name(this), 0.0, 100.0)]))
            .unwrap();
        for &peer in linked.iter().filter(|m| **m != this) {
            replica.link_up(peer, 1);
            replica
                .receive_inventory(peer, 1, inventory(1, &[display(&name(peer), 0.0, 100.0)]))
                .unwrap();
        }
        replica
    }

    /// Mac `this` paired with every one of `members`, all connected and
    /// synced.
    fn connected(this: DeviceId, members: &[DeviceId]) -> Replica {
        replica(this, members, members, members)
    }

    fn frame(doc: &DeskDoc, uuid: &str) -> Rect {
        doc.tiles.iter().find(|t| t.uuid == uuid).unwrap().frame
    }

    fn name(device: DeviceId) -> String {
        format!("{}1", (b'a' + device.0[0] - 1) as char)
    }

    fn ids(topology: &Topology) -> Vec<String> {
        let mut ids: Vec<String> = topology.panels.iter().map(|p| p.id.clone()).collect();
        ids.sort();
        ids
    }

    fn id(device: DeviceId, uuid: &str) -> String {
        Panel::id_for(&device, uuid)
    }

    #[test]
    fn inventory_authority() {
        let mut a = connected(A, &[B, C]);
        // Mac-C is disconnected; only its cached inventory is known.
        a.link_down(C, 1);
        let good = vec![
            tile(A, "a1", 0.0, 100.0),
            tile(B, "b1", 100.0, 100.0),
            tile(C, "c1", 200.0, 100.0),
        ];
        assert_eq!(
            a.receive(B, layout(B, 5, good.clone())).unwrap().layout,
            LayoutMerge::Adopted
        );
        assert_eq!(ids(&a.topology()), [id(A, "a1"), id(B, "b1"), id(C, "c1")]);
        assert_eq!(a.disconnected(), BTreeSet::from([C]));

        // A member may move another Mac's displays, but not resize, add or
        // drop one of a connected member's.
        let mut resized = good.clone();
        resized[1] = tile(B, "b1", 100.0, 200.0);
        resized[2] = tile(C, "c1", 300.0, 100.0);
        let mut added = good.clone();
        added.push(tile(B, "b2", 300.0, 100.0));
        let dropped = vec![good[0].clone(), good[2].clone()];
        for (lamport, tiles) in [(6, resized), (7, added), (8, dropped)] {
            assert_eq!(
                a.receive(C, layout(C, lamport, tiles)).unwrap().layout,
                LayoutMerge::Rejected(Rejection::Misrepresents(B))
            );
        }
        assert_eq!(
            a.layout_stamp().lamport,
            5,
            "rejected layouts change nothing"
        );
        assert!(
            a.rearrange_due(),
            "a refused newer layout is for this Mac to correct"
        );

        // An overlapping layout is refused by validation.
        let overlapping = vec![tile(A, "a1", 0.0, 100.0), tile(B, "b1", 50.0, 100.0)];
        assert_eq!(
            a.receive(B, layout(B, 9, overlapping)).unwrap().layout,
            LayoutMerge::Rejected(Rejection::Invalid(GeometryError::Overlap(0, 1)))
        );

        // The cache is used only for a disconnected member's own tiles: it
        // never refuses a layout, and a tile that no longer matches it still
        // shows as an offline tile.
        let mut moved = good.clone();
        moved[2] = tile(C, "c1", 200.0, 150.0);
        moved.push(tile(D, "d1", 400.0, 100.0));
        assert_eq!(
            a.receive(B, layout(B, 10, moved)).unwrap().layout,
            LayoutMerge::Adopted
        );
        assert!(!a.rearrange_due(), "a newer adopted layout supersedes it");
        let topology = a.topology();
        assert_eq!(
            ids(&topology),
            [id(A, "a1"), id(B, "b1"), id(C, "c1")],
            "tiles of non-members are dropped"
        );
        let c1 = &topology.panels[topology.index_of(&id(C, "c1")).unwrap()];
        assert_eq!(c1.frame.width, 150.0);

        // The applied layer is exempt from the inventory and overlap checks,
        // but keeps its bounds.
        let mut with_applied = layout(B, 11, good.clone());
        with_applied.applied = vec![
            AppliedTile {
                device: B,
                uuid: "gone".into(),
                frame: Rect::new(0.0, 0.0, 300.0, 100.0),
                local: Rect::new(0.0, 0.0, 300.0, 100.0),
            },
            AppliedTile {
                device: A,
                uuid: "a1".into(),
                frame: Rect::new(10.0, 0.0, 100.0, 100.0),
                local: Rect::new(0.0, 0.0, 100.0, 100.0),
            },
        ];
        assert_eq!(
            a.receive(B, with_applied.clone()).unwrap().layout,
            LayoutMerge::Adopted
        );
        let mut bad_applied = with_applied.clone();
        bad_applied.layout.lamport = 12;
        bad_applied.applied[0].local.width = f64::NAN;
        assert_eq!(a.receive(B, bad_applied), Err(DocError::InvalidApplied(0)));
        let mut too_many = with_applied;
        too_many.layout.lamport = 12;
        too_many.applied = (0..=MAX_APPLIED)
            .map(|i| AppliedTile {
                device: B,
                uuid: format!("d{i}"),
                frame: Rect::new(0.0, 0.0, 10.0, 10.0),
                local: Rect::new(0.0, 0.0, 10.0, 10.0),
            })
            .collect();
        assert_eq!(
            a.receive(B, too_many),
            Err(DocError::TooManyApplied(MAX_APPLIED + 1))
        );
        assert_eq!(a.layout_stamp().lamport, 11);

        // A layout that misrepresents this Mac's own displays is adopted
        // (it may be the winning one), and this Mac then re-arranges.
        assert!(!a.rearrange_due());
        let mut wrong_self = good.clone();
        wrong_self[0] = tile(A, "a1", -50.0, 150.0);
        assert_eq!(
            a.receive(B, layout(B, 13, wrong_self)).unwrap().layout,
            LayoutMerge::Adopted
        );
        assert!(!ids(&a.topology()).contains(&id(A, "a1")));
        assert!(a.rearrange_due());
        let fixed = a.rearrange().unwrap();
        assert_eq!(
            fixed.layout,
            Stamp {
                lamport: 14,
                author: A
            }
        );
        assert!(!a.rearrange_due());
        assert!(ids(&a.topology()).contains(&id(A, "a1")));

        // While a reconnected member has not sent its inventory on the new
        // link, its tiles are neither checked nor shown.
        a.link_up(B, 2);
        let b_new = vec![
            tile(A, "a1", 0.0, 100.0),
            tile(B, "b1", 100.0, 120.0),
            tile(C, "c1", 220.0, 100.0),
        ];
        assert_eq!(
            a.receive(C, layout(C, 15, b_new)).unwrap().layout,
            LayoutMerge::Adopted
        );
        assert!(!ids(&a.topology()).contains(&id(B, "b1")));
        a.receive_inventory(B, 2, inventory(2, &[display("b1", 0.0, 120.0)]))
            .unwrap();
        assert!(ids(&a.topology()).contains(&id(B, "b1")));

        // A frame from a device that is not a desk member is refused.
        assert_eq!(
            a.receive(D, layout(D, 16, good)),
            Err(DocError::NotMember(D))
        );
    }

    #[test]
    fn lww_converges() {
        let members = [A, B, C];
        let mut a = connected(A, &members);
        let mut b = connected(B, &members);
        let mut c = connected(C, &members);
        let draft = |order: [DeviceId; 3]| -> Vec<Tile> {
            order
                .iter()
                .enumerate()
                .map(|(i, d)| tile(*d, &name(*d), 100.0 * i as f64, 100.0))
                .collect()
        };
        // Three concurrent Applies, all at lamport 1.
        let from_a = a.apply_layout(&draft([A, B, C])).unwrap();
        let from_b = b.apply_layout(&draft([B, C, A])).unwrap();
        let from_c = c.apply_layout(&draft([C, A, B])).unwrap();
        assert_eq!(from_a.layout.lamport, 1);
        assert_eq!(from_c.layout.lamport, 1);

        // Delivered in different orders, every Mac ends with the same
        // document: the highest (lamport, author).
        a.receive(B, from_b.clone()).unwrap();
        a.receive(C, from_c.clone()).unwrap();
        b.receive(C, from_c.clone()).unwrap();
        b.receive(A, from_a.clone()).unwrap();
        c.receive(A, from_a.clone()).unwrap();
        c.receive(B, from_b.clone()).unwrap();
        assert_eq!(a.doc(), from_c);
        assert_eq!(b.doc(), from_c);
        assert_eq!(c.doc(), from_c);
        assert_eq!(
            a.receive(C, from_c.clone()).unwrap().layout,
            LayoutMerge::Same
        );

        // The next writes go above everything seen, and concurrent ones at
        // the same lamport converge on the author.
        let second_a = a.apply_layout(&draft([A, C, B])).unwrap();
        let second_b = b.apply_layout(&draft([B, A, C])).unwrap();
        assert_eq!(
            second_a.layout,
            Stamp {
                lamport: 2,
                author: A
            }
        );
        assert_eq!(
            second_b.layout,
            Stamp {
                lamport: 2,
                author: B
            }
        );
        for replica in [&mut a, &mut b, &mut c] {
            replica.receive(A, second_a.clone()).ok();
            replica.receive(B, second_b.clone()).ok();
        }
        assert_eq!(a.doc(), second_b);
        assert_eq!(b.doc(), second_b);
        assert_eq!(c.doc(), second_b);
        assert_eq!(
            a.receive(B, second_a.clone()).unwrap().layout,
            LayoutMerge::Older
        );

        // The run register converges the same way, independently.
        let stop = a.chord().unwrap();
        b.receive(A, stop.clone()).unwrap();
        c.receive(A, stop).unwrap();
        let resume_b = b.resume(mint_epoch([2; 16])).unwrap();
        let resume_c = c.resume(mint_epoch([3; 16])).unwrap();
        for replica in [&mut a, &mut b, &mut c] {
            replica.receive(C, resume_c.clone()).ok();
            replica.receive(B, resume_b.clone()).ok();
        }
        assert_eq!(a.doc(), b.doc());
        assert_eq!(b.doc(), c.doc());
        assert_eq!(a.run().epoch(), mint_epoch([3; 16]));
        assert_eq!(a.layout_stamp(), second_b.layout, "the layout is untouched");
    }

    #[test]
    fn lamport_ceiling_and_author_length_rejected() {
        let author = [7u8; AUTHOR_LEN];
        for len in [0, AUTHOR_LEN - 1, AUTHOR_LEN + 1, 64] {
            assert_eq!(
                Stamp::from_wire(1, &vec![7; len]),
                Err(StampError::AuthorLength(len))
            );
        }
        assert_eq!(
            Stamp::from_wire(LAMPORT_CEILING - 1, &author),
            Ok(Stamp {
                lamport: LAMPORT_CEILING - 1,
                author: DeviceId(author)
            })
        );
        for lamport in [LAMPORT_CEILING, LAMPORT_CEILING + 1, u64::MAX] {
            assert_eq!(
                Stamp::from_wire(lamport, &author),
                Err(StampError::AboveCeiling(lamport))
            );
        }
        // Local stamps use checked_add and never reach the ceiling.
        assert_eq!(
            Stamp::next(LAMPORT_CEILING - 2, A).map(|s| s.lamport),
            Ok(LAMPORT_CEILING - 1)
        );
        assert_eq!(
            Stamp::next(LAMPORT_CEILING - 1, A),
            Err(StampError::CeilingReached)
        );
        assert_eq!(Stamp::next(u64::MAX, A), Err(StampError::CeilingReached));

        // A frame with either stamp at the ceiling is dropped whole and
        // raises nothing.
        let mut a = connected(A, &[B]);
        let tiles = vec![tile(A, "a1", 0.0, 100.0), tile(B, "b1", 100.0, 100.0)];
        let mut over = layout(B, LAMPORT_CEILING, tiles.clone());
        assert_eq!(
            a.receive(B, over.clone()),
            Err(DocError::Stamp(StampError::AboveCeiling(LAMPORT_CEILING)))
        );
        over.layout.lamport = 3;
        over.run = Run {
            stamp: Stamp {
                lamport: LAMPORT_CEILING,
                author: B,
            },
            active: false,
            epoch: Epoch([0; 16]),
            reason: RunReason::Chord,
        };
        assert_eq!(
            a.receive(B, over),
            Err(DocError::Stamp(StampError::AboveCeiling(LAMPORT_CEILING)))
        );
        assert_eq!(a.doc(), DeskDoc::default());
        assert_eq!(a.rearrange().unwrap().layout.lamport, 1);

        // Just below the ceiling the layout is adopted, and then this Mac
        // cannot write a newer one: it is refused, not written at the ceiling.
        let top = layout(B, LAMPORT_CEILING - 1, tiles.clone());
        assert_eq!(a.receive(B, top).unwrap().layout, LayoutMerge::Adopted);
        assert_eq!(
            a.rearrange(),
            Err(DocError::Stamp(StampError::CeilingReached))
        );
        assert_eq!(
            a.apply_layout(&tiles),
            Err(DocError::Stamp(StampError::CeilingReached))
        );
        assert_eq!(a.layout_stamp().lamport, LAMPORT_CEILING - 1);
    }

    #[test]
    fn owner_restart_with_lower_rev_replaces_cache() {
        let mut a = Replica::new(A);
        a.set_members([B]);
        a.set_entries([B]);
        a.set_own_inventory(inventory(1, &[display("a1", 0.0, 100.0)]))
            .unwrap();
        // The persisted cache from an earlier run: rev 10, b1 100 wide.
        a.restore_cache(B, inventory(10, &[display("b1", 0.0, 100.0)]))
            .unwrap();
        let tiles = vec![tile(A, "a1", 0.0, 100.0), tile(B, "b1", 100.0, 100.0)];
        a.receive(B, layout(B, 1, tiles)).unwrap();
        assert!(ids(&a.topology()).contains(&id(B, "b1")));

        // Mac-B restarted with a lower counter and a changed resolution. On
        // the new link its inventory replaces the cache all the same.
        a.link_up(B, 7);
        assert_eq!(
            a.receive_inventory(B, 7, inventory(3, &[display("b1", 0.0, 200.0)])),
            Ok(InventoryMerge::Applied)
        );
        assert_eq!(a.cached_inventory(&B).map(|i| i.rev), Some(3));
        // Within one link, a rev not above the last one is a duplicate.
        assert_eq!(
            a.receive_inventory(B, 7, inventory(3, &[display("b1", 0.0, 300.0)])),
            Ok(InventoryMerge::Duplicate)
        );
        assert_eq!(
            a.receive_inventory(B, 7, inventory(2, &[display("b1", 0.0, 300.0)])),
            Ok(InventoryMerge::Duplicate)
        );
        // Nothing from a superseded link acts.
        assert_eq!(
            a.receive_inventory(B, 6, inventory(99, &[display("b1", 0.0, 300.0)])),
            Ok(InventoryMerge::OtherLink)
        );
        assert_eq!(a.cached_inventory(&B).unwrap().panels[0].local.width, 200.0);

        // The layout's b1 no longer matches Mac-B's displays: it leaves the
        // topology, a stale layout is refused, and Mac-B's own re-arranged
        // layout is adopted.
        assert!(!ids(&a.topology()).contains(&id(B, "b1")));
        let stale = vec![tile(A, "a1", 0.0, 100.0), tile(B, "b1", 100.0, 100.0)];
        assert_eq!(
            a.receive(B, layout(B, 2, stale)).unwrap().layout,
            LayoutMerge::Rejected(Rejection::Misrepresents(B))
        );
        let current = vec![tile(A, "a1", 0.0, 100.0), tile(B, "b1", 100.0, 200.0)];
        assert_eq!(
            a.receive(B, layout(B, 2, current)).unwrap().layout,
            LayoutMerge::Adopted
        );
        assert!(ids(&a.topology()).contains(&id(B, "b1")));

        // A cache restored later does not replace what the link sent, and
        // once the link ends the latest inventory is what is persisted.
        a.restore_cache(B, inventory(10, &[display("b1", 0.0, 100.0)]))
            .unwrap();
        a.link_down(B, 7);
        assert_eq!(a.cached_inventory(&B).map(|i| i.rev), Some(3));
        // An owner that restarts again starts over on its next link.
        a.link_up(B, 8);
        assert_eq!(
            a.receive_inventory(B, 8, inventory(1, &[display("b1", 0.0, 200.0)])),
            Ok(InventoryMerge::Applied)
        );
    }

    #[test]
    fn auto_rearrange_keeps_applied_layer() {
        let mut a = connected(A, &[B]);
        let both = [display("a1", 0.0, 100.0), display("a2", 100.0, 100.0)];
        a.set_own_inventory(inventory(2, &both)).unwrap();
        // By hand: Mac-A's second display on the far side of Mac-B.
        let draft = vec![
            tile(A, "a1", 0.0, 100.0),
            tile(B, "b1", 100.0, 100.0),
            tile(A, "a2", 200.0, 100.0),
        ];
        let applied_doc = a.apply_layout(&draft).unwrap();
        let applied = applied_doc.applied.clone();
        assert_eq!(applied.len(), 3);
        let a2 = applied.iter().find(|t| t.uuid == "a2").unwrap();
        assert_eq!(a2.local, Rect::new(100.0, 0.0, 100.0, 100.0));
        assert_eq!(a2.frame, Rect::new(200.0, 0.0, 100.0, 100.0));

        // a2 is unplugged: the automatic re-arrange drops its tile and keeps
        // the applied layer as it was.
        a.set_own_inventory(inventory(3, &[display("a1", 0.0, 100.0)]))
            .unwrap();
        assert!(a.rearrange_due());
        let without = a.rearrange().unwrap();
        assert_eq!(without.applied, applied);
        assert!(!without.tiles.iter().any(|t| t.uuid == "a2"));
        assert_eq!(without.layout.lamport, applied_doc.layout.lamport + 1);

        // Plugged back in, a2 returns to where it was applied, not next to
        // a1 where macOS has it.
        a.set_own_inventory(inventory(4, &both)).unwrap();
        assert!(a.rearrange_due());
        let back = a.rearrange().unwrap();
        assert_eq!(back.applied, applied);
        assert_eq!(frame(&back, "a2"), Rect::new(200.0, 0.0, 100.0, 100.0));
        assert_eq!(frame(&back, "a1"), Rect::new(0.0, 0.0, 100.0, 100.0));
        assert_eq!(frame(&back, "b1"), Rect::new(100.0, 0.0, 100.0, 100.0));

        // Every member that adopts the re-arranged layout keeps the same
        // applied layer.
        let mut b = connected(B, &[A]);
        b.receive_inventory(A, 1, inventory(4, &both)).unwrap();
        assert_eq!(
            b.receive(A, back.clone()).unwrap().layout,
            LayoutMerge::Adopted
        );
        assert_eq!(b.doc().applied, applied);
    }

    #[test]
    fn only_apply_replaces_applied() {
        let mut a = connected(A, &[B, C]);
        let first = vec![
            tile(A, "a1", 0.0, 100.0),
            tile(B, "b1", 100.0, 100.0),
            tile(C, "c1", 200.0, 100.0),
        ];
        let applied = a.apply_layout(&first).unwrap().applied;
        assert_eq!(applied.len(), 3);

        // Inventories, links and automatic re-arranges never touch it.
        a.receive_inventory(B, 1, inventory(5, &[display("b1", 0.0, 100.0)]))
            .unwrap();
        a.link_down(C, 1);
        a.set_own_inventory(inventory(2, &[display("a1", 0.0, 100.0)]))
            .unwrap();
        assert!(!a.rearrange_due(), "the same displays need nothing");
        a.set_own_inventory(inventory(3, &[display("a1", 50.0, 100.0)]))
            .unwrap();
        assert!(a.rearrange_due(), "a native change re-arranges");
        assert_eq!(a.rearrange().unwrap().applied, applied);

        // A draft that changes a display is refused and changes nothing.
        let resized = vec![
            tile(A, "a1", 0.0, 100.0),
            tile(B, "b1", 100.0, 150.0),
            tile(C, "c1", 250.0, 100.0),
        ];
        assert_eq!(a.apply_layout(&resized), Err(DocError::Misrepresents(B)));
        // So is a draft that leaves out a display this Mac knows live:
        // Mac-B, connected and synced, or this Mac itself. Peers would
        // refuse that layout.
        let without_b = vec![tile(C, "c1", 0.0, 100.0), tile(A, "a1", 100.0, 100.0)];
        assert_eq!(a.apply_layout(&without_b), Err(DocError::Misrepresents(B)));
        let without_a = vec![tile(B, "b1", 0.0, 100.0), tile(C, "c1", 100.0, 100.0)];
        assert_eq!(a.apply_layout(&without_a), Err(DocError::Misrepresents(A)));
        // And while a connected entry has not sent its displays on its new
        // link, the Apply waits for it.
        a.link_up(B, 2);
        let second = vec![
            tile(C, "c1", 0.0, 100.0),
            tile(A, "a1", 100.0, 100.0),
            tile(B, "b1", 200.0, 100.0),
        ];
        assert_eq!(a.apply_layout(&without_b), Err(DocError::NotSynced(B)));
        assert_eq!(a.apply_layout(&second), Err(DocError::NotSynced(B)));
        assert_eq!(a.doc().applied, applied);

        // Apply replaces the applied tiles of every Mac in the draft, with
        // the native rectangle at the time: here all three, Mac-C placed
        // from the layout while it is disconnected.
        a.receive_inventory(B, 2, inventory(6, &[display("b1", 0.0, 100.0)]))
            .unwrap();
        let doc = a.apply_layout(&second).unwrap();
        assert_eq!(doc.tiles, second);
        let find = |doc: &DeskDoc, device: DeviceId| {
            doc.applied
                .iter()
                .find(|t| t.device == device)
                .unwrap()
                .clone()
        };
        assert_eq!(find(&doc, A).frame.x, 100.0);
        assert_eq!(find(&doc, A).local.x, 50.0, "the native rectangle at Apply");
        assert_eq!(find(&doc, B).frame.x, 200.0);
        assert_eq!(find(&doc, C).frame.x, 0.0);
        assert_eq!(doc.applied.len(), 3);
        let b_applied = find(&doc, B);

        // Mac-B loses its only display: it stays connected with none, and
        // the re-arranged layout has no tile of it. An Apply now has no
        // Mac-B display to place, and Mac-B keeps its applied tile, because
        // it was not in this Apply.
        a.receive_inventory(B, 2, inventory(7, &[])).unwrap();
        a.set_own_inventory(inventory(4, &[display("a1", 0.0, 100.0)]))
            .unwrap();
        let without = a.rearrange().unwrap();
        assert!(without.tiles.iter().all(|t| t.device != B));
        let third = vec![tile(A, "a1", 0.0, 100.0), tile(C, "c1", 100.0, 100.0)];
        let doc = a.apply_layout(&third).unwrap();
        assert_eq!(find(&doc, B), b_applied);
        assert_eq!(find(&doc, C).frame.x, 100.0);
        // When the display comes back, a re-arrange returns it to its
        // applied place.
        a.receive_inventory(B, 2, inventory(8, &[display("b1", 0.0, 100.0)]))
            .unwrap();
        let back = a.rearrange().unwrap();
        assert_eq!(frame(&back, "b1"), b_applied.frame);

        // A Mac that is no longer a member loses its applied tiles at the
        // next Apply (the member filter), and cannot be placed.
        a.set_members([C]);
        assert_eq!(a.apply_layout(&second), Err(DocError::NotMember(B)));
        let last = a.apply_layout(&third).unwrap();
        assert!(last.applied.iter().all(|t| t.device != B));
    }

    #[test]
    fn candidate_without_entry_is_not_required() {
        // On Mac-A, Mac-C is a connected candidate (it added Mac-A) that
        // Mac-A's owner never added; Mac-B is Mac-A's entry.
        let mut a = replica(A, &[B, C], &[B], &[B, C]);
        let ab = vec![tile(A, "a1", 0.0, 100.0), tile(B, "b1", 100.0, 100.0)];
        assert_eq!(
            a.receive(B, layout(B, 1, ab.clone())).unwrap().layout,
            LayoutMerge::Adopted,
            "Mac-C's live displays need not be on the layout"
        );
        assert!(!a.rearrange_due());
        // A re-arrange does not add Mac-C.
        a.set_own_inventory(inventory(2, &[display("a1", 0.0, 120.0)]))
            .unwrap();
        let mine = a.rearrange().unwrap();
        assert!(mine.tiles.iter().all(|t| t.device != C));
        // But Mac-B's displays must be there: a layout without them is
        // refused, because Mac-A holds an entry for Mac-B.
        let only_a = vec![tile(A, "a1", 0.0, 120.0)];
        assert_eq!(
            a.receive(B, layout(B, 3, only_a)).unwrap().layout,
            LayoutMerge::Rejected(Rejection::Misrepresents(B))
        );

        // Once a layout places Mac-C, its displays are checked like any
        // connected Mac's, and a re-arrange keeps them.
        let wrong_c = vec![
            tile(A, "a1", 0.0, 120.0),
            tile(B, "b1", 120.0, 100.0),
            tile(C, "c1", 220.0, 150.0),
        ];
        assert_eq!(
            a.receive(B, layout(B, 4, wrong_c)).unwrap().layout,
            LayoutMerge::Rejected(Rejection::Misrepresents(C))
        );
        let with_c = vec![
            tile(A, "a1", 0.0, 120.0),
            tile(B, "b1", 120.0, 100.0),
            tile(C, "c1", 220.0, 100.0),
        ];
        assert_eq!(
            a.receive(B, layout(B, 5, with_c)).unwrap().layout,
            LayoutMerge::Adopted
        );
        assert!(ids(&a.topology()).contains(&id(C, "c1")));
        a.set_own_inventory(inventory(3, &[display("a1", 0.0, 100.0)]))
            .unwrap();
        let kept = a.rearrange().unwrap();
        assert!(kept.tiles.iter().any(|t| t.device == C));
    }

    #[test]
    fn refused_layout_is_rewritten_on_a_chain() {
        // Mac-A and Mac-C are each paired with Mac-B only, and not with
        // each other.
        let all = [A, B, C];
        let mut a = replica(A, &all, &[B], &[B]);
        let mut b = replica(B, &all, &[A, C], &[A, C]);
        let mut c = replica(C, &all, &[B], &[B]);
        let start = b.rearrange().unwrap();
        assert_eq!(start.tiles.len(), 3, "Mac-B places both of its entries");
        for replica in [&mut a, &mut c] {
            assert_eq!(
                replica.receive(B, start.clone()).unwrap().layout,
                LayoutMerge::Adopted
            );
            assert!(!replica.rearrange_due());
        }

        // Mac-A and Mac-C change displays at the same time. Each writes a
        // layout with the other's stale tiles, which it cannot know better.
        let wide_a = inventory(2, &[display("a1", 0.0, 150.0)]);
        let wide_c = inventory(2, &[display("c1", 0.0, 120.0)]);
        a.set_own_inventory(wide_a.clone()).unwrap();
        c.set_own_inventory(wide_c.clone()).unwrap();
        let from_a = a.rearrange().unwrap();
        let from_c = c.rearrange().unwrap();

        // Mac-B holds both new inventories and refuses both layouts, so it
        // re-arranges: nobody else can correct them.
        b.receive_inventory(A, 1, wide_a).unwrap();
        b.receive_inventory(C, 1, wide_c).unwrap();
        assert_eq!(
            b.receive(A, from_a).unwrap().layout,
            LayoutMerge::Rejected(Rejection::Misrepresents(C))
        );
        assert_eq!(
            b.receive(C, from_c).unwrap().layout,
            LayoutMerge::Rejected(Rejection::Misrepresents(A))
        );
        assert!(b.rearrange_due());
        let from_b = b.rearrange().unwrap();
        assert_eq!(from_b.layout.lamport, 3);
        assert!(!b.rearrange_due());
        for replica in [&mut a, &mut c] {
            assert_eq!(
                replica.receive(B, from_b.clone()).unwrap().layout,
                LayoutMerge::Adopted
            );
            assert!(!replica.rearrange_due());
        }

        // Every replica holds the same layout, with both new displays.
        assert_eq!(a.doc(), from_b);
        assert_eq!(c.doc(), from_b);
        assert_eq!(frame(&from_b, "a1").width, 150.0);
        assert_eq!(frame(&from_b, "c1").width, 120.0);
        assert_eq!(ids(&b.topology()).len(), 3);
    }

    #[test]
    fn rewrite_starts_from_the_refused_layout() {
        // Mac-A is paired with Mac-B and Mac-C, Mac-B also with Mac-E; no
        // other pairs. Mac-A sees Mac-C live and Mac-E only through the
        // layout; Mac-B sees Mac-E live and Mac-C only through the layout.
        const E: DeviceId = DeviceId([5; 32]);
        let all = [A, B, C, E];
        let mut a = replica(A, &all, &[B, C], &[B, C]);
        let mut b = replica(B, &all, &[A, E], &[A, E]);
        let mut c = replica(C, &all, &[A], &[A]);
        let mut e = replica(E, &all, &[B], &[B]);

        // Mac-A places itself and its entries; Mac-B refuses that layout
        // because its entry Mac-E is missing, and adds Mac-E from it.
        let first = a.rearrange().unwrap();
        assert_eq!(
            b.receive(A, first).unwrap().layout,
            LayoutMerge::Rejected(Rejection::Misrepresents(E))
        );
        let start = b.rearrange().unwrap();
        assert_eq!(start.tiles.len(), 4);
        for (replica, peer) in [(&mut a, B), (&mut c, A), (&mut e, B)] {
            assert_eq!(
                replica.receive(peer, start.clone()).unwrap().layout,
                LayoutMerge::Adopted
            );
            assert!(!replica.rearrange_due());
        }

        // Mac-C and Mac-E change displays at the same time.
        let wide_c = inventory(2, &[display("c1", 0.0, 150.0)]);
        let wide_e = inventory(2, &[display("e1", 0.0, 120.0)]);
        c.set_own_inventory(wide_c.clone()).unwrap();
        e.set_own_inventory(wide_e.clone()).unwrap();
        let from_c = c.rearrange().unwrap();
        let from_e = e.rearrange().unwrap();
        a.receive_inventory(C, 1, wide_c).unwrap();
        b.receive_inventory(E, 1, wide_e).unwrap();
        assert_eq!(
            a.receive(C, from_c.clone()).unwrap().layout,
            LayoutMerge::Adopted
        );
        assert_eq!(
            b.receive(E, from_e.clone()).unwrap().layout,
            LayoutMerge::Adopted
        );

        // Each relays what it adopted. Mac-E's layout is the newer one, and
        // Mac-A refuses it: its Mac-C tile is stale.
        assert_eq!(b.receive(A, from_c).unwrap().layout, LayoutMerge::Older);
        assert_eq!(
            a.receive(B, from_e).unwrap().layout,
            LayoutMerge::Rejected(Rejection::Misrepresents(C))
        );
        // Mac-A re-arranges from the refused layout, which has Mac-E's new
        // display. Starting from its own held layout instead would write
        // Mac-E's stale tile, Mac-B would refuse that and write Mac-C's
        // stale tile back, and so on for ever.
        assert!(a.rearrange_due());
        let fixed = a.rearrange().unwrap();
        assert_eq!(frame(&fixed, "c1").width, 150.0);
        assert_eq!(frame(&fixed, "e1").width, 120.0);
        for (replica, peer) in [(&mut b, A), (&mut c, A), (&mut e, B)] {
            assert_eq!(
                replica.receive(peer, fixed.clone()).unwrap().layout,
                LayoutMerge::Adopted
            );
            assert!(!replica.rearrange_due());
        }
        for replica in [&a, &b, &c, &e] {
            assert_eq!(replica.doc(), fixed);
        }
    }

    #[test]
    fn doc_bounds_drop_the_whole_frame() {
        let mut a = connected(A, &[B]);
        // Each frame also carries a newer run value, a stop: the whole
        // frame is dropped, so the desk keeps running.
        let stop = Run {
            stamp: Stamp {
                lamport: 1,
                author: B,
            },
            active: false,
            epoch: Epoch([0; 16]),
            reason: RunReason::Chord,
        };
        let row = |devices: &[DeviceId], per_device: usize| -> Vec<Tile> {
            devices
                .iter()
                .flat_map(|d| (0..per_device).map(move |i| (*d, i)))
                .enumerate()
                .map(|(n, (d, i))| tile(d, &format!("d{i}"), 10.0 * n as f64, 10.0))
                .collect()
        };
        let many: Vec<DeviceId> = (1..=17u8).map(|i| DeviceId([i; 32])).collect();
        let applied_of = |devices: &[DeviceId]| -> Vec<AppliedTile> {
            devices
                .iter()
                .map(|d| AppliedTile {
                    device: *d,
                    uuid: "d0".into(),
                    frame: Rect::new(0.0, 0.0, 10.0, 10.0),
                    local: Rect::new(0.0, 0.0, 10.0, 10.0),
                })
                .collect()
        };

        // At the limits the bounds hold: 64 tiles of 16 Macs.
        let mut full = layout(B, 9, row(&many[..16], 4));
        full.applied = applied_of(&many[..16]);
        assert_eq!(full.tiles.len(), MAX_TILES);
        assert_eq!(full.check_bounds(), Ok(()));

        // One more tile, a 17th Mac in the tiles or in the applied layer:
        // each frame is dropped whole, its stop included.
        let mut too_many_tiles = full.clone();
        too_many_tiles.tiles.push(tile(B, "extra", 1000.0, 10.0));
        let too_many_macs = layout(B, 9, row(&many, 1));
        let mut too_many_applied_macs = layout(B, 9, row(&many[..1], 1));
        too_many_applied_macs.applied = applied_of(&many);
        for (mut frame, error) in [
            (too_many_tiles, DocError::TooManyTiles(MAX_TILES + 1)),
            (too_many_macs, DocError::TooManyDevices(MAX_DEVICES + 1)),
            (
                too_many_applied_macs,
                DocError::TooManyDevices(MAX_DEVICES + 1),
            ),
        ] {
            frame.run = stop;
            assert_eq!(a.receive(B, frame), Err(error));
        }
        assert_eq!(a.doc(), DeskDoc::default());
        assert!(a.run().active(), "the dropped stops did nothing");
        assert_eq!(a.run().highest_seen(), 0);

        // In bounds, the stop is adopted even though the layout is not, and
        // only that layout's lamport is seen: the dropped frames' 9 is not.
        let mut in_bounds = layout(B, 5, Vec::new());
        in_bounds.run = stop;
        let received = a.receive(B, in_bounds).unwrap();
        assert_eq!(
            received.run,
            RunMerge::Adopted(Transition {
                was_active: true,
                active: false,
                epoch_changed: false,
            })
        );
        assert!(matches!(
            received.layout,
            LayoutMerge::Rejected(Rejection::Invalid(_))
        ));
        assert_eq!(a.layout_stamp(), Stamp::ZERO);
        assert_eq!(a.rearrange().unwrap().layout.lamport, 6);
    }

    #[test]
    fn restore_round_trip() {
        let mut a = connected(A, &[B]);
        let draft = vec![tile(A, "a1", 0.0, 100.0), tile(B, "b1", 100.0, 100.0)];
        a.apply_layout(&draft).unwrap();
        // Mac-B's chord stops the desk, then Mac-A's musterd restarts.
        let mut b = connected(B, &[A]);
        let stop = b.chord().unwrap();
        a.receive(B, stop).unwrap();
        let stored = a.stored();
        assert_eq!(stored.run_delivery, Delivery::Peer(B));
        assert_eq!(stored.own_basis.as_ref(), a.own_basis());

        let mut restored = Replica::restore(A, stored.clone()).unwrap();
        assert_eq!(restored.doc(), a.doc());
        assert_eq!(restored.stored(), stored);
        assert_eq!(restored.run().delivered_by(), Delivery::Peer(B));
        assert_eq!(restored.run().highest_seen(), 1);
        assert!(!restored.run().active());
        // Mac-A's native arrangement changed while musterd was down.
        restored.set_members([B]);
        restored.set_entries([B]);
        restored
            .set_own_inventory(inventory(9, &[display("a1", 30.0, 100.0)]))
            .unwrap();
        assert!(
            restored.rearrange_due(),
            "a native change made while stopped is followed after a restart"
        );
        let next = restored.rearrange().unwrap();
        assert_eq!(next.layout.lamport, a.layout_stamp().lamport + 1);

        // Without a stored basis, the first own inventory is taken as the
        // basis; an unchanged one needs no re-arrange.
        let mut no_basis = Replica::restore(
            A,
            Stored {
                own_basis: None,
                ..stored.clone()
            },
        )
        .unwrap();
        no_basis.set_members([B]);
        no_basis
            .set_own_inventory(inventory(9, &[display("a1", 0.0, 100.0)]))
            .unwrap();
        assert!(!no_basis.rearrange_due());

        // A stored document outside its bounds or invalid is refused.
        let mut overlapping = stored.clone();
        overlapping.doc.tiles[1].frame.x = 50.0;
        assert_eq!(
            Replica::restore(A, overlapping).unwrap_err(),
            DocError::Invalid(GeometryError::Overlap(0, 1))
        );
        let mut over = stored.clone();
        over.doc.layout.lamport = LAMPORT_CEILING;
        assert_eq!(
            Replica::restore(A, over).unwrap_err(),
            DocError::Stamp(StampError::AboveCeiling(LAMPORT_CEILING))
        );
        let mut bad_basis = stored;
        bad_basis.own_basis = Some(inventory(1, &[display("", 0.0, 100.0)]));
        assert!(matches!(
            Replica::restore(A, bad_basis),
            Err(DocError::InvalidInventory(_))
        ));
    }

    // Placement (ADR 0017).

    fn screen(
        uuid: &str,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        built_in: bool,
    ) -> InventoryPanel {
        InventoryPanel {
            uuid: uuid.to_owned(),
            name: uuid.to_owned(),
            local: Rect::new(x, y, width, height),
            built_in,
        }
    }

    /// A Mac with a built-in display `<prefix>1` and an external display
    /// `<prefix>2` above it, reaching `reach` points further left.
    fn laptop(prefix: char, reach: f64) -> Inventory {
        inventory(
            1,
            &[
                screen(&format!("{prefix}1"), 0.0, 0.0, 1728.0, 1117.0, true),
                screen(
                    &format!("{prefix}2"),
                    -reach,
                    -1080.0,
                    1920.0,
                    1080.0,
                    false,
                ),
            ],
        )
    }

    /// Mac `this` with an entry for `peer`, before they meet: it wrote a
    /// layout of its own displays `solo` times (lamport `solo`).
    fn alone(this: DeviceId, own: &Inventory, peer: DeviceId, solo: u64) -> Replica {
        let mut replica = Replica::new(this);
        replica.set_members([peer]);
        replica.set_entries([peer]);
        replica.set_own_inventory(own.clone()).unwrap();
        for _ in 0..solo {
            replica.rearrange().unwrap();
        }
        replica
    }

    /// [`alone`], then connected to `peer` and synced with its displays.
    fn met(
        this: DeviceId,
        own: &Inventory,
        peer: DeviceId,
        theirs: &Inventory,
        solo: u64,
    ) -> Replica {
        let mut replica = alone(this, own, peer, solo);
        replica.link_up(peer, 1);
        replica.receive_inventory(peer, 1, theirs.clone()).unwrap();
        replica
    }

    /// Two Macs that meet with layouts of their own place the lower
    /// `DeviceId` at its native coordinates and the other beside it, the
    /// same on both, whichever of their own layouts was newer and whether
    /// or not one adopted the other's first.
    #[test]
    fn solo_layouts_converge_with_the_lower_id_native() {
        // Mac-A's displays, Mac-B's, and where Mac-B's go when it joins.
        let cases = [
            (
                laptop('a', 192.0),
                laptop('b', 0.0),
                [
                    Rect::new(1728.0, 0.0, 1728.0, 1117.0),
                    Rect::new(1728.0, -1080.0, 1920.0, 1080.0),
                ],
            ),
            (
                laptop('a', 0.0),
                laptop('b', 192.0),
                [
                    Rect::new(2112.0, 0.0, 1728.0, 1117.0),
                    Rect::new(1920.0, -1080.0, 1920.0, 1080.0),
                ],
            ),
        ];
        for (own_a, own_b, joined) in &cases {
            for (solo_a, solo_b) in [(1, 5), (5, 1)] {
                let mut a = met(A, own_a, B, own_b, solo_a);
                let mut b = met(B, own_b, A, own_a, solo_b);
                let from_a = a.rearrange().unwrap();
                let from_b = b.rearrange().unwrap();
                assert_eq!(from_a.tiles, from_b.tiles, "both Macs compute one layout");
                for p in &own_a.panels {
                    assert_eq!(frame(&from_a, &p.uuid), p.local, "Mac-A stays native");
                }
                assert_eq!([frame(&from_a, "b1"), frame(&from_a, "b2")], *joined);

                // A Mac that adopted the other's own layout first computes
                // the same.
                let mut late = met(A, own_a, B, own_b, 0);
                let lone_b = alone(B, own_b, A, solo_b).doc();
                assert_eq!(
                    late.receive(B, lone_b).unwrap().layout,
                    LayoutMerge::Adopted
                );
                assert!(late.rearrange_due());
                assert_eq!(late.rearrange().unwrap().tiles, from_a.tiles);

                // The newer of the two is kept on both, and neither
                // re-arranges again.
                a.receive(B, from_b.clone()).unwrap();
                b.receive(A, from_a.clone()).unwrap();
                assert_eq!(a.doc(), b.doc());
                assert!(!a.rearrange_due());
                assert!(!b.rearrange_due());
            }
        }
    }

    /// A Mac left alone on the desk re-arranges to its native coordinates:
    /// a layout of one Mac records nothing to keep.
    #[test]
    fn lone_mac_rearranges_to_native() {
        let mut a = connected(A, &[B]);
        let pair = vec![tile(B, "b1", 0.0, 100.0), tile(A, "a1", 100.0, 100.0)];
        assert_eq!(
            a.receive(B, layout(B, 1, pair)).unwrap().layout,
            LayoutMerge::Adopted
        );
        // Mac-B leaves the desk, then Mac-A's display changes.
        a.set_members(Vec::<DeviceId>::new());
        a.set_own_inventory(inventory(2, &[display("a1", 0.0, 120.0)]))
            .unwrap();
        assert!(a.rearrange_due());
        let lone = a.rearrange().unwrap();
        assert_eq!(lone.tiles, vec![tile(A, "a1", 0.0, 120.0)]);
    }

    /// A newer layout one Mac wrote alone, refused because it leaves out a
    /// pair this Mac holds, is re-arranged with that pair where the held
    /// layout has it and the newcomer beside it.
    #[test]
    fn refused_newer_solo_layout_keeps_the_held_pair() {
        // Mac-C is a connected member; Mac-A holds an entry for Mac-B only.
        let mut a = replica(A, &[B, C], &[B], &[B, C]);
        let pair = vec![tile(B, "b1", 0.0, 100.0), tile(A, "a1", 100.0, 100.0)];
        assert_eq!(
            a.receive(B, layout(B, 3, pair)).unwrap().layout,
            LayoutMerge::Adopted
        );
        let solo_c = vec![tile(C, "c1", 0.0, 100.0)];
        assert_eq!(
            a.receive(C, layout(C, 7, solo_c)).unwrap().layout,
            LayoutMerge::Rejected(Rejection::Misrepresents(B))
        );
        assert!(a.rearrange_due());
        let fixed = a.rearrange().unwrap();
        assert_eq!(fixed.layout.lamport, 8);
        assert_eq!(frame(&fixed, "b1"), Rect::new(0.0, 0.0, 100.0, 100.0));
        assert_eq!(frame(&fixed, "a1"), Rect::new(100.0, 0.0, 100.0, 100.0));
        assert_eq!(frame(&fixed, "c1"), Rect::new(200.0, 0.0, 100.0, 100.0));
    }

    /// Mac-B on every side of Mac-A and Mac-A on every side of Mac-B, each
    /// from the automatic placement. The moved Mac keeps its native
    /// arrangement, its built-in display meets the other's on the side
    /// asked unless it has to slide clear, the other Mac stays where it
    /// was, the applied layer holds every display with its native
    /// rectangle, and the peer adopts the result.
    #[test]
    fn place_on_every_side_in_both_orders() {
        let (own_a, own_b) = (laptop('a', 192.0), laptop('b', 0.0));
        let built_in = |x, y| Rect::new(x, y, 1728.0, 1117.0);
        let external = |x, y| Rect::new(x, y, 1920.0, 1080.0);
        // (moved, side, of, slid, the moved Mac's built-in, its external)
        let cases = [
            (
                B,
                Side::Right,
                A,
                0.0,
                built_in(1728.0, 0.0),
                external(1728.0, -1080.0),
            ),
            (
                B,
                Side::Left,
                A,
                384.0,
                built_in(-2112.0, 0.0),
                external(-2112.0, -1080.0),
            ),
            (
                B,
                Side::Above,
                A,
                1080.0,
                built_in(0.0, -2197.0),
                external(0.0, -3277.0),
            ),
            (
                B,
                Side::Below,
                A,
                1080.0,
                built_in(0.0, 2197.0),
                external(0.0, 1117.0),
            ),
            (
                A,
                Side::Right,
                B,
                384.0,
                built_in(3840.0, 0.0),
                external(3648.0, -1080.0),
            ),
            (
                A,
                Side::Left,
                B,
                0.0,
                built_in(0.0, 0.0),
                external(-192.0, -1080.0),
            ),
            (
                A,
                Side::Above,
                B,
                1080.0,
                built_in(1728.0, -2197.0),
                external(1536.0, -3277.0),
            ),
            (
                A,
                Side::Below,
                B,
                1080.0,
                built_in(1728.0, 2197.0),
                external(1536.0, 1117.0),
            ),
        ];
        for (moved, side, of, slid, inner, outer) in cases {
            let what = format!("{} {side:?} of {}", name(moved), name(of));
            let mut a = met(A, &own_a, B, &own_b, 0);
            let mut b = met(B, &own_b, A, &own_a, 0);
            let auto = a.rearrange().unwrap();
            b.receive(A, auto.clone()).unwrap();

            let (doc, distance) = a.place(moved, side, of).unwrap();
            assert_eq!(distance, slid, "{what}");
            assert_eq!(doc.layout.lamport, auto.layout.lamport + 1);
            let (one, two) = if moved == A {
                ("a1", "a2")
            } else {
                ("b1", "b2")
            };
            assert_eq!(frame(&doc, one), inner, "{what}");
            assert_eq!(frame(&doc, two), outer, "{what}");
            for kept in auto.tiles.iter().filter(|t| t.device == of) {
                assert_eq!(frame(&doc, &kept.uuid), kept.frame, "{what}");
            }
            assert_eq!(doc.applied.len(), 4);
            for tile in &doc.applied {
                let own = if tile.device == A { &own_a } else { &own_b };
                assert_eq!(tile.local, own.panel(&tile.uuid).unwrap().local);
                assert_eq!(tile.frame, frame(&doc, &tile.uuid));
            }
            assert!(connected_tiles(&doc), "{what}");
            assert!(a.placement_holds(moved, side, of), "{what}");

            assert_eq!(
                b.receive(A, doc.clone()).unwrap().layout,
                LayoutMerge::Adopted
            );
            assert!(!b.rearrange_due(), "{what}");
            assert_eq!(b.doc(), doc);
        }
    }

    fn connected_tiles(doc: &DeskDoc) -> bool {
        let panels: Vec<Panel> = doc
            .tiles
            .iter()
            .map(|t| panel(&t.device, &t.uuid, "", t.frame, t.frame))
            .collect();
        arrange::is_connected(&panels)
    }

    /// The anchor is a Mac's only built-in display; from a Mac that sends
    /// no built-in flag (older than archived ADR 0451), its main display.
    #[test]
    fn place_falls_back_to_the_main_display() {
        let own_a = inventory(1, &[screen("a1", 0.0, 0.0, 1000.0, 700.0, false)]);
        // Mac-B's main display is external, its built-in display below it.
        let own_b = |built_in| {
            inventory(
                1,
                &[
                    screen("b2", 0.0, 0.0, 1920.0, 1080.0, false),
                    screen("b1", 0.0, 1080.0, 1728.0, 1117.0, built_in),
                ],
            )
        };
        let mut a = met(A, &own_a, B, &own_b(true), 0);
        a.rearrange().unwrap();
        let (doc, _) = a.place(B, Side::Right, A).unwrap();
        assert_eq!(frame(&doc, "b1"), Rect::new(1000.0, 0.0, 1728.0, 1117.0));
        assert_eq!(
            frame(&doc, "b2"),
            Rect::new(1000.0, -1080.0, 1920.0, 1080.0)
        );

        let mut a = met(A, &own_a, B, &own_b(false), 0);
        a.rearrange().unwrap();
        let (doc, _) = a.place(B, Side::Right, A).unwrap();
        assert_eq!(frame(&doc, "b2"), Rect::new(1000.0, 0.0, 1920.0, 1080.0));
        assert_eq!(frame(&doc, "b1"), Rect::new(1000.0, 1080.0, 1728.0, 1117.0));
    }

    /// What a placement refuses; a refusal changes nothing.
    #[test]
    fn place_refusals() {
        // Mac-C is a connected member that Mac-A never added, so it is not
        // on the layout.
        let mut a = replica(A, &[B, C], &[B], &[B, C]);
        a.rearrange().unwrap();
        let before = a.doc();
        assert_eq!(a.place(B, Side::Right, C), Err(DocError::NotPlaced(C)));
        assert_eq!(a.place(B, Side::Right, B), Err(DocError::NextToItself(B)));
        assert_eq!(a.place(D, Side::Right, A), Err(DocError::NotMember(D)));
        assert_eq!(a.place(B, Side::Right, D), Err(DocError::NotMember(D)));
        a.link_up(B, 2);
        assert_eq!(a.place(B, Side::Left, A), Err(DocError::NotSynced(B)));
        assert_eq!(a.place(A, Side::Left, B), Err(DocError::NotSynced(B)));
        assert_eq!(a.doc(), before);

        // On a row Mac-A, Mac-B, Mac-C, moving Mac-B away would leave
        // Mac-C with no edge to the others. Mac-C placed first, it can go.
        let mut a = connected(A, &[B, C]);
        let row = vec![
            tile(A, "a1", 0.0, 100.0),
            tile(B, "b1", 100.0, 100.0),
            tile(C, "c1", 200.0, 100.0),
        ];
        a.apply_layout(&row).unwrap();
        assert_eq!(a.place(B, Side::Left, A), Err(DocError::Unreachable));
        assert_eq!(a.doc().tiles, row);
        a.place(C, Side::Below, A).unwrap();
        let (doc, _) = a.place(B, Side::Left, A).unwrap();
        assert_eq!(frame(&doc, "b1"), Rect::new(-100.0, 0.0, 100.0, 100.0));
        assert_eq!(frame(&doc, "c1"), Rect::new(0.0, 100.0, 100.0, 100.0));
    }

    /// A placement stays through later display changes: the applied layer
    /// keeps each Mac's main display where it was placed, and the other
    /// displays follow macOS around it.
    #[test]
    fn placement_survives_display_changes() {
        let (own_a, own_b) = (laptop('a', 192.0), laptop('b', 0.0));
        let start = || {
            let mut a = met(A, &own_a, B, &own_b, 0);
            let mut b = met(B, &own_b, A, &own_a, 0);
            b.receive(A, a.rearrange().unwrap()).unwrap();
            (a, b)
        };
        let b_tiles = |doc: &DeskDoc| -> Vec<Tile> {
            doc.tiles
                .iter()
                .filter(|t| t.device == B)
                .cloned()
                .collect()
        };
        let wider = inventory(
            2,
            &[
                screen("a1", 0.0, 0.0, 2056.0, 1117.0, true),
                screen("a2", -192.0, -1080.0, 1920.0, 1080.0, false),
            ],
        );
        let narrower = inventory(
            2,
            &[
                screen("a1", 0.0, 0.0, 1512.0, 1117.0, true),
                screen("a2", -192.0, -1080.0, 1920.0, 1080.0, false),
            ],
        );

        // Mac-B right of Mac-A. Mac-A's built-in display gets wider: Mac-B
        // moves right with its edge. Narrower: Mac-B stays, still reached
        // through the external displays.
        let (mut a, _) = start();
        let (right, _) = a.place(B, Side::Right, A).unwrap();
        a.set_own_inventory(wider.clone()).unwrap();
        let after = a.rearrange().unwrap();
        assert_eq!(after.applied, right.applied);
        assert_eq!(frame(&after, "b1"), Rect::new(2056.0, 0.0, 1728.0, 1117.0));
        assert_eq!(
            frame(&after, "b2"),
            Rect::new(2056.0, -1080.0, 1920.0, 1080.0)
        );
        let (mut a, _) = start();
        a.place(B, Side::Right, A).unwrap();
        a.set_own_inventory(narrower).unwrap();
        let after = a.rearrange().unwrap();
        assert_eq!(b_tiles(&after), b_tiles(&right));
        assert!(connected_tiles(&after));

        // Mac-B left of Mac-A. Mac-A's built-in display gets wider: nothing
        // of Mac-B moves.
        let (mut a, mut b) = start();
        let (left, _) = a.place(B, Side::Left, A).unwrap();
        b.receive(A, left.clone()).unwrap();
        a.set_own_inventory(wider).unwrap();
        assert_eq!(b_tiles(&a.rearrange().unwrap()), b_tiles(&left));

        // Mac-B's external display is dragged 300 points right in its
        // Displays settings: Mac-B re-arranges, its built-in display stays
        // where it was placed, and all of Mac-B stays left of Mac-A.
        let dragged = inventory(
            2,
            &[
                screen("b1", 0.0, 0.0, 1728.0, 1117.0, true),
                screen("b2", 300.0, -1080.0, 1920.0, 1080.0, false),
            ],
        );
        b.set_own_inventory(dragged).unwrap();
        assert!(b.rearrange_due());
        let after = b.rearrange().unwrap();
        assert_eq!(frame(&after, "b1"), frame(&left, "b1"));
        let b_right = after
            .tiles
            .iter()
            .filter(|t| t.device == B)
            .map(|t| t.frame.max_x())
            .fold(f64::MIN, f64::max);
        let a_left = after
            .tiles
            .iter()
            .filter(|t| t.device == A)
            .map(|t| t.frame.x)
            .fold(f64::MAX, f64::min);
        assert!(b_right <= a_left, "{after:#?}");
        assert!(connected_tiles(&after));
    }

    /// A placement that a concurrent re-arrange on the other Mac undid is
    /// noticed, and placing again restores it on both (critic U3-1).
    #[test]
    fn placement_holds_until_a_concurrent_rearrange_undoes_it() {
        let (own_a, own_b) = (laptop('a', 192.0), laptop('b', 0.0));
        let mut a = met(A, &own_a, B, &own_b, 0);
        let mut b = met(B, &own_b, A, &own_a, 0);
        b.receive(A, a.rearrange().unwrap()).unwrap();
        let (placed, _) = a.place(B, Side::Left, A).unwrap();
        assert!(a.placement_holds(B, Side::Left, A));
        assert!(!a.placement_holds(B, Side::Right, A));

        // Before Mac-B hears of it, its displays change and it re-arranges
        // from the layout it holds, at the same lamport: its author wins.
        let dragged = inventory(
            2,
            &[
                screen("b1", 0.0, 0.0, 1728.0, 1117.0, true),
                screen("b2", 300.0, -1080.0, 1920.0, 1080.0, false),
            ],
        );
        b.set_own_inventory(dragged.clone()).unwrap();
        let rearranged = b.rearrange().unwrap();
        assert_eq!(rearranged.layout.lamport, placed.layout.lamport);
        a.receive_inventory(B, 1, dragged).unwrap();
        assert_eq!(
            a.receive(B, rearranged.clone()).unwrap().layout,
            LayoutMerge::Adopted
        );
        assert_eq!(b.receive(A, placed).unwrap().layout, LayoutMerge::Older);
        assert!(!a.placement_holds(B, Side::Left, A));

        // Placing again goes above both, and Mac-B adopts it.
        let (again, _) = a.place(B, Side::Left, A).unwrap();
        assert!(again.layout > rearranged.layout);
        assert_eq!(
            b.receive(A, again.clone()).unwrap().layout,
            LayoutMerge::Adopted
        );
        assert!(b.placement_holds(B, Side::Left, A));
        assert!(!b.rearrange_due());

        // Where no placement can be computed there is nothing to restore.
        a.link_up(B, 2);
        assert!(a.placement_holds(B, Side::Left, A));
    }

    /// A display's new name or built-in flag moves no tile, so no
    /// re-arrange is due and no layout revision is written, also against a
    /// basis stored before archived ADR 0451 with every flag false. Only the
    /// displays and their native rectangles count, in any order.
    #[test]
    fn flag_or_name_change_needs_no_rearrange() {
        let before = inventory(
            1,
            &[
                screen("a1", 0.0, 0.0, 1728.0, 1117.0, false),
                screen("a2", 1728.0, 0.0, 1920.0, 1080.0, false),
            ],
        );
        let mut a = met(A, &before, B, &laptop('b', 0.0), 0);
        let auto = a.rearrange().unwrap();
        assert!(!a.rearrange_due());

        // The built-in flag is read late (a lid opened, or the first read
        // after an upgrade), a display is renamed, and the displays come in
        // another order.
        let mut renamed = screen("a2", 1728.0, 0.0, 1920.0, 1080.0, false);
        renamed.name = "Studio".to_owned();
        let flagged = inventory(2, &[renamed, screen("a1", 0.0, 0.0, 1728.0, 1117.0, true)]);
        a.set_own_inventory(flagged.clone()).unwrap();
        assert!(!a.rearrange_due());
        assert_eq!(a.layout_stamp(), auto.layout);

        // The same after a restart, against the basis stored with every
        // flag false.
        let mut restored = Replica::restore(A, a.stored()).unwrap();
        assert_eq!(restored.own_basis(), Some(&before));
        restored.set_own_inventory(flagged).unwrap();
        assert!(!restored.rearrange_due());

        // A display that moved in this Mac's own coordinates re-arranges.
        a.set_own_inventory(inventory(
            3,
            &[
                screen("a1", 0.0, 0.0, 1728.0, 1117.0, true),
                screen("a2", 1728.0, 100.0, 1920.0, 1080.0, false),
            ],
        ))
        .unwrap();
        assert!(a.rearrange_due());
    }
}
