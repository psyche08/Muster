//! One taxonomy for every Accessibility failure (archived ADR 0343 D7).
//!
//! The adapter used to report failures as message strings, so what a
//! failure meant for the operation (may this step repeat? was anything
//! delivered?) was decided again at each call site, and a log line said
//! what happened in whichever words its site used. A failure now carries
//! its class and kind, maps to the service's `Error` in one place, and
//! writes one line with the same fields everywhere.
use std::fmt::Write as _;
use std::time::Duration;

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
    /// The daemon is not trusted for Accessibility, or its grant is stale:
    /// the system answers `kAXErrorAPIDisabled` (ADR 0006).
    PermissionMissing,
    /// The app shows a conversation whose session could not be proven
    /// this time. It is not known to be another session.
    IdentityUnproven,
    /// The app did not answer within the messaging timeout: its main
    /// thread is busy or hung (ADR 0006). A read may pass later; a
    /// delivering call may already have reached the app.
    AppNotResponding,
    /// The app's windows are on another Space or in full screen, so
    /// Accessibility lists none of them (ADR 0006).
    OtherSpace,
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
            Self::AppNotResponding => "app_not_responding",
            Self::OtherSpace => "other_space",
        }
    }

    /// What the person can do about this kind before anything was
    /// delivered. A failure after a delivery attempt always asks to check
    /// the app first ([`AxFailure::recovery`]).
    pub fn recovery(self) -> Recovery {
        match self {
            Self::Stale | Self::NodeRead | Self::TreeNotReady | Self::IdentityUnproven => {
                Recovery::Retry
            }
            Self::AppNotResponding => Recovery::WaitForApp,
            Self::ScreenLocked => Recovery::UnlockMac,
            Self::PermissionMissing => Recovery::ToggleAccessibility,
            Self::NoWindows => Recovery::ShowWindow,
            Self::OtherSpace => Recovery::ShowWindowSpace,
            Self::LocalInput => Recovery::LeaveInputIdle,
            Self::ReceiptMissing => Recovery::CheckAppBeforeRetry,
            Self::NodeLimit
            | Self::TimeLimit
            | Self::NotFound
            | Self::Ambiguous
            | Self::IncompleteRegion
            | Self::DraftMismatch
            | Self::BindingChanged => Recovery::CheckAppView,
        }
    }

    /// The class of this kind before anything was delivered.
    fn class(self) -> Class {
        match self {
            Self::Stale
            | Self::NodeRead
            | Self::TreeNotReady
            | Self::IdentityUnproven
            | Self::AppNotResponding => Class::Transient,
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

/// What the person can do about a failure: a stable key from a fixed
/// vocabulary that clients render in their own language (ADR 0006). The
/// key, not the message, is what a client may branch on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recovery {
    /// Nothing was changed and reading again may pass: try again.
    Retry,
    /// The app is busy or hung: wait for it, then try again.
    WaitForApp,
    /// Something may have been delivered: check the desktop app before
    /// trying again.
    CheckAppBeforeRetry,
    UnlockMac,
    /// Accessibility for Muster is off or stale: turn it off and on in
    /// System Settings.
    ToggleAccessibility,
    /// Open or restore a window of the app.
    ShowWindow,
    /// Bring the app's window to this Space, or leave full screen, once.
    ShowWindowSpace,
    /// Someone is typing or clicking in the app: let it be idle.
    LeaveInputIdle,
    /// Open the conversation in the desktop app and look at it.
    CheckAppView,
}

impl Recovery {
    /// Every key, for clients and tests.
    pub const ALL: [Self; 9] = [
        Self::Retry,
        Self::WaitForApp,
        Self::CheckAppBeforeRetry,
        Self::UnlockMac,
        Self::ToggleAccessibility,
        Self::ShowWindow,
        Self::ShowWindowSpace,
        Self::LeaveInputIdle,
        Self::CheckAppView,
    ];

    /// The stable key. Clients and log readers match it; never rename one.
    pub fn key(self) -> &'static str {
        match self {
            Self::Retry => "retry",
            Self::WaitForApp => "wait_for_app",
            Self::CheckAppBeforeRetry => "check_app_before_retry",
            Self::UnlockMac => "unlock_mac",
            Self::ToggleAccessibility => "toggle_accessibility",
            Self::ShowWindow => "show_window",
            Self::ShowWindowSpace => "show_window_space",
            Self::LeaveInputIdle => "leave_input_idle",
            Self::CheckAppView => "check_app_view",
        }
    }

    /// The recovery a key names, as a client reads it from
    /// `OpResult.recovery`; `None` for an empty or unknown key, which a
    /// client from before that key ignores.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|recovery| recovery.key() == key)
    }
}

/// `kAXErrorInvalidUIElement`: the element is gone.
pub const INVALID_ELEMENT: i32 = -25202;
/// `kAXErrorCannotComplete`: the call failed or the app did not answer.
pub const CANNOT_COMPLETE: i32 = -25204;
/// `kAXErrorAttributeUnsupported`: the element has no such attribute, so a
/// value or focus write reached nothing that acts.
pub const ATTRIBUTE_UNSUPPORTED: i32 = -25205;
/// `kAXErrorActionUnsupported`: the element has no such action, so a press
/// reached nothing that acts.
pub const ACTION_UNSUPPORTED: i32 = -25206;
/// `kAXErrorAPIDisabled`: the process is not, or no longer, trusted.
/// Seen with a stale TCC grant after the binary changed (ADR 0006).
pub const API_DISABLED: i32 = -25211;

/// The share of the messaging timeout a `CANNOT_COMPLETE` call must have
/// waited to count as "the app did not answer". A call that failed sooner
/// was refused, not left unanswered (Orca, measured on Electron).
const NOT_ANSWERING_SHARE: f64 = 0.9;

/// The failure of one AX call that returned `code` after `elapsed`, under
/// a messaging timeout of `timeout`. `delivering` is whether the call asks
/// the app to act (a press, a value or focus write) rather than to answer.
/// `None` for success.
///
/// - `API_DISABLED` is the system refusing the call: the trust is missing
///   or stale, and nothing reached the app.
/// - `CANNOT_COMPLETE` after at least 90% of the timeout is the app not
///   answering; sooner it is an ordinary failed read.
/// - A delivering call that met `INVALID_ELEMENT`, `ATTRIBUTE_UNSUPPORTED`
///   or `ACTION_UNSUPPORTED` did not reach a control that acts. Every other error on a delivering
///   call reached the app and may have taken effect: its outcome is
///   unknown and nothing repeats it.
pub fn classify_status(
    stage: &'static str,
    code: i32,
    elapsed: Duration,
    timeout: Duration,
    delivering: bool,
) -> Option<AxFailure> {
    if code == 0 {
        return None;
    }
    let not_answering = code == CANNOT_COMPLETE
        && elapsed.as_secs_f64() >= timeout.as_secs_f64() * NOT_ANSWERING_SHARE;
    let kind = match code {
        API_DISABLED => Kind::PermissionMissing,
        INVALID_ELEMENT => Kind::Stale,
        ATTRIBUTE_UNSUPPORTED | ACTION_UNSUPPORTED if delivering => Kind::NotFound,
        _ if not_answering => Kind::AppNotResponding,
        _ => Kind::NodeRead,
    };
    let failure = AxFailure::new(kind, stage).with_code(code);
    let refused = matches!(
        code,
        API_DISABLED | INVALID_ELEMENT | ATTRIBUTE_UNSUPPORTED | ACTION_UNSUPPORTED
    );
    Some(if delivering && !refused {
        failure.after_delivery()
    } else {
        failure
    })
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
            ScanStop::NodeRead(Some(API_DISABLED)) => (Kind::PermissionMissing, Some(API_DISABLED)),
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

    /// What the person can do. After a delivery attempt it is always to
    /// check the app before trying again, whatever the kind.
    pub fn recovery(self) -> Recovery {
        if self.class == Class::UnknownOutcome {
            Recovery::CheckAppBeforeRetry
        } else {
            self.kind.recovery()
        }
    }

    /// Whether the step that saw this may try again after `attempts`
    /// tries. Only a transient failure repeats; the node ceiling and the
    /// time budget would only be reached again (ADR 0009).
    pub fn repeatable(self, attempts: usize) -> bool {
        self.class == Class::Transient && attempts < SCAN_ATTEMPTS
    }

    /// The service error for this failure, with `message` for the client.
    /// The `Controller` trait and `Error` keep their shapes: the class and
    /// kind choose the variant.
    ///
    /// The failure's recovery is noted on the operation's delivery, so the
    /// daemon can return its key with the result (archived ADR 0414 D5).
    pub fn into_error(self, message: impl Into<String>) -> Error {
        let message = message.into();
        crate::control_guard::note_recovery(self.recovery(), &message);
        match (self.class, self.kind) {
            (Class::UnknownOutcome, _) => Error::UnknownOutcome(message.into()),
            (_, Kind::NotFound) => Error::NotFound(message.into()),
            (_, Kind::Ambiguous | Kind::BindingChanged) => Error::Conflict(message.into()),
            _ => Error::Unavailable(message.into()),
        }
    }

    /// The one log line of this failure: `ax_failure` and `key=value`
    /// fields in a fixed order, absent ones left out. It holds counts and
    /// names from fixed vocabularies only, never text read from the app.
    pub fn line(self, context: &Context) -> String {
        let mut line = format!(
            "ax_failure stage={} kind={} class={} recovery={}",
            self.stage,
            self.kind.name(),
            self.class.name(),
            self.recovery().key()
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

/// An outcome a delivering press left undecided with no failure kind of
/// its own: a Stop or approval that a settle saw no effect of, or a press
/// error where the adapter cannot tell a refusal from an unanswered call
/// (archived ADR 0414 D2). Its recovery is to check the app before trying again.
pub fn unknown_outcome(message: impl Into<String>) -> Error {
    let message = message.into();
    crate::control_guard::note_recovery(Recovery::CheckAppBeforeRetry, &message);
    Error::UnknownOutcome(message.into())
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
            ScanStop::NodeRead(Some(API_DISABLED)),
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
            "ax_failure stage=session_scan kind=node_limit class=definite recovery=check_app_view"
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
            "ax_failure stage=session_scan kind=node_limit class=definite recovery=check_app_view \
             provider=codex session=01234567 nodes=4096 ms=812 web_areas=3"
        );
        let read = AxFailure::new(Kind::NodeRead, "control_scan").with_code(-25202);
        let context = Context {
            operation: Some("send"),
            attempts: Some(3),
            ..Default::default()
        };
        assert_eq!(
            read.line(&context),
            "ax_failure stage=control_scan kind=node_read class=transient recovery=retry code=-25202 \
             op=send attempts=3"
        );
    }

    const TIMEOUT: Duration = Duration::from_millis(250);

    fn classify(code: i32, elapsed_ms: u64, delivering: bool) -> AxFailure {
        classify_status(
            "t",
            code,
            Duration::from_millis(elapsed_ms),
            TIMEOUT,
            delivering,
        )
        .expect("an error status")
    }

    #[test]
    fn success_is_no_failure() {
        assert_eq!(classify_status("t", 0, TIMEOUT, TIMEOUT, true), None);
    }

    #[test]
    fn a_cannot_complete_that_waited_out_the_timeout_is_the_app_not_answering() {
        let read = classify(CANNOT_COMPLETE, 240, false);
        assert_eq!(
            (read.kind, read.class, read.code),
            (
                Kind::AppNotResponding,
                Class::Transient,
                Some(CANNOT_COMPLETE)
            )
        );
        assert_eq!(read.recovery(), Recovery::WaitForApp);
        // Refused at once: an ordinary failed read.
        let quick = classify(CANNOT_COMPLETE, 3, false);
        assert_eq!(
            (quick.kind, quick.class),
            (Kind::NodeRead, Class::Transient)
        );
        assert_eq!(quick.recovery(), Recovery::Retry);
        // The boundary is 90% of the timeout.
        assert_eq!(
            classify(CANNOT_COMPLETE, 225, false).kind,
            Kind::AppNotResponding
        );
        assert_eq!(classify(CANNOT_COMPLETE, 224, false).kind, Kind::NodeRead);
    }

    #[test]
    fn an_unanswered_delivering_call_may_have_taken_effect() {
        for elapsed in [3, 250] {
            let press = classify(CANNOT_COMPLETE, elapsed, true);
            assert_eq!(press.class, Class::UnknownOutcome, "{elapsed} ms");
            assert_eq!(press.recovery(), Recovery::CheckAppBeforeRetry);
            assert!(matches!(press.into_error("m"), Error::UnknownOutcome(_)));
        }
        assert_eq!(
            classify(CANNOT_COMPLETE, 250, true).kind,
            Kind::AppNotResponding
        );
        // Any status other than "no such element, attribute or action"
        // reached the app.
        for code in [-25200, -25201, -25203, -25212, -25213] {
            assert_eq!(
                classify(code, 1, true).class,
                Class::UnknownOutcome,
                "{code}"
            );
        }
    }

    #[test]
    fn a_delivering_call_the_system_refused_delivered_nothing() {
        let gone = classify(INVALID_ELEMENT, 1, true);
        assert_eq!((gone.kind, gone.class), (Kind::Stale, Class::Transient));
        assert!(matches!(gone.into_error("m"), Error::Unavailable(_)));
        // The values are the system header's: -25205 is
        // kAXErrorAttributeUnsupported and -25206 kAXErrorActionUnsupported.
        assert_eq!(
            (ATTRIBUTE_UNSUPPORTED, ACTION_UNSUPPORTED),
            (-25205, -25206)
        );
        for code in [ATTRIBUTE_UNSUPPORTED, ACTION_UNSUPPORTED] {
            let unsupported = classify(code, 1, true);
            assert_eq!(
                (unsupported.kind, unsupported.class, unsupported.code),
                (Kind::NotFound, Class::Definite, Some(code))
            );
            assert_eq!(unsupported.recovery(), Recovery::CheckAppView);
        }
        let disabled = classify(API_DISABLED, 1, true);
        assert_eq!(
            (disabled.kind, disabled.class),
            (Kind::PermissionMissing, Class::Definite)
        );
    }

    #[test]
    fn a_disabled_api_is_a_permission_problem_not_a_read_to_repeat() {
        let read = classify(API_DISABLED, 1, false);
        assert_eq!(
            (read.kind, read.class, read.code),
            (Kind::PermissionMissing, Class::Definite, Some(API_DISABLED))
        );
        assert!(!read.repeatable(1));
        assert_eq!(read.recovery(), Recovery::ToggleAccessibility);
    }

    #[test]
    fn every_kind_has_a_recovery_key_from_the_fixed_vocabulary() {
        let kinds = [
            Kind::Stale,
            Kind::NodeRead,
            Kind::NodeLimit,
            Kind::TimeLimit,
            Kind::TreeNotReady,
            Kind::ScreenLocked,
            Kind::NoWindows,
            Kind::NotFound,
            Kind::Ambiguous,
            Kind::IncompleteRegion,
            Kind::DraftMismatch,
            Kind::LocalInput,
            Kind::BindingChanged,
            Kind::ReceiptMissing,
            Kind::PermissionMissing,
            Kind::IdentityUnproven,
            Kind::AppNotResponding,
            Kind::OtherSpace,
        ];
        for kind in kinds {
            assert!(Recovery::ALL.contains(&kind.recovery()), "{kind:?}");
            let delivered = AxFailure::new(kind, "s").after_delivery();
            assert_eq!(
                delivered.recovery(),
                Recovery::CheckAppBeforeRetry,
                "{kind:?}"
            );
        }
        let mut keys: Vec<_> = Recovery::ALL.iter().map(|r| r.key()).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), Recovery::ALL.len());
        assert!(
            keys.iter()
                .all(|k| k.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'))
        );
    }
}
