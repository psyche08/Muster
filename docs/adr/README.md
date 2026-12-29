# Architecture Decision Records

One record per domain. A record states the decisions in force for its domain
and why; its fact document describes the domain's current state and is the
single source of truth for it. A later change on the same subject amends the
record (its "Amendments" section lists them) instead of taking a new number.
A change that makes no decision needs no record: its commits carry an
`ADR: none — <reason>` trailer. See
[AGENTS.md](../../AGENTS.md#architecture-decision-records-adr) and
[ADR 0001](0001-repository-process.md).

Numbering restarted at 0001 on 2026-12-18. The earlier records are in
[archive/](archive/README.md) under their old numbers, which are not ADR
numbers any more: each names the record that replaced it. Release records are
in [RELEASES.md](../RELEASES.md). The target architecture remains
[ARCHITECTURE.md](../ARCHITECTURE.md); a record does not revive code on its
delete list.

New records use [template.md](template.md).

| ADR | Domain | Decision | Fact document | Status |
| --- | --- | --- | --- | --- |
| [0001](0001-repository-process.md) | repo-process | Repository process | [AGENTS.md](../../AGENTS.md) | Accepted |
| [0002](0002-network.md) | network | Network transport, recovery and the virtual network | [architecture/network.md](../architecture/network.md) | Accepted |
| [0003](0003-identity-and-access.md) | identity-access | Identity, membership and access | [architecture/identity-and-trust.md](../architecture/identity-and-trust.md) | Accepted |
| [0004](0004-locked-use.md) | locked-use | Locked Use | [LOCKED_USE.md](../LOCKED_USE.md) | Accepted |
| [0005](0005-desktop-writers.md) | desktop-send | Desktop Writers and Send Delivery | [DESKTOP_WRITERS.md](../DESKTOP_WRITERS.md) | Accepted |
| [0006](0006-accessibility-control.md) | ax-control | Accessibility control of the desktop agent apps | [AGENT_CONTROL_DESIGN.md](../AGENT_CONTROL_DESIGN.md) | Accepted |
| [0007](0007-native-desktop-sessions.md) | native-sessions | Native desktop sessions | [NATIVE_SESSIONS.md](../NATIVE_SESSIONS.md) | Accepted |
| [0008](0008-native-cli-sessions.md) | cli-sessions | Native CLI sessions | [NATIVE_CLI.md](../NATIVE_CLI.md) | Accepted |
| [0009](0009-session-catalog.md) | session-catalog | Session catalog | [CHAT_CATALOG.md](../CHAT_CATALOG.md) | Accepted |
| [0010](0010-conversation-view.md) | conversation-ui | Conversation view | [CONVERSATION_WORKBENCH.md](../CONVERSATION_WORKBENCH.md) | Accepted |
| [0011](0011-orca.md) | orca | Orca | [ORCA_ADAPTER.md](../ORCA_ADAPTER.md) | Accepted |
| [0012](0012-deepseek-harness.md) | deepseek-harness | DeepSeek Harness | [DEEPSEEK_HARNESS.md](../DEEPSEEK_HARNESS.md) | Accepted |
| [0013](0013-agent-providers.md) | providers | Agent providers | [AGENT_INTERFACE.md](../AGENT_INTERFACE.md) | Accepted |
| [0014](0014-multica.md) | multica | Multica | [multica.md](../architecture/multica.md) | Accepted |
| [0015](0015-terminals.md) | terminals | Terminals | [TERMINAL_DEV.md](../TERMINAL_DEV.md) | Accepted |
| [0016](0016-remote-desktop.md) | remote-desktop | Remote Desktop | [REMOTE_DESKTOP.md](../REMOTE_DESKTOP.md) | Accepted |
| [0017](0017-desk-and-displays.md) | desk | Desk and Displays | [desk-and-displays.md](../architecture/desk-and-displays.md) | Accepted |
| [0018](0018-mac-app.md) | apple-app | The Mac app and daemon | [MAC_APP.md](../MAC_APP.md) | Accepted |
| [0019](0019-windows-app.md) | windows-app | The Windows app | [WINDOWS_APP.md](../WINDOWS_APP.md) | Accepted |
| [0020](0020-mobile-apps.md) | mobile-apps | The mobile apps | [MOBILE_APPS.md](../MOBILE_APPS.md) | Accepted |
| [0021](0021-updates-and-distribution.md) | updates-distribution | Updates and distribution | [DESKTOP_UPDATES.md](../DESKTOP_UPDATES.md) | Accepted |
| [0022](0022-diagnostics.md) | diagnostics | Diagnostics | [DIAGNOSTICS.md](../DIAGNOSTICS.md) | Accepted |
| [0023](0023-file-protection.md) | file-protection | File Protection | [FILE_PROTECTION.md](../FILE_PROTECTION.md) | Accepted |
| [0024](0024-add-ons.md) | addons | Add-ons | [l4forwarder](../../addons/l4forwarder/README.md), [code-review-agent](../../addons/code-review-agent/README.md), [ax-agent](../../addons/ax-agent/README.md) | Accepted |
| [0025](0025-reply-and-upload-display.md) | ax-control, conversation-ui | Missing reply cards and upload display | [Agent control](../AGENT_CONTROL_DESIGN.md), [Conversation](../CONVERSATION_WORKBENCH.md) | Accepted |
| [0026](0026-original-conversation-images.md) | conversation-ui | Open original images | [Conversation](../CONVERSATION_WORKBENCH.md) | Accepted |
| [0027](0027-new-session-targets.md) | orca, deepseek-harness, mobile-apps | Named Orca and DSH session targets | [Orca](../ORCA_ADAPTER.md), [DSH](../DEEPSEEK_HARNESS.md) | Accepted |
| [0028](0028-session-places.md) | mobile-apps, ax-control | Refresh places for the selected provider | [Mobile apps](../MOBILE_APPS.md) | Accepted |
| [0029](0029-exported-image-links.md) | conversation-ui | Exported image links | [Conversation](../CONVERSATION_WORKBENCH.md) | Accepted |
| [0030](0030-native-ax-recovery.md) | ax-control, native-sessions | Native AX recovery under the current grant | [Agent control](../AGENT_CONTROL_DESIGN.md) | Accepted |
| [0031](0031-codex-project-dialog.md) | ax-control, native-sessions | Recover the empty Codex project picker | [Native sessions](../NATIVE_SESSIONS.md) | Accepted |
| [0032](0032-claude-model-notice.md) | ax-control, native-sessions | Claude upgrade notice on creation | [Native sessions](../NATIVE_SESSIONS.md) | Accepted |
| [0033](0033-model-gateway.md) | model-gateway | Host model gateway and protocol conversion | [Model gateway](../MODEL_GATEWAY.md) | Accepted |
