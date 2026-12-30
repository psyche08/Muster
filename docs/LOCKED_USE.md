# Locked Use: Short-Lived Authorization and Temporary Unlock

Decisions: [ADR 0004](adr/0004-locked-use.md).

Locked Use lets Muster work in a desktop app on a Mac whose console is
locked. Accessibility shows no app windows on a locked console, so the Mac
unlocks for a short time under a black cover, runs the work, locks again,
and only then removes the cover:

granted scope → challenge → arm → plugin consumes the nonce → OS unlock →
work under the cover → relock → lock screen shown → cover off.

A privacy cover alone is not Locked Use. `DeviceSetCover` and
`DeviceState.covered` are the separate privacy-cover feature; `covered=true`
is the state the daemon recorded, not proof that a display is covered.

## 1. Components and Where State Lives

| Part | Path | Role |
|---|---|---|
| Gate | `src/muster/crates/muster-core/src/locked_use.rs` | All admission, phase and stop rules; challenge encoding; constants (`MIN_TTL`, `MAX_TTL`, `MAX_OBSERVATION_AGE`, `MAX_COVER_QUIET`, `TERMINAL_IDLE`, `LOCK_SCREEN_WAIT`) |
| Policy | `src/muster/crates/muster-core/src/policy.rs` | `LocalPolicy.allow_locked_control`, `offer_agent`, `offer_terminal`, `ax_allowlist`, `standing` |
| Grants | `muster-core/src/scheduler_grant.rs`, `dispatch_grant.rs` | Own-Mac scheduled leases and their quotas |
| Owner | `src/muster/crates/musterd/src/locked_use/` (`mod.rs`, `actor.rs`, `receipt.rs`) | Runs one transaction per console, holds the provider queue, executes the gate's directives |
| Own-Mac loops | `musterd/src/idle_compact.rs`, `scheduler.rs`, `dispatch.rs`, `standing_unlock.rs` | Issue this Mac's own leases |
| Request routing | `musterd/src/handler.rs` | Joins a live lease, opens a new one, or refuses with `LockedUseRequired` |
| OS adapter | `src/muster/crates/muster-platform/src/macos/locked_use.rs`, `cover.rs`, `lock.rs` | Console and input observations, lock, lock-screen field, watchdog, cover |
| AuthorizationPlugin | `src/native/apple/MusterLockedUse/` (`Plugin.m`, `build.sh`, `install.py`) | Consumes a nonce during system authorization; denies by default |
| Requester preference | `muster-app-core/src/locked_use_auth.rs` | Optional local identity check before each new lease |

Shared Rust decides. Swift and Objective-C adapt OS capabilities and hold no
authorization state machine of their own.

## 2. Authorization and Routing

A member may open a lease when:

- the network admin granted it `locked.control`;
- for an agent operation, it also holds Agents for the session's provider
  (`agents:<provider>`; legacy `agent.control` counts as all providers);
  for a terminal lease, Terminal control;
- the target's local policy has `allow_locked_control`, plus `offer_agent`
  or `offer_terminal`, and the provider's app is in `ax_allowlist`.

No operation is signed and no enrolled key is looked up. A signature an older
client still sends is ignored. The authenticated transport principal must be
the challenge's requester. `network.admin` stays the one high-risk
permission: joining, approving a joiner, changing scopes and enrolling or
revoking a Presence key still need an operation-bound Presence proof. A
Presence key still identifies a desktop ([PRESENCE_ENROLLMENT.md](PRESENCE_ENROLLMENT.md)).

`allow_locked_control` starts on for a Mac and off elsewhere. Membership,
scopes and local policy are checked again on every gate tick, so a revoked
grant or a switch turned off stops a live transaction at the next check.

On the target, `handler.rs` routes each remote operation that drives a
native window:

1. **A live lease of the same requester and provider:** the request joins
   its queue under the same cover and deadline. A foreign, closing or
   expired lease never authorizes it.
2. **A locked console without such a lease:** a new lease is required. The
   requester receives `LockedUseRequired` and opens one.
3. **An unlocked console with no lease:** ordinary execution under the
   provider grants and `offer_agent`, without a lease.

CLI and cloud sessions, tmux requests and an archive Muster keeps in its own
catalog drive no native window. They skip Locked Use and the console
reservation (`independent_session` in `handler.rs`).

A requesting Mac or Windows PC can require its own local identity check
before each new lease (Settings, This device). It is off by default. The
preference is a marker file, `require-locked-use-auth`, in the app's data
directory; if the directory cannot be read, the check is required.
The core checks the file again before each new lease. A separately
configured test data directory has its own preference.

### Experimental GPUI desktop

On macOS and Windows, open **Settings → Members**. Review the
target Mac's name, fingerprint and status before starting or ending
Locked Use. Only the current owner's control can end a session. The
status comes from the Mac and may take a few seconds to update. Leaving
the page does not end an active manual session.

**Settings → This device** controls the local identity check shared by
Muster and GPUI in the same desktop profile. The viewer stores its own
cache under `gpui-desktop` and uses the parent profile for this setting.
GPUI uses a fresh LocalAuthentication context on macOS or a Windows
user consent request attached to the GPUI window. If the requested check
is unavailable or refused, the pending operation stops. The check cannot
sign network administration or browser operations.

## 3. The Transaction

### Challenge

The challenge is encoded with `canonical::Writer/Reader` in fixed field
order, big-endian integers and length-prefixed strings. Truncated or
trailing data is rejected, and a challenge is at most 512 bytes. Its domain
is `MUSTER-LOCKED-USE-V1`.

| Field | Meaning |
|---|---|
| version | 1; any other version is rejected |
| epoch | 32 random bytes per gate; a restart does not restore old authorization |
| nonce | 32 random bytes per challenge; consumption succeeds once |
| network | Network id from the current signed roster |
| target / requester | Target device and the link-authenticated caller |
| console | Console uid and OS audit-session id; a fast user switch or logout invalidates the lease |
| turn | Bounded turn id without control characters (at most 128 bytes) |
| operation | SHA-256 of the complete canonical operation: type, session or interaction, `op_id`, payload, and `provider_queue` when set |
| ttl_ms | 5000 to 15000; the target's monotonic deadline is authoritative |

`arm` requires the received challenge to equal the stored one exactly, then
checks the current principal. Nonces are not persisted: after the daemon
exits no gate can be recovered, and the new epoch differs. This prevents
replay only; it does not replace lock recovery after a crash (section 6).

### Lifecycle

```mermaid
stateDiagram-v2
    Idle --> AwaitingSignature: issue
    AwaitingSignature --> Armed: requester arms its own challenge
    Armed --> Authorizing: plugin consumes nonce
    Authorizing --> AwaitingUnlock: authenticated Allowed terminal
    AwaitingUnlock --> Active: later OS unlock observed
    Active --> Active: terminal renewal (at most 15 s from its issue)
    Active --> Relocking: queues drained or lease invalid
    AwaitingSignature --> Relocking: cancel or invalid observation
    Armed --> Relocking: cancel or invalid observation
    Authorizing --> Relocking: cancel, expiry or denial
    AwaitingUnlock --> Relocking: cancel or expiry
    Relocking --> Idle: authorization settled and fresh OS lock observed
```

- `poll` returns directives (prepare cover and watchdog, wait for unlock,
  ready, lock and keep covered). Only `take_action(requester, turn,
  operation, …)` grants one execution right. `poll` state, an RPC success,
  a plugin Allow or `DeviceState` never do.
- Observations come from the target OS, are at most 250 ms old, and never
  regress or come from the future. A changed console, unknown lock state,
  missing or changed input observation, a lost cover or a lost watchdog
  revokes the right. Cover and watchdog confirmations bind this nonce.
- The deadline is fixed when the challenge is issued. Late signatures,
  network retries, plugin receipts and queuing never extend it. At the
  deadline input stops and the gate relocks.
- Cleanup repeats `LockAndKeepCovered` until a fresh locked observation of
  the same console arrives. A lock API call that returned success is not a
  locked observation.
- Plugin EOF, timeout or Deactivate is not Denied. With an uncertain plugin
  terminal the gate stays in Relocking, keeps asking to lock and keeps the
  cover; it never issues a new challenge on its own.
- Cancelling a challenge the plugin has not consumed withdraws its own
  cover without locking, so an unconsumed challenge never disturbs an
  unlocked local user.

### Unlocking

The owner asks the lock screen for authorization only after a fresh ready
report from a live watchdog. When the authorization field is absent after
400 ms, the adapter posts one Left arrow to the verified Apple loginwindow
process to reveal it. A single Return is posted only for the unique
writable, focused and empty field, inside the same wait and deadline. No
password is read or typed. The plugin then consumes the nonce over its own
socket and reports Allowed or Denied.

### Queue, Delivery and Receipts

- One lease carries the same requester's operations for the same provider.
  The queue holds at most 32. Each request keeps its own `op_id`, payload
  and ledger row. Other requesters, providers and capabilities cannot
  borrow it.
- Blocking Accessibility work registers in the lease's work queue before it
  starts and inherits the live checks. A cancelled caller does not mean the
  work ended: the cover and the console stay until the queue drains.
- `control_guard::Delivery` marks every press that may submit a send,
  answer, queued "Send now" or interrupt. When Locked Use stops an
  operation, the owner waits for its OS work, then answers "not started;
  retry is safe" (Rejected) only if nothing could have been submitted.
  Otherwise the outcome stays unknown and is never replayed.
- A draft must echo within 4 s, and the submit control within 2 s after it,
  inside the lease.
- `AgentService::attach_native` keeps a controller whose app process still
  runs, so a scan cannot replace an operation's controller. Controllers
  created during Locked Use run their observers on the durable AgentService
  runtime, not on the per-lease owner runtime.
- A creation looks for its receipt for at most 3 s inside the lease. Later
  receipts are reconciled read-only after relock (`native_create.rs`,
  `locked_use/receipt.rs`).

## 4. Lease Kinds

### Member leases

- **Operation lease.** A send, answer, interrupt, organization or Chat
  operation (catalog, open, model and effort) on a locked console. The
  `agent.chat.locked.v1` service marks hosts that support Chat under Locked
  Use.
- **Inspection lease.** A permission-card read (`AgentInspect`). The app
  leaves `provider_queue` empty, so it reserves no provider queue. Only a
  session that reports `waiting_approval` takes this path; any other read
  goes to the Mac directly, and a locked Mac answers `LockedUseRequired`.
- **Terminal lease** for Ghostty, which shows its screen only through
  Accessibility. `TerminalLeaseRequest` (op_id, terminal id) needs
  `locked.control`, Terminal control and `allow_locked_control`, and
  authorizes no agent operation. Each next window is a renewal challenge
  (`LockedUseRenew`, `LockedUseExtend`): same epoch, console, requester,
  turn and operation, a new nonce, and a deadline of at most 15 s from the
  renewal's issue. The watchdog's deadline moves with an `x` frame. The
  phone renews every 8 s while the terminal shows; ten minutes without
  terminal input ends it (`StopReason::Idle`). Only a phone opens one.
  While it holds, that requester's terminal requests pass the console-write
  barrier, and the cover comes off only after their I/O drains. On a locked
  Mac, Ghostty reads and writes without a session answer
  `LockedUseRequired`; listing Ghostty's terminals needs none.
- **Manual device lease.** `DeviceLeaseRequest`, from a phone or a desktop,
  keeps the cover up until the owner cancels it, local input, a policy or
  membership change, a console change, or a cover or watchdog failure.
  Backgrounding and idle time do not end it. The host extends the watchdog
  at most 15 s at a time and cannot revive an expired lease. On an already
  unlocked Mac it becomes active only after a nonce-bound cover and
  watchdog report; it never fabricates a plugin receipt. Each receipt
  returns while the cover stays up. A requester ends only its own lease; a
  refusal names the member that holds the console.

Work inside an admitted, covered lease skips foreground-window admission:
the lease guards the window.

### This Mac's own leases

No requester arms these leases, no key is involved, and no remote request
joins them. Every OS call checks the local switches again.

- **Unattended compaction** (`Gate::issue_unattended`, `arm_unattended`).
  The idle-compaction loop runs one `/compact` in one idle Claude Code
  session. Its turn is `idle-compact-<unix ms>` and its digest is SHA-256
  over `MUSTER-IDLE-COMPACT-V1`, the provider and the session id. It needs
  `allow_locked_control`, `offer_agent`, the app in `ax_allowlist` and the
  idle-compaction switch. On an unlocked Mac the loop shows a banner
  (`muster-panel --muster-notice`) and waits up to 30 s for 1 s of quiet
  input instead. A console another lease holds means try again later.
- **Scheduled lease** (`Gate::issue_scheduled`, `arm_scheduled`), opened only
  from a stored reservation of a grant:
  - a scheduler grant (`agent_scheduler` RPC, stored in `scheduler.grants`):
    one task, one provider and directory, model and effort, at most 24 hours,
    2 sessions (a producer and a reviewer, created or adopted), 18 packages
    of which 6 are reviews, and 72 control operations;
  - a dispatch grant (`agent_dispatch` RPC, stored in `dispatch.grants`): a
    named local service, its providers and 1 to 16 roots, at most 30 days,
    creation in a root and sends to the sessions it created, 30 locked
    leases per rolling hour, 2048 records, and 4 grants per Mac. Its digest
    domain is `MUSTER-DISPATCH-OPERATION-V1`.

  A scheduled lease runs exactly one operation, binds no provider queue,
  refuses another grant's job and never preempts a console another lease
  holds. Revocation or expiry stops it before its next OS call.
- **Standing unlock** (`Gate::issue_standing`, `arm_standing`,
  `keep_standing`; see below).

### Standing unlock

`LocalPolicy.standing` is `StandingUnlock { enabled, delay_secs }`. It starts
on, with a delay of 60 s clamped to 10 s to 24 h, and a stored policy
without it reads as on. It is active only with `allow_locked_control`.

- `musterd/src/standing_unlock.rs` checks once a second. Once the console
  has been locked, with no local input, for the delay, it asks for a
  standing lease and the Mac unlocks under the cover. It asks at most once
  per delay while asking fails, and never while another lease holds the
  console or a Remote viewer is engaged.
- A member's lease whose queue drains is kept as the standing unlock
  instead of relocking. After all native work drains, the owner publishes
  standing admission and releases the signed desktop turn under the same
  lock. A waiting remote operation rechecks its grants at the head of
  the queue and joins the standing owner if eligible. The owner retains
  the cover and console write guard. A later withdrawal by the original
  member is ignored.
- While it holds, any member's operation queues on that member's own grants.
- Local input (key, mouse, a Touch ID press), either switch turning off, or
  any failed check ends it: relock, then the cover comes off once the lock
  screen shows. A Remote viewer being admitted ends it once nothing runs
  under it ([ADR 0016](adr/0016-remote-desktop.md)). So does a desktop
  update that waits for the console (`Owner::update_permit`).
- A Touch ID press that ends it still needs a second touch on the lock
  screen. One-touch unlock is not decided.

## 5. The Cover and the Watchdog

The watchdog starts from the same signed musterd executable and owns the
cover. It talks to the owner over inherited pipes; no public endpoint can
remove a cover.

- **Frames.** The watchdog reports `D` (cover drawn, with the counts of
  black displays and panels), `R` (healthy and ready, about every 40 ms),
  `U` (an unlock witness), `L` (cover lost, with its fault), `S` (a note),
  another code for a stop cause, and `F` (released: cover down and record
  removed). The owner sends `h` (heartbeat), `x` (deadline extension), `k`
  (stop) and `f` (release).
- **Black first.** `Shield::raise` puts a black panel on every display,
  then wakes sleeping displays. Each panel is drawn, committed
  (`CATransaction flush`) and given one run-loop pass before `D` is
  reported. A sleeping display lights up black.
- **Gamma table.** Once the console is unlocked and the displays have
  stayed unchanged for 3 s, each display whose gamma table can be set to
  all zeros and read back as black loses its panel. A panel over the whole
  screen occludes the Claude app's window, which then stops updating what
  Accessibility reads; a gamma table occludes nothing. A display that
  cannot take the table keeps its panel. Nothing is sent to the display,
  and a person at it cannot make it brighter. A table that no longer reads
  back black, or a change of displays, is a lost cover. ColorSync restores
  the tables at release, and macOS restores them whenever the watchdog
  ends.
- **No DDC.** No DDC/CI request and no display configuration is sent while
  a cover is up or the console changes lock state
  (`muster-monitors/src/quiet.rs`; [ADR 0017](adr/0017-desk-and-displays.md)).
- **Heartbeat.** The owner runs on its own single-threaded runtime and
  pulses every 50 ms, so blocked work on the shared executor cannot delay
  it. The watchdog's limit is 350 ms, measured at its pipe read. Heartbeat
  loss, expiry or local input makes the watchdog lock the screen and keep
  the cover.
- **Quiet reports.** A cover report may lag up to 1 s (`MAX_COVER_QUIET`)
  while the watchdog lives and has reported no loss. Nothing new is
  admitted during the gap; a longer gap stops the transaction.
  `WatchdogLost` is checked before `CoverLost`.
- **Release.** The cover comes off only after a fresh locked sample newer
  than the unlock and the plugin's terminal, and after all queued OS work
  and terminal I/O drained. When Locked Use itself relocked the console,
  the cover also waits until the lock screen shows (loginwindow's password
  field or its `login` window), for at most `LOCK_SCREEN_WAIT` (2 s)
  (`cover_waits_for_lock_screen`, `LockedUseOs::lock_screen_shown`).

### Forced mask

The forced mask (display blackout) is a separate feature beside Locked Use,
not a lease. A phone sets it with its own device RPC under `locked.control`
and local policy. The daemon stores the choice (`display.blackout`) and runs
a panel helper that covers every screen and holds display and idle-sleep
assertions (`musterd/src/blackout.rs`). Turning it on needs an unlocked Mac;
turning it off is always allowed. The phone shows a change as pending until
the Mac reports it, the request fails, or 12 s pass. The apps show Locked
Use and the forced mask as two tiles.

## 6. Installation and Recovery

The macOS installer `src/native/apple/MusterApp/scripts/install-mac.sh`
replaces the app without sudo or a pkg installer. The app contains the
signed plugin, its installation script and a root helper, registered as
`dev.linsheng.muster.helper` through `SMAppService.daemon`. macOS manages the
first approval. musterd decides eligibility, retries and results;
development and custom state directories never trigger a system install.

- The helper's `install-locked-use` XPC operation accepts no path, command
  or uid. It verifies the caller (`dev.linsheng.musterd`, team and installed
  path) by the kernel audit token, derives the socket from that user's
  home, copies the app to a root-private snapshot, verifies its signature,
  runs only the installation script from the snapshot and removes it.
- Installation does not change `screenUnlockMode`, enable Locked Use policy
  or grant any device permission. The older `dev.linsheng.muster.nethelper`
  lacks this operation and is left running.
- `src/native/apple/MusterLockedUse/build.sh` builds the plugin and signs
  it only when `SIGN_IDENTITY` is set. `install.py BUNDLE SOCKET UID` is
  read-only by default: it prints a plan and checks the Developer ID
  signature and current rules. `--install` as root writes. It accepts only
  known rules that keep `use-login-window-ui`, never weakens a stronger
  policy, saves the original rules, reads them back and restores them on
  error. It handles no password and runs no Keychain unlock.
- The plugin and the daemon verify each other's code signature and uid by
  audit token. The protocol carries only consume requests, a 32-byte nonce
  and terminal states.

**Quarantine.** The watchdog writes `locked-use.pending` before it raises the
cover. While the record exists, a daemon restart in the same audit session
cannot issue another authorization. Only logout and login (a new audit
session) clear a record left by a crash; deleting the file, killing the
watchdog or restarting the daemon is not a recovery. A watchdog startup that
fails before the cover removes the record itself, reports `F` and exits:
the owner starts the lock-screen request only after an `R` from a live
watchdog, so no authorization can have started. If the record cannot be
removed, it stays and the quarantine stands.

An ordinary stop of the daemon (a restart, an update, `launchctl bootout`)
leaves no record: `Daemon::shutdown` ends the live lease first, refuses new
ones, and waits up to 4 s (`locked_use::STOP_LIMIT`) for the relock and the
release of the cover. launchd kills the daemon 5 s after asking. If the wait
runs out, musterd logs "Locked Use had not taken its cover down when the
daemon stopped" and the quarantine stands.

The watchdog's stderr ("Locked Use watchdog stderr: …") and exit status go to
musterd's log.

## 7. Diagnostics

- `muster debug locked-use` reports the gate and console state. Do not use
  `muster debug lock`: it locks the Mac.
- Every gate phase transition logs its stop cause. A requester's cancel
  carries a reason from a fixed vocabulary (user, authentication, expired,
  busy, background, terminating), logged by the target and never used for a
  decision.
- Ledger outcomes are logged with kind, `op_id` and a target prefix. Draft
  echo traces name the difference (unreadable, empty, partial, whitespace,
  different) with character counts, never content.
- OS observations slower than 100 ms are logged to separate scheduling delay
  from OS call latency.
- Accessibility window reads made while the console is locked return the
  application element instead of windows. Such a reading is not a fact
  about an app ([ADR 0006](adr/0006-accessibility-control.md)).

## 8. Verification

Offline checks:

```sh
cd src/muster
cargo test -p muster-core --offline
cargo test -p muster-proto -p muster-agent -p musterd -p muster-app-core --offline
cargo clippy -p muster-core -p muster-proto -p muster-agent -p muster-platform -p musterd -p muster-app-core --all-targets --offline -- -D warnings
python3 -m unittest discover -s ../native/apple/MusterLockedUse -p 'test_*.py'
```

- `muster-core/tests/locked_use.rs`: tampering with every bound field, the
  5 to 15 s bounds, double consumption, restart replay, wrong operations,
  revocation and policy changes, stale or future observations, local input,
  cover and watchdog failure, late Allow before and after cancellation,
  missing terminal states, keeping the cover until a confirmed lock, and
  property tests over arbitrary bytes.
- `muster-core/tests/scheduler_grant.rs` and `dispatch_grant.rs`: scopes,
  quotas, receipts, digests and persistence.
- `musterd/src/locked_use/tests.rs`: the owner with a simulated OS, covering
  queue draining, cancellation, unknown outcomes, terminal and manual
  leases, unattended, scheduled and standing leases, the lock-screen wait,
  a stopping daemon and an update under the standing unlock.
- `muster-platform/src/macos/locked_use.rs` and `cover.rs`: watchdog status
  frames, the startup marker and heartbeat timing.

The timing tests can be flaky in parallel; run them with
`--test-threads=1` when they fail.

Report compilation, tests, signing, installation, runtime and end-to-end
acceptance separately; no stage substitutes for the next. Still open on
installed Macs:

- the cover on every display, Space and hotplug, and the gamma table on
  external displays;
- the plugin's callback and destroy order against the real unlock;
- the lock-screen wait and the standing unlock with a real Touch ID press;
- a daemon restart and a desktop update while the standing unlock holds;
- the terminal lease's watchdog extension, Accessibility under the cover,
  Ghostty focus and its one-time Automation consent;
- a phone-initiated operation end to end, including a session switch under
  the cover.

The first device deployment and its fixes are recorded in
[LOCKED-USE-DEPLOYMENT-2026-09-28.md](validation/LOCKED-USE-DEPLOYMENT-2026-09-28.md).
