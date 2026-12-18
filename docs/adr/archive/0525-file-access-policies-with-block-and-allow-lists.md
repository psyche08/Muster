# ADR 0525: File access policies with block and allow lists, a process tree, and MSanta's policy as the default

- Date: 2026-12-17
- Status: Superseded by [ADR 0023](../0023-file-protection.md) on 2026-12-18 (was: Accepted; source verified, device check pending)
- Domain: file-protection
- Related: [0378](0378-endpoint-security-file-protection.md), [0501](0501-desk-fixes-and-file-access-policy-profile.md), [0522](0522-policy-before-extension-and-team-refusal-rules.md) (its rule shape, default policy and new-rule form are replaced here), [runtime §3.3](../../architecture/runtime.md#33-process-model)

## Context

The owner protects the same folders with MSanta's file access policy and
with Muster's file protection, and asked for Muster's to work the same way.

- **One rule, one path, one list.** An ADR 0522 rule protected one path
  and either stopped only the processes it listed or stopped everyone
  except its exceptions. MSanta's Policy Center edits a *policy*: several
  protected paths, a block list that wins, an allow list, and a choice for
  every other process.
- **No process tree.** MSanta names a process by its own identity or by
  any process above it ("anywhere in the process tree"). A terminal's
  shell, `rm` or `cp` is then judged by the terminal that started it.
  Muster looked only at the process that touched the file, so a rule
  could not stop `rm` started by an agent without also stopping `rm`
  started by Finder.
- **Default.** ADR 0522's default policy listed nobody, so a new install
  protected nothing until the owner typed team IDs. The Mac the owner
  compares against already holds a reviewed MSanta policy.
- **Operations.** The editor listed every operation, expanded, with
  reading off by default for some rules.

## Decision

1. **Rules** (`muster-fileguard`, stored format version 2).
   - `Rule` gains `policy` (a name), `disabled`, `others` (`block` or
     `allow`), and `refused` and `allowed` lists of `Listed` entries. An
     entry is an ADR 0378 identity (`team:`, `signing:`, `path:`,
     `cdhash:`) with an optional `tree:` prefix.
   - Rules with the same non-empty `policy` and the same settings are one
     policy (`Rule::same_policy`); the settings page edits them as a whole.
   - Version 1 sets are converted on reading: a rule with `refused` becomes
     `others: allow` with that block list, any other one `others: block`
     with its exceptions as the allow list. They are written back as
     version 2 by the next apply.
   - A rule that is disabled, or lets everyone through with an empty block
     list, is inert (`Rule::inert`): it is not compiled, so nothing is
     watched for it.
   - An identity may be in only one of a rule's two lists.
2. **Decision** (`engine.rs`), as MSanta decides.
   - The block list is matched by what a process claims; the allow list
     by what its signature proves, as ADR 0522 set out.
   - From the process that touches the file towards launchd, the closest
     process an entry names decides, and the block list wins at the same
     depth. The accessor is matched by every entry, an ancestor only by
     `tree:` entries. A process no entry decides gets `others`.
   - A rule with a `tree:` entry stops a process whose ancestry the tree
     does not know, as MSanta does.
3. **Process tree** (`lineage.rs`, `muster-fileguard-ffi`, `main.m`).
   - The extension starts a second Endpoint Security client for
     `NOTIFY_FORK`, `NOTIFY_EXEC` and `NOTIFY_EXIT` once a rule in force
     has a `tree:` entry, then fills in the running processes from the
     process table (pid, parent, and the identity `csops` reports).
   - Processes are keyed by pid and pid version. A process that exited
     stays while a process it started is alive. The tree holds at most
     32,768 processes and walks at most 64 ancestors.
   - A client that cannot start is retried every 30 seconds.
4. **Settings page** (`muster-app-core::update::file_guard`, Swift).
   - `FileGuardRuleView` is one policy: name, enabled, paths (each exact
     or a path prefix), block list, allow list, others, Apple platform
     binaries, operations, audit, note, and a title and summary for the
     list.
   - The editor is laid out like MSanta's Policy Center: protected files
     and folders, *Block list (highest priority)*, *Allow list* with
     *Anywhere in process tree* or *Direct accessor* per entry, *Other
     processes*, and pickers for files, folders, apps and executables. An
     app's team ID is read from its signature; an unsigned one is named by
     its executable's path.
   - A new policy has every operation on, reading included. The operation
     list is folded and shows how many are on; it opens itself when the
     operations are what the core refused.
   - Saving checks the whole policy and replaces its rules in place, keeping
     their ids. A policy needs a path, and two policies cannot share a
     name.
5. **Import** (`import.rs`, `FileGuardAction.IMPORT`).
   - It reads an MSanta consumer policy (schema versions 1 to 4, as the
     Policy Center saves and exports it) or a Muster rule set. Each MSanta
     policy becomes one rule per protected path, keeping both lists, their
     process-tree scope and the choice for other processes.
   - What Muster cannot express (an `ancestor` condition, or a process
     named by fields no single entry combines) is left out and named on
     the page, as is a path that is missing on this Mac or that a rule may
     not hold (another volume, a dangling link).
   - A path under a home folder whose account does not exist here is moved
     to this account's home.
   - Imported policies replace draft policies with the same name and rules
     at the same place. The result is a draft until the owner applies it.
   - The page offers *Import from MSanta on this Mac* when
     `~/Library/Application Support/MSanta/consumer-policy.json` exists,
     and *Import Policy File…* for any file.
6. **Default policy.** When the page would show the default (no extension,
   or an extension with no rules and no forced profile), it imports this
   Mac's MSanta policy and says so. Only when there is none, or none of it
   can be used here, does it fall back to ADR 0522's inert rules for
   `~/.claude` and `~/.codex`.
7. **Contract.**
   - `FileGuardRuleView` drops fields 2, 3, 6, 10 and 11 (path, subtree,
     allowed, refuse_listed, refused) and gains `name`, `enabled`, `paths`,
     `block`, `allow`, `others_blocked` and `title`, with the new messages
     `FileGuardPathView` and `FileGuardIdentityView`.
   - `FileGuardAction` gains `IMPORT` and `data`; `FileGuardView` gains
     `import_local_label` and `others_hint`. `editor_field` names `name`,
     `paths`, `operations`, `block`, `allow` or `note`.
   - The Swift bindings are regenerated with the pinned generator. The
     HarmonyOS bindings are not, as ADR 0522 explains: no HarmonyOS screen
     uses file protection.

## Alternatives

- **Keep one rule per path and add lists to it.** The page would show the
  same lists once per path, and editing a policy would mean editing each
  rule alike. Grouping rules by policy keeps the engine's per-path rules
  and gives the owner MSanta's unit of editing.
- **Store policies instead of rules.** It would change the extension's
  store and the profile format for no gain in what is enforced; a policy
  is still evaluated path by path.
- **Read the process tree from the process table on each event.** It costs
  a system call per ancestor on the decision path and loses processes
  whose parent has exited. The notifications keep the tree current at the
  cost of a second client.
- **Fail open when the ancestry is unknown.** A process started before the
  tree, or by a parent it lost, could then pass a block list by having no
  known parent. MSanta stops it; so does Muster.
- **Ship the owner's MSanta policy as the default.** The repository is
  public and the policy names the owner's paths and tools. Reading the
  policy on the Mac it protects gives the same result without either.
- **Import Santa's `faa-policy.plist`.** It is a rendering of the same
  MSanta policy with less information (no policy names, no process-tree
  scope for some entries), and reading it needs a property-list parser
  this crate does not have. MSanta's own JSON is the source.

## Consequences

- The page edits what MSanta edits, and a Mac with MSanta starts from the
  policy it already enforces. A Mac without it starts as before.
- `tree:` entries cost a second Endpoint Security client, a mutex on the
  decision path while such a rule is in force, and memory for up to
  32,768 processes.
- Rules saved by this build are version 2; an earlier build reports them
  as an unsupported version and enforces nothing until it is updated.
- An entry MSanta can express and Muster cannot is dropped on import, and
  the page says which.

## Verification

- Source and tests: `cargo test -p muster-fileguard` (81 passed),
  `cargo test -p muster-fileguard-ffi` (21 passed) and `cargo test -p
  muster-app-core --lib file_guard` (30 passed). They cover version 1
  conversion, list precedence by depth, `tree:` entries with known and
  unknown ancestry, an ancestor trusted by its own signature, the process
  tree's fork, exec, exit and backfill, editing a policy with several
  paths as one, importing an MSanta policy (including entries and paths
  left out and a home folder moved), and the default taken from a local
  MSanta policy.
- Builds: `swift build --target MusterUI`; `clang -fsyntax-only` on the
  extension's `main.m`. `cargo fmt --all --check`, `cargo clippy` (no new
  warnings), `scripts/check-i18n.py` (no problems in the changed files).
- Signing, installation and runtime on a Mac with MSanta: pending. The
  extension's process-tree client has not run on a device yet.
