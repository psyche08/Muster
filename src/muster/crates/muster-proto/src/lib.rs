//! Generated muster-rpc types plus the framing helpers every user of the
//! schema needs: one length-prefixed Envelope per message.

#![allow(clippy::all)]

pub mod v1 {
    include!(concat!(env!("OUT_DIR"), "/muster.v1.rs"));
}

/// The app shells' Intent / Effect / ViewModel contract.
pub mod app {
    include!(concat!(env!("OUT_DIR"), "/muster.app.rs"));
}

/// Universal Control's daemon-to-daemon desk protocol (`desk.proto`,
/// ADR 0017). Only musterd speaks it; framing and bounds are
/// `muster-desk`'s `wire` module.
pub mod desk {
    pub mod v1 {
        include!(concat!(env!("OUT_DIR"), "/muster.desk.v1.rs"));
    }
}

pub use prost::Message;
pub mod attachments;
pub mod desktop_settings;
pub mod diagnostics;
pub mod locked_use;
pub mod outline;

/// DeviceInfo capability for isolated host-local model routing on CLI creation.
pub const CLI_CATBOSS: &str = "agent.cli.catboss.v1";
/// DeviceInfo capability for a native CLI session's model and effort
/// choices (ADR 0010).
pub const CLI_MODEL_OPTIONS: &str = "agent.cli.options.v1";
/// DeviceInfo capability: `DirectoryListRequest` lists a folder's
/// sub-folders and the device's projects and environments (ADR 0020).
pub const AGENT_DIRECTORIES: &str = "agent.directories.v1";
/// DeviceInfo capability: `ReportPrepareRequest` and `ReportSubmitRequest`
/// file a redacted problem report (ADR 0022).
pub const REPORTS: &str = "device.reports.v1";
/// DeviceInfo capability: `OrcaCreateRequest.model` opens the CLI session
/// with that model (ADR 0020).
pub const CLI_CREATE_MODEL: &str = "agent.cli.create.model.v1";
/// DeviceInfo capability for reading recorded workspace command results.
pub const TERMINAL_RUN_HISTORY: &str = "terminal.runs.v1";
/// DeviceInfo capability: the host's Accessibility adapter controls a
/// desktop app's agent sessions beyond sending a prompt (interrupt,
/// answers, queue, organization, inspection, model choices). Every host but
/// a Windows one advertises it; a Windows host's Codex adapter only sends
/// (ADR 0005).
pub const APP_CONTROL: &str = "agent.app.control.v1";
/// DeviceInfo capability: beside sending, the host's Accessibility adapter
/// answers a Codex desktop thread's question cards (request_user_input).
/// A Windows host advertises it in place of [`APP_CONTROL`]; a host that
/// advertises [`APP_CONTROL`] answers them already (ADR 0005).
pub const APP_QUESTIONS: &str = "agent.app.questions.v1";
/// DeviceInfo capability: Orca's sessions are controlled through Orca's own
/// runtime on this host. Advertised by every host with an agent service:
/// the host checks permission per operation. It used to mean that the Mac's
/// owner had turned Orca's control on (ADR 0011, section 14), and clients
/// built before archived ADR 0502 still offer Orca's operations only where it is
/// advertised; newer clients do not read it.
pub const ORCA_IDE_CONTROL: &str = "agent.orca-ide.control.v1";
/// DeviceInfo capability: Orca keeps its data on this Mac, so the New
/// session form offers an Orca chat here (ADR 0011). Clients offer Orca only
/// on a host that advertises it; Claude and Codex are offered on every Mac.
pub const ORCA_IDE_CREATE: &str = "agent.native_create.orca-ide.v1";
pub const ORCA_AGENT_CREATE: &str = "agent.native_create.orca_agent.v1";
pub const DSH_CREATE: &str = "agent.native_create.deepseek.v1";
/// DeviceInfo capability: the host resumes an ordinary session whose app or
/// worker process exited, and starts a side chat on it, instead of refusing
/// both as ended (ADR 0007). A client keeps the older read-only gate for a
/// host it knows lacks this.
pub const AGENT_SEND_EXITED: &str = "agent.send.exited.v1";
/// The PeerLink service of Universal Control (`desk::v1`, ADR 0017), and the
/// DeviceInfo capability a Mac advertises once its input adapter is wired.
pub const DESK: &str = "desk.v1";

pub const MAX_ENVELOPE: usize = 8 * 1024 * 1024;
/// The largest diagnostics upload; fits an envelope with room to spare.
pub const MAX_DIAGNOSTICS: usize = 6 * 1024 * 1024;
/// The kinds of diagnostics a daemon accepts.
pub const DIAGNOSTICS_KINDS: &[&str] = &["performance"];

/// Encodes an envelope with its 4-byte big-endian length prefix.
pub fn frame(envelope: &v1::Envelope) -> Vec<u8> {
    let body = envelope.encode_to_vec();
    let mut out = Vec::with_capacity(4 + body.len());
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    out.extend_from_slice(&body);
    out
}

#[derive(Debug)]
pub enum FrameError {
    TooLarge(usize),
    Decode(prost::DecodeError),
}

impl std::fmt::Display for FrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLarge(n) => write!(f, "envelope of {n} bytes exceeds {MAX_ENVELOPE}"),
            Self::Decode(e) => write!(f, "envelope: {e}"),
        }
    }
}

impl std::error::Error for FrameError {}

/// Splits one framed envelope off the front of `buf`, if a whole one is there.
pub fn unframe(buf: &mut Vec<u8>) -> Result<Option<v1::Envelope>, FrameError> {
    if buf.len() < 4 {
        return Ok(None);
    }
    let len = u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    if len > MAX_ENVELOPE {
        return Err(FrameError::TooLarge(len));
    }
    if buf.len() < 4 + len {
        return Ok(None);
    }
    let envelope = v1::Envelope::decode(&buf[4..4 + len]).map_err(FrameError::Decode)?;
    buf.drain(..4 + len);
    Ok(Some(envelope))
}

/// The bytes a presence proof signs for call `id` carrying `req`.
pub fn presence_message(id: u64, req: &v1::request::Req) -> Vec<u8> {
    let mut out = b"MUSTER-PRESENCE-V1".to_vec();
    out.extend_from_slice(&id.to_be_bytes());
    out.extend_from_slice(
        &v1::Request {
            req: Some(req.clone()),
        }
        .encode_to_vec(),
    );
    out
}

impl v1::Envelope {
    pub fn request(id: u64, req: v1::request::Req) -> Self {
        Self {
            id,
            msg: Some(v1::envelope::Msg::Request(v1::Request { req: Some(req) })),
            presence: Vec::new(),
            target: String::new(),
            presence_enrollment: Vec::new(),
        }
    }
    pub fn response(id: u64, resp: v1::response::Resp) -> Self {
        Self {
            id,
            msg: Some(v1::envelope::Msg::Response(v1::Response {
                resp: Some(resp),
            })),
            presence: Vec::new(),
            target: String::new(),
            presence_enrollment: Vec::new(),
        }
    }
    pub fn event(id: u64, ev: v1::event::Ev) -> Self {
        Self {
            id,
            msg: Some(v1::envelope::Msg::Event(v1::Event { ev: Some(ev) })),
            presence: Vec::new(),
            target: String::new(),
            presence_enrollment: Vec::new(),
        }
    }
    pub fn error(id: u64, code: v1::error::Code, message: impl Into<String>) -> Self {
        Self::response(
            id,
            v1::response::Resp::Error(v1::Error {
                code: code as i32,
                message: message.into(),
                text: None,
            }),
        )
    }
    pub fn ack(id: u64) -> Self {
        Self::response(id, v1::response::Resp::Ack(v1::Ack {}))
    }
    pub fn cancel(id: u64) -> Self {
        Self {
            id,
            msg: Some(v1::envelope::Msg::Cancel(v1::Cancel {})),
            presence: Vec::new(),
            target: String::new(),
            presence_enrollment: Vec::new(),
        }
    }
}

/// Remote viewers need only route availability and the opaque settings revision.
impl From<&v1::LlmConfig> for v1::LlmServices {
    fn from(config: &v1::LlmConfig) -> Self {
        Self {
            revision: config.revision.clone(),
            translation: !config.translation_gateway.is_empty(),
            asr: !config.asr_gateway.is_empty(),
            tts: !config.tts_gateway.is_empty(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_round_trip() {
        let envelope =
            v1::Envelope::request(7, v1::request::Req::DeviceInfo(v1::DeviceInfoRequest {}));
        let mut buf = frame(&envelope);
        buf.extend_from_slice(&frame(&v1::Envelope::ack(7)));
        let first = unframe(&mut buf).unwrap().unwrap();
        assert_eq!(first.id, 7);
        assert!(matches!(first.msg, Some(v1::envelope::Msg::Request(_))));
        let second = unframe(&mut buf).unwrap().unwrap();
        assert!(matches!(second.msg, Some(v1::envelope::Msg::Response(_))));
        assert!(unframe(&mut buf).unwrap().is_none());
        assert!(buf.is_empty());
    }
}

pub mod history;

#[cfg(test)]
mod native_request_wire_compatibility {
    use super::*;
    #[test]
    fn installed_native_creation_and_new_confirmation_have_distinct_tags() {
        use v1::request::Req;
        // Deployed 1.1.3 wire field 72 (length-delimited), with an empty payload.
        let legacy = [0xc2, 0x04, 0x00];
        assert!(matches!(
            v1::Request::decode(legacy.as_slice()).unwrap().req,
            Some(Req::AgentNativeCreate(_))
        ));
        let create = v1::Request {
            req: Some(Req::AgentNativeCreate(Default::default())),
        };
        assert_eq!(create.encode_to_vec(), legacy);
        let confirm = v1::Request {
            req: Some(Req::AgentConfirmDelivered(Default::default())),
        };
        let wire = confirm.encode_to_vec();
        assert_eq!(wire, [0xca, 0x04, 0x00]);
        assert!(matches!(
            v1::Request::decode(wire.as_slice()).unwrap().req,
            Some(Req::AgentConfirmDelivered(_))
        ));
    }
}

/// Stable Unavailable detail for an inspection deferred before desktop navigation.
pub const INSPECT_LOCAL_INPUT: &str = "native inspection deferred: local user active";
