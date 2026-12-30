# ADR 0023: File Protection

- Date: 2026-12-18
- Status: Accepted
- Domain: file-protection
- Fact document: [FILE_PROTECTION.md](../FILE_PROTECTION.md)
- Related: [ADR 0018](0018-mac-app.md), [ADR 0021](0021-updates-and-distribution.md)

## Context

The owner wants a Mac to refuse changes to, and reads of, a few chosen files
and folders, such as the coding agents' configuration folders, even when the
program runs as the same user or as root. File permissions, ACLs and the
immutable flags do not stop the owner's own processes, and root can clear
them. FSEvents and kqueue report a change only after it happened. On current
macOS the supported way to answer a file operation before it happens is an
Endpoint Security (ES) client with AUTH subscriptions. Apple ships it only as
a System Extension signed with the restricted
`com.apple.developer.endpoint-security.client` entitlement.

The design follows Santa's file access authorization: an ES system extension
that evaluates path rules, mutes itself and fails open on deadlines. No Santa
source is copied. The owner also protects the same folders with MSanta, so
the rules take MSanta's policy shape and the page can import its policy.

This record consolidates the archived records listed under "Records it
replaces". The desk fixes in archived record 0501 belong to
[ADR 0017](0017-desk-and-displays.md) and [ADR 0018](0018-mac-app.md); only its
file access policy profile is decided here.

## Decision

### 1. Shared Rust decides, the extension translates

- `muster-fileguard` (foundation layer, no I/O) owns the rule set, its
  validation and storage format, the watch list, who may change the rules,
  the process tree and the one decision function `Compiled::evaluate`.
  (was 0378, 0525)
- `muster-fileguard-ffi` is a static library with a small C ABI
  (`include/muster_fileguard.h`, layout pinned by a Rust test). It stores the
  rules, keeps the event records and counters, applies forced policies and
  fails open (allow, uncached) if anything panics. (was 0378, 0501)
- `src/native/apple/MusterFileGuard` (XcodeGen target `MusterFileGuard`,
  bundle `dev.linsheng.muster.fileguard`) is the ES client. It mutes itself,
  inverts target-path muting so the kernel delivers only events under
  watched paths, subscribes to eighteen AUTH events, translates each message
  into the C ABI without allocating, and answers. The handler never waits on
  the configuration queue or on file I/O. (was 0378)
- The Swift adapter (`FileGuardAdapter.swift`) submits System Extension
  requests and relays status and rules over XPC. It reports facts and never
  judges a rule. `FileProtectionSettings.swift` renders the page. (was 0378)
- The extension's XPC service accepts only `dev.linsheng.muster` signed by
  the extension's own team. For each message it passes Rust the peer's uid,
  GeneratedUID and `admin` membership. (was 0378)
- Fail open: a deadline less than one second away, an engine error, an
  unreadable rules file and a stopped client allow the operation. Counters
  and the status make each case visible. A protection feature that can hang
  the Mac is worse than one that can be bypassed in these rare cases.
  (was 0378)

### 2. Rules and policies

- The stored format is `muster.fileguard.rules` version 2. Version 1 sets
  are converted on reading and written back as version 2 by the next apply.
  At most 128 rules with 32 list entries each. (was 0378, 0525)
- A rule names an absolute path, a scope (subtree or exact), the operations
  it watches, a mode (block or audit), a block list, an allow list, a choice
  for every other process (`others`: block or allow), whether Apple platform
  binaries are exempt, an optional policy name, a `disabled` flag and a
  note. Rules with the same non-empty policy name and the same settings form
  one policy, which the page edits as a whole. (was 0378, 0522, 0525)
- A list entry is `team:`, `signing:` (with a team or `platform`), `path:` or
  `cdhash:`, with an optional `tree:` prefix. An identity may be in only one
  of a rule's two lists. (was 0378, 0525)
- Each entry may carry a note of up to 100 characters saying what it is
  (`notes`, keyed by the entry without `tree:`: `{"team:ABCDE12345":
  "Example Corp (Editor)"}`). Notes are shown, never enforced. Validation
  trims them, keys them in the entry's canonical spelling, and drops a note
  that is empty or whose entry the lists no longer hold. A rule without
  notes is stored exactly as before. Notes count toward a policy's
  settings, so every path of a policy carries the same notes.
  (amended 2026-12-21)
- The block list matches what a process claims (team, signing ID, platform
  flag and cdhash as the kernel reports them). Signature entries on the
  allow list require valid, signed, non-debugged code. Outside Apple's
  platform they also require hardened runtime with `CS_GET_TASK_ALLOW` and
  `CS_INVALID_ALLOWED` clear. Only a non-platform ancestor must additionally
  have library validation in force (`CS_REQUIRE_LV` or `CS_FORCED_LV`).
  Path entries match the executable path. (was 0378, 0522, amended 2026-12-22)
- From the process that touches the file towards launchd, the closest
  process an entry names decides, and the block list wins at the same depth.
  The accessor is matched by every entry; an ancestor only by `tree:`
  entries. A process no entry decides gets `others`. A rule with a `tree:`
  entry stops a process whose ancestry the tree does not know. (was 0525)
- A disabled rule, or one that lets everyone through with an empty block
  list, is inert (`Rule::inert`): it is stored and shown but not compiled, so
  nothing is watched for it. (was 0522, 0525)
- A new rule protects every operation, reading included. A block rule that
  protects reading also protects creating, renaming and hard-linking
  (`READ_GUARDS`), so its files cannot be moved under a mount that shows them
  elsewhere. (was 0378, 0522, 0525)
- Validation refuses relative or unnormalized paths, `/`, system trees, busy
  trees whose watch would slow every program (`/private/var`,
  `/private/tmp`, `/private/var/folders`, caches, a home's `Library`, root's
  home), any path directly under `/Users` (`/Users/Shared/<name>` is
  allowed), and block rules under `/Volumes`. (was 0378)
- Names compare as a case-insensitive APFS volume compares them: canonical
  decomposition and full Unicode case folding, generated from Python's
  `str.casefold` (`scripts/gen-fold.py`). A compile-time assertion keeps the
  table and `unicode-normalization` at the same Unicode version. (was 0378)

### 3. What counts as an operation

- An open with `O_TRUNC` counts as a write and a truncation. A setattrlist
  counts as the operations its common attributes change. (was 0378)
- A rename or hard link that gives a covered file a name outside the rule,
  renaming onto or exchanging data with a covered file, a spelling-only
  rename, and moving, removing or cloning a directory above the rule count
  as every operation the rule protects. (was 0378)
- Mounting a volume over a rule's path, inside it or above it, and making
  such a directory a process's root (`chroot`, except `/`), are refused for
  every process and recorded as `mount` or `chroot`. No list entry applies.
  (was 0378, 0522)
- A snapshot of the startup disk's Data volume counts as reading every
  rule's files not under `/Volumes`. A nullfs mount of a rule's path, inside
  it or above it counts as reading (read-only) or every operation
  (writable). For these two the rule's lists judge the process that mounts.
  (was 0378, 0522)
- What an exempt process mounts is not followed afterwards. Following
  snapshot and nullfs views was built and removed; it needs live ES testing.
  (was 0378)

### 4. Who manages the rules

- Root, or the account that manages the rules, may change them. That is the
  first administrator to apply a non-empty set, named by user id and
  GeneratedUID, while it stays an administrator. Applying an empty set gives
  the rules up. (was 0378)
- Only the managing account receives the event records, the process roots
  notice and the dropped rules, which name paths and programs. Other
  accounts see the rules and the counters. A change of manager starts a new
  era, so the next manager never sees the previous one's records. (was 0378)

### 5. Storage and apply checks

- The rules live in `/Library/Application Support/dev.linsheng.muster.fileguard`
  (root, 0700), written atomically, with `owner.json` and, while a profile
  forces them, a `managed` marker that names the policy file, if any. The
  policy file `faa-policy.plist` lives in the same directory. A built-in
  block rule protects that directory. (was 0378, 0501)
- A stored rule this build refuses is left out, kept in the status with its
  settings (`dropped_rules`), and dropped by the next apply. Only an
  unreadable set, or one of another format, loads as empty and is reported
  (`load_error`). (was 0378)
- `apply` refuses a block rule that newly protects what a nullfs mount
  already shows elsewhere, usually a translocated app; the message says to
  quit the app. (was 0378)
- A set with a block rule at a new path or scope is checked against every
  running process's root directory. The scan runs on its own thread for at
  most two seconds; when it does not finish the set is refused, naming the
  process and the network volumes. Any other set, including every set that
  lowers protection, applies without the scan. The check repeats every
  30 seconds and after each apply, and only reports. (was 0378)
- After a rule change the extension selects new watch paths before
  releasing old ones, stops caching answers and clears the ES cache, retrying
  with backoff while `es_clear_cache` is throttled. An in-flight counter
  keeps an answer decided under the old rules from being cached. (was 0378)

### 6. Process tree

- While a rule in force has a `tree:` entry, the extension runs a second ES
  client for `NOTIFY_FORK`, `NOTIFY_EXEC` and `NOTIFY_EXIT` and fills in the
  running processes from the process table. A client that cannot start is
  retried every 30 seconds. (was 0525)
- `Lineage` keys processes by pid and pid version, keeps an exited process
  while a child is alive, holds at most 32,768 processes and walks at most 64
  ancestors. (was 0525)

### 7. Policy profile and install order

- Shared Rust renders a `.mobileconfig` that names the policy file
  (`muster_fileguard::policy_profile`): one
  `com.apple.ManagedClient.preferences` payload that forces domain
  `dev.linsheng.muster.fileguard`, key `FileAccessPolicyPlist`, to
  `/Library/Application Support/dev.linsheng.muster.fileguard/faa-policy.plist`
  (`POLICY_FILE`). It carries no rules, so a rule change needs no new
  profile. Identifiers are fixed, so it replaces a profile of an earlier
  build. (was 0501)
- The policy file holds a Muster rule set (version 2), the JSON mapped one
  to one onto a property list and written as XML. Santa's
  `FileAccessPolicy` format is not read.
- The extension reads the forced values as root before it starts its ES
  client, every 15 seconds and before each status answer. Only a forced
  value counts; `FileAccessPolicyPlist` wins over `FileAccessPolicy`.
  `apply_policy_file` reads the file and runs the same checks as an apply.
- Its own policy file is where the app's applies go: the managing account
  (§4) still applies, the extension writes the file and then the rule set,
  and the page shows the file's path. A missing file is written from the
  rules in force; an unreadable one is reported and replaced by the next
  apply.
- A profile may name another path, for an administrator who writes the
  file. The extension only reads it: it must be a regular file owned by
  root, not writable by group or others, and at most 4 MiB. It replaces the
  rules in force, whoever manages them, and applies from the app are
  refused, naming the file.
- A profile of an earlier build forces the rule set itself
  (`FileAccessPolicy`). The extension still applies it, refuses applies, and
  the page offers *Update profile*, which installs the profile that names
  the policy file. (was 0501)
- Removing the profile removes its rules and keeps the policy file, so a
  profile installed again restores them. A refused policy changes nothing
  and is reported (`policy_error`). (was 0501)
- The page offers *Install profile* before *Install extension*, so the
  profile is in place when the extension first runs; once the extension
  reports the policy file, the page applies the draft the profile was
  installed for. *Install profile* is shown only while no profile names a
  policy file and only with this build's extension enabled, because an
  extension of an earlier build drops the rules of a profile it cannot
  read. *Apply* needs a running extension. (was 0522)
- For an MDM-managed Mac, `access_profile(team)` renders a second profile:
  a system extension policy that allows only `dev.linsheng.muster.fileguard`
  for the app's team, and a privacy payload that grants it
  `SystemPolicyAllFiles` by `extension_requirement(team)`. *Export MDM
  profile* writes it to Downloads. macOS honours it only from an MDM server.
  (was 0522)

### 8. Settings page and import

- `muster-app-core::update::file_guard` owns the install state, the draft
  and the editor, validates each policy with `muster-fileguard`, resolves
  `~` and real paths, and sends only a canonical, validated set. It refuses
  a missing directory above a rule, a dangling link, a block rule off the
  startup disk, and a subtree block rule that contains another volume's
  mount point. (was 0378, 0525)
- The editor is laid out like MSanta's Policy Center: protected paths, a
  block list (highest priority), an allow list with *Anywhere in process
  tree* or *Direct accessor* per entry, and *Other processes*. A bare
  ten-character team ID is read as `team:`. (was 0522, 0525)
- Every entry has a description field. When the editor opens, an entry
  without one gets a suggestion from this Mac: a team or signing entry gets
  its developer, as the leaf certificate of an app in `/Applications`,
  `/Applications/Utilities` or `~/Applications` names it, with the
  installed apps it signed (`Example Corp (Editor, Viewer)`). A path inside an
  app gets that app's name. An app chosen with *Choose App or Executable…*
  gets its name. Suggestions are kept only when the owner saves; MSanta
  policies carry no descriptions to import. (amended 2026-12-21)
- The page polls status every five seconds, at most 60 times, while it
  waits for the owner in System Settings. Only desktop macOS shows it; the
  embedded build and phones get no view. (was 0378)
- *Import* reads an MSanta consumer policy (schema versions 1 to 4) or a
  Muster rule set. Each MSanta policy becomes one rule per protected path.
  What Muster cannot express, and paths missing or not allowed here, are
  left out and named on the page. A path under another account's home moves
  to this account's home. The result is a draft until applied. (was 0525)
- Default policy: when the extension is not installed, or runs with no
  rules and no forced profile, the page shows the rule set the app carries
  in `Contents/Resources/FileGuardDefaultPolicy.json` as a draft, added as
  an import adds it. The site's builds carry the policy exported on the
  owner's reference Mac; GitHub's carry none and start empty (§10). This
  Mac's MSanta policy is offered as *Import from MSanta on this Mac*, not
  taken as the default. No team IDs ship in the repository. (was 0522,
  0525; amended 2026-12-21)
- *Export Policy* saves the rules the page shows, notes included, as a
  Muster rule set in `~/Downloads/Muster File Protection Policy.json`,
  readable by its owner alone, and shows it in Finder. (amended 2026-12-21)

#### Standalone macOS editor

The GPUI portable has its own bundle identity and no entitlement to the
extension service. Its shell selects document editing at AppCore startup.
This choice is fixed for the session. No action, imported document or OS
reply can turn the editor into an extension client. In this mode AppCore
offers the usual editor, path resolution, validation and policy exchange.
It never sends an extension request, reads active rules or events, writes a
profile or authorizes enforcement. The signed app remains responsible for
review and apply under the same account checks as before.

The editor works in memory. Export saves a new owner-only file in Downloads,
leaving existing exports intact. A successful export becomes the local
discard point. Failed saves retain the input. An open editor or an
unexported change defers a viewer restart. A program picker reads the
selected executable and display name. Only a request for a team entry
reads team metadata. These are suggestions for the draft.

### 9. Logs off the decision path

- The `denied` and `audited` counters count on the decision path as atomic
  increments. Everything else about a decision becomes a note handed to the
  `fileguard-records` thread through a bounded queue of 1,024 notes. A full
  queue drops the record, never the count. `status` waits at most half a
  second for the queue. The ring keeps the last 64 records. (was 0378, 0526)
- The page shows the ring folded by the program that made each record, the
  way a conversation folds a run of tool calls. An app's records fold by
  its bundle (signing) ID, so its helpers join it; any other program's by
  its executable path. Each group is one line: the app's icon and name, how
  many records it blocked and logged, and when the newest came. The group
  with the newest record comes first. Opening a line shows the signing ID,
  the executable and every record, newest first; groups start folded, and
  which are open is the page's own state. The core groups and counts; the
  page only folds. (amended 2026-12-21)
- The extension writes every system log message from a serial utility
  queue, and answers the kernel before it logs a denial. (was 0526)

### 10. Build and packaging

- `MUSTER_FILEGUARD` gates the extension. `project.yml` defaults to `NO`,
  which builds MusterMac with `Apps/macOS/Muster.entitlements` and drops any
  stale embedded extension. With `YES` and the scheme `MusterMacFileGuard`
  the extension builds first, is embedded in
  `Contents/Library/SystemExtensions`, and the app signs with
  `MusterFileGuardHost.entitlements`. Both entitlements files are checked in.
  (was 0378)
- `install-mac.sh` and `package-macos.sh` build with `MUSTER_FILEGUARD=YES`
  by default. `check-fileguard.py` refuses a bundle or Velopack portable
  whose extension is missing, unsigned, lacks the ES entitlement or profile,
  has another bundle identifier or team than the app, or fails
  `extension_requirement`; it also refuses an app without the right to
  install system extensions. Packaging runs it before and after `vpk pack`.
  (was 0501, 0522)
- The extension and `libmuster_fileguard_ffi.a` are arm64 only, like the
  app's Rust core. (was 0378)
- `MUSTER_FILEGUARD_DEFAULT_POLICY` names the rule set a build carries as
  its default policy. It needs `MUSTER_FILEGUARD=YES`. The MusterMac build
  checks that the file is a rule set with rules and copies it to
  `Contents/Resources/FileGuardDefaultPolicy.json` before signing; a build
  without it drops a copy an earlier build left. `install-mac.sh` passes
  it through. `package-macos.sh` refuses a bundle that does not carry the
  file the variable names and, with the variable unset, a bundle that
  carries one. The site's build names the file exported on the reference
  Mac; GitHub's leaves it unset. The file never enters the repository.
  (amended 2026-12-21)

## Alternatives

- FSEvents, kqueue or file monitors: they report after the change and cannot
  refuse it. (was 0378)
- App Sandbox or TCC: they confine Muster, not other programs. (was 0378)
- POSIX permissions, ACLs, `uchg`/`schg`: the owner or root removes them.
  (was 0378)
- A kernel extension or MACF policy: deprecated and unavailable without
  reduced security. (was 0378)
- Shipping Santa: a separate product with its own configuration and sync
  model. (was 0378)
- A profile installed by hand that grants Full Disk Access or approves the
  extension: macOS ignores those payloads outside MDM. (was 0501, 0522)
- A profile that carries the rules: every change means installing a
  profile again in System Settings. Replaced by the policy file.
- Santa's `FileAccessPolicy` plist format: it lacks `tree:` entries,
  policies with several paths and Muster's operations, and would need a
  second validator.
- Keeping forced rules after the profile is removed, or treating an
  unforced value in the domain as policy: the first outlives anything the
  owner can see, the second lets any process of the user change the rules.
  (was 0501)
- `AllowedTeamIdentifiers` in the MDM policy: it would allow every system
  extension of the team. (was 0522)
- Default team IDs or the owner's MSanta policy in the repository: which
  teams to stop depends on the Mac's owner. Reading the policy on the Mac
  gives the same result. (was 0522, 0525)
- This Mac's MSanta policy, or inert rules for `~/.claude` and `~/.codex`,
  as the default: a new installation started with rules its owner had not
  chosen, and the site's installations did not start with the owner's.
  (amended 2026-12-21)
- Reading the reference Mac's rules for the build from the extension's
  directory, or from a copy the app keeps: the directory is root's, and a
  copy would let any process of the account read which teams and paths
  are guarded. The owner exports them when a release needs them.
  (amended 2026-12-21)
- Storing policies instead of rules: no gain in what is enforced. (was 0525)
- Reading the process tree from the process table on each event: a system
  call per ancestor on the decision path, and processes whose parent exited
  are lost. (was 0525)
- Failing open when ancestry is unknown: a process could pass a block list
  by having no known parent. (was 0525)
- An unbounded records queue: a flood of denials could grow it without
  limit in a root process. (was 0526)

## Consequences

- Without MDM, activation shows the access dialog once per Mac. Only
  *Bypass System Protections* lets the extension run; *Cancel* or *Choose
  Folders* leaves it without permission and the page shows *Needs Full Disk
  Access*. (was 0522)
- A block list keeps out programs that do not work around it. A listed
  program that starts an unlisted one (`cat`, `sh`) without a `tree:` entry,
  or drives another team's program, reaches the files through it.
  (was 0522, 0525)
- Any allow-list entry, and the Apple programs toggle, trusts everything
  that program does for others: Electron apps with `RunAsNode`,
  interpreters, scriptable apps, shells and file utilities. The page warns.
  (was 0378)
- A rule that blocks reading also refuses Time Machine's local snapshots and
  app translocation inside it unless `backupd`, `backupd-helper` or `lsd`
  are allowed. While an allowed process keeps such a mount, the files can be
  read below its mount point. The page names the exceptions and the
  exposure. (was 0378)
- Direct access trusts any plug-ins the allowed executable loads, even
  with library validation disabled. A signing ID or cdhash narrows the
  set of trusted executables compared with an entire team. (amended 2026-12-22)
- Siblings that share the first three characters of a rule's name, in any
  equivalent spelling, reach the extension and are allowed. (was 0378, 0522)
- Volumes other than the startup disk can be unmounted and moved; block
  rules there are refused and audit rules record only while the volume stays
  put. (was 0378)
- Root can unload the extension with an administrator's approval, boot into
  Recovery or turn SIP off. Rule changes are authorized by the app's
  signature and the account, not by a fresh presence check. (was 0378)
- `tree:` entries cost a second ES client, a mutex on the decision path and
  memory for up to 32,768 processes. (was 0525)
- Under a flood, the records can miss the newest decisions; the counters
  stay exact. System log lines may follow their decision by a moment.
  (was 0526)
- Earlier builds refuse version 2 sets and rules with lists, and drop the
  rules of a profile that names a policy file; update the extension before
  the profile. An extension older than entry notes refuses an apply of a
  rule that has notes, and keeps its rules; a downgraded one drops such a
  stored rule as it drops any rule it cannot read. Rules a profile of an earlier build carries, or a policy file
  the extension does not write, change only outside the app.
  (was 0501, 0522, 0525)
- The policy file is as safe as its directory: only root can write it, and
  the extension's built-in rule refuses other processes there.
- An installation from GitHub that updates automatically takes the site's
  build from the shared feed (ADR 0021) and then carries the site's default
  policy. A default is shown only while the extension has no rules and no
  profile forces any, so rules in force never change on update.
  (amended 2026-12-21)
- The site's default policy names the reference Mac's teams, paths and
  their descriptions; anyone who downloads the site's package can read
  them. (amended 2026-12-21)
- Manual prerequisites: Apple's Endpoint Security entitlement and the
  Developer ID profiles for `dev.linsheng.muster.fileguard` and
  `dev.linsheng.muster`; the app in `/Applications`; approval in System
  Settings and Full Disk Access; deactivation may need an administrator or a
  restart. (was 0378, 0501)

## Verification

- `cargo test -p muster-fileguard`: validation, busy and system trees,
  operation mapping (`O_TRUNC`, setattrlist), name equivalence, rename and
  link escapes, mounts, roots, snapshots and nullfs, read guards, version 1
  conversion, list precedence by depth, `tree:` entries with known and
  unknown ancestry, inert rules, entry notes
  (`list_entries_keep_a_note_of_their_own`), the profiles and
  `extension_requirement`, MSanta import.
- `cargo test -p muster-fileguard-ffi`: store round trip, atomic apply, the
  managing account and its records, eras, mounts and chroots through the C
  ABI, nullfs and process-root refusals at apply, a hung root scan, dropped
  rules, forced policies, the policy file (seeding, applies written to it,
  an unreadable file, another path's checks, the C ABI) and its property
  list round trip, the process tree's fork, exec, exit and backfill, and
  `deciding_never_waits_for_the_records`.
- `cargo test -p muster-app-core --lib file_guard`: install states, editor
  validation, profile before extension, the draft applied to the policy
  file, the profile offered only with this build's extension, the default
  policy a build carries and a build without one
  (`the_rules_shown_export_as_another_mac_s_default_policy`,
  `a_build_without_a_default_policy_starts_empty`), import, the MDM profile, polling, the Time Machine warnings and records
  folded by program (`recent_records_fold_by_the_program_that_made_them`).
- `clang -fsyntax-only` on `MusterFileGuard/main.m`;
  `xcodebuild -target MusterFileGuard CODE_SIGNING_ALLOWED=NO`;
  `check-fileguard.py` on a signed build.
- Verified on a Mac with a notarized build: the policy profile installed
  before the extension, approval with *Bypass System Protections*, and a
  listed team refused while others read and write.
- Open: an MDM server delivering the access profile and activation without
  the dialog; the process-tree client on a device; live ES behavior the
  engine assumes (AUTH_MOUNT and AUTH_CHROOT delivery under inverted muting,
  `f_mntfromname` forms, `es_clear_cache` throttling, which process mounts
  Time Machine snapshots and translocated apps).

## Records it replaces

| Archived | Title | Outcome |
|---|---|---|
| [0378](archive/0378-endpoint-security-file-protection.md) | Protect chosen files with an Endpoint Security system extension | In force: §1–§5, §8, §10; single-path allow-list rules amended by 0522 and 0525 |
| [0501](archive/0501-desk-fixes-and-file-access-policy-profile.md) | Desk fixes and the file access policy profile | In force: §7, §10 (file access policy profile and packaging check); desk, menu panel and extension name fixes belong to ADR 0017 and ADR 0018 |
| [0522](archive/0522-policy-before-extension-and-team-refusal-rules.md) | Install the file access policy before the extension, and stop listed teams by default | In force: §7, §8, §10; rule shape and default policy amended by 0525 |
| [0525](archive/0525-file-access-policies-with-block-and-allow-lists.md) | File access policies with block and allow lists, a process tree, and MSanta's policy as the default | In force: §2, §6, §8 |
| [0526](archive/0526-file-protection-logs-off-the-decision-path.md) | File protection logs off the decision path | In force: §9 |

## Amendments

### 2026-12-30 — Author policies in the standalone viewer

Reuse AppCore's editor so the GPUI client can prepare a policy without
extending the extension's XPC allowlist. Check stale picker results, the
document action boundary, private no-clobber export and import through
the signed client's reducer. These checks do not install a profile or
prove Endpoint Security enforcement on a device.

- 2026-12-21. The policy profile names a policy file instead of carrying
  the rules, so changing the rules no longer means installing a profile
  again (§5, §7, Alternatives, Consequences). The extension writes its own
  file on apply and only reads another path a profile names. The legacy
  key is still applied. Verified with the `muster-fileguard`,
  `muster-fileguard-ffi` and `muster-app-core` tests and `clang
  -fsyntax-only` on the extension; on a device, open.
- 2026-12-21. List entries carry a description (§2, §8, Consequences).
  The page listed bare team IDs and paths, so an owner could not tell what
  `ABCDE12345` let through without looking it up. A rule now has `notes`,
  one per entry, stored only when there is one, so sets without notes keep
  their exact form. The editor suggests a description for each entry
  without one from the apps installed on this Mac, and *Choose App or
  Executable…* fills in the app's name. MSanta's consumer policy has no
  per-entry text, so an import brings none. Verified with
  `muster-fileguard` test `list_entries_keep_a_note_of_their_own`,
  `muster-app-core` test `list_entries_keep_their_notes` and `swift test`
  on macOS; the suggestions on a device, open.
- 2026-12-21. Recent records fold by the program that made them (§9).
  One busy program filled the list with the same two lines, so the page
  showed nothing else. The view now carries `event_groups`, keyed by
  signing ID or executable path, in place of the flat list of the 20
  newest records, and shows all 64 the ring keeps. Field 15 of
  `FileGuardView` is reserved. Verified with `muster-app-core` tests
  `recent_records_fold_by_the_program_that_made_them` and
  `a_program_is_named_for_its_own_app` and `swift test` on macOS; the page
  on a device, open.
- 2026-12-21. GitHub's builds carry no default policy and the site's carry
  the owner's (§8, §10, Alternatives, Consequences). The default was this
  Mac's MSanta policy, else inert rules for `~/.claude` and `~/.codex`, so
  a new installation started with rules its owner had not chosen. A build
  now carries the rule set `MUSTER_FILEGUARD_DEFAULT_POLICY` names, which
  the app reports with its status (`FileGuardFacts.default_policy`, field
  13); without one the page starts empty. *Export Policy*
  (`EXPORT_POLICY`, `can_export_policy`) saves the rules shown for the
  site's build. `DEFAULT_PATHS` and `Rule::default_for` are removed.
  Verified with the `muster-fileguard` and `muster-app-core` tests and
  `swift test` on macOS; a site build carrying an exported policy, on a
  device, open.
- 2026-12-22. A listed hardened CLI with flags `0x22010301` could not read
  its settings because neither library validation bit was set. Team,
  signing ID and cdhash entries now match the accessing executable in
  this case, including a direct match against a `tree:` entry. A path
  exception would trust replacements at that path. Keep the stricter
  ancestor check to avoid extending access to other programs. All 83
  engine and 30 C ABI crate tests passed, covering each identity, invalid
  flags, refusal precedence and the process tree. Live extension
  acceptance remains open.
