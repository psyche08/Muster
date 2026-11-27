//! What the service pushes to its watchers.

use crate::*;

/// What the service pushes to whoever watches.
#[derive(Clone, Debug)]
pub enum Event {
    ListChanged,
    Message {
        session: String,
        message: AgentMessage,
    },
    State(AgentSession),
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
