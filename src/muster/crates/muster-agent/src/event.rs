//! What the service pushes to its watchers.

use crate::*;

/// What the service pushes to whoever watches.
///
/// Messages and sessions are boxed: each is several hundred bytes (a message
/// more since its display-text fields, ADR 0412), and an unboxed one makes
/// every event in a broadcast channel that size.
#[derive(Clone, Debug)]
pub enum Event {
    ListChanged,
    Message {
        session: String,
        message: Box<AgentMessage>,
    },
    State(Box<AgentSession>),
    Interaction(PendingInteraction),
    InteractionResolved {
        session: String,
        interaction: String,
    },
    /// A desktop chat's known messages were replaced (a new generation of
    /// message ids); watchers reload its history.
    Reset {
        session: String,
    },
}
