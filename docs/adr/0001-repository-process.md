# ADR 0001: Repository process

- Date: 2026-12-18
- Status: Accepted
- Domain: repo-process
- Fact document: [AGENTS.md](../../AGENTS.md)
- Related: [ADR 0002](0002-network.md), [ADR 0021](0021-updates-and-distribution.md)

## Context

This record covers how work enters the repository: decision records, branches
and landing, continuous integration, builds, tests, public content and the
shape of the documentation. AGENTS.md states the rules an agent or developer
follows day to day; this record says why they hold.

By 2026-12-18 the repository held 534 numbered records. Most recorded one fix
or one release, and a single decision was often spread across a chain of
superseding records. A reader could not tell which text was in force. The
records were consolidated into one record per domain, and this record replaces
the policy that produced the chain.

This record consolidates the archived records listed under "Records it
replaces". §8 also keeps two lasting rules from release records, which are
summarized in [docs/RELEASES.md](../RELEASES.md) and archived under their old
numbers.

## Decision

### 1. Decision records

- A decision about architecture, security, a protocol, a permission or
  authorization policy, or a cross-platform boundary needs a decision record
  in `docs/adr/`, in the same pull request as the change. (new)
- A change that makes no such decision needs no record: a pure bug fix, a
  test, documentation, a refactor or a version bump. Each such commit carries
  the trailer `ADR: none — <reason>`, with a non-empty reason, in the trailer
  block beside `Co-Authored-By`. (new)
- `scripts/check-adr.sh <base>` enforces both halves. It passes when the
  branch adds, changes or renames a record directly under `docs/adr/`, or
  when every non-merge commit on the branch carries the trailer. Records in
  `docs/adr/archive/`, the index and the template do not count. Renames
  count because git reports a renumbering as a rename. (new; rename rule was
  0025)
- There is one record per domain. Each record has a `- Domain:` tag and one
  fact document. The fact document is the single source of truth for the
  domain's current state; the record holds the decisions and their reasons.
  `docs/adr/README.md` lists only records in force, grouped by domain. (new)
- A later change on a subject a record covers amends that record. It rewrites
  the record's sections so they state the decision in force, and adds a dated
  entry under `## Amendments`: what changed, why, and how it was verified. A
  new number is taken only for a subject no record covers. (new)
- A replaced record moves to `docs/adr/archive/` with its old number and text.
  Its Status line names the record that replaced it. Archived files are not
  edited after that. (new)
- Release records go to [docs/RELEASES.md](../RELEASES.md), not to decision
  records. (new)
- Numbering restarted at 0001 on 2026-12-18. Archived numbers are not ADR
  numbers any more. Live text cites the current record ("ADR 0004"). A precise
  reference to an archived record says "archived ADR 0436 §10" and links
  [docs/adr/archive/](archive/). Old citations in code and documentation were
  rewritten to the new numbers. (new)
- This policy supersedes two earlier rules: that every repository change
  needs a record, and that a changed decision gets a new superseding record
  instead of an edit. (was 0001)

### 2. Branches, worktrees and landing

- The primary checkout stays on `main`. Each session works in its own linked
  worktree, on a new branch started from `origin/main`. (was 0155)
- Finished work lands in the same turn, by direct commands from the
  worktree: `scripts/check-adr.sh origin/main`; push; a pull request with an
  English title and description; `gh pr checks <number> --watch`;
  `gh pr merge <number> --merge`; delete the remote branch;
  `scripts/worktree-gc.sh`. There is no wrapper script. (was 0155)
- Pull requests merge with a merge commit. Worktrees and branches are never
  removed by hand. `scripts/worktree-gc.sh` removes only worktrees that are
  clean, landed, unused and idle. (was 0155)
- A registered worktree that cannot report its git directory is kept, with
  the reason `registered, but not a readable worktree`, and the sweep goes on
  to the others. A worktree whose directory is gone is left to
  `git worktree prune`. (was 0118)
- `main` is protected by a hosted ruleset. Every update, the owner's
  included, goes through a pull request. There are no bypass actors, no force
  pushes and no deletion. No reviewer and no status check is required: no
  reviewer is available, and path filters leave many pull requests without a
  check (§3), so a required check would block them. The rule lives in the
  hosting service, not in the tree. (was 0059; amended 2026-12-20)
- Small changes follow the execution defaults in AGENTS.md: narrow reads, the
  smallest coherent fix, verification chosen in advance, and bounded waits.
  Scope grows only on evidence, and the reason is said first. The defaults
  waive none of the gates above. (was 0071)

### 3. Continuous integration

- `.github/workflows/muster.yml` has `workflow_dispatch`, so CI can be asked
  to run against any ref, whatever its path filters match. (was 0013)
- "No checks reported" means CI did not answer. It is never reported as a
  pass. (was 0013, 0155)
- Hosted GitHub Actions is enabled. The repository is public, and standard
  hosted runners are free for a public repository, so its runs do not draw on
  the owner's included allowance. Workflows run on pull requests, on pushes to
  `main` and on demand, not on pushes to session branches. A newer push to a
  pull request cancels the run it replaces; each push to `main` and each
  manual run keeps its own. Local checks proportional to the change still run
  before a pull request opens, and reports say which local and hosted checks
  ran. macOS jobs run on `macos-latest`, not a pinned image: GitHub cancels
  a retired image's jobs without failing them, so a pinned image goes quiet
  instead of red. The Swift job pins `ubuntu-24.04` while `setup-swift`
  refuses the newer image. (was 0016, 0023; amended 2026-12-20)
- The Linux job keeps the full test suite, strict lints and the network
  namespace acceptance. It sets `CARGO_PROFILE_DEV_DEBUG=0`,
  `CARGO_PROFILE_TEST_DEBUG=0` and `CARGO_INCREMENTAL=0` for the job only, so
  disposable artifacts fit the runner's disk. The namespace script gets them
  through `sudo -E`. Apple-only Swift dependencies carry macOS and iOS
  platform conditions, so the Linux Swift tests can build. (was 0011)
- `main` passes `cargo fmt --all --check` and clippy with warnings denied.
  Findings are fixed in code. A local `#[allow]` with a comment is used only
  where the lint's premise does not hold. The workspace MSRV is 1.85. (was
  0459)

### 4. Builds

- Every consumer of Cargo output reads `$CARGO_TARGET_DIR` when it is set and
  non-empty, and the workspace's `target/` otherwise. Xcode uses the project
  settings `MUSTER_CARGO_TARGET_DIR` and `L4FORWARDER_CARGO_TARGET_DIR` from
  `project.yml`. Android passes `-DMUSTER_CARGO_TARGET_DIR` to CMake on every
  configure. The HarmonyOS FFI build pins the in-repo directory, because
  DevEco's CMake does not inherit the shell. (was 0140)
- The workspace `[profile.dev]` sets `debug = "line-tables-only"`, and the
  test profile inherits it. Backtraces keep file and line. A developer who
  needs full debug information sets `CARGO_PROFILE_DEV_DEBUG=full` for that
  build. The release profile keeps `debug = 1`. (was 0186)
- `addons/remote-desktop/build-host.py` keeps pinned, checksummed downloads in
  `$MUSTER_BUILD_CACHE/downloads` when that variable is set. Every archive is
  verified against its pinned SHA-256 on each use, and a new download is
  staged and renamed into place, so concurrent checkouts share it. Extracted
  sources and build trees stay per checkout. (was 0348)
- The Rust workspace builds and tests on Windows. Tests that reach a desktop
  endpoint use the local transport. Tests of Unix-only plugins and file modes
  compile only on Unix. (was 0357)
- `rusty-leveldb` is built without its default features in application
  builds, so HarmonyOS links the in-memory backend. Its `fs` feature is a
  development dependency for the disk-backed test. (was 0334)

### 5. Tests

- A test waits for the event it needs, not for elapsed time. A bounded wait
  turns a hang into a failure and is never used as a pause. Tests that depend
  on timing run on paused Tokio time (`start_paused`). Recovery helpers assert
  convergence within their deadline, not a single moment. (was 0014, 0380,
  0385)
- Tests do not raise the thread stack. No test, Cargo configuration or script
  sets `RUST_MIN_STACK`. Large daemon futures are boxed where they are
  awaited. Task-local wrappers are plain functions that return Tokio's
  `TaskLocalFuture`, so the wrapper does not double the future's size. (was
  0226, 0381)
- Paired Agent acceptance cases live with the
  [test harness](../../tests/harness/README.md). A focused Rust regression
  runs during development, the CLI case across installed peers, and the AX
  cases against dedicated native conversations. Each case records the
  viewer's action, the host's identity and the provider-side effect, with
  fresh markers and stable session IDs. (was 0370)
- A paired fixture directory is validated with the host's path syntax, taken
  from the host's device information. It must be absolute, and its last
  component must match the test marker. The host's spelling is kept on the
  wire. (was 0400)
- The installed iOS app can be driven remotely through `MusterRemoteDebug`, a
  UI-test bundle with no target application. It drives whatever build of
  `dev.linsheng.muster` is installed. Its one test serves HTTP on the phone's
  `127.0.0.1` and requires a bearer token of at least 32 characters, compared
  in constant time. The client,
  `src/native/apple/MusterApp/scripts/ios-remote-debug.py`, uses the Python
  standard library and reaches a phone through usbmuxd. (was 0396)

### 6. Public content and repository hygiene

- The tree is sanitized for publication. Examples and fixtures use synthetic
  identities, hosts, tasks and devices. Public product identifiers, the
  repository URL, release hashes and public verification keys stay. Service
  host names come from private build settings, as
  [PUBLIC_CONTENT.md](../PUBLIC_CONTENT.md) lists. Deployment access comes
  from private configuration. `python3 scripts/check-public-content.py` runs
  before committing source or documentation. (was 0022)
- The repository started as one root commit of sanitized tracked files. The
  earlier repository and its history stay in a private archive and are never
  pushed here. A bootstrap manifest binds the root tree.
  `src/muster/deploy/desktop/verify-release-ancestry.py` accepts a historical
  release and version pair only from that verified ledger; later releases
  need real commit ancestry. (was 0023)
- `.gitignore` ignores loose credential material wherever it sits: the
  existing credential block plus `*.p7b`, `*.cer`, `*.certSigningRequest`,
  `*.password`, and `/.multica` at the root. This is a guard, not a place to
  keep credentials. (was 0025, 0119)

### 7. Documentation

- Long reference documents use progressive disclosure.
  [ARCHITECTURE.md](../ARCHITECTURE.md) is an entry page with a map to the
  parts in [docs/architecture/](../architecture/). Section numbers survive
  moves, so old section references still resolve. (was 0082)
- A reference document states current behavior. Dated verification evidence
  goes to [docs/validation/](../validation/), and release records go to
  [docs/RELEASES.md](../RELEASES.md). (was 0082, amended by this record)

### 8. Compatibility with installed builds

- A protobuf field number that an installed build has used keeps its meaning.
  It is never changed or given to another field. When two branches claim the
  same number, the one that was installed keeps it and the other takes a new
  number. A clash that reaches an installed build gets a wire regression
  test, such as
  `installed_native_creation_and_new_confirmation_have_distinct_tags` in
  `muster-proto`. (was 0050, 0067)
- A removed field's number and name are marked `reserved` in the `.proto`
  file, so neither can be given out again. (new; matches existing practice
  in `muster.proto`)
- `src/muster/deploy/desktop/release-fingerprints.txt` lists exact strings
  that a release daemon must contain, each standing for a fix a release
  shipped; `verify-release.sh` refuses a build without one. A change that
  rewords such a message updates its line in the same change, to a tail that
  the new text carries and nothing else produces. (was 0138)

## Alternatives

- Keep a record for every change. Rejected: it produced hundreds of fix and
  release records, and the decision in force had to be pieced together from a
  chain of them. The commit trailer keeps the reason for skipping a record
  visible.
- Keep superseding records instead of amendments. Rejected for the same
  reason. Git keeps earlier text, and the Amendments section keeps the dated
  history in the record a reader opens.
- Keep the old numbers for the new records. Rejected: a domain record is a new
  document, and numbers from 0001 keep the live index short. The cost is that
  archived and live numbers overlap, so archived citations must say so.
- A landing wrapper script. Removed at the operator's request: it merged
  when CI did not answer, and one failing step stopped the whole landing.
  Direct commands show which step failed. (was 0155, 0013)
- Keep hosted Actions off to stay within the allowance. Reversed on
  2026-12-20: the private archive spent the allowance, and runs in this public
  repository do not draw on it. (was 0016)
- Self-hosted runners on the owner's Macs. Not used while the repository is
  public: a fork's pull request could run its code on a machine with access to
  the owner's devices.
- Keep running on pushes to session branches. Rejected: each pull request ran
  twice, once for the push and once for the pull request.
- A required reviewer on `main`. Rejected: no reviewer is available, so it
  would block every pull request. (was 0059)
- Raise `RUST_MIN_STACK` for tests. Rejected: it hides the problem in tests
  only, while a debug daemon runs the same paths on 2 MiB Tokio worker
  threads. (was 0226, 0381)

## Consequences

- A pull request shows hosted checks only when it touches a workflow's paths.
  One that touches none shows no checks, which is still not a pass. Local
  verification stays the gate before a pull request opens, and reports say
  which local and hosted checks ran.
- Hosted runs are free only while the repository is public and its jobs use
  standard runners. Making it private again, or moving a job to a larger
  runner, draws on the owner's allowance again, mostly through the macOS jobs.
- The trailer rule depends on discipline: a commit can claim "none" for a
  change that does make a decision. Review catches that, not the script.
- Archived and live numbers overlap. A bare "ADR 0013" means the current
  record, never the archived one.
- The branch ruleset and the Actions setting are hosted state. Nothing in the
  tree proves them; read them back from the hosting service.
- The public-content check reads tracked UTF-8 text only. It does not read Git
  history, images or hosted surfaces. The private archive must stay private.
- Some records filed under this domain also changed product behavior. Those
  parts belong to other records: the direct-path cooldown, unreachable-member
  logging, pairing joins and transport stall forgiveness to
  [ADR 0002](0002-network.md); the missed-question explanation to
  [ADR 0006](0006-accessibility-control.md).

## Verification

- `scripts/check-adr.sh origin/main` on each branch.
- `python3 -m unittest discover scripts/tests`: `test_public_content.py`,
  `test_worktree_gc.py`, `test_release_ancestry.py` among them.
- `python3 scripts/check-public-content.py` on the tree.
- `cargo fmt --all --check` and `cargo clippy --workspace --tests` with
  `RUSTFLAGS=-D warnings`, in `src/muster`.
- iOS runner: `src/native/apple/MusterApp/scripts/tests/test_ios_remote_debug.py`
  and the `MusterRemoteDebug` scheme.
- `cargo test -p muster-proto` runs the wire regression tests;
  `verify-release.sh` checks every fingerprint line against a release daemon.
- Open: the hosted ruleset on `main` and the Actions setting are not read
  back by any check. Linux and Windows clippy were not rerun after the
  lint cleanup.

## Records it replaces

| Archived | Title | Outcome |
|---|---|---|
| [0001](archive/0001-require-adr-for-changes.md) | Require an ADR for every repository change | Reversed by this record: §1 |
| [0011](archive/0011-linux-ci-artifact-budget.md) | Keep Linux CI within platform and storage limits | In force: §3 |
| [0013](archive/0013-ci-must-be-askable.md) | CI has to be runnable on demand, and "no checks" is not a pass | In force: §3; keeping Actions enabled reversed by 0016 |
| [0014](archive/0014-recovery-test-races.md) | Fix the recovery tests' own races | In force: §5 |
| [0016](archive/0016-suspend-hosted-actions-budget.md) | Suspend hosted Actions when the owner exhausts the budget | In force: §3 |
| [0022](archive/0022-sanitize-current-public-tree.md) | Sanitize the current source and documentation for publication | In force: §6 |
| [0023](archive/0023-bootstrap-sanitized-repository.md) | Bootstrap a sanitized repository with one commit | In force: §6 |
| [0025](archive/0025-ignore-the-scheduler-token-in-the-working-tree.md) | Ignore the scheduler token that sits in the working tree | In force: §1, §6 |
| [0059](archive/0059-first-public-apple-release.md) | First public Apple release and pull-request-only main | In force: §2 (protected `main`); the 1.1.2 release is a release record |
| [0071](archive/0071-small-change-execution.md) | Bound the execution cost of small changes | In force: §2 |
| [0082](archive/0082-progressive-architecture-documentation.md) | Progressive disclosure for long reference documents | In force: §7; release records amended by this record |
| [0114](archive/0114-restore-unlanded-1-0-21-field-fixes.md) | Restore two 1.0.21 field fixes that never landed | Fix record: no process decision; its behavior belongs to ADR 0002 and ADR 0006 |
| [0118](archive/0118-sweep-past-an-unreadable-worktree.md) | Sweep past a worktree that cannot answer for itself | In force: §2 |
| [0119](archive/0119-ignore-loose-credential-files.md) | Ignore the credential file types the fleet actually keeps loose | In force: §6 |
| [0140](archive/0140-resolve-cargo-output-through-cargo-target-dir.md) | Resolve Cargo output through CARGO_TARGET_DIR | In force: §4 |
| [0155](archive/0155-remove-finish-session-script.md) | Remove the finish-session landing script | In force: §2, §3 |
| [0186](archive/0186-dev-builds-keep-line-tables-only.md) | Dev builds keep line tables only | In force: §4 |
| [0217](archive/0217-transcript-view-initializers-internal.md) | Keep the transcript views' memberwise initializers internal | Fix record: no lasting decision |
| [0226](archive/0226-task-local-scopes-are-plain-functions.md) | Task-local scopes are plain functions, not async fns | In force: §5 |
| [0334](archive/0334-harmony-leveldb-link.md) | Link the in-memory LevelDB backend in application builds | In force: §4 |
| [0348](archive/0348-shared-download-store.md) | Keep pinned build downloads in a store shared across checkouts | In force: §4 |
| [0357](archive/0357-windows-workspace-validation.md) | Build the Rust workspace on Windows | In force: §4 |
| [0370](archive/0370-paired-agent-acceptance-harness.md) | Keep paired Agent acceptance cases with the test harness | In force: §5 |
| [0380](archive/0380-pairing-under-load-and-flaky-tests.md) | Make pairing robust to load and fix three flaky tests | In force: §5 (tests); the pairing join belongs to ADR 0002 |
| [0381](archive/0381-box-large-daemon-futures.md) | Box large daemon futures so tests do not overflow the stack | In force: §5 |
| [0385](archive/0385-tests-and-transport-under-starvation.md) | Synchronize flaky tests on events and forgive local stalls in the transport | In force: §5 (tests); stall forgiveness belongs to ADR 0002 |
| [0396](archive/0396-remote-debug-runner-for-ios.md) | Drive the installed iOS app remotely with an XCUITest runner | In force: §5 |
| [0400](archive/0400-paired-host-path-validation.md) | Validate paired test directories on the host platform | In force: §5 |
| [0459](archive/0459-main-passes-clippy-and-rustfmt-again.md) | Main passes clippy and rustfmt again | In force: §3 |
| [0460](archive/0460-windows-reader-tests-scroll-with-the-scroll-bar.md) | Windows reader tests scroll the plain-text reader with its scroll bar | Fix record: no lasting decision |

The release records [0050](archive/0050-paired-release-1-0-94.md),
[0067](archive/0067-paired-release-1-1-4.md) and
[0138](archive/0138-paired-release-1-1-22.md), superseded by
[docs/RELEASES.md](../RELEASES.md), are the source of §8.

## Amendments

### 2026-12-29 — Private service hosts

Keep service DNS names out of the source tree. Use private build settings,
reserved example domains and rendered deployment templates. Keep stable app
identities and trust material. The public content scan checks configured
hosts and their subdomains without printing them.

Later changes to this decision rewrite the sections above and add a dated
entry here: what changed, why, and how it was verified.

- 2026-12-20: hosted Actions is on again (§3). It was turned off on
  2026-10-22 because the owner's included allowance was spent. The owner's
  billing page shows where it went: nearly all of 2026's Actions usage was
  the private archive's, and about four fifths of its cost was macOS minutes,
  billed at about ten times the Linux rate. This repository is public, and
  standard hosted runners are free for public repositories, so its runs do
  not draw on that allowance. The workflows also stopped running on pushes to
  session branches, which ran every pull request twice, and a newer push to a
  pull request now cancels the run it replaces. The §2 ruleset still requires
  no status check, now because path filters leave many pull requests without
  one. Verified: all five workflows parse, and none still triggers on
  `claude/**`. The first runs found what had broken while Actions was off,
  fixed in the same pull request: macos-14 was retired, so its jobs were
  cancelled without failing (now `macos-latest`, §3); ubuntu-latest moved
  to 26.04, which `setup-swift` refuses (the Swift job pins `ubuntu-24.04`)
  and whose `sudo` ignores `-E` (the vnet acceptance passes cargo's
  settings by name); 22 display strings broke ADR 0018; Linux builds and
  lints failed on macOS-only code in `muster-agent`, `musterd` and six
  MusterUI files, on `String(localized:)`, which Foundation lacks on Linux,
  and on a voice test of Apple-only code; and the Swift job's core needed
  the test-only software key, since the runner has no TPM. Timing tests
  that pass locally also failed now and then on the hosted runners, a
  different one in most runs, and passed on a rerun. On macOS these
  included the network tests
  `concurrent_service_streams_reuse_one_peer_connection` and
  `payload_identity_ignored`, which lost a stream when the peer connection
  was replaced, `an_unconfirmed_earlier_send_is_released_from_the_conversation`,
  whose view took more than five seconds, and
  `will_sleep_acknowledged_after_hooks_within_bound`; on Linux,
  `pair_sync_forward_and_revoke` and a provider-queue test. Three that
  failed more than once or showed a plain test race were changed here: the
  provider-queue test and the will-sleep one now wait longer, and
  `pair_sync_forward_and_revoke` takes both ends' connections before
  closing either. All 14 jobs of the five workflows then passed on one
  commit, including
  the Linux workspace tests, the network namespace acceptance, the Swift
  tests on Linux and the macOS workspace build and tests.
