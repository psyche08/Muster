//! The pipe between musterd and its pasteboard helper,
//! `muster-panel --desk-pasteboard` (ADR 0431): what each side sends, how
//! long each call may take, and the helper's request loop over any
//! [`Board`]. It needs no operating system, so its tests run on every host;
//! the helper's `NSPasteboard` is `macos::pasteboard` and musterd's side
//! `macos::pasteboard_client`.
//!
//! Every message is one frame: a `u32` big-endian length, then a tag byte
//! and the message's fields, big-endian. A clip travels in its `ClipPayload`
//! encoding (`muster_desk::clipboard::Clip::encode`), the one its desk
//! transfer carries, and is checked when it is decoded.
//!
//! musterd writes a [`Request`] to the helper's stdin and waits for the
//! [`Reply`] with its `id`; the helper answers each request in order on its
//! main thread. Before any request it announces itself with
//! [`Reply::Ready`]. Closing stdin stops the helper.
//!
//! The helper only adapts the pasteboard. What to read, whether a copy is
//! sent and the marker on a remote write are `muster_desk::clipboard`'s;
//! when to poll and how long to wait are the client's: it asks for the
//! change count every [`POLL_INTERVAL`], reads the board when it changed,
//! and gives every call [`DEADLINE`] (desk-and-displays §10: a stalled
//! pasteboard owner).

use std::io;
use std::time::Duration;

use muster_desk::clipboard::{self, Board, Clip, ClipError, Content, MAX_PAYLOAD, Read};

/// The helper's mode flag.
pub const FLAG: &str = "--desk-pasteboard";
/// Followed by a pasteboard name: the helper uses that named board instead
/// of the general one. Tests only.
pub const BOARD_FLAG: &str = "--board";
/// The protocol both sides speak; the helper announces it in
/// [`Reply::Ready`]. They ship in one bundle, so a mismatch is an
/// installation mid-upgrade.
pub const PROTOCOL: u32 = 1;
/// How often musterd asks for the change count.
pub const POLL_INTERVAL: Duration = Duration::from_millis(150);
/// How long one call may take, writing the request included. A call past
/// it means the helper's main thread is stuck on a pasteboard owner: the
/// helper is killed, and the transfer it was for is aborted.
pub const DEADLINE: Duration = Duration::from_secs(2);
/// How long [`Reply::Ready`] may take after the helper starts.
pub const READY_DEADLINE: Duration = Duration::from_secs(5);
/// How long a stopping helper has after its stdin closes before it is
/// killed.
pub const STOP_GRACE: Duration = Duration::from_millis(500);
/// The largest frame: an encoded clip and its few header bytes.
pub const MAX_FRAME: usize = MAX_PAYLOAD + 64;

const LENGTH_BYTES: usize = 4;

const COUNT: u8 = 0x01;
const READ: u8 = 0x02;
const WRITE: u8 = 0x03;
const READY: u8 = 0x80;
const COUNTED: u8 = 0x81;
const WAS_READ: u8 = 0x82;
const WROTE: u8 = 0x83;

const UNSUPPORTED: u8 = 0;
const EXCLUDED: u8 = 1;
const TOO_LARGE: u8 = 2;
const CLIP: u8 = 3;

/// What musterd asks the helper.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    /// The board's change count.
    Count,
    /// `clipboard::read` of the board.
    Read,
    /// A clip from another Mac, written with `clipboard::marked`.
    Write(Clip),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub id: u64,
    pub op: Op,
}

/// What the helper says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    /// The first frame, before any request.
    Ready {
        protocol: u32,
        pid: u32,
        /// The board's change count when the helper started.
        change: i64,
    },
    Count {
        id: u64,
        change: i64,
    },
    Read {
        id: u64,
        read: Read,
    },
    Wrote {
        id: u64,
        ok: bool,
        /// The board's change count after the write.
        change: i64,
    },
}

impl Reply {
    /// The request this answers; `None` for [`Reply::Ready`].
    pub fn id(&self) -> Option<u64> {
        match self {
            Reply::Ready { .. } => None,
            Reply::Count { id, .. } | Reply::Read { id, .. } | Reply::Wrote { id, .. } => Some(*id),
        }
    }
}

/// A frame that is not a message of this protocol. Diagnostic only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WireError {
    /// A length over [`MAX_FRAME`].
    TooLarge(usize),
    /// The message ends before its fields do, or goes on after them.
    Length,
    UnknownTag(u8),
    /// The clip in it is malformed or not one a desk sends.
    Clip(ClipError),
}

impl std::fmt::Display for WireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WireError::TooLarge(len) => write!(f, "a {len}-byte frame, over {MAX_FRAME}"),
            WireError::Length => f.write_str("a message of the wrong length"),
            WireError::UnknownTag(tag) => write!(f, "unknown message tag {tag:#04x}"),
            WireError::Clip(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for WireError {}

impl From<WireError> for io::Error {
    fn from(error: WireError) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidData, error)
    }
}

/// The body length a frame's prefix announces, if within [`MAX_FRAME`].
pub fn frame_len(prefix: [u8; LENGTH_BYTES]) -> Result<usize, WireError> {
    let len = u32::from_be_bytes(prefix) as usize;
    if len > MAX_FRAME {
        Err(WireError::TooLarge(len))
    } else {
        Ok(len)
    }
}

fn framed(body: Vec<u8>) -> Vec<u8> {
    let mut out = Vec::with_capacity(LENGTH_BYTES + body.len());
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    out.extend_from_slice(&body);
    out
}

/// A request as a whole frame.
pub fn encode_request(request: &Request) -> Vec<u8> {
    let (tag, clip) = match &request.op {
        Op::Count => (COUNT, None),
        Op::Read => (READ, None),
        Op::Write(clip) => (WRITE, Some(clip.encode())),
    };
    let mut body = vec![tag];
    body.extend_from_slice(&request.id.to_be_bytes());
    body.extend(clip.unwrap_or_default());
    framed(body)
}

/// A frame's body as a request.
pub fn decode_request(body: &[u8]) -> Result<Request, WireError> {
    let mut fields = Fields(body);
    let tag = fields.u8()?;
    let id = fields.u64()?;
    let op = match tag {
        COUNT => Op::Count,
        READ => Op::Read,
        WRITE => Op::Write(Clip::decode(fields.rest()).map_err(WireError::Clip)?),
        other => return Err(WireError::UnknownTag(other)),
    };
    fields.end()?;
    Ok(Request { id, op })
}

/// A reply as a whole frame.
pub fn encode_reply(reply: &Reply) -> Vec<u8> {
    let mut body = Vec::new();
    match reply {
        Reply::Ready {
            protocol,
            pid,
            change,
        } => {
            body.push(READY);
            body.extend_from_slice(&protocol.to_be_bytes());
            body.extend_from_slice(&pid.to_be_bytes());
            body.extend_from_slice(&change.to_be_bytes());
        }
        Reply::Count { id, change } => {
            body.push(COUNTED);
            body.extend_from_slice(&id.to_be_bytes());
            body.extend_from_slice(&change.to_be_bytes());
        }
        Reply::Read { id, read } => {
            body.push(WAS_READ);
            body.extend_from_slice(&id.to_be_bytes());
            body.extend_from_slice(&read.before.to_be_bytes());
            body.extend_from_slice(&read.after.to_be_bytes());
            match &read.content {
                Content::Unsupported => body.push(UNSUPPORTED),
                Content::Excluded => body.push(EXCLUDED),
                Content::TooLarge => body.push(TOO_LARGE),
                Content::Clip(clip) => {
                    body.push(CLIP);
                    body.extend(clip.encode());
                }
            }
        }
        Reply::Wrote { id, ok, change } => {
            body.push(WROTE);
            body.extend_from_slice(&id.to_be_bytes());
            body.push(u8::from(*ok));
            body.extend_from_slice(&change.to_be_bytes());
        }
    }
    framed(body)
}

/// A frame's body as a reply.
pub fn decode_reply(body: &[u8]) -> Result<Reply, WireError> {
    let mut fields = Fields(body);
    let reply = match fields.u8()? {
        READY => Reply::Ready {
            protocol: fields.u32()?,
            pid: fields.u32()?,
            change: fields.i64()?,
        },
        COUNTED => Reply::Count {
            id: fields.u64()?,
            change: fields.i64()?,
        },
        WAS_READ => {
            let id = fields.u64()?;
            let before = fields.i64()?;
            let after = fields.i64()?;
            let content = match fields.u8()? {
                UNSUPPORTED => Content::Unsupported,
                EXCLUDED => Content::Excluded,
                TOO_LARGE => Content::TooLarge,
                CLIP => Content::Clip(Clip::decode(fields.rest()).map_err(WireError::Clip)?),
                other => return Err(WireError::UnknownTag(other)),
            };
            Reply::Read {
                id,
                read: Read {
                    before,
                    after,
                    content,
                },
            }
        }
        WROTE => Reply::Wrote {
            id: fields.u64()?,
            ok: match fields.u8()? {
                0 => false,
                1 => true,
                _ => return Err(WireError::Length),
            },
            change: fields.i64()?,
        },
        other => return Err(WireError::UnknownTag(other)),
    };
    fields.end()?;
    Ok(reply)
}

/// Reads one frame's body; `None` when the stream ends between frames.
pub fn read_frame(input: &mut impl io::Read) -> io::Result<Option<Vec<u8>>> {
    let mut prefix = [0u8; LENGTH_BYTES];
    let mut got = 0;
    while got < LENGTH_BYTES {
        match input.read(&mut prefix[got..]) {
            Ok(0) if got == 0 => return Ok(None),
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => got += n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    let mut body = vec![0u8; frame_len(prefix)?];
    input.read_exact(&mut body)?;
    Ok(Some(body))
}

/// The helper's loop: announces itself, then answers each request on
/// `board` until `input` ends. A frame that is not a request ends it with
/// an error.
pub fn serve(
    board: &mut impl Board,
    pid: u32,
    input: &mut impl io::Read,
    output: &mut impl io::Write,
) -> io::Result<()> {
    let ready = Reply::Ready {
        protocol: PROTOCOL,
        pid,
        change: board.change_count(),
    };
    output.write_all(&encode_reply(&ready))?;
    output.flush()?;
    while let Some(body) = read_frame(input)? {
        let Request { id, op } = decode_request(&body)?;
        let reply = match op {
            Op::Count => Reply::Count {
                id,
                change: board.change_count(),
            },
            Op::Read => Reply::Read {
                id,
                read: clipboard::read(board),
            },
            Op::Write(clip) => {
                let ok = board.write(&clipboard::marked(&clip));
                Reply::Wrote {
                    id,
                    ok,
                    change: board.change_count(),
                }
            }
        };
        output.write_all(&encode_reply(&reply))?;
        output.flush()?;
    }
    Ok(())
}

/// Big-endian fields of one message body.
struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N], WireError> {
        let (head, tail) = self.0.split_first_chunk::<N>().ok_or(WireError::Length)?;
        self.0 = tail;
        Ok(*head)
    }

    fn u8(&mut self) -> Result<u8, WireError> {
        Ok(self.take::<1>()?[0])
    }

    fn u32(&mut self) -> Result<u32, WireError> {
        self.take().map(u32::from_be_bytes)
    }

    fn u64(&mut self) -> Result<u64, WireError> {
        self.take().map(u64::from_be_bytes)
    }

    fn i64(&mut self) -> Result<i64, WireError> {
        self.take().map(i64::from_be_bytes)
    }

    /// Everything left: the trailing clip.
    fn rest(&mut self) -> &'a [u8] {
        std::mem::take(&mut self.0)
    }

    fn end(&self) -> Result<(), WireError> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(WireError::Length)
        }
    }
}

#[cfg(test)]
mod tests {
    use muster_desk::clipboard::{HTML, Item, REMOTE_MARKER, Representation, STRING};

    use super::*;

    /// A board of whole items; every write changes it.
    #[derive(Default)]
    struct Memory {
        change: i64,
        items: Vec<Item>,
    }

    impl Board for Memory {
        fn change_count(&mut self) -> i64 {
            self.change
        }

        fn types(&mut self) -> Vec<String> {
            Vec::new()
        }

        fn item_count(&mut self) -> usize {
            self.items.len()
        }

        fn item_types(&mut self, item: usize) -> Vec<String> {
            self.items.get(item).map_or_else(Vec::new, |item| {
                item.representations.iter().map(|r| r.uti.clone()).collect()
            })
        }

        fn data(&mut self, item: usize, uti: &str) -> Option<Vec<u8>> {
            self.items.get(item)?.get(uti).map(<[u8]>::to_vec)
        }

        fn write(&mut self, items: &[Item]) -> bool {
            self.change += 1;
            self.items = items.to_vec();
            true
        }
    }

    fn rich() -> Clip {
        Clip::new(vec![
            Item::new(vec![
                Representation::new(STRING, "中文 hello 🌏"),
                Representation::new(HTML, "<b>hello</b>"),
            ]),
            Item::new(vec![Representation::new(STRING, "")]),
        ])
    }

    fn body(frame: &[u8]) -> &[u8] {
        let len = frame_len(frame[..4].try_into().unwrap()).unwrap();
        assert_eq!(frame.len(), 4 + len);
        &frame[4..]
    }

    #[test]
    fn messages_round_trip() {
        for op in [Op::Count, Op::Read, Op::Write(rich())] {
            let request = Request { id: 7, op };
            let frame = encode_request(&request);
            assert_eq!(decode_request(body(&frame)), Ok(request));
        }
        let replies = [
            Reply::Ready {
                protocol: PROTOCOL,
                pid: 42,
                change: -1,
            },
            Reply::Count { id: 1, change: 9 },
            Reply::Wrote {
                id: 2,
                ok: true,
                change: 10,
            },
            Reply::Wrote {
                id: 3,
                ok: false,
                change: 10,
            },
        ]
        .into_iter()
        .chain(
            [
                Content::Unsupported,
                Content::Excluded,
                Content::TooLarge,
                Content::Clip(rich()),
            ]
            .into_iter()
            .map(|content| Reply::Read {
                id: 4,
                read: Read {
                    before: 5,
                    after: 6,
                    content,
                },
            }),
        );
        for reply in replies {
            let frame = encode_reply(&reply);
            assert_eq!(decode_reply(body(&frame)), Ok(reply));
        }
    }

    #[test]
    fn malformed_frames_are_refused() {
        assert_eq!(
            frame_len(((MAX_FRAME + 1) as u32).to_be_bytes()),
            Err(WireError::TooLarge(MAX_FRAME + 1))
        );
        assert_eq!(decode_request(&[COUNT, 0, 0]), Err(WireError::Length));
        let mut long = body(&encode_request(&Request {
            id: 1,
            op: Op::Count,
        }))
        .to_vec();
        long.push(0);
        assert_eq!(decode_request(&long), Err(WireError::Length));
        assert_eq!(decode_request(&[9; 9]), Err(WireError::UnknownTag(9)));
        assert_eq!(decode_reply(&[COUNTED, 1]), Err(WireError::Length));
        // A clip a desk never sends is refused on the pipe too.
        let file = Clip::new(vec![Item::new(vec![Representation::new(
            "public.file-url",
            "file:///tmp/a",
        )])]);
        let frame = encode_request(&Request {
            id: 1,
            op: Op::Write(file),
        });
        assert!(matches!(
            decode_request(body(&frame)),
            Err(WireError::Clip(ClipError::Unsupported(_)))
        ));
        // A stream that ends inside a frame is an error; between frames it
        // is the end.
        let frame = encode_request(&Request {
            id: 1,
            op: Op::Read,
        });
        assert!(read_frame(&mut &frame[..frame.len() - 1]).is_err());
        assert!(read_frame(&mut &frame[..2]).is_err());
        assert_eq!(read_frame(&mut &[][..]).unwrap(), None);
        let mut both = frame.clone();
        both.extend(&frame);
        let mut input = &both[..];
        assert!(read_frame(&mut input).unwrap().is_some());
        assert!(read_frame(&mut input).unwrap().is_some());
        assert_eq!(read_frame(&mut input).unwrap(), None);
    }

    #[test]
    fn the_helper_loop_reads_writes_and_marks() {
        let mut board = Memory::default();
        board.write(&rich().items);
        let mut input = Vec::new();
        for (id, op) in [
            (1, Op::Count),
            (2, Op::Read),
            (3, Op::Write(rich())),
            (4, Op::Read),
        ] {
            input.extend(encode_request(&Request { id, op }));
        }
        let mut output = Vec::new();
        serve(&mut board, 42, &mut &input[..], &mut output).unwrap();

        let mut output = &output[..];
        let mut next = || decode_reply(&read_frame(&mut output).unwrap().unwrap()).unwrap();
        assert_eq!(
            next(),
            Reply::Ready {
                protocol: PROTOCOL,
                pid: 42,
                change: 1
            }
        );
        assert_eq!(next(), Reply::Count { id: 1, change: 1 });
        assert_eq!(
            next(),
            Reply::Read {
                id: 2,
                read: Read {
                    before: 1,
                    after: 1,
                    content: Content::Clip(rich()),
                },
            }
        );
        assert_eq!(
            next(),
            Reply::Wrote {
                id: 3,
                ok: true,
                change: 2
            }
        );
        // The write carried the remote marker, so the board reads as
        // excluded.
        assert_eq!(board.items[0].get(REMOTE_MARKER), Some(&[1u8][..]));
        assert!(matches!(
            next(),
            Reply::Read {
                id: 4,
                read: Read {
                    content: Content::Excluded,
                    ..
                }
            }
        ));
        assert_eq!(read_frame(&mut output).unwrap(), None);

        // A frame that is not a request ends the loop with an error.
        let mut garbage = &[0, 0, 0, 1, 0x7f][..];
        assert!(serve(&mut board, 42, &mut garbage, &mut Vec::new()).is_err());
    }
}
