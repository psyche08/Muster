// `framing_fragmentation_coalescing_bounds` ports Flowbar
// `framingHandlesFragmentationCoalescingAndBounds`, and `doc_bounds` the
// geometry half of `invalidAndOverlappingGeometryIsRejected`, from
// `Tests/FlowbarTests/UniversalControlTests.swift`, MIT License, Copyright
// (c) 2026 Sheng. The full MIT notice is in docs/third-party/flowbar-MIT.txt.

use super::*;
use crate::admission::EndCause;
use crate::doc::{LAMPORT_CEILING, MAX_DEVICES};
use crate::geometry::GeometryError;
use proto::event::Body;

// Mac-A and Mac-B.
const A: DeviceId = DeviceId([1; 32]);
const B: DeviceId = DeviceId([2; 32]);
const EPOCH: Epoch = Epoch([7; 16]);

fn frame(f: F) -> proto::Frame {
    proto::Frame { f: Some(f) }
}

fn hello(role: StreamRole) -> proto::Frame {
    frame(F::Hello(hello_to_wire(&Hello {
        version: VERSION,
        role,
        link_nonce: 0x5eed,
        inventory_rev: 4,
        layout: Stamp {
            lamport: 3,
            author: A,
        },
        run: Stamp {
            lamport: 2,
            author: B,
        },
        features: Features::LOCK.with(Features::CLIP),
    })))
}

fn heartbeat(seq: u64) -> proto::Frame {
    frame(F::Heartbeat(proto::Heartbeat {
        seq,
        ..Default::default()
    }))
}

/// Every frame `reader` has complete, or the first error.
fn read_all(reader: &mut Reader) -> Result<Vec<Incoming>, WireError> {
    let mut out = Vec::new();
    while let Some(incoming) = reader.read()? {
        out.push(incoming);
    }
    Ok(out)
}

/// Appends a length-delimited protobuf field.
fn field(number: u64, bytes: &[u8], out: &mut Vec<u8>) {
    put_varint((number << 3) | 2, out);
    put_varint(bytes.len() as u64, out);
    out.extend_from_slice(bytes);
}

fn put_varint(mut value: u64, out: &mut Vec<u8>) {
    while value >= 0x80 {
        out.push((value as u8) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn rect(x: f64, width: f64) -> Rect {
    Rect::new(x, 0.0, width, 100.0)
}

fn tile(device: DeviceId, uuid: &str, x: f64) -> Tile {
    Tile {
        device,
        uuid: uuid.to_owned(),
        frame: rect(x, 100.0),
    }
}

fn doc() -> DeskDoc {
    DeskDoc {
        layout: Stamp {
            lamport: 3,
            author: A,
        },
        tiles: vec![tile(A, "a1", 0.0), tile(B, "b1", 100.0)],
        applied: vec![AppliedTile {
            device: B,
            uuid: "b1".to_owned(),
            frame: rect(100.0, 100.0),
            local: Rect::new(0.0, 0.0, 100.0, 100.0),
        }],
        run: Run {
            stamp: Stamp {
                lamport: 2,
                author: B,
            },
            active: false,
            epoch: EPOCH,
            reason: RunReason::Chord,
        },
    }
}

/// Flowbar `framingHandlesFragmentationCoalescingAndBounds`: two frames
/// coalesced into one read and split after two bytes come out whole, an
/// over-limit length fails the stream, and the sender refuses a frame over
/// the limit. Adapted: a zero length is an empty frame, which the reader
/// ignores (§4.2), not an error.
#[test]
fn framing_fragmentation_coalescing_bounds() {
    let (one, two) = (b"hello".to_vec(), b"world".to_vec());
    let mut bytes = frame_bytes(&one, MAX_CONTROL_FRAME).unwrap();
    bytes.extend(frame_bytes(&two, MAX_CONTROL_FRAME).unwrap());
    let mut f = Framer::new(MAX_CONTROL_FRAME);
    assert!(f.feed(&bytes[..2]).unwrap().is_empty());
    assert_eq!(f.feed(&bytes[2..]).unwrap(), [one.clone(), two.clone()]);
    assert_eq!(f.buffered(), 0);
    assert_eq!(
        f.feed(&[255, 255, 255, 255]),
        Err(WireError::TooLarge {
            len: u32::MAX as usize,
            limit: MAX_CONTROL_FRAME,
        })
    );
    assert!(f.failed());
    assert_eq!(f.feed(&bytes), Err(WireError::Closed));

    let mut zero = Framer::new(MAX_CONTROL_FRAME);
    assert_eq!(zero.feed(&[0, 0, 0, 0]).unwrap(), [Vec::<u8>::new()]);
    assert_eq!(decode(&[]), Ok(None));
    assert_eq!(
        frame_bytes(&[], MAX_CONTROL_FRAME),
        Err(WireError::EmptyFrame)
    );
    assert!(matches!(
        frame_bytes(&[1; 65_537], MAX_CONTROL_FRAME),
        Err(WireError::TooLarge { len: 65_537, .. })
    ));

    // Byte by byte, and a frame exactly at the limit.
    let mut f = Framer::new(MAX_CONTROL_FRAME);
    let mut out = Vec::new();
    for byte in &bytes {
        out.extend(f.feed(&[*byte]).unwrap());
    }
    assert_eq!(out, [one, two]);
    let full = vec![9; MAX_CONTROL_FRAME];
    assert_eq!(
        f.feed(&frame_bytes(&full, MAX_CONTROL_FRAME).unwrap())
            .unwrap(),
        [full]
    );

    // A partial frame holds at most its own bytes: a header promising the
    // limit buffers nothing it was not sent.
    let mut f = Framer::new(MAX_CONTROL_FRAME);
    let mut header = (MAX_CONTROL_FRAME as u32).to_be_bytes().to_vec();
    header.extend([0; 10]);
    assert!(f.feed(&header).unwrap().is_empty());
    assert_eq!(f.buffered(), 14);

    // The sender's limits follow the stream.
    let batch = frame(F::Input(proto::InputBatch {
        epoch: EPOCH.0.to_vec(),
        generation: 1,
        events: (0..5000)
            .map(|i| proto::Event {
                sequence: i,
                t_source: i,
                body: Some(Body::Held(proto::Held {})),
            })
            .collect(),
    }));
    assert!(matches!(
        encode(&batch, StreamRole::Input),
        Err(WireError::TooLarge {
            limit: MAX_INPUT_FRAME,
            ..
        })
    ));
    let chunk = |len| {
        frame(F::ClipChunk(proto::ClipChunk {
            offset: 0,
            data: vec![0; len],
            last: true,
        }))
    };
    assert!(encode(&chunk(MAX_CLIP_CHUNK), StreamRole::Clip).is_ok());
    assert!(matches!(
        encode(&chunk(MAX_CLIP_CHUNK + 64), StreamRole::Clip),
        Err(WireError::TooLarge { .. })
    ));
    assert_eq!(
        encode(&proto::Frame { f: None }, StreamRole::Control),
        Err(WireError::EmptyFrame)
    );
}

/// §4.2: a stream starts with its `Hello`, whose role sets the frames it
/// carries and their limit.
#[test]
fn streams_carry_their_role() {
    let mut reader = Reader::new();
    let mut errors = ProtocolErrors::default();
    reader
        .push(&encode(&hello(StreamRole::Input), StreamRole::Input).unwrap())
        .unwrap();
    let Some(Incoming::Hello(h)) = reader.read().unwrap() else {
        panic!("no hello");
    };
    assert_eq!(
        (h.role, h.link_nonce, h.inventory_rev),
        (StreamRole::Input, 0x5eed, 4)
    );
    assert_eq!(
        h.layout,
        Stamp {
            lamport: 3,
            author: A
        }
    );
    assert!(h.features.has(Features::LOCK) && h.features.has(Features::CLIP));
    assert!(!h.features.has(Features::MOTION_DATAGRAM));
    assert_eq!(reader.role(), Some(StreamRole::Input));

    // Control frames and a second Hello are on the wrong stream; the
    // stream goes on.
    for wrong in [heartbeat(1), hello(StreamRole::Input)] {
        reader
            .push(&frame_bytes(&wrong.encode_to_vec(), MAX_CONTROL_FRAME).unwrap())
            .unwrap();
        let error = reader.read().unwrap_err();
        assert_eq!(error, WireError::WrongStream);
        assert!(!errors.record(&error));
        assert!(!reader.closed());
    }
    assert_eq!(
        encode(&heartbeat(1), StreamRole::Input),
        Err(WireError::WrongStream)
    );

    // The batch itself.
    let events = [DeskEvent {
        epoch: EPOCH,
        generation: 3,
        sequence: 1,
        t_source: SourceTime(5),
        body: DeskBody::Held,
    }];
    let batch = frame(F::Input(batch_to_wire(EPOCH, 3, &events).unwrap()));
    reader
        .push(&encode(&batch, StreamRole::Input).unwrap())
        .unwrap();
    let Some(Incoming::Input(got)) = reader.read().unwrap() else {
        panic!("no batch");
    };
    assert_eq!((got.epoch, got.generation), (EPOCH, 3));
    assert!(matches!(&got.events[..], [Ok((e, _))] if *e == events[0]));

    // Over the input limit: the stream cannot go on.
    reader
        .push(&((MAX_INPUT_FRAME + 1) as u32).to_be_bytes())
        .unwrap();
    let error = reader.read().unwrap_err();
    assert!(matches!(
        error,
        WireError::TooLarge {
            limit: MAX_INPUT_FRAME,
            ..
        }
    ));
    assert!(error.is_protocol_error());
    assert!(reader.closed());
    assert_eq!(reader.read(), Err(WireError::Closed));
    assert!(!WireError::Closed.is_protocol_error());

    // Input and clip frames never travel on control.
    assert_eq!(
        encode(&batch, StreamRole::Control),
        Err(WireError::WrongStream)
    );
    let clip = frame(F::ClipHeader(proto::ClipHeader::default()));
    assert_eq!(
        encode(&clip, StreamRole::Control),
        Err(WireError::WrongStream)
    );
    assert!(encode(&clip, StreamRole::Clip).is_ok());
    assert_eq!(
        encode(&heartbeat(1), StreamRole::Clip),
        Err(WireError::WrongStream)
    );

    // A stream that does not start with a Hello is closed.
    let mut reader = Reader::new();
    reader
        .push(&encode(&heartbeat(1), StreamRole::Control).unwrap())
        .unwrap();
    assert_eq!(reader.read(), Err(WireError::NoHello));
    assert!(reader.closed());

    // A Hello with a stamp out of bounds is a protocol error.
    let mut bad = hello(StreamRole::Control);
    if let Some(F::Hello(h)) = &mut bad.f {
        h.layout.as_mut().unwrap().author.pop();
    }
    let mut reader = Reader::new();
    reader
        .push(&encode(&bad, StreamRole::Control).unwrap())
        .unwrap();
    assert_eq!(
        reader.read(),
        Err(WireError::Stamp(StampError::AuthorLength(31)))
    );

    // Eight protocol errors close the link.
    let mut errors = ProtocolErrors::default();
    for n in 1..=MAX_PROTOCOL_ERRORS {
        assert_eq!(
            errors.record(&WireError::Malformed),
            n == MAX_PROTOCOL_ERRORS
        );
    }
    assert_eq!(errors.count(), MAX_PROTOCOL_ERRORS);
}

/// §4.2: a frame of a variant this version does not know, or of none, is
/// ignored and reported once per stream, never a protocol error; unknown
/// event kinds, reason codes and features are ignored too.
#[test]
fn unknown_frame_variant_ignored() {
    let mut reader = Reader::new();
    let mut bytes = encode(&hello(StreamRole::Control), StreamRole::Control).unwrap();
    // Field 17, a newer frame as a message; field 18 as a varint.
    let mut newer = Vec::new();
    field(17, &[0x08, 0x01], &mut newer);
    bytes.extend(frame_bytes(&newer, MAX_CONTROL_FRAME).unwrap());
    bytes.extend(frame_bytes(&[0x90, 0x01, 0x05], MAX_CONTROL_FRAME).unwrap());
    // An empty frame.
    bytes.extend([0, 0, 0, 0]);
    bytes.extend(encode(&heartbeat(9), StreamRole::Control).unwrap());
    reader.push(&bytes).unwrap();
    let got = read_all(&mut reader).unwrap();
    assert!(matches!(got[0], Incoming::Hello(_)));
    assert_eq!(
        got[1..],
        [
            Incoming::Ignored { first: true },
            Incoming::Ignored { first: false },
            Incoming::Ignored { first: false },
            Incoming::Frame(heartbeat(9).f.unwrap()),
        ]
    );
    assert_eq!(reader.ignored(), 3);
    assert!(!reader.closed());

    // An event of a newer kind is ignored; the rest of the batch converts.
    let mut event = proto::Event {
        sequence: 1,
        t_source: 1,
        body: None,
    }
    .encode_to_vec();
    field(9, &[0x08, 0x01], &mut event);
    let held = proto::Event {
        sequence: 2,
        t_source: 2,
        body: Some(Body::Held(proto::Held {})),
    };
    let mut batch = proto::InputBatch {
        epoch: EPOCH.0.to_vec(),
        generation: 4,
        events: Vec::new(),
    }
    .encode_to_vec();
    field(3, &event, &mut batch);
    field(3, &held.encode_to_vec(), &mut batch);
    let mut payload = Vec::new();
    field(9, &batch, &mut payload);
    let mut reader = Reader::new();
    reader
        .push(&encode(&hello(StreamRole::Input), StreamRole::Input).unwrap())
        .unwrap();
    reader
        .push(&frame_bytes(&payload, MAX_INPUT_FRAME).unwrap())
        .unwrap();
    let got = read_all(&mut reader).unwrap();
    let Incoming::Input(batch) = &got[1] else {
        panic!("no batch: {got:?}");
    };
    assert_eq!(batch.events[0], Err(EventError::UnknownBody));
    assert!(matches!(
        batch.events[1],
        Ok((
            DeskEvent {
                sequence: 2,
                body: DeskBody::Held,
                ..
            },
            _
        ))
    ));

    // Unknown codes in a Status.
    let status = proto::Status {
        lock_token: 0,
        availability: 7,
        reasons: vec![99, reason_to_wire(Reason::Locked), -1],
        occupancy: 5,
        rights_for_you: None,
        accepts_placement: false,
    };
    let peer = status_from_wire(&status);
    assert_eq!(peer.availability, Availability::Unavailable);
    assert_eq!(peer.reasons, [Reason::Locked]);
    assert_eq!(peer.occupancy, Occupancy::Remote);
    assert_eq!(peer.rights, Rights::default());

    // Unknown feature bits are kept, and never mistaken for known ones.
    let newer = Features::from_bits(1 << 40);
    assert_eq!(newer.bits(), 1 << 40);
    assert!(!newer.has(Features::LOCK) && !newer.has(Features::NONE));
}

/// §4.2: a stream whose `Hello` names a role this version does not know
/// (a newer one, or none) is reset, and the link counts no protocol error
/// however often it happens.
#[test]
fn unknown_role_stream_reset_without_penalty() {
    let mut errors = ProtocolErrors::default();
    for _ in 0..MAX_PROTOCOL_ERRORS {
        for role in [9, 0] {
            let mut newer = hello(StreamRole::Control);
            if let Some(F::Hello(h)) = &mut newer.f {
                h.role = role;
            }
            let mut bytes = frame_bytes(&newer.encode_to_vec(), MAX_CONTROL_FRAME).unwrap();
            bytes.extend(encode(&heartbeat(1), StreamRole::Control).unwrap());
            let mut reader = Reader::new();
            reader.push(&bytes).unwrap();
            let error = reader.read().unwrap_err();
            assert_eq!(error, WireError::UnknownRole(role));
            assert!(!error.is_protocol_error());
            assert!(!errors.record(&error));
            // Nothing more is read from it.
            assert!(reader.closed());
            assert_eq!(reader.read(), Err(WireError::Closed));
        }
    }
    assert_eq!(errors.count(), 0);
}

/// `Heartbeat.echo_held_us` (field 5, ADR 0017) round-trips, a hold of 0
/// included, and a heartbeat without it, as a peer older than archived ADR 0449
/// sends, reads as no hold rather than a hold of 0.
#[test]
fn heartbeat_hold_round_trips() {
    // Every stream starts with its `Hello`.
    let read = |bytes: &[u8]| {
        let mut reader = Reader::new();
        reader
            .push(&encode(&hello(StreamRole::Control), StreamRole::Control).unwrap())
            .unwrap();
        reader.push(bytes).unwrap();
        let mut got = read_all(&mut reader).unwrap();
        assert!(matches!(got.remove(0), Incoming::Hello(_)));
        got
    };
    for held in [None, Some(0), Some(1_500), Some(u32::MAX)] {
        let sent = frame(F::Heartbeat(proto::Heartbeat {
            seq: 7,
            echo: 3,
            rtt_us: 900,
            generation: 2,
            echo_held_us: held,
        }));
        let bytes = encode(&sent, StreamRole::Control).unwrap();
        assert_eq!(read(&bytes), [Incoming::Frame(sent.f.unwrap())]);
    }

    // Fields 1 to 4 only, as a peer older than archived ADR 0449 encodes them.
    let mut old = Vec::new();
    for (number, value) in [(1u64, 7u64), (2, 3), (3, 900), (4, 2)] {
        put_varint(number << 3, &mut old);
        put_varint(value, &mut old);
    }
    let mut payload = Vec::new();
    field(2, &old, &mut payload);
    let got = read(&frame_bytes(&payload, MAX_CONTROL_FRAME).unwrap());
    let [Incoming::Frame(F::Heartbeat(heartbeat))] = got.as_slice() else {
        panic!("{got:?}");
    };
    assert_eq!((heartbeat.seq, heartbeat.echo), (7, 3));
    assert_eq!(heartbeat.echo_held_us, None);
}

/// The bounds of a received `DeskDoc` (§4.3) and the geometry half of
/// Flowbar `invalidAndOverlappingGeometryIsRejected`: an empty, overlapping
/// or non-finite layout and a tile whose desk and native sizes differ are
/// refused.
#[test]
fn doc_bounds() {
    let good = doc();
    let wire = doc_to_wire(&good);
    assert_eq!(doc_from_wire(&wire), Ok(good.clone()));
    let bytes = encode(&frame(F::Doc(wire.clone())), StreamRole::Control).unwrap();
    let decoded = Framer::new(MAX_CONTROL_FRAME).feed(&bytes).unwrap();
    let Ok(Some(F::Doc(back))) = decode(&decoded[0]) else {
        panic!("no doc");
    };
    assert_eq!(doc_from_wire(&back), Ok(good.clone()));
    // An absent stamp or run is the value nobody wrote.
    let empty = doc_from_wire(&proto::DeskDoc::default()).unwrap();
    assert_eq!(empty, DeskDoc::default());

    let device = |n: u8| vec![n; 32];
    let wire_tile = |device: Vec<u8>, uuid: &str, x: f64| proto::Tile {
        device,
        uuid: uuid.to_owned(),
        frame: Some(rect_to_wire(&rect(x, 100.0))),
    };
    type Breaker = fn(&mut proto::DeskDoc);
    let cases: [(&str, Breaker, WireError); 11] = [
        (
            "65 tiles",
            |d| {
                d.tiles = (0..65)
                    .map(|i| tile_on(&format!("t{i}"), f64::from(i)))
                    .collect()
            },
            WireError::Doc(DocError::TooManyTiles(65)),
        ),
        (
            "17 Macs",
            |d| {
                d.tiles = (0..=MAX_DEVICES as u8)
                    .map(|i| proto::Tile {
                        device: vec![i + 1; 32],
                        uuid: "d".to_owned(),
                        frame: Some(rect_to_wire(&rect(f64::from(i) * 100.0, 100.0))),
                    })
                    .collect()
            },
            WireError::Doc(DocError::TooManyDevices(17)),
        ),
        (
            "65 applied tiles",
            |d| d.applied = vec![d.applied[0].clone(); 65],
            WireError::Doc(DocError::TooManyApplied(65)),
        ),
        (
            "layout lamport at the ceiling",
            |d| d.layout.as_mut().unwrap().lamport = LAMPORT_CEILING,
            WireError::Stamp(StampError::AboveCeiling(LAMPORT_CEILING)),
        ),
        (
            "run lamport at the ceiling",
            |d| {
                let run = d.run.as_mut().unwrap();
                run.stamp.as_mut().unwrap().lamport = u64::MAX;
            },
            WireError::Stamp(StampError::AboveCeiling(u64::MAX)),
        ),
        (
            "short author",
            |d| d.layout.as_mut().unwrap().author = vec![1; 31],
            WireError::Stamp(StampError::AuthorLength(31)),
        ),
        (
            "tile device of the wrong length",
            |d| d.tiles[0].device = vec![1; 33],
            WireError::Length {
                field: "tile.device",
                len: 33,
            },
        ),
        (
            "short epoch",
            |d| d.run.as_mut().unwrap().epoch = vec![7; 15],
            WireError::Length {
                field: "epoch",
                len: 15,
            },
        ),
        (
            "missing rectangle",
            |d| d.tiles[1].frame = None,
            WireError::Missing("tile.frame"),
        ),
        (
            "non-finite applied tile",
            |d| d.applied[0].frame.as_mut().unwrap().x = f64::NAN,
            WireError::Doc(DocError::InvalidApplied(0)),
        ),
        (
            "applied desk and native sizes differ",
            |d| d.applied[0].frame.as_mut().unwrap().w = 200.0,
            WireError::Doc(DocError::InvalidApplied(0)),
        ),
    ];
    for (name, breaker, expected) in cases {
        let mut broken = wire.clone();
        breaker(&mut broken);
        let error = doc_from_wire(&broken).unwrap_err();
        assert_eq!(error, expected, "{name}");
        assert!(error.is_protocol_error(), "{name}");
    }

    // Layout validation is the replica's (ADR 0017): these documents are
    // within bounds, and their tiles do not validate.
    let layout = |tiles: Vec<proto::Tile>| {
        let mut d = wire.clone();
        d.tiles = tiles;
        doc_from_wire(&d).unwrap().validate_tiles()
    };
    assert_eq!(layout(Vec::new()), Err(GeometryError::PanelCount(0)));
    assert!(matches!(
        layout(vec![
            wire_tile(device(1), "a", 0.0),
            wire_tile(device(2), "b", 99.0)
        ]),
        Err(GeometryError::Overlap(_, _))
    ));
    assert!(matches!(
        layout(vec![wire_tile(device(1), "a", f64::NAN)]),
        Err(GeometryError::InvalidPanel(0))
    ));
    assert_eq!(
        layout(vec![
            wire_tile(device(1), "a", 0.0),
            wire_tile(device(2), "b", 100.0)
        ]),
        Ok(())
    );
}

fn tile_on(uuid: &str, row: f64) -> proto::Tile {
    proto::Tile {
        device: vec![1; 32],
        uuid: uuid.to_owned(),
        frame: Some(rect_to_wire(&Rect::new(0.0, row * 100.0, 100.0, 100.0))),
    }
}

/// Inventories: at most 16 displays, each with its rectangle.
#[test]
fn inventory_bounds() {
    let inventory = Inventory {
        rev: 9,
        panels: vec![InventoryPanel {
            uuid: "a1".to_owned(),
            name: "Built-in".to_owned(),
            local: Rect::new(0.0, 0.0, 1512.0, 982.0),
            built_in: true,
        }],
    };
    let wire = inventory_to_wire(&inventory);
    assert_eq!(inventory_from_wire(&wire), Ok(inventory));
    let mut many = wire.clone();
    many.panels = vec![wire.panels[0].clone(); 17];
    assert_eq!(
        inventory_from_wire(&many),
        Err(WireError::Doc(DocError::InventoryTooLarge(17)))
    );
    let mut missing = wire;
    missing.panels[0].local = None;
    assert_eq!(
        inventory_from_wire(&missing),
        Err(WireError::Missing("panel.local"))
    );
}

/// Every event kind converts both ways; a bad event is refused on its own,
/// and its size as received counts toward R28 item 11.
#[test]
fn input_events_convert() {
    let at = DeskPoint { x: 10.5, y: -3.0 };
    let bodies = [
        DeskBody::Motion {
            at,
            delta: Delta { dx: 1.5, dy: -2.0 },
        },
        DeskBody::Button {
            button: Button::Left,
            down: true,
            at,
        },
        DeskBody::Button {
            button: Button::Extra(5),
            down: false,
            at,
        },
        DeskBody::Scroll {
            at,
            continuous: true,
            lines: Delta { dx: 0.0, dy: 1.0 },
            pixels: Delta { dx: 0.0, dy: 12.5 },
            phase: ScrollPhase::Changed,
            momentum: MomentumPhase::None,
        },
        DeskBody::Key {
            code: KeyCode::new(0x07, 0x04),
            down: true,
            repeat: true,
            mods: Modifiers::from_bits(0x0003).unwrap(),
            locks: Locks { caps: true },
            kbd: KeyboardType {
                raw: 43,
                class: LayoutClass::Iso,
            },
        },
        DeskBody::Lock {
            locks: Locks { caps: true },
        },
        DeskBody::Held,
    ];
    let events: Vec<DeskEvent> = bodies
        .iter()
        .enumerate()
        .map(|(i, body)| DeskEvent {
            epoch: EPOCH,
            generation: 6,
            sequence: i as u64 + 1,
            t_source: SourceTime(100 + i as u64),
            body: *body,
        })
        .collect();
    let batch = batch_to_wire(EPOCH, 6, &events).unwrap();
    let back = batch_from_wire(&batch, &[]).unwrap();
    assert_eq!((back.epoch, back.generation), (EPOCH, 6));
    for (got, sent) in back.events.iter().zip(&events) {
        let (event, size) = got.as_ref().unwrap();
        assert_eq!(event, sent);
        assert!(*size > 0 && *size <= MAX_EVENT_BYTES);
    }

    // What the sender refuses.
    let mut release = events[0];
    release.body = DeskBody::ReleaseAll;
    assert_eq!(event_to_wire(&release), Err(EventError::ReleaseAll));
    assert_eq!(batch_to_wire(EPOCH, 7, &events), Err(EventError::Mixed));
    let many = vec![events[0]; MAX_INPUT_EVENTS + 1];
    assert_eq!(
        batch_to_wire(EPOCH, 6, &many),
        Err(EventError::TooMany(MAX_INPUT_EVENTS + 1))
    );

    // What the receiver refuses, event by event.
    let point = Some(proto::Point { x: 1.0, y: 1.0 });
    let key = proto::Key {
        page: 7,
        usage: 4,
        mods: 0,
        locks: None,
        kbd_raw: 40,
        kbd_class: 0x1234,
        ..Default::default()
    };
    let scroll = proto::Scroll {
        at: point,
        ..Default::default()
    };
    let bad: [(Body, EventError); 8] = [
        (
            Body::Button(proto::Button {
                button: 256,
                down: true,
                at: point,
            }),
            EventError::Button(256),
        ),
        (
            Body::Scroll(proto::Scroll { phase: 3, ..scroll }),
            EventError::ScrollPhase(3),
        ),
        (
            Body::Scroll(proto::Scroll {
                momentum: 4,
                ..scroll
            }),
            EventError::MomentumPhase(4),
        ),
        (
            Body::Key(proto::Key {
                page: 0x1_0000,
                ..key
            }),
            EventError::Key {
                page: 0x1_0000,
                usage: 4,
            },
        ),
        (
            Body::Key(proto::Key {
                mods: 0x0200,
                ..key
            }),
            EventError::Modifiers(0x0200),
        ),
        (
            Body::Key(proto::Key {
                kbd_raw: 256,
                ..key
            }),
            EventError::KeyboardType(256),
        ),
        (
            Body::Motion(proto::Motion {
                at: None,
                dx: 1.0,
                dy: 0.0,
            }),
            EventError::Missing("motion.at"),
        ),
        (
            Body::Button(proto::Button {
                button: 0,
                down: true,
                at: None,
            }),
            EventError::Missing("button.at"),
        ),
    ];
    for (body, error) in bad {
        let event = proto::Event {
            sequence: 1,
            t_source: 1,
            body: Some(body),
        };
        assert_eq!(event_from_wire(&event, EPOCH, 1), Err(error));
    }
    // A button above 31 converts, and validation drops it (R28 item 5); a
    // key without locks has Caps Lock off; an unknown layout class code is
    // an unknown class.
    let event = |body| proto::Event {
        sequence: 1,
        t_source: 1,
        body: Some(body),
    };
    let wide = event_from_wire(
        &event(Body::Button(proto::Button {
            button: 40,
            down: true,
            at: point,
        })),
        EPOCH,
        1,
    )
    .unwrap();
    assert!(matches!(
        wide.body,
        DeskBody::Button {
            button: Button::Extra(40),
            ..
        }
    ));
    let plain = event_from_wire(&event(Body::Key(key)), EPOCH, 1).unwrap();
    let DeskBody::Key { locks, kbd, .. } = plain.body else {
        panic!("not a key");
    };
    assert!(!locks.caps);
    assert_eq!(
        kbd,
        KeyboardType {
            raw: 40,
            class: LayoutClass::Unknown
        }
    );
    let jis = proto::Key {
        kbd_class: macos::LAYOUT_JIS,
        ..key
    };
    let DeskBody::Key { kbd, .. } = event_from_wire(&event(Body::Key(jis)), EPOCH, 1)
        .unwrap()
        .body
    else {
        panic!("not a key");
    };
    assert_eq!(kbd.class, LayoutClass::Jis);

    // The batch: a 16-byte epoch and at most 64 events.
    let mut short = batch.clone();
    short.epoch.pop();
    assert_eq!(
        batch_from_wire(&short, &[]),
        Err(WireError::Length {
            field: "epoch",
            len: 15,
        })
    );
    let mut long = batch.clone();
    long.events = vec![batch.events[0]; MAX_INPUT_EVENTS + 1];
    assert_eq!(
        batch_from_wire(&long, &[]),
        Err(WireError::TooManyEvents(MAX_INPUT_EVENTS + 1))
    );

    // An event padded with an unknown field: prost drops the padding, and
    // the size as received still counts.
    let held = proto::Event {
        sequence: 1,
        t_source: 1,
        body: Some(Body::Held(proto::Held {})),
    };
    let mut padded = held.encode_to_vec();
    field(15, &[0; 600], &mut padded);
    let mut raw = proto::InputBatch {
        epoch: EPOCH.0.to_vec(),
        generation: 2,
        events: Vec::new(),
    }
    .encode_to_vec();
    field(3, &held.encode_to_vec(), &mut raw);
    field(3, &padded, &mut raw);
    let mut payload = Vec::new();
    field(9, &raw, &mut payload);
    assert_eq!(
        received_event_sizes(&payload),
        [held.encoded_len(), padded.len()]
    );
    let mut reader = Reader::new();
    reader
        .push(&encode(&hello(StreamRole::Input), StreamRole::Input).unwrap())
        .unwrap();
    reader
        .push(&frame_bytes(&payload, MAX_INPUT_FRAME).unwrap())
        .unwrap();
    let got = read_all(&mut reader).unwrap();
    let Incoming::Input(batch) = &got[1] else {
        panic!("no batch: {got:?}");
    };
    let sizes: Vec<usize> = batch.events.iter().map(|e| e.as_ref().unwrap().1).collect();
    assert_eq!(sizes, [held.encoded_len(), padded.len()]);
    assert!(sizes[1] > MAX_EVENT_BYTES);
}

/// The admission frames and `Status` round-trip, and the reason,
/// availability and occupancy codes are `desk.proto`'s.
#[test]
fn admission_frames_convert() {
    fn screaming(debug: &str) -> String {
        let mut out = String::new();
        for (i, c) in debug.chars().enumerate() {
            if c.is_ascii_uppercase() && i > 0 {
                out.push('_');
            }
            out.push(c.to_ascii_uppercase());
        }
        out
    }
    for reason in Reason::ALL {
        let code = reason_to_wire(reason);
        let name = proto::Reason::try_from(code).unwrap().as_str_name();
        let expected = match reason {
            Reason::None => "REASON_NONE".to_owned(),
            _ => screaming(&format!("{reason:?}")),
        };
        assert_eq!(name, expected);
        assert_eq!(reason_from_wire(code), Some(reason));
    }
    assert!(proto::Reason::try_from(Reason::ALL.len() as i32).is_err());
    for availability in [
        Availability::Available,
        Availability::PointerOnly,
        Availability::Unavailable,
    ] {
        let code = availability_to_wire(availability);
        assert_eq!(code.as_str_name(), screaming(&format!("{availability:?}")));
        assert_eq!(availability_from_wire(code as i32), availability);
    }
    for occupancy in [Occupancy::Free, Occupancy::LocalActive, Occupancy::Remote] {
        let code = occupancy_to_wire(occupancy);
        assert_eq!(code.as_str_name(), screaming(&format!("{occupancy:?}")));
        assert_eq!(occupancy_from_wire(code as i32), occupancy);
    }
    assert_eq!(
        run_reason_from_wire(run_reason_to_wire(RunReason::Chord)),
        RunReason::Chord
    );
    assert_eq!(
        run_reason_to_wire(RunReason::Chord),
        proto::Reason::Chord as i32
    );
    let paused = RunReason::Other(Reason::Paused.code());
    assert_eq!(run_reason_from_wire(run_reason_to_wire(paused)), paused);

    let status = SeatStatus {
        availability: Availability::PointerOnly,
        reasons: vec![Reason::Locked],
        occupancy: Occupancy::LocalActive,
        accepts_placement: true,
    };
    let rights = Rights {
        input: true,
        clipboard: false,
        displays: true,
        relay: false,
    };
    let peer = status_from_wire(&status_to_wire(&status, rights));
    assert_eq!(
        peer,
        PeerStatus {
            availability: status.availability,
            reasons: status.reasons.clone(),
            occupancy: status.occupancy,
            rights,
            accepts_placement: true,
        }
    );

    let enter = Enter {
        request: 11,
        epoch: EPOCH,
        layout: Stamp {
            lamport: 5,
            author: A,
        },
        at: DeskPoint { x: 150.0, y: 20.0 },
        pointer_only: true,
    };
    assert_eq!(enter_from_wire(&enter_to_wire(&enter)), Ok(enter));
    let mut far = enter_to_wire(&enter);
    far.at = Some(proto::Point {
        x: f64::INFINITY,
        y: 0.0,
    });
    assert_eq!(enter_from_wire(&far), Err(WireError::NonFinite("enter.at")));
    let mut short = enter_to_wire(&enter);
    short.epoch = vec![0; 17];
    assert_eq!(
        enter_from_wire(&short),
        Err(WireError::Length {
            field: "epoch",
            len: 17,
        })
    );

    assert_eq!(
        answer_to_wire(&Answer::Refuse {
            request: 11,
            reason: Reason::Busy,
            occupancy: Occupancy::Remote,
        }),
        F::Refuse(proto::Refuse {
            request: 11,
            reason: proto::Reason::Busy as i32,
            occupancy: proto::Occupancy::Remote as i32,
        })
    );
    assert_eq!(
        answer_to_wire(&Answer::Admit {
            request: 11,
            generation: 4,
            pointer_only: true,
        }),
        F::Admit(proto::Admit {
            request: 11,
            generation: 4,
            pointer_only: true,
        })
    );
    let ended = |cause| Ended {
        source: B,
        generation: 4,
        link: 1,
        pointer_only: false,
        cause,
    };
    assert_eq!(
        revoke_to_wire(&ended(EndCause::Revoked(Reason::Released))),
        Some(proto::Revoke {
            generation: 4,
            reason: proto::Reason::Released as i32,
        })
    );
    assert_eq!(revoke_to_wire(&ended(EndCause::Left(Reason::None))), None);
}
