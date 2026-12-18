# ADR 0500: Apple session inspection and local usage

- Date: 2026-12-14
- Status: Superseded by [ADR 0010](../0010-conversation-view.md) on 2026-12-18 (was: Accepted)
- Domain: conversation-ui
- Related: [0086](0086-dsh-session-chrome-and-trace.md), [0390](0390-daily-price-catalog-refresh.md), [0492](0492-orca-session-ownership.md)

## Context

File previews treat images as binary. A transcript image has no larger view.
The trace loses context between timeline selection and the event list.
The composer competes for space with the side conversation action.
Orca names DeepSeek Harness differently from the local provider. The menu
cannot show subscription usage independently of estimated token costs.

## Decision

Use bounded native image previews, zoom, selectable text and line navigation.
Keep side chat creation and confirmed ending adjacent to the conversation tab.
Link trace focus, filtering and inspection without manufacturing timing.
Use Orca identities and RPC for Orca sessions, including DSH. Keep standalone
provider ownership separate. Project only local remaining percentages and
reset times from provider observations through Rust. Ignore expired values.
Preserve recorded cost, offline estimates and the daily daemon refresh when
integrating CC Switch model rates.

## Alternatives

Matching a terminal by its title risks sending to another session.
Token estimates cannot establish subscription limits. Fetching remote files
a second time would bypass the active preview's size and authorization scope.

## Consequences

Quality is bounded by the available attachment bytes. A provider with no
current usage observation has no trustworthy remaining percentage to show.
A pricing refresh does not change provider receipts.

## Verification

Test provider bindings, quota windows, catalog conversion, trace navigation
and native previews. Check the Apple builds, paired harness, release signing,
installation and live usage independently.

## Integration details

This decision extends ADR 0086 and supersedes the price source in ADR 0390.
Every desktop using the daily refresh reads the six-string base rate table
from the [CC Switch catalog](https://github.com/farion1231/cc-switch/blob/main/src-tauri/src/database/schema.rs).
The daemon treats it as bounded data, validates the entire table and stores a
digest-based revision. A new upstream layout requires updating the parser.
Malformed downloads leave the previous rates intact. The displayed date is
the date of the imported snapshot. Context tiers and speed factors still
come from Muster.

The menu reads recent Codex token-count events on this Mac and an optional
[Claude Code status line](https://code.claude.com/docs/en/statusline) projection.
To integrate an existing status line, put the [filter](../../../scripts/claude-statusline.py)
in the user's Claude configuration folder and pipe its output into the original
status command, for example `python3 ~/.claude/claude-statusline.py | my-status-line`.
The filter forwards stdin unchanged. It writes only the two numeric usage
windows to a private file beside the script under the default Claude home.
No account tokens are needed. Remove the pipe and the quota file to disconnect.

For Orca, the optional field in the new session form selects an installed
agent ID. The list offers suggestions. Arbitrary valid IDs still need exact
workspace preflight. A separate signed request field and host capability
prevent an older host from silently choosing its default. The ledger
distinguishes different agent choices. DSH terminals need the exact local
provider link and a live, unambiguous pane. A competing standalone plugin
cannot take the terminal's place.

The next first-parent integration after f5ebc1f1 is 1.8.3 (Apple build 253).
Keep the existing Windows, Linux, Android and HarmonyOS downloads on 1.8.1.
Publish the signed Mac updater with the portable and registered-device iOS
OTA. Verify live bytes, receipts and peer identities separately.

## Source verification

The 157 Orca tests include DSH ownership, terminal delivery and explicit
agent selection. The public CC Switch table passed the live import. Sixty
Apple menu, trace and preview tests passed. A separate Mac conversation run
had 29 assertions fail across five scroll tests. Repeating that suite on
the 1.8.2 source produced the same five failures and assertion counts.

## Release evidence

[GitHub v1.8.3](https://github.com/psyche08/Muster/releases/tag/v1.8.3)
points to `f9718fde528f13a0d46c006d9ed3890cf095e6f0` (Apple build 253).
Both GitHub asset hashes matched the release files. The public download
site served 22 files with matching hashes and cache controls, including
the retained 1.8.1 packages for Windows, Linux, Android and HarmonyOS.

- The Developer ID build passed entitlement, ancestry, notarization,
  stapling and Gatekeeper checks. The public feed signature verified.
  The reconstructed full update matched the portable's CDHash.
- The iOS OTA preserved all five registered devices. The IPA passed
  signature and executable checks and the archive's dSYM UUID matched.
  Superseded package URLs returned 410 and the old installation links
  resolved to the current manifest. No TestFlight submission or physical
  phone installation was performed.
- Four paired Macs installed the notarized portable, retained their
  identities and passed launch job, application, daemon and peer RPC
  verification. This run did not exercise the unattended update timer.
- The installed Mac viewer created a fresh Codex CLI session on another
  Mac. One marker produced a single user turn, the exact assistant reply
  and a delivery receipt. The file bytes, commit and diff matched. A
  separate read of the same session retained the reply and workspace.
- The installed Orca RPC read probe passed, with no local chats on the
  viewer. The test Macs were locked. Live Orca agent creation and DSH
  delivery remain unverified. No owner settings were changed.
- All four daemons independently cached the same CC Switch revision
  with 249 entries after startup. The next daily interval has not elapsed.
  Three Macs had usable weekly Codex quota observations. The optional
  Claude status line adapter was tested with synthetic input only.

The builds succeeded with deployment target and concurrency diagnostics.
An iOS SwiftCompile diagnostic reported exit code zero. Minimum supported
OS versions and interactive UI behavior still need device testing.
