// Portions of this file are ported from Flowbar `Sources/Flowbar/Universal/
// DeskTopology.swift` and `Tests/FlowbarTests/UniversalControlTests.swift`,
// MIT License, Copyright (c) 2026 Sheng. The full MIT notice is in
// docs/third-party/flowbar-MIT.txt (docs/DESK_INPUT_SPEC.md R4).

//! Desk geometry (docs/DESK_INPUT_SPEC.md R12, R72, R109): the panels of
//! every participating Mac in one plane, the mapping between a Mac's local
//! coordinates and desk coordinates, layout validation, and traversal of
//! shared edges without teleporting.
//!
//! All coordinates are logical points with a top-left origin. A panel keeps
//! its native (local) origin separately from its position on the desk, so a
//! desk arrangement may differ from macOS's own arrangement of a Mac's
//! displays.

use std::collections::BTreeSet;
use std::fmt;

use muster_core::DeviceId;

use crate::event::{Delta, DeskPoint, LocalPoint};

/// Largest absolute coordinate of a valid rectangle (Flowbar `DeskRect.valid`).
pub const MAX_COORDINATE: f64 = 1_000_000.0;
/// Largest absolute delta [`Topology::moved`] accepts (Flowbar `moved`).
pub const MAX_DELTA: f64 = 100_000.0;
/// Panels per desk (Flowbar `DeskTopology.validate`).
pub const MAX_PANELS: usize = 64;
/// Panels per Mac (R72).
pub const MAX_PANELS_PER_DEVICE: usize = 16;
/// Longest panel id, in characters (Flowbar).
pub const MAX_PANEL_ID: usize = 256;
/// Longest panel name, in characters (Flowbar).
pub const MAX_PANEL_NAME: usize = 256;
/// Edge traversal steps per movement (Flowbar `moved`).
const MAX_STEPS: usize = 128;
/// Tolerance when matching a neighbour's edge to the exit point.
const EDGE_EPSILON: f64 = 0.0001;
/// How far inside the far edge a clamped point stays.
const CLAMP_INSET: f64 = 0.001;

/// A rectangle in points: a panel's frame on the desk or its local display
/// bounds (Flowbar `DeskRect`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    pub fn max_x(&self) -> f64 {
        self.x + self.width
    }

    pub fn max_y(&self) -> f64 {
        self.y + self.height
    }

    /// Finite, within ±1,000,000 on every edge, at least 1 × 1 (R72).
    pub fn is_valid(&self) -> bool {
        [
            self.x,
            self.y,
            self.width,
            self.height,
            self.max_x(),
            self.max_y(),
        ]
        .iter()
        .all(|v| v.is_finite() && v.abs() <= MAX_COORDINATE)
            && self.width >= 1.0
            && self.height >= 1.0
    }

    /// Half-open containment: the left and top edges are inside, the right
    /// and bottom edges are not.
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.max_x() && y >= self.y && y < self.max_y()
    }

    /// The nearest point inside the rectangle.
    pub fn clamp(&self, x: f64, y: f64) -> (f64, f64) {
        (
            x.max(self.x).min(self.max_x() - CLAMP_INSET),
            y.max(self.y).min(self.max_y() - CLAMP_INSET),
        )
    }

    /// Whether the two rectangles share an area (touching edges do not).
    pub fn overlaps(&self, other: &Rect) -> bool {
        self.max_x().min(other.max_x()) > self.x.max(other.x)
            && self.max_y().min(other.max_y()) > self.y.max(other.y)
    }

    fn contains_desk(&self, p: DeskPoint) -> bool {
        self.contains(p.x, p.y)
    }

    fn clamp_desk(&self, p: DeskPoint) -> DeskPoint {
        let (x, y) = self.clamp(p.x, p.y);
        DeskPoint { x, y }
    }
}

/// One display of one Mac on the desk (Flowbar `DeskPanel`).
#[derive(Clone, Debug, PartialEq)]
pub struct Panel {
    /// `<device id>:<display UUID>`: the stable CoreGraphics display UUID,
    /// never the session-local display ID (R72). See [`Panel::id_for`].
    pub id: String,
    pub device: DeviceId,
    pub name: String,
    /// The display's bounds in its Mac's local coordinates.
    pub local: Rect,
    /// The panel's place on the desk; same size as `local`.
    pub frame: Rect,
}

impl Panel {
    /// The panel id for a Mac and a display UUID (R72).
    pub fn id_for(device: &DeviceId, display_uuid: &str) -> String {
        format!("{device}:{display_uuid}")
    }

    /// Desk → local: `local = panel.local.origin + (desk - frame.origin)`
    /// (R12; Flowbar `DeskPanel.localPoint`).
    pub fn local_point(&self, p: DeskPoint) -> LocalPoint {
        LocalPoint {
            x: self.local.x + p.x - self.frame.x,
            y: self.local.y + p.y - self.frame.y,
        }
    }

    /// Local → desk: `desk = frame.origin + (local - panel.local.origin)` (R12).
    pub fn desk_point(&self, p: LocalPoint) -> DeskPoint {
        DeskPoint {
            x: self.frame.x + p.x - self.local.x,
            y: self.frame.y + p.y - self.local.y,
        }
    }

    fn is_valid(&self) -> bool {
        !self.id.is_empty()
            && self.id.chars().count() <= MAX_PANEL_ID
            && self.name.chars().count() <= MAX_PANEL_NAME
            && self.local.is_valid()
            && self.frame.is_valid()
            && self.frame.width == self.local.width
            && self.frame.height == self.local.height
    }
}

/// Why a desk layout was refused. Diagnostic, not display text: a shell maps
/// the variant to catalog text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GeometryError {
    /// A desk needs 1 to 64 panels.
    PanelCount(usize),
    /// Two panels share an id.
    DuplicateId(usize, usize),
    /// A Mac contributes more than 16 panels (R72).
    TooManyPanelsOnDevice(DeviceId),
    /// A panel's id, name or rectangles are invalid, or its frame and local
    /// sizes differ.
    InvalidPanel(usize),
    /// Two panels overlap on the desk.
    Overlap(usize, usize),
    /// Two panels of one Mac overlap in that Mac's local coordinates, so a
    /// local point would map to two desk points.
    LocalOverlap(usize, usize),
}

impl fmt::Display for GeometryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GeometryError::PanelCount(n) => {
                write!(f, "desk has {n} panels, outside 1..={MAX_PANELS}")
            }
            GeometryError::DuplicateId(a, b) => write!(f, "panels {a} and {b} share an id"),
            GeometryError::TooManyPanelsOnDevice(device) => {
                write!(
                    f,
                    "device {device:?} has more than {MAX_PANELS_PER_DEVICE} panels"
                )
            }
            GeometryError::InvalidPanel(i) => write!(f, "panel {i} has invalid geometry"),
            GeometryError::Overlap(a, b) => write!(f, "panels {a} and {b} overlap on the desk"),
            GeometryError::LocalOverlap(a, b) => {
                write!(f, "panels {a} and {b} overlap in local coordinates")
            }
        }
    }
}

impl std::error::Error for GeometryError {}

/// Where a stream's pointer is: a panel (by index into
/// [`Topology::panels`]) and a desk point on it (Flowbar
/// `DeskTopology.Position`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Position {
    pub panel: usize,
    pub point: DeskPoint,
}

/// Every panel of the desk (Flowbar `DeskTopology`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Topology {
    pub panels: Vec<Panel>,
}

impl Topology {
    pub fn new(panels: Vec<Panel>) -> Topology {
        Topology { panels }
    }

    /// Layout validation (R72; Flowbar `DeskTopology.validate`): 1 to 64
    /// uniquely identified panels, at most 16 per Mac, every panel with
    /// valid rectangles of equal size, no two panels overlapping on the desk,
    /// and no two panels of one Mac overlapping locally.
    pub fn validate(&self) -> Result<(), GeometryError> {
        let count = self.panels.len();
        if count == 0 || count > MAX_PANELS {
            return Err(GeometryError::PanelCount(count));
        }
        for (i, a) in self.panels.iter().enumerate() {
            if !a.is_valid() {
                return Err(GeometryError::InvalidPanel(i));
            }
            let mut same_device = 1;
            for (j, b) in self.panels.iter().enumerate().skip(i + 1) {
                if a.id == b.id {
                    return Err(GeometryError::DuplicateId(i, j));
                }
                if a.frame.overlaps(&b.frame) {
                    return Err(GeometryError::Overlap(i, j));
                }
                if a.device == b.device {
                    same_device += 1;
                    if a.local.overlaps(&b.local) {
                        return Err(GeometryError::LocalOverlap(i, j));
                    }
                }
            }
            if same_device > MAX_PANELS_PER_DEVICE {
                return Err(GeometryError::TooManyPanelsOnDevice(a.device));
            }
        }
        Ok(())
    }

    /// The panel with this id.
    pub fn index_of(&self, id: &str) -> Option<usize> {
        self.panels.iter().position(|p| p.id == id)
    }

    /// The panel whose desk frame contains `p`.
    pub fn panel_at(&self, p: DeskPoint) -> Option<usize> {
        self.panels
            .iter()
            .position(|panel| panel.frame.contains_desk(p))
    }

    /// The desk position of a Mac's local point: the Mac's panel whose local
    /// bounds contain it, mapped with R12.
    pub fn locate(&self, device: &DeviceId, p: LocalPoint) -> Option<Position> {
        let index = self
            .panels
            .iter()
            .position(|panel| panel.device == *device && panel.local.contains(p.x, p.y))?;
        Some(Position {
            panel: index,
            point: self.panels[index].desk_point(p),
        })
    }

    /// Moves a position by a delta across real shared edge segments (R109;
    /// Flowbar `DeskTopology.moved`): a fast movement never teleports across
    /// a gap, skips an intervening display or crosses at a corner only; a
    /// blocked edge is slid along; contiguous panels of `offline` Macs on the
    /// same scan line are skipped, and an offline corner tile can connect two
    /// arms of an L-shaped desk. A non-finite or too large delta, or a stale
    /// position, leaves the position unchanged.
    pub fn moved(&self, from: Position, delta: Delta, offline: &BTreeSet<DeviceId>) -> Position {
        self.moved_avoiding(from, delta, offline, &BTreeSet::new())
    }

    /// [`Topology::moved`] with the panels of `blocked` Macs treated as
    /// absent (Flowbar routes over a topology without the devices another
    /// stream reserves; a reserved display stays solid, R8 item 3).
    pub fn moved_avoiding(
        &self,
        from: Position,
        delta: Delta,
        offline: &BTreeSet<DeviceId>,
        blocked: &BTreeSet<DeviceId>,
    ) -> Position {
        let Delta { mut dx, mut dy } = delta;
        if !dx.is_finite() || !dy.is_finite() || dx.abs() > MAX_DELTA || dy.abs() > MAX_DELTA {
            return from;
        }
        if from.panel >= self.panels.len() {
            return from;
        }
        let present = |i: usize| !blocked.contains(&self.panels[i].device);
        let is_offline = |i: usize| offline.contains(&self.panels[i].device);
        let mut current = from;
        for _ in 0..MAX_STEPS {
            let r = self.panels[current.panel].frame;
            let p = current.point;
            let end = DeskPoint {
                x: p.x + dx,
                y: p.y + dy,
            };
            if r.contains_desk(end) {
                return Position {
                    panel: current.panel,
                    point: end,
                };
            }
            let tx = if dx > 0.0 {
                (r.max_x() - p.x) / dx
            } else if dx < 0.0 {
                (r.x - p.x) / dx
            } else {
                f64::INFINITY
            };
            let ty = if dy > 0.0 {
                (r.max_y() - p.y) / dy
            } else if dy < 0.0 {
                (r.y - p.y) / dy
            } else {
                f64::INFINITY
            };
            let t = tx.min(ty).clamp(0.0, 1.0);
            let hit = DeskPoint {
                x: p.x + dx * t,
                y: p.y + dy * t,
            };
            let horizontal = tx < ty;
            // The panel across the edge being crossed at `at`, sharing more
            // than a corner with `panel`.
            let adjacent = |panel: usize, at: DeskPoint| -> Option<usize> {
                let r = self.panels[panel].frame;
                (0..self.panels.len()).find(|&i| {
                    if i == panel || !present(i) {
                        return false;
                    }
                    let s = self.panels[i].frame;
                    if horizontal {
                        let edge = if dx > 0.0 { s.x } else { s.max_x() };
                        (edge - at.x).abs() < EDGE_EPSILON
                            && at.y > r.y.max(s.y)
                            && at.y < r.max_y().min(s.max_y())
                    } else {
                        let edge = if dy > 0.0 { s.y } else { s.max_y() };
                        (edge - at.y).abs() < EDGE_EPSILON
                            && at.x > r.x.max(s.x)
                            && at.x < r.max_x().min(s.max_x())
                    }
                })
            };
            let mut entry = hit;
            let mut candidate = adjacent(current.panel, entry);
            let first_neighbor = candidate;
            // Cross only contiguous offline tiles on this same scan line.
            // Ordinary gaps and reserved displays stay solid.
            let mut hops = 0;
            while let Some(tile) = candidate {
                if !is_offline(tile) || hops > self.panels.len() {
                    break;
                }
                let f = self.panels[tile].frame;
                if horizontal {
                    entry.x = if dx > 0.0 { f.max_x() } else { f.x };
                } else {
                    entry.y = if dy > 0.0 { f.max_y() } else { f.y };
                }
                candidate = adjacent(tile, entry);
                hops += 1;
            }
            let neighbor = match candidate {
                Some(n) if !is_offline(n) => n,
                _ => {
                    let exit = first_neighbor.filter(|&f| is_offline(f)).and_then(|first| {
                        self.exit_from_offline(first, current.panel, hit, offline, blocked)
                    });
                    if let Some(exit) = exit {
                        return exit;
                    }
                    // Slide along a blocked edge; never jump over empty space.
                    return Position {
                        panel: current.panel,
                        point: r.clamp_desk(end),
                    };
                }
            };
            current = Position {
                panel: neighbor,
                point: self.panels[neighbor].frame.clamp_desk(entry),
            };
            dx *= 1.0 - t;
            dy *= 1.0 - t;
        }
        current
    }

    /// An offline corner tile can be the only connection between two arms
    /// of an L-shaped desk: follow touching offline tiles from `first` to the
    /// online panel whose shared edge is nearest `entry` (Flowbar
    /// `exitFromOffline`).
    fn exit_from_offline(
        &self,
        first: usize,
        source: usize,
        entry: DeskPoint,
        offline: &BTreeSet<DeviceId>,
        blocked: &BTreeSet<DeviceId>,
    ) -> Option<Position> {
        let count = self.panels.len();
        let mut visited = vec![false; count];
        visited[source] = true;
        visited[first] = true;
        let mut queue = vec![first];
        let mut best = None;
        let mut distance = f64::INFINITY;
        while let Some(tile) = queue.pop() {
            let tile_frame = self.panels[tile].frame;
            for (neighbor, panel) in self.panels.iter().enumerate() {
                if visited[neighbor] || blocked.contains(&panel.device) {
                    continue;
                }
                let Some(edge) = shared_edge(&tile_frame, &panel.frame, entry) else {
                    continue;
                };
                if offline.contains(&panel.device) {
                    visited[neighbor] = true;
                    queue.push(neighbor);
                } else {
                    let d = (edge.x - entry.x).hypot(edge.y - entry.y);
                    if d < distance {
                        distance = d;
                        best = Some(Position {
                            panel: neighbor,
                            point: panel.frame.clamp_desk(edge),
                        });
                    }
                }
            }
        }
        best
    }
}

/// The point of the edge segment `a` and `b` share that is closest to `p`,
/// excluding corner-only contact (Flowbar `sharedEdge`).
fn shared_edge(a: &Rect, b: &Rect, p: DeskPoint) -> Option<DeskPoint> {
    let (y0, y1) = (a.y.max(b.y), a.max_y().min(b.max_y()));
    if y1 > y0 && (a.max_x() == b.x || a.x == b.max_x()) {
        let x = if a.max_x() == b.x { b.x } else { b.max_x() };
        return Some(DeskPoint {
            x,
            y: p.y.max(y0).min(y1),
        });
    }
    let (x0, x1) = (a.x.max(b.x), a.max_x().min(b.max_x()));
    if x1 > x0 && (a.max_y() == b.y || a.y == b.max_y()) {
        let y = if a.max_y() == b.y { b.y } else { b.max_y() };
        return Some(DeskPoint {
            x: p.x.max(x0).min(x1),
            y,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    //! The first five tests are ports of Flowbar's `DeskTopologyTests`
    //! (MIT, Copyright (c) 2026 Sheng; docs/third-party/flowbar-MIT.txt),
    //! R139 item 22 (geometry subset). Devices are synthetic: Mac-A, Mac-B
    //! and Mac-C are `DeviceId([1; 32])`, `([2; 32])` and `([3; 32])`.

    use super::*;

    const A: u8 = 1;
    const B: u8 = 2;
    const C: u8 = 3;

    fn device(n: u8) -> DeviceId {
        DeviceId([n; 32])
    }

    fn set(devices: &[u8]) -> BTreeSet<DeviceId> {
        devices.iter().map(|n| device(*n)).collect()
    }

    /// Flowbar's test helper: a 100 × 100 panel unless sized, local origin
    /// (0, 0) unless given.
    struct P {
        id: &'static str,
        device: u8,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        local_x: f64,
        local_y: f64,
    }

    impl P {
        fn new(id: &'static str, device: u8, x: f64) -> P {
            P {
                id,
                device,
                x,
                y: 0.0,
                width: 100.0,
                height: 100.0,
                local_x: 0.0,
                local_y: 0.0,
            }
        }
        fn y(mut self, y: f64) -> P {
            self.y = y;
            self
        }
        fn size(mut self, width: f64, height: f64) -> P {
            self.width = width;
            self.height = height;
            self
        }
        fn local(mut self, x: f64) -> P {
            self.local_x = x;
            self
        }
        fn build(self) -> Panel {
            Panel {
                id: self.id.to_string(),
                device: device(self.device),
                name: self.id.to_string(),
                local: Rect::new(self.local_x, self.local_y, self.width, self.height),
                frame: Rect::new(self.x, self.y, self.width, self.height),
            }
        }
    }

    fn at(panel: usize, x: f64, y: f64) -> Position {
        Position {
            panel,
            point: DeskPoint { x, y },
        }
    }

    fn d(dx: f64, dy: f64) -> Delta {
        Delta { dx, dy }
    }

    /// Port of `lostCornerDisplayConnectsRemainingArmsWithoutCrossingAnEmptyGap`.
    #[test]
    fn lost_corner_display_connects_remaining_arms() {
        let home = P::new("a", A, 0.0).build();
        let corner = P::new("b", B, 100.0).build();
        let above = P::new("c", C, 150.0).y(-100.0).build();
        let desk = Topology::new(vec![home.clone(), corner, above.clone()]);
        let result = desk.moved(at(0, 99.0, 50.0), d(3.0, 0.0), &set(&[B]));
        assert_eq!(desk.panels[result.panel].id, "c");
        assert!(above.frame.contains_desk(result.point));
        let gap = Topology::new(vec![home, above]);
        let stayed = gap.moved(at(0, 99.0, 50.0), d(3.0, 0.0), &set(&[B]));
        assert_eq!(gap.panels[stayed.panel].id, "a");
    }

    /// Port of `interleavedPanelsKeepTheirOwnNativeOrigins`.
    #[test]
    fn interleaved_panels_keep_native_origins() {
        let desk = Topology::new(vec![
            P::new("a1", A, 0.0).local(-100.0).build(),
            P::new("b", B, 100.0).build(),
            P::new("a2", A, 200.0).local(0.0).build(),
        ]);
        desk.validate().unwrap();
        let position = desk.moved(at(0, 50.0, 50.0), d(175.0, 0.0), &BTreeSet::new());
        let panel = &desk.panels[position.panel];
        assert_eq!(panel.id, "a2");
        assert!((panel.local_point(position.point).x - 25.0).abs() < 0.01);
        let back = desk.moved(position, d(-200.0, 0.0), &BTreeSet::new());
        let panel = &desk.panels[back.panel];
        assert_eq!(panel.id, "a1");
        assert!((panel.local_point(back.point).x + 75.0).abs() < 0.01);
    }

    /// Port of `verticalPartialEdgesAndNegativeCoordinates`.
    #[test]
    fn vertical_partial_edges_negative_coordinates() {
        let desk = Topology::new(vec![
            P::new("a", A, -100.0).y(-100.0).build(),
            P::new("b", B, -50.0)
                .size(50.0, 200.0)
                .local(-500.0)
                .build(),
        ]);
        desk.validate().unwrap();
        let cross = desk.moved(at(0, -25.0, -10.0), d(0.0, 30.0), &BTreeSet::new());
        let panel = &desk.panels[cross.panel];
        assert_eq!(panel.id, "b");
        assert!((panel.local_point(cross.point).x + 475.0).abs() < 0.01);
        let blocked = desk.moved(at(0, -75.0, -10.0), d(0.0, 30.0), &BTreeSet::new());
        assert_eq!(desk.panels[blocked.panel].id, "a");
        assert!(blocked.point.y < 0.0);
    }

    /// Port of `gapsCornersAndLargeDeltasDoNotTeleport`.
    #[test]
    fn gaps_corners_large_deltas_do_not_teleport() {
        let desk = Topology::new(vec![
            P::new("a", A, 0.0).build(),
            P::new("gap", B, 110.0).build(),
            P::new("corner", C, 100.0).y(100.0).build(),
        ]);
        desk.validate().unwrap();
        let far = desk.moved(at(0, 50.0, 50.0), d(500.0, 0.0), &BTreeSet::new());
        assert_eq!(desk.panels[far.panel].id, "a");
        let diagonal = desk.moved(at(0, 50.0, 50.0), d(100.0, 100.0), &BTreeSet::new());
        assert_eq!(desk.panels[diagonal.panel].id, "a");
    }

    /// Port of the geometry half of `invalidAndOverlappingGeometryIsRejected`.
    #[test]
    fn invalid_and_overlapping_rejected() {
        assert_eq!(
            Topology::new(vec![]).validate(),
            Err(GeometryError::PanelCount(0))
        );
        let overlapping = Topology::new(vec![
            P::new("a", A, 0.0).build(),
            P::new("b", B, 99.0).build(),
        ]);
        assert_eq!(overlapping.validate(), Err(GeometryError::Overlap(0, 1)));
        let nan = Topology::new(vec![P::new("a", A, f64::NAN).build()]);
        assert_eq!(nan.validate(), Err(GeometryError::InvalidPanel(0)));
        let mut mismatch = P::new("a", A, 0.0).build();
        mismatch.frame.width = 200.0;
        assert_eq!(
            Topology::new(vec![mismatch]).validate(),
            Err(GeometryError::InvalidPanel(0))
        );
    }

    /// R12: desk = frame.origin + (local - panel.local.origin), and back.
    #[test]
    fn panel_mapping_round_trips() {
        let panel = P::new("b", B, 1728.0)
            .size(1728.0, 1117.0)
            .local(-192.0)
            .build();
        let local = LocalPoint {
            x: -100.5,
            y: 300.25,
        };
        let desk = panel.desk_point(local);
        assert_eq!(
            desk,
            DeskPoint {
                x: 1728.0 + (-100.5 + 192.0),
                y: 300.25
            }
        );
        assert_eq!(panel.local_point(desk), local);
        let topology = Topology::new(vec![P::new("a", A, 0.0).build(), panel]);
        let found = topology.locate(&device(B), local).unwrap();
        assert_eq!(found.panel, 1);
        assert_eq!(found.point, desk);
        assert_eq!(topology.panel_at(desk), Some(1));
        assert_eq!(topology.locate(&device(A), local), None);
        assert_eq!(topology.index_of("b"), Some(1));
        let id = Panel::id_for(&device(A), "37C6A3A1-0000-4000-8000-000000000001");
        assert!(id.ends_with(":37C6A3A1-0000-4000-8000-000000000001"));
        assert!(id.starts_with(&device(A).to_hex()));
    }

    /// R72: at most 16 panels per Mac and 64 per desk; ids unique; panels of
    /// one Mac do not overlap locally; bounds and minimum size hold.
    #[test]
    fn layout_limits() {
        let row = |n: usize, dev: u8| -> Vec<Panel> {
            (0..n)
                .map(|i| Panel {
                    id: format!("{dev}:{i}"),
                    device: device(dev),
                    name: String::new(),
                    local: Rect::new(i as f64 * 10.0, 0.0, 10.0, 10.0),
                    frame: Rect::new(i as f64 * 10.0, f64::from(dev) * 10.0, 10.0, 10.0),
                })
                .collect()
        };
        assert_eq!(Topology::new(row(16, A)).validate(), Ok(()));
        assert_eq!(
            Topology::new(row(17, A)).validate(),
            Err(GeometryError::TooManyPanelsOnDevice(device(A)))
        );
        let sixty_four: Vec<Panel> = (1..=4).flat_map(|dev| row(16, dev)).collect();
        assert_eq!(Topology::new(sixty_four.clone()).validate(), Ok(()));
        let mut too_many = sixty_four;
        too_many.extend(row(1, 5));
        assert_eq!(
            Topology::new(too_many).validate(),
            Err(GeometryError::PanelCount(65))
        );
        let duplicate = Topology::new(vec![
            P::new("a", A, 0.0).build(),
            P::new("a", B, 100.0).build(),
        ]);
        assert_eq!(duplicate.validate(), Err(GeometryError::DuplicateId(0, 1)));
        let local_overlap = Topology::new(vec![
            P::new("a1", A, 0.0).build(),
            P::new("a2", A, 100.0).local(50.0).build(),
        ]);
        assert_eq!(
            local_overlap.validate(),
            Err(GeometryError::LocalOverlap(0, 1))
        );
        let tiny = Topology::new(vec![P::new("a", A, 0.0).size(0.5, 100.0).build()]);
        assert_eq!(tiny.validate(), Err(GeometryError::InvalidPanel(0)));
        let far = Topology::new(vec![P::new("a", A, 999_950.0).build()]);
        assert_eq!(far.validate(), Err(GeometryError::InvalidPanel(0)));
        let mut empty_id = P::new("a", A, 0.0).build();
        empty_id.id.clear();
        assert_eq!(
            Topology::new(vec![empty_id]).validate(),
            Err(GeometryError::InvalidPanel(0))
        );
    }

    /// R109: deltas are applied within a panel, cross a full shared edge
    /// with the remainder, slide along a blocked edge, and never teleport
    /// on bad input.
    #[test]
    fn traversal_basics() {
        let desk = Topology::new(vec![
            P::new("a", A, 0.0).build(),
            P::new("b", B, 100.0).build(),
        ]);
        let none = BTreeSet::new();
        let inside = desk.moved(at(0, 10.0, 10.0), d(5.0, 5.0), &none);
        assert_eq!(inside, at(0, 15.0, 15.0));
        let crossed = desk.moved(at(0, 90.0, 50.0), d(30.0, 0.0), &none);
        assert_eq!(crossed.panel, 1);
        assert!((crossed.point.x - 120.0).abs() < 1e-9);
        let slid = desk.moved(at(0, 50.0, 90.0), d(10.0, 30.0), &none);
        assert_eq!(slid.panel, 0);
        assert!((slid.point.x - 60.0).abs() < 1e-9 && slid.point.y < 100.0);
        for bad in [f64::NAN, f64::INFINITY, 100_001.0] {
            assert_eq!(
                desk.moved(at(0, 50.0, 50.0), d(bad, 0.0), &none),
                at(0, 50.0, 50.0)
            );
        }
        let stale = at(7, 1.0, 1.0);
        assert_eq!(desk.moved(stale, d(1.0, 0.0), &none), stale);
        // A blocked (reserved) Mac's panel is solid.
        let held = desk.moved_avoiding(at(0, 90.0, 50.0), d(30.0, 0.0), &none, &set(&[B]));
        assert_eq!(held.panel, 0);
        // A contiguous offline tile on the same scan line is skipped.
        let line = Topology::new(vec![
            P::new("a", A, 0.0).build(),
            P::new("b", B, 100.0).build(),
            P::new("c", C, 200.0).build(),
        ]);
        let skipped = line.moved(at(0, 95.0, 50.0), d(10.0, 0.0), &set(&[B]));
        assert_eq!(line.panels[skipped.panel].id, "c");
    }
}
