# ADR 0527: Start Orca hidden when it is not running

- Date: 2026-12-17
- Status: Superseded by [ADR 0011](../0011-orca.md) on 2026-12-18 (was: Accepted; source and tests verified, device acceptance pending)
- Domain: orca
- Related:
  - [0445](0445-refuse-with-the-cause-when-a-sessions-app-is-not-running.md): an operation that needs Orca no longer refuses at once when Orca can be started;
  - [0468](0468-app-rpc.md): Orca's sessions are read only while its runtime answers;
  - [0502](0502-orca-control-always-on.md).

## Context

Muster reads and drives Orca through the runtime the Orca desktop app
serves (ADR 0468). While Orca is not running, the phone lists no Orca
sessions, and creating a session through Orca is refused with "Orca is
not running on this Mac" (ADR 0445). The owner asked whether Muster could
start Orca headless when it is not running, without changing what they
see when they open Orca themselves later.

Orca 1.4.312 offers two ways to start without a window in front:

- **`--orca-background-open`**, an argument of a new launch. Orca's own
  `orca open` command starts the app with
  `open -g <bundle> --args --orca-background-open`. Orca then shows its
  window without activating it, and `-g` keeps the person's frontmost app
  in front. It is an ordinary desktop instance: when the person opens
  Orca later, Launch Services activates the same instance.
- **`ORCA_BACKGROUND_LAUNCH=1`**, an environment variable. Orca shows no
  window and leaves the Dock (its activation policy becomes accessory).
  When the person later opens Orca, that instance does not hand over to a
  window, so they would see nothing.

## Decision

1. **The launch** (`muster-platform`, `macos::hidden_launch`). Muster
   starts Orca with
   `/usr/bin/open -g -j -b com.stablyai.orca --args --orca-background-open`.
   - `-g` keeps the person's frontmost app in front; `-j` asks Launch
     Services to launch the app hidden, so its window is not drawn over
     their work. Orca's own flag keeps the window from taking the
     foreground if it is shown anyway.
   - Orca keeps its Dock icon. Opening Orca from the Dock, Spotlight or
     Finder unhides that instance with its window, as if the person had
     started it.
   - Only an Orca with no running process is started. `open -j` on an
     Orca that runs could hide the person's window, so the platform
     checks for a process of Orca's main executable first and does
     nothing when there is one.
   - `open` has ten seconds to hand the launch to Launch Services;
     otherwise it is stopped and the launch counts as not made. A launch
     not made (Orca is not installed, or an Orca runs whose runtime this
     daemon cannot read) is not repeated on Muster's own account.
2. **When** (Shared Rust, `muster_agent::orca_ide::start::Starter`). The
   Orca link reads Orca every two seconds; after each read, the starter
   decides whether to start it:
   - **On Muster's own account, once per daemon run**, after Orca has
     been absent for 30 seconds. The grace leaves room for a login item,
     or for an update that relaunches Orca, to start it first.
   - **Never on Muster's own account after an Orca the link saw running
     went away.** The person quit it, or an update is replacing it;
     either way, Muster does not bring it back by itself.
   - **When an operation asks**: creating a session through Orca
     (`AgentNativeCreate` with provider `orca`, from the phone or the CLI)
     asks the link to start an absent Orca and waits up to 60 seconds for
     its runtime. The request is honored even after the person quit Orca,
     since the person asked for something only Orca can do. A request
     older than the wait starts nothing.
   - A start is never repeated while the previous one is settling (60
     seconds), and not while an Orca process runs without a runtime yet.
   - A test bridge and fixtures (`offline_app_fixtures`) never start
     anything.
3. **The wait**. While the creation waits, it ends at once if the
   operation is cancelled. When the launch is not made, it is refused at
   once with the error of ADR 0445. When the runtime does not answer in
   time, it is refused as unavailable with
   `agent_errors.orca_started_did_not_answer`. A creation with automatic
   starting off is refused at once, as before.
4. **The owner's switch**. `muster debug orca-start on|off|status`, local
   owner only, stored in the daemon's key-value store as
   `agent.orca_start`. Absent means on. Off stops both the automatic
   start and starts on request; turning it on again allows one more
   automatic start. The switch is applied when the daemon starts its app
   links.

## Alternatives

- **`ORCA_BACKGROUND_LAUNCH=1`** (fully headless, no Dock icon). Rejected:
  Orca's activation handler does not hand that instance over to a
  window, so the person's later launch of Orca would show nothing until
  they quit and start it again. That is the outcome the owner asked to
  avoid.
- **`open -g` without `-j`**. Orca's own `orca open` does this. The window
  appears behind the frontmost app but still on screen and in Mission
  Control. Hiding it costs nothing: opening Orca unhides it.
- **Keep Orca running**: restart it whenever it ends. Rejected: it would
  fight the person quitting Orca and would relaunch it during an update.
- **Refuse as before** (ADR 0445). Kept where starting is off or not
  possible; otherwise a creation through Orca would keep failing on a Mac
  where Orca is simply not open yet.
- **A setting in the Mac app**. Not now. The behavior is on by default
  and the debug command is enough to turn it off; a visible setting can
  follow if people ask for one.

## Consequences

- After a login, a Mac with Orca installed but not running gets an Orca
  instance about 30 seconds after the daemon starts, hidden behind the
  person's work with its Dock icon showing. The phone lists its sessions.
- An Orca the person quits stays closed until they, or an operation that
  needs Orca, start it again.
- A creation through an absent Orca takes as long as Orca needs to start
  its runtime, up to a minute, instead of failing at once.
- The daemon runs `/usr/bin/open` on the person's behalf. The launch has
  no environment of Muster's: `open` starts Orca through Launch Services
  as if the person had.

## Verification

- Source and tests:
  - `cargo test -p muster-agent --lib orca_ide::` (183 passed), with
    eight `orca_ide::start` tests of when Orca is started, and three
    bridge tests:
    - `an_operation_starts_an_absent_orca_hidden_and_waits_for_it`: the
      request starts Orca once with `--orca-background-open`, and the
      creation gets the runtime it waited for;
    - `an_orca_that_cannot_be_started_is_refused_without_the_wait`;
    - `a_switched_off_start_refuses_at_once`.
  - `cargo test -p muster-platform --lib hidden_launch` (2 passed): the
    `open` arguments, and that a running app is never launched again.
  - `cargo test -p musterd --lib orca_start` (1 passed): the switch is
    kept and reported.
  - `cargo clippy --tests` on the changed crates, `cargo fmt --check`,
    `scripts/check-layers.py`, `scripts/check-public-content.py`, and
    `scripts/check-i18n.py` with no new problems.
- Builds: `cargo build -p musterd -p muster-cli`.
- Signing, installation and runtime on a Mac: pending. Verifying the
  launch needs Orca quit on a Mac with Muster installed.
