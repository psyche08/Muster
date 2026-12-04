//! Shared rules and wire layout for the Windows secure-desktop helper
//! (ADR 0386). The SYSTEM helper itself lives in the binary target; this
//! library holds what the stream worker, the helper and the tests share.
pub mod frame;
pub mod gate;

/// The `MusterStream` service listens here for the enrolled account's
/// stream worker. Only LocalSystem may own it.
pub const PIPE_NAME: &str = r"\\.\pipe\MusterSecureSurface-v1";
/// The helper writes this byte once its frame section exists.
pub const READY: u8 = 1;
/// The well-known SID of LocalSystem.
pub const LOCAL_SYSTEM_SID: &str = "S-1-5-18";
