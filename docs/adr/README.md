# Architecture Decision Records

Every repository change carries a numbered ADR or an update to the ADR for the
same decision. See [AGENTS.md](../../AGENTS.md#architecture-decision-records-adr).
The target architecture remains [ARCHITECTURE.md](../ARCHITECTURE.md); an ADR
records a specific decision and does not revive code on its delete list.

| ADR | Status | Decision |
| --- | --- | --- |
| [0001](0001-require-adr-for-changes.md) | Accepted | Require an ADR for every change |
| [0002](0002-provider-limits-and-bounded-relay-probes.md) | Accepted | Provider pagination and loss-tolerant bounded relay probes |
| [0003](0003-confirmed-conversation-workbench.md) | Accepted, retrospective | Confirmed terminal execution and origin-bound result return |
| [0004](0004-transport-recovery-and-stable-vnet-owner.md) | Accepted | Socket failure recovery under a stable Node and Vnet owner |
| [0005](0005-isolate-desktop-rpc-requests.md) | Accepted | Isolate desktop RPC forwarding and retain desktop authorization |

| [0006](0006-desktop-presence-and-console-routing.md) | Proposed | Desktop Presence enrollment and console routing |

| [0007](0007-desktop-manual-locked-use.md) | Accepted | Desktop manual Locked Use and selection observation |

| [0008](0008-complete-delayed-vnet-startup.md) | Accepted | Complete delayed Vnet startup independently of callers |

| [0009](0009-task-contract-and-runtime-manifest.md) | Proposed | Provide Muster as a Multica runtime behind a shim command |

| [0010](0010-native-sidebar-metadata.md) | Accepted | Recognize bounded native sidebar metadata |

| [0011](0011-linux-ci-artifact-budget.md) | Accepted | Keep Linux CI within platform and storage limits |

| [0012](0012-pairing-presence-promotion.md) | Accepted | Promote the verified pairing link to online |

| [0013](0013-ci-must-be-askable.md) | Accepted | CI has to be runnable on demand, and "no checks" is not a pass |

| [0014](0014-recovery-test-races.md) | Accepted | Fix the recovery tests' own races |

| [0015](0015-offering-a-task-runtime-is-opt-in.md) | Accepted | Offering this machine as a task runtime is opt-in |
| [0016](0016-suspend-hosted-actions-budget.md) | Accepted | Suspend hosted Actions at the owner's budget request |
| [0017](0017-claude-question-submit-activation.md) | Accepted | Activate Claude Submit through verified keyboard focus |

| [0018](0018-codex-approval-conversation-scope.md) | Accepted | Scope native Codex approvals to the conversation |

| [0019](0019-submit-focus-sampling.md) | Accepted | Sample Submit focus immediately before activation |

| [0020](0020-submit-window-focus-proof.md) | Accepted | Verify Submit focus within the addressed application window |

| [0021](0021-desktop-startup-retry.md) | Accepted | Retry complete desktop startup through Shared Rust |

| [0022](0022-sanitize-current-public-tree.md) | Accepted | Sanitize the current public source tree |

| [0023](0023-bootstrap-sanitized-repository.md) | Accepted | Bootstrap a sanitized repository with one commit |

| [0024](0024-cloud-external-testing-opt-in.md) | Accepted; hosted configuration pending | Make Cloud external testing opt-in |

| [0025](0025-ignore-the-scheduler-token-in-the-working-tree.md) | Accepted | Ignore the scheduler token that sits in the working tree |

| [0026](0026-cloud-trust-and-native-diagnostics.md) | Accepted | Platform Cloud trust and bounded native diagnostics |

| [0027](0027-native-send-scan-reuse.md) | Accepted | Reuse native send scans and batch control metadata |

| [0028](0028-codex-async-card-completion.md) | Accepted | Preserve live asynchronous Codex cards after turn completion |

| [0029](0029-bounded-conversation-projection.md) | Accepted | Bound initial conversation layout with Rust-owned history paging |

| [0030](0030-ios-recycled-conversation.md) | Accepted | Recycle iOS conversation rows while retaining Rust pagination |

| [0031](0031-transcript-disclosure-state.md) | Accepted | Retain transcript disclosure choices across cell reuse |

| [0032](0032-remove-cache-ttl-display.md) | Accepted | Simplify conversation metadata and collapse file changes |

| [0033](0033-managed-terminal-compatibility.md) | Accepted | Recover managed terminals and attach existing desktop clients |

| [0034](0034-transcript-window-continuity.md) | Accepted | Preserve transcript continuity across paging and tabs |

| [0035](0035-native-terminal-dev.md) | Accepted | Select native terminal hosts and isolate local development |
| [0036](0036-terminal-simulation-coverage.md) | Accepted | Preserve native terminal events and bound cancelled requests |

| [0037](0037-apple-recycled-history.md) | Accepted | Recycle desktop transcripts and load larger history pages near the top |

| [0038](0038-client-send-diagnostics.md) | Accepted | Export content-free client send phases and error codes |

| [0039](0039-exact-session-navigation.md) | Accepted | Recover absent Claude sidebar rows by exact session navigation |

| [0040](0040-desktop-navigation-identity.md) | Accepted | Map Claude navigation to its desktop identity |

| [0041](0041-macos-transcript-geometry.md) | Accepted | Fix desktop transcript measurement and wheel-driven history |

| [0042](0042-history-anchor-during-scroll.md) | Accepted | Preserve reading anchors while history arrives during scrolling |

| [0043](0043-ordered-terminal-input.md) | Accepted | Serialize and bound remote terminal input in Shared Rust |

| [0044](0044-ghostty-creation-under-locked-use.md) | Accepted | Bind Ghostty creation to a one-shot terminal-scoped unlock |

| [0045](0045-native-send-fast-path.md) | Accepted | Bound native send scans and settle receipts after relocking |

| [0046](0046-send-recovery-and-quiet-admission.md) | Accepted | Recover send outcomes without replay and wait for quiet before navigation |

| [0047](0047-transcript-reading-anchor-parity.md) | Accepted | One reading-anchor policy for both Apple transcripts |

| [0048](0048-admitted-send-acknowledgement.md) | Accepted | Acknowledge a send against the conversation, not only its outcome |

| [0049](0049-web-window-onto-one-origin.md) | Proposed | A web window onto one origin, fetched by the person's own browser |

| [0050](0050-paired-release-1-0-94.md) | Accepted | Land the outstanding branches and release them as 1.0.94 (85) |

| [0051](0051-multica-management-and-live-catalog.md) | Accepted | Manage Multica containers and subscribe to session catalogs |

| [0052](0052-targeted-multica-deployment.md) | Accepted | Deploy Multica management and relocate the existing workspace root |

| [0053](0053-multica-native-workbench-and-runtime-routing.md) | Accepted | Native read-only Multica workbench; desktop execution still pending |

| [0054](0054-native-multica-targeted-installation.md) | Accepted | Targeted installation of the native Multica workbench |

| [0055](0055-clear-every-input-before-a-submission.md) | Accepted | Clear every input before a submission; hold a quiet cover |

| [0056](0056-bounded-scans-skip-transcripts-and-retry-vanished-nodes.md) | Accepted | Session scans skip transcripts; control scans retry a vanished node |

| [0057](0057-targeted-deployment-1-1-0.md) | Accepted | Targeted deployment of 1.1.0 (90) and device acceptance |

| [0058](0058-duplicate-views-use-the-main-window.md) | Accepted | Several views of one conversation use the main window's view |

| [0059](0059-first-public-apple-release.md) | Accepted; iOS review pending | First public Apple release and PR-only main |

| [0060](0060-multica-runtime-recovery.md) | Proposed | Recover native runtime execution after release upgrades |

| [0061](0061-send-receipt-format-and-manual-resolution.md) | Accepted | Provider URL formatting and explicit send resolution |

| [0062](0062-scoped-composers-and-send-preparation-outcomes.md) | Accepted | Scoped composers and complete send-preparation diagnostics |

| [0063](0063-queue-receipts-use-provider-text-matching.md) | Accepted | Provider-aware queued-message confirmation and display matching |

| [0064](0064-multica-native-runtime.md) | Accepted; acceptance pending | Desktop-first Multica runtime adapters (draft ADR 0055) |

| [0065](0065-native-session-identity-and-warm-creation.md) | Accepted; acceptance pending | Native session identity and warm Claude creation (draft ADR 0056) |

| [0066](0066-native-codex-project-identity.md) | Proposed | Selected project identity (draft ADR 0057) |

| [0067](0067-paired-release-1-1-4.md) | Accepted; release pending | Integrate runtime recovery and publish Apple 1.1.4 |

| [0068](0068-send-retry-and-ignore.md) | Accepted | Retry and ignore unconfirmed-send notices |

| [0069](0069-composer-return-key.md) | Accepted | Enter sends and Shift+Enter inserts a newline |

| [0070](0070-paired-release-1-1-5.md) | Accepted; release pending | Publish paired Apple 1.1.5 |

| [0071](0071-small-change-execution.md) | Accepted | Bound the execution cost of small changes |

| [0072](0072-multica-install-dialog.md) | Accepted; device acceptance pending | Guided Multica installation with live logs |

| [0073](0073-deepseek-harness-session-viewing.md) | Accepted; driving superseded by 0074; viewing revised by 0106 | View DeepSeek Harness sessions; do not drive the app yet |

| [0074](0074-deepseek-harness-plugin-control.md) | Accepted; installed daemon and phone remote control accepted on 1.1.8; locked-screen transaction pending | Drive DeepSeek Harness through a Muster plugin inside the app |

| [0075](0075-claude-registry-entries-without-cli-session.md) | Accepted; fix installed in 1.1.8 on three Macs; phone send acceptance pending | A Claude conversation without a CLI session hides no other |

| [0076](0076-paired-release-1-1-6.md) | Accepted; published and installed on one Mac | Publish Apple 1.1.6 to the OTA page and this Mac |

| [0077](0077-multica-runtime-state-and-manual-upgrade.md) | Accepted; device and end-to-end acceptance pending | Record the managed Multica bridge, read-only version and migration state, manual upgrade boundary |
| [0078](0078-multica-daemon-detection-without-pid-file.md) | Accepted; device probe passed, end-to-end acceptance pending | Detect the Multica guest daemon without a pid file |
| [0079](0079-install-multica-daemon-detection-fix.md) | Accepted; installed on one Mac, publication pending | Install the Multica daemon-detection fix as desktop 1.1.7 (97) |
| [0080](0080-session-list-scan-prunes-conversation-views.md) | Accepted; shipped in 1.1.8; refined by 0091 for apps whose sidebar shares the conversation view | The desktop session-list scan prunes conversation views |
| [0081](0081-paired-release-1-1-8.md) | Accepted; published and installed on three Macs; provider send acceptance pending | Publish Apple 1.1.8 (98) and install it on the three Macs |
| [0082](0082-progressive-architecture-documentation.md) | Accepted | Progressive disclosure: ARCHITECTURE.md split into parts; release, field and deployment records moved to docs/validation/ |
| [0083](0083-idle-compaction.md) | Accepted, amended by [0087](0087-idle-compaction-on-a-locked-or-busy-mac.md); device acceptance pending | Opt-in `/compact` for Claude Code conversations idle 30-60 minutes |
| [0084](0084-keep-awake-menu.md) | Accepted; released in 1.1.9 (99) and running on three Macs | Keep Awake and Keep Screen On in the Mac app menu, through `caffeinate` |
| [0085](0085-paired-release-1-1-9.md) | Accepted; published and installed on three Macs | Publish Apple 1.1.9 (99) and install it on the three Macs |
| [0086](0086-dsh-session-chrome-and-trace.md) | Accepted; macOS/iOS builds and synthetic rendering verified, device interaction pending | DSH-style session header/tabs, a turn-grouped trace page with time overview and inspector, and a third DeepSeek conversation style |
| [0087](0087-idle-compaction-on-a-locked-or-busy-mac.md) | Accepted; device acceptance pending | Idle compaction on a locked Mac through an unattended Locked Use lease, and with a top-right notice while the Mac is in use |
| [0088](0088-unattended-desktop-updates.md) | Accepted; signed feed published with 1.1.10, unattended update pending | Unattended desktop updates through the signed Velopack feed, with a new feed signing key |
| [0089](0089-paired-release-1-1-10.md) | Accepted; published, on GitHub and installed on three Macs | Publish Apple 1.1.10 (100) and install it on the three Macs |
| [0090](0090-reuse-transcript-heads-between-rescans.md) | Accepted; implementation verified, installed acceptance pending | Reuse parsed transcript heads between catalog rescans, so the session list updates without a 2 s scan |
| [0091](0091-prune-conversation-views-only-where-separate.md) | Accepted; device acceptance passed on desktop 1.1.11 | Prune conversation views only in apps that expose them apart |
| [0092](0092-paired-release-1-1-11.md) | Accepted; published, installed on two Macs; third-Mac delivery via signed feed pending | Publish Apple 1.1.11 (101) and install it on the three Macs |

| [0093](0093-app-and-cli-capability-control-design.md) | Proposed; design only | Separate App and CLI sessions, route typed capabilities through plugins or AX, and recover operations without replay |
| [0094](0094-local-plugin-contract-and-receipt-recovery.md) | Accepted; local App host verified | Bind local App plugin operations and recover native send receipts without changing device interfaces |
| [0095](0095-shared-ax-navigation-and-preparation.md) | Accepted; installed Codex phone-send baseline verified; broader App acceptance pending | Share bounded AX navigation and reuse verified preparation |

| [0096](0096-question-editor-preparation.md) | Accepted; source verified, installed question acceptance pending | Rebind and refresh question editors during preparation |
| [0097](0097-task-scoped-scheduler-grant-for-locked-use.md) | Accepted; source and tests verified | Let one local task's scheduler grant run bounded desktop operations under this Mac's own Locked Use lease |

| [0098](0098-focused-question-field-deletion.md) | Accepted; installed candidates failed; see 0101 | Delete a proven question-editor selection through the application |

| [0099](0099-local-claude-identity-and-permission-cards.md) | Accepted; device acceptance pending | Local Claude UUID mapping and fresh permission cards |

| [0100](0100-locked-claude-permission-cards.md) | Accepted; verification pending | Observe and retain local Claude permission cards across lock |

| [0101](0101-question-placeholder-projection.md) | Accepted; device acceptance pending | Recognize the empty optional question reply projection |

| [0102](0102-session-sections-hierarchy-search.md) | Accepted; source verified, device acceptance pending | Native session sections, Claude hierarchy and conversation search |

| [0103](0103-visible-tabs-and-provider-aggregation.md) | Accepted; source verified, device acceptance pending | Show every session tab and aggregate All devices by provider |

| [0104](0104-three-category-session-catalog.md) | Accepted; source verified, device acceptance pending | Aggregate sessions into Pin, Section and Recent only |

| [0105](0105-l4forwarder-addon.md) | Accepted; deployment superseded by 0107; TCP device acceptance passed, UDP partly verified | Forward loopback-only member services with the l4forwarder addon |

| [0106](0106-deepseek-harness-session-adaptation.md) | Accepted; source and rendering verified, device acceptance pending | Adapt DeepSeek Harness sessions on every surface |

| [0107](0107-l4forwarder-in-muster-app.md) | Accepted; polling superseded by 0108; release and device migration pending | Ship l4forwarder in Muster.app and let musterd run it |

| [0108](0108-watch-l4forwarder-configuration.md) | Accepted; source verified, release pending | Watch the l4forwarder configuration instead of polling it |

| [0109](0109-uuid-session-refresh-and-permission-lifetime.md) | Accepted; verification pending | UUID metadata reconciliation, message recency and permission lifetime |

| [0110](0110-native-groups-paging-and-session-entry.md) | Accepted; verification pending | Native group pages of ten main sessions and immediate session metadata |

| [0111](0111-native-organization-ax-and-file-confirmation.md) | Accepted; verification pending | Native organization with AX controls and file readback |

| [0112](0112-silent-native-catalog-read-failures.md) | Accepted; verification pending | Ignore native catalog read failures in the interface |

| [0113](0113-pin-only-session-catalog.md) | Accepted; verification pending | Show only Pin and the ordinary session list |

| [0114](0114-restore-unlanded-1-0-21-field-fixes.md) | Accepted; source verified, release pending | Restore two 1.0.21 field fixes that never landed |

| [0115](0115-target-scoped-local-input.md) | Accepted; source and tests verified, device acceptance pending | Count only local input that could reach the target app |

| [0116](0116-failure-screenshot-analysis.md) | Accepted; source, tests and device acceptance verified | Look at a failed native send with the user's own LLM |

| [0117](0117-bounded-view-cache-and-empty-pin.md) | Accepted; source verified, device acceptance pending | Bound the view cache on disk and drop an empty Pin |

| [0118](0118-sweep-past-an-unreadable-worktree.md) | Accepted; source and tests verified | Sweep past a worktree that cannot answer for itself |
| [0119](0119-ignore-loose-credential-files.md) | Accepted; source verified | Ignore the credential file types the fleet actually keeps loose |
| [0120](0120-locked-control-without-a-per-operation-signature.md) | Accepted; source and tests verified | `locked.control` authorizes Locked Use without a per-operation signature |
| [0121](0121-generated-xcode-project-follows-project-yml.md) | Accepted; source verified, fleet build pending | `project.yml` is the Mac project's only version, and drift is reported |
| [0122](0122-wait-for-the-app-to-exit-before-replacing-it.md) | Accepted; source verified, install verified | Wait for Muster to exit before replacing its bundle |
| [0123](0123-the-daemon-leaves-the-dock.md) | Superseded by 0127 | The daemon leaves the Dock instead of moving out of the bundle |
| [0124](0124-prompt-for-screen-recording-and-move-terminal-authorization.md) | Accepted; partly superseded by ADR 0125 and ADR 0227 | Prompt for Screen Recording at startup, and move terminal authorization to the Terminals page |
| [0125](0125-screen-recording-is-the-bundles-and-only-a-restart-takes-it.md) | Accepted; source and tests verified, device evidence recorded | Screen Recording is the bundle's grant, and only a daemon restart takes it |
| [0126](0126-multica-bridge-follows-the-container-gateway.md) | Accepted; source and tests verified, installation and runtime pending | The Multica runtime bridge follows the container gateway |
| [0127](0127-the-daemon-stays-out-of-launch-services.md) | Accepted; premise corrected by 0131 | The daemon stays out of Launch Services instead of leaving the Dock |
| [0128](0128-the-panel-helper-keeps-its-own-identity.md) | Accepted; source verified | The panel helper keeps its own identity |
| [0129](0129-ask-ax-for-windows-by-name.md) | Accepted; premise withdrawn by 0131 | Ask the Accessibility API for windows by name, not by walking children |
| [0130](0130-mount-the-multica-data-image-before-the-container-starts.md) | Accepted; mount step superseded by 0133 after the install acceptance failed | Mount the Multica data image before the container starts |
| [0131](0131-a-locked-screen-explains-the-missing-windows.md) | Accepted; measured locked and unlocked on three apps | A locked screen explains the missing windows |
| [0132](0132-restore-the-daemons-background-registration.md) | Accepted; timeline measured, install acceptance passed; call replaced by 0164 | Restore the daemon's background registration, and the Dock tile goes |
| [0133](0133-mount-the-multica-data-image-as-the-user.md) | Accepted; source and tests verified, install acceptance passed | Mount the Multica data image as the user, not through diskutil |
| [0134](0134-activate-claude-next-and-back-by-keyboard-focus.md) | Accepted; installed in 1.1.22 on three Macs, live card acceptance pending | Activate Claude's Next and Back through keyboard focus |
| [0135](0135-give-session-watches-the-forwarding-budget.md) | Accepted; installed in 1.1.22 on three Macs, runtime acceptance pending | Give session watches the forwarding budget and report why they ended |
| [0136](0136-settle-relay-carrier-switches.md) | Accepted; installed in 1.1.22 on three Macs, switch counts pending | Settle relay carrier switches |
| [0137](0137-keep-the-desktop-apps-log-in-a-file.md) | Accepted; installed in 1.1.22, the log file verified on three Macs | Keep the desktop app's log in a file |
| [0138](0138-paired-release-1-1-22.md) | Accepted; published and installed on three Macs | Publish Apple 1.1.22 (112) and install it on the three Macs |
| [0139](0139-cache-macos-transcript-row-measurements.md) | Accepted; installed acceptance pending | Reuse unchanged macOS transcript row measurements |
| [0140](0140-resolve-cargo-output-through-cargo-target-dir.md) | Accepted; macOS, iOS and Android builds verified in both modes | Resolve Cargo output through CARGO_TARGET_DIR |

| [0141](0141-multica-service-and-dsh-app-bridge-design.md) | Proposed; design only | Separate Multica session ownership, DSH App bridging and opt-in remote service |

| [0142](0142-session-history-and-live-push-latency.md) | Accepted; source verified, installed acceptance pending | Keep session history and live pushes independent of catalog work |

| [0143](0143-paired-release-1-1-23.md) | Accepted; published and installed on three Macs; cleanup verified; iPhone deferred | Publish Apple 1.1.23 (113) from main and install the fleet |

| [0144](0144-local-release-and-independent-installation.md) | Accepted; three Mac installations verified | Local Apple release and independent installation jobs |

| [0145](0145-isolate-slow-subscriptions-and-bound-chat-entry.md) | Accepted; source verified, release pending | Isolate slow subscriptions and bound chat entry history |

| [0146](0146-request-streams-over-the-quic-peer-pool.md) | Accepted; verification pending | Requests own service streams over the QUIC peer pool |

Copy [template.md](template.md), choose the next unused four-digit number and a
short descriptive filename, and add it above. Commit the decision alongside its
implementation. Add later evidence without erasing earlier acceptance limits;
superseding decisions get new numbers and bidirectional links.

| [0147](0147-correlated-session-load-diagnostics.md) | Accepted | Correlate session entry, transport, history and native model application |

| [0148](0148-per-device-provider-catalog-pages.md) | Accepted | Load ten conversations per device/provider on entry and continuation |

| [0149](0149-multica-ownership-reservations.md) | Accepted; foundation verified | Durable Multica ownership reservations and isolated DSH App contract probe |

| [0150](0150-remote-desktop-session-creation.md) | Accepted; source, tests and builds verified; device acceptance pending | Create Claude and Codex desktop sessions from another device, including on a locked Mac |

| [0151](0151-session-reconciliation-and-retry-evidence.md) | Accepted; source verified, device acceptance pending | Preserve same-ID updates and prove retry/foreground history application |

| [0152](0152-install-1-1-26-for-desktop-session-acceptance.md) | Accepted; installed on the operator's Mac, acceptance continued in ADR 0154 | Install Apple 1.1.26 (116) to accept desktop session creation on the Macs |
| [0153](0153-large-session-history-costs.md) | Accepted; source verified, device acceptance pending | Bound repeated cache, validation, provider history and display work |
| [0154](0154-wait-for-slow-codex-windows.md) | Accepted; installed, local Codex creation accepted, scheduler recovered; Claude, remote and locked creation pending | Wait up to 90 s for slow Codex windows before navigation, and install 1.1.27 (117) |
| [0155](0155-remove-finish-session-script.md) | Accepted | Remove `scripts/finish-session.sh`; land with the AGENTS.md steps run directly |
| [0156](0156-container-process-resource-lifecycle.md) | Accepted; source verified; runtime installed, container migrated to init; end-to-end pending; patched runtime replaced by an unpatched 1.7.1 on 2026-11-28; daemon probe moved into a guest shell by ADR 0456 | Bound container exec resources and wrapper reconciliation |
| [0157](0157-publish-apple-1-1-27.md) | Accepted | Publish the paired macOS and iOS 1.1.27 (117) OTA release |
| [0158](0158-queued-message-actions-and-codex-paginated-runtime.md) | Accepted; source and tests verified, installation and runtime acceptance pending | Retire Claude queued prompts by dequeue priority and Send now requeues, add queued Send now and Delete actions, and read paginated Codex runtime state |
| [0159](0159-grow-the-history-window.md) | Accepted; source and tests verified, installation and device acceptance pending | Grow the conversation history window on earlier and newer navigation, up to 1,000 records, instead of sliding it |
| [0160](0160-turn-pages-and-work-on-demand.md) | Accepted; source and tests verified, installation and device acceptance pending | Page conversation history by turns as an outline, and load a completed turn's work only when its Worked group is expanded |
| [0161](0161-multica-task-session-isolation.md) | Accepted; device acceptance pending | Enforce registered task ownership and expose scoped Multica browsing |
| [0162](0162-multica-workbench-operations.md) | Accepted; local slice verified, device acceptance pending | Edit Multica agents and operate issues through the host workbench |
| [0163](0163-multica-dsh-task-sessions.md) | Accepted; device acceptance pending | Create and reopen task sessions in the running DSH App |
| [0164](0164-the-daemons-main-thread-serves-the-window-server.md) | Accepted; scratch-bundle runtime verified, installation pending | The daemon's main thread serves the window server's event queue |
| [0165](0165-a-locked-permission-card-read-reserves-no-provider-queue.md) | Accepted; source verified, locked-device acceptance pending | A locked permission-card read reserves no provider queue |
| [0166](0166-release-apple-1-1-28.md) | Accepted; published and installed on three Macs; iPhone installation pending | Release Apple 1.1.28 (118) from `main` to every Mac and iPhone, after fixing the CLI build |
| [0167](0167-deepseek-harness-native-session-creation.md) | Accepted; source and isolated App host verified, release pending | Create DeepSeek Harness sessions through Muster's plugin, on ADR 0163's task contract |
| [0168](0168-coalesce-session-catalog-updates.md) | Accepted; device acceptance pending | Coalesce ordinary live session list changes and skip unchanged pages |
| [0169](0169-package-quieter-session-list.md) | Accepted; three desktop installations and live measurements verified | Package 1.1.29 (119) for three-Mac session list and CPU acceptance |
| [0170](0170-session-provider-lookup.md) | Accepted | Read the session provider without projecting its descendants |
| [0171](0171-mobile-display-blackout.md) | Accepted, hardware acceptance pending | Phone-controlled display blackout on Mac |
| [0172](0172-passive-discovery-and-catalog-cost.md) | Accepted | Bound passive discovery and reuse unchanged catalog projections |
| [0173](0173-direct-native-cli-protocols.md) | Accepted | Connect CLI sessions directly to the native provider protocols |
| [0174](0174-compact-claude-wrap-up.md) | Accepted | Show Claude’s optional wrap-up as inline actions on Apple |
| [0175](0175-codex-catalog-recency-cache.md) | Accepted | Reuse unchanged native history timestamps during catalog discovery |
| [0176](0176-session-media-and-events.md) | Accepted | Display provider images and recorded session events |
| [0177](0177-reuse-runtime-transcript-observations.md) | Accepted | Reuse passive transcript observations and publish changed runtime state |
| [0178](0178-consistent-session-list-rows.md) | Accepted | Use one session row across providers |
| [0179](0179-publish-unified-apple-catalog.md) | Accepted | Publish the unified Apple catalog as 1.1.34 (124) |
| [0180](0180-compact-ios-catalog-status.md) | Accepted | Keep iPhone catalog status on the title line |
| [0181](0181-native-create-model-and-effort.md) | Accepted; Claude creation and Codex Power verified on a Mac; effort-key step 4 amended by 0528 | Choose a new desktop session's model and effort before its first message |
| [0182](0182-publish-native-create-options.md) | Accepted | Publish native create options as Apple 1.1.36 (126) |
| [0183](0183-locked-codex-creation-stages.md) | Accepted; verified on paired Macs | Route a covered Codex creation before its first composer |
| [0184](0184-multica-task-authorized-codex-creation.md) | Accepted, verified on a locked Mac | Bind locked Multica Codex creation to one reviewed run |
| [0185](0185-the-daemon-hands-launch-requests-to-the-app.md) | Accepted; scratch-bundle runtime check verified | Hand reopen requests and `muster:` links that reach the daemon to the app |
| [0186](0186-dev-builds-keep-line-tables-only.md) | Accepted; measured on clean test builds | Keep only line tables in dev and test builds |
| [0187](0187-trusted-multica-dispatch.md) | Accepted, unattended issue verified | Authorize a direct Multica assignment on the enrolled host |
| [0188](0188-publish-macos-trusted-dispatch.md) | Accepted | Publish trusted Multica dispatch on macOS 1.1.37 (127) |
| [0189](0189-reuse-native-create-windows.md) | Accepted | Reuse a dedicated Codex window and prefer the Claude main shell |
| [0190](0190-background-desktop-admission.md) | Accepted | Admit desktop operations on the executor without taking foreground |
| [0191](0191-native-multica-receipts.md) | Accepted | Verify native composer receipts and supply task-scoped issue context |
| [0192](0192-unlocked-multica-project-directory.md) | Accepted | Bind an unlocked Multica project to its registered Codex directory |
| [0193](0193-jumper-browser-identity-probe.md) | Accepted; local Chrome verified | Verify one terminal host's identity through the signed-in browser |
| [0194](0194-close-menu-read-decides.md) | Accepted, not verified on a device | Let a finished read decide that the model/effort menu closed |
| [0195](0195-publish-browser-terminal.md) | Accepted; published and installed on the test Mac | Publish the Chrome terminal identity probe in Apple 1.1.38 |
| [0196](0196-foreground-waits-and-provider-queue.md) | Accepted | Keep foreground handoffs out of occupied provider queues |
| [0197](0197-inline-recorded-work.md) | Accepted | Show recorded reasoning and tool descriptions inline |
| [0198](0198-publish-apple-1-1-39.md) | Accepted | Publish Apple 1.1.39 and select build 129 for public TestFlight |
| [0199](0199-local-dispatch-grant-for-locked-use.md) | Proposed; source and tests only | Let a named local service create and drive its own sessions on a locked Mac |
| [0200](0200-optional-requester-locked-use-auth.md) | Accepted | Make the macOS requester's Locked Use identity check optional |
| [0201](0201-background-claude-card-selection.md) | Accepted | Locate local Claude approval cards through the background sidebar |
| [0202](0202-publish-apple-1-1-40.md) | Accepted | Publish Apple 1.1.40 (130) for desktop, OTA and public beta |
| [0203](0203-restore-native-navigation.md) | Proposed | Restore a borrowed native session after Muster finishes |
| [0204](0204-release-apple-1-1-41.md) | Accepted | Release Apple 1.1.41 with native session restoration |
| [0205](0205-background-native-tasks.md) | Accepted | Locate desktop sessions in the background for every operation |
| [0206](0206-publish-apple-1-1-42.md) | Accepted | Publish Apple 1.1.42 with background session selection |
| [0207](0207-apple-143-retest.md) | Accepted | Identify the macOS retest with Apple build 133 |
| [0208](0208-one-window-per-native-session-operation.md) | Accepted | Bind existing desktop session operations to one window |
| [0209](0209-release-apple-1-1-44.md) | Accepted | Release Apple 1.1.44 with single-window session selection |
| [0210](0210-refresh-turn-pricing.md) | Accepted | Refresh offline model and speed rates used in turn estimates |
| [0211](0211-release-apple-1-1-45.md) | Accepted | Publish Apple 1.1.45 with refreshed turn cost estimates |
| [0212](0212-forced-mask-tiles-and-session-launch.md) | Accepted | Put the forced mask beside Locked Use, label session launch origin and archive CLI sessions in Muster |
| [0213](0213-bare-sidebar-badges-and-quiet-speculative-card-reads.md) | Accepted | Recognize bare single-PR and fork sidebar badges, and keep failed speculative permission-card reads quiet |
| [0214](0214-member-display-name.md) | Accepted | Rename an enrolled device using a signed roster update |
| [0215](0215-side-questions.md) | Accepted; partly superseded by ADR 0383; amended by 0536 | Show Codex and Claude side chats as independently addressable sub-sessions |
| [0216](0216-background-approval-window.md) | Accepted | Resolve a background Claude window for approval inspection |
| [0217](0217-transcript-view-initializers-internal.md) | Accepted; source verified, iOS simulator build passes | Keep the transcript views' memberwise initializers internal under Xcode 26.4 |
| [0218](0218-removed-device-readd.md) | Accepted; source and tests verified, paired-device acceptance pending | Let a removed device rejoin through a fresh admin-approved Add |
| [0219](0219-release-apple-1-1-46.md) | Accepted | Publish Apple 1.1.46 with device readmission and background approval reads |
| [0220](0220-background-only-native-creation.md) | Accepted; source and tests verified, device acceptance pending | Create native sessions only while the provider is in the background |
| [0221](0221-multica-workspace-folder-sessions.md) | Accepted; source and tests verified, device acceptance pending; decision 7 superseded by 0230 | Create Multica sessions in the run's workspace folder |
| [0222](0222-locked-use-dims-displays.md) | Superseded by 0223 | Locked Use dims the displays instead of covering them |
| [0223](0223-locked-use-blackens-displays-with-a-gamma-table.md) | Accepted; device verified | Locked Use blackens the displays with a gamma table |
| [0224](0224-claude-sidebar-status-in-row-name.md) | Accepted; source and tests verified, device acceptance pending | Match Claude sidebar rows whose name includes their status word |
| [0225](0225-multica-run-grant-closes-after-its-first-turn.md) | Accepted; source and tests verified, device acceptance pending | Close a Multica run's grant once its first turn returns |
| [0226](0226-task-local-scopes-are-plain-functions.md) | Accepted; source and tests verified | Make task-local scopes plain functions so they stop doubling futures |
| [0227](0227-system-launchagent-startup-gate-and-full-restart.md) | Accepted; installed and verified on the owner's Mac, except the next login, an update, and the restart button itself | musterd runs from a system LaunchAgent, the app starts it before its main page, and a restart restarts every Muster process |
| [0228](0228-hourly-redacted-log-upload.md) | Accepted; source and tests verified; endpoint and deployment superseded by 0229 | Desktops upload redacted log increments hourly, grouped by network |
| [0229](0229-log-collector-behind-nginx-on-8443.md) | Superseded by 0394 | Put the log collector behind nginx as muster-logs.linsheng.dev:8443 |
| [0230](0230-claude-environment-by-main-folder.md) | Accepted; source and tests verified, device acceptance pending | Pick a Claude environment by its main folder, extra folders included |
| [0231](0231-release-apple-1-1-47.md) | Accepted; versions prepared, build and publication pending | Publish Apple 1.1.47 with Claude environments by main folder |
| [0232](0232-windows-vnet-node.md) | Accepted for development | Run a network-only node on Windows |
| [0233](0233-windows-desktop-msi.md) | In development | Windows desktop and MSI distribution |
| [0234](0234-windows-desktop-control.md) | In development | Windows desktop chat control and presence |
| [0235](0235-integrate-windows-desktop.md) | In development | Integrate the Windows desktop with the current shared runtime |
| [0236](0236-unprivileged-windows-development.md) | In development | Run the Windows client and isolated daemon fixtures under a standard user token |
| [0237](0237-windows-composer-draft-revisions.md) | In development | Bind Windows chat actions to the active editor revision |
| [0238](0238-windows-composer-attachments-and-return.md) | In development | Adapt chat attachments and Return to Windows |
| [0239](0239-windows-single-maximized-desktop.md) | In development | Open one maximized Windows desktop per user session |
| [0240](0240-windows-portable-distribution.md) | In development | Distribute the full Windows application as a per-user ZIP |
| [0241](0241-windows-agent-session-actions.md) | In development | Expose session creation and catalog actions on Windows |
| [0242](0242-muster-remote-desktop-engines.md) | Proposed; not enabled | Bundle remote desktop engines behind Muster authorization |
| [0243](0243-windows-session-file-previews.md) | In development | Show session files and recorded changes on Windows |
| [0244](0244-windows-terminal-catalog.md) | Accepted | Select the terminal host on Windows |
| [0245](0245-windows-interactive-terminal-grid.md) | Accepted | Render and operate the shared terminal grid on Windows |
| [0246](0246-desktop-chat-history-availability.md) | Accepted | Distinguish unobserved desktop chat history from an empty conversation |
| [0247](0247-windows-conversation-terminal.md) | Accepted | Open the session terminal from a Windows conversation |
| [0248](0248-windows-transcript-work-steps.md) | Accepted | Inspect conversation work steps on Windows |
| [0249](0249-windows-desktop-chat-sidebar.md) | Accepted | Keep the desktop chat directory beside the Windows conversation |
| [0250](0250-windows-isolated-gui-development.md) | Accepted | Run the Windows development GUI with its own local daemon |
| [0251](0251-windows-local-relay-settings.md) | Accepted | Show and configure the local relay on Windows |
| [0252](0252-windows-network-member-details.md) | Accepted | Display the selected network member on Windows |
| [0253](0253-windows-network-invitations.md) | Accepted | Display and paste network invitations on Windows |
| [0254](0254-windows-conversation-options.md) | Accepted | Show conversation model and reasoning options in a Windows dialog |
| [0255](0255-windows-managed-terminal-handoff.md) | Accepted | Attach a Windows desktop client to a conversation shell |
| [0256](0256-windows-button-menu-lifetime.md) | Accepted | Bind Windows action menus to their anchor control |
| [0257](0257-windows-tmux-server-start-deadline.md) | Accepted | Allow the Windows tmux server to start again after its last session ends |
| [0258](0258-windows-transcript-file-diffs.md) | Accepted | Inspect and copy per-file diffs in Windows conversations |
| [0259](0259-windows-jump-to-latest.md) | Accepted | Jump to the latest conversation messages on Windows |
| [0260](0260-windows-chrome-extension-setup.md) | Accepted | Expose Chrome extension setup and connection checks on Windows |
| [0261](0261-windows-chrome-management-address.md) | Accepted | Copy the Chrome extension management address on Windows |
| [0262](0262-local-settings-port-policy.md) | Accepted | Save the Settings port policy on the device that supplied it |
| [0263](0263-windows-back-and-settings-shortcuts.md) | Accepted | Use shared Back availability and desktop navigation shortcuts on Windows |
| [0264](0264-windows-agent-directory.md) | Accepted | Keep the Agents directory visible beside Windows session details |
| [0265](0265-windows-queued-messages.md) | Accepted | Show the provider message queue beside the Windows composer |
| [0266](0266-windows-conversation-locked-use-status.md) | Accepted | Show pending Locked Use in Windows conversations |
| [0267](0267-catalog-failure-notices.md) | Accepted | Preserve the cause and host of catalog failures |
| [0268](0268-windows-turn-summary.md) | Accepted | Render per-turn usage and cost in Windows conversations |
| [0269](0269-windows-transcript-links.md) | Accepted | Open Markdown links from Windows conversations |
| [0270](0270-windows-reader-accessibility.md) | Accepted | Name Windows conversation, file and page readers for accessibility |
| [0271](0271-windows-vnet-retry.md) | Accepted | Retry a failed local Windows vnet open on the running node |
| [0272](0272-windows-side-chat-end-confirmation.md) | Accepted | Confirm ending a side chat on Windows |
| [0273](0273-desktop-chat-cached-host.md) | Accepted | Verify the host before enabling restored desktop chats |
| [0274](0274-windows-keep-awake.md) | Accepted | Keep the Windows desktop awake while Muster is running |
| [0275](0275-windows-workspace-layout.md) | Accepted | Separate the Windows directory and conversation panes |
| [0276](0276-windows-chat-markdown-and-composer.md) | Accepted | Render conversation Markdown and distinguish user input on Windows |
| [0277](0277-paired-desktop-host-offer.md) | Accepted | Bind remote desktop sharing to the selected member and local owner |
| [0278](0278-sunshine-session-input.md) | Accepted | Start Sunshine with one session certificate |
| [0279](0279-gamestream-session-bridge.md) | Accepted | Carry fixed GameStream engine channels within an admitted session |
| [0280](0280-native-paired-desktop.md) | Proposed | Open a paired desktop from the native device view |
| [0281](0281-windows-codex-desktop-send.md) | Proposed; continued in ADR 0384 | Verify the Windows Codex thread before sending |
| [0282](0282-source-built-desktop-engines.md) | Implemented | Build the paired desktop engines from Muster source |
| [0283](0283-muster-mac-capture-identity.md) | Accepted | Authorize Muster for paired desktop capture |
| [0284](0284-basic-network-and-device-service-access.md) | Accepted; deployment pending | Basic network grants and device-owned service access |
| [0285](0285-fallback-relay.md) | Proposed | Reach a peer through an independent fallback relay |
| [0286](0286-remember-paired-desktop-access.md) | Accepted | Remember incoming desktop access for one pairing |
| [0287](0287-desktop-service-authorization.md) | Accepted | Authorize remote desktop as a persistent service |
| [0288](0288-desktop-viewer-media-status.md) | Accepted | Report native viewer failures to the desktop session |
| [0289](0289-desktop-host-session-lifetime.md) | Accepted | Keep the capture engine active for the paired desktop session |
| [0290](0290-desktop-media-bursts.md) | Accepted | Buffer video packet bursts in the paired desktop broker |
| [0291](0291-watch-recovery-and-terminal-setup.md) | Accepted | Preserve watch failure reasons and distinguish terminal setup from creation |
| [0292](0292-working-composer-queue-receipt.md) | Accepted | Confirm queue acceptance when a working composer returns to Stop |
| [0293](0293-multiline-prompt-display-and-paginated-receipts.md) | Accepted | Display Codex hard breaks and bind paginated receipts to the thread rollout |
| [0294](0294-desktop-host-idle-and-viewer-window.md) | Accepted | Retire idle desktop hosts and use an independent viewer window |
| [0295](0295-desktop-takeover-confirmation.md) | Accepted | Confirm replacement of the current desktop viewer |
| [0296](0296-embedded-remote-workspace.md) | Accepted | Embed remote desktop in the Windows Remote workspace |
| [0297](0297-codex-background-project-picker.md) | Proposed | Select a Codex project from the background new-chat form |
| [0298](0298-desktop-task-execution.md) | Proposed | Serialize desktop tasks and admit quiet foreground windows |
| [0299](0299-apple-remote-workspace.md) | Accepted | View paired desktops in the Apple Remote workspace |
| [0300](0300-apple-remote-stream-settings.md) | Accepted | Configure Apple Remote stream settings |
| [0301](0301-desktop-gamestream-roles.md) | Proposed | Use Sunshine hosts and Moonlight controllers for Remote |
| [0302](0302-codex-transcript-question-cards.md) | Accepted | Render Codex questions at their transcript position |
| [0303](0303-apple-udp-receive-route-errors.md) | Proposed | Retry an isolated Apple UDP receive route error |
| [0304](0304-mobile-remote-native-pixels.md) | Accepted | Display mobile Remote video at native pixel size |
| [0305](0305-ios-workspace-navigation-menu.md) | Accepted | Switch iOS workspaces from a navigation menu |
| [0306](0306-physical-lock-screen-remote.md) | Accepted requirement; implementation pending | Control the physical lock screen from Remote |
| [0307](0307-claude-scans-read-only-their-own-region.md) | Accepted; source and tests verified; question and queue walks' panel rule pending installation and runtime acceptance | Claude's scans read only their own region of the window |
| [0308](0308-a-watchdog-that-cannot-cover-leaves-no-quarantine.md) | Accepted; runtime acceptance pending | A watchdog that cannot raise its cover leaves no quarantine |
| [0309](0309-macos-remote-screencapturekit.md) | Proposed | Try ScreenCaptureKit on the signed-in physical console |
| [0310](0310-windows-elevated-release-updates.md) | Accepted; deployment acceptance pending | Install Windows release files with UAC |
| [0311](0311-remote-continues-after-mac-unlock.md) | Proposed | Continue an active Remote connection after macOS unlock |
| [0312](0312-sunshine-display-sample.md) | Proposed | Check physical display sampling in the macOS Sunshine host |
| [0313](0313-mobile-remote-display-points.md) | Accepted | Display one video pixel per mobile layout point |
| [0314](0314-mobile-remote-keyboard.md) | Proposed | Type into an authorized Remote desktop from a mobile keyboard |
| [0315](0315-grouped-settings-and-permission-editors.md) | Accepted | Group settings and expose native permission controls |
| [0316](0316-post-login-device-identity.md) | Accepted for verification | Verify the enrolled device identity outside the login session |
| [0317](0317-resume-an-enrolled-windows-network-node.md) | Accepted for network startup | Resume an enrolled Windows network node by full device ID |
| [0318](0318-windows-background-device-owner.md) | Accepted direction; migration in progress | Separate the Windows device owner from the interactive console |
| [0319](0319-macos-remote-hardware-keyboard.md) | Accepted; key set superseded by 0349 | Type on the focused macOS Remote video surface |
| [0320](0320-focused-windows-remote-keyboard.md) | Proposed | Send keyboard input from the focused Windows Remote viewer |
| [0322](0322-native-cli-provider-identities.md) | Accepted | Give native CLI sessions provider-specific identities |
| [0323](0323-cli-session-worktree-trust-and-auto-mode.md) | Accepted, installed-device acceptance pending | Open a CLI session in a trusted worktree, with Claude in auto mode |
| [0324](0324-resident-windows-stream-host.md) | Accepted direction | Keep the Windows stream host running and select the physical console |
| [0325](0325-ordinary-console-stream-worker.md) | Proposed | Lease the ordinary Windows physical desktop across daemon sessions |
| [0326](0326-select-console-by-session.md) | Accepted | Select the physical console independently of its login account |
| [0327](0327-native-desktop-release.md) | Accepted for packaging | Build both desktop releases from the same merged commit |
| [0328](0328-l4forwarder-exits-on-signal.md) | Accepted; source verified, release pending | Let a supervised l4forwarder exit on a signal |
| [0329](0329-cli-child-path.md) | Accepted; source and tests verified, release pending | Give a CLI child the user's directories on its PATH |
| [0330](0330-focused-remote-escape.md) | Accepted for implementation | Forward Escape from the focused Mac Remote viewer |
| [0331](0331-windows-lockapp-window.md) | Proposed | Bind locked Windows capture to the foreground LockApp window |
| [0332](0332-windows-requester-locked-use-auth.md) | Accepted for implementation | Make local confirmation optional for Windows Locked Use requests |
| [0333](0333-windows-rtsp-time-wait.md) | Proposed | Verify Windows media socket ownership against live endpoints |
| [0334](0334-harmony-leveldb-link.md) | Accepted, build verified | Link the in-memory LevelDB backend in application builds |
| [0335](0335-harmony-device-version-47.md) | Accepted for packaging | Package HarmonyOS device build 47 |
| [0336](0336-catboss-cli-sessions.md) | Accepted for implementation | Select a local CatBoss model for a native CLI session |
| [0337](0337-harmony-agent-and-remote.md) | Accepted for implementation | Present Agent creation, catalog management and the paired desktop viewer on HarmonyOS |
| [0338](0338-harmony-remote-presentation.md) | Accepted for implementation | Divide the HarmonyOS Remote workspace into device selection and a compact viewer |
| [0339](0339-harmony-agent-catalog-layout.md) | Accepted for implementation | Give HarmonyOS agent sessions a title-first catalog |
| [0340](0340-orca-app-provider.md) | Proposed | Adapt Orca.app as an App provider over its own runtime interface |
| [0341](0341-provider-registry-and-session-routes.md) | Proposed; design recorded, implementation pending; CatDesk entries superseded by 0447 | One provider registry, typed session routes, and a provider-neutral agent service |
| [0342](0342-codex-typography-tokens.md) | Accepted for implementation | Align Agent-session typography with Codex desktop through one token table |
| [0343](0343-snapshot-first-accessibility-engine.md) | Proposed; census and design recorded; page rows superseded by 0447 | Drive every AX flow from bounded snapshots decided in Shared Rust, through one port per target process |
| [0344](0344-version-1-2-0.md) | Accepted for packaging | Release Muster 1.2.0 |
| [0345](0345-name-a-mouse-only-remote-session.md) | Accepted; physical acceptance pending | Name a mouse-only Remote session instead of discarding keys silently |
| [0346](0346-desktop-control-includes-the-keyboard.md) | Accepted; physical acceptance pending; locked-start keyboard superseded by 0533 | Desktop control is one permission covering mouse and keyboard |
| [0347](0347-repeated-failure-log-levels.md) | Accepted | Report a repeated failure once, not on every retry |
| [0348](0348-shared-download-store.md) | Accepted | Keep pinned build downloads in a store shared across checkouts |
| [0349](0349-remote-key-forwarding-and-input-capture.md) | Accepted; corrected by 0350; physical acceptance pending | Forward every key and capture input on the macOS Remote viewer |
| [0350](0350-host-engine-key-transitions.md) | Accepted; hands-on acceptance pending | Deliver real key transitions in the Remote host engine |
| [0351](0351-covered-lease-skips-foreground-admission.md) | Proposed; phone-to-locked-Mac send verified | A covered Locked Use lease skips foreground window admission |
| [0352](0352-reasoning-collapsed-by-default.md) | Accepted | Reasoning starts collapsed in a session |
| [0353](0353-supervised-macos-install.md) | Accepted for this installation | Require peer confirmation for a remote-only macOS replacement |
| [0354](0354-bound-claude-cli-titles.md) | Accepted | Show custom Claude titles on bound CLI sessions |
| [0355](0355-peer-confirmed-staged-install.md) | Accepted | Confirm staged macOS installation from a paired viewer |
| [0356](0356-bound-sdk-catalog-rows.md) | Accepted | Present one actionable row for a bound Claude SDK transcript |
| [0357](0357-windows-workspace-validation.md) | Accepted | Build the Rust workspace on Windows |
| [0358](0358-windows-reasoning-disclosure.md) | Accepted | Honor reasoning disclosure in the Windows transcript |
| [0359](0359-commit-derived-desktop-version.md) | Accepted | Derive desktop release numbers from the integration history |
| [0360](0360-windows-installer-signed-patches.md) | Accepted for implementation | Use Windows Installer publisher-signed patches for standard-user updates |
| [0361](0361-windows-capture-startup-diagnostics.md) | Accepted | Record Windows capture startup failures |
| [0362](0362-fresh-private-capture-launch-connection.md) | Accepted | Use a fresh connection for the private capture launch |
| [0363](0363-mac-remote-activation-click.md) | Accepted | Deliver the macOS viewer activation click to the remote surface |
| [0364](0364-windows-presence-request-deadline.md) | Accepted | Explain and expire interactive Windows presence requests |
| [0365](0365-live-macos-transcript-items.md) | Accepted | Update live macOS transcript items in place |
| [0366](0366-session-list-activity-and-client.md) | Accepted | Show a single catalog activity and client origin |
| [0367](0367-overlapping-remote-pointer-gestures.md) | Accepted | Keep Apple Remote video running across overlapping pointer gestures |
| [0368](0368-apple-release-1-3-5.md) | Accepted | Publish the paired Apple 1.3.5 release |
| [0369](0369-native-cli-session-workspace-reads.md) | Accepted | Resolve native CLI workspace reads through the owning session |
| [0370](0370-paired-agent-acceptance-harness.md) | Accepted | Keep paired Agent acceptance cases with the test harness |
| [0371](0371-tabbed-codex-conversation-composer.md) | Accepted | Recognize the primary Codex conversation in a tabbed window |
| [0372](0372-main-release-line.md) | Released | Continue the desktop release sequence on main |
| [0373](0373-settings-general-about-and-acknowledgements.md) | Accepted | Put the build, updates and open-source acknowledgements in General settings |
| [0374](0374-multica-runtime-routing.md) | Accepted; source and tests verified, live Multica tasks pending | Choose a runtime route for each Multica provider |
| [0375](0375-turn-usage-for-new-conversations.md) | Accepted | Show per-turn usage for new conversations |
| [0376](0376-terminal-source-appearance.md) | Accepted | Draw terminals with their source application's appearance |
| [0377](0377-orca-style-composer-model-and-voice.md) | Accepted for implementation; device acceptance pending; partly superseded by 0503 | Name the model in the composer and add voice input |
| [0378](0378-endpoint-security-file-protection.md) | Proposed | Protect chosen files with an Endpoint Security system extension |
| [0379](0379-multica-host-only-launchers.md) | Accepted; source and tests verified, live Multica tasks pending | Keep what the Multica host trusts out of the container's reach |
| [0380](0380-pairing-under-load-and-flaky-tests.md) | Accepted | Make pairing robust to load and fix three flaky tests |
| [0381](0381-box-large-daemon-futures.md) | Accepted | Box large daemon futures so tests do not overflow the stack |
| [0382](0382-chatgpt-desktop-client-label.md) | Accepted | Name the ChatGPT app "ChatGPT Desktop" in session lists |
| [0383](0383-only-side-chats-end.md) | Accepted; paired Windows child lifecycle verified | Only side chats end; side chats live under their parent |
| [0384](0384-windows-codex-desktop-diagnosable-and-send-only.md) | Accepted; paired Windows send and AX-02 verified in ADR 0398; other device steps pending | Make the Windows Codex desktop adapter diagnosable and offer only what it supports |
| [0385](0385-tests-and-transport-under-starvation.md) | Accepted | Synchronize flaky tests on events and forgive local stalls in the transport |
| [0386](0386-windows-remote-frame-paint.md) | Accepted | Preserve the Windows remote picture between frames |
| [0387](0387-windows-remote-host-input-method.md) | Accepted | Compose with the remote host's input method from Windows |
| [0388](0388-live-openssh-device-authorization.md) | Accepted; physical Mac login pending | Check device authorization at OpenSSH login |
| [0389](0389-mobile-devices-sessions-voice-and-keyboard.md) | Accepted; source, tests, Apple, Android and Windows builds verified, HarmonyOS not compiled, device acceptance pending | One device picker, one new-session form, a voice entry and a direct Remote keyboard on mobile |
| [0390](0390-daily-price-catalog-refresh.md) | Accepted; source, tests and a live download verified, installed desktops pending | Refresh the turn price catalog daily on desktops |
| [0391](0391-problem-reports-to-a-private-repository.md) | Accepted; source and tests verified, collector deployment and the private repository pending | File redacted problem reports as issues in a private repository |
| [0392](0392-mermaid-diagrams-and-raw-text.md) | Accepted; source, tests and Apple builds verified, iOS rendering on a device pending | Render Mermaid diagrams and offer raw message text |
| [0393](0393-transcript-records-from-two-weeks-of-sessions.md) | Accepted; source and tests verified, desktop diff view for Codex file changes pending | Read the transcript records found in two weeks of real sessions |
| [0394](0394-log-collector-on-v-behind-cloudflare.md) | Accepted; collector deployed on v and checked through Cloudflare, reports filed as a GitHub App (ADR 0395), desktop release pending | Run the log collector on v.linsheng.dev behind Cloudflare |
| [0395](0395-file-reports-as-a-github-app.md) | Accepted; App set up and installed on v, first real report pending | File problem reports as a GitHub App |
| [0396](0396-remote-debug-runner-for-ios.md) | Accepted; runner and client verified on the iOS simulator and a physical iPhone | Drive the installed iOS app remotely with an XCUITest runner |
| [0397](0397-windows-uac-secure-desktop.md) | Accepted; phase 1 (view only) implemented, device acceptance pending; phase 2 not implemented | Show the Windows UAC secure desktop through a SYSTEM surface helper |
| [0398](0398-windows-codex-desktop-send-calibration.md) | Accepted; paired send and AX-02 verified | Calibrate the Windows Codex desktop send on a device |
| [0399](0399-apple-events-permission-checks-off-the-runtime.md) | Accepted | Ask Apple Events permission off the daemon's runtime |
| [0400](0400-paired-host-path-validation.md) | Accepted | Validate paired test directories on the host platform |
| [0401](0401-promote-pairing-with-one-reader.md) | Accepted | Keep the existing reader when promoting a pairing connection |
| [0402](0402-product-version-1-5-0.md) | Accepted | Set the native product version to 1.5.0 |
| [0403](0403-product-version-1-6-0-on-main.md) | Accepted; released | Release 1.6.0 from main with the 1.5.0 line merged in |
| [0404](0404-linux-controlled-only-with-tpm.md) | Accepted; source and Linux CI verified, device acceptance pending | Linux devices are controlled only, with a TPM device key |
| [0405](0405-macos-launchagent-local-install-and-autostart.md) | Accepted; focused source tests passed, installed-device acceptance pending | Create the macOS LaunchAgent locally and start services automatically |
| [0406](0406-dismiss-the-setup-sheet-before-restarting.md) | Accepted; source tests recorded, signed installed acceptance pending | Dismiss the setup sheet before restarting the Mac app |
| [0407](0407-product-version-1-6-1.md) | Accepted; released | Release 1.6.1 from main |
| [0408](0408-windows-remote-stream-settings.md) | Accepted | Configure the embedded Windows Remote viewer |
| [0409](0409-working-turn-send-confirmation-sources.md) | Accepted; source tests verified, live desktop acceptance pending | Confirm working-turn Codex sends from the composer's controls and encoding |
| [0410](0410-cli-resume-on-continue.md) | Accepted; source tests and live CLI checks recorded, installed-host acceptance pending | Resume the provider conversation in every later CLI child |
| [0411](0411-working-turn-elapsed-time-and-tokens.md) | Accepted; source tests recorded, integration build and installed-device acceptance pending | Show a running turn's elapsed time and tokens on its Working block |
| [0412](0412-display-strings-in-english-and-chinese.md) | Accepted; slices 1, 2 and 3a implemented, app builds and device acceptance pending, slice 3b in progress | Display strings in English and Simplified Chinese |
| [0413](0413-composer-suggestions-from-every-source.md) | Accepted; source tests and live CLI checks, installed acceptance pending; Claude fork amended by 0536 | Show the predicted next prompt for every agent source |
| [0414](0414-align-accessibility-failures-with-orca-computer-use.md) | Accepted; slices 1 (macOS), 2 (Windows) and 3 (recovery-key transport) source-checked, device acceptance pending; D8 and D9 amended by 0528; D10 amended by 0534 | Align Accessibility failure handling with Orca computer use |
| [0415](0415-cli-stream-format-compatibility.md) | Accepted; source tests on the build Mac, Linux checks and installed acceptance pending | Read every frame current Claude Code and Codex CLIs send |
| [0416](0416-history-and-desktop-format-compatibility.md) | Accepted; source tests on the build Mac per half, combined build, Linux, Android, Windows tests and installed acceptance pending | Read every record current Claude Code and Codex stores keep |
| [0417](0417-hourly-desktop-updates-and-phone-update-reminder.md) | Accepted; source and unit tests verified, installed-device acceptance pending; Android and HarmonyOS download source superseded by [ADR 0419](0419-android-and-harmonyos-packages-on-github-releases.md); reminder cadence amended by 0535 | Hourly desktop updates that wait only for work in progress, and a daily phone update reminder |
| [0418](0418-windows-msi-patch-updates.md) | Accepted; source, unit tests and WiX 3.14 MSI and patch builds verified, signing and installed acceptance pending | Update a Windows MSI installation with signed patches from the shared updater |
| [0419](0419-android-and-harmonyos-packages-on-github-releases.md) | Accepted; source, unit tests and the live release query verified, first publication and device acceptance pending; HarmonyOS Update button amended by 0535 | Publish Android and HarmonyOS packages on the GitHub release |
| [0420](0420-android-16-kb-page-size-compatibility.md) | Accepted; build, alignment and Pixel launch verified, 16 KB-kernel boot and release build pending | Link the Android JNI library for 16 KB pages with NDK r30 and ship arm64-v8a only |
| [0421](0421-desk-displays-and-menu-bar-design.md) | Proposed; design and the pure monitors crate recorded with narrow checks, full checks and device acceptance pending | Share one keyboard and mouse across Macs, control display brightness and add a menu bar panel, moved from Flowbar |
| [0422](0422-portable-desk-input-model-and-geometry.md) | Proposed; source and narrow checks only, coordinator checks and device acceptance pending | Portable desk input model, macOS key tables, validation, rate limits and geometry for Universal Control |
| [0423](0423-desk-input-engine.md) | Proposed; source and narrow checks only, coordinator checks and device acceptance pending | Universal Control engine: modes, crossing, arbitration, held input, click and scroll rules, safety policy and a desk simulator (clean-room) |
| [0424](0424-macos-desk-input-adapter.md) | Proposed; source and narrow checks only, coordinator checks and device acceptance pending | The macOS input shim (capture, injection, watchdog) and its Rust binding for the desk engine (clean-room) |
| [0425](0425-desk-arrangement-layout-document-and-run-register.md) | Proposed; source and narrow checks only, coordinator checks and device acceptance pending | Desk arrangement, replicated layout document and run register for Universal Control |
| [0426](0426-receiver-owned-desk-grants.md) | Proposed; source and narrow checks only, coordinator checks and device acceptance pending | Receiver-owned desk grants for keyboard-and-mouse sharing between Macs |
| [0427](0427-macos-session-signals.md) | Proposed; source and narrow checks only, coordinator checks and device acceptance pending | Observe macOS sleep, lock and session signals on their own run-loop thread |
| [0428](0428-desk-v1-service-over-peerlink.md) | Proposed; source and narrow checks only, coordinator checks and device acceptance pending | The `desk.v1` service over PeerLink: wire, admission, replicated layout, invites, owner requests and diagnostics, with a fake adapter |
| [0429](0429-macos-keyboard-and-mouse-sharing.md) | Proposed; this Mac's own capture wired in part 3; source and narrow checks only, coordinator checks and device acceptance pending | Keyboard and mouse sharing on macOS: the input adapter, permissions, update deferral and the Flowbar guard |
| [0431](0431-desk-clipboard-sharing.md) | Proposed; source and narrow checks only, coordinator checks and device acceptance pending | Clipboard sharing over `desk.v1`: the clipboard model, the pasteboard helper, and clip streams under both halves of the desk gate |
| [0432](0432-display-brightness-monitors-helper.md) | Proposed; source and narrow checks only, coordinator checks and device acceptance pending | Control display brightness through the monitors helper |
| [0434](0434-display-disconnect-and-reconnect.md) | Proposed; source and narrow checks only, coordinator checks and device acceptance pending | Disconnect and reconnect displays through the monitors helper |
| [0435](0435-menu-bar-summary-and-ambient-session-feed.md) | Proposed; source and narrow checks only, coordinator checks and device acceptance pending | Project the menu bar summary and an ambient session feed from app-core |
| [0436](0436-sharing-and-display-projections.md) | Proposed; contract, daemon prerequisites and app-core projections built and tested on macOS, shells drawn by ADR 0437 and 0438; compile checks of other platforms (shared protos), signed builds and device acceptance pending | Freeze the app contract for sharing and this Mac's displays: one share switch and one right per Mac in the panel and Settings, typed intents for values and `menu_action` for buttons, every text key, and the daemon fields the projection needs |
| [0437](0437-menu-bar-status-item-and-panel.md) | Proposed; S17-0 to S17-6 built and joined with ADR 0438's Settings pages, §11 item 8 (token lint, General rows, right-click ⌥ item) open, coordinator checks and device acceptance pending; macOS only | Draw the macOS status item and panel in Swift from the ADR 0436 contract: the delegate starts the core once, one main window raised by a presenter, template glyph PDFs as package resources, literal sRGB tokens, inline confirmations in the panel, and Pause Sharing and Quit as an echoed handshake |
| [0438](0438-shared-macs-and-displays-settings-pages.md) | Proposed; Settings navigation, the Shared Macs page with its mini map and Arrange…, the Displays page, Access and Members and the arrangement sheet built, joined with ADR 0437's panel and tested with `swift test` and an unsigned Xcode build on macOS, device acceptance pending; macOS only | Draw the Shared Macs and Displays Settings pages from ADR 0436's views: Rust picks the page, one switch for this Mac and one per Mac, Rust's confirmations as alerts, and the interface picker |
| [0442](0442-read-claude-desktop-suggestion-before-forking.md) | Accepted; macOS source tests verified, integration rerun and installed acceptance pending | Read Claude Desktop's own suggestion before forking |
| [0443](0443-plain-windows-folder-paths.md) | Accepted; source tests verified on macOS, Windows and Linux, fixture follow-up included; installed acceptance pending | Write Windows folders without the verbatim prefix |
| [0444](0444-windows-system-updater-trusted-by-the-release-key.md) | Proposed; nothing implemented | Update Windows installations from a SYSTEM updater that trusts the release key instead of Windows Installer patches |
| [0445](0445-refuse-with-the-cause-when-a-sessions-app-is-not-running.md) | Accepted; source tests verified, installed-device acceptance pending; command-socket case superseded by 0447; amended by 0515 | Refuse with the cause when a session's desktop app is not running |
| [0446](0446-send-to-a-cli-in-an-orca-terminal-through-orca.md) | Accepted; source tests verified against a scripted Orca, running-instance and installed-device acceptance pending | Send to a Codex or Claude Code CLI in an Orca terminal through Orca |
| [0447](0447-remove-catdesk-support.md) | Accepted; source tests verified on macOS, other platforms and installed-device acceptance pending | Remove CatDesk support; settings, grants and rows that still name it load and match nothing |
| [0448](0448-reconnect-a-display-when-none-is-left-active.md) | Accepted (owner decision 2026-12-10); source and narrow checks only, coordinator checks and device acceptance pending | Reconnect a disconnected display by itself when none is left active, once someone is at the Mac, within bounds |
| [0449](0449-desk-heartbeat-round-trip-and-first-run-fixes.md) | Proposed; source and narrow checks only, coordinator checks and device acceptance pending | Measure the desk heartbeat round trip without the peer's hold, bound the `Enter` timeout to 300 ms to 1 s and govern an `Enter` by it, fix the non-macOS engine warning, and show a Mac waiting for its peer to allow it |
| [0450](0450-share-keyboard-and-mouse-by-default.md) | Proposed; built and tested on macOS, other platforms and device acceptance pending | Share keyboard and mouse by default; an owner's off is stored, a legacy off with Macs added stays off, Flowbar's Universal Control holds a default off only while it is connected, and the guard polls only where Flowbar is installed |
| [0451](0451-live-display-inventory-and-adjustable-mac-placement.md) | Proposed; built and tested on macOS, other platforms and device acceptance pending | Poll displays while sharing is off so a paused Mac's display changes reach its peers, report built-in displays, place two Macs that meet the same way on both, and let the owner put any Mac on any side of another with one `muster desk place` |
| [0452](0452-desk-lanes-bound-to-an-interface.md) | Proposed; phases A and B built and tested on macOS, other platforms and device acceptance pending | Bind the desk to an interface with lanes: interface-bound QUIC connections beside PeerLink, Thunderbolt preferred under `auto` and learned per run, explicit choices per end, and the peer unavailable with `INTERFACE_DOWN` instead of a silent move |
| [0453](0453-release-1-7-0-beta1.md) | Accepted; released | Release 1.7.0-beta1 from main; the prerelease label lives in the desktop package, tag and page, not in the bundles |
| [0454](0454-voice-preset-labels-and-hints-as-catalog-text.md) | Accepted; source tests verified on macOS, other platforms and installed-device acceptance pending | Send voice preset labels and hints as catalog text so every shell shows them in its own language |
| [0455](0455-one-sharing-switch.md) | Proposed; built and tested on macOS, other platforms and device acceptance pending | One sharing switch per Mac and one share right per added Mac: keyboard and mouse, the clipboard and displays together, a per-Mac off stops both directions, the clipboard needs the peer to share back and the relay right, and a one-time notice after the upgrade |
| [0456](0456-multica-supervision-through-one-guest-shell.md) | Accepted; source tests and a disposable container verified on macOS, installation and runtime acceptance pending | Supervise the Multica container through one long-lived guest shell per container start, because every `container exec` leaks in Apple's unpatched runtime helper; fall back to one-shot execs at most every five minutes |
| [0457](0457-mac-releases-are-velopack-packages.md) | Accepted; repository instruction only | Publish only the Velopack portable from `package-macos.sh` as the Mac package on the download site and GitHub releases; a plain Xcode or `ditto` bundle has no `UpdateMac` or `sq.version` and cannot update itself |
| [0458](0458-desktop-update-errors-in-app-log.md) | Accepted; source tests verified on macOS, Windows and installed-device acceptance pending | Write every failed desktop update check, download, install start and install to `app.log` as one warning with the error Settings shows |
| [0459](0459-main-passes-clippy-and-rustfmt-again.md) | Accepted; macOS lint and source tests verified, Linux and Windows lint pending | Fix the rustfmt and Rust 1.98 clippy findings that had reached main, in code where possible and with commented local allows where the lint does not apply |
| [0460](0460-windows-reader-tests-scroll-with-the-scroll-bar.md) | Accepted; Windows control tests verified, installed GUI not rechecked | Scroll the plain-text reader in the Windows history tests with `WM_VSCROLL`, because an unfocused Edit control that hides its selection ignores `ScrollToCaret`; the whole `windows-worktree` program runs on Windows again |
| [0461](0461-phone-actions-on-side-chats-question-pagers-and-access-cards.md) | Accepted; source tests verified on macOS, device acceptance pending | Leave Codex side chats out of title uniqueness, step Claude question cards back with their pager and read command labels in order of preference, and name Claude's computer-use access card with its allow buttons |
| [0462](0462-list-claude-conversations-in-orcas-own-config-folder.md) | Accepted; source tests verified on macOS, installed-device acceptance pending | List the Claude Code conversations that Orca keeps in its own config folder (`CLAUDE_CONFIG_DIR` in its launch settings) beside the host's, drive them only through Orca, and fork none of them with the host's own login; Orca does not allow a separate Codex home |
| [0463](0463-codex-empty-answer-line.md) | Accepted, installed acceptance pending | Recognize the empty line in a Codex custom answer field even when suggestions are present |
| [0464](0464-release-1-7-1.md) | Accepted, released | Publish 1.7.1 with Apple build 215 on GitHub, OTA and internal TestFlight |
| [0465](0465-claude-question-page-readiness.md) | Accepted, installed acceptance pending | Match Claude's recommendation badge and verify each question page after navigation |
| [0466](0466-release-1-7-2.md) | Accepted, released | Publish 1.7.2 with Windows and Android downloads |
| [0467](0467-paired-administrators.md) | Accepted, device acceptance pending | Bound network administration to one phone and one desktop |
| [0468](0468-app-rpc.md) | Accepted, device acceptance pending | Use application RPC for Orca and DeepSeek Harness |
| [0469](0469-chatgpt-dots.md) | Accepted, device acceptance pending | Group ChatGPT Dots above Agent sessions |
| [0470](0470-linux-tui.md) | Accepted | Show a local Linux server dashboard in the terminal |
| [0471](0471-reply-only-servers.md) | Accepted | Limit controlled-only members to replies on the virtual network |
| [0472](0472-windows-terminal-workspace.md) | Accepted, installed acceptance pending | Share existing Windows Terminal consoles and start WSL distributions |
| [0473](0473-terminal-session-menu.md) | Accepted | Create standalone tmux sessions and native tabs from the terminal directory |
| [0474](0474-linux-service-owner.md) | Accepted | Bind the Linux service, local RPC and terminal to one account |
| [0475](0475-session-continuity.md) | Accepted, installed acceptance pending | Continue a session on its owning host across viewer changes |
| [0476](0476-desktop-writer.md) | Accepted, paired idle-send acceptance verified | Send through the existing desktop thread owner |
| [0477](0477-claude-desktop-peer.md) | Accepted | Continue a live Claude Desktop Code session from a paired viewer |
| [0478](0478-claude-desktop-callbacks.md) | Superseded by 0479 | Answer live Claude Desktop permission callbacks from a paired viewer |
| [0479](0479-claude-without-hook-configuration.md) | Accepted | Keep Claude desktop continuation independent of hook configuration |
| [0480](0480-claude-peer-ax-fallback.md) | Accepted | Fall back to Accessibility before Claude peer submission |
| [0481](0481-claude-approval-publication.md) | Accepted | Preserve approval results and bind Claude’s one-time menu action |
| [0482](0482-orca-codex-terminal-receipts.md) | Accepted | Confirm an Orca Codex submission when the turn signal is missing |
| [0483](0483-orca-codex-receipt-latency.md) | Accepted | Shorten the wait for busy Orca Codex prompts |
| [0484](0484-terminal-resize-history.md) | Accepted | Preserve terminal history when shrinking a viewport |
| [0485](0485-orca-cli-homes.md) | Accepted | Keep Orca terminal histories separate from desktop histories |
| [0486](0486-orca-history-preference.md) | Accepted | Offer separate Orca histories as an opt-in Mac setting |
| [0487](0487-release-1-8-0.md) | Accepted | Publish 1.8.0 for six platforms |
| [0488](0488-windows-codex-title-menu.md) | Accepted | Resolve the Windows Codex title menu before 1.8.0 |
| [0489](0489-single-dots-home.md) | Accepted | Show the single ChatGPT Dots home conversation |
| [0490](0490-release-1-8-1.md) | Accepted, released | Release Muster 1.8.1 from the Dots integration |
| [0491](0491-persistent-desktop-ipc.md) | Accepted; amended by 0515 | Keep desktop Code IPC available across launches on Mac and Windows |
| [0492](0492-orca-session-ownership.md) | Accepted | Keep Orca terminal sessions on Orca and match split Codex questions |
| [0493](0493-orca-runtime-codex.md) | Accepted | Discover linked Codex sessions in Orca’s runtime home |
| [0494](0494-desktop-send-preparation.md) | Accepted | Record desktop send preparation failures in the existing ledger |
| [0495](0495-bundled-app-tools.md) | Accepted | Recognize the compact macOS desktop Code launch |
| [0496](0496-desktop-ipc-health.md) | Accepted | Check desktop IPC on launch and explain native fallback |
| [0497](0497-sharing-menu-switch.md) | Accepted | Keep only the sharing switch in the macOS panel |
| [0498](0498-device-controls.md) | Accepted | Device controls and bounded send failure reporting |
| [0499](0499-release-1-8-2.md) | Accepted | Release Muster 1.8.2 |
| [0500](0500-apple-session-inspection.md) | Accepted | Apple session inspection and local usage |
| [0501](0501-desk-fixes-and-file-access-policy-profile.md) | Accepted | Desk fixes and the file access policy profile |
| [0502](0502-orca-control-always-on.md) | Accepted; device acceptance pending | Orca control is always on, with an Accessibility fallback |
| [0503](0503-on-device-voice-recognition.md) | Accepted | Recognize voice input on the device by default |
| [0504](0504-subagent-states-and-groups.md) | Accepted | Subagent states and Waiting/Working/Done groups |
| [0505](0505-answers-to-claude-go-through-ax.md) | Accepted | Answers to a Claude question are typed, not relayed |
| [0506](0506-claude-environment-menu-without-group-titles.md) | Accepted; source and tests verified, device acceptance pending | Find a Claude environment without relying on the menu's group titles |
| [0507](0507-code-review-agent-addon.md) | Accepted; requirement reviews amended by 0537; live model and Docker runs pending | An event-driven, multi-round, cross-project code review agent on the Claude Agent SDK as an addon |
| [0508](0508-review-agent-on-a-personal-machine-via-chat.md) | Accepted; live IM push and model run pending | Run the review agent on a personal machine from a chat: chat output, IM push, credential-free local builds |
| [0509](0509-peer-sends-need-no-foreground-window.md) | Accepted; source verified, device check pending | A send through the Claude peer or app-server IPC needs no foreground window |
| [0510](0510-locked-use-cover-is-black-before-the-screen-wakes.md) | Accepted; source verified, device check pending | The Locked Use cover is black before the screen wakes |
| [0511](0511-standing-unlock-under-the-locked-use-cover.md) | Accepted; source verified, device check pending | A standing unlock under the Locked Use cover, from a locked-and-idle delay until local input |
| [0512](0512-release-1-9-0.md) | Accepted; published for macOS | Muster 1.9.0 |
| [0513](0513-provider-quota-through-provider-clis.md) | Accepted; source verified, installed menu check pending | Read Claude, Gemini (Antigravity) and Grok quota windows through each provider's own CLI |
| [0514](0514-cheaper-catalog-projection-and-visibility.md) | Accepted; source verified, device measurement pending | Watching clients share one catalog build, check visibility against a cached exact owner set, and read nested children's states without building their summaries |
| [0515](0515-continue-a-codex-thread-while-the-app-is-closed.md) | Accepted; source verified, device check pending | Continue a Codex thread in Muster's own app-server child while the Codex app is closed and nothing holds the thread |
| [0516](0516-find-an-orca-terminal-cli-by-its-process.md) | Accepted; source tests verified, installed check pending | Find the Orca terminal of a CLI that Orca's record does not name by the CLI's process |
| [0517](0517-answer-codex-desktop-approvals-over-ipc.md) | Accepted; source and bundled app-server verified, device check pending | Answer Codex desktop approvals over the app-server IPC |
| [0518](0518-release-1-9-1.md) | Accepted; published for macOS | Muster 1.9.1 |
| [0519](0519-attach-presence-enrollment-only-with-a-proof.md) | Accepted; measured on a paired Mac | A forwarded call carries the Presence enrollment only with a presence proof, and a target skips decoding it when the binding is already installed |
| [0520](0520-cache-an-app-launchs-signature-check.md) | Accepted; measured on a paired Mac | Reuse a desktop app launch's passed signature check for a minute |
| [0521](0521-speculative-card-reads-never-unlock.md) | Accepted; verified on a locked Mac | A speculative permission-card read for a running session never starts Locked Use |
| [0522](0522-policy-before-extension-and-team-refusal-rules.md) | Accepted; verified on a Mac, MDM delivery pending | Install the file access policy before the extension, stop only listed teams by default, and save an MDM profile that grants the extension |
| [0523](0523-release-1-9-2.md) | Accepted; published for macOS, iOS (OTA and public TestFlight) and HarmonyOS | Muster 1.9.2 |
| [0524](0524-locked-control-and-standing-unlock-start-on.md) | Accepted; source verified, device check pending | Locked control and the standing unlock start on, a kept standing unlock outlives its requester, and a busy Claude session queues through AX |
| [0525](0525-file-access-policies-with-block-and-allow-lists.md) | Accepted; source verified, device check pending | File access policies with block and allow lists, a process tree, and MSanta's policy as the default |
| [0526](0526-file-protection-logs-off-the-decision-path.md) | Accepted; source verified, device check pending | File protection logs off the decision path |
| [0527](0527-start-orca-hidden-when-it-is-not-running.md) | Accepted; source and tests verified, device acceptance pending | Start Orca hidden when it is not running |
| [0528](0528-one-key-sender-and-a-measured-process-route.md) | Accepted; source and tests verified, measured on one Mac, installed-device acceptance pending | One key sender for desktop apps, with a measured process route |
| [0529](0529-windows-viewer-udp-ports.md) | Proposed | Allocate Windows viewer UDP ports per session |
| [0530](0530-windows-desktop-workspace.md) | Accepted, Windows form tests verified, installed acceptance pending | Align the Windows workspace with the Mac desktop |
| [0531](0531-windows-session-refresh.md) | Accepted, Windows form tests verified, paired refresh pending | Keep the Windows conversation stable during streaming |
| [0532](0532-windows-prompt-bubbles.md) | Accepted, Windows form tests verified, paired refresh pending | Group Windows prompt text in rounded bubbles |
| [0533](0533-remote-viewer-on-the-locked-mac.md) | Accepted; source and tests verified, physical Remote acceptance pending | A Remote viewer types on the Mac lock screen and reconnects after the standing unlock |
| [0534](0534-an-ax-agent-addon-with-background-ax-commands.md) | Accepted; source and tests verified, device acceptance pending | An AX agent addon driving owner-chosen apps through background `muster ax` commands |
| [0535](0535-per-version-reminders-and-the-harmonyos-system-installer.md) | Accepted; source, unit tests and the update site's download checks verified; HAP build (the ArkTS change is uncompiled), first signed manifest, publication and device acceptance pending | Remind once per version a day, and update HarmonyOS through the system's designated-device installer |
| [0536](0536-codex-desktop-workers-and-side-chats-that-say-why.md) | Accepted; source and tests verified, HarmonyOS uncompiled, signing, publication, installation and device acceptance pending | Find the Codex desktop worker under the app's helper, and let side chats say why they cannot answer |
| [0537](0537-review-agent-two-reviewers-sessions-knowledge-and-app.md) | Accepted; source, tests and Linux app build verified, live model runs pending; extended by 0538, macOS app replaced by 0539 | Review agent with two reviewers (Claude and Codex), one session per PR, a knowledge base, a local app and a standalone build |
| [0538](0538-review-agent-finding-checks-integration-environment-and-knowledge-repo.md) | Accepted; source and tests verified, live model and Docker runs pending | Review agent checks severe findings one at a time by reproducing them, in an integration environment, with a knowledge repository changed through PRs |
| [0539](0539-review-agent-native-macos-app.md) | Accepted; engine and Swift core verified on Linux; on a Mac the package built and tested, the app assembled, and a review ran in it; Developer ID signing and notarization pending | Review agent as a native SwiftUI macOS app around the bundled engine |
| [0542](0542-review-agent-through-a-model-gateway-in-homes-of-its-own.md) | Accepted; source, tests, Developer ID build and installation verified; a Claude round through the gateway verified; a Codex round through the gateway pending | Review agent through a model gateway, in homes of its own, signed with a stable identity |
| [0543](0543-review-agent-reviews-mcode-prs-through-tusk-server.md) | Accepted; reviews of MCode PRs (fetch, post, resolve, approve) implemented and tested with a fake `tusk-mcode`; a live MCode PR pending; replies to comments and fixes on the owner's PRs are later steps | Review agent reviews MCode PRs through Tusk Server |
| [0544](0544-review-agent-falls-back-to-claude-desktop-sessions.md) | Accepted; source and tests verified; grant, a live desktop step and installation verified on the M4mini; a fallback in a real round pending | Review agent falls back to Claude desktop sessions when its budget runs short |
| [0545](0545-review-agent-records-which-changed-files-were-opened.md) | Accepted; source and tests verified; a live round with a catch-up turn pending | Review agent records which changed files were opened |
| [0546](0546-review-agent-rules-by-path-and-groups-for-large-changes.md) | Accepted; source and tests verified; a live round of a large PR pending | Review agent adds rules by path and splits large changes into groups |
