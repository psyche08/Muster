//! The mini map and the arrangement draft (archived ADR 0436 §10), on Mac-A with
//! Mac-B and Mac-C shared. Mac-A's built-in display is left of Mac-B's
//! Studio Display, and Mac-C's LG UltraFine is right of that.

use super::*;
use crate::update::desk::tests::{desk, ids, intent_desk, macs, ready};
use crate::update::menu_bar::tests as fixtures;
use muster_proto::app::desk_intent::Op as I;

// ------------------------------------------------------------- fixtures

const A1: &str = "desk.tile.mac-a/A-1";
const A2: &str = "desk.tile.mac-a/A-2";
const B1: &str = "desk.tile.mac-b/B-1";
const B2: &str = "desk.tile.mac-b/B-2";
const C1: &str = "desk.tile.mac-c/C-1";

fn r(x: f64, y: f64, width: f64, height: f64) -> v1::DeskRect {
    v1::DeskRect {
        x,
        y,
        width,
        height,
    }
}

/// A display at `x`, `y` on the desk, at the native origin on its Mac.
fn tile(device: &str, uuid: &str, name: &str, x: f64, y: f64, w: f64, h: f64) -> v1::DeskTile {
    v1::DeskTile {
        device_id: device.into(),
        uuid: uuid.into(),
        frame: Some(r(x, y, w, h)),
        local: Some(r(0.0, 0.0, w, h)),
        built_in: false,
        name: name.into(),
    }
}

fn stamp(lamport: u64, author: &str) -> v1::DeskStamp {
    v1::DeskStamp {
        lamport,
        author: author.into(),
    }
}

/// Sharing on with Mac-B and Mac-C, and the layout Mac-B last wrote.
fn arranged() -> v1::DeskStatus {
    let mut status = ready(&[("mac-b", true), ("mac-c", true)]);
    let mut a1 = tile(
        "mac-a",
        "A-1",
        "Built-in Retina Display",
        0.0,
        0.0,
        1512.0,
        982.0,
    );
    a1.built_in = true;
    status.doc = Some(v1::DeskDocSummary {
        layout: Some(stamp(3, "mac-b")),
        tiles: vec![
            a1,
            tile(
                "mac-b",
                "B-1",
                "Studio Display",
                1512.0,
                0.0,
                2560.0,
                1440.0,
            ),
            tile("mac-c", "C-1", "LG UltraFine", 4072.0, 0.0, 1920.0, 1080.0),
        ],
        ..Default::default()
    });
    status.color_slots = [("mac-a", 1), ("mac-b", 2), ("mac-c", 3)]
        .into_iter()
        .map(|(id, slot)| (id.to_owned(), slot))
        .collect();
    status
}

fn tiles_of(status: &mut v1::DeskStatus) -> &mut Vec<v1::DeskTile> {
    &mut status.doc.as_mut().unwrap().tiles
}

/// Mac-A with the layout and the draft open.
fn drafting(status: v1::DeskStatus) -> State {
    let mut state = macs();
    set_status(&mut state, status);
    assert!(open(&mut state), "the draft opens");
    state
}

fn map(state: &State) -> app::DeskLayoutView {
    desk(state)
        .layout
        .expect("a layout with tiles has a mini map")
}

fn sheet(state: &State) -> app::DeskDraftView {
    desk(state).draft.expect("the draft is open")
}

fn find<'a>(tiles: &'a [app::DeskTileView], key: &str) -> &'a app::DeskTileView {
    tiles
        .iter()
        .find(|t| t.key == key)
        .unwrap_or_else(|| panic!("no tile {key}"))
}

fn at(view: &app::DeskDraftView, key: &str) -> (f64, f64) {
    let rect = find(&view.tiles, key).rect.unwrap();
    (rect.x, rect.y)
}

fn texts(view: &app::DeskDraftView) -> Vec<(Tone, String)> {
    view.issues
        .iter()
        .map(|issue| (issue.tone(), issue.text.clone()))
        .collect()
}

fn move_to(state: &mut State, key: &str, x: f64, y: f64) {
    move_tile(
        state,
        app::MoveTile {
            key: key.into(),
            x,
            y,
        },
    );
}

fn drag_to(state: &mut State, key: &str, x: f64, y: f64, scale: f64, end: bool) {
    drag(
        state,
        app::DragTile {
            key: key.into(),
            x,
            y,
            end,
            canvas_scale: scale,
        },
    );
}

fn apply_op(view: &app::DeskDraftView, base: Option<v1::DeskStamp>, force: bool) -> Op {
    Op::ApplyLayout(v1::DeskLayoutApply {
        tiles: view
            .tiles
            .iter()
            .map(|t| v1::DeskTile {
                device_id: t.device_id.clone(),
                uuid: t.uuid.clone(),
                frame: t.rect,
                ..Default::default()
            })
            .collect(),
        base,
        force,
    })
}

// ------------------------------------------------------------- the mini map

#[test]
fn mini_map_tiles_state_pointer_and_arrow() {
    let mut state = macs();
    let mut status = arranged();
    tiles_of(&mut status).push(v1::DeskTile {
        name: String::new(),
        ..tile("mac-b", "B-2", "", 1512.0, 1440.0, 1920.0, 1080.0)
    });
    set_status(&mut state, status.clone());
    let view = map(&state);
    assert_eq!(view.key, LAYOUT);
    let keys: Vec<_> = view.tiles.iter().map(|t| t.key.as_str()).collect();
    assert_eq!(keys, [A1, B1, C1, B2]);
    assert_eq!(view.extent, Some(r(0.0, 0.0, 5992.0, 2520.0)));
    assert!(view.arrow.is_none(), "no input crosses");

    let a1 = find(&view.tiles, A1);
    assert!(a1.this_mac && a1.label_tile && a1.pointer_here);
    assert_eq!(a1.title, "Built-in Retina Display");
    assert_eq!(a1.mac_label, t!(menu::SCOPE_THIS_MAC));
    assert_eq!(a1.color_slot, 1);
    assert_eq!(a1.rect, Some(r(0.0, 0.0, 1512.0, 982.0)));
    let b1 = find(&view.tiles, B1);
    assert!(!b1.this_mac && b1.label_tile && !b1.pointer_here);
    assert_eq!((b1.mac_label.as_str(), b1.color_slot), ("Mac-B", 2));
    // The smaller display carries no label; an unnamed one is numbered.
    let b2 = find(&view.tiles, B2);
    assert!(!b2.label_tile && b2.mac_label.is_empty() && b2.places.is_empty());
    assert_eq!(b2.title, t!(monitors::UNNAMED_EXTERNAL, number = 2));
    for tile in &view.tiles {
        assert_eq!(tile.state(), TileState::Online, "{}", tile.key);
    }
    // Spoken: the Mac on its label tile, and the pointer; an online tile
    // says no state.
    let spoken = |parts: &[String]| {
        parts[1..].iter().fold(parts[0].clone(), |list, item| {
            t!(desk::A11Y_JOIN, list = list, item = item)
        })
    };
    assert_eq!(
        find(&view.tiles, A1).a11y_value,
        spoken(&[t!(menu::SCOPE_THIS_MAC), t!(desk::TILE_POINTER)])
    );
    assert_eq!(find(&view.tiles, B1).a11y_value, "Mac-B");
    assert!(find(&view.tiles, B2).a11y_value.is_empty());

    // Offline Macs are hatched; Macs not shared, or not sharing, dashed.
    status.doc.as_mut().unwrap().offline = vec!["mac-c".into()];
    status.policy.as_mut().unwrap().grants[0].share = false;
    set_status(&mut state, status.clone());
    let view = map(&state);
    assert_eq!(find(&view.tiles, C1).state(), TileState::Offline);
    assert_eq!(find(&view.tiles, B1).state(), TileState::Paused);
    assert_eq!(find(&view.tiles, A1).state(), TileState::Online);
    // Each says why, the unlabelled tile too.
    assert_eq!(
        find(&view.tiles, C1).a11y_value,
        spoken(&["Mac-C".into(), t!(desk::TILE_OFFLINE)])
    );
    assert_eq!(
        find(&view.tiles, B1).a11y_value,
        spoken(&["Mac-B".into(), t!(desk::TILE_NOT_SHARED)])
    );
    assert_eq!(find(&view.tiles, B2).a11y_value, t!(desk::TILE_NOT_SHARED));
    status.doc.as_mut().unwrap().offline.clear();
    status.policy.as_mut().unwrap().grants[0].share = true;
    // The roster's word is enough for offline (archived ADR 0436 §10).
    state.network.as_mut().unwrap().members[1].presence = "offline".into();
    set_status(&mut state, status.clone());
    assert_eq!(find(&map(&state).tiles, B1).state(), TileState::Offline);
    state.network.as_mut().unwrap().members[1].presence = "online".into();
    // Mac-C paused its sharing: only its tiles are dashed.
    status.peers[1].reasons = vec![DeskReason::Paused as i32];
    set_status(&mut state, status.clone());
    let view = map(&state);
    assert_eq!(find(&view.tiles, C1).state(), TileState::Paused);
    assert_eq!(
        find(&view.tiles, C1).a11y_value,
        spoken(&["Mac-C".into(), t!(desk::TILE_NOT_SHARING)])
    );
    assert_eq!(find(&view.tiles, A1).state(), TileState::Online);
    assert_eq!(find(&view.tiles, B1).state(), TileState::Online);
    // This Mac's switch off: every Mac's outbound line reads NOT_SHARING,
    // so every tile is dashed, this Mac's too.
    status.peers[1].reasons.clear();
    status.policy.as_mut().unwrap().enabled = false;
    set_status(&mut state, status.clone());
    for tile in &map(&state).tiles {
        assert_eq!(tile.state(), TileState::Paused, "{}", tile.key);
    }
    assert_eq!(
        find(&map(&state).tiles, A1).a11y_value,
        spoken(&[
            t!(menu::SCOPE_THIS_MAC),
            t!(desk::TILE_NOT_SHARING),
            t!(desk::TILE_POINTER),
        ])
    );
    status.policy.as_mut().unwrap().enabled = true;

    // This Mac's input on Mac-B: the pointer is there, the arrow points
    // from this Mac to it.
    status.mode = DeskMode::Sending as i32;
    status.sending_to = "mac-b".into();
    set_status(&mut state, status.clone());
    let view = map(&state);
    assert!(find(&view.tiles, B1).pointer_here);
    assert!(!find(&view.tiles, B2).pointer_here, "label tile only");
    assert!(!find(&view.tiles, A1).pointer_here);
    assert_eq!(
        find(&view.tiles, B1).a11y_value,
        spoken(&["Mac-B".into(), t!(desk::TILE_POINTER)])
    );
    assert_eq!(find(&view.tiles, A1).a11y_value, t!(menu::SCOPE_THIS_MAC));
    let arrow = view.arrow.unwrap();
    assert_eq!((arrow.from_tile.as_str(), arrow.to_tile.as_str()), (A1, B1));

    // Mac-C using this Mac: the arrow points here.
    status.mode = DeskMode::Receiving as i32;
    status.sending_to.clear();
    status.visitor = "mac-c".into();
    set_status(&mut state, status.clone());
    let view = map(&state);
    assert!(find(&view.tiles, A1).pointer_here);
    let arrow = view.arrow.unwrap();
    assert_eq!((arrow.from_tile.as_str(), arrow.to_tile.as_str()), (C1, A1));

    // No tile: no mini map.
    tiles_of(&mut status).clear();
    set_status(&mut state, status);
    assert!(desk(&state).layout.is_none());
}

/// The tile context menu: Arrange… everywhere, and Stop Sharing with a
/// shared Mac, asking first since it stops both directions.
#[tokio::test]
async fn tile_context_menu_offers_arrange_and_stop_sharing() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    set_status(&mut state, arranged());
    let view = map(&state);
    let arrange = view.arrange.as_ref().unwrap();
    assert_eq!(arrange.id, ARRANGE);
    assert_eq!(arrange.label, t!(desk::ARRANGE));
    assert_eq!(arrange.presentation(), Presentation::RaiseMainWindow);
    assert!(arrange.enabled);
    assert_eq!(ids(&find(&view.tiles, A1).actions), [ARRANGE]);
    let b1 = find(&view.tiles, B1);
    assert_eq!(ids(&b1.actions), [ARRANGE, STOP_SHARING]);
    let stop = &b1.actions[1];
    assert_eq!(stop.label, t!(desk::STOP_SHARING, mac = "Mac-B"));
    let confirm = stop.confirm.as_ref().unwrap();
    assert_eq!(confirm.title, t!(desk::STOP_SHARING_TITLE, mac = "Mac-B"));
    assert!(!confirm.offer_dont_ask);

    fixtures::act(&mut state, &ctx, B1, STOP_SHARING);
    assert_eq!(state.desk.sent, [Op::SetRights(grant("mac-b", false))]);

    // A Mac not shared offers no Stop Sharing.
    let mut status = arranged();
    status.policy.as_mut().unwrap().grants[0].share = false;
    set_status(&mut state, status);
    assert_eq!(ids(&find(&map(&state).tiles, B1).actions), [ARRANGE]);

    // Clicking a tile opens the arrangement, over Settings › Shared Macs.
    state.screen = Screen::Agents;
    fixtures::act(&mut state, &ctx, C1, ARRANGE);
    assert!(state.desk.draft.is_some());
    assert_eq!(sheet(&state).key, DRAFT);
    assert_eq!(state.screen, Screen::Settings);
    let target = crate::render::view_model(&state)
        .settings_section
        .expect("Settings › Shared Macs asked for");
    assert_eq!(
        (target.section(), target.id),
        (app::SettingsSection::SharedMacs, 1)
    );
    // Arrange… on the mini map asks again: a new id, the same page.
    fixtures::act(&mut state, &ctx, LAYOUT, ARRANGE);
    let target = state.settings_section.unwrap();
    assert_eq!(
        (target.section(), target.id),
        (app::SettingsSection::SharedMacs, 2)
    );
}

/// A tile's Stop Sharing is written only while the map still offers it: a
/// confirmation left open after the Mac was removed or stopped sharing,
/// or one sent for this Mac's own tile, writes nothing.
#[tokio::test]
async fn stale_tile_stop_sharing_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    set_status(&mut state, arranged());
    assert_eq!(
        ids(&find(&map(&state).tiles, C1).actions),
        [ARRANGE, STOP_SHARING]
    );

    // Mac-C's entry goes while its confirmation is open.
    let mut removed = arranged();
    removed
        .policy
        .as_mut()
        .unwrap()
        .grants
        .retain(|g| g.device_id != "mac-c");
    set_status(&mut state, removed);
    assert!(map(&state).tiles.iter().all(|t| t.key != C1));
    fixtures::act(&mut state, &ctx, C1, STOP_SHARING);

    // Mac-B stops being shared; its tile stays and offers Arrange… only.
    let mut unshared = arranged();
    unshared.policy.as_mut().unwrap().grants[0].share = false;
    set_status(&mut state, unshared);
    fixtures::act(&mut state, &ctx, B1, STOP_SHARING);

    // This Mac's tile never offers it.
    fixtures::act(&mut state, &ctx, A1, STOP_SHARING);
    assert!(state.desk.sent.is_empty(), "{:?}", state.desk.sent);
}

/// The mini map shows this Mac and the Macs with an entry here; another
/// Mac on the layout is a wall for this Mac and is left out of it, while
/// the draft, which Apply sends whole, keeps it.
#[tokio::test]
async fn mini_map_leaves_out_macs_without_an_entry() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    let mut status = arranged();
    tiles_of(&mut status).push(tile(
        "mac-d",
        "D-1",
        "Mac-D Display",
        5992.0,
        0.0,
        1920.0,
        1080.0,
    ));
    set_status(&mut state, status);
    let view = map(&state);
    let keys: Vec<_> = view.tiles.iter().map(|t| t.key.as_str()).collect();
    assert_eq!(keys, [A1, B1, C1]);
    assert_eq!(view.extent, Some(r(0.0, 0.0, 5992.0, 1440.0)));
    for tile in view.tiles.iter().filter(|t| t.label_tile) {
        assert!(
            tile.places.iter().all(|p| p.of != "mac-d"),
            "no place beside a Mac without an entry"
        );
    }

    fixtures::act(&mut state, &ctx, LAYOUT, ARRANGE);
    let draft = sheet(&state);
    let drawn = find(&draft.tiles, "desk.tile.mac-d/D-1");
    assert_eq!(drawn.state(), TileState::Paused, "not shared from here");
    assert_eq!(draft.tiles.len(), 4);
}

#[tokio::test]
async fn arrange_needs_a_shared_mac() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    let mut status = arranged();
    for grant in &mut status.policy.as_mut().unwrap().grants {
        grant.share = false;
    }
    set_status(&mut state, status);
    let arrange = map(&state).arrange.unwrap();
    assert!(!arrange.enabled);
    assert_eq!(arrange.disabled_reason, t!(desk::ARRANGE_NEEDS_MAC));
    fixtures::act(&mut state, &ctx, LAYOUT, ARRANGE);
    fixtures::act(&mut state, &ctx, A1, ARRANGE);
    assert!(state.desk.draft.is_none());
    assert!(desk(&state).draft.is_none());
}

// ------------------------------------------------------------- the draft

#[tokio::test]
async fn arrange_opens_the_draft_from_the_layout() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    set_status(&mut state, arranged());
    fixtures::act(&mut state, &ctx, LAYOUT, ARRANGE);
    assert!(state.desk.sent.is_empty(), "opening writes nothing");

    let view = sheet(&state);
    assert_eq!(view.key, DRAFT);
    let layout = map(&state);
    for (drafted, mapped) in view.tiles.iter().zip(&layout.tiles) {
        assert_eq!(drafted.key, mapped.key);
        assert_eq!(drafted.rect, mapped.rect);
        assert_eq!(drafted.title, mapped.title);
        assert!(drafted.actions.is_empty(), "no context menu in the sheet");
        assert_eq!(drafted.a11y_value, mapped.a11y_value, "said the same");
    }
    assert_eq!(view.tiles.len(), 3);
    assert_eq!(view.extent, layout.extent);
    assert!(!view.modified && view.issues.is_empty() && view.guides.is_empty());
    assert!(view.selected.is_empty() && view.selected_detail.is_empty());
    assert_eq!(view.select_hint, t!(desk::SELECT_HINT));
    let apply = view.apply.as_ref().unwrap();
    assert_eq!(
        (apply.id.as_str(), apply.role()),
        (APPLY, ActionRole::Primary)
    );
    assert!(!apply.enabled, "nothing to apply");
    assert!(apply.disabled_reason.is_empty());
    assert!(!view.revert.as_ref().unwrap().enabled, "nothing to revert");
    let auto = view.auto_arrange.as_ref().unwrap();
    assert!(auto.id == AUTO_ARRANGE && auto.enabled);
    fixtures::act(&mut state, &ctx, DRAFT, APPLY);
    assert!(state.desk.sent.is_empty(), "an unchanged draft is not sent");
    let cancel = view.cancel.as_ref().unwrap();
    assert_eq!(
        (cancel.id.as_str(), cancel.label.clone()),
        (CANCEL, t!(menu::CANCEL))
    );
    assert!(view.apply_mine.is_none() && view.load_theirs.is_none());
    assert!(view.conflict.is_empty());
    let draft = state.desk.draft.as_ref().unwrap();
    assert_eq!(draft.base, Some(stamp(3, "mac-b")));
    let a1 = draft.tiles.iter().find(|t| t.uuid == "A-1").unwrap();
    assert!(a1.built_in && a1.local.is_some() && a1.name == "Built-in Retina Display");

    // Opening again keeps the draft as it is.
    move_to(&mut state, C1, 4072.0, 40.0);
    fixtures::act(&mut state, &ctx, B1, ARRANGE);
    assert_eq!(at(&sheet(&state), C1), (4072.0, 40.0));
    assert!(sheet(&state).modified);
    assert!(sheet(&state).revert.unwrap().enabled);
    assert!(sheet(&state).apply.unwrap().enabled);

    fixtures::act(&mut state, &ctx, DRAFT, CANCEL);
    assert!(state.desk.draft.is_none());
    assert!(desk(&state).draft.is_none());
    assert!(state.desk.sent.is_empty());
}

#[test]
fn drag_snap_uses_canvas_scale() {
    let mut state = drafting(arranged());
    // Mac-B's right edge is at 4072. At 1.0, 8 screen points are 8 desk
    // points: 7 away snaps, 9 away does not.
    drag_to(&mut state, C1, 4079.0, 0.0, 1.0, false);
    assert_eq!(at(&sheet(&state), C1), (4072.0, 0.0));
    drag_to(&mut state, C1, 4081.0, 0.0, 1.0, false);
    assert_eq!(at(&sheet(&state), C1), (4081.0, 0.0));
    // At 0.1 a screen point is 10 desk points: 78 away snaps, 88 does not.
    drag_to(&mut state, C1, 4150.0, 0.0, 0.1, false);
    assert_eq!(at(&sheet(&state), C1), (4072.0, 0.0));
    drag_to(&mut state, C1, 4160.0, 0.0, 0.1, false);
    assert_eq!(at(&sheet(&state), C1), (4160.0, 0.0));
    // Unsnapped, a drag lands on whole points; a missing scale is 1.0.
    drag_to(&mut state, C1, 4400.4, 300.6, 0.0, true);
    assert_eq!(at(&sheet(&state), C1), (4400.0, 301.0));
    // Nothing moves for an unknown tile or a position that is no number.
    drag_to(&mut state, "desk.tile.mac-c/X", 0.0, 0.0, 1.0, true);
    drag_to(&mut state, C1, f64::NAN, 0.0, 1.0, true);
    assert_eq!(at(&sheet(&state), C1), (4400.0, 301.0));
    assert_eq!(sheet(&state).selected, C1, "dragging selects");
}

#[test]
fn snap_guides_for_aligned_edges() {
    let mut state = drafting(arranged());
    drag_to(&mut state, C1, 4075.0, 3.0, 1.0, false);
    let view = sheet(&state);
    assert_eq!(at(&view, C1), (4072.0, 0.0));
    assert_eq!(
        view.guides,
        [
            // Its left edge on Mac-B's right edge.
            app::SnapGuide {
                vertical: true,
                at: 4072.0,
                from: 0.0,
                to: 1440.0,
            },
            // Its top edge on the line both other displays' tops are on.
            app::SnapGuide {
                vertical: false,
                at: 0.0,
                from: 0.0,
                to: 5992.0,
            },
        ]
    );
    // Its bottom edge snaps up to Mac-A's.
    drag_to(&mut state, C1, 4072.0, -95.0, 1.0, false);
    let view = sheet(&state);
    assert_eq!(at(&view, C1), (4072.0, -98.0));
    assert!(view.guides.iter().any(|g| !g.vertical && g.at == 982.0));
    // The release keeps the snapped place and drops the guides.
    drag_to(&mut state, C1, 4073.0, 2.0, 1.0, true);
    let view = sheet(&state);
    assert_eq!(at(&view, C1), (4072.0, 0.0));
    assert!(view.guides.is_empty());
    assert!(!view.modified, "back where it was");
}

#[test]
fn move_tile_sets_position_without_snapping() {
    let mut state = drafting(arranged());
    move_to(&mut state, C1, 4072.5, 3.0);
    let view = sheet(&state);
    assert_eq!(at(&view, C1), (4072.5, 3.0));
    assert!(view.guides.is_empty() && view.modified);
    assert_eq!(view.selected, C1);
    assert!(view.select_hint.is_empty(), "the inspector shows the tile");
    assert_eq!(
        view.selected_detail,
        t!(
            desk::SELECTED_DETAIL,
            display = "LG UltraFine",
            mac = "Mac-C",
            width = 1920,
            height = 1080
        )
    );
    assert_eq!((view.selected_x, view.selected_y), (4072.5, 3.0));
    // Half a point away, Mac-C touches no other Mac.
    assert_eq!(
        texts(&view),
        [(Tone::Failed, t!(desk::ISSUE_ISOLATED, mac = "Mac-C"))]
    );

    select(&mut state, B1.into());
    assert_eq!(sheet(&state).selected, B1);
    select(&mut state, "desk.tile.mac-b/X".into());
    assert_eq!(sheet(&state).selected, B1, "an unknown tile is ignored");
    select(&mut state, String::new());
    let view = sheet(&state);
    assert!(view.selected.is_empty() && view.selected_detail.is_empty());
    assert_eq!(view.select_hint, t!(desk::SELECT_HINT));
}

#[tokio::test]
async fn overlap_issue_blocks_apply() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = drafting(arranged());
    move_to(&mut state, C1, 4000.0, 0.0);
    let view = sheet(&state);
    assert_eq!(view.issues.len(), 1, "touching is judged once apart");
    let issue = &view.issues[0];
    assert_eq!(issue.tone(), Tone::Failed);
    assert_eq!(issue.text, t!(desk::ISSUE_OVERLAP));
    assert_eq!(issue.tile_keys, [B1, C1]);
    let apply = view.apply.unwrap();
    assert!(!apply.enabled);
    assert_eq!(apply.disabled_reason, t!(desk::APPLY_BLOCKED));
    fixtures::act(&mut state, &ctx, DRAFT, APPLY);
    assert!(state.desk.sent.is_empty());
}

#[test]
fn invalid_layout_blocks_apply() {
    let mut status = arranged();
    // A display with no width: musterd's own validation refuses it.
    let c1 = &mut tiles_of(&mut status)[2];
    c1.frame = Some(r(4072.0, 0.0, 0.0, 1080.0));
    c1.local = Some(r(0.0, 0.0, 0.0, 1080.0));
    let state = drafting(status);
    let view = sheet(&state);
    assert_eq!(
        view.issues,
        [app::DraftIssue {
            tile_keys: vec![C1.into()],
            tone: Tone::Failed as i32,
            text: t!(desk::ISSUE_INVALID),
        }]
    );
    assert!(!view.apply.unwrap().enabled);
}

#[test]
fn size_mismatch_blocks_apply() {
    let mut status = arranged();
    // Mac-C's display now reports a larger mode than the layout drew.
    tiles_of(&mut status)[2].local = Some(r(0.0, 0.0, 2560.0, 1440.0));
    let state = drafting(status);
    let view = sheet(&state);
    assert_eq!(
        texts(&view),
        [(
            Tone::Failed,
            t!(
                desk::ISSUE_SIZE,
                display = "LG UltraFine",
                width = 2560,
                height = 1440
            )
        )]
    );
    assert_eq!(view.issues[0].tile_keys, [C1]);
    assert!(!view.apply.unwrap().enabled);
}

/// A tile its Mac's inventory lacks is a display that is gone, but only
/// where this Mac holds that inventory.
#[test]
fn display_gone_blocks_apply_where_the_inventory_is_known() {
    let mut status = arranged();
    let tiles = tiles_of(&mut status);
    tiles.push(v1::DeskTile {
        local: None,
        ..tile("mac-b", "B-2", "", 1512.0, 1440.0, 1920.0, 1080.0)
    });
    // No inventory of Mac-C here: nothing is known to be gone.
    tiles[2].local = None;
    let state = drafting(status);
    let view = sheet(&state);
    assert_eq!(
        texts(&view),
        [(
            Tone::Failed,
            t!(
                desk::ISSUE_UNKNOWN,
                display = t!(monitors::UNNAMED_EXTERNAL, number = 2)
            )
        )]
    );
    assert_eq!(view.issues[0].tile_keys, [B2]);

    // This Mac always knows its own displays.
    let mut status = arranged();
    tiles_of(&mut status)[0].local = None;
    let state = drafting(status);
    assert_eq!(
        texts(&sheet(&state)),
        [(
            Tone::Failed,
            t!(desk::ISSUE_UNKNOWN, display = "Built-in Retina Display")
        )]
    );
}

#[test]
fn a_mac_touching_no_other_blocks_apply() {
    let mut state = drafting(arranged());
    move_to(&mut state, C1, 4072.0, 1440.0);
    let view = sheet(&state);
    assert_eq!(
        texts(&view),
        [(Tone::Failed, t!(desk::ISSUE_ISOLATED, mac = "Mac-C"))],
        "a corner is no way across, and an isolated Mac is named once"
    );
    assert_eq!(view.issues[0].tile_keys, [C1]);
    assert!(!view.apply.unwrap().enabled);

    // Every Mac touches another, but one display is cut off.
    let mut status = arranged();
    tiles_of(&mut status).push(tile("mac-b", "B-2", "", 1512.0, 1440.0, 1920.0, 1080.0));
    let mut state = drafting(status);
    assert!(sheet(&state).issues.is_empty());
    move_to(&mut state, B2, 1512.0, 3000.0);
    let view = sheet(&state);
    assert_eq!(
        texts(&view),
        [(
            Tone::Failed,
            t!(
                desk::ISSUE_UNREACHABLE,
                display = t!(monitors::UNNAMED_EXTERNAL, number = 2)
            )
        )]
    );
    assert_eq!(view.issues[0].tile_keys, [B2]);
    assert!(!view.apply.unwrap().enabled);
}

/// While a Mac touches no other Mac only that is named: the Macs that still
/// touch each other are not cut off, even when the Mac alone is this one.
#[test]
fn an_isolated_mac_is_the_only_reachability_issue() {
    let mut state = drafting(arranged());
    move_to(&mut state, A1, -2000.0, 0.0);
    let view = sheet(&state);
    assert_eq!(
        texts(&view),
        [(Tone::Failed, t!(desk::ISSUE_ISOLATED, mac = "Mac-A"))]
    );
    assert_eq!(view.issues[0].tile_keys, [A1]);
    assert!(!view.apply.unwrap().enabled);
}

/// A display is cut off from the largest group of displays, whichever Mac
/// it belongs to and wherever it is in the layout.
#[test]
fn unreachable_names_what_is_cut_off_from_the_largest_group() {
    // Mac-A's second display sits below Mac-B's: Mac-A still touches Mac-B
    // when its first display is dragged away, and that display is the one
    // the pointer cannot reach.
    let mut status = arranged();
    tiles_of(&mut status).push(tile(
        "mac-a",
        "A-2",
        "Pro Display XDR",
        1512.0,
        1440.0,
        1512.0,
        982.0,
    ));
    let mut state = drafting(status);
    assert!(sheet(&state).issues.is_empty());
    move_to(&mut state, A1, -2000.0, 0.0);
    let view = sheet(&state);
    assert_eq!(
        texts(&view),
        [(
            Tone::Failed,
            t!(desk::ISSUE_UNREACHABLE, display = "Built-in Retina Display")
        )]
    );
    assert_eq!(view.issues[0].tile_keys, [A1]);
    assert!(!view.apply.unwrap().enabled);

    // Two groups of two: the one holding this Mac's display is the desk.
    let mut status = arranged();
    tiles_of(&mut status).push(tile("mac-b", "B-2", "", 10000.0, 1080.0, 1920.0, 1080.0));
    let mut state = drafting(status);
    move_to(&mut state, C1, 10000.0, 0.0);
    let view = sheet(&state);
    assert_eq!(
        texts(&view),
        [
            (
                Tone::Failed,
                t!(desk::ISSUE_UNREACHABLE, display = "LG UltraFine")
            ),
            (
                Tone::Failed,
                t!(
                    desk::ISSUE_UNREACHABLE,
                    display = t!(monitors::UNNAMED_EXTERNAL, number = 2)
                )
            ),
        ]
    );
    let keys: Vec<_> = view.issues.iter().map(|i| i.tile_keys.clone()).collect();
    assert_eq!(keys, [[C1], [B2]]);
}

#[test]
fn offline_mac_warns_without_blocking() {
    let mut status = arranged();
    status.doc.as_mut().unwrap().offline = vec!["mac-c".into()];
    let mut state = drafting(status);
    move_to(&mut state, C1, 4072.0, 10.0);
    let view = sheet(&state);
    assert_eq!(
        texts(&view),
        [(Tone::Attention, t!(desk::ISSUE_OFFLINE, mac = "Mac-C"))]
    );
    assert_eq!(view.issues[0].tile_keys, [C1]);
    assert!(view.apply.unwrap().enabled);
    assert_eq!(find(&view.tiles, C1).state(), TileState::Offline);
}

#[test]
fn dragging_the_driven_mac_adds_a_nonblocking_pointer_line() {
    let mut status = arranged();
    status.mode = DeskMode::Sending as i32;
    status.sending_to = "mac-b".into();
    let mut state = drafting(status.clone());
    // Moving another Mac's display says nothing.
    move_to(&mut state, C1, 4072.0, 10.0);
    assert!(sheet(&state).issues.is_empty());
    move_to(&mut state, B1, 1512.0, 10.0);
    let view = sheet(&state);
    assert_eq!(
        texts(&view),
        [(Tone::Plain, t!(desk::ISSUE_POINTER, mac = "Mac-B"))]
    );
    assert_eq!(view.issues[0].tile_keys, [B1]);
    assert!(view.apply.unwrap().enabled);

    // A visitor's pointer is on this Mac.
    status.mode = DeskMode::Receiving as i32;
    status.sending_to.clear();
    status.visitor = "mac-c".into();
    let mut state = drafting(status);
    move_to(&mut state, C1, 4072.0, 10.0);
    let view = sheet(&state);
    assert_eq!(
        texts(&view),
        [(Tone::Plain, t!(desk::ISSUE_POINTER, mac = "Mac-A"))]
    );
    assert_eq!(view.issues[0].tile_keys, [C1]);
}

// ------------------------------------------------------------- apply

#[tokio::test]
async fn apply_sends_the_draft_with_its_base() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = drafting(arranged());
    move_to(&mut state, C1, 4072.0, 20.0);
    let view = sheet(&state);
    fixtures::act(&mut state, &ctx, DRAFT, APPLY);
    let sent = apply_op(&view, Some(stamp(3, "mac-b")), false);
    assert_eq!(state.desk.sent, [sent]);
    let Op::ApplyLayout(apply) = &state.desk.sent[0] else {
        unreachable!()
    };
    assert!(
        apply
            .tiles
            .iter()
            .all(|t| t.local.is_none() && t.name.is_empty())
    );
    // One Apply at a time.
    assert!(!sheet(&state).apply.unwrap().enabled);
    fixtures::act(&mut state, &ctx, DRAFT, APPLY);
    assert_eq!(state.desk.sent.len(), 1);

    // The watch brings this Mac's own layout before the answer: no
    // conflict.
    let mut published = arranged();
    published.doc.as_mut().unwrap().layout = Some(stamp(4, "mac-a"));
    tiles_of(&mut published)[2].frame = Some(r(4072.0, 20.0, 1920.0, 1080.0));
    set_status(&mut state, published.clone());
    assert!(sheet(&state).conflict.is_empty());

    let id = state.desk.draft.as_ref().unwrap().id;
    applied(&mut state, id, false, Ok(Box::new(published)));
    assert!(
        state.desk.draft.is_none(),
        "an accepted Apply closes the sheet"
    );
    assert_eq!(
        at_layout(&state, C1),
        (4072.0, 20.0),
        "the mini map shows the new layout"
    );
}

fn at_layout(state: &State, key: &str) -> (f64, f64) {
    let rect = find(&map(state).tiles, key).rect.unwrap();
    (rect.x, rect.y)
}

#[tokio::test]
async fn refused_apply_shows_the_notice_and_keeps_the_draft() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = drafting(arranged());
    move_to(&mut state, C1, 4072.0, 20.0);
    fixtures::act(&mut state, &ctx, DRAFT, APPLY);
    let id = state.desk.draft.as_ref().unwrap().id;
    let error = Error::Unavailable("Mac-C's displays aren't known yet".into());
    let shown = error.shown();
    applied(&mut state, id, false, Err(error));
    let view = desk(&state);
    assert_eq!(view.notice, t!(desk::WRITE_FAILED, error = shown));
    assert_eq!(view.notice_tone(), Tone::Failed);
    let draft = view.draft.unwrap();
    assert!(draft.modified && draft.apply.unwrap().enabled);
    assert!(draft.conflict.is_empty());

    // An answer for an earlier draft leaves a new one alone.
    fixtures::act(&mut state, &ctx, DRAFT, CANCEL);
    fixtures::act(&mut state, &ctx, LAYOUT, ARRANGE);
    applied(&mut state, id, false, Ok(Box::new(arranged())));
    assert!(state.desk.draft.is_some());
    assert!(desk(&state).notice.is_empty(), "the write succeeded");
}

#[tokio::test]
async fn conflict_offers_load_theirs_and_apply_mine() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = drafting(arranged());
    move_to(&mut state, C1, 4072.0, 20.0);
    fixtures::act(&mut state, &ctx, DRAFT, APPLY);
    let id = state.desk.draft.as_ref().unwrap().id;
    // musterd refused: Mac-C wrote a newer layout.
    let mut theirs = arranged();
    theirs.doc.as_mut().unwrap().layout = Some(stamp(4, "mac-c"));
    tiles_of(&mut theirs)[2].frame = Some(r(4072.0, 100.0, 1920.0, 1080.0));
    set_status(&mut state, theirs.clone());
    applied(
        &mut state,
        id,
        true,
        Err(Error::Rpc("the layout changed".into())),
    );
    let view = desk(&state);
    assert!(view.notice.is_empty(), "the conflict says it");
    let draft = view.draft.unwrap();
    let conflict = t!(desk::CONFLICT, mac = "Mac-C");
    assert_eq!(draft.conflict, conflict);
    let apply = draft.apply.as_ref().unwrap();
    assert!(!apply.enabled);
    assert_eq!(apply.disabled_reason, conflict);
    let mine = draft.apply_mine.as_ref().unwrap();
    assert!(mine.enabled);
    assert_eq!(mine.label, t!(desk::APPLY_MINE));
    assert_eq!(
        draft.load_theirs.as_ref().unwrap().label,
        t!(desk::LOAD_THEIRS)
    );
    assert_eq!(at(&draft, C1), (4072.0, 20.0), "the draft is kept");

    fixtures::act(&mut state, &ctx, DRAFT, APPLY);
    fixtures::act(&mut state, &ctx, DRAFT, APPLY_MINE);
    assert_eq!(
        state.desk.sent[1..],
        [apply_op(&draft, Some(stamp(3, "mac-b")), true)]
    );

    // Load Theirs drops the draft for the newer layout.
    let id = state.desk.draft.as_ref().unwrap().id;
    applied(&mut state, id, true, Err(Error::Rpc("again".into())));
    fixtures::act(&mut state, &ctx, DRAFT, LOAD_THEIRS);
    let draft = sheet(&state);
    assert!(draft.conflict.is_empty() && !draft.modified);
    assert!(draft.apply_mine.is_none() && draft.load_theirs.is_none());
    assert_eq!(at(&draft, C1), (4072.0, 100.0));
    assert_eq!(
        state.desk.draft.as_ref().unwrap().base,
        Some(stamp(4, "mac-c"))
    );
}

#[test]
fn newer_layout_conflicts_with_a_modified_draft_only() {
    let mut state = drafting(arranged());
    // Unmodified, the draft follows the newer layout silently.
    let mut theirs = arranged();
    theirs.doc.as_mut().unwrap().layout = Some(stamp(4, "mac-c"));
    tiles_of(&mut theirs)[2].frame = Some(r(4072.0, 100.0, 1920.0, 1080.0));
    select(&mut state, C1.into());
    set_status(&mut state, theirs.clone());
    let view = sheet(&state);
    assert!(view.conflict.is_empty() && !view.modified);
    assert_eq!(at(&view, C1), (4072.0, 100.0));
    assert_eq!(view.selected, C1, "the selection stays");
    assert_eq!(
        state.desk.draft.as_ref().unwrap().base,
        Some(stamp(4, "mac-c"))
    );

    // The same layout again changes nothing.
    move_to(&mut state, C1, 4072.0, 50.0);
    set_status(&mut state, theirs.clone());
    assert!(sheet(&state).conflict.is_empty());

    // Modified, a newer layout is a conflict naming its author.
    theirs.doc.as_mut().unwrap().layout = Some(stamp(5, "mac-b"));
    set_status(&mut state, theirs);
    let view = sheet(&state);
    assert_eq!(view.conflict, t!(desk::CONFLICT, mac = "Mac-B"));
    assert!(view.apply_mine.is_some() && view.load_theirs.is_some());
    assert_eq!(at(&view, C1), (4072.0, 50.0));
}

#[tokio::test]
async fn revert_returns_to_the_current_layout() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = drafting(arranged());
    move_to(&mut state, C1, 4072.0, 50.0);
    fixtures::act(&mut state, &ctx, DRAFT, REVERT);
    let view = sheet(&state);
    assert!(!view.modified);
    assert_eq!(at(&view, C1), (4072.0, 0.0));
    assert_eq!(view.selected, C1);
}

/// musterd re-arranges when a display goes away and publishes a layout
/// without it. A modified draft is then in conflict, and the display is gone
/// from it too, so Apply Mine is blocked here rather than refused by musterd
/// for misrepresenting Mac-B.
#[tokio::test]
async fn newer_layout_without_a_display_marks_it_gone_in_a_modified_draft() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut status = arranged();
    tiles_of(&mut status).push(tile("mac-b", "B-2", "", 1512.0, 1440.0, 1920.0, 1080.0));
    let mut state = drafting(status.clone());
    move_to(&mut state, C1, 4072.0, 20.0);
    let mut theirs = status.clone();
    theirs.doc.as_mut().unwrap().layout = Some(stamp(4, "mac-b"));
    tiles_of(&mut theirs).retain(|t| t.uuid != "B-2");
    set_status(&mut state, theirs.clone());
    let view = sheet(&state);
    assert_eq!(view.conflict, t!(desk::CONFLICT, mac = "Mac-B"));
    assert_eq!(
        texts(&view),
        [(
            Tone::Failed,
            t!(
                desk::ISSUE_UNKNOWN,
                display = t!(monitors::UNNAMED_EXTERNAL, number = 2)
            )
        )]
    );
    assert_eq!(view.issues[0].tile_keys, [B2]);
    let mine = view.apply_mine.unwrap();
    assert!(!mine.enabled);
    assert_eq!(mine.disabled_reason, t!(desk::APPLY_BLOCKED));
    fixtures::act(&mut state, &ctx, DRAFT, APPLY_MINE);
    assert!(state.desk.sent.is_empty());

    // Auto Arrange drops it, and it stays dropped as statuses arrive.
    fixtures::act(&mut state, &ctx, DRAFT, AUTO_ARRANGE);
    set_status(&mut state, theirs);
    let view = sheet(&state);
    assert!(view.tiles.iter().all(|t| t.key != B2));
    assert!(view.issues.is_empty(), "{:?}", texts(&view));
    assert!(view.apply_mine.unwrap().enabled);

    // A Mac this Mac holds no inventory of says nothing of what is gone.
    let mut status = arranged();
    tiles_of(&mut status)[2].local = None;
    let mut state = drafting(status.clone());
    move_to(&mut state, B1, 1512.0, 20.0);
    let mut theirs = status;
    theirs.doc.as_mut().unwrap().layout = Some(stamp(4, "mac-b"));
    tiles_of(&mut theirs).retain(|t| t.uuid != "C-1");
    set_status(&mut state, theirs);
    let view = sheet(&state);
    assert!(!view.conflict.is_empty());
    assert!(view.issues.is_empty(), "{:?}", texts(&view));
}

/// A display that arrives while the draft is modified joins it where
/// musterd's layout put it, so Apply Mine sends every display Mac-B has.
#[tokio::test]
async fn newer_layout_with_a_new_display_adds_it_to_a_modified_draft() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = drafting(arranged());
    move_to(&mut state, C1, 4072.0, 20.0);
    let mut theirs = arranged();
    theirs.doc.as_mut().unwrap().layout = Some(stamp(4, "mac-b"));
    tiles_of(&mut theirs).push(tile("mac-b", "B-2", "", 1512.0, 1440.0, 1920.0, 1080.0));
    set_status(&mut state, theirs.clone());
    let view = sheet(&state);
    assert_eq!(view.conflict, t!(desk::CONFLICT, mac = "Mac-B"));
    assert_eq!(
        find(&view.tiles, B2).rect,
        Some(r(1512.0, 1440.0, 1920.0, 1080.0))
    );
    assert_eq!(at(&view, C1), (4072.0, 20.0), "the draft keeps its edits");
    assert!(view.issues.is_empty(), "{:?}", texts(&view));
    // The same layout again adds nothing more.
    set_status(&mut state, theirs);
    let view = sheet(&state);
    assert_eq!(view.tiles.len(), 4);
    fixtures::act(&mut state, &ctx, DRAFT, APPLY_MINE);
    assert_eq!(
        state.desk.sent,
        [apply_op(&view, Some(stamp(3, "mac-b")), true)]
    );
}

/// A layout of this Mac's displays alone: the draft opens, with no other
/// Mac to touch or to be placed beside and no crossing to draw.
#[tokio::test]
async fn single_mac_draft() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut status = ready(&[("mac-b", true)]);
    // This Mac's input is on Mac-B, which has no display on the layout.
    status.mode = DeskMode::Sending as i32;
    status.sending_to = "mac-b".into();
    status.doc = Some(v1::DeskDocSummary {
        layout: Some(stamp(1, "mac-a")),
        tiles: vec![
            tile(
                "mac-a",
                "A-1",
                "Built-in Retina Display",
                0.0,
                0.0,
                1512.0,
                982.0,
            ),
            tile(
                "mac-a",
                "A-2",
                "Pro Display XDR",
                1512.0,
                0.0,
                3008.0,
                1692.0,
            ),
        ],
        ..Default::default()
    });
    let mut state = macs();
    set_status(&mut state, status);
    assert!(map(&state).arrow.is_none());
    fixtures::act(&mut state, &ctx, LAYOUT, ARRANGE);
    let view = sheet(&state);
    assert!(view.issues.is_empty(), "{:?}", texts(&view));
    assert!(view.tiles.iter().all(|t| t.places.is_empty()));
    assert!(find(&view.tiles, A2).label_tile && find(&view.tiles, A2).pointer_here);

    move_to(&mut state, A2, 1512.0, 100.0);
    let view = sheet(&state);
    assert!(view.issues.is_empty(), "{:?}", texts(&view));
    assert!(view.apply.as_ref().unwrap().enabled);
    fixtures::act(&mut state, &ctx, DRAFT, APPLY);
    assert_eq!(
        state.desk.sent,
        [apply_op(&view, Some(stamp(1, "mac-a")), false)]
    );
}

/// A layout with no tiles has nothing to arrange: Arrange… opens nothing,
/// a newer one closes an unmodified draft, and Load Theirs or Revert over a
/// modified one finds nothing to start again from and closes it.
#[tokio::test]
async fn a_layout_with_no_tiles_has_nothing_to_arrange() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut empty = arranged();
    tiles_of(&mut empty).clear();
    let mut state = macs();
    set_status(&mut state, empty.clone());
    assert!(!open(&mut state));
    fixtures::act(&mut state, &ctx, LAYOUT, ARRANGE);
    assert!(state.desk.draft.is_none() && desk(&state).draft.is_none());

    empty.doc.as_mut().unwrap().layout = Some(stamp(4, "mac-b"));
    let mut state = drafting(arranged());
    set_status(&mut state, empty.clone());
    assert!(state.desk.draft.is_none(), "an unmodified draft closes");

    for id in [LOAD_THEIRS, REVERT] {
        let mut state = drafting(arranged());
        move_to(&mut state, C1, 4072.0, 20.0);
        set_status(&mut state, empty.clone());
        let view = sheet(&state);
        assert_eq!(view.conflict, t!(desk::CONFLICT, mac = "Mac-B"));
        // This Mac's own display is no longer on the layout.
        assert!(texts(&view).contains(&(
            Tone::Failed,
            t!(desk::ISSUE_UNKNOWN, display = "Built-in Retina Display")
        )));
        fixtures::act(&mut state, &ctx, DRAFT, id);
        assert!(state.desk.draft.is_none(), "{id}");
    }

    // While musterd restarts, or runs no sharing service, there is no
    // layout yet: Revert and Load Theirs wait, and so does the draft.
    let mut state = drafting(arranged());
    move_to(&mut state, C1, 4072.0, 20.0);
    state.desk.status = None;
    fixtures::act(&mut state, &ctx, DRAFT, REVERT);
    let mut off = arranged();
    off.mode = DeskMode::Off as i32;
    off.doc = None;
    set_status(&mut state, off);
    fixtures::act(&mut state, &ctx, DRAFT, LOAD_THEIRS);
    fixtures::act(&mut state, &ctx, DRAFT, REVERT);
    let draft = state.desk.draft.as_ref().unwrap();
    assert!(draft.modified() && !draft.conflict);
    assert_eq!(draft.base, Some(stamp(3, "mac-b")));
    assert!(draft.tiles.iter().all(|tile| tile.local.is_some()));
    assert!(sheet(&state).issues.is_empty());
}

/// While an Apply is out the draft is what was sent: drags, moves, Auto
/// Arrange, Revert and placement wait for musterd's answer.
#[tokio::test]
async fn edits_wait_for_the_apply_answer() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = drafting(arranged());
    move_to(&mut state, C1, 4072.0, 20.0);
    fixtures::act(&mut state, &ctx, DRAFT, APPLY);
    let view = sheet(&state);
    assert!(!view.apply.unwrap().enabled);
    assert!(!view.revert.unwrap().enabled);
    assert!(!view.auto_arrange.unwrap().enabled);
    assert!(find(&view.tiles, B1).places.iter().all(|p| !p.enabled));

    move_to(&mut state, C1, 4072.0, 40.0);
    drag_to(&mut state, C1, 4072.0, 60.0, 1.0, true);
    fixtures::act(&mut state, &ctx, DRAFT, AUTO_ARRANGE);
    fixtures::act(&mut state, &ctx, DRAFT, REVERT);
    let place = v1::DeskPlace {
        device_id: "mac-c".into(),
        side: DeskSide::Left as i32,
        of: "mac-a".into(),
    };
    intent_desk(&mut state, &ctx, I::Place(place));
    assert_eq!(at(&sheet(&state), C1), (4072.0, 20.0));
    assert_eq!(state.desk.sent.len(), 1, "only the Apply");
    // Selecting changes nothing that was sent.
    select(&mut state, B1.into());
    assert_eq!(sheet(&state).selected, B1);

    // Refused: the draft is the person's again.
    let id = state.desk.draft.as_ref().unwrap().id;
    applied(
        &mut state,
        id,
        false,
        Err(Error::Unavailable("busy".into())),
    );
    move_to(&mut state, C1, 4072.0, 40.0);
    let view = sheet(&state);
    assert_eq!(at(&view, C1), (4072.0, 40.0));
    assert!(view.revert.unwrap().enabled && view.auto_arrange.unwrap().enabled);
}

/// The next `Msg::DeskApplied` from the reducer's loop.
async fn applied_answer(rx: &mut tokio::sync::mpsc::UnboundedReceiver<crate::Loop>) -> Msg {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let next = tokio::time::timeout_at(deadline, rx.recv())
            .await
            .expect("the Apply's answer arrives")
            .expect("the loop stays open");
        if let crate::Loop::Msg(msg) = next
            && matches!(*msg, Msg::DeskApplied { .. })
        {
            return *msg;
        }
    }
}

/// The Apply's answer comes back through the reducer's loop as
/// `Msg::DeskApplied`. The in-process musterd runs no sharing service and
/// refuses, not as a conflict: the notice says why and the draft stays. A
/// conflict and an acceptance take the same route.
#[tokio::test]
async fn apply_answer_arrives_as_desk_applied() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, mut rx) = fixtures::context_and_loop(dir.path()).await;
    let mut state = drafting(arranged());
    move_to(&mut state, C1, 4072.0, 20.0);
    fixtures::act(&mut state, &ctx, DRAFT, APPLY);
    let id = state.desk.draft.as_ref().unwrap().id;
    let msg = applied_answer(&mut rx).await;
    let Msg::DeskApplied {
        draft,
        conflict,
        result,
    } = &msg
    else {
        unreachable!()
    };
    assert_eq!(*draft, id);
    assert!(!conflict);
    let shown = result.as_ref().unwrap_err().shown();
    crate::update::msg(&mut state, &ctx, msg);
    let view = desk(&state);
    assert_eq!(view.notice, t!(desk::WRITE_FAILED, error = shown));
    let draft = view.draft.unwrap();
    assert!(draft.modified && draft.conflict.is_empty());
    assert!(draft.apply.unwrap().enabled);

    // Refused because Mac-C's newer layout arrived while it was out.
    fixtures::act(&mut state, &ctx, DRAFT, APPLY);
    let mut theirs = arranged();
    theirs.doc.as_mut().unwrap().layout = Some(stamp(4, "mac-c"));
    set_status(&mut state, theirs.clone());
    assert!(sheet(&state).conflict.is_empty(), "not while it is out");
    crate::update::msg(
        &mut state,
        &ctx,
        Msg::DeskApplied {
            draft: id,
            conflict: true,
            result: Err(Error::Rpc("the layout changed".into())),
        },
    );
    assert_eq!(sheet(&state).conflict, t!(desk::CONFLICT, mac = "Mac-C"));

    // Accepted: the sheet closes.
    fixtures::act(&mut state, &ctx, DRAFT, APPLY_MINE);
    crate::update::msg(
        &mut state,
        &ctx,
        Msg::DeskApplied {
            draft: id,
            conflict: false,
            result: Ok(Box::new(theirs)),
        },
    );
    assert!(state.desk.draft.is_none());
}

/// Only musterd's Conflict code reads as a conflict.
#[test]
fn only_the_conflict_code_is_a_conflict() {
    let remote = |code| muster_rpc::Error::Remote {
        code,
        message: "refused".into(),
        text: None,
    };
    assert!(refused_as_stale(&remote(v1::error::Code::Conflict)));
    for code in [v1::error::Code::Invalid, v1::error::Code::Unavailable] {
        assert!(!refused_as_stale(&remote(code)), "{code:?}");
    }
    assert!(!refused_as_stale(&muster_rpc::Error::Closed));
}

/// Auto Arrange previews the daemon's arranger over the same Macs, starting
/// from the draft: it clears the overlap, takes the new size and drops the
/// display that is gone.
#[test]
fn auto_arrange_matches_the_arranger() {
    let mut status = arranged();
    let tiles = tiles_of(&mut status);
    tiles[2].local = Some(r(0.0, 0.0, 2560.0, 1440.0));
    tiles.push(v1::DeskTile {
        local: None,
        ..tile("mac-b", "B-2", "", 1512.0, 1440.0, 1920.0, 1080.0)
    });
    let mut state = drafting(status.clone());
    move_to(&mut state, C1, 4000.0, 0.0);
    assert!(!sheet(&state).issues.is_empty());

    let draft_tiles = state.desk.draft.as_ref().unwrap().tiles.clone();
    let as_panel = |t: &v1::DeskTile| {
        let local = rect(t.local.as_ref());
        panel(t, local, frame(t))
    };
    let known: Vec<Panel> = draft_tiles
        .iter()
        .filter(|t| t.local.is_some())
        .map(as_panel)
        .collect();
    let peers: Vec<Peer> = ["mac-a", "mac-b", "mac-c"]
        .into_iter()
        .map(|mac| Peer {
            device: device_key(mac),
            panels: known
                .iter()
                .filter(|p| p.device == device_key(mac))
                .cloned()
                .collect(),
        })
        .collect();
    let expected = arrange::arrange(&peers, &[known.as_slice()]);
    assert_eq!(expected.panels.len(), 3);

    fixtures_free_action(&mut state, AUTO_ARRANGE);
    let view = sheet(&state);
    assert_eq!(view.tiles.len(), 3, "the display that is gone is dropped");
    for tile in draft_tiles.iter().filter(|t| t.local.is_some()) {
        let id = format!("{}:{}", tile.device_id, tile.uuid);
        let placed = expected.panels.iter().find(|p| p.id == id).unwrap();
        let drawn = find(&view.tiles, &tile_key(tile));
        assert_eq!(drawn.rect, Some(desk_rect(&placed.frame)), "{id}");
    }
    assert!(view.issues.is_empty(), "{:?}", texts(&view));
    assert!(view.modified && view.apply.unwrap().enabled);
    // Arranging an arrangement again leaves it as it is.
    fixtures_free_action(&mut state, AUTO_ARRANGE);
    assert_eq!(sheet(&state).tiles, view.tiles);
}

/// The draft's buttons that write nothing need no context.
fn fixtures_free_action(state: &mut State, id: &str) {
    match id {
        AUTO_ARRANGE => auto_arrange(state),
        other => panic!("{other} needs a context"),
    }
}

// ------------------------------------------------------------- placement

#[tokio::test]
async fn place_options_cover_every_side_and_mac() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = macs();
    set_status(&mut state, arranged());
    let view = map(&state);
    let b1 = find(&view.tiles, B1);
    let options: Vec<_> = b1
        .places
        .iter()
        .map(|p| (p.side(), p.of.as_str(), p.label.clone(), p.enabled))
        .collect();
    let mut expected = Vec::new();
    for (of, mac) in [("mac-a", "Mac-A"), ("mac-c", "Mac-C")] {
        expected.extend([
            (DeskSide::Right, of, t!(desk::PLACE_RIGHT, mac = mac), true),
            (DeskSide::Left, of, t!(desk::PLACE_LEFT, mac = mac), true),
            (DeskSide::Above, of, t!(desk::PLACE_ABOVE, mac = mac), true),
            (DeskSide::Below, of, t!(desk::PLACE_BELOW, mac = mac), true),
        ]);
    }
    assert_eq!(options, expected);
    assert_eq!(find(&view.tiles, A1).places.len(), 8, "this Mac too");

    let place = v1::DeskPlace {
        device_id: "mac-c".into(),
        side: DeskSide::Left as i32,
        of: "mac-a".into(),
    };
    intent_desk(&mut state, &ctx, I::Place(place.clone()));
    assert_eq!(state.desk.sent, [Op::Place(place.clone())]);

    // In the draft, placement waits while it is modified, and the mini map
    // holds it back too.
    fixtures::act(&mut state, &ctx, LAYOUT, ARRANGE);
    assert!(
        find(&sheet(&state).tiles, B1)
            .places
            .iter()
            .all(|p| p.enabled)
    );
    move_to(&mut state, C1, 4072.0, 50.0);
    for tiles in [sheet(&state).tiles, map(&state).tiles] {
        for option in &find(&tiles, B1).places {
            assert!(!option.enabled);
            assert_eq!(option.disabled_reason, t!(desk::PLACE_MODIFIED));
        }
    }
    intent_desk(&mut state, &ctx, I::Place(place.clone()));
    assert_eq!(state.desk.sent.len(), 1, "not sent over a modified draft");

    fixtures::act(&mut state, &ctx, DRAFT, REVERT);
    intent_desk(&mut state, &ctx, I::Place(place.clone()));
    assert_eq!(state.desk.sent[1..], [Op::Place(place)]);
}

#[test]
fn a11y_position_names_the_neighbour() {
    let mut status = arranged();
    tiles_of(&mut status).push(tile("mac-b", "B-2", "", 1512.0, 1440.0, 1920.0, 1080.0));
    let mut state = macs();
    set_status(&mut state, status);
    let view = map(&state);
    let sentence = |key: &str| find(&view.tiles, key).a11y_position.clone();
    assert_eq!(
        sentence(A1),
        t!(
            desk::A11Y_LEFT_OF,
            display = "Built-in Retina Display",
            other = "Mac-B"
        )
    );
    // Mac-C shares more edge with it than Mac-A does.
    assert_eq!(
        sentence(B1),
        t!(
            desk::A11Y_LEFT_OF,
            display = "Studio Display",
            other = "Mac-C"
        )
    );
    assert_eq!(
        sentence(C1),
        t!(
            desk::A11Y_RIGHT_OF,
            display = "LG UltraFine",
            other = "Mac-B"
        )
    );
    // Only its own Mac's display touches it.
    assert_eq!(
        sentence(B2),
        t!(
            desk::A11Y_BELOW,
            display = t!(monitors::UNNAMED_EXTERNAL, number = 2),
            other = "Studio Display"
        )
    );

    assert!(open(&mut state));
    move_to(&mut state, C1, 1512.0, -1080.0);
    let view = sheet(&state);
    assert_eq!(
        find(&view.tiles, C1).a11y_position,
        t!(desk::A11Y_ABOVE, display = "LG UltraFine", other = "Mac-B")
    );
    move_to(&mut state, C1, 9000.0, 0.0);
    assert_eq!(
        find(&sheet(&state).tiles, C1).a11y_position,
        t!(desk::A11Y_ALONE, display = "LG UltraFine")
    );
}

#[test]
fn unnamed_built_in_display_reads_built_in() {
    let mut status = arranged();
    tiles_of(&mut status)[0].name.clear();
    let mut state = macs();
    set_status(&mut state, status);
    assert_eq!(
        find(&map(&state).tiles, A1).title,
        t!(monitors::UNNAMED_BUILT_IN)
    );
}

// ------------------------------------------------------------- lifetime

#[tokio::test]
async fn draft_survives_background_and_ends_with_cancel_all() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = drafting(arranged());
    move_to(&mut state, C1, 4072.0, 50.0);
    crate::update::lifecycle(&mut state, &ctx, app::Lifecycle::Background);
    assert_eq!(at(&sheet(&state), C1), (4072.0, 50.0));
    state.cancel_all();
    assert!(state.desk.draft.is_none());
}

/// While musterd restarts the view claims nothing, and the draft comes back
/// with the next status.
#[test]
fn draft_waits_through_a_daemon_restart() {
    let mut state = drafting(arranged());
    move_to(&mut state, C1, 4072.0, 50.0);
    state.desk.status = None;
    assert!(desk(&state).draft.is_none());
    set_status(&mut state, arranged());
    let view = sheet(&state);
    assert!(view.modified);
    assert_eq!(at(&view, C1), (4072.0, 50.0));
}
