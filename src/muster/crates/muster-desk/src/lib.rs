//! Universal Control's portable desk input model (ADR 0422).
//!
//! The specification is `docs/DESK_INPUT_SPEC.md`; requirement numbers
//! (R..) in this crate's doc comments point into it. This crate is the
//! Shared Rust side of the macOS input adapter (R7, R8): everything here is
//! policy and data, with no OS calls, no I/O and no runtime, so it builds and
//! tests on every platform.
//!
//! - [`event`]: the typed portable event model that crosses processes and
//!   machines (R12–R19). Nothing else does: no serialized `CGEvent` bytes and
//!   no Flowbar helper or peer protocol (R5).
//! - [`keymap`]: the key code space, modifier flags and the macOS tables of
//!   Appendix A (R17–R27).
//! - [`validate`]: validation of every inbound event on the target (R28, R29)
//!   and of every shim record (R11).
//! - [`rate`]: source coalescing, target token buckets and bounded queues
//!   (R30–R32).
//! - [`geometry`]: panel mapping, layout validation and edge traversal
//!   without teleporting (R12, R72, R109), ported from Flowbar's MIT
//!   `DeskTopology` (notice in `docs/third-party/flowbar-MIT.txt`, R4).
//!
//! Written clean-room from the specification and its allowed sources only
//! (R1–R3).
//!
//! Open modules (ADR 0425), written outside the clean room on top of the
//! modules above:
//!
//! - [`arrange`]: the deterministic desk arranger, ported from Flowbar's MIT
//!   `DeskArranger` (notice in `docs/third-party/flowbar-MIT.txt`).
//! - [`doc`]: the replicated layout document, last-writer-wins on
//!   `(lamport, author)`, with inventory authority and the applied layer.
//! - [`run`]: the replicated run register: the release chord stops the desk,
//!   Resume starts a new epoch.

pub mod arrange;
pub mod doc;
pub mod event;
pub mod geometry;
pub mod keymap;
pub mod rate;
pub mod run;
pub mod validate;

pub use doc::{DeskDoc, Inventory, Replica, Stamp, Tile};
pub use event::{
    Button, Delta, DeskBody, DeskEvent, DeskPoint, Epoch, KeyCode, KeyboardType, LayoutClass,
    LocalPoint, Locks, Modifier, Modifiers, MomentumPhase, ScrollPhase, SourceTime,
};
pub use geometry::{GeometryError, Panel, Position, Rect, Topology};
pub use run::{Run, RunRegister};
pub use validate::{Admission, DropReason, Gates, StreamState};
