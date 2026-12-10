//! Universal Control's portable desk input model (ADR 0422) and desk engine
//! (ADR 0423).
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
//! - [`shim`]: the Rust side of the shim contract (R33–R82) as a trait the
//!   engine drives; `muster-platform` implements it over the C ABI.
//! - [`source`]: arbitration of every stream (R8, ported from Flowbar's MIT
//!   `DeskStreams` and `DeskSession`), modes, crossing and return
//!   (R106–R117, R145) and the source engine.
//! - [`target`]: the target engine: validation, injection, releases and
//!   their verification (R96–R100, R118–R132, R137).
//! - [`held`]: held keys and buttons on both sides of a stream, release
//!   triggers and the keepalive (R96–R100, R120–R122).
//! - [`click`]: click counting from source capture times (R118).
//! - [`scroll`]: scroll gesture binding and direction (R126–R128).
//! - [`policy`]: the engine's safety policy: the heartbeat loop and
//!   escapes (R83–R90), locked and Locked Use Macs (R91–R95), Secure Input
//!   (R133–R135), readiness and adapter failure (R143), crash recovery
//!   (R144), Muster Remote (R146), user activity (R147) and locking the
//!   desk together (ported from Flowbar's MIT `DeskLock`).
//! - `sim` (tests and the `sim` feature): an in-memory desk of several
//!   Macs with a fake shim and a controllable clock.
//!
//! Written clean-room from the specification and its allowed sources only
//! (R1–R3).
//!
//! `arrange`, `doc` and `run` are open modules (ADR 0425). So are
//! `admission`, per-target admission of desk visitors, and `wire`, the
//! `desk.v1` framing and conversions (ADR 0428), and `clipboard`, the clips
//! a desk shares, their transfer and its gate (ADR 0431).

pub mod admission;
pub mod arrange;
pub mod click;
pub mod clipboard;
pub mod doc;
pub mod event;
pub mod geometry;
pub mod held;
pub mod keymap;
pub mod policy;
pub mod rate;
pub mod run;
pub mod scroll;
pub mod shim;
#[cfg(any(test, feature = "sim"))]
pub mod sim;
pub mod source;
pub mod target;
pub mod validate;
pub mod wire;

pub use doc::{DeskDoc, Inventory, Replica, Stamp, Stored, Tile};
pub use event::{
    Button, Delta, DeskBody, DeskEvent, DeskPoint, Epoch, KeyCode, KeyboardType, LayoutClass,
    LocalPoint, Locks, Modifier, Modifiers, MomentumPhase, ScrollPhase, SourceTime,
};
pub use geometry::{GeometryError, Panel, Position, Rect, Topology};
pub use held::ReleaseTrigger;
pub use run::{Delivery, Run, RunRegister};
pub use shim::{Posted, Shim, ShimError, ShimResult, TapMode};
pub use source::{Focus, Mode, Outgoing, RouteInput, Session, SourceEngine, Streams};
pub use target::{Refusal, TargetConfig, TargetEngine};
pub use validate::{Admission, DropReason, Gates, StreamState};
