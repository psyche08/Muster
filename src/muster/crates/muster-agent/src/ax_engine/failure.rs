//! One taxonomy for every Accessibility failure (ADR 0343 D7).
//!
//! The adapter used to report failures as message strings, so what a
//! failure meant for the operation (may this step repeat? was anything
//! delivered?) was decided again at each call site, and a log line said
//! what happened in whichever words its site used. A failure now carries
//! its class and kind, maps to the service's `Error` in one place, and
//! writes one line with the same fields everywhere.
use std::fmt::Write as _;

use crate::Error;
use crate::native_scan::{SCAN_ATTEMPTS, ScanStop};

/// What a failure means for the operation that met it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// Nothing was changed. The step that saw it may repeat it inside its
    /// own budget.
    Transient,
    /// The operation cannot proceed and nothing was delivered.
    Definite,
    /// A delivering action may have happened. Nothing is repeated.
    UnknownOutcome,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The target changed between its capture and the action.
    Stale,
    /// A node failed its read: destroyed mid-walk, or the app did not
    /// answer in time.
    NodeRead,
    /// The walk reached the node ceiling. The same tree reaches it again.
    NodeLimit,
    /// The walk spent its time budget.
    TimeLimit,
    /// The app's tree is still being built.
    TreeNotReady,
    ScreenLocked,
    /// The process shows no window to Accessibility.
    NoWindows,
    NotFound,
    /// More than one match where exactly one is required.
    Ambiguous,
    /// A region a decision needs was not read to its end.
    IncompleteRegion,
    DraftMismatch,
    /// The user is typing or clicking in the target.
    LocalInput,
    /// The process or the view the operation was bound to is another now.
    BindingChanged,
    /// A delivering action was performed and the provider shows no record.
    ReceiptMissing,
    /// The daemon is not trusted for Accessibility.
    PermissionMissing,
    /// The app shows a conversation whose session could not be proven
    /// this time. It is not known to be another session.
    IdentityUnproven,
}

impl Kind {
    /// The name in log lines. Stable: tools that read the log match it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Stale => "stale",
            Self::NodeRead => "node_read",
            Self::NodeLimit => "node_limit",
            Self::TimeLimit => "time_limit",
            Self::TreeNotReady => "tree_not_ready",
            Self::ScreenLocked => "screen_locked",
            Self::NoWindows => "no_windows",
            Self::NotFound => "not_found",
            Self::Ambiguous => "ambiguous",
            Self::IncompleteRegion => "incomplete_region",
            Self::DraftMismatch => "draft_mismatch",
            Self::LocalInput => "local_input",
            Self::BindingChanged => "binding_changed",
            Self::ReceiptMissing => "receipt_missing",
            Self::PermissionMissing => "permission_missing",
            Self::IdentityUnproven => "identity_unproven",
        }
    }

    /// The class of this kind before anything was delivered.
    fn class(self) -> Class {
        match self {
            Self::Stale | Self::NodeRead | Self::TreeNotReady | Self::IdentityUnproven => {
                Class::Transient
            }
            Self::ReceiptMissing => Class::UnknownOutcome,
            _ => Class::Definite,
        }
    }
}

impl Class {
    pub fn name(self) -> &'static str {
        match self {
            Self::Transient => "transient",
            Self::Definite => "definite",
            Self::UnknownOutcome => "unknown_outcome",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AxFailure {
    pub class: Class,
    pub kind: Kind,
    /// The step that failed, such as `session_scan` or `control_scan`.
    pub stage: &'static str,
    /// The AX status when the OS gave one.
    pub code: Option<i32>,
}

impl AxFailure {
    pub fn new(kind: Kind, stage: &'static str) -> Self {
        Self {
            class: kind.class(),
            kind,
            stage,
            code: None,
        }
    }

    /// The failure of a walk that stopped early.
    pub fn stopped(stop: ScanStop, stage: &'static str) -> Self {
        let (kind, code) = match stop {
            ScanStop::NodeLimit => (Kind::NodeLimit, None),
            ScanStop::TimeLimit => (Kind::TimeLimit, None),
            ScanStop::NodeRead(code) => (Kind::NodeRead, code),
        };
        Self {
            code,
            ..Self::new(kind, stage)
        }
    }

    pub fn with_code(self, code: i32) -> Self {
        Self {
            code: Some(code),
            ..self
        }
    }

    /// The same failure met after a delivering action was attempted: its
    /// outcome is unknown whatever its kind, and nothing repeats it.
    pub fn after_delivery(self) -> Self {
        Self {
            class: Class::UnknownOutcome,
            ..self
        }
    }

    /// Whether the step that saw this may try again after `attempts`
    /// tries. Only a transient failure repeats; the node ceiling and the
    /// time budget would only be reached again (ADR 0056).
    pub fn repeatable(self, attempts: usize) -> bool {
        self.class == Class::Transient && attempts < SCAN_ATTEMPTS
    }

    /// The service error for this failure, with `message` for the client.
    /// The `Controller` trait and `Error` keep their shapes: the class and
    /// kind choose the variant.
    pub fn into_error(self, message: impl Into<String>) -> Error {
        let message = message.into();
        match (self.class, self.kind) {
            (Class::UnknownOutcome, _) => Error::UnknownOutcome(message),
            (_, Kind::NotFound) => Error::NotFound(message),
            (_, Kind::Ambiguous | Kind::BindingChanged) => Error::Conflict(message),
            _ => Error::Unavailable(message),
        }
    }

    /// The one log line of this failure: `ax_failure` and `key=value`
    /// fields in a fixed order, absent ones left out. It holds counts and
    /// names from fixed vocabularies only, never text read from the app.
    pub fn line(self, context: &Context) -> String {
        let mut line = format!(
            "ax_failure stage={} kind={} class={}",
            self.stage,
            self.kind.name(),
            self.class.name()
        );
        let mut field = |name: &str, value: Option<String>| {
            if let Some(value) = value {
                let _ = write!(line, " {name}={value}");
            }
        };
        field("code", self.code.map(|c| c.to_string()));
        field("op", context.operation.map(str::to_owned));
        field("provider", context.provider.map(str::to_owned));
        field("session", context.session.map(short));
        field("attempts", context.attempts.map(|n| n.to_string()));
        field("nodes", context.nodes.map(|n| n.to_string()));
        field("ms", context.elapsed_ms.map(|n| n.to_string()));
        field("web_areas", context.web_areas.map(|n| n.to_string()));
        line
    }
}

/// The first eight characters of a session id, as the adapter's other log
/// lines show it.
fn short(session: &str) -> String {
    session.chars().take(8).collect()
}

/// What was known where a failure happened, for its log line.
#[derive(Clone, Copy, Debug, Default)]
pub struct Context<'a> {
    pub operation: Option<&'a str>,
    pub provider: Option<&'a str>,
    pub session: Option<&'a str>,
    pub attempts: Option<usize>,
    pub nodes: Option<usize>,
    pub elapsed_ms: Option<u128>,
    pub web_areas: Option<usize>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_transient_failure_repeats_and_only_within_its_attempts() {
        let read = AxFailure::stopped(ScanStop::NodeRead(Some(-25202)), "control_scan");
        assert_eq!(
            (read.class, read.kind, read.code),
            (Class::Transient, Kind::NodeRead, Some(-25202))
        );
        assert!(read.repeatable(1));
        assert!(!read.repeatable(SCAN_ATTEMPTS));
        for stop in [ScanStop::NodeLimit, ScanStop::TimeLimit] {
            let limit = AxFailure::stopped(stop, "session_scan");
            assert_eq!(limit.class, Class::Definite);
            assert!(!limit.repeatable(1));
        }
        assert!(AxFailure::new(Kind::Stale, "arm").repeatable(1));
        assert!(!AxFailure::new(Kind::ScreenLocked, "frame").repeatable(1));
    }

    /// The decision agrees with the rule it replaces for every stop.
    #[test]
    fn repeating_agrees_with_the_scan_rule() {
        for stop in [
            ScanStop::NodeLimit,
            ScanStop::TimeLimit,
            ScanStop::NodeRead(None),
            ScanStop::NodeRead(Some(-25202)),
        ] {
            for attempts in 1..=SCAN_ATTEMPTS + 1 {
                assert_eq!(
                    AxFailure::stopped(stop, "control_scan").repeatable(attempts),
                    crate::native_scan::repeat_scan(stop, attempts),
                    "{stop:?} after {attempts}"
                );
            }
        }
    }

    #[test]
    fn nothing_repeats_after_a_delivery_attempt() {
        let stale = AxFailure::new(Kind::Stale, "echo").after_delivery();
        assert_eq!(stale.class, Class::UnknownOutcome);
        assert!(!stale.repeatable(1));
        assert!(matches!(stale.into_error("x"), Error::UnknownOutcome(_)));
        assert_eq!(
            AxFailure::new(Kind::ReceiptMissing, "receipt").class,
            Class::UnknownOutcome
        );
    }

    #[test]
    fn a_failure_maps_onto_the_service_error() {
        let error = |kind| AxFailure::new(kind, "s").into_error("m");
        assert!(matches!(error(Kind::NotFound), Error::NotFound(m) if m == "m"));
        assert!(matches!(error(Kind::Ambiguous), Error::Conflict(_)));
        assert!(matches!(error(Kind::BindingChanged), Error::Conflict(_)));
        for kind in [
            Kind::NodeLimit,
            Kind::TimeLimit,
            Kind::NodeRead,
            Kind::ScreenLocked,
            Kind::NoWindows,
            Kind::PermissionMissing,
            Kind::LocalInput,
        ] {
            assert!(matches!(error(kind), Error::Unavailable(_)), "{kind:?}");
        }
    }

    #[test]
    fn the_log_line_has_fixed_fields_and_leaves_absent_ones_out() {
        let failure = AxFailure::stopped(ScanStop::NodeLimit, "session_scan");
        assert_eq!(
            failure.line(&Context::default()),
            "ax_failure stage=session_scan kind=node_limit class=definite"
        );
        let context = Context {
            provider: Some("codex"),
            session: Some("0123456789abcdef"),
            nodes: Some(4096),
            elapsed_ms: Some(812),
            web_areas: Some(3),
            ..Default::default()
        };
        assert_eq!(
            failure.line(&context),
            "ax_failure stage=session_scan kind=node_limit class=definite provider=codex \
             session=01234567 nodes=4096 ms=812 web_areas=3"
        );
        let read = AxFailure::new(Kind::NodeRead, "control_scan").with_code(-25202);
        let context = Context {
            operation: Some("send"),
            attempts: Some(3),
            ..Default::default()
        };
        assert_eq!(
            read.line(&context),
            "ax_failure stage=control_scan kind=node_read class=transient code=-25202 op=send attempts=3"
        );
    }
}
