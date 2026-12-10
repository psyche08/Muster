// Portions of this file are ported from Flowbar `Sources/Flowbar/Universal/
// DeskArranger.swift` and `Tests/FlowbarTests/DeskArrangerTests.swift`,
// MIT License, Copyright (c) 2026 Sheng. The full MIT notice is in
// docs/third-party/flowbar-MIT.txt. [`Side`], [`place`] and the
// `place_tests` module are Muster's own (ADR 0451), not from Flowbar.

//! The deterministic desk arranger (ADR 0425; Flowbar `DeskArranger`).
//!
//! It lays out the shared desk from what the Macs report, so that a display
//! plugged in or out, a resolution change or a new main display still leaves
//! a desk the pointer can cross, without a manual edit.
//!
//! Earlier positions are the starting point. A Mac whose displays sat on the
//! desk the way macOS arranges them natively keeps it that way: one of its
//! displays stays where it was, and the rest, including any it just gained,
//! follow the current native arrangement around it, so moving between that
//! Mac's own displays needs no correction. A Mac whose displays were split
//! across the desk by hand keeps each of them where it was put.
//!
//! A display that would overlap another moves to the nearest free spot that
//! touches the desk, a Mac new to the desk joins against the right edge of
//! the display furthest right, and a display or group of displays left
//! without a shared edge moves until it has one: a display the pointer cannot
//! reach is never useful.
//!
//! The result depends only on the peers' displays and the remembered
//! arrangements, never on the order the peers are given in, and arranging an
//! arrangement again leaves it as it is. The shared layout ([`crate::doc`])
//! relies on both: Macs that re-arrange concurrently converge.
//!
//! [`place`] is the owner's one arrangement action (ADR 0451): one Mac, in
//! its native arrangement, beside another Mac's display. It is Muster's own
//! and has no Flowbar counterpart.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use muster_core::DeviceId;

use crate::geometry::{Panel, Rect, Topology};

/// Shortest shared stretch of edge, in points, that counts as a way across.
pub const MINIMUM_SEAM: f64 = 1.0;
/// How much edge a display moved next to another shares with it, at least,
/// when both are that long.
pub const PREFERRED_SEAM: f64 = 200.0;
/// Tolerance when deciding that two edges meet.
const EDGE_EPSILON: f64 = 0.0001;
/// Tolerance when deciding that a Mac's displays keep their native offsets.
const NATIVE_TOLERANCE: f64 = 0.5;

/// One Mac and its displays as macOS arranges them natively: each panel's
/// `local` is its native rectangle; its `frame` is ignored (Flowbar
/// `DeskPeer`).
#[derive(Clone, Debug, PartialEq)]
pub struct Peer {
    pub device: DeviceId,
    pub panels: Vec<Panel>,
}

/// Lays out every display of `peers` on the desk.
///
/// `remembered` holds earlier arrangements, most authoritative first; the
/// shared layout passes its applied layer and then its current tiles. Each
/// Mac's positions come from the first arrangement that has any of its
/// current displays, and only from that one, so they always describe a
/// single moment. The result lists the peers' panels ordered by device, each
/// Mac's in the order it reported them.
pub fn arrange(peers: &[Peer], remembered: &[&[Panel]]) -> Topology {
    let mut peers: Vec<&Peer> = peers.iter().collect();
    peers.sort_by_key(|peer| peer.device);
    let mut anchors: Vec<Vec<Panel>> = Vec::new();
    let mut followers: Vec<Panel> = Vec::new();
    let mut newcomers: Vec<Vec<Panel>> = Vec::new();

    for peer in &peers {
        let current: Vec<Panel> = peer
            .panels
            .iter()
            .map(|p| placing(p, p.local.x, p.local.y))
            .collect();
        // (current display, where it was) pairs, and every display the same
        // arrangement remembers for this Mac, present or not.
        let matched = remembered.iter().find_map(|source| {
            let mine: Vec<&Panel> = source.iter().filter(|p| p.device == peer.device).collect();
            let known: Vec<(&Panel, &Panel)> = current
                .iter()
                .filter_map(|now| {
                    mine.iter()
                        .find(|then| then.id == now.id)
                        .map(|then| (now, *then))
                })
                .collect();
            (!known.is_empty()).then_some((mine, known))
        });
        let Some((mine, known)) = matched else {
            newcomers.push(current.clone());
            continue;
        };
        if keeps_native_arrangement(&mine) {
            // The main display sits at the native origin, and macOS moves
            // the others around it, so it is the one that stays put.
            let (anchor_now, anchor_then) = known
                .iter()
                .find(|(now, _)| now.local.x == 0.0 && now.local.y == 0.0)
                .copied()
                .unwrap_or(known[0]);
            anchors.push(vec![placing(
                anchor_now,
                anchor_then.frame.x,
                anchor_then.frame.y,
            )]);
            let mut rest: Vec<Panel> = current
                .iter()
                .filter(|p| p.id != anchor_now.id)
                .cloned()
                .collect();
            rest.sort_by(|a, b| {
                ordering(
                    native_gap(&a.local, &anchor_now.local),
                    native_gap(&b.local, &anchor_now.local),
                )
            });
            followers.extend(rest);
        } else {
            anchors.extend(
                known
                    .iter()
                    .map(|(now, then)| vec![placing(now, then.frame.x, then.frame.y)]),
            );
            let placed_here: Vec<Rect> = known.iter().map(|(now, _)| now.local).collect();
            let nearest = |panel: &Panel| {
                placed_here
                    .iter()
                    .map(|r| native_gap(&panel.local, r))
                    .fold(f64::INFINITY, f64::min)
            };
            let mut rest: Vec<Panel> = current
                .iter()
                .filter(|now| !known.iter().any(|(k, _)| k.id == now.id))
                .cloned()
                .collect();
            rest.sort_by(|a, b| ordering(nearest(a), nearest(b)));
            followers.extend(rest);
        }
    }

    let mut placed: Vec<Panel> = Vec::new();
    let mut displaced: Vec<Vec<Panel>> = Vec::new();
    for group in anchors {
        if fits(&group, &placed) {
            placed.extend(group);
        } else {
            displaced.push(group);
        }
    }
    for group in displaced {
        let settled = settle(group, &placed);
        placed.extend(settled);
    }
    for panel in followers {
        // Beside the sibling it is natively closest to, as macOS has it.
        let wanted = first_min_by(
            placed.iter().filter(|p| p.device == panel.device),
            |a, b| native_gap(&panel.local, &a.local) < native_gap(&panel.local, &b.local),
        )
        .map(|sibling| {
            placing(
                &panel,
                sibling.frame.x + panel.local.x - sibling.local.x,
                sibling.frame.y + panel.local.y - sibling.local.y,
            )
        });
        let group = match wanted {
            Some(wanted) => settle(vec![wanted], &placed),
            None => join(vec![panel], &placed),
        };
        placed.extend(group);
    }
    for group in newcomers {
        let joined = join(group, &placed);
        placed.extend(joined);
    }
    let placed = connect(placed);

    let mut by_id: BTreeMap<&str, &Panel> = BTreeMap::new();
    for panel in &placed {
        by_id.entry(panel.id.as_str()).or_insert(panel);
    }
    Topology::new(
        peers
            .iter()
            .flat_map(|peer| peer.panels.iter())
            .filter_map(|p| by_id.get(p.id.as_str()).map(|&placed| placed.clone()))
            .collect(),
    )
}

/// Whether every display can reach every other one across shared edges.
pub fn is_connected(panels: &[Panel]) -> bool {
    components(panels).len() <= 1
}

/// Length of the edge `a` and `b` share, or zero. A corner is not a way
/// across.
pub fn seam(a: &Rect, b: &Rect) -> f64 {
    let mut length = 0.0_f64;
    if (a.max_x() - b.x).abs() < EDGE_EPSILON || (b.max_x() - a.x).abs() < EDGE_EPSILON {
        length = length.max(a.max_y().min(b.max_y()) - a.y.max(b.y));
    }
    if (a.max_y() - b.y).abs() < EDGE_EPSILON || (b.max_y() - a.y).abs() < EDGE_EPSILON {
        length = length.max(a.max_x().min(b.max_x()) - a.x.max(b.x));
    }
    length
}

/// Which side of another Mac's display a Mac is placed on (ADR 0451). Desk
/// coordinates grow downward, as macOS's do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Right,
    Left,
    Above,
    Below,
}

/// One Mac placed beside another (ADR 0451; Muster's own, not from Flowbar).
///
/// `moving` is that Mac's displays, each with its native rectangle in
/// `local`; their `frame`s are ignored. The Mac keeps its native arrangement
/// and moves as a whole, so that its display `moving_anchor` (a panel id)
/// sits on `side` of `beside`, a display's desk frame:
///
/// - right: its left edge on that display's right edge, tops aligned;
/// - left: its right edge on that display's left edge, tops aligned;
/// - above: its bottom edge on that display's top edge, left edges aligned;
/// - below: its top edge on that display's bottom edge, left edges aligned.
///
/// If one of its displays then overlaps one of `fixed`, the whole Mac slides
/// further away along the same axis, by the smallest distance that clears
/// every overlap. Returns the placed displays and that distance, zero when
/// nothing overlapped. Without `moving_anchor` among `moving`, its first
/// display is the anchor.
pub fn place(
    fixed: &[Panel],
    moving: &[Panel],
    moving_anchor: &str,
    beside: &Rect,
    side: Side,
) -> (Vec<Panel>, f64) {
    let Some(anchor) = moving
        .iter()
        .find(|p| p.id == moving_anchor)
        .or_else(|| moving.first())
    else {
        return (Vec::new(), 0.0);
    };
    let (a, t) = (anchor.local, *beside);
    let (x, y) = match side {
        Side::Right => (t.max_x(), t.y),
        Side::Left => (t.x - a.width, t.y),
        Side::Above => (t.x, t.y - a.height),
        Side::Below => (t.x, t.max_y()),
    };
    let (dx, dy) = (x - a.x, y - a.y);
    let placed: Vec<Panel> = moving
        .iter()
        .map(|p| placing(p, p.local.x + dx, p.local.y + dy))
        .collect();
    let (ux, uy) = match side {
        Side::Right => (1.0, 0.0),
        Side::Left => (-1.0, 0.0),
        Side::Above => (0.0, -1.0),
        Side::Below => (0.0, 1.0),
    };
    // A free spot along the axis starts where one moved display has just
    // passed one fixed display; the nearest one that clears them all wins.
    let mut distances = vec![0.0];
    for m in placed.iter().map(|p| p.frame) {
        for f in fixed.iter().map(|p| p.frame) {
            let clears = match side {
                Side::Right => f.max_x() - m.x,
                Side::Left => m.max_x() - f.x,
                Side::Above => m.max_y() - f.y,
                Side::Below => f.max_y() - m.y,
            };
            if clears > 0.0 {
                distances.push(clears);
            }
        }
    }
    distances.sort_by(f64::total_cmp);
    // The largest distance puts every moved display past every fixed one,
    // so one of them always fits.
    for distance in distances {
        let moved: Vec<Panel> = placed
            .iter()
            .map(|p| shifted(p, ux * distance, uy * distance))
            .collect();
        if fits(&moved, fixed) {
            return (moved, distance);
        }
    }
    (placed, 0.0)
}

// Placement.

/// `group` where it is when that is free; otherwise the nearest free spot
/// that touches the desk.
fn settle(group: Vec<Panel>, placed: &[Panel]) -> Vec<Panel> {
    if placed.is_empty() || fits(&group, placed) {
        return group;
    }
    if let Some((dx, dy, _)) = nearest_spot(&group, placed, placed) {
        return group.iter().map(|p| shifted(p, dx, dy)).collect();
    }
    join(group, placed)
}

/// A whole Mac new to the desk, in its native arrangement, against the
/// right edge of the display furthest right, level with its top.
fn join(group: Vec<Panel>, placed: &[Panel]) -> Vec<Panel> {
    let edge = first_min_by(placed.iter(), |a, b| {
        less((b.frame.max_x(), a.frame.y), (a.frame.max_x(), b.frame.y))
    });
    let lead = first_min_by(group.iter(), |a, b| {
        less((a.frame.x, a.frame.y), (b.frame.x, b.frame.y))
    });
    let (Some(edge), Some(lead)) = (edge, lead) else {
        return group;
    };
    let dx = edge.frame.max_x() - lead.frame.x;
    let dy = edge.frame.y - lead.frame.y;
    group.iter().map(|p| shifted(p, dx, dy)).collect()
}

/// Joins every island of displays to the largest connected group, each by
/// the smallest move that gives it a shared edge without an overlap.
fn connect(mut panels: Vec<Panel>) -> Vec<Panel> {
    for _ in 0..panels.len() {
        let groups = components(&panels);
        if groups.len() <= 1 {
            break;
        }
        // Ties go to the group placed first: anchors come before the rest.
        let Some(main) = first_max_by(groups.iter(), |a, b| {
            if a.len() != b.len() {
                a.len() < b.len()
            } else {
                a[0] > b[0]
            }
        }) else {
            break;
        };
        let targets: Vec<Panel> = main.iter().map(|&i| panels[i].clone()).collect();
        let mut best: Option<(&Vec<usize>, f64, f64, f64)> = None;
        for island in groups.iter().filter(|g| *g != main) {
            let obstacles: Vec<Panel> = (0..panels.len())
                .filter(|i| !island.contains(i))
                .map(|i| panels[i].clone())
                .collect();
            let group: Vec<Panel> = island.iter().map(|&i| panels[i].clone()).collect();
            let Some((dx, dy, distance)) = nearest_spot(&group, &targets, &obstacles) else {
                continue;
            };
            let closer = distance < best.map_or(f64::INFINITY, |b| b.3);
            if !closer {
                continue;
            }
            best = Some((island, dx, dy, distance));
        }
        let Some((island, dx, dy, _)) = best else {
            break;
        };
        for &i in island {
            panels[i] = shifted(&panels[i], dx, dy);
        }
    }
    panels
}

/// The smallest move of `group` that makes it share an edge with one of
/// `targets` while overlapping none of `obstacles`.
fn nearest_spot(
    group: &[Panel],
    targets: &[Panel],
    obstacles: &[Panel],
) -> Option<(f64, f64, f64)> {
    let mut best: Option<(f64, f64, f64)> = None;
    for g in group.iter().map(|p| p.frame) {
        for t in targets.iter().map(|p| p.frame) {
            for (dx, dy) in moves(&g, &t) {
                let distance = (dx * dx + dy * dy).sqrt();
                let closer = distance < best.map_or(f64::INFINITY, |b| b.2);
                if !closer {
                    continue;
                }
                let moved: Vec<Panel> = group.iter().map(|p| shifted(p, dx, dy)).collect();
                let touches = moved.iter().any(|m| {
                    targets
                        .iter()
                        .any(|t| seam(&m.frame, &t.frame) >= MINIMUM_SEAM)
                });
                if !fits(&moved, obstacles) || !touches {
                    continue;
                }
                best = Some((dx, dy, distance));
            }
        }
    }
    best
}

/// Moves that put `g` against each side of `t`: lined up with either end of
/// that side, or moved straight across, keeping a useful stretch shared.
fn moves(g: &Rect, t: &Rect) -> [(f64, f64); 12] {
    let tall = PREFERRED_SEAM.min(g.height).min(t.height);
    let wide = PREFERRED_SEAM.min(g.width).min(t.width);
    let dys = [
        t.y - g.y,
        t.max_y() - g.max_y(),
        clamp(0.0, t.y - g.max_y() + tall, t.max_y() - tall - g.y),
    ];
    let dxs = [
        t.x - g.x,
        t.max_x() - g.max_x(),
        clamp(0.0, t.x - g.max_x() + wide, t.max_x() - wide - g.x),
    ];
    [
        (t.max_x() - g.x, dys[0]),
        (t.x - g.max_x(), dys[0]),
        (t.max_x() - g.x, dys[1]),
        (t.x - g.max_x(), dys[1]),
        (t.max_x() - g.x, dys[2]),
        (t.x - g.max_x(), dys[2]),
        (dxs[0], t.max_y() - g.y),
        (dxs[0], t.y - g.max_y()),
        (dxs[1], t.max_y() - g.y),
        (dxs[1], t.y - g.max_y()),
        (dxs[2], t.max_y() - g.y),
        (dxs[2], t.y - g.max_y()),
    ]
}

// Geometry.

/// Whether `saved` placed one Mac's displays exactly as macOS arranged them
/// at the time: one offset from native to desk for all of them.
fn keeps_native_arrangement(saved: &[&Panel]) -> bool {
    let Some(first) = saved.first() else {
        return true;
    };
    let dx = first.frame.x - first.local.x;
    let dy = first.frame.y - first.local.y;
    saved.iter().all(|p| {
        (p.frame.x - p.local.x - dx).abs() < NATIVE_TOLERANCE
            && (p.frame.y - p.local.y - dy).abs() < NATIVE_TOLERANCE
    })
}

/// Groups of displays connected through shared edges, as indices into
/// `panels`, each in ascending order, ordered by their first index.
fn components(panels: &[Panel]) -> Vec<Vec<usize>> {
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let n = panels.len();
    let mut parent: Vec<usize> = (0..n).collect();
    for i in 0..n {
        for j in (i + 1)..n {
            if seam(&panels[i].frame, &panels[j].frame) >= MINIMUM_SEAM {
                let ri = root(&mut parent, i);
                let rj = root(&mut parent, j);
                parent[ri] = rj;
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..n {
        let r = root(&mut parent, i);
        groups.entry(r).or_default().push(i);
    }
    let mut groups: Vec<Vec<usize>> = groups.into_values().collect();
    groups.sort_by_key(|g| g[0]);
    groups
}

fn fits(group: &[Panel], placed: &[Panel]) -> bool {
    group
        .iter()
        .all(|g| placed.iter().all(|p| !g.frame.overlaps(&p.frame)))
}

/// How far apart two native rectangles are; zero when they touch.
fn native_gap(a: &Rect, b: &Rect) -> f64 {
    let dx = 0.0_f64.max(a.x.max(b.x) - a.max_x().min(b.max_x()));
    let dy = 0.0_f64.max(a.y.max(b.y) - a.max_y().min(b.max_y()));
    (dx * dx + dy * dy).sqrt()
}

/// `panel` on the desk at `x`, `y`, its desk frame the size of its display.
fn placing(panel: &Panel, x: f64, y: f64) -> Panel {
    Panel {
        frame: Rect::new(x, y, panel.local.width, panel.local.height),
        ..panel.clone()
    }
}

fn shifted(panel: &Panel, dx: f64, dy: f64) -> Panel {
    placing(panel, panel.frame.x + dx, panel.frame.y + dy)
}

/// `min(max(value, low), high)`; unlike `f64::clamp` it accepts `low > high`
/// and then answers `high`.
fn clamp(value: f64, low: f64, high: f64) -> f64 {
    value.max(low).min(high)
}

/// Lexicographic `<` on pairs, as Swift compares tuples.
fn less(a: (f64, f64), b: (f64, f64)) -> bool {
    a.0 < b.0 || (a.0 == b.0 && a.1 < b.1)
}

/// An order from `<` on values that are never NaN here.
fn ordering(a: f64, b: f64) -> Ordering {
    a.partial_cmp(&b).unwrap_or(Ordering::Equal)
}

/// The first element no other element is less than (Swift `min(by:)`).
fn first_min_by<T>(
    items: impl IntoIterator<Item = T>,
    mut less: impl FnMut(&T, &T) -> bool,
) -> Option<T> {
    let mut items = items.into_iter();
    let mut best = items.next()?;
    for item in items {
        if less(&item, &best) {
            best = item;
        }
    }
    Some(best)
}

/// The first element no other element is greater than (Swift `max(by:)`).
fn first_max_by<T>(
    items: impl IntoIterator<Item = T>,
    mut less: impl FnMut(&T, &T) -> bool,
) -> Option<T> {
    let mut items = items.into_iter();
    let mut best = items.next()?;
    for item in items {
        if less(&best, &item) {
            best = item;
        }
    }
    Some(best)
}

#[cfg(test)]
mod tests {
    //! Ported one-to-one from Flowbar's `DeskArrangerTests.swift` (MIT; see
    //! the file header), with the Macs renamed Mac-A, Mac-B and Mac-C.

    use std::collections::BTreeSet;

    use super::*;
    use crate::event::{Delta, DeskPoint};
    use crate::geometry::Position;

    fn device(name: &str) -> DeviceId {
        let n = match name {
            "Mac-A" | "A" => 1,
            "Mac-B" | "B" => 2,
            "Mac-C" | "C" => 3,
            other => panic!("unknown test Mac {other}"),
        };
        DeviceId([n; 32])
    }

    fn id(device_name: &str, display: &str) -> String {
        Panel::id_for(&device(device_name), display)
    }

    /// A display with its native rectangle `local` placed at `x`, `y` on
    /// the desk.
    #[derive(Clone, Copy)]
    struct D {
        name: &'static str,
        device: &'static str,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        local_x: f64,
        local_y: f64,
    }

    fn display(name: &'static str, device: &'static str, x: f64) -> D {
        D {
            name,
            device,
            x,
            y: 0.0,
            width: 100.0,
            height: 100.0,
            local_x: 0.0,
            local_y: 0.0,
        }
    }

    impl D {
        fn y(mut self, y: f64) -> D {
            self.y = y;
            self
        }
        fn size(mut self, width: f64, height: f64) -> D {
            self.width = width;
            self.height = height;
            self
        }
        fn width(mut self, width: f64) -> D {
            self.width = width;
            self
        }
        fn height(mut self, height: f64) -> D {
            self.height = height;
            self
        }
        fn local(mut self, x: f64, y: f64) -> D {
            self.local_x = x;
            self.local_y = y;
            self
        }
        fn build(self) -> Panel {
            Panel {
                id: id(self.device, self.name),
                device: device(self.device),
                name: self.name.to_owned(),
                local: Rect::new(self.local_x, self.local_y, self.width, self.height),
                frame: Rect::new(self.x, self.y, self.width, self.height),
            }
        }
    }

    fn panels(displays: &[D]) -> Vec<Panel> {
        displays.iter().map(|d| d.build()).collect()
    }

    /// What a Mac reports: its displays at their native positions.
    fn mac(name: &str, displays: &[D]) -> Peer {
        Peer {
            device: device(name),
            panels: displays
                .iter()
                .map(|d| {
                    let mut panel = d.build();
                    panel.frame = panel.local;
                    panel
                })
                .collect(),
        }
    }

    fn frame(desk: &Topology, device_name: &str, display: &str) -> Option<Rect> {
        let id = id(device_name, display);
        desk.panels.iter().find(|p| p.id == id).map(|p| p.frame)
    }

    fn sorted(mut panels: Vec<Panel>) -> Vec<Panel> {
        panels.sort_by(|a, b| a.id.cmp(&b.id));
        panels
    }

    // The three Macs as arranged by hand: Mac-A's laptop with its external
    // monitor above, Mac-B's laptop to its right, Mac-C's monitor above
    // Mac-B.
    fn saved() -> Vec<D> {
        vec![
            display("builtin", "Mac-A", 0.0).size(1728.0, 1117.0),
            display("upper", "Mac-A", -192.0)
                .y(-1080.0)
                .size(1920.0, 1080.0)
                .local(-192.0, -1080.0),
            display("builtin", "Mac-B", 1728.0).size(1728.0, 1117.0),
            display("studio", "Mac-C", 1728.0)
                .y(-1080.0)
                .size(1920.0, 1080.0),
        ]
    }

    fn mac_a_now() -> Peer {
        let saved = saved();
        mac("Mac-A", &[saved[0], saved[1]])
    }

    fn mac_c_now() -> Peer {
        mac("Mac-C", &[saved()[3]])
    }

    #[test]
    fn external_joins_where_macos_puts_it() {
        let saved_panels = panels(&saved());
        // Mac-B gains an external display to the right of its built-in one,
        // which becomes main: the built-in panel's native origin moves left.
        let mac_b_now = mac(
            "Mac-B",
            &[
                display("builtin", "Mac-B", 0.0)
                    .size(1728.0, 1117.0)
                    .local(-1728.0, 0.0),
                display("side", "Mac-B", 0.0).size(1920.0, 1080.0),
            ],
        );
        let desk = arrange(&[mac_c_now(), mac_b_now, mac_a_now()], &[&saved_panels]);
        desk.validate().unwrap();
        assert!(is_connected(&desk.panels));
        assert_eq!(
            frame(&desk, "Mac-B", "builtin"),
            Some(saved_panels[2].frame),
            "the Mac already on the desk stays put"
        );
        assert_eq!(
            frame(&desk, "Mac-B", "side"),
            Some(Rect::new(3456.0, 0.0, 1920.0, 1080.0))
        );
        assert_eq!(frame(&desk, "Mac-A", "upper"), Some(saved_panels[1].frame));
        assert_eq!(frame(&desk, "Mac-C", "studio"), Some(saved_panels[3].frame));

        // Natively the built-in display's right edge leads to the external
        // one, and so does the desk: no correction fights native motion.
        let builtin = desk.index_of(&id("Mac-B", "builtin")).unwrap();
        let crossed = desk.moved(
            Position {
                panel: builtin,
                point: DeskPoint {
                    x: 3400.0,
                    y: 500.0,
                },
            },
            Delta { dx: 100.0, dy: 0.0 },
            &BTreeSet::new(),
        );
        assert_eq!(desk.panels[crossed.panel].id, id("Mac-B", "side"));
        assert_eq!(
            desk.panels[crossed.panel].local_point(crossed.point).x,
            44.0
        );

        // Unplugged again, the desk is the one arranged by hand.
        let alone = mac(
            "Mac-B",
            &[display("builtin", "Mac-B", 0.0).size(1728.0, 1117.0)],
        );
        let back = arrange(
            &[mac_a_now(), alone, mac_c_now()],
            &[&saved_panels, &desk.panels],
        );
        assert_eq!(sorted(back.panels), sorted(saved_panels));
    }

    #[test]
    fn collision_moves_to_nearest_free_edge() {
        let saved_panels = panels(&saved());
        // The external display is natively left of the built-in one, where
        // Mac-A's laptop already is on the desk.
        let mac_b_now = mac(
            "Mac-B",
            &[
                display("builtin", "Mac-B", 0.0)
                    .size(1728.0, 1117.0)
                    .local(1920.0, 0.0),
                display("side", "Mac-B", 0.0).size(1920.0, 1080.0),
            ],
        );
        let desk = arrange(&[mac_a_now(), mac_b_now, mac_c_now()], &[&saved_panels]);
        desk.validate().unwrap();
        assert!(is_connected(&desk.panels));
        assert_eq!(
            frame(&desk, "Mac-B", "builtin"),
            Some(saved_panels[2].frame)
        );
        assert_eq!(
            frame(&desk, "Mac-A", "builtin"),
            Some(saved_panels[0].frame)
        );
        assert_eq!(frame(&desk, "Mac-C", "studio"), Some(saved_panels[3].frame));
    }

    #[test]
    fn new_mac_joins_against_edge() {
        // B sits above A's right corner and reaches further right, so the
        // old rule (right of everything, level with the first display)
        // stranded a newcomer below B, touching nothing.
        let remembered = panels(&[
            display("a", "A", 0.0),
            display("b", "B", 100.0).y(-100.0).width(150.0),
        ]);
        let desk = arrange(
            &[
                mac("A", &[display("a", "A", 0.0)]),
                mac("B", &[display("b", "B", 0.0).width(150.0)]),
                mac(
                    "C",
                    &[
                        display("main", "C", 0.0),
                        display("side", "C", 0.0).local(100.0, 0.0),
                    ],
                ),
            ],
            &[&remembered],
        );
        desk.validate().unwrap();
        assert!(is_connected(&desk.panels));
        assert_eq!(
            frame(&desk, "C", "main"),
            Some(Rect::new(250.0, -100.0, 100.0, 100.0))
        );
        assert_eq!(
            frame(&desk, "C", "side").map(|r| r.x),
            Some(350.0),
            "a newcomer keeps its own native arrangement"
        );
    }

    #[test]
    fn from_scratch() {
        let desk = arrange(
            &[
                mac("B", &[display("b", "B", 0.0).size(150.0, 80.0)]),
                mac(
                    "A",
                    &[
                        display("a", "A", 0.0).local(-100.0, 0.0),
                        display("a2", "A", 0.0),
                    ],
                ),
            ],
            &[&[], &[]],
        );
        desk.validate().unwrap();
        assert!(is_connected(&desk.panels));
        let ids: Vec<&str> = desk.panels.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, [id("A", "a"), id("A", "a2"), id("B", "b")]);
        assert_eq!(frame(&desk, "A", "a").map(|r| r.x), Some(-100.0));
        assert_eq!(frame(&desk, "B", "b").map(|r| r.x), Some(100.0));
    }

    #[test]
    fn lost_display_closes_gap() {
        // A's second display bridged A and B. The smaller side of the gap
        // moves, so as few displays as possible change place.
        let remembered = vec![
            display("a1", "A", 0.0),
            display("a2", "A", 100.0).local(100.0, 0.0),
            display("b", "B", 200.0),
            display("c", "C", 300.0),
        ];
        let remembered_panels = panels(&remembered);
        let desk = arrange(
            &[
                mac("A", &[display("a1", "A", 0.0)]),
                mac("B", &[display("b", "B", 0.0)]),
                mac("C", &[display("c", "C", 0.0)]),
            ],
            &[&remembered_panels],
        );
        desk.validate().unwrap();
        assert!(is_connected(&desk.panels));
        assert_eq!(frame(&desk, "A", "a1").map(|r| r.x), Some(100.0));
        assert_eq!(frame(&desk, "B", "b").map(|r| r.x), Some(200.0));
        assert_eq!(frame(&desk, "C", "c").map(|r| r.x), Some(300.0));

        // With A's side the larger one, B and C move back to it instead.
        let mut wider = remembered.clone();
        wider.push(display("a3", "A", 0.0).y(100.0).local(0.0, 100.0));
        wider.push(display("a4", "A", 100.0).y(100.0).local(100.0, 100.0));
        let wider_panels = panels(&wider);
        let wide = arrange(
            &[
                mac(
                    "A",
                    &[
                        display("a1", "A", 0.0),
                        display("a3", "A", 0.0).local(0.0, 100.0),
                        display("a4", "A", 0.0).local(100.0, 100.0),
                    ],
                ),
                mac("B", &[display("b", "B", 0.0)]),
                mac("C", &[display("c", "C", 0.0)]),
            ],
            &[&wider_panels],
        );
        assert!(is_connected(&wide.panels));
        assert_eq!(frame(&wide, "A", "a1").map(|r| r.x), Some(0.0));
        assert_eq!(frame(&wide, "B", "b").map(|r| r.x), Some(100.0));
        assert_eq!(frame(&wide, "C", "c").map(|r| r.x), Some(200.0));
    }

    #[test]
    fn grown_display_pushes_neighbour() {
        let remembered = panels(&[
            display("a", "A", 0.0),
            display("b", "B", 100.0),
            display("c", "C", 0.0).y(100.0),
        ]);
        let desk = arrange(
            &[
                mac("A", &[display("a", "A", 0.0).width(150.0)]),
                mac("B", &[display("b", "B", 0.0)]),
                mac("C", &[display("c", "C", 0.0)]),
            ],
            &[&remembered],
        );
        desk.validate().unwrap();
        assert!(is_connected(&desk.panels));
        assert_eq!(frame(&desk, "A", "a").map(|r| r.x), Some(0.0));
        assert_eq!(frame(&desk, "B", "b").map(|r| r.x), Some(150.0));
        assert_eq!(frame(&desk, "C", "c").map(|r| r.y), Some(100.0));
    }

    #[test]
    fn hand_split_keeps_places() {
        // A's two displays sit either side of B: not how macOS has them.
        let remembered = panels(&[
            display("a1", "A", 0.0).local(-100.0, 0.0),
            display("b", "B", 100.0),
            display("a2", "A", 200.0).local(0.0, 0.0),
        ]);
        let a = mac(
            "A",
            &[
                display("a1", "A", 0.0).local(-100.0, 0.0),
                display("a2", "A", 0.0),
                display("a3", "A", 0.0).local(100.0, 0.0),
            ],
        );
        let desk = arrange(&[a, mac("B", &[display("b", "B", 0.0)])], &[&remembered]);
        desk.validate().unwrap();
        assert_eq!(frame(&desk, "A", "a1").map(|r| r.x), Some(0.0));
        assert_eq!(frame(&desk, "B", "b").map(|r| r.x), Some(100.0));
        assert_eq!(frame(&desk, "A", "a2").map(|r| r.x), Some(200.0));
        assert_eq!(
            frame(&desk, "A", "a3").map(|r| r.x),
            Some(300.0),
            "a new display goes beside its native neighbour"
        );
    }

    #[test]
    fn idempotent() {
        let peers = vec![
            mac("A", &[display("a", "A", 0.0).width(300.0)]),
            mac("B", &[display("b", "B", 0.0).height(400.0)]),
            mac("C", &[display("c", "C", 0.0).width(50.0)]),
        ];
        let b_only = panels(&[display("b", "B", 0.0).height(400.0)]);
        let first = arrange(&peers, &[&b_only]);
        let reversed: Vec<Peer> = peers.iter().rev().cloned().collect();
        let again = arrange(&reversed, &[&b_only, &first.panels]);
        assert_eq!(first, again);
        assert!(is_connected(&first.panels));
    }

    #[test]
    fn seams_need_shared_stretch() {
        let a = Rect::new(0.0, 0.0, 100.0, 100.0);
        let beside = Rect::new(100.0, 50.0, 100.0, 100.0);
        let corner = Rect::new(100.0, 100.0, 100.0, 100.0);
        let apart = Rect::new(110.0, 0.0, 100.0, 100.0);
        let above = Rect::new(20.0, -30.0, 50.0, 30.0);
        assert_eq!(seam(&a, &beside), 50.0);
        assert_eq!(seam(&a, &corner), 0.0, "a corner is not a way across");
        assert_eq!(seam(&a, &apart), 0.0);
        assert_eq!(seam(&a, &above), 50.0);

        // The desk geometry the pointer moves through agrees: a shared
        // stretch of edge is a way across, a corner or a gap is not.
        let crosses = |other: Rect, from: DeskPoint, delta: Delta| -> bool {
            let panel = |name: &str, device_name: &str, frame: Rect| Panel {
                id: id(device_name, name),
                device: device(device_name),
                name: name.to_owned(),
                local: frame,
                frame,
            };
            let desk = Topology::new(vec![panel("a", "A", a), panel("other", "B", other)]);
            desk.validate().unwrap();
            let to = desk.moved(
                Position {
                    panel: 0,
                    point: from,
                },
                delta,
                &BTreeSet::new(),
            );
            to.panel == 1
        };
        let right = Delta { dx: 20.0, dy: 0.0 };
        assert!(crosses(beside, DeskPoint { x: 90.0, y: 75.0 }, right));
        assert!(!crosses(corner, DeskPoint { x: 90.0, y: 99.0 }, right));
        assert!(!crosses(apart, DeskPoint { x: 90.0, y: 50.0 }, right));
        assert!(crosses(
            above,
            DeskPoint { x: 40.0, y: 10.0 },
            Delta { dx: 0.0, dy: -20.0 }
        ));
    }
}

#[cfg(test)]
mod place_tests {
    //! Muster's own tests of [`place`] (ADR 0451), not from Flowbar. Each
    //! side is checked for both Macs: Mac-B moved beside Mac-A and Mac-A
    //! moved beside Mac-B.

    use super::*;

    const MAC_A: DeviceId = DeviceId([1; 32]);
    const MAC_B: DeviceId = DeviceId([2; 32]);

    fn native(device: DeviceId, uuid: &str, local: Rect) -> Panel {
        Panel {
            id: Panel::id_for(&device, uuid),
            device,
            name: uuid.to_owned(),
            local,
            frame: local,
        }
    }

    /// Mac-A: a built-in display A1 and an external display A2 above it,
    /// reaching 192 points further left.
    fn mac_a() -> Vec<Panel> {
        vec![
            native(MAC_A, "A1", Rect::new(0.0, 0.0, 1728.0, 1117.0)),
            native(MAC_A, "A2", Rect::new(-192.0, -1080.0, 1920.0, 1080.0)),
        ]
    }

    /// Mac-B: a built-in display B1 and an external display B2 above it,
    /// left edges aligned.
    fn mac_b() -> Vec<Panel> {
        vec![
            native(MAC_B, "B1", Rect::new(0.0, 0.0, 1728.0, 1117.0)),
            native(MAC_B, "B2", Rect::new(0.0, -1080.0, 1920.0, 1080.0)),
        ]
    }

    fn frames(panels: &[Panel]) -> Vec<(String, Rect)> {
        panels.iter().map(|p| (p.name.clone(), p.frame)).collect()
    }

    fn at(name: &str, x: f64, y: f64, width: f64, height: f64) -> (String, Rect) {
        (name.to_owned(), Rect::new(x, y, width, height))
    }

    /// Places `moving` on `side` of `fixed`'s first display, and checks the
    /// result is a valid, connected desk.
    fn placed(fixed: &[Panel], moving: &[Panel], side: Side) -> (Vec<(String, Rect)>, f64) {
        let other = fixed[0].frame;
        let (moved, slid) = place(fixed, moving, &moving[0].id, &other, side);
        let mut desk = fixed.to_vec();
        desk.extend(moved.iter().cloned());
        Topology::new(desk.clone()).validate().unwrap();
        assert!(is_connected(&desk), "{side:?}: {desk:#?}");
        for (before, after) in moving.iter().zip(&moved) {
            assert_eq!(before.local, after.local, "the native rectangle is kept");
        }
        (frames(&moved), slid)
    }

    /// One display each: the moved Mac touches the other on the side asked,
    /// tops or left edges aligned, and nothing slides.
    #[test]
    fn place_single_displays_on_every_side() {
        let a = vec![native(MAC_A, "A1", Rect::new(0.0, 0.0, 1000.0, 700.0))];
        let b = vec![native(MAC_B, "B1", Rect::new(0.0, 0.0, 800.0, 600.0))];
        let cases = [
            (Side::Right, (1000.0, 0.0), (800.0, 0.0)),
            (Side::Left, (-800.0, 0.0), (-1000.0, 0.0)),
            (Side::Above, (0.0, -600.0), (0.0, -700.0)),
            (Side::Below, (0.0, 700.0), (0.0, 600.0)),
        ];
        for (side, (bx, by), (ax, ay)) in cases {
            assert_eq!(
                placed(&a, &b, side),
                (vec![at("B1", bx, by, 800.0, 600.0)], 0.0),
                "Mac-B {side:?} of Mac-A"
            );
            assert_eq!(
                placed(&b, &a, side),
                (vec![at("A1", ax, ay, 1000.0, 700.0)], 0.0),
                "Mac-A {side:?} of Mac-B"
            );
        }
    }

    /// Mac-B beside Mac-A, both with an external display above the
    /// built-in: Mac-B keeps its native arrangement, and slides away only
    /// as far as clears Mac-A's displays.
    #[test]
    fn place_mac_b_on_every_side_of_mac_a() {
        let (a, b) = (mac_a(), mac_b());
        // Right: B2 meets A2's right edge, B1 A1's; nothing overlaps.
        assert_eq!(
            placed(&a, &b, Side::Right),
            (
                vec![
                    at("B1", 1728.0, 0.0, 1728.0, 1117.0),
                    at("B2", 1728.0, -1080.0, 1920.0, 1080.0),
                ],
                0.0
            )
        );
        // Left: B2 would overlap A2 by 384, so Mac-B slides 384 left.
        assert_eq!(
            placed(&a, &b, Side::Left),
            (
                vec![
                    at("B1", -2112.0, 0.0, 1728.0, 1117.0),
                    at("B2", -2112.0, -1080.0, 1920.0, 1080.0),
                ],
                384.0
            )
        );
        // Above: B1 would overlap A2, so Mac-B goes above A2.
        assert_eq!(
            placed(&a, &b, Side::Above),
            (
                vec![
                    at("B1", 0.0, -2197.0, 1728.0, 1117.0),
                    at("B2", 0.0, -3277.0, 1920.0, 1080.0),
                ],
                1080.0
            )
        );
        // Below: B2 would overlap A1, so Mac-B goes below A1.
        assert_eq!(
            placed(&a, &b, Side::Below),
            (
                vec![
                    at("B1", 0.0, 2197.0, 1728.0, 1117.0),
                    at("B2", 0.0, 1117.0, 1920.0, 1080.0),
                ],
                1080.0
            )
        );
    }

    /// The other order: Mac-A beside Mac-B.
    #[test]
    fn place_mac_a_on_every_side_of_mac_b() {
        let (a, b) = (mac_a(), mac_b());
        // Right: A2 would overlap B2 by 384, so Mac-A slides 384 right and
        // the external displays meet.
        assert_eq!(
            placed(&b, &a, Side::Right),
            (
                vec![
                    at("A1", 2112.0, 0.0, 1728.0, 1117.0),
                    at("A2", 1920.0, -1080.0, 1920.0, 1080.0),
                ],
                384.0
            )
        );
        // Left: A2 ends where B2 starts; nothing overlaps.
        assert_eq!(
            placed(&b, &a, Side::Left),
            (
                vec![
                    at("A1", -1728.0, 0.0, 1728.0, 1117.0),
                    at("A2", -1920.0, -1080.0, 1920.0, 1080.0),
                ],
                0.0
            )
        );
        assert_eq!(
            placed(&b, &a, Side::Above),
            (
                vec![
                    at("A1", 0.0, -2197.0, 1728.0, 1117.0),
                    at("A2", -192.0, -3277.0, 1920.0, 1080.0),
                ],
                1080.0
            )
        );
        assert_eq!(
            placed(&b, &a, Side::Below),
            (
                vec![
                    at("A1", 0.0, 2197.0, 1728.0, 1117.0),
                    at("A2", -192.0, 1117.0, 1920.0, 1080.0),
                ],
                1080.0
            )
        );
    }

    /// The fixed Mac may sit anywhere on the desk: the moved Mac follows the
    /// other display's desk frame, not its native one.
    #[test]
    fn place_follows_the_other_desk_frame() {
        let a: Vec<Panel> = mac_a().iter().map(|p| shifted(p, 2112.0, 0.0)).collect();
        let other = a[0].frame;
        let b = mac_b();
        let (moved, slid) = place(&a, &b, &b[0].id, &other, Side::Right);
        assert_eq!(slid, 0.0);
        assert_eq!(
            frames(&moved),
            vec![
                at("B1", 3840.0, 0.0, 1728.0, 1117.0),
                at("B2", 3840.0, -1080.0, 1920.0, 1080.0),
            ]
        );
    }

    /// The anchor is the display named, wherever it sits natively; an
    /// unknown name falls back to the first display, and no display gives
    /// nothing.
    #[test]
    fn place_uses_the_anchor_named() {
        let a = vec![native(MAC_A, "A1", Rect::new(0.0, 0.0, 1000.0, 700.0))];
        let other = a[0].frame;
        let b = mac_b();
        // B2 as the anchor: B2's top at A1's top, B1 below it.
        let (moved, slid) = place(&a, &b, &b[1].id, &other, Side::Right);
        assert_eq!(slid, 0.0);
        assert_eq!(
            frames(&moved),
            vec![
                at("B1", 1000.0, 1080.0, 1728.0, 1117.0),
                at("B2", 1000.0, 0.0, 1920.0, 1080.0),
            ]
        );
        let (moved, _) = place(&a, &b, "no such display", &other, Side::Right);
        assert_eq!(moved[0].frame, Rect::new(1000.0, 0.0, 1728.0, 1117.0));
        assert_eq!(place(&a, &[], "A1", &other, Side::Right), (Vec::new(), 0.0));
    }
}
