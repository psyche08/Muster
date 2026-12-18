//! The mini map and the arrangement draft (archived ADR 0436 §10, ADR 0017).
//!
//! The mini map draws the layout musterd holds: every display of every Mac
//! on it, where this Mac's pointer is, and the crossing in progress. The
//! draft is app-core's own copy of that layout while the arrangement sheet
//! over Settings › Shared Macs is open. A drag snaps to the other displays'
//! edges, the issues are recomputed on every change, and Apply sends the
//! whole layout with the revision it started from. musterd stays the
//! authority: it checks every Apply again and refuses what it would not
//! publish, and a refusal shows as the write notice.
//!
//! Only public API of `muster_desk` is used: `arrange::{arrange,
//! is_connected, seam, MINIMUM_SEAM, Peer}` and the crate-root `Panel`,
//! `Rect` and `Topology` (with the error `Topology::validate` returns).
//! Snapping, the issues and the components are app-core's own.

#[cfg(test)]
mod tests;

use muster_core::DeviceId;
use muster_desk::arrange::{self, MINIMUM_SEAM, Peer};
use muster_desk::{GeometryError, Panel, Rect, Topology};
use muster_proto::app::{AccessState, TileState};
use muster_proto::v1::DeskSide;

use super::*;

/// The mini map's row key.
pub(crate) const LAYOUT: &str = "desk.layout";
/// The draft's row key.
pub(crate) const DRAFT: &str = "desk.draft";

// The draft's action ids (archived ADR 0436 §2.6); `arrange` is the desk module's.
pub(crate) const APPLY: &str = "apply";
pub(crate) const APPLY_MINE: &str = "apply_mine";
pub(crate) const REVERT: &str = "revert";
pub(crate) const LOAD_THEIRS: &str = "load_theirs";
pub(crate) const AUTO_ARRANGE: &str = "auto_arrange";
pub(crate) const CANCEL: &str = "cancel";

/// How close, in screen points, a dragged edge must come to another
/// display's edge to snap onto it.
const SNAP_POINTS: f64 = 8.0;
/// Tolerance when deciding that two edges lie on one line.
const EDGE: f64 = 0.0001;

/// The arrangement sheet's draft: app-core's copy of the layout while the
/// sheet is open. It outlives Background and a closed window; Cancel, an
/// Apply musterd accepted and `cancel_all` end it.
pub(crate) struct Draft {
    /// Numbers drafts: an Apply's answer for an earlier one leaves this
    /// one alone.
    id: u64,
    /// The layout revision the draft started from (`DeskLayoutApply.base`).
    base: Option<v1::DeskStamp>,
    /// That layout's tiles.
    base_tiles: Vec<v1::DeskTile>,
    /// The draft's tiles, in the layout's order.
    tiles: Vec<v1::DeskTile>,
    /// The selected tile's key; "" for none.
    selected: String,
    /// The guides of the drag in progress.
    guides: Vec<app::SnapGuide>,
    /// A newer layout arrived while the draft was modified, or musterd
    /// refused an Apply because of one.
    conflict: bool,
    /// An Apply is waiting for musterd's answer.
    applying: bool,
}

impl Draft {
    /// Whether the draft differs from the layout it started from.
    fn modified(&self) -> bool {
        self.tiles.len() != self.base_tiles.len()
            || self.tiles.iter().any(|tile| {
                !self
                    .base_tiles
                    .iter()
                    .any(|base| same_display(base, tile) && base.frame == tile.frame)
            })
    }

    fn index(&self, key: &str) -> Option<usize> {
        self.tiles.iter().position(|tile| tile_key(tile) == key)
    }

    /// Starts again from `doc`'s layout, keeping the selection if its
    /// display is still there.
    fn rebase(&mut self, doc: &v1::DeskDocSummary) {
        self.base = doc.layout.clone();
        self.base_tiles = doc.tiles.clone();
        self.tiles = doc.tiles.clone();
        self.guides.clear();
        self.conflict = false;
        if self.index(&self.selected).is_none() {
            self.selected.clear();
        }
    }
}

// ------------------------------------------------------------- tiles

/// `desk.tile.<device id>/<display uuid>`.
fn tile_key(tile: &v1::DeskTile) -> String {
    format!("{TILE}{}/{}", tile.device_id, tile.uuid)
}

fn same_display(a: &v1::DeskTile, b: &v1::DeskTile) -> bool {
    a.device_id == b.device_id && a.uuid == b.uuid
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

/// Moves a tile's top-left corner, keeping its size.
fn set_origin(tile: &mut v1::DeskTile, x: f64, y: f64) {
    let mut moved = frame(tile);
    moved.x = x;
    moved.y = y;
    tile.frame = Some(desk_rect(&moved));
}

/// A length in desk points as a person reads it: whole points.
fn points(value: f64) -> i64 {
    value.round() as i64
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

/// Each tile's display name; one the inventory does not name reads as the
/// Displays page reads it (archived ADR 0436 §6): "Built-in Display", or numbered
/// among its Mac's external displays in tile order, since a tile carries no
/// display id.
fn titles(tiles: &[v1::DeskTile]) -> Vec<String> {
    tiles
        .iter()
        .enumerate()
        .map(|(i, tile)| {
            let name = tile.name.trim();
            if !name.is_empty() {
                name.to_owned()
            } else if tile.built_in {
                t!(monitors::UNNAMED_BUILT_IN)
            } else {
                let number = tiles[..=i]
                    .iter()
                    .filter(|t| t.device_id == tile.device_id && !t.built_in)
                    .count();
                t!(monitors::UNNAMED_EXTERNAL, number = number)
            }
        })
        .collect()
}

/// The desk id `arrange` sorts and groups by. A device id is hex; any other
/// text keeps its byte order, so the order never depends on the input's.
fn device_key(device: &str) -> DeviceId {
    DeviceId::from_hex(device).unwrap_or_else(|_| {
        let mut bytes = [0u8; 32];
        for (byte, text) in bytes.iter_mut().zip(device.bytes()) {
            *byte = text;
        }
        DeviceId(bytes)
    })
}

/// A tile as the desk model's panel, identified as musterd identifies it
/// (`<device id>:<display uuid>`) and nameless, as musterd validates it.
fn panel(tile: &v1::DeskTile, local: Rect, frame: Rect) -> Panel {
    Panel {
        id: format!("{}:{}", tile.device_id, tile.uuid),
        device: device_key(&tile.device_id),
        name: String::new(),
        local,
        frame,
    }
}

/// Whether this Mac holds an inventory of `device`: its own, or one that
/// gave any of its tiles a native rectangle. Only then can a tile without
/// one be a display that is gone.
fn knows_displays(state: &State, tiles: &[v1::DeskTile], device: &str) -> bool {
    state.is_self(device)
        || tiles
            .iter()
            .any(|tile| tile.device_id == device && tile.local.is_some())
}

/// Groups of tiles the pointer can move between across shared edges, as
/// the arranger counts them: each tile's group, numbered by its first tile.
fn components(frames: &[Rect]) -> Vec<usize> {
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let mut parent: Vec<usize> = (0..frames.len()).collect();
    for i in 0..frames.len() {
        for j in (i + 1)..frames.len() {
            if arrange::seam(&frames[i], &frames[j]) >= MINIMUM_SEAM {
                let (a, b) = (root(&mut parent, i), root(&mut parent, j));
                parent[a.max(b)] = a.min(b);
            }
        }
    }
    (0..frames.len()).map(|i| root(&mut parent, i)).collect()
}

/// The group the rest of the desk is measured against: the one with the
/// most displays; among equals, one holding a display of this Mac; then the
/// first. Every display outside it is cut off.
fn main_group(state: &State, tiles: &[v1::DeskTile], groups: &[usize]) -> usize {
    let mut best: Option<(usize, bool, usize)> = None;
    for &group in groups {
        let members = || (0..tiles.len()).filter(move |&i| groups[i] == group);
        let size = members().count();
        let home = members().any(|i| state.is_self(&tiles[i].device_id));
        let better = best.is_none_or(|(most, held, first)| {
            (size, home) > (most, held) || ((size, home) == (most, held) && group < first)
        });
        if better {
            best = Some((size, home, group));
        }
    }
    best.map_or(0, |(_, _, group)| group)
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

/// This Mac's name, as the roster has it.
fn this_name(state: &State) -> String {
    name(state, &state.self_id)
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

/// How a Mac's tiles are drawn (archived ADR 0436 §10), with the word VoiceOver
/// says for it: OFFLINE while the roster or the layout says it is offline;
/// PAUSED while its outbound line (§5) reads NOT_SHARED ("Not shared") or
/// NOT_SHARING ("Not sharing"), and for this Mac's own while its switch is
/// off; otherwise ONLINE, with no word. A Mac with no entry here, drawn
/// only in the draft, is PAUSED and not shared: this Mac does not share
/// with it.
fn tile_state(
    state: &State,
    status: &v1::DeskStatus,
    policy: &v1::DeskPolicy,
    device: &str,
) -> (TileState, String) {
    if state.is_self(device) {
        return if policy.enabled {
            (TileState::Online, String::new())
        } else {
            (TileState::Paused, t!(desk::TILE_NOT_SHARING))
        };
    }
    let offline = status
        .doc
        .as_ref()
        .is_some_and(|doc| doc.offline.iter().any(|d| d == device))
        || presence(state, device) == Presence::Offline;
    if offline {
        return (TileState::Offline, t!(desk::TILE_OFFLINE));
    }
    match outbound_state(state, status, device) {
        None | Some(AccessState::NotShared) => (TileState::Paused, t!(desk::TILE_NOT_SHARED)),
        Some(AccessState::NotSharing) => (TileState::Paused, t!(desk::TILE_NOT_SHARING)),
        Some(_) => (TileState::Online, String::new()),
    }
}

/// A tile's spoken value, the same in the mini map and the sheet: its
/// Mac's name on the label tile, its state in words while PAUSED or
/// OFFLINE, and the pointer, joined as each language punctuates a list.
fn a11y_value(mac_label: &str, state_word: &str, pointer_here: bool) -> String {
    let pointer = if pointer_here {
        t!(desk::TILE_POINTER)
    } else {
        String::new()
    };
    [mac_label, state_word, pointer.as_str()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .fold(String::new(), |list, item| {
            if list.is_empty() {
                item.to_owned()
            } else {
                t!(desk::A11Y_JOIN, list = list, item = item)
            }
        })
}

/// "Arrange…": it opens the draft and Settings › Shared Macs.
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
/// (ADR 0017).
fn places(
    state: &State,
    tiles: &[v1::DeskTile],
    device: &str,
    enabled: bool,
) -> Vec<app::DeskPlaceOption> {
    let reason = if enabled {
        String::new()
    } else {
        t!(desk::PLACE_MODIFIED)
    };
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
                enabled,
                disabled_reason: reason.clone(),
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

/// The tiles as drawn. The mini map's carry a context menu; places are
/// offered on label tiles, enabled per `place`.
fn tile_views(
    state: &State,
    status: &v1::DeskStatus,
    tiles: &[v1::DeskTile],
    map: bool,
    place: bool,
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
            // "This Mac" on this Mac's own label tile.
            let mac_label = match (label, this_mac) {
                (false, _) => String::new(),
                (true, true) => t!(menu::SCOPE_THIS_MAC),
                (true, false) => mac.clone(),
            };
            let (drawn, state_word) = tile_state(state, status, &policy, device);
            let pointer_here = label && pointer.as_deref() == Some(device);
            let mut actions = Vec::new();
            if map {
                actions.push(arrange_action(&policy));
                if !this_mac && shared(&policy, device) {
                    actions.push(stop_sharing(&mac));
                }
            }
            app::DeskTileView {
                key: tile_key(tile),
                device_id: device.into(),
                uuid: tile.uuid.clone(),
                rect: Some(desk_rect(&frame(tile))),
                title: titles[i].clone(),
                a11y_value: a11y_value(&mac_label, &state_word, pointer_here),
                mac_label,
                color_slot: status.color_slots.get(device).copied().unwrap_or_default(),
                this_mac,
                state: drawn as i32,
                pointer_here,
                a11y_position: a11y_position(state, tiles, &titles, i),
                label_tile: label,
                actions,
                places: if label {
                    places(state, tiles, device, place)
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

/// The mini map: musterd's layout, for this Mac and every Mac with an entry
/// here (another Mac's displays are walls for this Mac and are left out);
/// absent with no tile left.
pub(super) fn layout(state: &State, status: &v1::DeskStatus) -> Option<app::DeskLayoutView> {
    let policy = policy(status);
    let tiles: Vec<v1::DeskTile> = status
        .doc
        .as_ref()?
        .tiles
        .iter()
        .filter(|tile| {
            state.is_self(&tile.device_id)
                || policy.grants.iter().any(|g| g.device_id == tile.device_id)
        })
        .cloned()
        .collect();
    let tiles = tiles.as_slice();
    if tiles.is_empty() {
        return None;
    }
    // A modified draft, or one whose Apply is out, holds placement back:
    // two edits of one layout.
    Some(app::DeskLayoutView {
        key: LAYOUT.into(),
        tiles: tile_views(state, status, tiles, true, may_place(state)),
        extent: Some(extent(tiles)),
        arrow: arrow(state, status, tiles),
        arrange: Some(arrange_action(&policy)),
    })
}

/// The arrangement sheet, while the draft is open.
pub(super) fn draft_view(state: &State, status: &v1::DeskStatus) -> Option<app::DeskDraftView> {
    let draft = state.desk.draft.as_ref()?;
    let modified = draft.modified();
    let issues = issues(state, status, draft);
    let blocked = issues.iter().any(|issue| issue.tone() == Tone::Failed);
    let conflict = if draft.conflict {
        let author = status
            .doc
            .as_ref()
            .and_then(|doc| doc.layout.as_ref())
            .map_or("", |stamp| stamp.author.as_str());
        t!(desk::CONFLICT, mac = name(state, author))
    } else {
        String::new()
    };

    let mut apply = panel_action(APPLY, t!(desk::APPLY), ActionRole::Primary);
    if blocked {
        apply.enabled = false;
        apply.disabled_reason = t!(desk::APPLY_BLOCKED);
    } else if draft.conflict {
        apply.enabled = false;
        apply.disabled_reason = conflict.clone();
    } else if draft.applying || !modified {
        // An unchanged draft has nothing to apply: writing it again would
        // only replace the applied layer and conflict other Macs' drafts.
        apply.enabled = false;
    }
    let apply_mine = draft.conflict.then(|| {
        let mut mine = panel_action(APPLY_MINE, t!(desk::APPLY_MINE), ActionRole::Primary);
        if blocked {
            mine.enabled = false;
            mine.disabled_reason = t!(desk::APPLY_BLOCKED);
        } else if draft.applying {
            mine.enabled = false;
        }
        mine
    });
    // While an Apply is out the draft is what was sent: nothing edits it.
    let mut revert = panel_action(REVERT, t!(desk::REVERT), ActionRole::Secondary);
    revert.enabled = modified && !draft.applying;
    let mut auto_arrange =
        panel_action(AUTO_ARRANGE, t!(desk::AUTO_ARRANGE), ActionRole::Secondary);
    auto_arrange.enabled = !draft.applying;

    let selected = draft.index(&draft.selected);
    let (selected_detail, selected_x, selected_y) = match selected {
        Some(i) => {
            let tile = &draft.tiles[i];
            let r = frame(tile);
            let detail = t!(
                desk::SELECTED_DETAIL,
                display = titles(&draft.tiles)[i],
                mac = name(state, &tile.device_id),
                width = points(r.width),
                height = points(r.height)
            );
            (detail, r.x, r.y)
        }
        None => (String::new(), 0.0, 0.0),
    };

    Some(app::DeskDraftView {
        key: DRAFT.into(),
        tiles: tile_views(state, status, &draft.tiles, false, may_place(state)),
        extent: Some(extent(&draft.tiles)),
        guides: draft.guides.clone(),
        issues,
        selected: if selected.is_some() {
            draft.selected.clone()
        } else {
            String::new()
        },
        // The inspector says what to do while it has nothing to show.
        select_hint: if selected.is_some() {
            String::new()
        } else {
            t!(desk::SELECT_HINT)
        },
        selected_detail,
        selected_x,
        selected_y,
        modified,
        apply: Some(apply),
        apply_mine,
        revert: Some(revert),
        auto_arrange: Some(auto_arrange),
        cancel: Some(panel_action(
            CANCEL,
            t!(menu::CANCEL),
            ActionRole::Secondary,
        )),
        load_theirs: draft.conflict.then(|| {
            let mut theirs =
                panel_action(LOAD_THEIRS, t!(desk::LOAD_THEIRS), ActionRole::Secondary);
            theirs.enabled = !draft.applying;
            theirs
        }),
        conflict,
    })
}

fn issue(tile_keys: Vec<String>, tone: Tone, text: String) -> app::DraftIssue {
    app::DraftIssue {
        tile_keys,
        tone: tone as i32,
        text,
    }
}

/// The draft's issues, FAILED (blocking Apply) first, then ATTENTION, then
/// PLAIN. They restate the rules musterd applies to an Apply, so a refusal
/// is rare; musterd still decides.
fn issues(state: &State, status: &v1::DeskStatus, draft: &Draft) -> Vec<app::DraftIssue> {
    let tiles = &draft.tiles;
    let frames: Vec<Rect> = tiles.iter().map(frame).collect();
    let keys: Vec<String> = tiles.iter().map(tile_key).collect();
    let titles = titles(tiles);
    let of_mac = |device: &str| -> Vec<String> {
        tiles
            .iter()
            .zip(&keys)
            .filter(|(tile, _)| tile.device_id == device)
            .map(|(_, key)| key.clone())
            .collect()
    };
    let mut out = Vec::new();

    // Displays on top of each other.
    let mut overlapping = vec![false; tiles.len()];
    for i in 0..frames.len() {
        for j in (i + 1)..frames.len() {
            if frames[i].overlaps(&frames[j]) {
                overlapping[i] = true;
                overlapping[j] = true;
            }
        }
    }
    if overlapping.contains(&true) {
        let at: Vec<String> = keys
            .iter()
            .zip(&overlapping)
            .filter(|(_, over)| **over)
            .map(|(key, _)| key.clone())
            .collect();
        out.push(issue(at, Tone::Failed, t!(desk::ISSUE_OVERLAP)));
    }

    // Every other rule a layout is held to; an overlap is named above.
    let topology = Topology::new(
        tiles
            .iter()
            .zip(&frames)
            .map(|(tile, frame)| panel(tile, *frame, *frame))
            .collect(),
    );
    let invalid = match topology.validate() {
        Ok(()) | Err(GeometryError::Overlap(..) | GeometryError::LocalOverlap(..)) => None,
        Err(GeometryError::InvalidPanel(i)) => Some(vec![i]),
        Err(GeometryError::DuplicateId(a, b)) => Some(vec![a, b]),
        Err(GeometryError::TooManyPanelsOnDevice(device)) => Some(
            (0..tiles.len())
                .filter(|&i| device_key(&tiles[i].device_id) == device)
                .collect(),
        ),
        Err(GeometryError::PanelCount(_)) => Some(Vec::new()),
    };
    if let Some(at) = invalid {
        let at = at
            .into_iter()
            .filter_map(|i| keys.get(i).cloned())
            .collect();
        out.push(issue(at, Tone::Failed, t!(desk::ISSUE_INVALID)));
    }

    // A display whose size changed, or that its Mac no longer has.
    for (i, tile) in tiles.iter().enumerate() {
        match &tile.local {
            Some(local) if local.width != frames[i].width || local.height != frames[i].height => {
                out.push(issue(
                    vec![keys[i].clone()],
                    Tone::Failed,
                    t!(
                        desk::ISSUE_SIZE,
                        display = titles[i],
                        width = points(local.width),
                        height = points(local.height)
                    ),
                ));
            }
            None if knows_displays(state, tiles, &tile.device_id) => {
                out.push(issue(
                    vec![keys[i].clone()],
                    Tone::Failed,
                    t!(desk::ISSUE_UNKNOWN, display = titles[i]),
                ));
            }
            _ => {}
        }
    }

    // The pointer must reach every Mac, and every display, across edges.
    // Overlapping displays are named above, and moving them changes this.
    let macs = macs(tiles);
    let overlap = overlapping.contains(&true);
    let mut isolated: Vec<&str> = Vec::new();
    if macs.len() > 1 && !overlap {
        for &mac in &macs {
            let touches = (0..tiles.len())
                .filter(|&i| tiles[i].device_id == mac)
                .any(|i| {
                    (0..tiles.len())
                        .filter(|&j| tiles[j].device_id != mac)
                        .any(|j| arrange::seam(&frames[i], &frames[j]) >= MINIMUM_SEAM)
                });
            if !touches {
                isolated.push(mac);
                out.push(issue(
                    of_mac(mac),
                    Tone::Failed,
                    t!(desk::ISSUE_ISOLATED, mac = name(state, mac)),
                ));
            }
        }
    }
    // Only once every Mac touches another: until then the Macs named above
    // are the reason, and the groups say nothing more.
    if isolated.is_empty() && !overlap && !arrange::is_connected(topology.panels.as_slice()) {
        let groups = components(&frames);
        let main = main_group(state, tiles, &groups);
        for (i, group) in groups.iter().enumerate() {
            if *group != main {
                out.push(issue(
                    vec![keys[i].clone()],
                    Tone::Failed,
                    t!(desk::ISSUE_UNREACHABLE, display = titles[i]),
                ));
            }
        }
    }

    // A Mac drawn from the cache: allowed, with a warning.
    let offline = status
        .doc
        .as_ref()
        .map_or(&[][..], |doc| doc.offline.as_slice());
    for &mac in &macs {
        if offline.iter().any(|o| o == mac) {
            out.push(issue(
                of_mac(mac),
                Tone::Attention,
                t!(desk::ISSUE_OFFLINE, mac = name(state, mac)),
            ));
        }
    }

    // Moving the displays of a Mac in a crossing changes only the next one:
    // a stream keeps the layout it entered under.
    let moved = |device: &str| {
        tiles.iter().any(|tile| {
            tile.device_id == device
                && draft
                    .base_tiles
                    .iter()
                    .find(|base| same_display(base, tile))
                    .is_none_or(|base| base.frame != tile.frame)
        })
    };
    let crossings = [
        // This Mac's pointer is on the Mac it sends to.
        (status.sending_to.as_str(), name(state, &status.sending_to)),
        // The visitor's pointer is here.
        (status.visitor.as_str(), this_name(state)),
    ];
    let mut told = Vec::new();
    for (device, on) in crossings {
        if !device.is_empty() && !told.contains(&on) && moved(device) {
            out.push(issue(
                of_mac(device),
                Tone::Plain,
                t!(desk::ISSUE_POINTER, mac = on),
            ));
            told.push(on);
        }
    }
    out
}

// ------------------------------------------------------------- editing

/// Opens the draft from musterd's layout, or keeps the one open. Only with
/// a Mac shared and a layout to arrange.
fn open(state: &mut State) -> bool {
    if state.desk.draft.is_some() {
        return true;
    }
    let Some(status) = &state.desk.status else {
        return false;
    };
    let doc = status.doc.clone().unwrap_or_default();
    if doc.tiles.is_empty() || !shares_any(&policy(status)) {
        return false;
    }
    state.desk.drafts += 1;
    state.desk.draft = Some(Draft {
        id: state.desk.drafts,
        base: doc.layout,
        base_tiles: doc.tiles.clone(),
        tiles: doc.tiles,
        selected: String::new(),
        guides: Vec::new(),
        conflict: false,
        applying: false,
    });
    true
}

/// "Arrange…" on the mini map or a tile: the draft, over Settings › Shared
/// Macs.
pub(super) fn arrange(state: &mut State, ctx: &Ctx) {
    if open(state) {
        show_settings(state, ctx);
    } else {
        log::debug!("desk: nothing to arrange");
    }
}

/// A button of the arrangement sheet.
pub(super) fn action(state: &mut State, ctx: &Ctx, id: &str) {
    let Some(draft) = state.desk.draft.as_ref() else {
        log::debug!("desk draft: none open for {id:?}");
        return;
    };
    let applying = draft.applying;
    match id {
        APPLY => apply(state, ctx, false),
        APPLY_MINE => apply(state, ctx, true),
        // Revert and Load Theirs both start again from the current layout.
        // While musterd restarts there is none to start from yet.
        REVERT | LOAD_THEIRS if !applying => {
            let Some(doc) = layout_now(state) else {
                log::debug!("desk draft: no layout to {id} to yet");
                return;
            };
            start_again(state, &doc);
        }
        AUTO_ARRANGE if !applying => auto_arrange(state),
        REVERT | LOAD_THEIRS | AUTO_ARRANGE => {
            log::debug!("desk draft: {id} waits for the Apply's answer");
        }
        CANCEL => state.desk.draft = None,
        other => log::debug!("desk draft: no action {other:?}"),
    }
}

/// The layout musterd holds now. None while musterd restarts (no status)
/// or runs no sharing service (no document): the draft waits for one.
fn layout_now(state: &State) -> Option<v1::DeskDocSummary> {
    state.desk.status.as_ref()?.doc.clone()
}

/// Starts the draft again from `doc`, keeping the selection where its
/// display is still there; a layout with no tiles leaves nothing to arrange
/// and closes it.
fn start_again(state: &mut State, doc: &v1::DeskDocSummary) {
    if doc.tiles.is_empty() {
        state.desk.draft = None;
    } else if let Some(draft) = state.desk.draft.as_mut() {
        draft.rebase(doc);
    }
}

/// The draft a person may edit: open, and not waiting for an Apply's
/// answer, so what was sent is what an accepted Apply closes.
fn editable(state: &mut State) -> Option<&mut Draft> {
    state.desk.draft.as_mut().filter(|draft| !draft.applying)
}

/// A drag: the tile snaps within 8 screen points of another display's
/// edge, and `end` keeps where it landed.
pub(super) fn drag(state: &mut State, drag: app::DragTile) {
    let Some(draft) = editable(state) else {
        return;
    };
    let Some(i) = draft.index(&drag.key) else {
        return;
    };
    if !drag.x.is_finite() || !drag.y.is_finite() {
        return;
    }
    // A scale that is no positive number reads as one desk point per screen
    // point; a shell always sends its canvas's.
    let scale = if drag.canvas_scale.is_finite() && drag.canvas_scale > 0.0 {
        drag.canvas_scale
    } else {
        1.0
    };
    let frames: Vec<Rect> = draft.tiles.iter().map(frame).collect();
    let (x, y, guides) = snap(&frames, i, drag.x, drag.y, SNAP_POINTS / scale);
    set_origin(&mut draft.tiles[i], x, y);
    draft.selected = drag.key;
    draft.guides = if drag.end { Vec::new() } else { guides };
}

/// The inspector's X and Y: exactly there, no snapping.
pub(super) fn move_tile(state: &mut State, to: app::MoveTile) {
    let Some(draft) = editable(state) else {
        return;
    };
    let Some(i) = draft.index(&to.key) else {
        return;
    };
    if !to.x.is_finite() || !to.y.is_finite() {
        return;
    }
    set_origin(&mut draft.tiles[i], to.x, to.y);
    draft.selected = to.key;
    draft.guides.clear();
}

/// Selects a tile; "" clears the selection.
pub(super) fn select(state: &mut State, key: String) {
    let Some(draft) = state.desk.draft.as_mut() else {
        return;
    };
    if key.is_empty() || draft.index(&key).is_some() {
        draft.selected = key;
    }
}

/// Whether "Put … beside …" may be sent: never over a modified draft, nor
/// while the draft's Apply is out.
pub(super) fn may_place(state: &State) -> bool {
    !state
        .desk
        .draft
        .as_ref()
        .is_some_and(|draft| draft.applying || draft.modified())
}

/// Where a dragged tile lands: within `radius` desk points of a line
/// another tile's edge lies on, its nearest edge moves onto that line;
/// otherwise it lands on whole points. Returns the position and a guide
/// along each line it meets.
fn snap(
    frames: &[Rect],
    moving: usize,
    x: f64,
    y: f64,
    radius: f64,
) -> (f64, f64, Vec<app::SnapGuide>) {
    let me = frames[moving];
    let others: Vec<Rect> = frames
        .iter()
        .enumerate()
        .filter(|(j, _)| *j != moving)
        .map(|(_, r)| *r)
        .collect();
    // The nearest line within reach of either edge, as (line, offset of
    // that edge from the near corner).
    let nearest = |start: f64, size: f64, lines: &[f64]| -> Option<(f64, f64)> {
        let mut best: Option<(f64, f64, f64)> = None;
        for &line in lines {
            for offset in [0.0, size] {
                let distance = (line - (start + offset)).abs();
                if distance <= radius && best.is_none_or(|(_, _, d)| distance < d) {
                    best = Some((line, offset, distance));
                }
            }
        }
        best.map(|(line, offset, _)| (line, offset))
    };
    let xs: Vec<f64> = others.iter().flat_map(|r| [r.x, r.max_x()]).collect();
    let ys: Vec<f64> = others.iter().flat_map(|r| [r.y, r.max_y()]).collect();
    let snapped_x = nearest(x, me.width, &xs);
    let snapped_y = nearest(y, me.height, &ys);
    let x = snapped_x.map_or(x.round(), |(line, offset)| line - offset);
    let y = snapped_y.map_or(y.round(), |(line, offset)| line - offset);
    let placed = Rect::new(x, y, me.width, me.height);

    let mut guides = Vec::new();
    if snapped_x.is_some() {
        for line in [placed.x, placed.max_x()] {
            let along: Vec<&Rect> = others
                .iter()
                .filter(|r| (r.x - line).abs() < EDGE || (r.max_x() - line).abs() < EDGE)
                .collect();
            if !along.is_empty() {
                guides.push(app::SnapGuide {
                    vertical: true,
                    at: line,
                    from: along.iter().map(|r| r.y).fold(placed.y, f64::min),
                    to: along
                        .iter()
                        .map(|r| r.max_y())
                        .fold(placed.max_y(), f64::max),
                });
            }
        }
    }
    if snapped_y.is_some() {
        for line in [placed.y, placed.max_y()] {
            let along: Vec<&Rect> = others
                .iter()
                .filter(|r| (r.y - line).abs() < EDGE || (r.max_y() - line).abs() < EDGE)
                .collect();
            if !along.is_empty() {
                guides.push(app::SnapGuide {
                    vertical: false,
                    at: line,
                    from: along.iter().map(|r| r.x).fold(placed.x, f64::min),
                    to: along
                        .iter()
                        .map(|r| r.max_x())
                        .fold(placed.max_x(), f64::max),
                });
            }
        }
    }
    (x, y, guides)
}

/// Auto Arrange: the arranger's layout of the draft's Macs, starting from
/// where the draft has them, so it keeps what the person arranged and
/// clears overlaps, gaps, changed sizes and displays that are gone. A Mac
/// with no inventory here keeps its tiles, as musterd's re-arrange does.
fn auto_arrange(state: &mut State) {
    let Some(draft) = state.desk.draft.as_ref().filter(|draft| !draft.applying) else {
        return;
    };
    let tiles = &draft.tiles;
    let mut peers = Vec::new();
    let mut remembered = Vec::new();
    for mac in macs(tiles) {
        let known = knows_displays(state, tiles, mac);
        let panels: Vec<Panel> = tiles
            .iter()
            .filter(|tile| tile.device_id == mac)
            .filter_map(|tile| match &tile.local {
                Some(local) => Some(panel(tile, rect(Some(local)), frame(tile))),
                // A display its Mac no longer has.
                None if known => None,
                None => Some(panel(tile, frame(tile), frame(tile))),
            })
            .collect();
        remembered.extend(panels.iter().cloned());
        if !panels.is_empty() {
            peers.push(Peer {
                device: device_key(mac),
                panels,
            });
        }
    }
    // Like musterd, an arrangement of one Mac says nothing about where Macs
    // sit relative to each other.
    let relates = remembered
        .first()
        .is_some_and(|first| remembered.iter().any(|p| p.device != first.device));
    let sources: Vec<&[Panel]> = if relates {
        vec![remembered.as_slice()]
    } else {
        Vec::new()
    };
    let arranged = arrange::arrange(&peers, &sources);
    let tiles: Vec<v1::DeskTile> = tiles
        .iter()
        .filter_map(|tile| {
            let id = panel(tile, Rect::default(), Rect::default()).id;
            let placed = arranged.panels.iter().find(|p| p.id == id)?;
            let mut tile = tile.clone();
            tile.frame = Some(desk_rect(&placed.frame));
            Some(tile)
        })
        .collect();
    if let Some(draft) = state.desk.draft.as_mut() {
        draft.tiles = tiles;
        draft.guides.clear();
        if draft.index(&draft.selected).is_none() {
            draft.selected.clear();
        }
    }
}

/// Apply, or Apply Mine (`force`) after a conflict: the whole draft with
/// the revision it started from. Only while the sheet offers it.
fn apply(state: &mut State, ctx: &Ctx, force: bool) {
    let offered = view(state)
        .and_then(|view| view.draft)
        .and_then(|draft| if force { draft.apply_mine } else { draft.apply })
        .is_some_and(|action| action.enabled);
    let Some(draft) = state.desk.draft.as_mut().filter(|_| offered) else {
        log::debug!("desk draft: apply not offered");
        return;
    };
    draft.applying = true;
    let id = draft.id;
    let op = Op::ApplyLayout(v1::DeskLayoutApply {
        // musterd ignores everything but where each display goes.
        tiles: draft
            .tiles
            .iter()
            .map(|tile| v1::DeskTile {
                device_id: tile.device_id.clone(),
                uuid: tile.uuid.clone(),
                frame: tile.frame,
                ..Default::default()
            })
            .collect(),
        base: draft.base.clone(),
        force,
    });
    #[cfg(test)]
    state.desk.sent.push(op.clone());
    let client = ctx.backend.local();
    spawn(ctx, async move {
        let request = Req::Desk(v1::DeskRequest { op: Some(op) });
        let (conflict, result) = match client.call(request).await {
            Ok(Resp::Desk(status)) => (false, Ok(Box::new(status))),
            Ok(_) => (false, Err(unexpected())),
            Err(error) => (refused_as_stale(&error), Err(error.into())),
        };
        Msg::DeskApplied {
            draft: id,
            conflict,
            result,
        }
    });
}

/// Whether musterd refused an Apply because the layout changed since its
/// base: its Conflict code. app-core's `Error` does not keep the code, so it
/// is read here, before the conversion.
fn refused_as_stale(error: &muster_rpc::Error) -> bool {
    matches!(
        error,
        muster_rpc::Error::Remote {
            code: v1::error::Code::Conflict,
            ..
        }
    )
}

/// An Apply's answer. Accepted, the sheet closes; refused because the
/// layout changed, the draft shows the conflict; refused otherwise, the
/// notice says why and the draft stays. An accepted answer's status is kept
/// as `answer_status` allows: the open watch carries the new layout.
pub(in crate::update) fn applied(
    state: &mut State,
    id: u64,
    conflict: bool,
    result: Result<Box<v1::DeskStatus>, Error>,
) {
    let mine = state
        .desk
        .draft
        .as_ref()
        .is_some_and(|draft| draft.id == id);
    match result {
        Ok(status) => {
            state.desk.notice.clear();
            if mine {
                state.desk.draft = None;
            }
            answer_status(state, *status);
        }
        Err(error) => {
            log::debug!("desk apply_layout: {error}");
            if let Some(draft) = state.desk.draft.as_mut().filter(|_| mine) {
                draft.applying = false;
                draft.conflict |= conflict;
            }
            if !conflict {
                state.desk.notice = t!(desk::WRITE_FAILED, error = error.shown());
            }
            // A newer layout may have arrived while the Apply was out.
            follow(state);
        }
    }
}

/// A new status: the draft keeps up. A newer layout replaces an unmodified
/// draft silently (or closes it when it has no tiles) and marks a modified
/// one as in conflict. A draft that stays keeps its displays true to the
/// layout (see `keep_up`). Nothing moves while an Apply is out: its own
/// layout arrives before its answer. Without a layout the draft waits.
pub(super) fn follow(state: &mut State) {
    let Some(doc) = layout_now(state) else {
        return;
    };
    let Some(draft) = state.desk.draft.as_ref() else {
        return;
    };
    let newer = doc.layout != draft.base;
    if newer && !draft.applying && !draft.modified() {
        start_again(state, &doc);
        return;
    }
    // The Macs whose displays this Mac knows, by the layout as it is now.
    let known: Vec<String> = macs(&draft.tiles)
        .into_iter()
        .chain(macs(&doc.tiles))
        .filter(|mac| knows_displays(state, &doc.tiles, mac))
        .map(str::to_owned)
        .collect();
    let Some(draft) = state.desk.draft.as_mut() else {
        return;
    };
    keep_up(draft, &doc, &known);
    if newer && !draft.applying {
        draft.conflict = true;
    }
}

/// Keeps an open draft's displays true to the layout, which musterd builds
/// from each Mac's displays as they are, so an Apply musterd would refuse
/// for misrepresenting a Mac is blocked here first:
/// - a display still on the layout takes its native size, built-in flag and
///   name from it;
/// - one the layout no longer has, of a Mac whose displays this Mac knows
///   (`known`), is gone: it loses its native size, so "no longer connected"
///   blocks Apply and Auto Arrange drops it;
/// - one the layout has and the draft lacks joins the draft where the
///   layout put it, unless it is itself a display that is gone (Auto
///   Arrange may have dropped it while the layout still drew it).
fn keep_up(draft: &mut Draft, doc: &v1::DeskDocSummary, known: &[String]) {
    let knows = |device: &str| known.iter().any(|mac| mac == device);
    for tile in &mut draft.tiles {
        match doc.tiles.iter().find(|now| same_display(now, tile)) {
            Some(now) => {
                tile.local = now.local;
                tile.built_in = now.built_in;
                tile.name = now.name.clone();
            }
            None if knows(&tile.device_id) => tile.local = None,
            None => {}
        }
    }
    for now in &doc.tiles {
        let gone = now.local.is_none() && knows(&now.device_id);
        if !gone && !draft.tiles.iter().any(|tile| same_display(tile, now)) {
            draft.tiles.push(now.clone());
        }
    }
}
