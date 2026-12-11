//! The mini map (ADR 0436 §10, ADR 0451): the layout musterd holds, drawn
//! as tiles. It shows every display of every Mac on the layout, where this
//! Mac's pointer is and the crossing in progress, and each Mac's label tile
//! offers every side of every other Mac to put it on.
//!
//! Only public API of `muster_desk` is used: `arrange::{seam,
//! MINIMUM_SEAM}` and the crate-root `Rect`.

#[cfg(test)]
mod tests;

use muster_desk::Rect;
use muster_desk::arrange::{self, MINIMUM_SEAM};
use muster_proto::app::TileState;
use muster_proto::v1::DeskSide;

use super::*;

/// The mini map's row key.
pub(crate) const LAYOUT: &str = "desk.layout";
/// Tolerance when deciding that two edges lie on one line.
const EDGE: f64 = 0.0001;

// ------------------------------------------------------------- tiles

/// `desk.tile.<device id>/<display uuid>`.
fn tile_key(tile: &v1::DeskTile) -> String {
    format!("{TILE}{}/{}", tile.device_id, tile.uuid)
}

fn rect(rect: Option<&v1::DeskRect>) -> Rect {
    rect.map_or_else(Rect::default, |r| Rect::new(r.x, r.y, r.width, r.height))
}

fn frame(tile: &v1::DeskTile) -> Rect {
    rect(tile.frame.as_ref())
}

fn desk_rect(rect: &Rect) -> v1::DeskRect {
    v1::DeskRect {
        x: rect.x,
        y: rect.y,
        width: rect.width,
        height: rect.height,
    }
}

/// The Macs on a layout, in the order their first tile appears.
fn macs(tiles: &[v1::DeskTile]) -> Vec<&str> {
    let mut macs: Vec<&str> = Vec::new();
    for tile in tiles {
        if !macs.contains(&tile.device_id.as_str()) {
            macs.push(&tile.device_id);
        }
    }
    macs
}

/// The tile that carries its Mac's label: its largest, the first of equals.
fn label_of(tiles: &[v1::DeskTile], device: &str) -> Option<usize> {
    let mut best: Option<(usize, f64)> = None;
    for (i, tile) in tiles.iter().enumerate() {
        if tile.device_id != device {
            continue;
        }
        let r = frame(tile);
        let area = r.width * r.height;
        if best.is_none_or(|(_, most)| area > most) {
            best = Some((i, area));
        }
    }
    best.map(|(i, _)| i)
}

/// Each tile's display name; one the inventory does not name is "Built-in
/// Display" or numbered among its Mac's displays.
fn titles(tiles: &[v1::DeskTile]) -> Vec<String> {
    tiles
        .iter()
        .enumerate()
        .map(|(i, tile)| {
            let name = tile.name.trim();
            if !name.is_empty() {
                name.to_owned()
            } else if tile.built_in {
                t!(desk::DISPLAY_BUILT_IN)
            } else {
                let number = tiles[..=i]
                    .iter()
                    .filter(|t| t.device_id == tile.device_id)
                    .count();
                t!(desk::DISPLAY_NUMBERED, number = number)
            }
        })
        .collect()
}

/// Where this Mac's own input is: the label tile of the Mac it is on.
fn pointer_mac(state: &State, status: &v1::DeskStatus, tiles: &[v1::DeskTile]) -> Option<String> {
    let on = |device: &str| tiles.iter().any(|tile| tile.device_id == device);
    if !status.sending_to.is_empty() && on(&status.sending_to) {
        return Some(status.sending_to.clone());
    }
    tiles
        .iter()
        .find(|tile| state.is_self(&tile.device_id))
        .map(|tile| tile.device_id.clone())
}

fn shares_any(policy: &v1::DeskPolicy) -> bool {
    policy.grants.iter().any(shares_with)
}

fn shared(policy: &v1::DeskPolicy, device: &str) -> bool {
    policy
        .grants
        .iter()
        .any(|grant| grant.device_id == device && shares_with(grant))
}

fn tile_state(
    state: &State,
    status: &v1::DeskStatus,
    policy: &v1::DeskPolicy,
    device: &str,
) -> TileState {
    if state.is_self(device) {
        return if policy.enabled {
            TileState::Online
        } else {
            TileState::Paused
        };
    }
    let offline = status
        .doc
        .as_ref()
        .is_some_and(|doc| doc.offline.iter().any(|d| d == device));
    if offline {
        return TileState::Offline;
    }
    let paused = status
        .peers
        .iter()
        .any(|peer| peer.device_id == device && peer.reasons().any(|r| r == DeskReason::Paused));
    if shared(policy, device) && !paused {
        TileState::Online
    } else {
        TileState::Paused
    }
}

/// "Arrange…", which raises the main window; the draft it opens is ADR 0436
/// §10's arrangement sheet.
fn arrange_action(policy: &v1::DeskPolicy) -> app::PanelAction {
    let mut action = raising(panel_action(
        ARRANGE,
        t!(desk::ARRANGE),
        ActionRole::Secondary,
    ));
    if !shares_any(policy) {
        action.enabled = false;
        action.disabled_reason = t!(desk::ARRANGE_NEEDS_MAC);
    }
    action
}

/// Every side of every other Mac on the layout, for `device`'s label tile
/// (ADR 0451).
fn places(state: &State, tiles: &[v1::DeskTile], device: &str) -> Vec<app::DeskPlaceOption> {
    let mut options = Vec::new();
    for of in macs(tiles).into_iter().filter(|of| *of != device) {
        let mac = name(state, of);
        for (side, label) in [
            (DeskSide::Right, t!(desk::PLACE_RIGHT, mac = mac)),
            (DeskSide::Left, t!(desk::PLACE_LEFT, mac = mac)),
            (DeskSide::Above, t!(desk::PLACE_ABOVE, mac = mac)),
            (DeskSide::Below, t!(desk::PLACE_BELOW, mac = mac)),
        ] {
            options.push(app::DeskPlaceOption {
                side: side as i32,
                of: of.into(),
                label,
                enabled: true,
                ..Default::default()
            });
        }
    }
    options
}

/// The adjacency sentence: the neighbour sharing the longest edge, another
/// Mac's display before one of the same Mac.
fn a11y_position(state: &State, tiles: &[v1::DeskTile], titles: &[String], i: usize) -> String {
    let a = frame(&tiles[i]);
    let mut best: Option<(bool, f64, usize)> = None;
    for (j, tile) in tiles.iter().enumerate() {
        if j == i {
            continue;
        }
        let length = arrange::seam(&a, &frame(tile));
        if length < MINIMUM_SEAM {
            continue;
        }
        let other_mac = tile.device_id != tiles[i].device_id;
        let better = best.is_none_or(|(mac, longest, _)| {
            (other_mac && !mac) || (other_mac == mac && length > longest)
        });
        if better {
            best = Some((other_mac, length, j));
        }
    }
    let display = titles[i].as_str();
    let Some((other_mac, _, j)) = best else {
        return t!(desk::A11Y_ALONE, display = display);
    };
    let other = if other_mac {
        name(state, &tiles[j].device_id)
    } else {
        titles[j].clone()
    };
    let b = frame(&tiles[j]);
    let along_y = a.max_y().min(b.max_y()) - a.y.max(b.y);
    let along_x = a.max_x().min(b.max_x()) - a.x.max(b.x);
    if (a.x - b.max_x()).abs() < EDGE && along_y >= MINIMUM_SEAM {
        t!(desk::A11Y_RIGHT_OF, display = display, other = other)
    } else if (b.x - a.max_x()).abs() < EDGE && along_y >= MINIMUM_SEAM {
        t!(desk::A11Y_LEFT_OF, display = display, other = other)
    } else if (a.y - b.max_y()).abs() < EDGE && along_x >= MINIMUM_SEAM {
        t!(desk::A11Y_BELOW, display = display, other = other)
    } else {
        t!(desk::A11Y_ABOVE, display = display, other = other)
    }
}

/// The tiles as drawn, each with its context menu; places are offered on
/// label tiles.
fn tile_views(
    state: &State,
    status: &v1::DeskStatus,
    tiles: &[v1::DeskTile],
) -> Vec<app::DeskTileView> {
    let policy = policy(status);
    let titles = titles(tiles);
    let pointer = pointer_mac(state, status, tiles);
    tiles
        .iter()
        .enumerate()
        .map(|(i, tile)| {
            let device = tile.device_id.as_str();
            let this_mac = state.is_self(device);
            let mac = name(state, device);
            let label = label_of(tiles, device) == Some(i);
            let mut actions = vec![arrange_action(&policy)];
            if !this_mac && shared(&policy, device) {
                actions.push(stop_sharing(&mac));
            }
            app::DeskTileView {
                key: tile_key(tile),
                device_id: device.into(),
                uuid: tile.uuid.clone(),
                rect: Some(desk_rect(&frame(tile))),
                title: titles[i].clone(),
                mac_label: if label { mac } else { String::new() },
                color_slot: status.color_slots.get(device).copied().unwrap_or_default(),
                this_mac,
                state: tile_state(state, status, &policy, device) as i32,
                pointer_here: label && pointer.as_deref() == Some(device),
                a11y_position: a11y_position(state, tiles, &titles, i),
                label_tile: label,
                actions,
                places: if label {
                    places(state, tiles, device)
                } else {
                    Vec::new()
                },
            }
        })
        .collect()
}

/// The union of the tiles.
fn extent(tiles: &[v1::DeskTile]) -> v1::DeskRect {
    let mut frames = tiles.iter().map(frame);
    let Some(first) = frames.next() else {
        return v1::DeskRect::default();
    };
    let (mut x0, mut y0, mut x1, mut y1) = (first.x, first.y, first.max_x(), first.max_y());
    for r in frames {
        x0 = x0.min(r.x);
        y0 = y0.min(r.y);
        x1 = x1.max(r.max_x());
        y1 = y1.max(r.max_y());
    }
    desk_rect(&Rect::new(x0, y0, x1 - x0, y1 - y0))
}

/// The crossing in progress, between two label tiles: this Mac's input on
/// another Mac, else another Mac's input here.
fn arrow(state: &State, status: &v1::DeskStatus, tiles: &[v1::DeskTile]) -> Option<app::DeskArrow> {
    let this = tiles
        .iter()
        .find(|tile| state.is_self(&tile.device_id))?
        .device_id
        .as_str();
    let (from, to) = if !status.sending_to.is_empty() {
        (this, status.sending_to.as_str())
    } else if !status.visitor.is_empty() {
        (status.visitor.as_str(), this)
    } else {
        return None;
    };
    let label = |device: &str| label_of(tiles, device).map(|i| tile_key(&tiles[i]));
    Some(app::DeskArrow {
        from_tile: label(from)?,
        to_tile: label(to)?,
    })
}

// ------------------------------------------------------------- the views

/// The mini map: musterd's layout; absent with no tile.
pub(super) fn layout(state: &State, status: &v1::DeskStatus) -> Option<app::DeskLayoutView> {
    let tiles = &status.doc.as_ref()?.tiles;
    if tiles.is_empty() {
        return None;
    }
    Some(app::DeskLayoutView {
        key: LAYOUT.into(),
        tiles: tile_views(state, status, tiles),
        extent: Some(extent(tiles)),
        arrow: arrow(state, status, tiles),
        arrange: Some(arrange_action(&policy(status))),
    })
}
