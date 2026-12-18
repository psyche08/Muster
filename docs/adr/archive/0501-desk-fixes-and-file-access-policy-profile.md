# ADR 0501: Desk fixes and the file access policy profile

- Date: 2026-12-15
- Status: Superseded by [ADR 0023](../0023-file-protection.md) on 2026-12-18 (was: Accepted)
- Domain: file-protection
- Related: [0378](0378-endpoint-security-file-protection.md), [0457](0457-mac-releases-are-velopack-packages.md), [0500](0500-apple-session-inspection.md)

## Context

A user reported five problems with the Mac app on one desk:

- the conversation sometimes went blank while scrolling;
- the menu bar panel drew an orange focus ring around its first row every
  time it opened;
- the browser extension still carried its old name;
- file protection (ADR 0378) was built only on request, with no way to hand
  its rules to the Mac as a managed policy;
- the regenerated Developer ID profiles now allow the system extension.

The blank conversation could not be reproduced on the reporting Mac or in
stress tests that scroll while rows stream in and while the live window
slides. One state can still produce it. A reload replaces every row, and no
row that was on screen survives it. The viewport then keeps an offset past
the end of the shorter transcript, so it shows an empty column.

Endpoint Security clients such as Santa take their file access
authorization policy from a configuration profile. On a Mac without MDM, a
manually installed profile can still deliver managed preferences. It cannot
grant Full Disk Access or approve a system extension: those payloads only
take effect from an MDM server.

## Decision

- **Conversation.**
  - `MacConversationController.settleViewport` clamps the offset to the
    document's end when no anchor survives a change.
  - Tests assert after every step that each placed row is realized, visible,
    hosted and drawn at its frame, and that the offset stays within the
    document. Steps cover wheel flings, scroller jumps, streaming appends
    and a sliding live window.
- **Menu panel.**
  - Rows use `panelFocused`, which turns off the system focus effect.
    Keyboard focus is drawn as the panel's own wash highlight, and only
    after Tab or an arrow key moves it.
  - Opening the panel resets it, so a click-opened panel shows no ring.
- **Browser extension.**
  - The user-facing name is "Muster Extension" everywhere: the manifest,
    settings, the native host's description, the CLI help and the daemon
    error catalog.
  - The extension ID, key, native host name, resource folder and protocol
    are unchanged, so installed copies keep working.
- **File access policy profile.**
  - Shared Rust renders the rule set as a `.mobileconfig`
    (`muster_fileguard::policy_profile`). It holds one
    `com.apple.ManagedClient.preferences` payload that forces domain
    `dev.linsheng.muster.fileguard`, key `FileAccessPolicy`, to the rule
    set's stored JSON. Its identifiers are fixed, so a newer profile replaces
    the older one.
  - The settings page has *Install profile*, beside *Install extension*. It
    writes the draft as a profile and opens it, then opens System Settings ›
    General › Device Management, where the user installs it.
  - The extension reads the key as root at start, every 15 seconds and
    before each status answer. Only a forced value counts.
    `Engine::apply_managed` validates it and runs the same mount and
    process-root checks as an apply.
  - A policy that passes replaces the rules in force, whoever manages them,
    and is stored with a `managed` marker so it survives a restart. While it
    is forced, applies from the app are refused, and the page offers
    *Update profile* instead of *Apply*.
  - Removing the profile removes its rules, and any administrator may then
    set rules again.
  - A refused policy changes nothing. The status reports why
    (`policy_error`).
  - Full Disk Access, installing the extension and allowing it stay manual
    steps, guided by the page.
- **Build.**
  - `install-mac.sh` builds the `MusterMacFileGuard` scheme with
    `MUSTER_FILEGUARD=YES` by default. Its defaults are the profiles
    "Muster Developer ID Presence G2", now carrying
    `com.apple.developer.system-extension.install`, and "Muster File Guard
    Developer ID", for App ID `dev.linsheng.muster.fileguard` with Endpoint
    Security.
  - `check-fileguard.py` refuses a bundle, or a Velopack portable, in any of
    these cases:
    - the extension is missing;
    - a signature does not verify;
    - the extension lacks the Endpoint Security entitlement or its profile;
    - the app lacks the right to install system extensions.
  - `package-macos.sh` runs it before and after `vpk pack`.
    `MUSTER_FILEGUARD=NO` opts out.

## Alternatives

- **Profile payloads for Full Disk Access (PPPC) and system extension
  approval.** Ignored when the profile is installed by hand, so the page
  guides those steps instead.
- **Keeping the rules on profile removal.** A forced policy that outlives
  its profile is no longer managed by anything the user can see.
- **Treating a value written to the domain without a profile as policy.**
  Any process running as the user could then change the rules.
- **Reproducing the blank viewport before changing anything.** Several
  minutes of scrolling on the reporting Mac and the new stress tests did not
  produce it. The clamp only acts when no anchor survives.

## Consequences

- The scroll fix is defensive. If the blank viewport returns, the report
  needs when it happens and whether it recovers by itself.
- Rules forced by a profile can only change through a newer profile.
- Adding the System Extension capability to `dev.linsheng.muster`
  invalidated the previous Developer ID profiles. Releases from now on must
  be signed with the regenerated "Muster Developer ID Presence G2", or the
  system refuses to launch them. Installed copies and the update feed are
  unaffected.
- macOS asks for approval and Full Disk Access once per Mac.

## Verification

- `cargo test -p muster-fileguard -p muster-fileguard-ffi`:
  - profile rendering, escaping and fixed identifiers;
  - forced policy replacing the rules, surviving a restart, refusing
    applies and leaving with the profile;
  - refused-policy reporting and the C ABI.
- `cargo test -p muster-app-core file_guard`: the install-profile action,
  waiting for the forced policy, *Update profile* and the refused-policy
  note.
- `swift test --filter MacConversationTests`: the viewport coverage tests.
- `clang -fsyntax-only` of the extension's `main.m`.
- The Developer ID profiles were created and installed on the build Mac.
- Not yet verified:
  - a signed `MusterMacFileGuard` build;
  - System Settings approval and Full Disk Access on a Mac;
  - a profile installed through Device Management reaching the extension.
