# Archived decision records

These are the decision records written before 2026-12-18, under their
original numbers. They are history, not requirements: each one names the
record that replaced it, and the current decisions are in the records listed
in [docs/adr/README.md](../README.md). The numbers below are not ADR numbers
any more; cite one as "archived ADR NNNN" and link its file. Numbers that
appear inside these records refer to other archived records. Only their status
lines and links are maintained; their text is left as written.

| Old | Title | Domain | Replaced by |
| --- | --- | --- | --- |
| [0001](0001-require-adr-for-changes.md) | Require an ADR for every repository change | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0002](0002-provider-limits-and-bounded-relay-probes.md) | Respect provider limits and tolerate lost relay probes within the deadline | network | [ADR 0002](../0002-network.md) |
| [0003](0003-confirmed-conversation-workbench.md) | Confirm terminal commands and return results to their originating conversation | terminals | [ADR 0015](../0015-terminals.md) |
| [0004](0004-transport-recovery-and-stable-vnet-owner.md) | Recover transports under a stable Node and Vnet owner | network | [ADR 0002](../0002-network.md) |
| [0005](0005-isolate-desktop-rpc-requests.md) | Isolate desktop RPC requests and retain desktop authorization | network | [ADR 0002](../0002-network.md) |
| [0006](0006-desktop-presence-and-console-routing.md) | Desktop Presence enrollment and console routing | identity-access | [ADR 0003](../0003-identity-and-access.md) |
| [0007](0007-desktop-manual-locked-use.md) | Desktop manual Locked Use and selection observation | locked-use | [ADR 0004](../0004-locked-use.md) |
| [0008](0008-complete-delayed-vnet-startup.md) | Complete delayed Vnet startup independently of callers | network | [ADR 0002](../0002-network.md) |
| [0009](0009-task-contract-and-runtime-manifest.md) | Provide Muster as a Multica runtime behind a shim command | multica | [ADR 0014](../0014-multica.md) |
| [0010](0010-native-sidebar-metadata.md) | Recognize bounded native sidebar metadata | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0011](0011-linux-ci-artifact-budget.md) | Keep Linux CI within platform and storage limits | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0012](0012-pairing-presence-promotion.md) | Promote the verified pairing link to online | network | [ADR 0002](../0002-network.md) |
| [0013](0013-ci-must-be-askable.md) | CI has to be runnable on demand, and "no checks" is not a pass | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0014](0014-recovery-test-races.md) | Fix the recovery tests' own races | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0015](0015-offering-a-task-runtime-is-opt-in.md) | Offering this machine as a task runtime is opt-in | multica | [ADR 0014](../0014-multica.md) |
| [0016](0016-suspend-hosted-actions-budget.md) | Suspend hosted Actions when the owner exhausts the budget | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0017](0017-claude-question-submit-activation.md) | Activate Claude question Submit through its verified keyboard focus | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0018](0018-codex-approval-conversation-scope.md) | Scope native Codex approvals to the conversation | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0019](0019-submit-focus-sampling.md) | Sample Submit focus immediately before activation | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0020](0020-submit-window-focus-proof.md) | Verify Submit focus within the addressed application window | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0021](0021-desktop-startup-retry.md) | Retry the complete desktop startup through Shared Rust | apple-app | [ADR 0018](../0018-mac-app.md) |
| [0022](0022-sanitize-current-public-tree.md) | Sanitize the current source and documentation for publication | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0023](0023-bootstrap-sanitized-repository.md) | Bootstrap a sanitized repository with one commit | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0024](0024-cloud-external-testing-opt-in.md) | Make Cloud external testing opt-in | updates-distribution | [ADR 0021](../0021-updates-and-distribution.md) |
| [0025](0025-ignore-the-scheduler-token-in-the-working-tree.md) | Ignore the scheduler token that sits in the working tree | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0026](0026-cloud-trust-and-native-diagnostics.md) | Use platform Cloud trust and expose bounded native diagnostics | diagnostics | [ADR 0022](../0022-diagnostics.md) |
| [0027](0027-native-send-scan-reuse.md) | Reuse native send scans and batch control metadata | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0028](0028-codex-async-card-completion.md) | Keep asynchronous Codex cards after turn completion | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0029](0029-bounded-conversation-projection.md) | Page the conversation projection before native layout | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0030](0030-ios-recycled-conversation.md) | Recycle iOS conversation rows while retaining Rust pagination | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0031](0031-transcript-disclosure-state.md) | Retain transcript disclosure choices across cell reuse | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0032](0032-remove-cache-ttl-display.md) | Simplify conversation metadata and collapse file changes | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0033](0033-managed-terminal-compatibility.md) | Recover managed terminals and attach existing desktop clients | terminals | [ADR 0015](../0015-terminals.md) |
| [0034](0034-transcript-window-continuity.md) | Preserve transcript continuity across paging and tabs | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0035](0035-native-terminal-dev.md) | Select native terminal hosts and isolate local development | terminals | [ADR 0015](../0015-terminals.md) |
| [0036](0036-terminal-simulation-coverage.md) | Preserve native terminal events and bound cancelled requests | terminals | [ADR 0015](../0015-terminals.md) |
| [0037](0037-apple-recycled-history.md) | Recycle desktop transcripts and load history near the top | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0038](0038-client-send-diagnostics.md) | Export content-free client send diagnostics | diagnostics | [ADR 0022](../0022-diagnostics.md) |
| [0039](0039-exact-session-navigation.md) | Recover absent Claude sidebar rows by exact session navigation | native-sessions | [ADR 0007](../0007-native-desktop-sessions.md) |
| [0040](0040-desktop-navigation-identity.md) | Map Claude navigation to its desktop identity | native-sessions | [ADR 0007](../0007-native-desktop-sessions.md) |
| [0041](0041-macos-transcript-geometry.md) | Measure desktop transcript rows at their displayed width | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0042](0042-history-anchor-during-scroll.md) | Preserve the reading anchor when history arrives during scrolling | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0043](0043-ordered-terminal-input.md) | Preserve terminal input order across RPCs | terminals | [ADR 0015](../0015-terminals.md) |
| [0044](0044-ghostty-creation-under-locked-use.md) | Create Ghostty windows after an authorized unlock | terminals | [ADR 0015](../0015-terminals.md) |
| [0045](0045-native-send-fast-path.md) | Bound native send scans and settle receipts after relocking | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0046](0046-send-recovery-and-quiet-admission.md) | Recover send outcomes without replay and wait for quiet before navigation | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0047](0047-transcript-reading-anchor-parity.md) | One reading-anchor policy for both Apple transcripts | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0048](0048-admitted-send-acknowledgement.md) | Acknowledge a send against the conversation, not only its outcome | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0049](0049-web-window-onto-one-origin.md) | A web window onto one origin, fetched by the person's own browser | addons | [ADR 0024](../0024-add-ons.md) |
| [0050](0050-paired-release-1-0-94.md) | Land the outstanding branches and release them as 1.0.94 (85) | release | [RELEASES.md](../../RELEASES.md) |
| [0051](0051-multica-management-and-live-catalog.md) | Manage Multica containers and subscribe to session catalogs | multica | [ADR 0014](../0014-multica.md) |
| [0052](0052-targeted-multica-deployment.md) | Deploy Multica management and relocate the existing workspace root | multica | [ADR 0014](../0014-multica.md) |
| [0053](0053-multica-native-workbench-and-runtime-routing.md) | Native read-only Multica workbench | multica | [ADR 0014](../0014-multica.md) |
| [0054](0054-native-multica-targeted-installation.md) | Targeted installation of the native Multica workbench | multica | [ADR 0014](../0014-multica.md) |
| [0055](0055-clear-every-input-before-a-submission.md) | Clear every input before a submission, and hold a quiet cover | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0056](0056-bounded-scans-skip-transcripts-and-retry-vanished-nodes.md) | Session scans skip transcripts; control scans retry a vanished node | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0057](0057-targeted-deployment-1-1-0.md) | Targeted deployment of 1.1.0 (90) and device acceptance | release | [RELEASES.md](../../RELEASES.md) |
| [0058](0058-duplicate-views-use-the-main-window.md) | Several views of one conversation use the main window's view | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0059](0059-first-public-apple-release.md) | First public Apple release and pull-request-only main | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0060](0060-multica-runtime-recovery.md) | Recover native Multica runtimes across release upgrades | multica | [ADR 0014](../0014-multica.md) |
| [0061](0061-send-receipt-format-and-manual-resolution.md) | Provider URL formatting and explicit send resolution | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0062](0062-scoped-composers-and-send-preparation-outcomes.md) | Scope duplicate composers and record preparation failures | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0063](0063-queue-receipts-use-provider-text-matching.md) | Queue receipts use provider text matching | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0064](0064-multica-native-runtime.md) | Desktop-first Multica runtimes | multica | [ADR 0014](../0014-multica.md) |
| [0065](0065-native-session-identity-and-warm-creation.md) | Native session identity and warm Claude creation | native-sessions | [ADR 0007](../0007-native-desktop-sessions.md) |
| [0066](0066-native-codex-project-identity.md) | Bind Codex creation to the selected project identity | native-sessions | [ADR 0007](../0007-native-desktop-sessions.md) |
| [0067](0067-paired-release-1-1-4.md) | Integrate runtime recovery and publish Apple 1.1.4 | release | [RELEASES.md](../../RELEASES.md) |
| [0068](0068-send-retry-and-ignore.md) | Retry and ignore unconfirmed-send notices | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0069](0069-composer-return-key.md) | Enter sends and Shift+Enter inserts a newline | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0070](0070-paired-release-1-1-5.md) | Publish paired Apple 1.1.5 | release | [RELEASES.md](../../RELEASES.md) |
| [0071](0071-small-change-execution.md) | Bound the execution cost of small changes | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0072](0072-multica-install-dialog.md) | Guided Multica installation with live logs | multica | [ADR 0014](../0014-multica.md) |
| [0073](0073-deepseek-harness-session-viewing.md) | View DeepSeek Harness sessions; do not drive the app yet | deepseek-harness | [ADR 0012](../0012-deepseek-harness.md) |
| [0074](0074-deepseek-harness-plugin-control.md) | Drive DeepSeek Harness through a Muster plugin inside the app | deepseek-harness | [ADR 0012](../0012-deepseek-harness.md) |
| [0075](0075-claude-registry-entries-without-cli-session.md) | A Claude conversation without a CLI session hides no other | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0076](0076-paired-release-1-1-6.md) | Publish Apple 1.1.6 to the OTA page and this Mac | release | [RELEASES.md](../../RELEASES.md) |
| [0077](0077-multica-runtime-state-and-manual-upgrade.md) | Multica support: current state, version visibility and manual upgrade | multica | [ADR 0014](../0014-multica.md) |
| [0078](0078-multica-daemon-detection-without-pid-file.md) | Detect the guest Multica daemon without a pid file | multica | [ADR 0014](../0014-multica.md) |
| [0079](0079-install-multica-daemon-detection-fix.md) | Install the Multica daemon-detection fix as desktop 1.1.7 (97) | release | [RELEASES.md](../../RELEASES.md) |
| [0080](0080-session-list-scan-prunes-conversation-views.md) | The desktop session-list scan prunes conversation views | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0081](0081-paired-release-1-1-8.md) | Publish Apple 1.1.8 (98) and install it on the three Macs | release | [RELEASES.md](../../RELEASES.md) |
| [0082](0082-progressive-architecture-documentation.md) | Progressive disclosure for long reference documents | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0083](0083-idle-compaction.md) | Compact idle Claude Code conversations once, opt-in | native-sessions | [ADR 0007](../0007-native-desktop-sessions.md) |
| [0084](0084-keep-awake-menu.md) | Keep Awake and Keep Screen On in the Mac app menu | apple-app | [ADR 0018](../0018-mac-app.md) |
| [0085](0085-paired-release-1-1-9.md) | Publish Apple 1.1.9 (99) and install it on the three Macs | release | [RELEASES.md](../../RELEASES.md) |
| [0086](0086-dsh-session-chrome-and-trace.md) | DeepSeek-Harness session chrome, trace page and a DeepSeek conversation style | deepseek-harness | [ADR 0012](../0012-deepseek-harness.md) |
| [0087](0087-idle-compaction-on-a-locked-or-busy-mac.md) | Idle compaction on a locked or busy Mac | locked-use | [ADR 0004](../0004-locked-use.md) |
| [0088](0088-unattended-desktop-updates.md) | Unattended desktop updates and a new feed signing key | updates-distribution | [ADR 0021](../0021-updates-and-distribution.md) |
| [0089](0089-paired-release-1-1-10.md) | Publish Apple 1.1.10 (100) and install it on the three Macs | release | [RELEASES.md](../../RELEASES.md) |
| [0090](0090-reuse-transcript-heads-between-rescans.md) | Reuse transcript heads between catalog rescans | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0091](0091-prune-conversation-views-only-where-separate.md) | Prune conversation views only in apps that expose them apart | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0092](0092-paired-release-1-1-11.md) | Publish Apple 1.1.11 (101) and install it on the three Macs | release | [RELEASES.md](../../RELEASES.md) |
| [0093](0093-app-and-cli-capability-control-design.md) | Separate App and CLI sessions in a capability-based control design | providers | [ADR 0013](../0013-agent-providers.md) |
| [0094](0094-local-plugin-contract-and-receipt-recovery.md) | Bind local App plugin operations and recover send receipts | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0095](0095-shared-ax-navigation-and-preparation.md) | Share AX navigation and reuse verified preparation | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0096](0096-question-editor-preparation.md) | Rebind and refresh question editors during preparation | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0097](0097-task-scoped-scheduler-grant-for-locked-use.md) | Task-scoped scheduler grant for Locked Use | locked-use | [ADR 0004](../0004-locked-use.md) |
| [0098](0098-focused-question-field-deletion.md) | Delete a proven question-editor selection through the application | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0099](0099-local-claude-identity-and-permission-cards.md) | Bind local Claude sessions and permission cards by identity | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0100](0100-locked-claude-permission-cards.md) | Observe and retain local Claude permission cards across lock | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0101](0101-question-placeholder-projection.md) | Recognize the empty optional question reply projection | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0102](0102-session-sections-hierarchy-search.md) | Native session sections, Claude hierarchy and conversation search | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0103](0103-visible-tabs-and-provider-aggregation.md) | Visible session tabs and provider aggregation | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0104](0104-three-category-session-catalog.md) | Three-category session catalog | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0105](0105-l4forwarder-addon.md) | Forward loopback-only member services with the l4forwarder addon | addons | [ADR 0024](../0024-add-ons.md) |
| [0106](0106-deepseek-harness-session-adaptation.md) | DeepSeek Harness session adaptation on every surface | deepseek-harness | [ADR 0012](../0012-deepseek-harness.md) |
| [0107](0107-l4forwarder-in-muster-app.md) | Ship l4forwarder in Muster.app and let musterd run it | addons | [ADR 0024](../0024-add-ons.md) |
| [0108](0108-watch-l4forwarder-configuration.md) | Watch the l4forwarder configuration instead of polling it | addons | [ADR 0024](../0024-add-ons.md) |
| [0109](0109-uuid-session-refresh-and-permission-lifetime.md) | Reconcile session metadata by UUID and preserve permission lifetimes | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0110](0110-native-groups-paging-and-session-entry.md) | Native groups, incremental catalog pages and fresh session entry | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0111](0111-native-organization-ax-and-file-confirmation.md) | Native organization through AX with file confirmation | native-sessions | [ADR 0007](../0007-native-desktop-sessions.md) |
| [0112](0112-silent-native-catalog-read-failures.md) | Ignore native catalog read failures in the interface | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0113](0113-pin-only-session-catalog.md) | Show only Pin and the ordinary session list | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0114](0114-restore-unlanded-1-0-21-field-fixes.md) | Restore two 1.0.21 field fixes that never landed | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0115](0115-target-scoped-local-input.md) | Count only local input that could reach the target app | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0116](0116-failure-screenshot-analysis.md) | Look at a failed native send with the user's own LLM | diagnostics | [ADR 0022](../0022-diagnostics.md) |
| [0117](0117-bounded-view-cache-and-empty-pin.md) | Bound the view cache on disk and drop an empty Pin | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0118](0118-sweep-past-an-unreadable-worktree.md) | Sweep past a worktree that cannot answer for itself | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0119](0119-ignore-loose-credential-files.md) | Ignore the credential file types the fleet actually keeps loose | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0120](0120-locked-control-without-a-per-operation-signature.md) | `locked.control` authorizes Locked Use without a per-operation signature | locked-use | [ADR 0004](../0004-locked-use.md) |
| [0121](0121-generated-xcode-project-follows-project-yml.md) | `project.yml` is the Mac project's only version, and drift is reported | updates-distribution | [ADR 0021](../0021-updates-and-distribution.md) |
| [0122](0122-wait-for-the-app-to-exit-before-replacing-it.md) | Wait for Muster to exit before replacing its bundle | updates-distribution | [ADR 0021](../0021-updates-and-distribution.md) |
| [0123](0123-the-daemon-leaves-the-dock.md) | The daemon leaves the Dock instead of moving out of the bundle | apple-app | [ADR 0018](../0018-mac-app.md) |
| [0124](0124-prompt-for-screen-recording-and-move-terminal-authorization.md) | Prompt for Screen Recording at startup, and move terminal authorization to the Terminals page | apple-app | [ADR 0018](../0018-mac-app.md) |
| [0125](0125-screen-recording-is-the-bundles-and-only-a-restart-takes-it.md) | Screen Recording is the bundle's, and only a restart takes it | apple-app | [ADR 0018](../0018-mac-app.md) |
| [0126](0126-multica-bridge-follows-the-container-gateway.md) | The Multica runtime bridge follows the container gateway | multica | [ADR 0014](../0014-multica.md) |
| [0127](0127-the-daemon-stays-out-of-launch-services.md) | The daemon stays out of Launch Services instead of leaving the Dock | apple-app | [ADR 0018](../0018-mac-app.md) |
| [0128](0128-the-panel-helper-keeps-its-own-identity.md) | The AppKit panel helper ships outside `Contents/MacOS` | apple-app | [ADR 0018](../0018-mac-app.md) |
| [0129](0129-ask-ax-for-windows-by-name.md) | Ask the Accessibility API for windows by name, not by walking children | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0130](0130-mount-the-multica-data-image-before-the-container-starts.md) | Mount the Multica data image before the container starts | multica | [ADR 0014](../0014-multica.md) |
| [0131](0131-a-locked-screen-explains-the-missing-windows.md) | A locked screen explains the missing windows | locked-use | [ADR 0004](../0004-locked-use.md) |
| [0132](0132-restore-the-daemons-background-registration.md) | Restore the daemon's background registration, and the Dock tile goes | apple-app | [ADR 0018](../0018-mac-app.md) |
| [0133](0133-mount-the-multica-data-image-as-the-user.md) | Mount the Multica data image as the user, not through diskutil | multica | [ADR 0014](../0014-multica.md) |
| [0134](0134-activate-claude-next-and-back-by-keyboard-focus.md) | Activate Claude's Next and Back through keyboard focus | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0135](0135-give-session-watches-the-forwarding-budget.md) | Give session watches the forwarding budget and report why they ended | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0136](0136-settle-relay-carrier-switches.md) | Settle relay carrier switches | network | [ADR 0002](../0002-network.md) |
| [0137](0137-keep-the-desktop-apps-log-in-a-file.md) | Keep the desktop app's log in a file | diagnostics | [ADR 0022](../0022-diagnostics.md) |
| [0138](0138-paired-release-1-1-22.md) | Publish Apple 1.1.22 (112) and install it on the three Macs | release | [RELEASES.md](../../RELEASES.md) |
| [0139](0139-cache-macos-transcript-row-measurements.md) | Reuse unchanged macOS transcript row measurements | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0140](0140-resolve-cargo-output-through-cargo-target-dir.md) | Resolve Cargo output through CARGO_TARGET_DIR | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0141](0141-multica-service-and-dsh-app-bridge-design.md) | Design a separate Multica service and a DSH App runtime bridge | multica | [ADR 0014](../0014-multica.md) |
| [0142](0142-session-history-and-live-push-latency.md) | Keep session history and live pushes independent of catalog work | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0143](0143-paired-release-1-1-23.md) | Publish Apple 1.1.23 (113) from main and install the fleet | release | [RELEASES.md](../../RELEASES.md) |
| [0144](0144-local-release-and-independent-installation.md) | Local Apple release and independent installation jobs | updates-distribution | [ADR 0021](../0021-updates-and-distribution.md) |
| [0145](0145-isolate-slow-subscriptions-and-bound-chat-entry.md) | Isolate slow subscriptions and bound chat entry history | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0146](0146-request-streams-over-the-quic-peer-pool.md) | Requests own service streams over the QUIC peer pool | network | [ADR 0002](../0002-network.md) |
| [0147](0147-correlated-session-load-diagnostics.md) | Correlated session loading diagnostics | diagnostics | [ADR 0022](../0022-diagnostics.md) |
| [0148](0148-per-device-provider-catalog-pages.md) | Ten-session pages per device and provider | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0149](0149-multica-ownership-reservations.md) | Reserve exact native identities for Multica task ownership | multica | [ADR 0014](../0014-multica.md) |
| [0150](0150-remote-desktop-session-creation.md) | Create desktop app sessions from another device | native-sessions | [ADR 0007](../0007-native-desktop-sessions.md) |
| [0151](0151-session-reconciliation-and-retry-evidence.md) | Content-aware session reconciliation and retry evidence | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0152](0152-install-1-1-26-for-desktop-session-acceptance.md) | Install Apple 1.1.26 (116) for desktop session acceptance | release | [RELEASES.md](../../RELEASES.md) |
| [0153](0153-large-session-history-costs.md) | Bound repeated work for large session histories | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0154](0154-wait-for-slow-codex-windows.md) | Wait for slow Codex windows and install 1.1.27 | native-sessions | [ADR 0007](../0007-native-desktop-sessions.md) |
| [0155](0155-remove-finish-session-script.md) | Remove the finish-session landing script | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0156](0156-container-process-resource-lifecycle.md) | Bound container exec resources and wrapper reconciliation | multica | [ADR 0014](../0014-multica.md) |
| [0157](0157-publish-apple-1-1-27.md) | Publish Apple 1.1.27 (117) on the OTA page | release | [RELEASES.md](../../RELEASES.md) |
| [0158](0158-queued-message-actions-and-codex-paginated-runtime.md) | Queued message actions and Codex paginated runtime state | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0159](0159-grow-the-history-window.md) | Grow the conversation history window instead of sliding it | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0160](0160-turn-pages-and-work-on-demand.md) | Page history by turns and load a turn's work on demand | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0161](0161-multica-task-session-isolation.md) | Enforce registered task ownership and expose scoped Multica browsing | multica | [ADR 0014](../0014-multica.md) |
| [0162](0162-multica-workbench-operations.md) | Edit Multica agents and operate issues through the host workbench | multica | [ADR 0014](../0014-multica.md) |
| [0163](0163-multica-dsh-task-sessions.md) | Create and reopen task sessions in the running DSH App | deepseek-harness | [ADR 0012](../0012-deepseek-harness.md) |
| [0164](0164-the-daemons-main-thread-serves-the-window-server.md) | The daemon's main thread serves the window server's event queue | apple-app | [ADR 0018](../0018-mac-app.md) |
| [0165](0165-a-locked-permission-card-read-reserves-no-provider-queue.md) | A locked permission-card read reserves no provider queue | locked-use | [ADR 0004](../0004-locked-use.md) |
| [0166](0166-release-apple-1-1-28.md) | Release Apple 1.1.28 (118) to every Mac and iPhone | release | [RELEASES.md](../../RELEASES.md) |
| [0167](0167-deepseek-harness-native-session-creation.md) | Create DeepSeek Harness sessions through Muster's plugin | deepseek-harness | [ADR 0012](../0012-deepseek-harness.md) |
| [0168](0168-coalesce-session-catalog-updates.md) | Coalesce live session list updates | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0169](0169-package-quieter-session-list.md) | Package the session list refresh change for desktop acceptance | release | [RELEASES.md](../../RELEASES.md) |
| [0170](0170-session-provider-lookup.md) | Read the session provider without projecting its descendants | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0171](0171-mobile-display-blackout.md) | Mobile control of Mac display blackout | locked-use | [ADR 0004](../0004-locked-use.md) |
| [0172](0172-passive-discovery-and-catalog-cost.md) | Bound passive discovery and reuse unchanged catalog projections | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0173](0173-direct-native-cli-protocols.md) | Connect CLI sessions directly to the native provider protocols | cli-sessions | [ADR 0008](../0008-native-cli-sessions.md) |
| [0174](0174-compact-claude-wrap-up.md) | Show Claude's optional wrap-up as inline actions on Apple | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0175](0175-codex-catalog-recency-cache.md) | Reuse per-thread message times during shared catalog discovery | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0176](0176-session-media-and-events.md) | Display provider images and recorded session events | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0177](0177-reuse-runtime-transcript-observations.md) | Reuse passive transcript observations and suppress identical runtime notifications | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0178](0178-consistent-session-list-rows.md) | Use one session row across providers | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0179](0179-publish-unified-apple-catalog.md) | Publish the unified Apple session catalog | release | [RELEASES.md](../../RELEASES.md) |
| [0180](0180-compact-ios-catalog-status.md) | Keep status on the title line of iPhone catalog rows | mobile-apps | [ADR 0020](../0020-mobile-apps.md) |
| [0181](0181-native-create-model-and-effort.md) | Choose a new desktop session's model and effort before its first message | native-sessions | [ADR 0007](../0007-native-desktop-sessions.md) |
| [0182](0182-publish-native-create-options.md) | Publish native create options as Apple 1.1.36 (126) | release | [RELEASES.md](../../RELEASES.md) |
| [0183](0183-locked-codex-creation-stages.md) | Route a covered Codex creation before its first composer | native-sessions | [ADR 0007](../0007-native-desktop-sessions.md) |
| [0184](0184-multica-task-authorized-codex-creation.md) | Authorize a locked Codex creation for one Multica run | multica | [ADR 0014](../0014-multica.md) |
| [0185](0185-the-daemon-hands-launch-requests-to-the-app.md) | The daemon hands launch requests to the app | apple-app | [ADR 0018](../0018-mac-app.md) |
| [0186](0186-dev-builds-keep-line-tables-only.md) | Dev builds keep line tables only | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0187](0187-trusted-multica-dispatch.md) | Let the host authorize the owner's direct Multica assignment | multica | [ADR 0014](../0014-multica.md) |
| [0188](0188-publish-macos-trusted-dispatch.md) | Publish trusted dispatch in Muster for macOS 1.1.37 | release | [RELEASES.md](../../RELEASES.md) |
| [0189](0189-reuse-native-create-windows.md) | Reuse desktop windows for native session creation | native-sessions | [ADR 0007](../0007-native-desktop-sessions.md) |
| [0190](0190-background-desktop-admission.md) | Admit desktop operations on the executor without taking foreground | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0191](0191-native-multica-receipts.md) | Match native composer records and include the assigned issue | multica | [ADR 0014](../0014-multica.md) |
| [0192](0192-unlocked-multica-project-directory.md) | Run an enrolled Multica project in its registered Codex directory | multica | [ADR 0014](../0014-multica.md) |
| [0193](0193-jumper-browser-identity-probe.md) | Verify the identity of one terminal host through Chrome | terminals | [ADR 0015](../0015-terminals.md) |
| [0194](0194-close-menu-read-decides.md) | A finished read decides when the model/effort menu closed | native-sessions | [ADR 0007](../0007-native-desktop-sessions.md) |
| [0195](0195-publish-browser-terminal.md) | Publish the Chrome terminal identity probe in Apple 1.1.38 | release | [RELEASES.md](../../RELEASES.md) |
| [0196](0196-foreground-waits-and-provider-queue.md) | Keep foreground handoffs out of occupied provider queues | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0197](0197-inline-recorded-work.md) | Show recorded reasoning and tool descriptions inline | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0198](0198-publish-apple-1-1-39.md) | Publish Apple 1.1.39 and select build 129 for external testing | release | [RELEASES.md](../../RELEASES.md) |
| [0199](0199-local-dispatch-grant-for-locked-use.md) | A standing local dispatch grant for Locked Use | locked-use | [ADR 0004](../0004-locked-use.md) |
| [0200](0200-optional-requester-locked-use-auth.md) | Make requester authentication optional on macOS for Locked Use | locked-use | [ADR 0004](../0004-locked-use.md) |
| [0201](0201-background-claude-card-selection.md) | Locate a Claude approval card through its background sidebar | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0202](0202-publish-apple-1-1-40.md) | Publish Apple 1.1.40 (130) | release | [RELEASES.md](../../RELEASES.md) |
| [0203](0203-restore-native-navigation.md) | Restore a borrowed native session after an operation | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0204](0204-release-apple-1-1-41.md) | Publish Apple 1.1.41 (131) with native session restoration | release | [RELEASES.md](../../RELEASES.md) |
| [0205](0205-background-native-tasks.md) | Locate desktop sessions in the background for every operation | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0206](0206-publish-apple-1-1-42.md) | Publish Apple 1.1.42 (132) with background session selection | release | [RELEASES.md](../../RELEASES.md) |
| [0207](0207-apple-143-retest.md) | Identify the macOS retest with Apple build 133 | release | [RELEASES.md](../../RELEASES.md) |
| [0208](0208-one-window-per-native-session-operation.md) | Bind existing desktop session operations to one window | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0209](0209-release-apple-1-1-44.md) | Release Apple 1.1.44 (134) with single-window session selection | release | [RELEASES.md](../../RELEASES.md) |
| [0210](0210-refresh-turn-pricing.md) | Refresh the offline turn pricing catalog | providers | [ADR 0013](../0013-agent-providers.md) |
| [0211](0211-release-apple-1-1-45.md) | Release Apple 1.1.45 (135) with the refreshed pricing catalog | release | [RELEASES.md](../../RELEASES.md) |
| [0212](0212-forced-mask-tiles-and-session-launch.md) | Forced mask beside Locked Use, session launch origin and Muster archive | locked-use | [ADR 0004](../0004-locked-use.md) |
| [0213](0213-bare-sidebar-badges-and-quiet-speculative-card-reads.md) | Recognize bare sidebar badges and keep speculative card reads quiet | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0214](0214-member-display-name.md) | Rename an enrolled device | identity-access | [ADR 0003](../0003-identity-and-access.md) |
| [0215](0215-side-questions.md) | Side chats are independently addressable sub-sessions | native-sessions | [ADR 0007](../0007-native-desktop-sessions.md) |
| [0216](0216-background-approval-window.md) | Resolve a background Claude window for approval inspection | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0217](0217-transcript-view-initializers-internal.md) | Keep the transcript views' memberwise initializers internal | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0218](0218-removed-device-readd.md) | A removed device may rejoin through a fresh admin-approved Add | identity-access | [ADR 0003](../0003-identity-and-access.md) |
| [0219](0219-release-apple-1-1-46.md) | Publish Apple 1.1.46 (136) | release | [RELEASES.md](../../RELEASES.md) |
| [0220](0220-background-only-native-creation.md) | Create native sessions only while the provider is in the background | native-sessions | [ADR 0007](../0007-native-desktop-sessions.md) |
| [0221](0221-multica-workspace-folder-sessions.md) | Create Multica sessions in the run's workspace folder | multica | [ADR 0014](../0014-multica.md) |
| [0222](0222-locked-use-dims-displays.md) | Locked Use dims the displays instead of covering them | locked-use | [ADR 0004](../0004-locked-use.md) |
| [0223](0223-locked-use-blackens-displays-with-a-gamma-table.md) | Locked Use blackens the displays with a gamma table | locked-use | [ADR 0004](../0004-locked-use.md) |
| [0224](0224-claude-sidebar-status-in-row-name.md) | Match Claude sidebar rows whose name includes their status word | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0225](0225-multica-run-grant-closes-after-its-first-turn.md) | A Multica run's grant closes after its first turn | multica | [ADR 0014](../0014-multica.md) |
| [0226](0226-task-local-scopes-are-plain-functions.md) | Task-local scopes are plain functions, not async fns | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0227](0227-system-launchagent-startup-gate-and-full-restart.md) | musterd runs from a system LaunchAgent, the app starts it before its main page, and a restart restarts every Muster process | apple-app | [ADR 0018](../0018-mac-app.md) |
| [0228](0228-hourly-redacted-log-upload.md) | Desktops upload redacted log increments hourly, grouped by network | diagnostics | [ADR 0022](../0022-diagnostics.md) |
| [0229](0229-log-collector-behind-nginx-on-8443.md) | The log collector sits behind nginx as legacy-logs.example.org:8443 | diagnostics | [ADR 0022](../0022-diagnostics.md) |
| [0230](0230-claude-environment-by-main-folder.md) | Pick a Claude environment by its main folder, extra folders included | native-sessions | [ADR 0007](../0007-native-desktop-sessions.md) |
| [0231](0231-release-apple-1-1-47.md) | Publish Apple 1.1.47 (137) | release | [RELEASES.md](../../RELEASES.md) |
| [0232](0232-windows-vnet-node.md) | Run a network-only node on Windows | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0233](0233-windows-desktop-msi.md) | Windows desktop and MSI distribution | updates-distribution | [ADR 0021](../0021-updates-and-distribution.md) |
| [0234](0234-windows-desktop-control.md) | Windows desktop chat control and presence | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0235](0235-integrate-windows-desktop.md) | Integrate the Windows desktop with the current shared runtime | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0236](0236-unprivileged-windows-development.md) | Run Windows development builds as the signed-in user | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0237](0237-windows-composer-draft-revisions.md) | Bind Windows chat actions to the active editor revision | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0238](0238-windows-composer-attachments-and-return.md) | Adapt desktop chat attachments and Return to Windows | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0239](0239-windows-single-maximized-desktop.md) | Open one maximized Windows desktop per user session | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0240](0240-windows-portable-distribution.md) | Distribute Windows as a per-user portable package | updates-distribution | [ADR 0021](../0021-updates-and-distribution.md) |
| [0241](0241-windows-agent-session-actions.md) | Expose session creation and catalog actions on Windows | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0242](0242-muster-remote-desktop-engines.md) | Bundle remote desktop engines behind Muster authorization | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0243](0243-windows-session-file-previews.md) | Show session files and recorded changes on Windows | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0244](0244-windows-terminal-catalog.md) | Select the terminal host on Windows | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0245](0245-windows-interactive-terminal-grid.md) | Render and operate the shared terminal grid on Windows | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0246](0246-desktop-chat-history-availability.md) | Distinguish unobserved desktop chat history from an empty conversation | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0247](0247-windows-conversation-terminal.md) | Open the session terminal from a Windows conversation | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0248](0248-windows-transcript-work-steps.md) | Inspect conversation work steps on Windows | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0249](0249-windows-desktop-chat-sidebar.md) | Keep the desktop chat directory beside the Windows conversation | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0250](0250-windows-isolated-gui-development.md) | Run the Windows development GUI with its own local daemon | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0251](0251-windows-local-relay-settings.md) | Show and configure the local relay on Windows | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0252](0252-windows-network-member-details.md) | Display the selected network member on Windows | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0253](0253-windows-network-invitations.md) | Display and paste network invitations on Windows | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0254](0254-windows-conversation-options.md) | Show conversation model and reasoning options in a Windows dialog | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0255](0255-windows-managed-terminal-handoff.md) | Attach a Windows desktop client to the conversation shell | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0256](0256-windows-button-menu-lifetime.md) | Bind Windows action menus to their anchor control | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0257](0257-windows-tmux-server-start-deadline.md) | Allow MSYS2 tmux to restart its server on Windows | terminals | [ADR 0015](../0015-terminals.md) |
| [0258](0258-windows-transcript-file-diffs.md) | Inspect file diffs in Windows conversations | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0259](0259-windows-jump-to-latest.md) | Jump to the latest conversation messages on Windows | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0260](0260-windows-chrome-extension-setup.md) | Expose Chrome extension setup and connection checks on Windows | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0261](0261-windows-chrome-management-address.md) | Copy the Chrome extension management address on Windows | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0262](0262-local-settings-port-policy.md) | Save the Settings port policy on the device that supplied it | network | [ADR 0002](../0002-network.md) |
| [0263](0263-windows-back-and-settings-shortcuts.md) | Use shared Back availability and desktop navigation shortcuts on Windows | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0264](0264-windows-agent-directory.md) | Keep the Agents directory visible beside Windows session details | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0265](0265-windows-queued-messages.md) | Show the provider message queue beside the Windows composer | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0266](0266-windows-conversation-locked-use-status.md) | Show pending Locked Use in Windows conversations | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0267](0267-catalog-failure-notices.md) | Preserve the cause and host of catalog failures | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0268](0268-windows-turn-summary.md) | Display turn accounting in Windows conversations | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0269](0269-windows-transcript-links.md) | Open Markdown links from Windows conversations | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0270](0270-windows-reader-accessibility.md) | Name Windows transcript and preview readers for accessibility | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0271](0271-windows-vnet-retry.md) | Retry failed Windows vnet startup on the running local node | network | [ADR 0002](../0002-network.md) |
| [0272](0272-windows-side-chat-end-confirmation.md) | Confirm ending a side chat on Windows | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0273](0273-desktop-chat-cached-host.md) | Verify the host before enabling a restored desktop chat directory | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0274](0274-windows-keep-awake.md) | Keep the Windows desktop awake while Muster is running | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0275](0275-windows-workspace-layout.md) | Give the Windows directory and conversation separate panes | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0276](0276-windows-chat-markdown-and-composer.md) | Render conversation Markdown and distinguish user input on Windows | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0277](0277-paired-desktop-host-offer.md) | Bind remote desktop sharing to the selected member and local owner | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0278](0278-sunshine-session-input.md) | Start the downstream Sunshine child with one session certificate | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0279](0279-gamestream-session-bridge.md) | Carry fixed GameStream engine channels within an admitted session | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0280](0280-native-paired-desktop.md) | Open a paired desktop from the native device view | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0281](0281-windows-codex-desktop-send.md) | Verify the Windows Codex thread before sending | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0282](0282-source-built-desktop-engines.md) | Build the paired desktop engines from Muster source | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0283](0283-muster-mac-capture-identity.md) | Authorize the enclosing Muster app for paired desktop capture | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0284](0284-basic-network-and-device-service-access.md) | Basic network grants and device-owned service access | identity-access | [ADR 0003](../0003-identity-and-access.md) |
| [0285](0285-fallback-relay.md) | Reach a peer through an independent fallback relay | network | [ADR 0002](../0002-network.md) |
| [0286](0286-remember-paired-desktop-access.md) | Remember incoming desktop access for a paired device | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0287](0287-desktop-service-authorization.md) | Authorize remote desktop as a persistent service | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0288](0288-desktop-viewer-media-status.md) | Report native viewer failures to the desktop session | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0289](0289-desktop-host-session-lifetime.md) | Keep the capture engine active for the paired desktop session | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0290](0290-desktop-media-bursts.md) | Buffer video packet bursts in the paired desktop broker | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0291](0291-watch-recovery-and-terminal-setup.md) | Preserve session watch failures and distinguish terminal setup from creation | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0292](0292-working-composer-queue-receipt.md) | Recognize a working composer's return to Stop as queue acceptance | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0293](0293-multiline-prompt-display-and-paginated-receipts.md) | Display Codex hard breaks and follow each thread's rollout for send receipts | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0294](0294-desktop-host-idle-and-viewer-window.md) | Retire idle desktop hosts and use an independent viewer window | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0295](0295-desktop-takeover-confirmation.md) | Confirm replacement of the current desktop viewer | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0296](0296-embedded-remote-workspace.md) | Embed remote desktop in the Windows Remote workspace | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0297](0297-codex-background-project-picker.md) | Select a Codex project from the background new-chat form | native-sessions | [ADR 0007](../0007-native-desktop-sessions.md) |
| [0298](0298-desktop-task-execution.md) | Serialize desktop tasks and admit quiet foreground windows | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0299](0299-apple-remote-workspace.md) | View paired desktops in the Apple Remote workspace | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0300](0300-apple-remote-stream-settings.md) | Configure the Apple Remote stream before connecting | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0301](0301-desktop-gamestream-roles.md) | Use Sunshine hosts and Moonlight controllers for Remote | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0302](0302-codex-transcript-question-cards.md) | Render Codex questions at their transcript position | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0303](0303-apple-udp-receive-route-errors.md) | Retry an isolated Apple UDP receive route error | network | [ADR 0002](../0002-network.md) |
| [0304](0304-mobile-remote-native-pixels.md) | Display mobile Remote video at native pixel size | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0305](0305-ios-workspace-navigation-menu.md) | Switch iOS workspaces from a navigation menu | mobile-apps | [ADR 0020](../0020-mobile-apps.md) |
| [0306](0306-physical-lock-screen-remote.md) | Control the physical lock screen from Remote | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0307](0307-claude-scans-read-only-their-own-region.md) | Claude's scans read only their own region of the window | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0308](0308-a-watchdog-that-cannot-cover-leaves-no-quarantine.md) | A watchdog that cannot raise its cover leaves no quarantine | locked-use | [ADR 0004](../0004-locked-use.md) |
| [0309](0309-macos-remote-screencapturekit.md) | Try ScreenCaptureKit on the signed-in physical console | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0310](0310-windows-elevated-release-updates.md) | Install Windows release files with UAC | updates-distribution | [ADR 0021](../0021-updates-and-distribution.md) |
| [0311](0311-remote-continues-after-mac-unlock.md) | Continue an active Remote connection after macOS unlock | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0312](0312-sunshine-display-sample.md) | Check physical display sampling in the macOS Sunshine host | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0313](0313-mobile-remote-display-points.md) | Display one video pixel per mobile layout point | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0314](0314-mobile-remote-keyboard.md) | Type into an authorized Remote desktop from a mobile keyboard | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0315](0315-grouped-settings-and-permission-editors.md) | Group settings and expose permission controls | apple-app | [ADR 0018](../0018-mac-app.md) |
| [0316](0316-post-login-device-identity.md) | Verify the enrolled device identity outside the login session | identity-access | [ADR 0003](../0003-identity-and-access.md) |
| [0317](0317-resume-an-enrolled-windows-network-node.md) | Resume an enrolled Windows network node by full device ID | identity-access | [ADR 0003](../0003-identity-and-access.md) |
| [0318](0318-windows-background-device-owner.md) | Separate the Windows device owner from the interactive console | identity-access | [ADR 0003](../0003-identity-and-access.md) |
| [0319](0319-macos-remote-hardware-keyboard.md) | Type on the focused macOS Remote video surface | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0320](0320-focused-windows-remote-keyboard.md) | Send keyboard input from the focused Windows Remote viewer | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0322](0322-native-cli-provider-identities.md) | Give native CLI sessions provider-specific identities | cli-sessions | [ADR 0008](../0008-native-cli-sessions.md) |
| [0323](0323-cli-session-worktree-trust-and-auto-mode.md) | Open a CLI session in a trusted worktree, with Claude in auto mode | cli-sessions | [ADR 0008](../0008-native-cli-sessions.md) |
| [0324](0324-resident-windows-stream-host.md) | Keep the Windows stream host running and select the physical console | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0325](0325-ordinary-console-stream-worker.md) | Lease the signed-in Windows user's physical desktop | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0326](0326-select-console-by-session.md) | Select the physical console independently of its login account | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0327](0327-native-desktop-release.md) | Build the desktop release from a shared main commit | updates-distribution | [ADR 0021](../0021-updates-and-distribution.md) |
| [0328](0328-l4forwarder-exits-on-signal.md) | Let a supervised l4forwarder exit on a signal | addons | [ADR 0024](../0024-add-ons.md) |
| [0329](0329-cli-child-path.md) | Give a CLI child the user's directories on its PATH | cli-sessions | [ADR 0008](../0008-native-cli-sessions.md) |
| [0330](0330-focused-remote-escape.md) | Forward Escape from the focused Mac Remote viewer | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0331](0331-windows-lockapp-window.md) | Bind locked Windows capture to the foreground LockApp window | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0332](0332-windows-requester-locked-use-auth.md) | Make local confirmation optional for Windows Locked Use requests | locked-use | [ADR 0004](../0004-locked-use.md) |
| [0333](0333-windows-rtsp-time-wait.md) | Verify Windows media socket ownership against live endpoints | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0334](0334-harmony-leveldb-link.md) | Link the in-memory LevelDB backend in application builds | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0335](0335-harmony-device-version-47.md) | Package HarmonyOS device build 47 | release | [RELEASES.md](../../RELEASES.md) |
| [0336](0336-catboss-cli-sessions.md) | Select a local CatBoss model for a native CLI session | cli-sessions | [ADR 0008](../0008-native-cli-sessions.md) |
| [0337](0337-harmony-agent-and-remote.md) | Present the Agent catalog and paired Remote workspace on HarmonyOS | mobile-apps | [ADR 0020](../0020-mobile-apps.md) |
| [0338](0338-harmony-remote-presentation.md) | Divide the HarmonyOS Remote workspace into device selection and a compact viewer | mobile-apps | [ADR 0020](../0020-mobile-apps.md) |
| [0339](0339-harmony-agent-catalog-layout.md) | Give HarmonyOS agent sessions a title-first catalog | mobile-apps | [ADR 0020](../0020-mobile-apps.md) |
| [0340](0340-orca-app-provider.md) | Adapt Orca.app as an App provider over its own runtime interface | orca | [ADR 0011](../0011-orca.md) |
| [0341](0341-provider-registry-and-session-routes.md) | One provider registry, typed session routes, and a provider-neutral agent service | providers | [ADR 0013](../0013-agent-providers.md) |
| [0342](0342-codex-typography-tokens.md) | Codex typography tokens for the Agent-session surfaces | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0343](0343-snapshot-first-accessibility-engine.md) | Snapshot-first Accessibility engine with one port per target process | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0344](0344-version-1-2-0.md) | Release Muster 1.2.0 | release | [RELEASES.md](../../RELEASES.md) |
| [0345](0345-name-a-mouse-only-remote-session.md) | Name a mouse-only Remote session instead of discarding keys silently | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0346](0346-desktop-control-includes-the-keyboard.md) | Desktop control is one permission covering mouse and keyboard | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0347](0347-repeated-failure-log-levels.md) | Report a repeated failure once, not on every retry | diagnostics | [ADR 0022](../0022-diagnostics.md) |
| [0348](0348-shared-download-store.md) | Keep pinned build downloads in a store shared across checkouts | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0349](0349-remote-key-forwarding-and-input-capture.md) | Forward every key and capture input on the macOS Remote viewer | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0350](0350-host-engine-key-transitions.md) | Deliver real key transitions in the Remote host engine | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0351](0351-covered-lease-skips-foreground-admission.md) | A covered Locked Use lease skips foreground window admission | locked-use | [ADR 0004](../0004-locked-use.md) |
| [0352](0352-reasoning-collapsed-by-default.md) | Reasoning starts collapsed in a session | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0353](0353-supervised-macos-install.md) | Require peer confirmation for a remote-only macOS replacement | updates-distribution | [ADR 0021](../0021-updates-and-distribution.md) |
| [0354](0354-bound-claude-cli-titles.md) | Show the bound Claude session's custom title in the CLI catalog | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0355](0355-peer-confirmed-staged-install.md) | Confirm a staged macOS installation from its paired viewer | updates-distribution | [ADR 0021](../0021-updates-and-distribution.md) |
| [0356](0356-bound-sdk-catalog-rows.md) | Present one actionable row for a bound Claude SDK transcript | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0357](0357-windows-workspace-validation.md) | Build the Rust workspace on Windows | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0358](0358-windows-reasoning-disclosure.md) | Honor reasoning disclosure in the Windows transcript | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0359](0359-commit-derived-desktop-version.md) | Derive desktop release numbers from the integration history | updates-distribution | [ADR 0021](../0021-updates-and-distribution.md) |
| [0360](0360-windows-installer-signed-patches.md) | Service the Windows desktop with signed Windows Installer patches | updates-distribution | [ADR 0021](../0021-updates-and-distribution.md) |
| [0361](0361-windows-capture-startup-diagnostics.md) | Record Windows capture startup failures | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0362](0362-fresh-private-capture-launch-connection.md) | Use a fresh connection for the private capture launch | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0363](0363-mac-remote-activation-click.md) | Deliver the macOS viewer's activation click to the remote surface | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0364](0364-windows-presence-request-deadline.md) | Bound interactive Windows presence requests | identity-access | [ADR 0003](../0003-identity-and-access.md) |
| [0365](0365-live-macos-transcript-items.md) | Update live macOS transcript items in place | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0366](0366-session-list-activity-and-client.md) | Show one session activity and the originating client in the catalog | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0367](0367-overlapping-remote-pointer-gestures.md) | Keep Apple Remote video running across overlapping pointer gestures | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0368](0368-apple-release-1-3-5.md) | Publish the paired Apple 1.3.5 release | release | [RELEASES.md](../../RELEASES.md) |
| [0369](0369-native-cli-session-workspace-reads.md) | Resolve native CLI workspace reads through the owning session | cli-sessions | [ADR 0008](../0008-native-cli-sessions.md) |
| [0370](0370-paired-agent-acceptance-harness.md) | Keep paired Agent acceptance cases with the test harness | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0371](0371-tabbed-codex-conversation-composer.md) | Recognize the primary Codex conversation in a tabbed window | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0372](0372-main-release-line.md) | Continue the desktop release sequence on main | updates-distribution | [ADR 0021](../0021-updates-and-distribution.md) |
| [0373](0373-settings-general-about-and-acknowledgements.md) | Put the build, updates and open-source acknowledgements in General settings | apple-app | [ADR 0018](../0018-mac-app.md) |
| [0374](0374-multica-runtime-routing.md) | Choose a runtime route for each Multica provider | multica | [ADR 0014](../0014-multica.md) |
| [0375](0375-turn-usage-for-new-conversations.md) | Show per-turn usage for new conversations | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0376](0376-terminal-source-appearance.md) | Draw terminals with their source application's appearance | terminals | [ADR 0015](../0015-terminals.md) |
| [0377](0377-orca-style-composer-model-and-voice.md) | Name the model in the composer and add voice input | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0378](0378-endpoint-security-file-protection.md) | Protect chosen files with an Endpoint Security system extension | file-protection | [ADR 0023](../0023-file-protection.md) |
| [0379](0379-multica-host-only-launchers.md) | Keep what the Multica host trusts out of the container's reach | multica | [ADR 0014](../0014-multica.md) |
| [0380](0380-pairing-under-load-and-flaky-tests.md) | Make pairing robust to load and fix three flaky tests | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0381](0381-box-large-daemon-futures.md) | Box large daemon futures so tests do not overflow the stack | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0382](0382-chatgpt-desktop-client-label.md) | Name the ChatGPT app "ChatGPT Desktop" in session lists | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0383](0383-only-side-chats-end.md) | Only side chats end; side chats live under their parent | native-sessions | [ADR 0007](../0007-native-desktop-sessions.md) |
| [0384](0384-windows-codex-desktop-diagnosable-and-send-only.md) | Make the Windows Codex desktop adapter diagnosable and offer only what it supports | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0385](0385-tests-and-transport-under-starvation.md) | Synchronize flaky tests on events and forgive local stalls in the transport | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0386](0386-windows-remote-frame-paint.md) | Preserve the Windows remote picture between frames | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0387](0387-windows-remote-host-input-method.md) | Compose with the remote host's input method from Windows | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0388](0388-live-openssh-device-authorization.md) | Check device authorization at OpenSSH login | identity-access | [ADR 0003](../0003-identity-and-access.md) |
| [0389](0389-mobile-devices-sessions-voice-and-keyboard.md) | One device picker, one new-session form, a voice entry and a direct Remote keyboard on mobile | mobile-apps | [ADR 0020](../0020-mobile-apps.md) |
| [0390](0390-daily-price-catalog-refresh.md) | Refresh the turn price catalog daily on desktops | providers | [ADR 0013](../0013-agent-providers.md) |
| [0391](0391-problem-reports-to-a-private-repository.md) | File redacted problem reports as issues in a private repository | diagnostics | [ADR 0022](../0022-diagnostics.md) |
| [0392](0392-mermaid-diagrams-and-raw-text.md) | Render Mermaid diagrams and offer raw message text | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0393](0393-transcript-records-from-two-weeks-of-sessions.md) | Read the transcript records found in two weeks of real sessions | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0394](0394-log-collector-on-v-behind-cloudflare.md) | Run the log collector on origin.example.org behind Cloudflare | diagnostics | [ADR 0022](../0022-diagnostics.md) |
| [0395](0395-file-reports-as-a-github-app.md) | File problem reports as a GitHub App | diagnostics | [ADR 0022](../0022-diagnostics.md) |
| [0396](0396-remote-debug-runner-for-ios.md) | Drive the installed iOS app remotely with an XCUITest runner | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0397](0397-windows-uac-secure-desktop.md) | Show the Windows UAC secure desktop through a SYSTEM surface helper | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0398](0398-windows-codex-desktop-send-calibration.md) | Calibrate the Windows Codex desktop send on a device | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0399](0399-apple-events-permission-checks-off-the-runtime.md) | Ask Apple Events permission off the daemon's runtime | apple-app | [ADR 0018](../0018-mac-app.md) |
| [0400](0400-paired-host-path-validation.md) | Validate paired test directories on the host platform | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0401](0401-promote-pairing-with-one-reader.md) | Keep the existing reader when promoting a pairing connection | network | [ADR 0002](../0002-network.md) |
| [0402](0402-product-version-1-5-0.md) | Set the native product version to 1.5.0 | release | [RELEASES.md](../../RELEASES.md) |
| [0403](0403-product-version-1-6-0-on-main.md) | Release 1.6.0 from main with the 1.5.0 line merged in | release | [RELEASES.md](../../RELEASES.md) |
| [0404](0404-linux-controlled-only-with-tpm.md) | Linux devices are controlled only, with a TPM device key | identity-access | [ADR 0003](../0003-identity-and-access.md) |
| [0405](0405-macos-launchagent-local-install-and-autostart.md) | Create the macOS LaunchAgent locally and start services automatically | apple-app | [ADR 0018](../0018-mac-app.md) |
| [0406](0406-dismiss-the-setup-sheet-before-restarting.md) | Dismiss the setup sheet before restarting the Mac app | apple-app | [ADR 0018](../0018-mac-app.md) |
| [0407](0407-product-version-1-6-1.md) | Release 1.6.1 from main | release | [RELEASES.md](../../RELEASES.md) |
| [0408](0408-windows-remote-stream-settings.md) | Configure the embedded Windows Remote viewer | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0409](0409-working-turn-send-confirmation-sources.md) | Confirm working-turn Codex sends from the composer's controls and encoding | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0410](0410-cli-resume-on-continue.md) | Resume the provider conversation in every later CLI child | cli-sessions | [ADR 0008](../0008-native-cli-sessions.md) |
| [0411](0411-working-turn-elapsed-time-and-tokens.md) | Show a running turn's elapsed time and tokens on its Working block | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0412](0412-display-strings-in-english-and-chinese.md) | Display strings in English and Simplified Chinese | apple-app | [ADR 0018](../0018-mac-app.md) |
| [0413](0413-composer-suggestions-from-every-source.md) | Show the predicted next prompt for every agent source | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0414](0414-align-accessibility-failures-with-orca-computer-use.md) | Align Accessibility failure handling with Orca's computer use | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0415](0415-cli-stream-format-compatibility.md) | Read every frame current Claude Code and Codex CLIs send | cli-sessions | [ADR 0008](../0008-native-cli-sessions.md) |
| [0416](0416-history-and-desktop-format-compatibility.md) | Read every record current Claude Code and Codex stores keep | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0417](0417-hourly-desktop-updates-and-phone-update-reminder.md) | Hourly desktop updates that wait only for work in progress, and a daily phone update reminder | updates-distribution | [ADR 0021](../0021-updates-and-distribution.md) |
| [0418](0418-windows-msi-patch-updates.md) | Update a Windows MSI installation with signed patches from the shared updater | updates-distribution | [ADR 0021](../0021-updates-and-distribution.md) |
| [0419](0419-android-and-harmonyos-packages-on-github-releases.md) | Publish Android and HarmonyOS packages on the GitHub release | updates-distribution | [ADR 0021](../0021-updates-and-distribution.md) |
| [0420](0420-android-16-kb-page-size-compatibility.md) | Android 16 KB page-size compatibility and arm64-only packages | mobile-apps | [ADR 0020](../0020-mobile-apps.md) |
| [0421](0421-desk-displays-and-menu-bar-design.md) | Keyboard-and-mouse sharing, display brightness and a menu bar panel move from Flowbar into Muster | desk | [ADR 0017](../0017-desk-and-displays.md) |
| [0422](0422-portable-desk-input-model-and-geometry.md) | Portable desk input model and geometry | desk | [ADR 0017](../0017-desk-and-displays.md) |
| [0423](0423-desk-input-engine.md) | Desk input engine | desk | [ADR 0017](../0017-desk-and-displays.md) |
| [0424](0424-macos-desk-input-adapter.md) | macOS desk input adapter | desk | [ADR 0017](../0017-desk-and-displays.md) |
| [0425](0425-desk-arrangement-layout-document-and-run-register.md) | Desk arrangement, layout document and run register | desk | [ADR 0017](../0017-desk-and-displays.md) |
| [0426](0426-receiver-owned-desk-grants.md) | Receiver-owned desk grants | desk | [ADR 0017](../0017-desk-and-displays.md) |
| [0427](0427-macos-session-signals.md) | Observe macOS sleep, lock and session signals on their own run-loop thread | desk | [ADR 0017](../0017-desk-and-displays.md) |
| [0428](0428-desk-v1-service-over-peerlink.md) | The `desk.v1` service over PeerLink | desk | [ADR 0017](../0017-desk-and-displays.md) |
| [0429](0429-macos-keyboard-and-mouse-sharing.md) | Keyboard and mouse sharing on macOS: the input adapter, permissions, update deferral and the Flowbar guard | desk | [ADR 0017](../0017-desk-and-displays.md) |
| [0431](0431-desk-clipboard-sharing.md) | Clipboard sharing over `desk.v1` | desk | [ADR 0017](../0017-desk-and-displays.md) |
| [0432](0432-display-brightness-monitors-helper.md) | Control display brightness through the monitors helper | desk | [ADR 0017](../0017-desk-and-displays.md) |
| [0434](0434-display-disconnect-and-reconnect.md) | Disconnect and reconnect displays through the monitors helper | desk | [ADR 0017](../0017-desk-and-displays.md) |
| [0435](0435-menu-bar-summary-and-ambient-session-feed.md) | Project the menu bar summary and an ambient session feed from app-core | desk | [ADR 0017](../0017-desk-and-displays.md) |
| [0436](0436-sharing-and-display-projections.md) | Sharing and display projections in app-core | desk | [ADR 0017](../0017-desk-and-displays.md) |
| [0437](0437-menu-bar-status-item-and-panel.md) | Draw the menu bar status item and panel in Swift | desk | [ADR 0017](../0017-desk-and-displays.md) |
| [0438](0438-shared-macs-and-displays-settings-pages.md) | The Shared Macs and Displays Settings pages in Swift | desk | [ADR 0017](../0017-desk-and-displays.md) |
| [0442](0442-read-claude-desktop-suggestion-before-forking.md) | Read Claude Desktop's own suggestion before forking | native-sessions | [ADR 0007](../0007-native-desktop-sessions.md) |
| [0443](0443-plain-windows-folder-paths.md) | Write Windows folders without the verbatim prefix | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0444](0444-windows-system-updater-trusted-by-the-release-key.md) | Update Windows installations from a SYSTEM updater that trusts the release key | updates-distribution | [ADR 0021](../0021-updates-and-distribution.md) |
| [0445](0445-refuse-with-the-cause-when-a-sessions-app-is-not-running.md) | Refuse with the cause when a session's desktop app is not running | native-sessions | [ADR 0007](../0007-native-desktop-sessions.md) |
| [0446](0446-send-to-a-cli-in-an-orca-terminal-through-orca.md) | Send to a Codex or Claude Code CLI in an Orca terminal through Orca | orca | [ADR 0011](../0011-orca.md) |
| [0447](0447-remove-catdesk-support.md) | Remove CatDesk support | providers | [ADR 0013](../0013-agent-providers.md) |
| [0448](0448-reconnect-a-display-when-none-is-left-active.md) | Reconnect a display when none is left active | desk | [ADR 0017](../0017-desk-and-displays.md) |
| [0449](0449-desk-heartbeat-round-trip-and-first-run-fixes.md) | Desk heartbeat round trip and first-run fixes | desk | [ADR 0017](../0017-desk-and-displays.md) |
| [0450](0450-share-keyboard-and-mouse-by-default.md) | Share keyboard and mouse by default | desk | [ADR 0017](../0017-desk-and-displays.md) |
| [0451](0451-live-display-inventory-and-adjustable-mac-placement.md) | Live display inventory and adjustable Mac placement | desk | [ADR 0017](../0017-desk-and-displays.md) |
| [0452](0452-desk-lanes-bound-to-an-interface.md) | Desk lanes bound to an interface | desk | [ADR 0017](../0017-desk-and-displays.md) |
| [0453](0453-release-1-7-0-beta1.md) | Release 1.7.0-beta1 from main | release | [RELEASES.md](../../RELEASES.md) |
| [0454](0454-voice-preset-labels-and-hints-as-catalog-text.md) | Voice preset labels and hints as catalog text | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0455](0455-one-sharing-switch.md) | One sharing switch for keyboard and mouse, the clipboard and displays | desk | [ADR 0017](../0017-desk-and-displays.md) |
| [0456](0456-multica-supervision-through-one-guest-shell.md) | Supervise the Multica container through one guest shell | multica | [ADR 0014](../0014-multica.md) |
| [0457](0457-mac-releases-are-velopack-packages.md) | Mac packages on the download site and GitHub are Velopack portables | updates-distribution | [ADR 0021](../0021-updates-and-distribution.md) |
| [0458](0458-desktop-update-errors-in-app-log.md) | Desktop update errors are written to app.log | updates-distribution | [ADR 0021](../0021-updates-and-distribution.md) |
| [0459](0459-main-passes-clippy-and-rustfmt-again.md) | Main passes clippy and rustfmt again | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0460](0460-windows-reader-tests-scroll-with-the-scroll-bar.md) | Windows reader tests scroll the plain-text reader with its scroll bar | repo-process | [ADR 0001](../0001-repository-process.md) |
| [0461](0461-phone-actions-on-side-chats-question-pagers-and-access-cards.md) | Phone actions on side chats, question pagers and access cards | mobile-apps | [ADR 0020](../0020-mobile-apps.md) |
| [0462](0462-list-claude-conversations-in-orcas-own-config-folder.md) | List Claude Code conversations in Orca's own config folder | orca | [ADR 0011](../0011-orca.md) |
| [0463](0463-codex-empty-answer-line.md) | Recognize a single empty line in a Codex answer field | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0464](0464-release-1-7-1.md) | Publish Muster 1.7.1 from main | release | [RELEASES.md](../../RELEASES.md) |
| [0465](0465-claude-question-page-readiness.md) | Match Claude's recommendation badge and wait for the question page | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0466](0466-release-1-7-2.md) | Publish 1.7.2 with Windows and Android downloads | release | [RELEASES.md](../../RELEASES.md) |
| [0467](0467-paired-administrators.md) | One mobile and one desktop administrator | identity-access | [ADR 0003](../0003-identity-and-access.md) |
| [0468](0468-app-rpc.md) | Application RPC for Orca and DeepSeek Harness | orca | [ADR 0011](../0011-orca.md) |
| [0469](0469-chatgpt-dots.md) | ChatGPT Dots above the Agent list | native-sessions | [ADR 0007](../0007-native-desktop-sessions.md) |
| [0470](0470-linux-tui.md) | Linux server terminal dashboard | terminals | [ADR 0015](../0015-terminals.md) |
| [0471](0471-reply-only-servers.md) | Reply-only servers on the virtual network | network | [ADR 0002](../0002-network.md) |
| [0472](0472-windows-terminal-workspace.md) | Share Windows Terminal consoles and WSL in the terminal workspace | terminals | [ADR 0015](../0015-terminals.md) |
| [0473](0473-terminal-session-menu.md) | New terminal sessions across devices | terminals | [ADR 0015](../0015-terminals.md) |
| [0474](0474-linux-service-owner.md) | Bind the Linux service to a local account | identity-access | [ADR 0003](../0003-identity-and-access.md) |
| [0475](0475-session-continuity.md) | Continue a session on its owning host | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0476](0476-desktop-writer.md) | Send through the existing desktop thread owner | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0477](0477-claude-desktop-peer.md) | Continue a live Claude Desktop Code session from a paired viewer | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0478](0478-claude-desktop-callbacks.md) | Answer live Claude Desktop permission callbacks from a paired viewer | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0479](0479-claude-without-hook-configuration.md) | Keep Claude desktop continuation independent of hook configuration | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0480](0480-claude-peer-ax-fallback.md) | Fall back to Accessibility before Claude peer submission | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0481](0481-claude-approval-publication.md) | Preserve approval results and bind Claude's one-time menu action | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0482](0482-orca-codex-terminal-receipts.md) | Confirm an Orca Codex submission when the turn signal is missing | orca | [ADR 0011](../0011-orca.md) |
| [0483](0483-orca-codex-receipt-latency.md) | Shorten the wait for busy Orca Codex prompts | orca | [ADR 0011](../0011-orca.md) |
| [0484](0484-terminal-resize-history.md) | Preserve terminal history when shrinking a viewport | terminals | [ADR 0015](../0015-terminals.md) |
| [0485](0485-orca-cli-homes.md) | Keep Orca terminal histories separate from desktop histories | orca | [ADR 0011](../0011-orca.md) |
| [0486](0486-orca-history-preference.md) | Offer separate Orca histories as an opt-in Mac setting | orca | [ADR 0011](../0011-orca.md) |
| [0487](0487-release-1-8-0.md) | Publish 1.8.0 for six platforms | release | [RELEASES.md](../../RELEASES.md) |
| [0488](0488-windows-codex-title-menu.md) | Resolve the Windows Codex title menu before 1.8.0 | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0489](0489-single-dots-home.md) | Show the single ChatGPT Dots home conversation | native-sessions | [ADR 0007](../0007-native-desktop-sessions.md) |
| [0490](0490-release-1-8-1.md) | Release Muster 1.8.1 from the Dots integration | release | [RELEASES.md](../../RELEASES.md) |
| [0491](0491-persistent-desktop-ipc.md) | Keep desktop Code IPC available across launches on Mac and Windows | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0492](0492-orca-session-ownership.md) | Keep Orca terminal sessions on Orca and match split Codex questions | orca | [ADR 0011](../0011-orca.md) |
| [0493](0493-orca-runtime-codex.md) | Discover linked Codex sessions in Orca's runtime home | orca | [ADR 0011](../0011-orca.md) |
| [0494](0494-desktop-send-preparation.md) | Return a durable rejection when desktop send preparation fails | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0495](0495-bundled-app-tools.md) | Recognize the compact macOS desktop Code launch | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0496](0496-desktop-ipc-health.md) | Check desktop IPC on launch and explain native fallback | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0497](0497-sharing-menu-switch.md) | Keep only the sharing switch in the macOS panel | desk | [ADR 0017](../0017-desk-and-displays.md) |
| [0498](0498-device-controls.md) | Device controls and bounded send failure reporting | identity-access | [ADR 0003](../0003-identity-and-access.md) |
| [0499](0499-release-1-8-2.md) | Release Muster 1.8.2 | release | [RELEASES.md](../../RELEASES.md) |
| [0500](0500-apple-session-inspection.md) | Apple session inspection and local usage | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0501](0501-desk-fixes-and-file-access-policy-profile.md) | Desk fixes and the file access policy profile | file-protection | [ADR 0023](../0023-file-protection.md) |
| [0502](0502-orca-control-always-on.md) | Orca control is always on, with an Accessibility fallback | orca | [ADR 0011](../0011-orca.md) |
| [0503](0503-on-device-voice-recognition.md) | Recognize voice input on the device by default | conversation-ui | [ADR 0010](../0010-conversation-view.md) |
| [0504](0504-subagent-states-and-groups.md) | Subagent states and groups | native-sessions | [ADR 0007](../0007-native-desktop-sessions.md) |
| [0505](0505-answers-to-claude-go-through-ax.md) | Answers to a Claude question are typed, not relayed | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0506](0506-claude-environment-menu-without-group-titles.md) | Find a Claude environment without relying on the menu's group titles | native-sessions | [ADR 0007](../0007-native-desktop-sessions.md) |
| [0507](0507-code-review-agent-addon.md) | An event-driven code review agent as an addon | addons | [ADR 0024](../0024-add-ons.md) |
| [0508](0508-review-agent-on-a-personal-machine-via-chat.md) | Run the review agent on a personal machine from a chat | addons | [ADR 0024](../0024-add-ons.md) |
| [0509](0509-peer-sends-need-no-foreground-window.md) | A send through the Claude peer or app-server IPC needs no foreground window | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0510](0510-locked-use-cover-is-black-before-the-screen-wakes.md) | The Locked Use cover is black before the screen wakes | locked-use | [ADR 0004](../0004-locked-use.md) |
| [0511](0511-standing-unlock-under-the-locked-use-cover.md) | A standing unlock under the Locked Use cover | locked-use | [ADR 0004](../0004-locked-use.md) |
| [0512](0512-release-1-9-0.md) | Muster 1.9.0 | release | [RELEASES.md](../../RELEASES.md) |
| [0513](0513-provider-quota-through-provider-clis.md) | Provider quota through the provider CLIs | providers | [ADR 0013](../0013-agent-providers.md) |
| [0514](0514-cheaper-catalog-projection-and-visibility.md) | Cheaper catalog projection and visibility for watching clients | session-catalog | [ADR 0009](../0009-session-catalog.md) |
| [0515](0515-continue-a-codex-thread-while-the-app-is-closed.md) | Continue a Codex thread in Muster's own app-server child while the Codex app is closed | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0516](0516-find-an-orca-terminal-cli-by-its-process.md) | Find the Orca terminal of a CLI that Orca's record does not name by the CLI's process | orca | [ADR 0011](../0011-orca.md) |
| [0517](0517-answer-codex-desktop-approvals-over-ipc.md) | Answer Codex desktop approvals over the app-server IPC | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0518](0518-release-1-9-1.md) | Muster 1.9.1 | release | [RELEASES.md](../../RELEASES.md) |
| [0519](0519-attach-presence-enrollment-only-with-a-proof.md) | Attach the Presence enrollment only to calls with a presence proof | identity-access | [ADR 0003](../0003-identity-and-access.md) |
| [0520](0520-cache-an-app-launchs-signature-check.md) | Reuse a desktop app launch's passed signature check for a minute | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0521](0521-speculative-card-reads-never-unlock.md) | A speculative permission-card read never starts Locked Use | locked-use | [ADR 0004](../0004-locked-use.md) |
| [0522](0522-policy-before-extension-and-team-refusal-rules.md) | Install the file access policy before the extension, and stop listed teams by default | file-protection | [ADR 0023](../0023-file-protection.md) |
| [0523](0523-release-1-9-2.md) | Muster 1.9.2 | release | [RELEASES.md](../../RELEASES.md) |
| [0524](0524-locked-control-and-standing-unlock-start-on.md) | Locked control and the standing unlock start on, a kept standing unlock outlives its requester, and a busy Claude session queues through AX | locked-use | [ADR 0004](../0004-locked-use.md) |
| [0525](0525-file-access-policies-with-block-and-allow-lists.md) | File access policies with block and allow lists, a process tree, and MSanta's policy as the default | file-protection | [ADR 0023](../0023-file-protection.md) |
| [0526](0526-file-protection-logs-off-the-decision-path.md) | File protection logs off the decision path | file-protection | [ADR 0023](../0023-file-protection.md) |
| [0527](0527-start-orca-hidden-when-it-is-not-running.md) | Start Orca hidden when it is not running | orca | [ADR 0011](../0011-orca.md) |
| [0528](0528-one-key-sender-and-a-measured-process-route.md) | One key sender for desktop apps, with a measured process route | ax-control | [ADR 0006](../0006-accessibility-control.md) |
| [0529](0529-windows-viewer-udp-ports.md) | Allocate Windows viewer UDP ports per session | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0530](0530-windows-desktop-workspace.md) | Align the Windows workspace with the Mac desktop | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0531](0531-windows-session-refresh.md) | Keep the Windows conversation stable during streaming | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0532](0532-windows-prompt-bubbles.md) | Group Windows prompt text in rounded bubbles | windows-app | [ADR 0019](../0019-windows-app.md) |
| [0533](0533-remote-viewer-on-the-locked-mac.md) | A Remote viewer types on the Mac lock screen and reconnects after the standing unlock | remote-desktop | [ADR 0016](../0016-remote-desktop.md) |
| [0534](0534-an-ax-agent-addon-with-background-ax-commands.md) | An AX agent addon, driving owner-chosen apps through background `muster ax` commands | addons | [ADR 0024](../0024-add-ons.md) |
| [0535](0535-per-version-reminders-and-the-harmonyos-system-installer.md) | Remind once per version a day, and update HarmonyOS through the system's designated-device installer | updates-distribution | [ADR 0021](../0021-updates-and-distribution.md) |
| [0536](0536-codex-desktop-workers-and-side-chats-that-say-why.md) | Find the Codex desktop worker under the app's helper, and let side chats say why they cannot answer | native-sessions | [ADR 0007](../0007-native-desktop-sessions.md) |
| [0540](0540-end-a-sessions-idle-process.md) | End a session's idle process | cli-sessions | [ADR 0008](../0008-native-cli-sessions.md) |
| [0541](0541-release-1-9-3.md) | Muster 1.9.3 | release | [RELEASES.md](../../RELEASES.md) |
| [0543](0543-accessibility-first-for-desktop-prompts.md) | Accessibility first for desktop prompts, and never open the Codex app | desktop-send | [ADR 0005](../0005-desktop-writers.md) |
| [0544](0544-keep-the-cover-until-the-lock-screen-shows.md) | Keep the Locked Use cover until the lock screen shows | locked-use | [ADR 0004](../0004-locked-use.md) |
| [0545](0545-windows-conversation-paint.md) | Paint the Windows session list and conversation after layout | windows-app | [ADR 0019](../0019-windows-app.md) |
