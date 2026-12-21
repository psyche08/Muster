//! macOS file protection (ADR 0023).
//!
//! Shared Rust owns everything about a protection rule: what it says
//! ([`Rule`], [`RuleSet`]), when it is valid, how it is stored, which
//! Endpoint Security targets must be watched for it ([`MuteTarget`]) and the
//! one decision function ([`Compiled::evaluate`]). Two processes use it:
//!
//! - the Endpoint Security system extension (root, `MusterFileGuard`), through
//!   the C ABI in `muster-fileguard-ffi`: it only translates kernel messages
//!   into [`Event`]s and answers with the [`Verdict`];
//! - `muster-app-core`, which validates the settings draft, imports another
//!   tool's policy ([`import_policy`]) and projects the extension's
//!   [`ExtensionStatus`] for the shells.
//!
//! The extension's process tree ([`Lineage`]) lets a rule name an ancestor
//! of the process that touches a file (ADR 0023).
//!
//! No I/O, no runtime: the extension's storage and the app's path
//! canonicalization live with their callers.

mod access;
mod engine;
mod fold;
mod import;
mod lineage;
mod names;
mod profile;
mod rules;
mod status;

pub use access::{Caller, Owner};
pub use engine::{
    Ancestry, CS_DEBUGGED, CS_FORCED_LV, CS_GET_TASK_ALLOW, CS_HARD, CS_INVALID_ALLOWED, CS_KILL,
    CS_REQUIRE_LV, CS_RUNTIME, CS_SIGNED, CS_VALID, Compiled, Decision, Event, EventKind, FREAD,
    FWRITE, MOUNT_APFS, MOUNT_NULLFS, MOUNT_READ_ONLY, MuteKind, MuteTarget, O_TRUNC, Process,
    Role, Target, Verdict,
};
pub use import::{Imported, import_policy};
pub use lineage::{Identity, Lineage, MAX_DEPTH, Pid};
pub use names::{same_name, within};
pub use profile::{
    ACCESS_PROFILE_IDENTIFIER, EXTENSION_IDENTIFIER, POLICY_DOMAIN, POLICY_FILE, POLICY_FILE_KEY,
    POLICY_FILE_NAME, POLICY_KEY, PROFILE_IDENTIFIER, STATE_DIR, access_profile,
    extension_requirement, policy_profile,
};
pub use rules::{
    Allowed, DEFAULT_PATHS, DroppedRule, FORMAT, FORMAT_V1, FORMAT_VERSION, Field, Listed,
    MAX_ALLOWED, MAX_NOTE, MAX_PATH, MAX_POLICY_NAME, MAX_RULES, Mode, Operation, Others,
    READ_GUARDS, Rule, RuleError, RuleSet, Scope, SigningTeam,
};
pub use status::{
    ClientState, EventRecord, ExtensionStatus, MAX_EVENTS, STATUS_FORMAT, Stats, TargetList,
};
