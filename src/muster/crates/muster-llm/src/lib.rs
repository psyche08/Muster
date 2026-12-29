//! Protocol adapters and the model gateway policy. No access to credentials or sockets.
#![forbid(unsafe_code)]
pub mod route;
pub mod wire;

/// Include this notice with the installed application.
pub const CC_SWITCH_LICENSE: &str = include_str!("../LICENSE-CC-Switch");
