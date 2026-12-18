# ADR 0378: Protect chosen files with an Endpoint Security system extension

- Date: 2026-12-03
- Status: Superseded by [ADR 0023](../0023-file-protection.md) on 2026-12-18 (was: Proposed)
- Domain: file-protection
- Related: [runtime §3.3](../../architecture/runtime.md#33-process-model), [MODULES.md](../../MODULES.md), ADR 0121 (project.yml is the source of truth), ADR 0140 (cargo target directory)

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
   (`/private/var`, `/private/tmp`, `/private/var/folders`,
   `/Library/Caches`, ..., root's home `/private/var/root` with its
   `Library` and `Library/Caches`, and the home's own `Library` and
   `Library/Caches` for a path in a home under `/Users`), whatever its
   scope and mode and including a name watched by its whole directory
   when that directory is the busy tree itself (so a whole home directory,
   whose watch takes in its `Library`, is refused too), any path directly
   under `/Users`, `/Users/Shared` included (its watch prefix, the
   directory and `Sha`, takes in every account whose short name starts
   the same way, with that account's `Library`; `/Users/Shared/Projects`
   is allowed), any path under `/private/var/folders` (every account's
   temporary files and caches, which the system writes and cleans all the
   time; before `dirhelper` cleans an account's temporary directory it
   makes that directory, or one above it, its root, which a block rule
   below would refuse, so the cleaning would fail, and an audit rule would
   record every time),
   and blocking anything under `/Volumes` (see the threat model), so a
   rule cannot make the Mac unbootable or slow every program down. Homes
   elsewhere, such as network homes, are not known as homes, so their
   `Library` is not refused as busy; block rules there are refused anyway
   unless they are on the startup disk. At most 128 rules of 32 exceptions each.
   `evaluate` takes borrowed bytes, compares path components as a
   case-insensitive APFS volume compares names (canonical decomposition and
   full Unicode case folding, so `ſecret`, `ß`/`ss`, the Kelvin sign,
   ligatures such as `ﬁ`, and NFC and NFD spellings name the same file) and
   applies the strictest objection (deny before audit before allow). The
   folding table is generated from Python's `str.casefold`
   (`scripts/gen-fold.py`, Unicode 17.0) and decomposition comes from
   `unicode-normalization`, already in the lock file; a compile-time
   assertion keeps the two at the same Unicode version. All-ASCII
   components compare without allocating. Validation uses the same
   equivalence for its system-tree, home and duplicate checks. An open
   counts as a write and a truncation when `fflag` carries `O_TRUNC`, which
   the kernel honors without FWRITE and without an AUTH_TRUNCATE. A setattrlist counts as the operations its
   common attributes change (ACL and Finder information included, because
   the kernel raises no AUTH_SETACL or AUTH_SETEXTATTR for them); times
   count as nothing, and an empty list or unknown bits as everything. A
   rename or hard link that gives a covered file a name the same rule does
   not cover, or that the kernel would not report for it, counts as every
   operation the rule protects, as does moving or removing a directory
   above the rule's path; cloning or copying such a directory counts as
   reading and cloning the path. So do exchanging data with a covered file
   and renaming onto an existing covered file: either can move the covered
   content out (`renamex_np` with `RENAME_SWAP` has no flag of its own in
   the event), and a rename that changes only the spelling of a covered
   name (case or normalization) reaches the kernel as a rename of the file
   onto itself, reported with the old path, so its new name is unknown.
   Mounting a volume over a rule's path, inside it, or over any directory
   above it (`/`, the Data volume's mount point and the directories above
   it included, and Data volume paths also under their firmlinked names)
   counts as every operation and is recorded as the operation `mount`; no
   exception applies, because the process that mounts is usually a system
   helper acting for whoever asked. Making such a directory a process's
   root directory (`chroot`) is refused the same way and recorded as
   `chroot`, except `/` itself: the kernel then names the mount points that
   process mounts on (`f_mntonname`) relative to the new root, so no rule
   would match them. (Endpoint Security documents the other paths an event
   carries, `es_file_t.path`, as absolute.) What a mount shows counts too.
   A snapshot of the startup disk's Data volume counts as reading every
   rule's files not under `/Volumes`. Any APFS mount (`f_fstypename`
   `apfs`) whose `f_mntfromname` has an `@`, as APFS names a mounted
   snapshot (`name@/dev/diskNsM`), counts as one, unless the part after
   the last `@` spells a device the way the kernel does (`/dev/diskN…` or
   `/dev/rdiskN…`, numbers without leading zeros) and that device is not
   the one `statfs` reports for `/System/Volumes/Data` when the extension
   starts; when `statfs` reports none, every such snapshot counts. A nullfs
   mount whose source is a rule's path, inside it or above it, or a path
   the engine cannot place (relative, or with `.` or `..`), counts as
   reading those files when it is read-only and as every operation
   (recorded as `mount`) when it is writable. For these two the rules'
   exceptions apply to the process that mounts, and audit rules record.
   Cloning out of a snapshot is not counted. `mount` and `chroot` are not
   operations a rule can choose.
   What such a mount shows is not followed: once a process the rules
   exempt has mounted it, the rules' files are also below its mount point,
   where no rule names them, until it is unmounted (see the threat model).
   A block rule that protects reading therefore also protects creating,
   renaming and hard-linking (`READ_GUARDS`, added whenever the rule is
   checked, so the editor shows them and a stored rule gains them when it
   is loaded). Its files then cannot be renamed or linked into a directory
   that a nullfs mount shows elsewhere, nor can such a directory be moved
   into the rule: a rename's new name counts as renaming and creating
   there, a hard link's source as linking, and moving a directory above
   the rule as every operation the rule protects (above). Cloning or
   copying a covered file already counts as reading it.
   Signature exceptions (team, signing ID, cdhash, platform) apply only to
   validly signed (`CS_VALID`, `CS_SIGNED`), non-debugged (`CS_DEBUGGED`
   clear) processes, and outside Apple's platform only to processes with
   hardened runtime (`CS_RUNTIME`) whose library validation is in force
   (`CS_REQUIRE_LV` or `CS_FORCED_LV`) and that cannot be debugged
   (`CS_GET_TASK_ALLOW` and `CS_INVALID_ALLOWED` clear); anything else can
   be excepted only by path. Caching is allowed only when no rule watched
   the event; a rule watching any of read, write or truncate sees every
   open of its files.
   Who may change the rules is decided here too (`Caller`): root, or the
   account that manages the rules, which is the first administrator to
   apply a non-empty set, named by its user id and GeneratedUID, and only
   while it is still an administrator; applying an empty set gives them up.
   A record without a GeneratedUID names the account by user id alone.
   Only such an account receives the event records.
2. `muster-fileguard-ffi`: a static library with a small C ABI
   (`include/muster_fileguard.h`, layout pinned by a Rust test). It stores the
   rule set atomically (temporary file 0600, fsync, rename, directory fsync)
   in the extension's root-owned directory
   `/Library/Application Support/dev.linsheng.muster.fileguard` (0700) with
   the managing account's user id and GeneratedUID next to it
   (`owner.json`, written before the rules when an account takes them over
   and after them when it gives them up, so a failure in between never
   leaves rules nobody manages), keeps a built-in block rule over that
   directory, records the last 64 deny or audit events and the counters,
   derives the kernel watch list, and fails open (allow, uncached) if
   anything panics. It reads the stored set with `RuleSet::parse_stored`:
   a rule this build refuses (an earlier build may have checked less
   strictly, as for a path directly under `/Users`) is left out and put in
   the status as it was stored, with why (`dropped_rules`), so that the
   managing account can make it again; the others stay in force, and the
   next apply stores the set without it. Only a set that cannot be read at
   all, or is of another format or version, loads as empty and is
   reported (`load_error`).
   `apply` refuses a block rule that newly protects what a nullfs mount
   already shows elsewhere: such a mount was judged when it was made,
   against the rules then. For each block rule of the new set it keeps the
   operations that no block rule in force covering it protects (a subtree
   rule covers its path and everything below it, an exact rule only an
   exact rule at its path); when any remain, it lists the mounts with
   `getfsstat` (`MNT_NOWAIT`, which asks no file system) and judges every
   nullfs mount's source (`f_mntfromname`) as a mount event under those
   operations alone, read-only as reading and writable as every
   operation. The message names the mount and says what usually made it:
   an app macOS runs translocated from quarantine, which the owner quits,
   helpers included, before applying again (taking the app out of
   quarantine only keeps it from being translocated the next time it is
   opened; logging out or restarting removes a mount that stays). A
   nullfs mount whose directory was moved after it was made is judged by
   its old name (see the threat model). Snapshots already mounted are not
   looked at (they show the files as they were before the rule), nor is
   anything when the extension starts (see the threat model).
   When the new set has a block rule at a path or scope that no block rule
   in force covers, `apply` also looks at the root directory of every
   running process (`proc_pidinfo` `PROC_PIDVNODEPATHINFO`, `pvi_rdir`)
   and refuses a set with a block rule over one: a root that is a rule's
   path, inside it or above it (`/` excepted). Only the set's own rules
   count, so rules can always be removed. Reading a process's root can hang
   on a dead network volume, so the scan runs on a thread of its own,
   which records the process it is reading, and is waited for at most two
   seconds; a scan that never finishes keeps any other from starting.
   When it does not finish in time such a set is refused and the rules in
   force stay. The message names the process the scan hangs on when it is
   known and the network volumes mounted now (`getfsstat`), and says that
   ending the process does not help, since the scan keeps waiting on its
   directory: the owner disconnects or force-unmounts the unresponsive
   volume, or restarts the extension. The directory itself cannot be
   named: `proc_pidinfo` reads the current and root directories'
   attributes (`vn_stat`) before their paths, and that is where it hangs.
   Every other set is applied without the scan. Whether a block rule
   refuses a root depends on its path and scope alone, so a set without a
   block rule at a new path or scope (one that removes or relaxes
   protection, changes operations or exceptions, or blocks only where the
   rules in force already block) refuses no root those rules allow, and a
   hung scan never keeps protection from being lowered.
   `muster_fileguard_check_roots` repeats the check under the rules in
   force, and puts a root it finds, or a scan that did not finish (with the
   same remedy), in the status (`roots_notice`). `muster_fileguard_apply`
   and `muster_fileguard_status` take the caller (`MfgCaller`: uid,
   GeneratedUID, admin); status says whether that caller may edit and
   omits the records, `roots_notice` and `dropped_rules`, which name paths
   and processes, otherwise. When the
   managing account changes, `apply` takes the records lock while it swaps
   the rules, clears the records and starts a new era; a decision made under
   the old rules carries the old era and is dropped instead of recorded, so
   the next manager never sees the previous one's records.
3. `src/native/apple/MusterFileGuard` (Objective-C, the XcodeGen target
   `MusterFileGuard`, bundle `dev.linsheng.muster.fileguard`): the ES client.
   It mutes its own process, inverts target-path muting so the kernel
   delivers only events under watched paths, subscribes to eighteen AUTH
   events, translates each message into the C ABI without allocating, and
   answers with `es_respond_flags_result` (open) or
   `es_respond_auth_result`. The handler never waits on the configuration
   queue, or on anything else that can block: it takes only the engine's
   locks, which no apply holds across file I/O or the scan of process
   roots. The watch list as the extension selected it belongs to the
   configuration queue, kept as strings (the kind's letter, then the
   path) that are compared and hashed whole. A 30-second timer on that
   queue, every apply (once the new watch list is selected, since a chroot
   in between was not delivered) and a client start repeat the check of
   process roots.
   The kernel compares watched paths byte for byte while `evaluate` folds
   case and normalization, so a rule is watched as prefixes made of its
   directory and every spelling the file system treats as equal to the
   first three characters of its name (each a base character with its
   combining marks; precomposed and decomposed letters, ligatures,
   `ß`/`ss`, `ſ`, the Kelvin sign, and the Greek iota subscript U+0345, the
   one combining mark that folds to a letter, so `ᾄ` is also typed as `ᾳ`
   or `ἀ` followed by the remaining marks), at most 64. A name with more
   spellings is watched by its first two characters or its first one, and
   a name that starts with a combining mark, or that has more than 64
   spellings even of its first character, by its whole directory. Everything
   below the path, in any spelling, starts with one of them, and siblings
   sharing those characters are delivered and allowed. Three characters
   keep the busy-tree check meaningful: `/Library/LaunchDaemons` still
   watches only `/Library/Lau…`, while one character would take in
   `/Library/Logs`. The directories above a rule, and `/System`,
   `/System/Volumes` and `/System/Volumes/Data` (above every Data volume
   path), are watched as literals for rename, unlink, clone, copyfile and
   chroot only. AUTH_MOUNT does not support target-path muting, so the
   kernel delivers every mount despite the inverted muting; the extension
   passes the mount point (`f_mntonname`), what is mounted
   (`f_mntfromname`), `MNT_RDONLY`, whether it is nullfs (`f_fstypename`,
   or the event's disposition from message version 8 on) and whether it is
   APFS (`f_fstypename`), and never caches the answer. AUTH_CHROOT passes the new root and is never cached either.
   AUTH_REMOUNT is not subscribed: a remount changes how a volume already
   mounted at a point is mounted, not what the point names. A setattrlist passes its common attributes (all bits
   when it also names other attribute groups). A message with less than one
   second left before its deadline is allowed and counted.
   When rules change it selects new watch paths before releasing old ones,
   stops caching answers, and clears the ES cache; `es_clear_cache` is rate
   limited, so a refused clear is retried with backoff (250 ms doubling to
   5 s) until it succeeds, and the status reports it as pending meanwhile.
   An answer decided under the old rules is never cached after the change:
   `Respond` raises an in-flight counter before it reads the no-cache flag
   and the rules generation, and lowers it after `es_respond_*` returns;
   a rule change sets the flag and bumps the generation, then waits for the
   counter to reach zero before `es_clear_cache`. With sequentially
   consistent atomics either the change sees the answer in flight and waits
   for it, or the answer sees the flag and is not cached. This assumes an
   answer has reached the kernel when `es_respond_*` returns;
   `es_sync_client` cannot be called from the handler and is newer than the
   macOS 14 deployment target. `es_new_client` clears the cache itself,
   so a new client does not. `es_new_client` failing with NOT_PERMITTED
   (Full Disk Access missing) is reported and retried every five seconds.
   Its XPC service (`NSEndpointSecurityMachServiceName`,
   `$(TeamIdentifierPrefix)dev.linsheng.muster.fileguard.xpc`) accepts only
   `dev.linsheng.muster` signed by the extension's own team
   (`setCodeSigningRequirement`); an unsigned extension accepts nobody. For
   each message it passes Rust the peer's effective uid, that account's
   GeneratedUID (`mbr_uid_to_uuid`) and whether it is in the `admin` group
   (`mbr_check_membership`).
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
   (only the last component may be missing, so the on-disk spelling of
   every directory above is known), a path that is a symbolic link leading
   nowhere or one it cannot follow (its name exists, so it is not a name
   still to be created, and once its target appears the kernel reports the
   target's path), a block rule whose path is not on the startup disk (the
   volume of `/` or `/System/Volumes/Data`), and a subtree block rule whose
   tree contains another volume's mount point (`getfsstat`). Editing
   follows the extension's answer for the asking account; the page says
   who manages the rules, when a cache clear is pending, and, to the
   managing account only, what the last look at process roots found and
   which stored rules the extension left out, each with its settings
   (scope, mode, operations, exceptions, note) so that it can be made
   again before the next apply stores the set without it. The exceptions
   hint for a rule that blocks reading says which three operations it also
   blocks and why and, on the startup disk, which exceptions keep Time
   Machine working, what not to use instead (the Apple programs toggle, a
   general-purpose mounter) and what exempting a program that mounts
   snapshots or translocates apps exposes (see the threat model). It
   follows the rule in the editor as it was last saved, so saving says on
   the page what it turned on (those operations, when they were not
   ticked) and warns when the saved rule blocks reading on the startup
   disk without both Time Machine exceptions, or blocks reading with the
   Apple programs toggle on. A build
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
  account that manages the rules (the first administrator to apply them,
  while it is still an administrator) may change them, and only that
  account sees the event records, which name its files and programs. Other
  accounts see the rules and counters. The account is named by its
  GeneratedUID as well as its user id, because macOS gives a deleted
  account's user id to the next account created.
- Out of scope, as elsewhere in Muster: an attacker who controls Muster.app's
  identity or the managing account's session can change the rules through
  the app (Settings, or driving the app with Accessibility once granted).
  Rule changes are authorized by the app's code signature and the account,
  not by a fresh Touch ID presence; requiring presence for removals is
  future work.
- Root can unload the extension through System Settings with an
  administrator's approval, boot into Recovery, or turn SIP off. ES cannot
  stop that; the rules file itself is protected while the extension runs.
- Root can also mount another volume over the extension's directory, or
  over a protected path, while the extension is not running (an fstab
  entry read at boot, Recovery); the extension only sees mounts made while
  it runs. That is no more than unloading it. Likewise a process that
  changed its root directory before the extension started, or before the
  rule existed, keeps it: the kernel names the mount points it mounts
  (`f_mntonname`) relative to that root, so rules may not match them
  (file paths in events are absolute). Applying a set that blocks
  somewhere new refuses a block rule over the root of a process still
  running, and the whole set while the scan of process roots does not
  finish within two seconds. A root taken while the new rule's paths were
  not yet watched is found by the check repeated later (after the watch
  list is selected, and every 30 seconds), which only reports it in the
  status; nothing is refused then. A volume such a process mounted before
  it exited stays mounted under its short name. That is out of scope; only
  root can change a root directory.
- Other ways to change what a path names are closed to ordinary root:
  `pivot_root` needs launchd (pid 1) and a private entitlement,
  `graftdmg` needs `com.apple.private.vfs.graftdmg`, and `fmount` and
  snapshot mounts reach AUTH_MOUNT like `mount` (xnu source). Neither of
  the first two is subscribed.
- Signature exceptions trust the identity the kernel reports. A process
  can be made to run another team's code under its own team ID, signing ID
  and cdhash when library validation is not in force (no hardened runtime,
  or `com.apple.security.cs.disable-library-validation`, which keeps
  `CS_RUNTIME` but drops `CS_FORCED_LV`; with
  `allow-dyld-environment-variables`, `DYLD_INSERT_LIBRARIES` loads any
  library), or when it can be debugged (`get-task-allow`, as Xcode's Debug
  builds have, lets root or a debugger drive it through its task port
  without ever setting `CS_DEBUGGED`). Such processes never match those
  exceptions, which typically leaves out plug-in hosts and Debug builds;
  a path exception still names them and is correspondingly weaker. ES
  does not report entitlements, so a process that keeps library
  validation but allows DYLD environment variables is trusted: it can only
  load libraries of its own team or Apple.
- Any exception (signature or path) trusts everything the program does
  when another process asks it to. An Electron app that keeps library
  validation, as VS Code does, is trusted, yet with its `RunAsNode` fuse
  on (the default) any process can run JavaScript in it through
  `ELECTRON_RUN_AS_NODE`, `NODE_OPTIONS` or `--inspect`; interpreters,
  script hosts and apps driven by Apple events are the same. ES reports
  neither Electron fuses nor, at a file event, the environment a process
  was started with, so the engine cannot tell such a run from the app's
  own work. The settings hint warns about this.
- The Apple programs toggle, and a `signing:platform:` or cdhash
  exception naming one, trust the command-line programs macOS ships too:
  shells, `osascript`, `perl`, `cat`, `cp`, `mv`, `rm`, `find -exec`,
  `xargs`, `env`. Decisions look at the process doing the operation, not
  the one responsible for it, so any process gets through by running one
  of them, to read as well as to change protected files (`/bin/cat` out
  of, or `/bin/cp` into, a protected directory). The toggle suits rules
  where any Apple program may do what the rule blocks; the settings hint
  says so, and saving a block rule that protects reading with it on puts
  a warning on the page.
- Hard links created before a rule existed reach the same file from an
  unwatched path; creating a new hard link from a protected file to a name
  outside its rule is denied by any rule that covers it. A rule that
  protects neither linking nor creating (an audit rule that records only
  reading, say) lets a process link a file from outside into it unrefused
  and unrecorded; what is then done to the file through its outside name,
  which no rule watches (writing what a tool later stores there, or
  reading it), is neither refused nor recorded either.
- Rules match paths, not volumes. Mounting a volume over a rule's path,
  inside it or over a directory above it would make the path name other
  content, and making one of them a root would rename every path below;
  every rule refuses both (an audit rule records them) while the
  extension runs. A mount can also show a rule's files under another
  name: a snapshot of the startup disk's Data volume, or a nullfs mount
  of the rule's directory or one above it. Both count as reading the
  files (a writable nullfs mount as every operation), and a process the
  rule exempts may mount them. Nullfs needs a private entitlement that, on
  the Mac checked, only Launch Services' `lsd` holds (app translocation).
  The extension compares only the snapshot's device, failing closed on a
  device it cannot read; the Data volume's own device mounted a second
  time is not counted, because APFS refuses to mount a mounted volume
  again.
- What an exempt process mounts is not followed. While its snapshot or
  nullfs mount stays mounted, the protected files are also below its
  mount point, under paths no rule names and the watch list does not
  hold, and any process that can reach those paths reads them unseen.
  Time Machine mounts its local snapshots under
  `/Volumes/com.apple.TimeMachine.localsnapshots`, which only processes
  with Full Disk Access can enter, both to back up and while the owner
  browses backups: exempting `backupd` keeps both working, and while a
  local snapshot is mounted lets processes with Full Disk Access read the
  protected files through it. Exempting `lsd` exposes more. A translocated
  app is mounted under its user's own temporary directory
  (`$TMPDIR/AppTranslocation`, inside `/private/var/folders`), so while
  that mount exists every process of the user, and root, reads the
  bundle's protected files there without Full Disk Access. A process that
  is not exempt can bring this about itself: it opens an app inside the
  rule that is already quarantined, or sets `com.apple.quarantine` on one
  and opens it. Blocking extended attributes (not among the operations a
  rule that protects reading adds) only stops quarantining apps inside the
  rule; an app whose bundle contains the rule is above it, where setting
  an attribute is not judged. Another
  exempt backup program's own helper exposes its snapshots the same way,
  and an exempt general-purpose mounter such as `/sbin/mount_apfs` far
  more: any root process that runs it mounts a snapshot of the startup
  disk wherever and whenever it likes, and reads the files there.
  Watching what these mounts show, and judging reads there as reads of
  the files they show, was built and then removed: it depended on kernel
  behavior that cannot be tested without a live Endpoint Security client
  (when `getfsstat` stops listing a mount being unmounted, that nullfs
  shows a directory by its vnode rather than its path, what a snapshot
  mounted over another shows), and three reviews in a row found ways
  around it (see Consequences for the future work).
- A mount is judged when it is made, against the rules in force then.
  Applying a block rule that newly protects what a nullfs mount listed by
  `getfsstat` already shows is refused (Decision, item 2), but nothing
  else made earlier is looked at: a snapshot already mounted keeps
  showing the files as they were before the rule (a copy, below); a
  nullfs or snapshot mount made while the extension was not running
  keeps showing them until it is unmounted, since nothing is looked at
  when the extension starts; a nullfs mount that an exempt process made
  under a rule does not hold up applying that rule again; and an audit
  rule is never held up.
- A nullfs mount is judged by the source it names (`f_mntfromname`),
  which need not be the directory it shows: as far as xnu's source shows,
  nullfs looks the source up following symbolic links and keeps the
  string as it was given. If `lsd` resolves a quarantined app's path and
  then mounts that string, a process that swaps a component of the path
  for a symbolic link in between has a protected directory translocated
  under a name no rule matches, even with `lsd` not exempt. Whether `lsd`
  checks what it mounted is not verified. Likewise, a nullfs mount keeps
  showing its directory wherever that directory is moved, while
  `f_mntfromname` keeps the old name: a translocation made before a rule
  existed, whose directory a process then moves to the rule's path (or
  fills and renames there), is not seen when the rule is applied and
  shows the protected files until it is unmounted. This is the hard link
  made before a rule, by another route.
- A block rule that protects reading also protects creating, renaming
  and hard-linking. Without them a process could rename or link a
  protected file into a directory a nullfs mount already shows elsewhere
  (translocation keeps showing an app's directory wherever the app is
  later moved), move such a directory into the rule, or move a directory
  above the rule into one, and read the files below that mount point. An
  audit rule that records reading without those operations still records
  renaming or linking a covered file out of the rule and moving a
  directory above it (every rule records those as everything it watches),
  but not moving a mounted directory into the rule, renaming or linking
  within the rule, or the reads through the mount that follow.
- A disk image of the files, or a copy made by a process the rule lets
  read them, is a copy like any other.
- A volume other than the startup disk can still be unmounted (ES has no
  AUTH_UNMOUNT) and mounted at another path, erased, or have its raw
  device or disk image written, and its files are then under paths no
  rule names. Block rules under `/Volumes`, on any other
  volume than the startup disk, or over a tree that contains another
  volume's mount point when the rule is saved are refused; audit rules
  there record only while the volume stays where it was. The editor finds
  mount points with `getfsstat`, whose names are likewise relative to the
  root of the process that mounted them, so it can miss one mounted from
  inside a root changed before the extension started or before the rule
  existed. Following a
  volume wherever it is mounted would need volume identities in the
  rules; that is future work.
- A rule that blocks reading also refuses Time Machine's local snapshot
  mounts, which show its files, unless the process that mounts them is
  exempt; Time Machine then cannot back up from or browse its local
  snapshots, and other backup programs that mount snapshots fail the same
  way. Judging by their entitlements and symbols, that process is
  `backupd` or `backupd-helper` (both in
  `/System/Library/CoreServices/TimeMachine`, signing IDs
  `com.apple.backupd` and `com.apple.backupd-helper`, Apple platform
  binaries), which the exceptions `signing:platform:com.apple.backupd`
  and `signing:platform:com.apple.backupd-helper` exempt: those keep Time
  Machine working. The exceptions hint says so while such a rule is in
  the editor, and saving such a rule without them puts the warning on the
  page. The Apple programs toggle would keep it working too, but it lets
  any process read the files through Apple's command-line programs
  (above), so the hint and the warning say not to use it for this. Other
  backup programs that mount snapshots need an exception for their own
  helper that mounts them; like any exception it trusts that helper for
  whoever runs it, and what it mounts is not followed (above). Exempting
  a general-purpose mounter such as `/sbin/mount_apfs` instead lets any
  root process mount a snapshot wherever it likes and read the protected
  files there; the hint and the warning say not to. They also say that
  while Time Machine has a local snapshot mounted, to back up or to
  browse, processes with Full Disk Access can read the rule's files
  through it. Such a rule likewise refuses translocating a quarantined
  app inside it unless `lsd` is exempt.
- Processes in Endpoint Security's default mute set are never delivered
  (the extension inverts target-path muting, not process muting, and keeps
  that set to avoid deadlocks). Whether it contains a helper that mounts
  volumes, or writes where rules apply, is not verified.
- Paths are matched on what the kernel reports. A path the kernel truncated
  is treated as inside a subtree rule only when its prefix already is, and
  never as an exact match. Names are compared as a case-insensitive APFS
  volume compares them, with these limits: on a case-sensitive volume
  (only possible outside the startup disk, so only audit rules) names that
  differ in case or normalization are still treated as one, which records
  more than needed; other formats there treat other names as one, so an
  audit rule on them can also miss a spelling: HFS+ folds by an older
  table and ignores U+200C–U+200F, U+202A–U+202E, U+206A–U+206F and
  U+FEFF in names (Apple TN1150), and exFAT compares names by its own
  up-case table; characters newer than Unicode 17 are not folded (APFS
  on a newer macOS might); and a name with more than three combining marks
  on one character allocates while it is compared. The kernel's watch list
  is byte for byte: it covers every equivalent spelling of a rule's own
  name, while the directories above a rule must exist when the rule is
  saved (the editor checks), and a block rule then keeps them from being
  renamed or removed. A directory above a rule that is removed while the
  extension is not running, or above an audit rule, which only records
  the removal, and made again in another spelling is not watched until the
  rule is saved again.
- Kernel cache: after a rule change, answers the kernel cached under the
  old rules stay valid until `es_clear_cache` succeeds; the extension
  retries until it does, caches nothing new meanwhile, and the settings
  page says so.
- Fail open: deadlines, engine errors, a rules file that cannot be read
  (which loads as an empty set and is reported) and a stopped client allow
  every operation. A stored rule this build refuses is left out alone and
  shown, with its settings, to the managing account; the others stay in
  force. A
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
  its path, removing them while empty, moving or hard-linking a covered
  file out of it, renaming onto or exchanging data with a covered file,
  and changing only the spelling of a covered name; a rule that protects
  reading or cloning also refuses clones and copies of those directories.
  While the extension runs, every rule keeps every process from mounting a
  volume over its path, inside it or above it, and from making any of
  those directories (`/` excepted) its root directory; a root taken
  before the extension started or before the rule existed is kept. When
  its process is still running, applying a block rule over it is refused,
  and so is applying a set with a block rule at a new path or scope while
  the scan of process roots cannot finish within two seconds (the message
  names the process it hangs on and the network volumes, and says to
  disconnect or force-unmount the unresponsive one or restart the
  extension, since ending the process does not help). Any other set is
  applied without the scan, because whether a block rule refuses a root
  depends on its path and scope alone, so removing or relaxing protection
  never waits for it; the settings page reports a root found later.
  Applying a block rule that newly protects what a nullfs mount already
  shows elsewhere (usually a translocated app) is refused until that
  mount is gone; the message says to quit the app, helpers included
  (logging out or restarting removes a mount that stays).
  Siblings whose names share the first three
  characters of a rule's name, in any equivalent spelling, reach the
  extension too; they are allowed and, for opens, cached.
- A rule that blocks reading refuses mounting a snapshot of the startup
  disk to every process it does not exempt, which stops Time Machine's
  local snapshots and other backup programs that mount snapshots, and
  refuses translocating a quarantined app inside it unless `lsd` is
  exempt; a rule that protects any operation refuses a writable nullfs
  mount of its files. The threat model names the processes to exempt; the
  settings hint names Time Machine's programs while such a rule is in the
  editor, says other backup programs need their own snapshot helper
  exempt, and says not to use the Apple programs toggle or a
  general-purpose mounter instead; the page warns when such a rule is
  saved without Time Machine's programs, or with the toggle on. What an
  exempt process mounts is not followed: while it stays mounted the files
  can be read below its mount point, with Time Machine by processes with
  Full Disk Access while a local snapshot is mounted (backing up or
  browsing), and with `lsd` by any process of the translocated app's user.
  The threat model, the hint and the warning say so.
- A block rule that protects reading also protects creating, renaming and
  hard-linking, so it refuses saving new files into its tree and renaming
  or linking files there; stored rules gain these operations when the
  extension loads them, the editor shows them, and saving a rule that
  gains them says so.
- A stored rule this build refuses, such as one directly under `/Users`
  that an earlier build accepted, or one under `/private/var/folders`, is
  left out when the extension starts while the others stay in force, and
  the settings page shows it with its settings to the managing account,
  saying that the next apply stores the set without it.
- Future work: follow snapshot and nullfs views of protected paths, with
  live ES testing.
- Signature exceptions no longer match programs that disable library
  validation or allow debugging, such as many plug-in hosts and Debug
  builds; the settings hint says so, and those programs need a path
  exception. The hint also warns that an exception trusts whatever the
  program runs for others (Electron apps with `RunAsNode`, interpreters,
  scriptable apps), and that the Apple programs toggle lets any process
  read or change protected files through shells and file utilities.
- `muster-fileguard` depends on `unicode-normalization` (already in the
  workspace lock) and carries a generated case-folding table; both must
  move to a new Unicode version together, which a compile-time assertion
  enforces.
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
  watch prefixes over busy trees, names watched by a whole busy directory,
  block rules under `/Volumes` and system trees spelled in other cases,
  operation mapping including `O_TRUNC`
  opens and setattrlist attributes, matching, name equivalence (folding
  table, canonical caseless match, every equivalent spelling starting
  with a watch prefix, every character with an iota subscript however its
  marks are typed), rename and hard-link escapes, renames onto and
  exchanges with covered files, moving, removing and cloning directories
  above a rule, mounts over, inside and above a rule, roots inside and
  above a rule, snapshot and nullfs mounts with their exceptions, nullfs
  sources the engine cannot place, snapshot names that fail closed, the
  operations a block rule that protects reading adds and every way of
  bringing its files under a mount elsewhere they refuse (renaming the
  mounted directory into the rule; renaming, linking, cloning or copying
  a file into that directory; moving a directory above the rule into
  it), what an audit rule that records
  reading lets pass, stored sets loaded leaving out only the rules now
  refused, each returned as it was stored), busy trees, paths under
  `/private/var/folders`, a home's
  `Library`, paths directly under `/Users` (`/Users/Shared` in either
  case) and root's home, exemptions including
  the code-signing flags measured on a Mac for plain hardened runtime,
  `disable-library-validation`, `get-task-allow` and library validation
  without hardened runtime, caching, who may manage the rules including a
  demoted owner and a reused user id, status format),
  `muster-fileguard-ffi` (store round trip, atomic apply, the managing
  account and its record, records hidden from other accounts, a record
  decided under the previous manager's rules, a mount, a chroot and a
  nullfs mount through the C ABI, a snapshot of this Mac's own startup
  device, the exposure the threat model documents (`lsd`'s translocation
  and `backupd`'s snapshot allowed, others' refused, reads below their
  mount points not judged and not in the watch list), which sets block
  somewhere new and which operations they newly block, a nullfs mount
  that already shows what a set newly blocks (refused for reading under a
  read-only mount and for anything under a writable one, an unplaced
  source included; not for audit rules, other sources, a rule that only
  protects writing under a read-only mount, or a set that blocks nothing
  new; applied once it is gone), a rule over a fake process root refused
  at apply and a relaxed set applied meanwhile, a root taken after apply
  reported in the status to the managing account only, a scan of process
  roots that hangs
  (an apply that blocks somewhere new waits about two seconds and is
  refused naming the process and the network volumes, with the remedy,
  the rules in force stay, sets that block
  nowhere new are applied meanwhile, no second scan starts, and checks
  work again once it finishes), a stored rule now refused left out and
  returned as it was stored to the managing account only while the rest
  is enforced, and gone once a set is applied, broken
  files, event ring, the C layout and the constants the header repeats),
  and `muster-app-core`
  `file_guard` (install states, editor validation including missing
  folders, other volumes, symbolic links to nowhere and volumes mounted
  inside a blocked tree, rules managed by another account, a pending cache
  clear, a process root and stored rules left out (with their settings,
  or as stored when unreadable) in the status for the managing account
  only, an extension left by another build, apply, polling, the guards,
  the snapshot exceptions, what not to use instead and the exposure in the
  exceptions hint, and the message on the page when saving turns on the
  guards, or saves a rule that stops Time Machine or blocks reading with
  the Apple programs toggle on). The
  name equivalences in the tests (`ß`, `ſ`, the Kelvin sign, `ﬁ`, NFD,
  Hangul jamo, dotted and dotless `i`, `ᾄδω`, `ᾨδεῖον` and `ᾠδαί` with
  the iota subscript typed in other orders) were also checked by creating
  files on this Mac's APFS startup disk. The entitlements named in the
  threat model (`lsd`'s nullfs entitlement, the snapshot entitlements of
  `backupd` and `backupd-helper`) were read with `codesign`.
- Builds: `cargo clippy` for the touched crates, `swift build --product
  MusterDev`, the MusterUI package for the iOS Simulator, an unsigned
  `xcodebuild -target MusterFileGuard` (`CODE_SIGNING_ALLOWED=NO`), the
  header and the extension's `main.m` compiled by clang
  (`-fsyntax-only -Wall -Wextra`), `xcodebuild -showBuildSettings` confirming which
  entitlements file each `MUSTER_FILEGUARD` value selects, and the embed
  script run by hand in both modes.
- Not verified: signing with the ES entitlement and profiles, notarization,
  activation and approval, Full Disk Access, the live ES client's verdicts
  and deadlines, XPC between the signed app and extension (including the
  peer's uid, GeneratedUID and admin membership), the target-path mute
  semantics for multi-path events and for literal ancestors on a real
  kernel, that AUTH_MOUNT is delivered despite inverted target-path muting
  and reports the mount point in `f_mntonname` as described, the form of
  `f_mntfromname` for a snapshot and a nullfs mount, `MNT_RDONLY` and the
  disposition in the event, which process mounts Time Machine's local
  snapshots and translocated apps, that only processes with Full Disk
  Access can enter Time Machine's snapshot mount point, that APFS refuses
  a second mount of the mounted Data volume, that AUTH_CHROOT is
  delivered for watched prefixes and literals, that root reads every
  process's root directory with `proc_pidinfo` (`pvi_rdir` empty for a
  process that never changed it), how long that takes and which process
  a hung read stops at, which directory `dirhelper` makes its root when
  it cleans (an account's `T`, its `C`, or the account's directory), that
  `getfsstat` lists a translocated app's nullfs mount with the app's
  directory as `f_mntfromname` and whether quitting the app unmounts it,
  that a nullfs mount's `f_mntfromname` names the directory it shows (a
  symbolic link swapped into the source path while `lsd` mounts it), that a
  spelling-only rename arrives as a rename onto an existing file, how
  `renamex_np` with `RENAME_SWAP` is reported, that `es_respond_*` has
  handed the answer to the kernel when it returns, `es_clear_cache`
  throttling and its retry, and the full MusterMac and MusterMacFileGuard
  builds. These need the entitlement grant and a test Mac; record the
  evidence here when they run.

The standard macOS installer selects the shared MusterMac scheme. A clean checkout must declare it alongside the opt-in MusterMacFileGuard scheme. The ordinary scheme builds the app with its default signing settings.
