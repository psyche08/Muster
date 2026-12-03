//! macOS file protection (ADR 0378).
//!
//! Shared Rust owns everything about a protection rule: what it says
//! ([`Rule`], [`RuleSet`]), when it is valid, how it is stored, which
//! Endpoint Security targets must be watched for it ([`MuteTarget`]) and the
//! one decision function ([`Compiled::evaluate`]). Two processes use it:
//!
//! - the Endpoint Security system extension (root, `MusterFileGuard`), through
//!   the C ABI in `muster-fileguard-ffi`: it only translates kernel messages
//!   into [`Event`]s and answers with the [`Verdict`];
//! - `muster-app-core`, which validates the settings draft and projects the
//!   extension's [`ExtensionStatus`] for the shells.
//!
//! No I/O, no runtime: the extension's storage and the app's path
//! canonicalization live with their callers.

mod access;
mod engine;
mod fold;
mod names;
mod rules;
mod status;

pub use access::{Caller, Owner};
pub use engine::{
    CS_DEBUGGED, CS_FORCED_LV, CS_GET_TASK_ALLOW, CS_HARD, CS_INVALID_ALLOWED, CS_KILL,
    CS_REQUIRE_LV, CS_RUNTIME, CS_SIGNED, CS_VALID, Compiled, Decision, Event, EventKind, FREAD,
    FWRITE, MAX_NULLFS_VIEWS, MAX_SNAPSHOT_VIEWS, MAX_VIEWS, MOUNT_APFS, MOUNT_NULLFS,
    MOUNT_READ_ONLY, MuteKind, MuteTarget, O_TRUNC, Process, Role, Shown, Target, Verdict, View,
};
pub use names::{same_name, within};
pub use rules::{
    Allowed, FORMAT, FORMAT_VERSION, Field, MAX_ALLOWED, MAX_NOTE, MAX_PATH, MAX_RULES, Mode,
    Operation, Rule, RuleError, RuleSet, Scope, SigningTeam,
};
pub use status::{
    ClientState, EventRecord, ExtensionStatus, MAX_EVENTS, STATUS_FORMAT, Stats, TargetList,
};
