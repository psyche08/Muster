# File Protection

Decisions: [ADR 0023](adr/0023-file-protection.md).

File protection lets the owner of a Mac keep chosen files and folders from
chosen programs. An Endpoint Security (ES) system extension answers file
operations before they happen, so a refused program gets `EPERM` even when
it runs as the owner or as root. It is macOS only, optional, and fails open.

## Components

| Component | Where | Role |
|---|---|---|
| Rule engine | `src/muster/crates/muster-fileguard` | Rules, validation, storage format, watch list, process tree, decisions, profiles, MSanta import. No I/O. |
| C ABI | `src/muster/crates/muster-fileguard-ffi`, header `include/muster_fileguard.h` | Storage in the extension's directory, apply checks, forced policies, records and counters, fail open on panic. |
| System extension | `src/native/apple/MusterFileGuard` (`main.m`, `Info.plist`, entitlements) | The ES client: subscribes, mutes, translates messages, answers, serves XPC. Bundle `dev.linsheng.muster.fileguard`. |
| Settings state | `src/muster/crates/muster-app-core/src/update/file_guard.rs` | Install state, draft policies, editor, import, profiles, polling. |
| Swift shell | `src/native/apple/MusterApp/Sources/MusterUI/FileGuardAdapter.swift`, `FileProtectionSettings.swift` | System Extension requests, XPC relay, the Settings page. |
| Standalone GPUI editor | `src/native/gpui/src/live/protection.rs`, `protection/` | Draft fields and file pickers. The macOS portable uses AppCore's document mode. |
| Packaging check | `src/muster/deploy/desktop/check-fileguard.py` | Refuses a bundle or portable whose extension is missing or mis-signed. |

The protocol carries the page through `Intent.file_guard`,
`Effect.file_guard` and `ViewModel.file_guard` (`FileGuardAction`,
`FileGuardFacts`, `FileGuardView` and their rule, path, identity, operation
and event views).

## Where state lives

- **Rules in force**: `/Library/Application Support/dev.linsheng.muster.fileguard`
  (root, 0700). The rule set (`muster.fileguard.rules`, version 2),
  `owner.json` (the managing account's uid and GeneratedUID), `managed`
  (present while a profile forces the rules; it holds the policy file's
  path, if any) and `faa-policy.plist`, the policy file. A built-in block
  rule protects the directory while the extension runs.
- **Forced policy**: the managed preference domain
  `dev.linsheng.muster.fileguard`, set by the policy profile
  (`dev.linsheng.muster.fileguard.policy`). Key `FileAccessPolicyPlist`
  names the policy file, the extension's own `faa-policy.plist`, which an
  apply writes, or another root-owned file it only reads. Key
  `FileAccessPolicy`, from a profile of an earlier build, carries the rule
  set itself.
- **Records and counters**: in the extension's memory. The last 64 deny or
  audit records, the `denied` and `audited` counters, the client state, a
  pending cache clear, the last process-roots notice and the dropped rules.
- **Draft**: in the app's settings state until *Apply* or *Install profile*.

## Rules

A rule protects one path (exact, or a subtree) for a set of operations:
open for read or write, truncate, create, delete, rename, hard link,
clone and copyfile, exchangedata, extended attributes, ACL, mode, owner and
flags. It blocks or only audits. Each rule has:

- a **block list** (highest priority), matched by what a process claims;
- an **allow list**, matched by signing identity or executable path;
- **others**: block or allow every process no entry decides;
- whether Apple platform binaries are allowed;
- an optional **policy** name. Rules that share a name and settings are one
  policy with several paths; the page edits them together.

List entries are `team:<TEAMID>`, `signing:<TEAMID>:<id>`,
`signing:platform:<id>`, `path:<executable>` or `cdhash:<hash>`. A `tree:`
prefix makes the entry match any ancestor of the accessing process, not only
the accessor. From the accessor upward, the closest named process decides;
the block list wins at the same depth.

Signature entries require valid, signed code that is not being debugged.
Non-platform programs also need hardened runtime without `get-task-allow`
or an invalid-page allowance. A program that disables library validation
can still match for its own access, including code it loads as plug-ins.
For a non-platform ancestor to grant access by signature through `tree:`,
library validation must be in force.

A new rule protects every operation, reading included. A block rule that
protects reading also protects creating, renaming and hard-linking. A
disabled rule, or an allow-others rule with an empty block list, is inert:
it is kept but not watched.

Validation refuses system trees, busy trees (`/private/var`, `/private/tmp`,
`/private/var/folders`, caches, a home's `Library`, root's home), paths
directly under `/Users`, and block rules under `/Volumes` or on another
volume. The page also refuses a rule whose directories do not exist yet and
a dangling symbolic link.

## Flows

### Install

1. The page shows the default policy as a draft: the rule set this build
   of Muster carries. The site's builds carry the owner's policy; GitHub's
   carry none, and the page starts empty.
2. *Install profile* writes the draft as a `.mobileconfig` and opens it, then
   opens System Settings › General › Device Management. The owner installs
   it, so the policy is forced before the extension first runs.
3. *Install extension* submits the activation request. macOS asks for
   approval, then shows an access dialog. Choose *Bypass System Protections*;
   *Cancel* or *Choose Folders* leaves the extension without its ES
   permission, and the page shows *Needs Full Disk Access*.
4. The extension reads the forced policy before it creates its ES client,
   then every 15 seconds and before each status answer.

While it waits for the owner in System Settings, the page polls status every
five seconds, at most 60 times.

### Change rules

- Without a profile, *Apply* sends the validated set to the running
  extension. Root, or the managing account (the first administrator to apply
  a non-empty set), may apply; applying an empty set gives the rules up.
- With a profile, applies are refused and the page offers *Update profile*.
  Removing the profile removes its rules.
- An apply that adds a block rule is refused when a nullfs mount already
  shows its files elsewhere (usually a translocated app: quit it), or when a
  running process has its root directory there, or when the scan of process
  roots does not finish within two seconds (disconnect the unresponsive
  network volume or restart the extension).

### Decide

1. The kernel delivers an AUTH event under a watched path.
2. `main.m` fills a borrowed event and calls the C ABI.
3. `Compiled::evaluate` returns allow or deny, and whether the kernel may
   cache it.
4. The extension answers, then logs a denial from its log queue. The record
   goes to the `fileguard-records` thread; the counter counts at once.

### Process tree

When a rule in force has a `tree:` entry, the extension starts a second ES
client for fork, exec and exit, and backfills running processes from the
process table. A process whose ancestry is unknown is stopped by such a
rule.

### Import

*Import from MSanta on this Mac* and *Import Policy File…* read an MSanta
consumer policy (schema versions 1 to 4,
`~/Library/Application Support/MSanta/consumer-policy.json` on this Mac) or a
Muster rule set. Entries Muster cannot express, and paths missing or not
allowed here, are named on the page. The result is a draft.

### Export

*Export Policy* saves the rules the page shows, with their descriptions, to
`~/Downloads/Muster File Protection Policy.json` and shows it in Finder. A
site build carries such a file as its default policy (see Build).

### Standalone GPUI editor on macOS

1. Open **Settings → File protection**. Start a policy or import a
   Muster or MSanta file. Confirm the import before replacing policies
   with matching names. A selected file must be nonempty and at most
   16 MiB. Local MSanta import has its own explicit action.
2. Enter the paths and choose the operations, block and allow entries,
   and handling of other processes. For an executable entry, choosing
   an app resolves its main executable. For a team entry the picker reads
   the selected program's team ID. Inspect the result and the direct
   accessor or process tree choice before saving to the draft.
3. Choose **Export policy** before closing the window. Each export creates
   an owner-only file in Downloads, adding a numeric suffix when needed.
   Discard restores this session's last export or the initial empty draft.
4. In the signed Muster app, open **Settings → File protection**,
   import the exported file and review the resulting draft. Only that app
   can ask the extension to apply it. The standalone viewer does not
   display the active policy, records or installation status.

Test `standalone_policy_export_in_private_home` with the GPUI test binary
and a new `HOME` named `muster-policy-XXXXXX` immediately under the
temporary directory. The test creates its own Downloads directory,
exports a synthetic rule, removes it and imports it again. The separate
`installed_policy_page_without_writes` test reads the viewer's page
against a live local service without importing or applying anything.

### MDM

*Export MDM profile* writes a profile with a system extension policy for the
app's team and a Full Disk Access grant by the extension's code requirement.
macOS honours it only from a user-approved MDM server.

## Limits

- Fail open on deadlines, engine errors, an unreadable rules file and a
  stopped client.
- An allowed program is trusted for whatever it runs or is asked to do. The
  Apple programs toggle trusts shells and file utilities.
- A rule that blocks reading refuses Time Machine local snapshots and app
  translocation inside it unless `signing:platform:com.apple.backupd`,
  `signing:platform:com.apple.backupd-helper` or `lsd` are allowed. While an
  allowed process keeps such a mount, the files can be read below it.
- Hard links made before a rule existed reach the file from an unwatched
  path.
- Root can unload the extension with an administrator's approval, use
  Recovery, or turn SIP off.
- Siblings that share the first three characters of a rule's name reach
  the extension and are allowed.
- Under a flood of denials, records can be dropped; counters stay exact.

## Build

`MUSTER_FILEGUARD=YES` with the scheme `MusterMacFileGuard` builds and embeds
the extension; `src/native/apple/MusterApp/scripts/install-mac.sh` and
`src/muster/deploy/desktop/package-macos.sh` use it by default.
`MUSTER_FILEGUARD_DEFAULT_POLICY=<exported file>` makes the build carry that
rule set as its default policy, in
`Contents/Resources/FileGuardDefaultPolicy.json`; give `package-macos.sh` the
same variable, or none for a build without one. Keep the file out of the
repository: it names the owner's teams and paths.
`src/native/apple/MusterApp/scripts/build-ffi.sh` builds
`libmuster_fileguard_ffi.a` for `aarch64-apple-darwin`. See
[MusterApp/README.md](../src/native/apple/MusterApp/README.md) for the
commands and the provisioning profiles.

## How to test

```sh
cargo test -p muster-fileguard
cargo test -p muster-fileguard-ffi
cargo test -p muster-app-core --lib file_guard
clang -fsyntax-only -fobjc-arc src/native/apple/MusterFileGuard/main.m \
  -I src/muster/crates/muster-fileguard-ffi/include
xcodebuild -project src/native/apple/MusterApp/Muster.xcodeproj \
  -target MusterFileGuard CODE_SIGNING_ALLOWED=NO \
  -derivedDataPath <build-dir> build
python3 src/muster/deploy/desktop/check-fileguard.py <Muster.app>
```

On a test Mac with a signed build: install the policy profile, install and
approve the extension, then check that a program of a listed team gets
`EPERM` on a protected folder while others can read and write it. Live ES
behavior that unit tests cannot reach is listed as open in
[ADR 0023](adr/0023-file-protection.md#verification).
