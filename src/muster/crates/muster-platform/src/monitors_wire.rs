//! The pipe between musterd and its monitors helper,
//! `muster-panel --monitors` (ADR 0432): what each side sends, how long each
//! operation may take, and how answers become the typed values
//! `muster-monitors` decides with. It needs no operating system, so its tests
//! run on every host; the helper is `macos::monitors_helper` and musterd's
//! side `macos::monitors_client`.
//!
//! One JSON object per line. musterd writes [`Request`]s to the helper's
//! stdin; the helper writes a [`Reply`] for every request (matched by `id`,
//! in any order) and unsolicited [`Event`]s to its stdout. Closing stdin
//! stops the helper.
//!
//! Where each operation runs in the helper:
//!
//! - [`Op::Ping`] is answered by the helper's **main thread**, so its echo
//!   measures whether that thread still turns. musterd pings every
//!   [`PING_INTERVAL`] and kills the helper when an echo misses
//!   [`PING_DEADLINE`].
//! - [`Op::List`], DisplayServices and gamma reads and writes run on the
//!   main thread too.
//! - DDC/CI reads and writes run on the helper's one serial DDC worker
//!   thread. Each has a deadline ([`Op::deadline`]): its own scheduled sleeps
//!   plus [`DEADLINE_SLACK`]. A DDC operation past it is answered with
//!   [`Failure::Deadline`], and the display it was for gets
//!   [`Refusal::Wedged`] until the helper restarts; the helper is not killed,
//!   so software levels on the other displays survive.
//!
//! The helper reports every DDC/I2C transaction as an [`Event::Ddc`] record
//! with a monotonic and a wall-clock time, the display UUID, read or write,
//! and the result (desk-and-displays §7.2); musterd logs each one.

use std::time::Duration;

use muster_monitors::control::{Caps, Failure, Method, Write, WriteResult};
use muster_monitors::ddc::{self, ReplyError};
use muster_monitors::inventory::{DisplayRecord, Size};
use muster_monitors::quiet::Screen;
use muster_monitors::restore::{Hardware, Written};
use serde::{Deserialize, Serialize};

/// The helper's mode flag.
pub const FLAG: &str = "--monitors";
/// The protocol both sides speak; the helper announces it in
/// [`Event::Ready`]. They ship in one bundle, so a mismatch is an
/// installation mid-upgrade.
pub const PROTOCOL: u32 = 1;
/// How often musterd pings the helper's main thread.
pub const PING_INTERVAL: Duration = Duration::from_secs(1);
/// How long an echo may take before musterd kills the helper.
pub const PING_DEADLINE: Duration = Duration::from_secs(2);
/// The ping deadline while a display configuration request (slice S14) runs
/// on the helper's main thread.
pub const CONFIGURATION_PING_DEADLINE: Duration = Duration::from_secs(10);
/// How long [`Event::Ready`] may take after the helper starts.
pub const READY_DEADLINE: Duration = Duration::from_secs(5);
/// How long a stopping helper has after its stdin closes before it is killed
/// (desk-and-displays §7.4).
pub const STOP_GRACE: Duration = Duration::from_millis(300);
/// What a helper operation may take beyond its own scheduled sleeps.
pub const DEADLINE_SLACK: Duration = Duration::from_secs(2);
/// Attempts of a DDC read outside a verification: a display that was asleep
/// or changing mode answers the second request.
pub const DDC_READ_ATTEMPTS: u32 = 2;
/// The pause between two attempts of a DDC read.
pub const DDC_RETRY_GAP: Duration = Duration::from_millis(60);
/// How many displays the helper describes at most.
pub const MAX_DISPLAYS: usize = 32;

/// One request from musterd.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Request {
    /// Chosen by musterd; the reply carries it back.
    pub id: u64,
    pub op: Op,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    /// Echoed by the helper's main thread: [`Body::Pong`].
    Ping,
    /// Every online display, with DisplayServices levels read again and no
    /// DDC traffic: [`Body::Displays`].
    List,
    /// One display's level by `method`: DisplayServices or DDC (the
    /// display's hardware level), or gamma (the software scale in effect).
    /// [`Body::Read`].
    Read { uuid: String, method: Method },
    /// Sets a level and, when `verify`, reads it back the way
    /// [`Method::verify`] says. [`Body::Wrote`].
    Write {
        uuid: String,
        value: Value,
        verify: bool,
    },
}

/// What a write sets.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Value {
    DisplayServices(f32),
    /// A DDC level as a fraction; the helper turns it into the display's raw
    /// value with [`ddc::raw_for`], reading the maximum first if it has none.
    Ddc(f32),
    /// An exact DDC raw value, as a restore record saved it.
    DdcRaw(u16),
    /// A software scale on top of the live ColorSync table.
    Gamma(f32),
}

impl Value {
    pub fn method(self) -> Method {
        match self {
            Value::DisplayServices(_) => Method::DisplayServices,
            Value::Ddc(_) | Value::DdcRaw(_) => Method::Ddc,
            Value::Gamma(_) => Method::Gamma,
        }
    }

    /// The value of a controller [`Write`].
    pub fn of_write(write: &Write) -> Value {
        match write.method {
            Method::DisplayServices => Value::DisplayServices(write.level),
            Method::Ddc => Value::Ddc(write.level),
            Method::Gamma => Value::Gamma(write.level),
        }
    }

    /// The value of a run's [`Hardware`] step.
    pub fn of_hardware(hardware: Hardware) -> Value {
        match hardware {
            Hardware::DisplayServices(level) => Value::DisplayServices(level),
            Hardware::Ddc { raw, .. } => Value::DdcRaw(raw),
        }
    }

    /// Whether the value is one the helper accepts.
    pub fn valid(self) -> bool {
        match self {
            Value::DisplayServices(level) | Value::Ddc(level) | Value::Gamma(level) => {
                muster_monitors::valid_level(level)
            }
            Value::DdcRaw(_) => true,
        }
    }
}

/// The sleeps of one DDC request with a reply: the reply delay.
fn ddc_attempt() -> Duration {
    ddc::REPLY_DELAY
}

/// The scheduled sleeps of a DDC read with its retries.
fn ddc_read() -> Duration {
    ddc_attempt() * DDC_READ_ATTEMPTS + DDC_RETRY_GAP * DDC_READ_ATTEMPTS.saturating_sub(1)
}

impl Op {
    /// Whether the helper's DDC worker runs it.
    pub fn uses_ddc(&self) -> bool {
        match self {
            Op::Read { method, .. } => *method == Method::Ddc,
            Op::Write { value, .. } => value.method() == Method::Ddc,
            Op::Ping | Op::List => false,
        }
    }

    /// The operation's own scheduled sleeps in the helper: the reply delay
    /// and retries of a DDC read, and the read-back intervals of a verified
    /// write.
    pub fn scheduled(&self) -> Duration {
        match self {
            Op::Ping | Op::List => Duration::ZERO,
            Op::Read { method, .. } => match method {
                Method::Ddc => ddc_read(),
                Method::DisplayServices | Method::Gamma => Duration::ZERO,
            },
            Op::Write { value, verify, .. } => {
                let method = value.method();
                let check = method.verify();
                let mut sleeps = if *verify {
                    let per_read = match method {
                        Method::Ddc => check.interval + ddc_attempt(),
                        Method::DisplayServices | Method::Gamma => check.interval,
                    };
                    per_read * u32::from(check.reads)
                } else {
                    Duration::ZERO
                };
                // A level needs the display's maximum, which may take a read.
                if let Value::Ddc(_) = value {
                    sleeps += ddc_read();
                }
                sleeps
            }
        }
    }

    /// How long the helper lets the operation run: [`Op::scheduled`] plus
    /// [`DEADLINE_SLACK`]. A DDC operation past it fails with
    /// [`Failure::Deadline`] (desk-and-displays §7.2).
    pub fn deadline(&self) -> Duration {
        self.scheduled() + DEADLINE_SLACK
    }

    /// The display the operation is for.
    pub fn uuid(&self) -> Option<&str> {
        match self {
            Op::Read { uuid, .. } | Op::Write { uuid, .. } => Some(uuid),
            Op::Ping | Op::List => None,
        }
    }

    /// Whether the helper accepts the request: a valid UUID and level.
    pub fn valid(&self) -> bool {
        match self {
            Op::Ping | Op::List => true,
            Op::Read { uuid, .. } => muster_monitors::valid_uuid(uuid),
            Op::Write { uuid, value, .. } => muster_monitors::valid_uuid(uuid) && value.valid(),
        }
    }
}

/// The answer to one request.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reply {
    pub id: u64,
    pub body: Body,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Body {
    Pong,
    Displays(Vec<Display>),
    Read(Read),
    /// The write was made; `read` is the last read-back, if any.
    Wrote {
        wrote: Wrote,
        read: Option<Read>,
    },
    /// The operation ran and failed.
    Failed(Failure),
    /// The operation was not run.
    Refused(Refusal),
}

/// A level read from a display.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Read {
    DisplayServices(f32),
    Ddc {
        current: u16,
        maximum: u16,
    },
    /// The software scale in effect: the live table's peak over the table it
    /// scaled, or 1.0 where the helper has applied none.
    Gamma(f32),
}

impl Read {
    /// The level as a fraction.
    pub fn level(self) -> f32 {
        match self {
            Read::DisplayServices(level) | Read::Gamma(level) => level,
            Read::Ddc { current, maximum } => ddc::Reading { current, maximum }.level(),
        }
    }

    /// The hardware level a run saves ([`muster_monitors::restore::Answer::Hardware`]).
    pub fn hardware(self) -> Option<Hardware> {
        match self {
            Read::DisplayServices(level) => {
                muster_monitors::valid_level(level).then_some(Hardware::DisplayServices(level))
            }
            Read::Ddc { current, maximum } => {
                (maximum > 0 && current <= maximum).then_some(Hardware::Ddc {
                    raw: current,
                    max: maximum,
                })
            }
            Read::Gamma(_) => None,
        }
    }
}

/// How a write ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wrote {
    /// The call succeeded and no read-back was asked for (a preview).
    Applied,
    /// Read back as written.
    Verified,
    /// Written, but no read-back matched.
    Unverified,
}

/// Why the helper did not run an operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    /// No online display has the UUID.
    UnknownDisplay,
    /// The display has no such control: no DisplayServices, no DDC/CI
    /// channel or no gamma table.
    NoControl,
    /// An earlier DDC operation on the display passed its deadline and never
    /// returned; DDC stays off for it until the helper restarts.
    Wedged,
    /// The request did not parse or carried an invalid UUID or level.
    BadRequest,
}

/// One online display as the helper describes it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Display {
    pub uuid: String,
    /// `CGDirectDisplayID`, the live handle.
    pub id: u32,
    /// `NSScreen.localizedName`, when the display has a screen.
    pub name: Option<String>,
    pub built_in: bool,
    pub main: bool,
    pub active: bool,
    pub asleep: bool,
    /// Width and height in points.
    pub points: [u32; 2],
    /// Width and height in pixels.
    pub pixels: [u32; 2],
    /// 0 when unreported.
    pub refresh_hz: f32,
    /// Width and height in millimetres; 0 when unreported.
    pub physical_mm: [u32; 2],
    /// DisplayServices can change it.
    pub display_services: bool,
    /// A DDC/CI channel was found for it (no DDC request was sent).
    pub ddc: bool,
    /// It has a gamma table.
    pub gamma: bool,
    /// The DisplayServices level, read for this list.
    pub level: Option<f32>,
}

impl Display {
    /// The record `muster-monitors::inventory` keeps.
    pub fn record(&self) -> DisplayRecord {
        let size = |[width, height]: [u32; 2]| Size { width, height };
        DisplayRecord {
            uuid: self.uuid.clone(),
            id: self.id,
            name: self
                .name
                .as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned),
            built_in: self.built_in,
            main: self.main,
            active: self.active,
            asleep: self.asleep,
            points: size(self.points),
            pixels: size(self.pixels),
            refresh_hz: if self.refresh_hz.is_finite() {
                self.refresh_hz.max(0.0)
            } else {
                0.0
            },
            physical_mm: size(self.physical_mm),
        }
    }

    /// What the controller may use on it.
    pub fn caps(&self) -> Caps {
        Caps {
            display_services: self.display_services,
            ddc: self.ddc,
            gamma: self.gamma,
        }
    }

    /// The DisplayServices level, when it is a valid fraction.
    pub fn level(&self) -> Option<f32> {
        self.level
            .filter(|level| muster_monitors::valid_level(*level))
    }

    /// The display as [`muster_monitors::quiet::Signal::Screens`] wants it.
    pub fn screen(&self) -> Screen {
        Screen {
            id: self.id,
            uuid: self.uuid.clone(),
            awake: !self.asleep,
        }
    }
}

/// Something the helper reports on its own.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Event {
    /// The helper is serving requests.
    Ready {
        protocol: u32,
        pid: u32,
        /// The reconfiguration callback is registered.
        watching: bool,
        /// DisplayServices could be loaded.
        display_services: bool,
        /// The IOAVService I2C calls could be loaded.
        ddc: bool,
    },
    /// The reconfiguration callback fired; musterd decides with
    /// [`muster_monitors::inventory::interesting`] whether to read the list
    /// again.
    Reconfigured { display: u32, flags: u32 },
    /// One DDC/I2C transaction.
    Ddc(DdcRecord),
    /// The helper is stopping in order (its stdin closed): the callback is
    /// removed. A helper that ends without this crashed or was killed.
    Stopped { watching: bool },
}

/// One DDC/I2C transaction, for the transaction log (desk-and-displays §7.2;
/// device step M2 checks the quiet rules against it).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DdcRecord {
    /// `CLOCK_MONOTONIC` in milliseconds: shared by every process, and it
    /// keeps counting through sleep.
    pub mono_ms: u64,
    pub unix_ms: u64,
    pub uuid: String,
    pub transfer: Transfer,
    /// The DDC/CI request the transaction belongs to.
    pub request: DdcRequest,
    pub result: DdcResult,
}

/// The direction of one transaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Transfer {
    /// An I2C write: a request frame.
    Write,
    /// An I2C read: a reply.
    Read,
    /// No transfer: the operation ended without one (no channel, or its
    /// deadline passed).
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DdcRequest {
    /// Get VCP Feature 0x10.
    Get,
    /// Set VCP Feature 0x10 to this raw value.
    Set(u16),
    /// A write of a level that ended before its raw value was framed (no
    /// channel, or no maximum to scale it by).
    SetLevel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DdcResult {
    /// The write went out.
    Sent,
    /// A valid reply.
    Reply { current: u16, maximum: u16 },
    /// The I2C call failed with this `IOReturn`.
    Io(i32),
    /// A reply that does not count.
    BadReply(ReplyFault),
    /// No DDC/CI channel could be opened for the display.
    NoChannel,
    /// The operation passed its deadline; it is answered with
    /// [`Failure::Deadline`].
    Deadline,
    /// The operation returned after its deadline had answered it; its result
    /// is dropped.
    Late,
}

/// [`ReplyError`] on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplyFault {
    NoReply,
    BadChecksum,
    WrongCode,
    Unsupported,
    OutOfRange,
}

impl From<ReplyError> for ReplyFault {
    fn from(error: ReplyError) -> ReplyFault {
        match error {
            ReplyError::NoReply => ReplyFault::NoReply,
            ReplyError::BadChecksum => ReplyFault::BadChecksum,
            ReplyError::WrongCode => ReplyFault::WrongCode,
            ReplyError::Unsupported => ReplyFault::Unsupported,
            ReplyError::OutOfRange => ReplyFault::OutOfRange,
        }
    }
}

impl std::fmt::Display for DdcRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "ddc mono_ms={} unix_ms={} uuid={} transfer={:?} request={:?} result={:?}",
            self.mono_ms, self.unix_ms, self.uuid, self.transfer, self.request, self.result
        )
    }
}

/// An event line: `{"event": …}`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EventLine {
    pub event: Event,
}

/// One line from the helper.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Line {
    Reply(Reply),
    Event(EventLine),
}

/// `value` as one line, newline included.
pub fn encode<T: Serialize>(value: &T) -> Vec<u8> {
    let mut line = serde_json::to_vec(value).unwrap_or_default();
    line.push(b'\n');
    line
}

/// A line from the helper.
pub fn decode_line(line: &str) -> Result<Line, String> {
    serde_json::from_str(line.trim()).map_err(|error| error.to_string())
}

/// The id of a request line that did not parse, so its sender still gets an
/// answer ([`Refusal::BadRequest`]).
pub fn request_id(line: &str) -> Option<u64> {
    serde_json::from_str::<serde_json::Value>(line.trim())
        .ok()?
        .get("id")?
        .as_u64()
}

/// Why a client call got no answer it could use.
#[derive(Clone, Debug, PartialEq)]
pub enum CallError {
    /// The helper exited, or its pipe closed.
    Gone,
    /// No answer within the client's deadline.
    Timeout,
    /// The helper did not run the operation.
    Refused(Refusal),
    /// The operation ran and failed.
    Failed(Failure),
    /// The answer does not fit the request.
    Protocol(String),
}

impl CallError {
    /// What the DDC breaker counts this as. A helper that died or stopped
    /// answering counts as a deadline, so the operation is not replayed
    /// (desk-and-displays §7.2).
    pub fn failure(&self) -> Failure {
        match self {
            CallError::Gone | CallError::Timeout => Failure::Deadline,
            CallError::Failed(failure) => *failure,
            CallError::Refused(Refusal::Wedged) => Failure::Deadline,
            CallError::Refused(_) => Failure::WriteFailed,
            CallError::Protocol(_) => Failure::NoReply,
        }
    }
}

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CallError::Gone => f.write_str("the monitors helper is gone"),
            CallError::Timeout => f.write_str("the monitors helper did not answer in time"),
            CallError::Refused(refusal) => write!(f, "the monitors helper refused: {refusal:?}"),
            CallError::Failed(failure) => write!(f, "the operation failed: {failure:?}"),
            CallError::Protocol(detail) => write!(f, "unexpected answer: {detail}"),
        }
    }
}

impl std::error::Error for CallError {}

/// The body of a write's reply as a controller [`WriteResult`].
pub fn write_result(answer: Result<Body, CallError>) -> WriteResult {
    match answer {
        Ok(Body::Wrote {
            wrote: Wrote::Applied | Wrote::Verified,
            ..
        }) => WriteResult::Verified,
        Ok(Body::Wrote {
            wrote: Wrote::Unverified,
            ..
        }) => WriteResult::Failed(Failure::Unverified),
        Ok(Body::Failed(failure)) => WriteResult::Failed(failure),
        Ok(Body::Refused(refusal)) => WriteResult::Failed(CallError::Refused(refusal).failure()),
        Ok(other) => {
            WriteResult::Failed(CallError::Protocol(format!("{other:?} answers a write")).failure())
        }
        Err(error) => WriteResult::Failed(error.failure()),
    }
}

/// The body of a write's reply as a run's [`Written`]
/// ([`muster_monitors::restore::Answer::Written`]).
pub fn written(answer: Result<Body, CallError>) -> Written {
    match answer {
        Ok(Body::Wrote {
            wrote: Wrote::Applied | Wrote::Verified,
            ..
        }) => Written::Verified,
        Ok(Body::Wrote {
            wrote: Wrote::Unverified,
            ..
        }) => Written::Unverified,
        _ => Written::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UUID: &str = "0E000000-0000-4000-8000-0000000000E1";

    fn round_trip<T>(value: &T) -> T
    where
        T: Serialize + for<'de> Deserialize<'de>,
    {
        let line = encode(value);
        assert_eq!(line.last(), Some(&b'\n'));
        assert_eq!(line.iter().filter(|b| **b == b'\n').count(), 1);
        serde_json::from_slice(&line).unwrap()
    }

    #[test]
    fn requests_round_trip_one_per_line() {
        for op in [
            Op::Ping,
            Op::List,
            Op::Read {
                uuid: UUID.into(),
                method: Method::Ddc,
            },
            Op::Write {
                uuid: UUID.into(),
                value: Value::DdcRaw(42),
                verify: true,
            },
            Op::Write {
                uuid: UUID.into(),
                value: Value::Gamma(0.25),
                verify: false,
            },
        ] {
            let request = Request { id: 7, op };
            assert_eq!(round_trip(&request), request);
        }
    }

    #[test]
    fn replies_and_events_decode_from_one_line() {
        let reply = Reply {
            id: 9,
            body: Body::Wrote {
                wrote: Wrote::Verified,
                read: Some(Read::Ddc {
                    current: 30,
                    maximum: 100,
                }),
            },
        };
        let line = String::from_utf8(encode(&reply)).unwrap();
        assert_eq!(decode_line(&line).unwrap(), Line::Reply(reply));

        let event = EventLine {
            event: Event::Ddc(DdcRecord {
                mono_ms: 1,
                unix_ms: 2,
                uuid: UUID.into(),
                transfer: Transfer::Read,
                request: DdcRequest::Get,
                result: DdcResult::BadReply(ReplyFault::BadChecksum),
            }),
        };
        let line = String::from_utf8(encode(&event)).unwrap();
        assert_eq!(decode_line(&line).unwrap(), Line::Event(event));

        for body in [
            Body::Pong,
            Body::Failed(Failure::Deadline),
            Body::Refused(Refusal::Wedged),
            Body::Read(Read::Gamma(1.0)),
        ] {
            let reply = Reply { id: 1, body };
            assert_eq!(round_trip(&reply), reply);
        }
        assert!(decode_line("{\"nonsense\":1}").is_err());
    }

    #[test]
    fn a_bad_request_still_names_its_id() {
        assert_eq!(request_id("{\"id\":12,\"op\":\"explode\"}"), Some(12));
        assert_eq!(request_id("not json"), None);
        assert!(serde_json::from_str::<Request>("{\"id\":12,\"op\":\"explode\"}").is_err());
    }

    #[test]
    fn deadlines_are_scheduled_sleeps_plus_slack() {
        let read = Op::Read {
            uuid: UUID.into(),
            method: Method::Ddc,
        };
        // Two attempts of 50 ms with a 60 ms gap between them.
        assert_eq!(read.scheduled(), Duration::from_millis(160));
        assert_eq!(read.deadline(), Duration::from_millis(2160));
        assert!(read.uses_ddc());

        let verified_raw = Op::Write {
            uuid: UUID.into(),
            value: Value::DdcRaw(10),
            verify: true,
        };
        // Two read-backs, each 250 ms after the last plus its reply delay.
        assert_eq!(verified_raw.scheduled(), Duration::from_millis(600));
        let verified_level = Op::Write {
            uuid: UUID.into(),
            value: Value::Ddc(0.5),
            verify: true,
        };
        // A level may first read the maximum.
        assert_eq!(verified_level.scheduled(), Duration::from_millis(760));

        let native = Op::Write {
            uuid: UUID.into(),
            value: Value::DisplayServices(0.5),
            verify: true,
        };
        assert_eq!(native.scheduled(), Duration::from_millis(450));
        assert!(!native.uses_ddc());
        let preview = Op::Write {
            uuid: UUID.into(),
            value: Value::Gamma(0.5),
            verify: false,
        };
        assert_eq!(preview.deadline(), DEADLINE_SLACK);
        assert_eq!(Op::Ping.deadline(), DEADLINE_SLACK);
        assert!(PING_DEADLINE >= PING_INTERVAL);
    }

    #[test]
    fn invalid_requests_are_refused_before_they_run() {
        assert!(Op::List.valid());
        assert!(
            !Op::Read {
                uuid: "../display".into(),
                method: Method::Gamma
            }
            .valid()
        );
        for value in [
            Value::DisplayServices(1.5),
            Value::Ddc(f32::NAN),
            Value::Gamma(-0.1),
        ] {
            assert!(
                !Op::Write {
                    uuid: UUID.into(),
                    value,
                    verify: true
                }
                .valid()
            );
        }
        assert!(Value::DdcRaw(u16::MAX).valid());
    }

    #[test]
    fn a_display_becomes_the_records_muster_monitors_keeps() {
        let display = Display {
            uuid: UUID.into(),
            id: 4,
            name: Some("  ".into()),
            built_in: false,
            main: true,
            active: true,
            asleep: false,
            points: [2560, 1440],
            pixels: [5120, 2880],
            refresh_hz: 60.0,
            physical_mm: [597, 336],
            display_services: false,
            ddc: true,
            gamma: true,
            level: Some(1.5),
        };
        let record = display.record();
        assert_eq!(record.name, None, "a blank name is no name");
        assert_eq!(
            record.points,
            Size {
                width: 2560,
                height: 1440
            }
        );
        assert_eq!(record.physical_mm.width, 597);
        assert_eq!(
            display.caps(),
            Caps {
                display_services: false,
                ddc: true,
                gamma: true
            }
        );
        assert_eq!(display.level(), None, "an out-of-range level is dropped");
        assert_eq!(
            display.screen(),
            Screen {
                id: 4,
                uuid: UUID.into(),
                awake: true
            }
        );
    }

    #[test]
    fn answers_map_to_what_muster_monitors_decides_with() {
        let wrote = |wrote| Ok(Body::Wrote { wrote, read: None });
        assert_eq!(write_result(wrote(Wrote::Applied)), WriteResult::Verified);
        assert_eq!(write_result(wrote(Wrote::Verified)), WriteResult::Verified);
        assert_eq!(
            write_result(wrote(Wrote::Unverified)),
            WriteResult::Failed(Failure::Unverified)
        );
        assert_eq!(
            write_result(Ok(Body::Failed(Failure::NoReply))),
            WriteResult::Failed(Failure::NoReply)
        );
        // A helper that died or hung counts as a deadline, never replayed.
        assert_eq!(
            write_result(Err(CallError::Gone)),
            WriteResult::Failed(Failure::Deadline)
        );
        assert_eq!(
            write_result(Ok(Body::Refused(Refusal::Wedged))),
            WriteResult::Failed(Failure::Deadline)
        );
        assert_eq!(written(wrote(Wrote::Verified)), Written::Verified);
        assert_eq!(written(wrote(Wrote::Unverified)), Written::Unverified);
        assert_eq!(written(Err(CallError::Timeout)), Written::Failed);

        assert_eq!(
            Read::Ddc {
                current: 30,
                maximum: 100
            }
            .hardware(),
            Some(Hardware::Ddc { raw: 30, max: 100 })
        );
        assert_eq!(
            Read::Ddc {
                current: 3,
                maximum: 0
            }
            .hardware(),
            None
        );
        assert_eq!(Read::Gamma(0.5).hardware(), None);
        assert_eq!(
            Value::of_hardware(Hardware::Ddc { raw: 30, max: 100 }),
            Value::DdcRaw(30)
        );
        let write = Write {
            id: 1,
            uuid: UUID.into(),
            method: Method::DisplayServices,
            level: 0.4,
            verify: true,
        };
        assert_eq!(Value::of_write(&write), Value::DisplayServices(0.4));
    }
}
