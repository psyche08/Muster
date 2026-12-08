//! Incremental JSONL reading shared by the viewers: remember the byte
//! offset, read what was appended, keep a partial trailing line for the next
//! round, and hand each complete record to the provider's parser with the
//! offset it started at (which becomes the message id).
//!
//! A log written as a stream of Zstandard frames (DeepSeek Harness) is read
//! the same way, one complete frame at a time: offsets are then positions in
//! the decoded stream, and a frame still being written waits for the next
//! round.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde_json::Value;

/// Records larger than this are skipped rather than buffered forever.
const MAX_RECORD: usize = 16 * 1024 * 1024;

pub struct Tail {
    path: PathBuf,
    /// How far the file was read: always at a frame boundary for frames.
    offset: u64,
    partial: Vec<u8>,
    dropping: bool,
    /// `Some` when the file is a stream of Zstandard frames (boxed: the
    /// decoder is large and most tails are plain).
    frames: Option<Box<Frames>>,
}

/// The decoded side of a stream of Zstandard frames.
struct Frames {
    decoder: ruzstd::decoding::FrameDecoder,
    /// How many decoded bytes the frames read so far hold.
    decoded: u64,
}

impl Frames {
    /// Decodes the complete frames at the start of `input`: their content,
    /// and how many bytes of `input` they took. A frame that does not decode
    /// (one still being written) and everything after it are left for later.
    fn decode(&mut self, mut input: &[u8]) -> (Vec<u8>, usize) {
        use ruzstd::decoding::BlockDecodingStrategy;
        use ruzstd::decoding::errors::{FrameDecoderError, ReadFrameHeaderError};
        let mut out = Vec::new();
        let mut used = 0;
        while !input.is_empty() {
            let mut frame = input;
            match self.decoder.reset(&mut frame) {
                Ok(()) => {}
                // Skippable frames: magic, length, then that many bytes.
                Err(FrameDecoderError::ReadFrameHeaderError(ReadFrameHeaderError::SkipFrame {
                    length,
                    ..
                })) => {
                    let skip = 8 + length as usize;
                    if input.len() < skip {
                        break;
                    }
                    input = &input[skip..];
                    used += skip;
                    continue;
                }
                Err(_) => break,
            }
            if !matches!(
                self.decoder
                    .decode_blocks(&mut frame, BlockDecodingStrategy::All),
                Ok(true)
            ) {
                break;
            }
            let Some(content) = self.decoder.collect() else {
                break;
            };
            out.extend_from_slice(&content);
            used += input.len() - frame.len();
            input = frame;
        }
        self.decoded += out.len() as u64;
        (out, used)
    }
}

impl Tail {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            offset: 0,
            partial: Vec::new(),
            dropping: false,
            frames: None,
        }
    }

    /// A log written as a stream of Zstandard frames.
    pub fn zstd(path: impl Into<PathBuf>) -> Self {
        Self {
            frames: Some(Box::new(Frames {
                decoder: ruzstd::decoding::FrameDecoder::new(),
                decoded: 0,
            })),
            ..Self::new(path)
        }
    }

    /// The tail of a log, decoding its frames when its name says it is
    /// compressed ([`compressed`]).
    pub fn open(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        if compressed(&path) {
            Self::zstd(path)
        } else {
            Self::new(path)
        }
    }

    /// A tail that starts at the current end of a log: only frames or
    /// lines written after this count (their offsets then start at 0 in the
    /// decoded stream of a compressed log).
    pub fn from_end(path: &Path) -> std::io::Result<Self> {
        let mut tail = Self::open(path);
        tail.offset = std::fs::metadata(path)?.len();
        Ok(tail)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn offset(&self) -> u64 {
        self.offset
    }

    /// Reads whatever was appended since the last call. If the file shrank
    /// (rewritten), starts over from the beginning and reports `truncated`.
    pub fn read(&mut self) -> std::io::Result<Read1> {
        let mut file = std::fs::File::open(&self.path)?;
        let len = file.metadata()?.len();
        let mut truncated = false;
        if len < self.offset {
            self.offset = 0;
            self.partial.clear();
            self.dropping = false;
            if let Some(frames) = &mut self.frames {
                frames.decoded = 0;
            }
            truncated = true;
        }
        let mut records = Vec::new();
        if len == self.offset {
            return Ok(Read1 { records, truncated });
        }
        file.seek(SeekFrom::Start(self.offset))?;
        let mut buf = Vec::with_capacity((len - self.offset).min(4 << 20) as usize);
        file.take(len - self.offset).read_to_end(&mut buf)?;
        // Where `buf` starts in the stream the offsets count: the file, or
        // the decoded frames.
        let (start, read) = match &mut self.frames {
            None => (self.offset, buf.len()),
            Some(frames) => {
                let start = frames.decoded;
                let (decoded, used) = frames.decode(&buf);
                buf = decoded;
                (start, used)
            }
        };
        let mut line_start_offset = start - self.partial.len() as u64;
        let mut consumed = 0usize;
        for (i, byte) in buf.iter().enumerate() {
            if *byte != b'\n' {
                continue;
            }
            let chunk = &buf[consumed..i];
            if self.dropping {
                self.dropping = false;
            } else {
                let mut line = std::mem::take(&mut self.partial);
                line.extend_from_slice(chunk);
                let record_offset = line_start_offset;
                if let Ok(text) = std::str::from_utf8(&line) {
                    let text = text.trim();
                    if !text.is_empty()
                        && let Ok(value) = serde_json::from_str::<Value>(text)
                    {
                        records.push((record_offset, value));
                    }
                }
            }
            consumed = i + 1;
            line_start_offset = start + consumed as u64;
        }
        if consumed < buf.len() {
            if self.dropping {
                // keep dropping until the newline
            } else if self.partial.len() + (buf.len() - consumed) > MAX_RECORD {
                self.partial.clear();
                self.dropping = true;
            } else {
                self.partial.extend_from_slice(&buf[consumed..]);
            }
        }
        self.offset += read as u64;
        Ok(Read1 { records, truncated })
    }
}

/// The first record of a log, read from at most its first `limit` bytes: a
/// plain JSONL file's first line, or the first line of a stream of
/// Zstandard frames (`zstd`). `None` when it is not there yet.
pub fn first_record(path: &Path, zstd: bool, limit: u64) -> Option<Value> {
    let mut head = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(limit)
        .read_to_end(&mut head)
        .ok()?;
    if zstd {
        let mut frames = Frames {
            decoder: ruzstd::decoding::FrameDecoder::new(),
            decoded: 0,
        };
        head = frames.decode(&head).0;
    }
    let line = &head[..head.iter().position(|b| *b == b'\n')?];
    serde_json::from_slice(line).ok()
}

/// The decoded bytes of a stream of Zstandard frames, read a bounded chunk
/// of the file at a time, for a reader that goes through a whole log once
/// (search). A frame still being written ends the stream.
pub struct FrameReader<R> {
    input: R,
    frames: Frames,
    /// Compressed bytes read but not yet a complete frame.
    pending: Vec<u8>,
    out: Vec<u8>,
    at: usize,
    ended: bool,
}

impl<R: Read> FrameReader<R> {
    const CHUNK: usize = 1 << 20;

    pub fn new(input: R) -> Self {
        Self {
            input,
            frames: Frames {
                decoder: ruzstd::decoding::FrameDecoder::new(),
                decoded: 0,
            },
            pending: Vec::new(),
            out: Vec::new(),
            at: 0,
            ended: false,
        }
    }
}

impl<R: Read> Read for FrameReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        while self.at == self.out.len() {
            if self.ended {
                return Ok(0);
            }
            let start = self.pending.len();
            self.pending.resize(start + Self::CHUNK, 0);
            let n = self.input.read(&mut self.pending[start..])?;
            self.pending.truncate(start + n);
            self.ended = n == 0;
            let (decoded, used) = self.frames.decode(&self.pending);
            self.pending.drain(..used);
            if self.pending.len() > MAX_RECORD * 4 {
                // A frame this large is not one a session log writes.
                self.ended = true;
            }
            self.out = decoded;
            self.at = 0;
        }
        let n = buf.len().min(self.out.len() - self.at);
        buf[..n].copy_from_slice(&self.out[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

/// Whether a log's name says it is a stream of Zstandard frames: DeepSeek
/// Harness writes `.jsonl.zstd`, Codex compresses a finished rollout to
/// `.jsonl.zst`.
pub fn compressed(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "zst" || e == "zstd")
}

/// A whole log read front to back with bounded memory: a compressed one is
/// decoded block by block, frame after frame, so reading its head or
/// streaming it once never holds the whole file. A frame that does not
/// decode (one still being written) ends the stream.
pub fn reader(path: &Path) -> std::io::Result<Box<dyn Read>> {
    let file = std::io::BufReader::new(std::fs::File::open(path)?);
    Ok(if compressed(path) {
        Box::new(Decoded {
            frame: ruzstd::decoding::StreamingDecoder::new(file).ok(),
        })
    } else {
        Box::new(file)
    })
}

type Frame = ruzstd::decoding::StreamingDecoder<
    std::io::BufReader<std::fs::File>,
    ruzstd::decoding::FrameDecoder,
>;

/// The decoded bytes of consecutive Zstandard frames, decoded as they are
/// read.
struct Decoded {
    frame: Option<Frame>,
}

impl Read for Decoded {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        loop {
            let Some(frame) = self.frame.as_mut() else {
                return Ok(0);
            };
            match frame.read(buf) {
                Ok(0) if !buf.is_empty() => {
                    // This frame is done; the next one, if any, follows.
                    let source = self.frame.take().expect("a frame").into_inner();
                    self.frame = ruzstd::decoding::StreamingDecoder::new(source).ok();
                }
                Ok(n) => return Ok(n),
                Err(_) => {
                    self.frame = None;
                    return Ok(0);
                }
            }
        }
    }
}

pub struct Read1 {
    /// (byte offset of the record's first byte, the parsed record)
    pub records: Vec<(u64, Value)>,
    pub truncated: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn reads_incrementally_and_keeps_partial_lines() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(b"{\"a\":1}\n{\"a\":2}\n{\"a\":").unwrap();
        let mut tail = Tail::new(&path);
        let r = tail.read().unwrap();
        assert_eq!(r.records.len(), 2);
        assert_eq!(r.records[0].0, 0);
        assert_eq!(r.records[1].0, 8);
        f.write_all(b"3}\n").unwrap();
        let r = tail.read().unwrap();
        assert_eq!(r.records.len(), 1);
        assert_eq!(r.records[0].0, 16);
        assert_eq!(r.records[0].1["a"], 3);
        assert!(tail.read().unwrap().records.is_empty());
        // Rewritten shorter: start over.
        std::fs::write(&path, b"{\"b\":1}\n").unwrap();
        let r = tail.read().unwrap();
        assert!(r.truncated);
        assert_eq!(r.records.len(), 1);
        assert_eq!(r.records[0].1["b"], 1);
    }

    fn frame(text: &str) -> Vec<u8> {
        use ruzstd::encoding::{CompressionLevel, compress_to_vec};
        compress_to_vec(text.as_bytes(), CompressionLevel::Fastest)
    }

    /// Each flush of a DeepSeek Harness log is one frame; offsets count the
    /// decoded stream, and a frame still being written waits.
    #[test]
    fn reads_zstd_frames_as_they_complete() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.v4.jsonl.zstd");
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(&frame("{\"a\":1}\n{\"a\":2}\n")).unwrap();
        // A skippable frame between them is passed over.
        f.write_all(&[0x50, 0x2a, 0x4d, 0x18, 3, 0, 0, 0, 9, 9, 9])
            .unwrap();
        let third = frame("{\"a\":3}\n");
        f.write_all(&third[..third.len() - 2]).unwrap();
        let mut tail = Tail::zstd(&path);
        let r = tail.read().unwrap();
        assert_eq!(r.records.len(), 2);
        assert_eq!((r.records[0].0, r.records[1].0), (0, 8));
        f.write_all(&third[third.len() - 2..]).unwrap();
        let r = tail.read().unwrap();
        assert_eq!(r.records.len(), 1);
        assert_eq!(r.records[0].0, 16);
        assert_eq!(r.records[0].1["a"], 3);
        assert!(tail.read().unwrap().records.is_empty());
        // A record split across two frames is one record.
        f.write_all(&frame("{\"a\":")).unwrap();
        assert!(tail.read().unwrap().records.is_empty());
        f.write_all(&frame("4}\n")).unwrap();
        let r = tail.read().unwrap();
        assert_eq!((r.records[0].0, &r.records[0].1["a"]), (24, &4.into()));
        // Rewritten shorter: start over in the decoded stream too.
        std::fs::write(&path, frame("{\"b\":1}\n")).unwrap();
        let r = tail.read().unwrap();
        assert!(r.truncated);
        assert_eq!((r.records[0].0, &r.records[0].1["b"]), (0, &1.into()));
    }

    /// Search reads a whole log once: the same decoded stream, frames split
    /// across reads, and nothing from a frame still being written.
    #[test]
    fn frame_reader_streams_complete_frames() {
        let mut log = frame("{\"a\":1}\n");
        log.extend_from_slice(&[0x50, 0x2a, 0x4d, 0x18, 3, 0, 0, 0, 9, 9, 9]);
        // Barely compressible, so its frame spans several reads.
        let mut seed = 7_u32;
        let body: String = (0..3 << 20)
            .map(|_| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                char::from(b"0123456789abcdef"[(seed >> 16) as usize % 16])
            })
            .collect();
        log.extend(frame(&format!("{{\"a\":\"{body}\"}}\n")));
        let last = frame("{\"a\":3}\n");
        log.extend_from_slice(&last[..last.len() - 2]);
        let mut text = String::new();
        FrameReader::new(&log[..])
            .read_to_string(&mut text)
            .unwrap();
        assert_eq!(text, format!("{{\"a\":1}}\n{{\"a\":\"{body}\"}}\n"));
    }

    /// Codex compresses a finished rollout into one frame named `.jsonl.zst`:
    /// it streams like a plain log, frame after frame, and a tail from its
    /// end sees only what is appended.
    #[test]
    fn compressed_rollouts_stream_and_tail_from_their_end() {
        let dir = tempfile::tempdir().unwrap();
        let plain = dir.path().join("rollout-example.jsonl");
        let packed = dir.path().join("rollout-example.jsonl.zst");
        std::fs::write(&plain, "{\"a\":1}\n").unwrap();
        let mut log = frame("{\"a\":1}\n{\"a\":");
        log.extend(frame("2}\n"));
        std::fs::write(&packed, &log).unwrap();
        assert!(compressed(&packed) && !compressed(&plain));
        let mut text = String::new();
        reader(&packed).unwrap().read_to_string(&mut text).unwrap();
        assert_eq!(text, "{\"a\":1}\n{\"a\":2}\n");
        let mut text = String::new();
        reader(&plain).unwrap().read_to_string(&mut text).unwrap();
        assert_eq!(text, "{\"a\":1}\n");

        let mut tail = Tail::open(&packed);
        assert_eq!(tail.read().unwrap().records.len(), 2);
        let mut tail = Tail::from_end(&packed).unwrap();
        assert!(tail.read().unwrap().records.is_empty());
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&packed)
            .unwrap();
        f.write_all(&frame("{\"a\":3}\n")).unwrap();
        let r = tail.read().unwrap();
        assert_eq!(r.records.len(), 1);
        assert_eq!(r.records[0].1["a"], 3);
    }
}
