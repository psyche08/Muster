# Documentation Index

| Document | Purpose |
|---|---|
| [ARCHITECTURE.md](ARCHITECTURE.md) | **The sole target architecture**: Codex / Claude Desktop and the other agent apps → Agent Halo; iTerm2 / Ghostty → independent adapters; all share Muster Networking + Hardware Security. A short entry page (overview, requirements, principles) with a map to its parts in [architecture/](architecture/): runtime, identity and trust, network, services, Agent Halo, Multica, migration, decisions, status and the legacy baseline. All new work follows it. |
| [MODULES.md](MODULES.md) | The module map: crate layers, the dependency rules CI enforces, where each product state machine lives, and which product knowledge is data. |
| [APP_PROFILES.md](APP_PROFILES.md) | The desktop app profile DSL: one TOML file per app (Codex, Claude Code, DeepSeek Harness, Orca) compiled into `muster_agent::profile`; schema, strategies, capabilities, how profiles are proven. |
| [PROTOCOL.md](PROTOCOL.md) | Wire formats: roster, pairing, links, relay transports, forwarding, vnet, muster-rpc. |
| [SECURITY.md](SECURITY.md) | Threat model and the invariants the code must keep. |
| [adr/](adr/README.md) | **Decision records, one per domain.** The index lists each domain's record and its fact document, the single source of truth for that domain's current state. Records written before 2026-12-18 are in [adr/archive/](adr/archive/README.md). |
| [RELEASES.md](RELEASES.md) | Published releases, newest first: what shipped, and how far each was verified. |
| [LOCKED_USE.md](LOCKED_USE.md) | Locked Use: short-lived signed authorization, temporary unlock, cover and relock; implementation boundaries and device acceptance. |
| [LOCKED_USE_STELLA_REVIEW.md](LOCKED_USE_STELLA_REVIEW.md) | Source comparison of Locked Use with the Stella reference project. |
| [AGENT_INTERFACE.md](AGENT_INTERFACE.md) | Agent catalog, conversation view, turn usage and file previews across clients; links to its dated field records. |
| [DESKTOP_WRITERS.md](DESKTOP_WRITERS.md) | How a prompt reaches a desktop agent app: the route order per provider, the delivery ledger and receipts. |
| [AGENT_CONTROL_DESIGN.md](AGENT_CONTROL_DESIGN.md) | Accessibility control of the agent apps, including structured question cards and Claude's cards. |
| [NATIVE_SESSIONS.md](NATIVE_SESSIONS.md) | Creating, resuming and ending sessions in the desktop agent apps. |
| [NATIVE_CLI.md](NATIVE_CLI.md) | Agent CLI sessions that Muster runs itself. |
| [CONVERSATION_WORKBENCH.md](CONVERSATION_WORKBENCH.md) | The conversation view, including the apps' Chat mode. |
| [ORCA_ADAPTER.md](ORCA_ADAPTER.md) | Orca integration. |
| [DEEPSEEK_HARNESS.md](DEEPSEEK_HARNESS.md) | The DeepSeek Harness plugin. |
| [CHAT_CATALOG.md](CHAT_CATALOG.md) | The desktop Chats catalog: sources, identity resolution, caching. |
| [MAC_APP.md](MAC_APP.md) | The Mac app and daemon: startup, permissions, settings and display strings. |
| [MAC_SETUP.md](MAC_SETUP.md) | The Mac startup setup sheet and permission checks. |
| [WINDOWS_APP.md](WINDOWS_APP.md) | The Windows app and agent. |
| [MOBILE_APPS.md](MOBILE_APPS.md) | The iPhone, Android and HarmonyOS apps. |
| [REMOTE_DESKTOP.md](REMOTE_DESKTOP.md) | Remote desktop: the service, viewers, authorization and the add-on. |
| [FILE_PROTECTION.md](FILE_PROTECTION.md) | FileGuard: the Endpoint Security extension and its policy. |
| [TERMINAL_DEV.md](TERMINAL_DEV.md) | Terminal adapters and their test environment. |
| [DESKTOP_UPDATES.md](DESKTOP_UPDATES.md) | Desktop updates (Velopack), permissions restart, packaging and the Multica runbook. Release records up to 1.0.94 are in `validation/`; later ones in [RELEASES.md](RELEASES.md). |
| [DIAGNOSTICS.md](DIAGNOSTICS.md) | Diagnostics, logs and problem reports. |
| [NETWORK_DIAGNOSTICS.md](NETWORK_DIAGNOSTICS.md) | Relay access diagnostics and dual-transport acceptance records. |
| [IOS_PERFORMANCE_DIAGNOSTICS.md](IOS_PERFORMANCE_DIAGNOSTICS.md) | Built-in iOS performance monitoring and log export. |
| [P0-validation.md](P0-validation.md) | Four physical-device checks for migration phase 0: purpose, procedure, criteria, fallback. |
| [third-party/](third-party/) | Notices for bundled third-party material. |
| [validation/](validation/) | Dated release, deployment and field records moved out of the reference documents, plus one-off validation reports. |
| [history/](history/) | Superseded architecture, design, test, and acceptance documents, including the AgentHalo UI specifications (`history/design/`). **Historical records only**: neither the target architecture nor a backlog. See [history/README.md](history/README.md) for the index. |

Documentation conventions:

- Update the architecture part that owns a topic when the target architecture changes; do not create another "v2" file. Record decisions in section 7 (`architecture/decisions.md`).
- Each domain has one decision record and one fact document ([adr/README.md](adr/README.md)). Keep the fact document current in the change that alters the domain, and amend the record instead of adding a dated section or a new record.
- Keep documents progressively disclosed: a short entry page first, detail in parts linked from it, so a reader loads only what a change needs.
- Put one-off verification and field-investigation records in `history/`, with a date in the filename.
- Do not add more acceptance-gate documents; record each phase's exit criteria in the table in section 5 (`architecture/migration.md`).
