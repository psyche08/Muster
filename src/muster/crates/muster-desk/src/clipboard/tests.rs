// `representations_kept_remote_write_not_echoed` ports Flowbar
// `copyPreservesRepresentationsAndRemoteWriteDoesNotEcho`, and
// `chunking_rejects_missing_and_unsupported` ports
// `chunkingRejectsMissingChunksAndUnsupportedTypes`, from
// `Tests/FlowbarTests/UniversalControlTests.swift`, MIT License, Copyright
// (c) 2026 Sheng. The full MIT notice is in docs/third-party/flowbar-MIT.txt.

use super::*;
use crate::admission::Occupancy;
use crate::doc::Stamp;
use crate::run::RunReason;
use crate::wire::Rights;

const EPOCH: Epoch = Epoch([7; 16]);
const NEXT_EPOCH: Epoch = Epoch([8; 16]);

/// An in-memory pasteboard that behaves like `NSPasteboard` where the
/// watcher can tell: `clear` changes the change count, `set` adds a type to
/// the first item without changing it, and every write changes it.
#[derive(Default)]
struct FakeBoard {
    change: i64,
    /// Types the board lists besides its first item's.
    board_types: Vec<String>,
    items: Vec<Vec<(String, Vec<u8>)>>,
    /// Another app copies during the next data read.
    race: bool,
    /// Data reads so far.
    reads: usize,
}

impl FakeBoard {
    fn clear(&mut self) {
        self.change += 1;
        self.items.clear();
        self.board_types.clear();
    }

    /// `setData:forType:` on the board, which lands on its first item.
    fn set(&mut self, uti: &str, data: &[u8]) {
        if self.items.is_empty() {
            self.items.push(Vec::new());
        }
        self.items[0].retain(|(t, _)| t != uti);
        self.items[0].push((uti.to_owned(), data.to_vec()));
    }

    /// An app's copy of several items.
    fn copy(&mut self, items: &[&[(&str, &[u8])]]) {
        self.clear();
        self.items = items
            .iter()
            .map(|item| {
                item.iter()
                    .map(|(uti, data)| ((*uti).to_owned(), data.to_vec()))
                    .collect()
            })
            .collect();
    }

    fn item_utis(&self, item: usize) -> Vec<&str> {
        self.items[item].iter().map(|(t, _)| t.as_str()).collect()
    }
}

impl Board for FakeBoard {
    fn change_count(&mut self) -> i64 {
        self.change
    }

    fn types(&mut self) -> Vec<String> {
        let first = self.items.first().into_iter().flatten().map(|(t, _)| t);
        self.board_types.iter().chain(first).cloned().collect()
    }

    fn item_count(&mut self) -> usize {
        self.items.len()
    }

    fn item_types(&mut self, item: usize) -> Vec<String> {
        self.items
            .get(item)
            .into_iter()
            .flatten()
            .map(|(t, _)| t.clone())
            .collect()
    }

    fn data(&mut self, item: usize, uti: &str) -> Option<Vec<u8>> {
        self.reads += 1;
        if std::mem::take(&mut self.race) {
            self.change += 1;
        }
        self.items
            .get(item)?
            .iter()
            .find(|(t, _)| t == uti)
            .map(|(_, d)| d.clone())
    }

    fn write(&mut self, items: &[Item]) -> bool {
        self.change += 1;
        self.board_types.clear();
        self.items = items
            .iter()
            .map(|item| {
                item.representations
                    .iter()
                    .map(|r| (r.uti.clone(), r.data.clone()))
                    .collect()
            })
            .collect();
        true
    }
}

fn utis(item: &Item) -> Vec<&str> {
    item.representations
        .iter()
        .map(|r| r.uti.as_str())
        .collect()
}

fn running(epoch: Epoch) -> Run {
    Run {
        stamp: Stamp::ZERO,
        active: true,
        epoch,
        reason: RunReason::None,
    }
}

fn open<'a>(run: Run) -> Fence<'a> {
    Fence {
        authorized: true,
        run,
        peer: None,
        relayed: false,
        allow_relay: false,
    }
}

fn peer(availability: Availability, reasons: Vec<Reason>) -> PeerStatus {
    PeerStatus {
        availability,
        reasons,
        occupancy: Occupancy::Free,
        // A Mac that shares with this one (ADR 0455), over a direct path.
        rights: Rights {
            input: true,
            clipboard: true,
            displays: false,
            relay: false,
        },
        accepts_placement: false,
    }
}

/// A transfer of `clip` in chunks of `size` bytes.
fn transfer(clip: &Clip, size: usize) -> (Header, Vec<Chunk>) {
    let sender = Sender::with_chunk(3, EPOCH, clip, size).unwrap();
    let header = sender.header();
    (header, sender.collect())
}

fn started(header: &Header) -> Receiver {
    let mut receiver = Receiver::new();
    receiver.header(header, &open(running(EPOCH))).unwrap();
    receiver
}

#[test]
fn representations_kept_remote_write_not_echoed() {
    let mut board = FakeBoard::default();
    board.copy(&[&[(STRING, b"earlier")]]);
    let mut watcher = Watcher::new(board.change_count());
    // What was on the board before the watcher started is not a copy.
    assert_eq!(watcher.poll(&mut board), None);

    board.clear();
    board.set(STRING, "中文 hello 🌏".as_bytes());
    let copied = watcher.poll(&mut board).expect("the copy is sent");
    assert_eq!(watcher.copied(), 1);
    assert_eq!(copied.items.len(), 1);
    assert_eq!(
        copied.items[0].get(STRING),
        Some("中文 hello 🌏".as_bytes())
    );

    // Every supported representation of every item is kept in the board's
    // order; other types, and items left with none, are not sent.
    board.copy(&[
        &[
            (STRING, b"rich"),
            ("com.example.private", b"x"),
            (HTML, b"<b>rich</b>"),
            (RTF, b"{\\rtf1 rich}"),
        ],
        &[(PNG, b"\x89PNG"), ("public.file-url", b"file:///tmp/a")],
        &[("public.file-url", b"file:///tmp/b")],
    ]);
    let rich = watcher.poll(&mut board).expect("the copy is sent");
    assert_eq!(rich.items.len(), 2);
    assert_eq!(utis(&rich.items[0]), [STRING, HTML, RTF]);
    assert_eq!(rich.items[0].get(HTML), Some(&b"<b>rich</b>"[..]));
    assert_eq!(utis(&rich.items[1]), [PNG]);
    assert_eq!(rich.check(), Ok(()));
    assert_eq!(watcher.copied(), 2);

    // A clip from another Mac is written whole, with the remote marker on
    // every item, and is not sent back.
    let remote = Clip::new(vec![
        Item::new(vec![
            Representation::new(STRING, "from Mac-B"),
            Representation::new(HTML, "<i>from Mac-B</i>"),
        ]),
        Item::new(vec![Representation::new(TIFF, vec![0x4d, 0x4d, 0, 42])]),
    ]);
    assert!(watcher.apply(&mut board, &remote));
    assert_eq!(board.item_utis(0), [STRING, HTML, REMOTE_MARKER]);
    assert_eq!(board.item_utis(1), [TIFF, REMOTE_MARKER]);
    assert_eq!(watcher.poll(&mut board), None);
    assert_eq!((watcher.copied(), watcher.applied()), (2, 1));
    // Read afresh, as by a restarted helper, the marker still keeps it.
    assert_eq!(read(&mut board).content, Content::Excluded);
    let mut fresh = Watcher::new(board.change_count() - 1);
    assert_eq!(fresh.poll(&mut board), None);
    // A clip that is not one a desk applies is not written.
    let file = Clip::new(vec![Item::new(vec![Representation::new(
        "public.file-url",
        "file:///tmp/a",
    )])]);
    let change = board.change_count();
    assert!(!watcher.apply(&mut board, &file));
    assert_eq!(board.change_count(), change);

    // Concealed, transient and auto-generated copies are never sent, and
    // their data is never read; on the first item, on a later one, or
    // listed by the board.
    for marker in [CONCEALED, TRANSIENT, AUTO_GENERATED] {
        board.clear();
        board.set(STRING, b"private");
        board.set(marker, b"");
        let reads = board.reads;
        assert_eq!(watcher.poll(&mut board), None, "{marker}");
        assert_eq!(board.reads, reads, "{marker}");
    }
    board.copy(&[&[(STRING, b"a")], &[(STRING, b"private"), (CONCEALED, b"")]]);
    assert_eq!(watcher.poll(&mut board), None);
    board.clear();
    board.set(STRING, b"private");
    board.board_types.push(CONCEALED.to_owned());
    assert_eq!(watcher.poll(&mut board), None);
    assert_eq!(watcher.copied(), 2);

    // The same copy twice is sent once.
    board.copy(&[&[(STRING, b"again")]]);
    assert_eq!(watcher.poll(&mut board), Some(Clip::text("again")));
    board.copy(&[&[(STRING, b"again")]]);
    assert_eq!(watcher.poll(&mut board), None);
    assert_eq!(watcher.copied(), 3);

    // A board that changes while it is read waits for the next poll.
    board.copy(&[&[(STRING, b"racing")]]);
    board.race = true;
    assert_eq!(watcher.poll(&mut board), None);
    assert_eq!(watcher.poll(&mut board), Some(Clip::text("racing")));

    // Supported representations over 8 MiB together are not sent; one over
    // 8 MiB on its own is left out and the rest are sent.
    let half = vec![b'x'; MAX_DATA / 2 + 1];
    board.copy(&[&[(STRING, &half)], &[(STRING, &half)]]);
    assert_eq!(read(&mut board).content, Content::TooLarge);
    assert_eq!(watcher.poll(&mut board), None);
    let over = vec![0u8; MAX_DATA + 1];
    board.copy(&[&[(TIFF, &over), (PNG, b"\x89PNG")]]);
    let image = watcher.poll(&mut board).expect("the PNG is sent");
    assert_eq!(utis(&image.items[0]), [PNG]);
    // Nothing supported is nothing to send.
    board.copy(&[&[("public.file-url", b"file:///tmp/c")]]);
    assert_eq!(read(&mut board).content, Content::Unsupported);
    board.clear();
    assert_eq!(read(&mut board).content, Content::Unsupported);
}

/// While nothing this Mac copies could be sent, the watcher never reads
/// the board, and a copy made then is not sent once reading is back on
/// (§6.3, ADR 0431).
#[test]
fn not_reading_reads_nothing_and_sends_nothing_later() {
    let mut board = FakeBoard::default();
    let mut watcher = Watcher::new(board.change_count());
    assert!(watcher.reading());
    board.copy(&[&[(STRING, b"first")]]);
    assert_eq!(watcher.poll(&mut board), Some(Clip::text("first")));
    let reads = board.reads;

    // Off: copies are followed by change count alone.
    watcher.set_reading(false);
    assert!(!watcher.reading());
    board.copy(&[&[(STRING, b"while off")]]);
    assert_eq!(watcher.poll(&mut board), None);
    board.copy(&[&[(PNG, b"\x89PNG")]]);
    assert_eq!(watcher.poll(&mut board), None);
    // A clip from another Mac is still written, and is still no copy.
    assert!(watcher.apply(&mut board, &Clip::text("from Mac-B")));
    assert_eq!(watcher.poll(&mut board), None);
    board.copy(&[&[(STRING, b"just before")]]);
    assert_eq!(board.reads, reads);

    // Back on: the first poll takes the board as seen.
    watcher.set_reading(true);
    assert!(!watcher.reading());
    assert_eq!(watcher.poll(&mut board), None);
    assert!(watcher.reading());
    assert_eq!(board.reads, reads);
    assert_eq!(watcher.copied(), 1);

    // The next copy is sent, even one equal to the last copy sent: the
    // board held other things in between.
    board.copy(&[&[(STRING, b"first")]]);
    assert_eq!(watcher.poll(&mut board), Some(Clip::text("first")));
    assert_eq!(watcher.copied(), 2);

    // Off and on again between two polls: the copy in between is not sent.
    watcher.set_reading(false);
    board.copy(&[&[(STRING, b"between")]]);
    watcher.set_reading(true);
    assert_eq!(watcher.poll(&mut board), None);
    board.copy(&[&[(STRING, b"after")]]);
    assert_eq!(watcher.poll(&mut board), Some(Clip::text("after")));
    assert_eq!(watcher.copied(), 3);
}

#[test]
fn chunking_rejects_missing_and_unsupported() {
    let value = Clip::text(&"a".repeat(100_000));
    let (header, chunks) = transfer(&value, 24_576);
    assert_eq!(header.item_count, 1);
    assert_eq!(header.epoch, EPOCH);
    assert!(chunks.len() > 3);
    assert!(chunks[..chunks.len() - 1].iter().all(|c| !c.last));
    assert!(chunks.last().unwrap().last);

    let mut receiver = started(&header);
    let fence = open(running(EPOCH));
    let mut result = None;
    for chunk in chunks.clone() {
        assert_eq!(result, None);
        result = receiver.chunk(chunk, &fence).unwrap();
    }
    assert_eq!(result, Some(value.clone()));
    // A stream carries one transfer: anything after it is refused.
    assert!(!receiver.receiving());
    assert_eq!(
        receiver.chunk(chunks[1].clone(), &fence),
        Err(ClipError::NoTransfer)
    );

    // A missing chunk ends the transfer, and what was buffered is dropped.
    let mut receiver = started(&header);
    assert_eq!(receiver.chunk(chunks[0].clone(), &fence), Ok(None));
    assert_eq!(receiver.buffered(), 24_576);
    assert_eq!(
        receiver.chunk(chunks[2].clone(), &fence),
        Err(ClipError::OutOfOrder {
            expected: 24_576,
            offset: 2 * 24_576
        })
    );
    assert_eq!(receiver.buffered(), 0);
    assert_eq!(
        receiver.chunk(chunks[1].clone(), &fence),
        Err(ClipError::NoTransfer)
    );
    // So does a chunk sent twice.
    let mut receiver = started(&header);
    receiver.chunk(chunks[0].clone(), &fence).unwrap();
    assert!(matches!(
        receiver.chunk(chunks[0].clone(), &fence),
        Err(ClipError::OutOfOrder { .. })
    ));

    // The last chunk must say so, and only it.
    let mut receiver = started(&header);
    let mut early = chunks[0].clone();
    early.last = true;
    assert_eq!(receiver.chunk(early, &fence), Err(ClipError::Last));
    let mut receiver = started(&header);
    for chunk in &chunks[..chunks.len() - 1] {
        receiver.chunk(chunk.clone(), &fence).unwrap();
    }
    let mut unmarked = chunks.last().unwrap().clone();
    unmarked.last = false;
    assert_eq!(receiver.chunk(unmarked, &fence), Err(ClipError::Last));
    // No data past the length, and no empty chunk.
    let mut receiver = started(&header);
    let mut long = chunks[0].clone();
    long.data = vec![b'a'; header.total_len as usize + 1];
    assert_eq!(receiver.chunk(long, &fence), Err(ClipError::Overrun));
    let mut receiver = started(&header);
    let mut empty = chunks[0].clone();
    empty.data.clear();
    assert_eq!(receiver.chunk(empty, &fence), Err(ClipError::EmptyChunk));
    // Over the wire's chunk bound, even within the length.
    let big = Clip::text(&"b".repeat(MAX_CLIP_CHUNK + 10));
    let (big_header, _) = transfer(&big, CHUNK);
    let mut receiver = started(&big_header);
    let whole = Chunk {
        offset: 0,
        data: big.encode(),
        last: true,
    };
    assert_eq!(receiver.chunk(whole, &fence), Err(ClipError::Overrun));

    // Unsupported types: a file URL is never sent, and a clip that carries
    // one anyway is refused once complete, before it reaches the board.
    let file = Clip::new(vec![Item::new(vec![Representation::new(
        "public.file-url",
        "file:///tmp/a",
    )])]);
    assert_eq!(
        file.check(),
        Err(ClipError::Unsupported("public.file-url".to_owned()))
    );
    assert!(Sender::new(1, EPOCH, &file).is_err());
    let payload = file.encode();
    let mut receiver = started(&Header {
        id: 4,
        total_len: payload.len() as u64,
        item_count: 1,
        epoch: EPOCH,
    });
    let all = Chunk {
        offset: 0,
        data: payload,
        last: true,
    };
    assert!(matches!(
        receiver.chunk(all, &fence),
        Err(ClipError::Unsupported(_))
    ));
    for marker in [CONCEALED, TRANSIENT, REMOTE_MARKER] {
        let marked = Clip::new(vec![Item::new(vec![
            Representation::new(STRING, "x"),
            Representation::new(marker, ""),
        ])]);
        assert!(matches!(marked.check(), Err(ClipError::Unsupported(_))));
    }

    // Over 8 MiB is refused; 8 MiB exactly is a clip, and travels.
    assert_eq!(
        Clip::text(&"\0".repeat(MAX_DATA + 1)).check(),
        Err(ClipError::TooLarge(MAX_DATA + 1))
    );
    let largest = Clip::text(&"\0".repeat(MAX_DATA));
    let (header, chunks) = transfer(&largest, MAX_CLIP_CHUNK);
    assert!(header.total_len as usize <= MAX_PAYLOAD);
    let mut receiver = started(&header);
    let mut result = None;
    for chunk in chunks {
        result = receiver.chunk(chunk, &fence).unwrap();
    }
    assert_eq!(result, Some(largest));

    // The other value rules.
    assert_eq!(Clip::default().check(), Err(ClipError::NoItems));
    let many = Clip::new(vec![Clip::text("x").items[0].clone(); MAX_ITEMS + 1]);
    assert_eq!(many.check(), Err(ClipError::TooManyItems(MAX_ITEMS + 1)));
    let hollow = Clip::new(vec![Clip::text("x").items[0].clone(), Item::default()]);
    assert_eq!(hollow.check(), Err(ClipError::EmptyItem(1)));
    let twice = Clip::new(vec![Item::new(vec![
        Representation::new(STRING, "x"),
        Representation::new(STRING, "y"),
    ])]);
    assert_eq!(
        twice.check(),
        Err(ClipError::DuplicateType(STRING.to_owned()))
    );

    // Headers out of bounds, and a payload that is not the header's.
    for (total_len, item_count) in [
        (0, 1),
        (MAX_PAYLOAD as u64 + 1, 1),
        (10, 0),
        (10, MAX_ITEMS as u32 + 1),
    ] {
        let mut receiver = Receiver::new();
        let header = Header {
            id: 5,
            total_len,
            item_count,
            epoch: EPOCH,
        };
        assert_eq!(
            receiver.header(&header, &fence),
            Err(ClipError::HeaderBounds)
        );
    }
    let two = Clip::new(vec![
        Clip::text("x").items[0].clone(),
        Clip::text("y").items[0].clone(),
    ]);
    let payload = two.encode();
    let mut receiver = started(&Header {
        id: 6,
        total_len: payload.len() as u64,
        item_count: 1,
        epoch: EPOCH,
    });
    let all = Chunk {
        offset: 0,
        data: payload,
        last: true,
    };
    assert_eq!(
        receiver.chunk(all, &fence),
        Err(ClipError::ItemCount {
            header: 1,
            payload: 2
        })
    );
    let mut receiver = started(&Header {
        id: 7,
        total_len: 3,
        item_count: 1,
        epoch: EPOCH,
    });
    let garbage = Chunk {
        offset: 0,
        data: vec![0xff, 0xff, 0xff],
        last: true,
    };
    assert_eq!(receiver.chunk(garbage, &fence), Err(ClipError::Malformed));

    // The wire form round-trips; an epoch that is not 16 bytes is
    // malformed.
    let (header, chunks) = transfer(&value, CHUNK);
    let wire = header_to_wire(&header);
    assert_eq!(header_from_wire(&wire), Ok(header));
    let short = proto::ClipHeader {
        epoch: vec![7; 15],
        ..wire
    };
    assert_eq!(header_from_wire(&short), Err(ClipError::Malformed));
    let chunk = chunks[0].clone();
    assert_eq!(chunk_from_wire(chunk_to_wire(chunk.clone())), chunk);
    assert_eq!(Clip::decode(&value.encode()), Ok(value));
}

#[test]
fn header_epoch_and_run_active_fence() {
    let value = Clip::text(&"from Mac-A ".repeat(10));
    let (header, chunks) = transfer(&value, 16);
    assert!(chunks.len() > 2);
    let run = running(EPOCH);

    // Accepted while every condition holds.
    let mut receiver = Receiver::new();
    assert_eq!(receiver.header(&header, &open(run)), Ok(()));
    assert!(receiver.receiving());
    assert_eq!(receiver.transfer(), Some(header));

    // Refused at the header, with nothing buffered and the stream's
    // transfer over: another run's clip, a stopped desk, no right, a peer
    // that is paused or stopped.
    let paused = peer(Availability::Unavailable, vec![Reason::Paused]);
    let stopped_peer = peer(Availability::Unavailable, vec![Reason::Stopped]);
    let stopped = Run {
        active: false,
        reason: RunReason::Chord,
        ..run
    };
    let cases = [
        (open(running(NEXT_EPOCH)), Reason::StaleEpoch),
        (open(stopped), Reason::Stopped),
        (
            Fence {
                authorized: false,
                ..open(run)
            },
            Reason::NotGranted,
        ),
        (
            Fence {
                peer: Some(&paused),
                ..open(run)
            },
            Reason::Paused,
        ),
        (
            Fence {
                peer: Some(&stopped_peer),
                ..open(run)
            },
            Reason::Stopped,
        ),
        // Over a relayed path this Mac does not allow (ADR 0455).
        (
            Fence {
                relayed: true,
                ..open(run)
            },
            Reason::RelayPath,
        ),
    ];
    for (fence, reason) in &cases {
        let mut receiver = Receiver::new();
        assert_eq!(
            receiver.header(&header, fence),
            Err(ClipError::Refused(*reason))
        );
        assert!(!receiver.receiving());
        assert_eq!(receiver.buffered(), 0);
        // Its chunks are refused unread, even once the fence opens.
        assert_eq!(
            receiver.chunk(chunks[0].clone(), &open(run)),
            Err(ClipError::NoTransfer)
        );
        assert_eq!(receiver.buffered(), 0);
    }
    // A chunk before any header is refused and buffers nothing.
    let mut receiver = Receiver::new();
    assert_eq!(
        receiver.chunk(chunks[0].clone(), &open(run)),
        Err(ClipError::NoTransfer)
    );
    assert_eq!(receiver.buffered(), 0);
    // A peer that is locked or busy, not paused or stopped, still gets its
    // clip through (its own gate is the sender's half).
    let locked = peer(Availability::PointerOnly, vec![Reason::Locked]);
    let mut receiver = Receiver::new();
    let fence = Fence {
        peer: Some(&locked),
        ..open(run)
    };
    assert_eq!(receiver.header(&header, &fence), Ok(()));
    // A relayed path passes once this Mac allows relaying.
    let mut receiver = Receiver::new();
    let fence = Fence {
        relayed: true,
        allow_relay: true,
        ..open(run)
    };
    assert_eq!(receiver.header(&header, &fence), Ok(()));

    // In flight: each fence that fails ends the transfer and drops what
    // was buffered. A run that stops (the chord, or a received
    // run.active = false), a new epoch, a lost right, a peer that pauses.
    for (fence, reason) in &cases {
        let mut receiver = Receiver::new();
        receiver.header(&header, &open(run)).unwrap();
        assert_eq!(receiver.chunk(chunks[0].clone(), &open(run)), Ok(None));
        assert_eq!(receiver.buffered(), 16);
        assert_eq!(
            receiver.chunk(chunks[1].clone(), fence),
            Err(ClipError::Refused(*reason))
        );
        assert_eq!(receiver.buffered(), 0);
        assert_eq!(
            receiver.chunk(chunks[2].clone(), &open(run)),
            Err(ClipError::NoTransfer)
        );
    }
    // A pause or an interruption stop on this Mac aborts it.
    let mut receiver = Receiver::new();
    receiver.header(&header, &open(run)).unwrap();
    receiver.chunk(chunks[0].clone(), &open(run)).unwrap();
    receiver.abort();
    assert_eq!(receiver.buffered(), 0);
    assert_eq!(
        receiver.chunk(chunks[1].clone(), &open(run)),
        Err(ClipError::NoTransfer)
    );
    // One transfer per stream: a second header ends it.
    let mut receiver = Receiver::new();
    receiver.header(&header, &open(run)).unwrap();
    assert_eq!(
        receiver.header(&header, &open(run)),
        Err(ClipError::SecondHeader)
    );
    assert!(!receiver.receiving());
    // Under the fence throughout, the clip arrives.
    let mut receiver = Receiver::new();
    receiver.header(&header, &open(run)).unwrap();
    let mut result = None;
    for chunk in chunks.clone() {
        result = receiver.chunk(chunk, &open(run)).unwrap();
    }
    assert_eq!(result, Some(value));

    // The sender's half: it exports only while it takes part, unlocked and
    // uncovered, sharing with the peer, to a peer that declared CLIP and
    // whose latest Status is AVAILABLE and grants this Mac the clipboard,
    // over a relayed path only to a peer that admits over one.
    let available = peer(Availability::Available, Vec::new());
    let gate = SendGate {
        enabled: true,
        run_active: true,
        stopped: false,
        locked: false,
        covered: false,
        granted: true,
        peer_features: Features::LOCK.with(Features::CLIP),
        peer: Some(&available),
        relayed: false,
    };
    assert!(gate.allows());
    // A Mac that does not share back, or an older Mac whose own clipboard
    // right is off, reports keyboard and mouse without the clipboard.
    let not_shared_back = PeerStatus {
        rights: Rights {
            clipboard: false,
            ..available.rights
        },
        ..available.clone()
    };
    let relays = PeerStatus {
        rights: Rights {
            relay: true,
            ..available.rights
        },
        ..available.clone()
    };
    assert!(
        SendGate {
            relayed: true,
            peer: Some(&relays),
            ..gate
        }
        .allows()
    );
    let closed = [
        SendGate {
            enabled: false,
            ..gate
        },
        SendGate {
            run_active: false,
            ..gate
        },
        SendGate {
            stopped: true,
            ..gate
        },
        SendGate {
            locked: true,
            ..gate
        },
        SendGate {
            covered: true,
            ..gate
        },
        SendGate {
            granted: false,
            ..gate
        },
        SendGate {
            peer_features: Features::LOCK,
            ..gate
        },
        SendGate { peer: None, ..gate },
        SendGate {
            peer: Some(&paused),
            ..gate
        },
        SendGate {
            peer: Some(&stopped_peer),
            ..gate
        },
        SendGate {
            peer: Some(&locked),
            ..gate
        },
        SendGate {
            peer: Some(&not_shared_back),
            ..gate
        },
        SendGate {
            relayed: true,
            ..gate
        },
    ];
    for (n, gate) in closed.iter().enumerate() {
        assert!(!gate.allows(), "case {n}");
    }

    // The helper runs only while this Mac takes part and shares with some
    // Mac it added.
    assert!(helper_wanted(true, true, false, true));
    assert!(!helper_wanted(false, true, false, true));
    assert!(!helper_wanted(true, false, false, true));
    assert!(!helper_wanted(true, true, true, true));
    assert!(!helper_wanted(true, true, false, false));
}
