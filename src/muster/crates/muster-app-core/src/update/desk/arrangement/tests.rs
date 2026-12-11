//! The mini map (ADR 0436 §10, ADR 0451), on Mac-A with Mac-B and Mac-C
//! shared. Mac-A's built-in display is left of Mac-B's Studio Display, and
//! Mac-C's LG UltraFine is right of that.

use super::*;
use crate::update::desk::tests::{desk, ids, intent_desk, macs, ready};
use crate::update::menu_bar::tests as fixtures;
use muster_proto::app::desk_intent::Op as I;

// ------------------------------------------------------------- fixtures

const A1: &str = "desk.tile.mac-a/A-1";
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

fn map(state: &State) -> app::DeskLayoutView {
    desk(state)
        .layout
        .expect("a layout with tiles has a mini map")
}

fn find<'a>(tiles: &'a [app::DeskTileView], key: &str) -> &'a app::DeskTileView {
    tiles
        .iter()
        .find(|t| t.key == key)
        .unwrap_or_else(|| panic!("no tile {key}"))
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
    assert_eq!(a1.mac_label, "Mac-A");
    assert_eq!(a1.color_slot, 1);
    assert_eq!(a1.rect, Some(r(0.0, 0.0, 1512.0, 982.0)));
    let b1 = find(&view.tiles, B1);
    assert!(!b1.this_mac && b1.label_tile && !b1.pointer_here);
    assert_eq!((b1.mac_label.as_str(), b1.color_slot), ("Mac-B", 2));
    // The smaller display carries no label; an unnamed one is numbered.
    let b2 = find(&view.tiles, B2);
    assert!(!b2.label_tile && b2.mac_label.is_empty() && b2.places.is_empty());
    assert_eq!(b2.title, t!(desk::DISPLAY_NUMBERED, number = 2));
    for tile in &view.tiles {
        assert_eq!(tile.state(), TileState::Online, "{}", tile.key);
    }

    // Offline Macs are hatched; Macs not shared, or not sharing, dashed.
    status.doc.as_mut().unwrap().offline = vec!["mac-c".into()];
    status.policy.as_mut().unwrap().grants[0].share = false;
    set_status(&mut state, status.clone());
    let view = map(&state);
    assert_eq!(find(&view.tiles, C1).state(), TileState::Offline);
    assert_eq!(find(&view.tiles, B1).state(), TileState::Paused);
    assert_eq!(find(&view.tiles, A1).state(), TileState::Online);
    status.doc.as_mut().unwrap().offline.clear();
    status.policy.as_mut().unwrap().grants[0].share = true;
    status.peers[1].reasons = vec![DeskReason::Paused as i32];
    status.policy.as_mut().unwrap().enabled = false;
    set_status(&mut state, status.clone());
    let view = map(&state);
    assert_eq!(find(&view.tiles, C1).state(), TileState::Paused);
    assert_eq!(find(&view.tiles, A1).state(), TileState::Paused);
    assert_eq!(find(&view.tiles, B1).state(), TileState::Online);
    status.peers[1].reasons.clear();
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
}

#[test]
fn arrange_needs_a_shared_mac() {
    let mut state = macs();
    let mut status = arranged();
    for grant in &mut status.policy.as_mut().unwrap().grants {
        grant.share = false;
    }
    set_status(&mut state, status);
    let arrange = map(&state).arrange.unwrap();
    assert!(!arrange.enabled);
    assert_eq!(arrange.disabled_reason, t!(desk::ARRANGE_NEEDS_MAC));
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
    assert_eq!(state.desk.sent, [Op::Place(place)]);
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
            display = t!(desk::DISPLAY_NUMBERED, number = 2),
            other = "Studio Display"
        )
    );

    // Moved above Mac-B, then away from every display.
    let mut status = arranged();
    tiles_of(&mut status)[2].frame = Some(r(1512.0, -1080.0, 1920.0, 1080.0));
    set_status(&mut state, status.clone());
    assert_eq!(
        find(&map(&state).tiles, C1).a11y_position,
        t!(desk::A11Y_ABOVE, display = "LG UltraFine", other = "Mac-B")
    );
    tiles_of(&mut status)[2].frame = Some(r(9000.0, 0.0, 1920.0, 1080.0));
    set_status(&mut state, status);
    assert_eq!(
        find(&map(&state).tiles, C1).a11y_position,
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
        t!(desk::DISPLAY_BUILT_IN)
    );
}
