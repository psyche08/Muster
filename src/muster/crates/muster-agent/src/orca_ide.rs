//! Orca.app (bundle `com.stablyai.orca`), ADR 0340. Not the `orca` CLI
//! session namespace: that name is Muster's own CLI runtime (ADR 0322), and
//! nothing in this module emits or accepts an `orca:` session id.
//!
//! Orca keeps its chat sessions in a SQLite store and offers a local
//! runtime RPC. [`store`] and [`journal`] read the store, read-only, and
//! work while the app is closed. [`rpc`] is the control route: the request
//! grammar, the method allowlist, the version gate and a verified
//! connection. The RPC stays off until its switch is on; the readers do not
//! depend on it. [`create`] reads the answers a session creation needs.

pub mod create;
pub mod journal;
pub mod rpc;
pub mod store;
