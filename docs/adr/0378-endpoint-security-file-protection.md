# ADR 0378: Protect chosen files with an Endpoint Security system extension

- Date: 2026-12-03
- Status: Proposed
- Related: [runtime §3.3](../architecture/runtime.md#33-process-model), [MODULES.md](../MODULES.md), ADR 0121 (project.yml is the source of truth), ADR 0140 (cargo target directory)

## Context

The owner wants a Mac to refuse changes to a few chosen files and folders,
such as a configuration directory or a document store, even when the program
making the change runs as the same user or as root. File permissions, ACLs and
the user immutable flag do not stop the owner's own processes, and root can
clear every one of them. FSEvents and kqueue only report a change after it
happened. On current macOS the supported way to answer a file operation before
it happens is an Endpoint Security (ES) client with AUTH subscriptions, which
Apple ships only as a System Extension signed with the restricted
`com.apple.developer.endpoint-security.client` entitlement.

The design follows Santa's file access authorization (Apache-2.0): an ES
system extension that evaluates path rules with process exceptions, mutes
itself, and fails open on deadlines. No Santa source is copied.

## Decision

Add file protection as an optional macOS feature with Shared Rust owning
every rule and decision.

1. `muster-fileguard` (foundation layer, no I/O): the versioned rule set
   (`muster.fileguard.rules`, version 1), validation, the pure `evaluate`
   function and the status format. A rule names an absolute path, a scope
   (subtree or exact), the operations it watches (open for read or write,
   truncate, create, delete, rename, hard link, clone/copyfile, exchangedata,
   extended attributes, ACL, mode, owner, flags), a mode (block or audit
   only), process exceptions (team ID, signing ID with team or `platform`,
   executable path, cdhash) and whether Apple platform binaries are exempt.
   Validation refuses relative or unnormalized paths, `/`, system trees
   (`/System`, `/usr` except `/usr/local`, `/bin`, `/sbin`, `/dev`, ...),
   subtree rules over busy trees (`/private/var`, `/private/tmp`,
   `/Library/Caches`, ...), and blocking an entire home directory, so a rule
   cannot make the Mac unbootable. At most 128 rules of 32 exceptions each.
   `evaluate` takes borrowed bytes, compares path components ASCII
   case-insensitively, applies the strictest objection (deny before audit
   before allow), lets only validly signed, non-debugged processes use
   signature exceptions, and allows caching only when no rule watched the
   event.
2. `muster-fileguard-ffi`: a static library with a small C ABI
   (`include/muster_fileguard.h`, layout pinned by a Rust test). It stores the
   rule set atomically (temporary file 0600, fsync, rename, directory fsync)
   in the extension's root-owned directory
   `/Library/Application Support/dev.linsheng.muster.fileguard` (0700), keeps
   a built-in block rule over that directory, records the last 64 deny or
   audit events and the counters, derives the kernel watch list, and fails
   open (allow, uncached) if anything panics.
3. `src/native/apple/MusterFileGuard` (Objective-C, the XcodeGen target
   `MusterFileGuard`, bundle `dev.linsheng.muster.fileguard`): the ES client.
   It mutes its own process, inverts target-path muting so the kernel delivers
   only events under watched paths (protected prefixes, and renames of their
   ancestors), subscribes to sixteen AUTH events, translates each message into
   the C ABI without allocating, and answers with `es_respond_flags_result`
   (open) or `es_respond_auth_result`. A message with less than one second
   left before its deadline is allowed and counted. When rules change it
   selects new watch paths before releasing old ones and clears the ES cache.
   `es_new_client` failing with NOT_PERMITTED (Full Disk Access missing) is
   reported and retried every five seconds. Its XPC service
   (`NSEndpointSecurityMachServiceName`,
   `$(TeamIdentifierPrefix)dev.linsheng.muster.fileguard.xpc`) accepts only
   `dev.linsheng.muster` signed by the extension's own team
   (`setCodeSigningRequirement`); an unsigned extension accepts nobody.
4. Protocol: `Intent.file_guard`, `Effect.file_guard` and
   `ViewModel.file_guard`, all field 320, with the messages
   `FileGuardAction`, `FileGuardEffect`, `FileGuardFacts`, `FileGuardView`,
   `FileGuardRuleView`, `FileGuardOperationView` and `FileGuardEventView`.
5. `muster-app-core::update::file_guard`: the settings state machine. It
   projects the install state (checking, unavailable, not installed, awaiting
   approval, needs Full Disk Access, active, reboot required, uninstalling,
   error), owns the draft rule set and editor, validates each edited rule
   against the whole set with `muster-fileguard`, resolves `~` and existing
   path prefixes to their real paths, and sends only a canonical, validated
   rule set to APPLY. It polls status every five seconds, at most 60 times,
   while it waits for the user in System Settings. Only desktop macOS shows
   it; the embedded build and phones get no view.
6. Swift (`Sources/MusterUI/FileGuardAdapter.swift`): an OS adapter only. It
   submits `OSSystemExtensionRequest` activation, deactivation and properties
   requests (replacing an installed extension of another version), reports
   approval and reboot outcomes, and relays status and rules over XPC,
   requiring the extension's identifier and the app's team. It reports facts;
   it never decides what they mean and never judges a rule.
   `FileProtectionSettings.swift` renders Settings › 文件保护
   (`lock.doc.fill`); `SettingsView` gains one category and one detail case.
7. Build gating: `MUSTER_FILEGUARD` (default `NO`). With `NO` nothing changes:
   MusterMac signs with `Apps/macOS/Muster.entitlements`, its build drops any
   stale embedded extension, and the settings page says the build carries no
   extension. With `MUSTER_FILEGUARD=YES` and the scheme `MusterMacFileGuard`
   the extension builds first, is copied to
   `Contents/Library/SystemExtensions`, and the app signs with
   `Apps/macOS/MusterFileGuardHost.entitlements` (the same keys plus
   `com.apple.developer.system-extension.install`). Because XcodeGen's
   `entitlements:` key pins `CODE_SIGN_ENTITLEMENTS` to one file, MusterMac's
   two entitlements files are now checked in rather than generated; their
   shared keys must stay in step. `scripts/build-ffi.sh` also builds
   `libmuster_fileguard_ffi.a` for `aarch64-apple-darwin`; the extension is
   arm64 only, like the app's Rust core.

### Threat model and limits

- In scope: a process of the owner, or root, that is not exempt changes,
  deletes, renames, truncates, links, clones or retags a protected path, or
  renames one of its ancestors away.
- Out of scope, as elsewhere in Muster: an attacker who controls Muster.app's
  identity or the owner's session can change the rules through the app
  (Settings, or driving the app with Accessibility once granted). Rule
  changes are authorized by the app's code signature, not by a fresh Touch ID
  presence; requiring presence for removals is future work.
- Root can unload the extension through System Settings with an
  administrator's approval, boot into Recovery, or turn SIP off. ES cannot
  stop that; the rules file itself is protected while the extension runs.
- Hard links created before a rule existed reach the same file from an
  unwatched path; creating new hard links to a protected file is denied.
- Paths are matched on what the kernel reports. A path the kernel truncated
  is treated as inside a subtree rule only when its prefix already is, and
  never as an exact match. Matching is ASCII case-insensitive; other Unicode
  case variants are compared byte for byte.
- Fail open: deadlines, engine errors, a broken rules file (which loads as an
  empty set and is reported) and a stopped client allow every operation. A
  file protection feature that can hang the Mac is worse than one that can
  be bypassed in these rare cases; the counters and the status make each
  occurrence visible.

## Alternatives

- FSEvents / kqueue / `DispatchSource` file monitors: report after the change;
  they can restore a copy but cannot refuse the operation.
- App Sandbox or TCC: confine Muster, not other programs.
- POSIX permissions, ACLs, `chflags uchg`/`schg`: the owner or root can
  remove them, and `schg` needs single-user mode to undo, which is unusable
  for a configuration directory.
- A kernel extension or MACF policy: deprecated and unavailable without
  reduced security.
- Shipping Santa itself: a separate product with its own configuration and
  sync model; Muster needs a few path rules edited from its own settings.
- Notify-only ES subscriptions: report without blocking.
- Making the extension a dependency of MusterMac: every build would then
  need the restricted entitlement and a profile carrying it.

## Consequences

- Shared Rust owns rule validity, storage format, decisions, caching and the
  settings state machine; the extension and the Swift adapter stay thin.
- Builds without `MUSTER_FILEGUARD=YES` are unchanged in behavior and
  signature; the settings category appears and explains that the build
  carries no extension.
- `scripts/check-public-content.py` accepts `/Users/Shared`, the macOS shared
  folder that the rule validation names, as a non-personal path.
- Manual prerequisites, none of which this change performs:
  1. Apple must grant the team the Endpoint Security entitlement; the team
     then needs Developer ID (or development) provisioning profiles for
     `dev.linsheng.muster.fileguard` with
     `com.apple.developer.endpoint-security.client` and for
     `dev.linsheng.muster` with `com.apple.developer.system-extension.install`,
     named in `MUSTER_FILEGUARD_PROFILE` and `MUSTER_MAC_PROFILE`.
  2. The app must run from `/Applications` (or with
     `systemextensionsctl developer on` for development builds).
  3. The owner approves the extension in System Settings › General ›
     Login Items & Extensions (macOS 15 and later; Privacy & Security
     before) and grants it Full Disk Access.
  4. Deactivation may need an administrator's approval or a restart.

## Verification

- Source and unit tests: `muster-fileguard` (rule validation, operation
  mapping, matching, exemptions, caching, watch list, status format),
  `muster-fileguard-ffi` (store round trip, atomic apply, broken file fails
  open, event ring, the C layout), and `muster-app-core` `file_guard`
  (install states, editor validation, apply, polling).
- Builds: `cargo clippy` for the touched crates, `swift build --product
  MusterDev`, the MusterUI package for the iOS Simulator, an unsigned
  `xcodebuild -target MusterFileGuard` (`CODE_SIGNING_ALLOWED=NO`), the
  header compiled by clang, `xcodebuild -showBuildSettings` confirming which
  entitlements file each `MUSTER_FILEGUARD` value selects, and the embed
  script run by hand in both modes.
- Not verified: signing with the ES entitlement and profiles, notarization,
  activation and approval, Full Disk Access, the live ES client's verdicts
  and deadlines, XPC between the signed app and extension, the target-path
  mute semantics for multi-path events on a real kernel, and the full
  MusterMac and MusterMacFileGuard builds. These need the entitlement grant
  and a test Mac; record the evidence here when they run.
