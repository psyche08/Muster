//! The agent service's error.
//!
//! A message is [`Text`]: its `Display` is the English, which logs and
//! code that compares error text use, and [`Error::named`] is the catalog
//! name a client renders in its own language (archived ADR 0412 slice 3b).

use crate::display_text::Text;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("not found: {0}")]
    NotFound(Text),
    #[error("invalid: {0}")]
    Invalid(Text),
    #[error("unavailable: {0}")]
    Unavailable(Text),
    #[error("conflict: {0}")]
    Conflict(Text),
    #[error("outcome unknown: {0}")]
    UnknownOutcome(Text),
    /// Not sent: an earlier write to the session has no provider receipt.
    /// `operation` binds an explicit user release before another send.
    #[error("conflict: {message}")]
    Unconfirmed { operation: String, message: Text },
    /// An operating-system error, as the system words it.
    #[error("io: {0}")]
    Io(String),
}

impl Error {
    /// The message's catalog name, without the kind, when it has one.
    pub fn named(&self) -> Option<muster_proto::v1::DisplayText> {
        match self {
            Error::NotFound(m)
            | Error::Invalid(m)
            | Error::Unavailable(m)
            | Error::Conflict(m)
            | Error::UnknownOutcome(m)
            | Error::Unconfirmed { message: m, .. } => m.display_text(),
            Error::Io(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The English stays what logs and comparisons read; the name is the
    /// message alone, for a client to render (archived ADR 0412 slice 3b).
    #[test]
    fn an_error_keeps_its_english_and_names_its_message() {
        let error = Error::Invalid(crate::display!(agent_errors::EMPTY_MESSAGE));
        assert_eq!(error.to_string(), "invalid: empty message");
        assert_eq!(
            crate::display_text::rendered(error.named().as_ref()),
            Some(muster_i18n::t!(agent_errors::EMPTY_MESSAGE).to_string())
        );
        assert_eq!(Error::Invalid("plain".into()).named(), None);
        assert_eq!(Error::Io("disk full".into()).named(), None);
    }
}
