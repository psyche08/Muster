#if canImport(SwiftUI)
import MusterCore

/// The Access page's `Policy` draft (archived ADR 0438 §6). The page edits every part
/// of the policy but `desk`, which only Settings › Shared Macs changes,
/// through its own intents. Every sharing write changes `Policy.desk`, so the
/// draft ignores `desk` when it decides whether Save is enabled and when a
/// new policy resets it, as app-core's `Msg::Policy` does for its own draft
/// (archived ADR 0436 §4). musterd keeps `Policy.desk` from its own state on a Save,
/// so a Save never undoes a share change either.
enum AccessPolicyDraft {
    /// The policy without its sharing part.
    static func withoutDesk(_ policy: Muster_V1_Policy) -> Muster_V1_Policy {
        var policy = policy
        policy.clearDesk()
        return policy
    }

    /// Whether the draft differs from the saved policy outside `desk`.
    static func edited(_ draft: Muster_V1_Policy, saved: Muster_V1_Policy) -> Bool {
        withoutDesk(draft) != withoutDesk(saved)
    }

    /// The draft after musterd sends a new policy. A change outside `desk`
    /// resets it, as before; a change only to `desk` keeps every edit and
    /// takes the new `desk`.
    static func next(_ draft: Muster_V1_Policy, old: Muster_V1_Policy, new: Muster_V1_Policy) -> Muster_V1_Policy {
        guard !edited(old, saved: new) else { return new }
        var draft = draft
        if new.hasDesk {
            draft.desk = new.desk
        } else {
            draft.clearDesk()
        }
        return draft
    }
}
#endif
