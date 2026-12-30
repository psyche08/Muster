# ADR 0004: Locked Use

- Date: 2026-12-18
- Status: Accepted
- Domain: locked-use
- Fact document: [LOCKED_USE.md](../LOCKED_USE.md)
- Related: [ADR 0003](0003-identity-and-access.md),
  [ADR 0005](0005-desktop-writers.md),
  [ADR 0006](0006-accessibility-control.md),
  [ADR 0009](0009-session-catalog.md),
  [ADR 0013](0013-agent-providers.md),
  [ADR 0015](0015-terminals.md),
  [ADR 0016](0016-remote-desktop.md),
  [ADR 0017](0017-desk-and-displays.md),
  [ADR 0018](0018-mac-app.md)

## Context

Locked Use lets Muster work in a desktop app on a Mac whose console is
locked. Accessibility shows no app windows while the console is locked, so
the Mac unlocks for a short time under a black cover, runs the work, locks
again, and only then removes the cover. A person at the Mac sees black,
then the lock screen. A member never sees the desktop of another person's
Mac.

Four forces shape the design. The lock screen is the Mac's protection, so a
temporary unlock must be bounded, single-use and stoppable by any local
input. A crash at any point must leave the Mac locked or quarantined, never
unlocked and uncovered. The Claude app is an Electron app: a window over it
stops what Accessibility reads, so the cover cannot simply be a window. A
person who works at the Mac must not be interrupted by work they did not
start.

This record consolidates the archived records listed under "Records it
replaces". The rules live in Shared Rust (`muster_core::locked_use`); the
daemon (`musterd/src/locked_use/`) runs the transaction; the platform code
(`muster_platform::macos::locked_use`, `cover.rs`) and the
AuthorizationPlugin (`src/native/apple/MusterLockedUse`) only adapt the OS.

## Decision

### 1. Scope and ownership of the rules

- Shared Rust decides every admission, phase and stop. The platform reports
  observations and runs directives; Swift and Objective-C hold no
  authorization state machine of their own (predates the archived records;
  kept by 0120).
- A privacy cover is not Locked Use. `DeviceSetCover` and the forced mask
  (§8) never authorize a temporary unlock (predates the archived records;
  was 0171).
- Locked Use applies on macOS only. A requester can be a phone, a Mac or a
  Windows PC (was 0007, 0332).

### 2. Authorization

- The `locked.control` scope the network admin granted is the
  authorization. No operation is signed and no enrolled key is looked up. A
  challenge's signature field stays in the protocol for older clients and
  is ignored. The authenticated transport principal must be the challenge's
  requester (was 0120).
- `network.admin` stays the one high-risk permission that needs an
  operation-bound Presence proof (was 0120).
- An agent operation also needs Agents for the session's provider
  (`agents:<provider>`); a terminal lease needs Terminal control. The
  target's local policy must allow it: `allow_locked_control`, plus
  `offer_agent` or `offer_terminal`, plus the app in `ax_allowlist`. The
  gate checks membership, scopes and policy again on every tick (was 0120,
  0007).
- `allow_locked_control` starts on for a Mac and off elsewhere (was 0524).
- On a locked console a remote operation either joins the live lease of the
  same requester and provider or opens a new lease. On an unlocked console
  with no lease it runs as an ordinary request under the provider grants,
  without a lease (predates the archived records; kept by 0120).
- A requesting Mac or Windows PC may ask for its own local identity check
  before each new lease (Settings, This device). It is off by default, also
  on upgrade. Shared Rust keeps the preference as a marker file,
  `require-locked-use-auth`, in the app's data directory; if it cannot be
  read, the check is required (was 0200, 0332). Desktop clients that use
  the same data directory share this marker even when their view caches
  differ. Recheck it before a new lease, on returning to the foreground
  and on opening settings.
- The experimental GPUI desktop asks the OS to verify the local user on
  macOS and Windows. Only Shared Rust can request that check, for a pending
  Locked Use execution. Match its effect ID, target and challenge nonce,
  require the foreground and discard late, cancelled or malformed replies.
  A successful local check carries no signature bytes. Keep the signed
  clients' existing authentication path and all network administration
  and browser Presence checks unchanged.
- A desktop and a phone open and end a manual lease the same way. A
  requester ends only its own lease; it never cancels or borrows another
  member's lease, and a refusal names the owning member (was 0007).

### 3. The transaction

- The target issues a challenge: version, a random 32-byte epoch per gate,
  a single-use 32-byte nonce, the network, target and requester, the
  console's uid and audit session, a turn id, the SHA-256 of the complete
  canonical operation (including its `provider_queue`), and a TTL of 5 to
  15 s. It is at most 512 bytes, domain `MUSTER-LOCKED-USE-V1` (predates
  the archived records; kept by 0120).
- The gate phases are Idle, AwaitingSignature, Armed, Authorizing,
  AwaitingUnlock, Active, Relocking. `poll` returns directives; only
  `take_action` grants an execution right. An observation older than 250 ms,
  a changed console, local input, a lost cover or a lost watchdog revokes
  the right (predates the archived records).
- The AuthorizationPlugin consumes the nonce once over a plugin-only Unix
  socket. It denies by default and never handles a password. Only an
  authenticated Allowed terminal followed by an observed unlock reaches
  Active (predates the archived records).
- The deadline is fixed at issue. Queuing, retries and late plugin receipts
  never extend it. At the deadline input stops and the gate relocks;
  queued requests that never started are rejected, and an operation that
  may have pressed a submit control stays unknown (predates the archived
  records).
- Cleanup repeats `LockAndKeepCovered` until a fresh locked observation of
  the same console arrives. An uncertain plugin terminal (EOF, timeout,
  Deactivate) keeps the gate in Relocking with the cover up (predates the
  archived records).
- The watchdog writes `locked-use.pending` before it raises the cover. Only
  logout and login clear a record left by a crash. A startup that fails
  before the cover removes the record itself and reports `F`; the owner
  starts the lock-screen request only after a fresh ready report from a
  live watchdog. The watchdog's stderr and exit status go to musterd's log
  (was 0308).
- A daemon asked to stop ends the live lease first and opens no other. It
  stays, with its plugin listener, until the owner has relocked the console
  and released the cover, for at most 4 s (`STOP_LIMIT`): launchd kills the
  job 5 s after asking. Only a lease that cannot end in that time, or a
  killed or crashed daemon, leaves the record.

### 4. Leases a member opens

- **Operation lease.** One lease carries the same requester's operations
  for the same provider: at most 32 queued, each with its own `op_id`,
  payload and ledger row (predates the archived records).
- **Inspection lease.** A permission-card read (`AgentInspect`) names no
  provider queue (was 0165). Only a session that reports `waiting_approval`
  takes the Locked Use path for that read. Any other read goes to the Mac
  directly; a locked Mac answers `LockedUseRequired` (was 0521).
- **Manual device lease.** `DeviceLeaseRequest` keeps the cover up until the
  owner cancels it, local input, a policy or membership change, a console
  change, or a cover or watchdog failure. Phone backgrounding and idle time
  do not end it (was 0007).
- **Terminal lease** for Ghostty. Each window lasts at most 15 s from its
  renewal's issue; the phone renews every 8 s while the terminal shows, and
  ten minutes without terminal input ends it. Only a phone opens one
  (predates the archived records; see [ADR 0015](0015-terminals.md)).
- Work inside an admitted, covered lease skips foreground-window admission;
  the lease guards the window (was 0351).

### 5. This Mac's own leases

- **Unattended compaction.** The idle-compaction loop may issue a lease to
  its own Mac for one `/compact` in one Claude Code session
  (`Gate::issue_unattended`, `arm_unattended`; digest
  `MUSTER-IDLE-COMPACT-V1`). No key arms it and no RPC starts it. It needs
  `allow_locked_control`, `offer_agent`, the app in `ax_allowlist` and the
  idle-compaction switch. On an unlocked Mac the loop shows a notice banner
  and waits up to 30 s for 1 s of quiet input instead (was 0087; see
  [ADR 0013](0013-agent-providers.md)).
- **Scheduler grant.** The local owner grants one task with the
  `agent_scheduler` RPC: one provider and directory, model and effort, at
  most 24 hours, 2 sessions, 18 packages of which 6 are reviews, and 72
  control operations. Grants live in `scheduler.grants` (was 0097).
- **Dispatch grant.** A named local service the owner granted with the
  `agent_dispatch` RPC may create sessions under 1 to 16 roots and send to
  the sessions it created. It lasts at most 30 days, opens at most 30 locked
  leases per rolling hour, and keeps at most 2048 records; a Mac holds at
  most 4 grants (`dispatch.grants`) (was 0199).
- A scheduled lease (`Scope::Scheduled`) opens only from a stored
  reservation of one of these grants, runs exactly one operation, binds no
  provider queue and never preempts a console another lease holds. A
  creation looks for its receipt for at most 3 s inside the lease; later
  receipts are reconciled read-only after relock (was 0097, 0199).
- Every OS call of an own-Mac lease checks the local switches and, for a
  grant, that the grant is still live (was 0087, 0097, 0199).

### 6. The cover

- The watchdog, started from the signed musterd executable, owns the
  cover. It puts a black panel on every display first, then wakes the
  displays. Each panel is drawn and committed before the cover is reported
  ready (`D`) (was 0510).
- Once the console is unlocked and the displays have stayed unchanged for
  3 s, each display whose gamma table can be set to all zeros and read back
  as black loses its panel. Only displays that cannot keep it. The tables
  come back by themselves when the watchdog ends (was 0223).
- No DDC/CI request and no display configuration is sent while a cover is
  up or the console changes lock state. The monitor rules live in
  [ADR 0017](0017-desk-and-displays.md) (was 0222).
- A cover report may lag up to 1 s (`MAX_COVER_QUIET`) while the watchdog
  lives and has reported no loss. Nothing new is admitted during the gap;
  a longer gap stops the transaction (predates the archived records).
- The owner pulses the watchdog every 50 ms on its own single-threaded
  runtime; the watchdog's heartbeat limit is 350 ms, measured at its pipe
  read (predates the archived records).
- After Locked Use relocks the console, the cover stays until the lock
  screen shows (loginwindow's password field or its `login` window), for at
  most `LOCK_SCREEN_WAIT` (2 s) (`cover_waits_for_lock_screen`) (was 0544).

### 7. The standing unlock

- Once this Mac has been locked, with no local input, for the delay (60 s by
  default, clamped to 10 s to 24 h), it unlocks itself under the cover and
  stays so until local input. A member's lease whose queue drains is kept
  the same way instead of relocking (was 0511).
- The setting is `LocalPolicy.standing` (`StandingUnlock { enabled,
  delay_secs }`). It starts on, and a stored policy without it reads as on.
  It also needs `allow_locked_control` (was 0524).
- While it holds, any member queues on its own grants. A kept member lease
  outlives that member's withdrawal (was 0511, 0524). After the original
  operation, provider queue and OS work drain, publish standing admission
  and release the original desktop turn together. Keep exclusive console
  ownership and the cover. Reauthorize requests already waiting for the
  turn and route eligible remote writes through the standing owner.
- Local input, either switch turning off, or any failed check ends it:
  relock, then the cover comes off once the lock screen shows. A Remote
  viewer being admitted also ends it once nothing runs under it, and no
  standing unlock starts while a viewer is engaged (was 0511, 0544; see
  [ADR 0016](0016-remote-desktop.md)). A desktop update waiting for the
  console ends it the same way (see
  [ADR 0021](0021-updates-and-distribution.md)).

### 8. What Locked Use does not cover

- CLI and cloud sessions, tmux requests and an archive Muster keeps in its
  own catalog drive no native window and skip Locked Use and the console
  reservation (was 0212; see [ADR 0009](0009-session-catalog.md)).
- The forced mask is a separate device RPC with its own durable preference
  (`display.blackout`) and panel helper. Turning it on needs an unlocked
  Mac; turning it off is always allowed; a phone shows a change as pending
  for at most 12 s. Locked Use and the mask show as two tiles (was 0171,
  0212).
- An Accessibility window read made while the console is locked is not a
  fact about an app (was 0131; see
  [ADR 0006](0006-accessibility-control.md)).

## Alternatives

- **A per-operation Presence signature.** Every operation was once signed
  with an enrolled key. It added prompts and key routing but no protection
  the admin's grant lacked (was 0120).
- **Dimming the displays.** Brightness zero, over DDC/CI for external
  displays, kept Electron windows readable. A DDC request during a lock or
  wake reset the display connection and lost the cover, and a person could
  raise the brightness (was 0222, reversed by 0223).
- **A window as the whole cover.** A full-screen panel occludes the Claude
  app's window, which then stops updating what Accessibility reads (was
  0223).
- **Clearing the quarantine on restart.** A daemon restart or a deleted
  record cannot prove a late authorization ended (was 0308).
- **A standing unlock off by default.** The owner chose on (was 0511,
  reversed by 0524).
- **Removing the cover on the locked sample.** The console reads locked
  before the lock screen is drawn; the desktop showed in between (was
  0544).

## Consequences

- A person at a covered Mac sees black, then the lock screen. A Touch ID
  press that ends a standing unlock still needs a second touch on the lock
  screen; one-touch unlock is not decided (was 0544).
- A crash after the record is written leaves the Mac quarantined until
  logout and login (was 0308).
- A standing unlock keeps the Mac unlocked under the cover with no upper
  bound. Its protection is the cover, the watchdog and the local-input stop
  (was 0511, 0524).
- A display that cannot take a black gamma table keeps its panel, and an
  Electron window behind that panel may stop updating (was 0223).
- An own-Mac lease admits work no member started at that moment; the
  switches, grants and quotas bound it (was 0087, 0097, 0199).

## Verification

- GPUI desktop tests in `src/native/gpui/src/live/locked_use/tests.rs`
  exercise the reviewed target, eligibility and preference changes.
  The isolated socket fixture in `bridge/transport/locked_use.rs` checks the
  shared marker and drives a device challenge through the target gate.
  A simulated prompt and synthetic console cannot verify an OS prompt,
  a real cover or a relock.
- Shared Rust: `muster-core/tests/locked_use.rs` (challenge, arm, consume,
  phases, deadlines, revocation, relock), `scheduler_grant.rs`,
  `dispatch_grant.rs`, and the policy tests in `muster-core/src/policy.rs`
  (`locked_control_and_the_standing_unlock_start_on`).
- Daemon: `musterd/src/locked_use/tests.rs` (provider queue, cancellation,
  unknown outcomes, terminal and manual leases, unattended and scheduled
  leases, `a_standing_unlock_holds_until_local_input_then_relocks`,
  `a_remote_viewer_ends_the_standing_unlock_with_a_relock`,
  `a_relocked_cover_waits_for_the_lock_screen_within_a_bound`,
  `a_stopping_daemon_finishes_its_standing_unlock_first`,
  `a_stop_waits_for_locked_use_only_until_its_deadline`,
  `an_update_ends_the_standing_unlock_with_a_relock`,
  `a_locked_inspection_is_prepared_only_without_a_provider_queue`),
  `musterd/tests/send_status.rs`, `musterd/src/presence/tests.rs`,
  `musterd/tests/browser.rs`.
- Platform: tests in `muster-platform/src/macos/locked_use.rs`
  (`a_startup_that_fails_before_the_cover_removes_its_marker`,
  `heartbeat_age_is_measured_at_the_pipe_read`) and `cover.rs`.
- Plugin installer: `python3 -m unittest discover -s
  src/native/apple/MusterLockedUse -p 'test_*.py'`.
- Open acceptance on installed Macs: the cover on every display, Space and
  hotplug; the gamma table on external displays; the lock-screen wait; the
  standing unlock with a real Touch ID press; the terminal lease's watchdog
  extension and Ghostty focus; a phone-initiated operation end to end.
  First deployment evidence is in
  [LOCKED-USE-DEPLOYMENT-2026-09-28.md](../validation/LOCKED-USE-DEPLOYMENT-2026-09-28.md).

## Records it replaces

| Archived | Title | Outcome |
|---|---|---|
| [0007](archive/0007-desktop-manual-locked-use.md) | Desktop manual Locked Use and selection observation | In force: §2, §4; its navigation reads belong to ADR 0006 |
| [0087](archive/0087-idle-compaction-on-a-locked-or-busy-mac.md) | Idle compaction on a locked or busy Mac | In force: §5 |
| [0097](archive/0097-task-scoped-scheduler-grant-for-locked-use.md) | Task-scoped scheduler grant for Locked Use | In force: §5 |
| [0120](archive/0120-locked-control-without-a-per-operation-signature.md) | `locked.control` authorizes Locked Use without a per-operation signature | In force: §2 |
| [0131](archive/0131-a-locked-screen-explains-the-missing-windows.md) | A locked screen explains the missing windows | In force: §8; belongs with ADR 0006 |
| [0165](archive/0165-a-locked-permission-card-read-reserves-no-provider-queue.md) | A locked permission-card read reserves no provider queue | In force: §4 |
| [0171](archive/0171-mobile-display-blackout.md) | Mobile control of Mac display blackout | Amended by 0212: §8 |
| [0199](archive/0199-local-dispatch-grant-for-locked-use.md) | A standing local dispatch grant for Locked Use | In force: §5 |
| [0200](archive/0200-optional-requester-locked-use-auth.md) | Make requester authentication optional on macOS for Locked Use | In force: §2 |
| [0212](archive/0212-forced-mask-tiles-and-session-launch.md) | Forced mask beside Locked Use, session launch origin and Muster archive | In force: §8; launch origin belongs to ADR 0009 |
| [0222](archive/0222-locked-use-dims-displays.md) | Locked Use dims the displays instead of covering them | Reversed by 0223; its DDC quiet rule is in force: §6 |
| [0223](archive/0223-locked-use-blackens-displays-with-a-gamma-table.md) | Locked Use blackens the displays with a gamma table | Amended by 0510: §6 |
| [0308](archive/0308-a-watchdog-that-cannot-cover-leaves-no-quarantine.md) | A watchdog that cannot raise its cover leaves no quarantine | In force: §3 |
| [0332](archive/0332-windows-requester-locked-use-auth.md) | Make local confirmation optional for Windows Locked Use requests | In force: §2 |
| [0351](archive/0351-covered-lease-skips-foreground-admission.md) | A covered Locked Use lease skips foreground window admission | In force: §4 |
| [0510](archive/0510-locked-use-cover-is-black-before-the-screen-wakes.md) | The Locked Use cover is black before the screen wakes | Amended by 0544: §6 |
| [0511](archive/0511-standing-unlock-under-the-locked-use-cover.md) | A standing unlock under the Locked Use cover | Amended by 0524: §7 |
| [0521](archive/0521-speculative-card-reads-never-unlock.md) | A speculative permission-card read never starts Locked Use | In force: §4 |
| [0524](archive/0524-locked-control-and-standing-unlock-start-on.md) | Locked control and the standing unlock start on, a kept standing unlock outlives its requester, and a busy Claude session queues through AX | In force: §2, §7; the Claude queue part is in ADR 0005 |
| [0544](archive/0544-keep-the-cover-until-the-lock-screen-shows.md) | Keep the Locked Use cover until the lock screen shows | In force: §6, §7 |

## Amendments

- 2026-12-31. Move the paired registration and Locked Control regression
  into the daemon's library tests to isolate credentials. Verify the
  same approval and revocation path over local sockets and the relay.
  The Locked Use policy is unchanged.

- 2026-12-31 — Added manual Locked Use to the experimental desktop.
  Its private view cache could miss the requesting computer's identity
  preference. Use the shared marker and a lease-specific local OS check.
  Preserve pending action identity on refusal so the core can release
  a native creation and recover a send. Verified with reducer, simulated
  paired socket and GPUI window tests. Physical prompts and console
  transitions require separate acceptance.
- 2026-12-28 — A signed desktop turn retained by an indefinite standing
  unlock stranded other members and providers before admission. Hand the
  turn back at promotion. Verify an existing waiter wakes, subsequent
  arrivals use standing admission, and the exclusive console guard
  remains held until relock.

Later changes to this decision rewrite the sections above and add a dated
entry here: what changed, why, and how it was verified.

- 2026-12-27. Dispatch and scheduler grants accept folders on a Windows
  host. The rule for a normalized path was POSIX only, so every grant there
  was refused. It now takes a plain folder below a drive, and refuses a
  drive's root, a share, a verbatim or drive-relative path and any name
  Win32 reads as another one. Scope, quota and expiry are unchanged, and
  creating a native session still needs a Mac. Verified with the
  `grant_path`, `dispatch` and `scheduler` tests on Windows.
- 2026-12-22. A Mac whose daemon was restarted while its standing unlock
  held stayed in quarantine: every later Locked Use, on 1.9.5 as well, was
  refused with "log out and log in". The stop asked the owner to end only
  near its own end and did not wait. The daemon was gone while the cover
  still waited for the lock screen (§6), so the watchdog kept its record. The
  stop now asks first and waits (§3). On another Mac the standing unlock held
  the console for almost two hours and refused an update once a minute, 67
  times, until someone touched the Mac; an update now ends it (§7). What
  clears a quarantine is unchanged. Verified with the daemon tests named
  above against a simulated OS; a restart and an update under a standing
  unlock on an installed Mac are open.
