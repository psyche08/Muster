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
   any rule whose kernel watch (item 3) would take in a whole busy tree
   (`/private/var`, `/private/tmp`, `/Library/Caches`, ...), whatever its
   scope, blocking an entire home directory, and blocking anything under
   `/Volumes` (see the threat model), so a rule cannot make the Mac
   unbootable. At most 128 rules of 32 exceptions each.
   `evaluate` takes borrowed bytes, compares path components ASCII
   case-insensitively and applies the strictest objection (deny before
   audit before allow). An open counts as a write and a truncation when
   `fflag` carries `O_TRUNC`, which the kernel honors without FWRITE and
   without an AUTH_TRUNCATE. A setattrlist counts as the operations its
   common attributes change (ACL and Finder information included, because
   the kernel raises no AUTH_SETACL or AUTH_SETEXTATTR for them); times
   count as nothing, and an empty list or unknown bits as everything. A
   rename or hard link that gives a covered file a name the same rule does
   not cover, or that the kernel would not report for it, counts as every
   operation the rule protects, as does moving or removing a directory
   above the rule's path; cloning or copying such a directory counts as
   reading and cloning the path. Signature exceptions (team, signing ID,
   cdhash, platform) apply only to validly signed, non-debugged processes,
   and outside Apple's platform only to processes the kernel holds to their
   signature (`CS_HARD` or `CS_KILL`) with library validation (hardened
   runtime, `CS_REQUIRE_LV` or `CS_FORCED_LV`); anything else can be
   excepted only by path. Caching is allowed only when no rule watched the
   event; a rule watching any of read, write or truncate sees every open of
   its files.
   Who may change the rules is decided here too (`Caller`): root, or the
   account that manages the rules, which is the first administrator to
   apply a non-empty set; applying an empty set gives them up. Only such an
   account receives the event records.
2. `muster-fileguard-ffi`: a static library with a small C ABI
   (`include/muster_fileguard.h`, layout pinned by a Rust test). It stores the
   rule set atomically (temporary file 0600, fsync, rename, directory fsync)
   in the extension's root-owned directory
   `/Library/Application Support/dev.linsheng.muster.fileguard` (0700) with
   the managing account's uid next to it (`owner.json`, written before the
   rules when an account takes them over and after them when it gives them
   up, so a failure in between never leaves rules nobody manages), keeps a
   built-in block rule over that directory, records the last 64 deny or
   audit events and the counters, derives the kernel watch list, and fails
   open (allow, uncached) if anything panics. `muster_fileguard_apply` and
   `muster_fileguard_status` take the caller (`MfgCaller`: uid, admin);
   status says whether that caller may edit and omits the records otherwise.
3. `src/native/apple/MusterFileGuard` (Objective-C, the XcodeGen target
   `MusterFileGuard`, bundle `dev.linsheng.muster.fileguard`): the ES client.
   It mutes its own process, inverts target-path muting so the kernel
   delivers only events under watched paths, subscribes to sixteen AUTH
   events, translates each message into the C ABI without allocating, and
   answers with `es_respond_flags_result` (open) or `es_respond_auth_result`.
   The kernel compares watched paths byte for byte while `evaluate` folds
   ASCII case, so a rule is watched as prefixes made of its directory and
   every ASCII case spelling of its name's first three characters (at most
   eight); everything below the path, in any case, starts with one of them,
   and siblings sharing those characters are delivered and allowed. The
   directories above a rule are watched as literals for rename, unlink,
   clone and copyfile only. A setattrlist passes its common attributes
   (all bits when it also names other attribute groups). A message with
   less than one second left before its deadline is allowed and counted.
   When rules change it selects new watch paths before releasing old ones,
   stops caching answers, and clears the ES cache; `es_clear_cache` is rate
   limited, so a refused clear is retried with backoff (250 ms doubling to
   5 s) until it succeeds, and the status reports it as pending meanwhile.
   A generation counter keeps an answer decided under the old rules from
   being cached after the change. `es_new_client` clears the cache itself,
   so a new client does not. `es_new_client` failing with NOT_PERMITTED
   (Full Disk Access missing) is reported and retried every five seconds.
   Its XPC service (`NSEndpointSecurityMachServiceName`,
   `$(TeamIdentifierPrefix)dev.linsheng.muster.fileguard.xpc`) accepts only
   `dev.linsheng.muster` signed by the extension's own team
   (`setCodeSigningRequirement`); an unsigned extension accepts nobody. For
   each message it passes Rust the peer's effective uid and whether that
   account is in the `admin` group (`mbr_check_membership`).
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
   rule set to APPLY. It refuses a rule whose directory does not exist yet
   (only the last component may be missing, so the on-disk case of every
   directory above is known) and a block rule whose path is not on the
   startup disk (the volume of `/` or `/System/Volumes/Data`). Editing
   follows the extension's answer for the asking account; the page says
   who manages the rules, and when a cache clear is pending. A build
   without the extension still shows an extension another build installed,
   with its rules, and can change or clear them, but cannot update or
   uninstall it. It polls status every five seconds, at most 60 times,
   while it waits for the user in System Settings. Only desktop macOS shows
   it; the embedded build and phones get no view.
6. Swift (`Sources/MusterUI/FileGuardAdapter.swift`): an OS adapter only. It
   submits `OSSystemExtensionRequest` activation, deactivation and properties
   requests (replacing an installed extension of another version), reports
   approval and reboot outcomes, and relays status and rules over XPC,
   requiring the extension's identifier and the app's team. Without an
   embedded extension it skips the System Extensions requests but still
   asks the service, named from the app's own team. It reports facts; it
   never decides what they mean and never judges a rule.
   `FileProtectionSettings.swift` renders Settings › 文件保护
   (`lock.doc.fill`); `SettingsView` gains one category and one detail case.
7. Build gating: `MUSTER_FILEGUARD` (default `NO`). With `NO` nothing changes:
   MusterMac signs with `Apps/macOS/Muster.entitlements`, its build drops any
   stale embedded extension, and the settings page says the build carries no
   extension. With `MUSTER_FILEGUARD=YES` and the scheme `MusterMacFileGuard`
   the extension builds first (the scheme's Run and Profile start
   Muster.app, which installs it), is copied to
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
  deletes, renames, truncates (including `open` with `O_TRUNC`), links,
  clones or retags a protected path; gives it a second name outside the
  rule by a hard link or a rename; or moves, removes or clones one of the
  directories above it.
- In scope: another local account. The rules bind every account, and any
  account can start Muster.app, whose signature the extension checks. The
  extension therefore also authorizes the account: only root or the
  account that manages the rules (the first administrator to apply them)
  may change them, and only that account sees the event records, which
  name its files and programs. Other accounts see the rules and counters.
- Out of scope, as elsewhere in Muster: an attacker who controls Muster.app's
  identity or the managing account's session can change the rules through
  the app (Settings, or driving the app with Accessibility once granted).
  Rule changes are authorized by the app's code signature and the account,
  not by a fresh Touch ID presence; requiring presence for removals is
  future work.
- Root can unload the extension through System Settings with an
  administrator's approval, boot into Recovery, or turn SIP off. ES cannot
  stop that; the rules file itself is protected while the extension runs.
- Signature exceptions trust the identity the kernel reports. A process
  without hardened runtime or library validation can be made to load
  another team's library (`DYLD_INSERT_LIBRARIES`) and keep its own team
  ID, signing ID and cdhash, so such processes never match those
  exceptions; a path exception still names them and is correspondingly
  weaker.
- Hard links created before a rule existed reach the same file from an
  unwatched path; creating a new hard link from a protected file to a name
  outside its rule is denied by any rule that covers it.
- Rules match paths, not volumes. A volume other than the startup disk can
  be unmounted (ES has no AUTH_UNMOUNT) and mounted at another path, erased,
  or have its raw device or disk image written, and its files are then
  under paths no rule names. Block rules under `/Volumes` or on any other
  volume than the startup disk are refused; audit rules there record only
  while the volume stays where it was. Denying such mounts would need a
  second ES client without path muting (AUTH_MOUNT, AUTH_REMOUNT) and
  volume identities in the rules; that is future work.
- Paths are matched on what the kernel reports. A path the kernel truncated
  is treated as inside a subtree rule only when its prefix already is, and
  never as an exact match. `evaluate` is ASCII case-insensitive; other
  Unicode case variants are compared byte for byte. The kernel's watch list
  is byte for byte: it covers every ASCII case of a rule's own name, while
  the directories above a rule must exist when the rule is saved (the
  editor checks), and a block rule then keeps them from being renamed or
  removed. A directory above a rule that is removed while the extension is
  not running, or above an audit rule, which only records the removal, and
  made again in another case is not watched until the rule is saved again.
- Kernel cache: after a rule change, answers the kernel cached under the
  old rules stay valid until `es_clear_cache` succeeds; the extension
  retries until it does, caches nothing new meanwhile, and the settings
  page says so.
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

- Shared Rust owns rule validity, storage format, who may change the
  rules, decisions, caching and the settings state machine; the extension
  and the Swift adapter stay thin.
- Any rule keeps non-exempt processes from renaming the directories above
  its path, removing them while empty, and moving or hard-linking a covered
  file out of it; a rule that protects reading or cloning also refuses
  clones and copies of those directories. Siblings whose names share the
  first three characters of a rule's name reach the extension too; they
  are allowed and, for opens, cached.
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

- Source and unit tests: `muster-fileguard` (rule validation including
  watch prefixes over busy trees and block rules under `/Volumes`,
  operation mapping including `O_TRUNC` opens and setattrlist attributes,
  matching, rename and hard-link escapes, moving, removing and cloning
  directories above a rule, exemptions including the hardened-runtime
  requirement, caching, the case-spelled watch list, who may manage the
  rules, status format), `muster-fileguard-ffi` (store round trip, atomic
  apply, the managing account and its record, records hidden from other
  accounts, broken files, event ring, the C layout), and `muster-app-core`
  `file_guard` (install states, editor validation including missing
  folders and other volumes, rules managed by another account, a pending
  cache clear, an extension left by another build, apply, polling).
- Builds: `cargo clippy` for the touched crates, `swift build --product
  MusterDev`, the MusterUI package for the iOS Simulator, an unsigned
  `xcodebuild -target MusterFileGuard` (`CODE_SIGNING_ALLOWED=NO`), the
  header compiled by clang, `xcodebuild -showBuildSettings` confirming which
  entitlements file each `MUSTER_FILEGUARD` value selects, and the embed
  script run by hand in both modes.
- Not verified: signing with the ES entitlement and profiles, notarization,
  activation and approval, Full Disk Access, the live ES client's verdicts
  and deadlines, XPC between the signed app and extension (including the
  peer's uid and admin membership), the target-path mute semantics for
  multi-path events and for literal ancestors on a real kernel,
  `es_clear_cache` throttling and its retry, and the full MusterMac and
  MusterMacFileGuard builds. These need the entitlement grant and a test
  Mac; record the evidence here when they run.
