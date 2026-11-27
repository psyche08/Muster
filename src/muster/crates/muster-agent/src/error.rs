//! The agent service's error.

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("not found: {0}")]
    NotFound(String),
    #[error("invalid: {0}")]
    Invalid(String),
    #[error("unavailable: {0}")]
    Unavailable(String),
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("outcome unknown: {0}")]
    UnknownOutcome(String),
    /// Not sent: an earlier write to the session has no provider receipt.
    /// `operation` binds an explicit user release before another send.
    #[error("conflict: {message}")]
    Unconfirmed { operation: String, message: String },
    #[error("io: {0}")]
    Io(String),
}
