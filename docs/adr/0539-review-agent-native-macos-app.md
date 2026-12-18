# ADR 0539: Review agent as a native macOS app

- Date: 2026-12-17
- Status: Accepted; engine and Swift core verified on Linux; on a Mac the package built and tested, the app assembled and signed ad hoc, and a review ran in it; Developer ID signing and notarization pending
- Related: [0537](0537-review-agent-two-reviewers-sessions-knowledge-and-app.md) (its macOS app replaced), [0538](0538-review-agent-finding-checks-integration-environment-and-knowledge-repo.md)

## Context

The owner set the target: the review agent is a native app on macOS.
Before this decision, `Review Agent.app` (ADR 0537) was a shell script. It
started `review-agent app` and opened the local web UI in the browser.

The engine already does the work: the worker, the per-PR sessions, the
knowledge base and memory. Its local HTTP API, guarded by a token, serves
everything the web UI shows. The repository's rule for platform apps is to
keep them thin and not duplicate business logic.

## Decision

- **A SwiftUI app around the engine** (`addons/code-review-agent/macos`).
  - SwiftPM, macOS 14, Swift 5 language mode, like Muster's Apple package.
  - `ReviewAgentCore` is Foundation only. It holds:
    - the API models;
    - the client;
    - the engine process;
    - an `@Observable` `AppModel`.
    It builds and is tested on Linux.
  - The `ReviewAgent` target holds the views. On Linux it builds to a stub.
  - The app decides nothing about reviews: it starts the engine, polls its
    API every two seconds and sends the user's actions.
- **The engine contract: `review-agent app --shell`.**
  - The engine picks a free port, opens no browser and prints one JSON
    ready line on stdout: `ready`, `host`, `port`, `token`, `version`,
    `config`, `state_dir`, `engines`. The API and its token and `Host`
    checks are unchanged.
  - It ends with its parent: it checks `getppid()` every second and exits
    when it has been reparented. It also exits on SIGTERM.
  - The end of stdin is not used as the signal, because the engine's own
    commands inherit stdin and `docker compose exec` forwards it.
  - At start the engine clears the blocked-signal mask, which it can
    inherit from the thread that spawned it. Swift concurrency's threads on
    Linux block SIGTERM, so without this the engine never sees it.
- **The engine resumes interrupted reviews.** When the worker starts, it
  checks this host's leases whose process is gone. For each, it requeues
  the running events and marks the running round failed with "interrupted:
  the worker stopped". Quitting the app in the middle of a round therefore
  loses nothing but that round.
- **Engine additions for the app.**
  - `POST /api/open-pr` queues a `pr.opened` event with `project`, `pr`, and
    optionally `title` and `requirement`.
  - The overview adds `projects`, `version` and the `running` count.
  - `review-agent init [--language]` writes a starter config if none exists.
    The path is `--config`, else `$REVIEW_AGENT_CONFIG`, else
    `~/.config/review-agent/review-agent.toml`.
- **The app.**
  - **At launch.** The delegate starts the engine with:
    - the login shell's PATH plus the Homebrew directories, because an app
      opened from the Finder gets a bare PATH;
    - `GIT_TERMINAL_PROMPT=0`;
    - `REVIEW_AGENT_CONFIG` set to the chosen config (stored in user
      defaults).

    The engine's stderr is appended to `~/Library/Logs/Review Agent/engine.log`.
    Its tail explains a failed start.
  - **Main window.**
    - The sidebar lists the PRs, one session each.
    - The **Session** tab shows rounds, messages, failed events and live
      activity, with a composer that keeps a draft per PR (Ask ⌘↩,
      Send + Review ⇧⌘↩).
    - The **Findings** tab is a table with an inspector. The inspector shows
      what running the check showed, and has the feedback buttons.
    - The **Knowledge** tab shows the PR's context.
    - **New Review** (⌘N) opens a PR by hand.
  - **Memory window.** Memories waiting for approval, active and archived,
    and the knowledge repository with Sync Now and Propose Now.
  - **Settings.**
    - The config file and the engine's state.
    - The Codex reviewer's sign-in, run through `review-agent codex-login`.
      An API key goes to its stdin and is never stored by the app.
  - **Menu bar item.** It shows what is being reviewed now.
  - **Notifications.** One is posted when a review finishes.
  - **Lifetime.** Closing the windows keeps the app and the reviews
    running. Quitting stops the engine with SIGTERM, then SIGKILL after five
    seconds.
- **Languages.** The app has English and Simplified Chinese. The keys are
  the English texts, and `scripts/check-strings.py` checks that every
  shown text has a translation with the same format specifiers.
- **Packaging.**
  - On macOS, `packaging/build_app.py` runs `swift build -c release`. It
    then assembles:
    - `Contents/MacOS/ReviewAgent`;
    - `Contents/Resources/engine/`, the bundled Python tree;
    - the `.lproj` folders;
    - `Contents/Info.plist`, which allows local networking.
  - It signs the app ad hoc. With `--sign`, it signs every binary inside
    with a Developer ID, the hardened runtime and
    `macos/Bundle/ReviewAgent.entitlements`, ready to notarize.
  - The shell-script app of ADR 0537 is gone. The Linux build, the web UI
    and `review-agent app` are unchanged.
- **CI.** The workflow's Linux job also runs `swift test` and the strings
  check. The macOS app is built by the `app` job when the workflow is run
  by hand.

## Alternatives

- **The web UI in a WKWebView window.** This is the least code. But it
  gives no native table, inspector, menus, keyboard shortcuts or
  notifications, and the owner asked for a native app.
- **Rewriting the engine in Swift.** This duplicates the review logic, and
  the agent SDKs it drives are Python and TypeScript.
- **Python inside the app process (libpython).** A crash in either side
  would take down both. It also brings the GIL and threads into the UI
  process and complicates signing. A child process with an API keeps a
  clear boundary.
- **A Unix socket instead of 127.0.0.1.** The engine already serves HTTP
  with a token and a `Host` check for the web UI. One transport serves both
  UIs.
- **An XcodeGen project like Muster.app.** This is more setup than a single
  executable needs. A Swift package and the build script produce the
  bundle, and a project can be added if the app needs extensions or
  entitlements Xcode manages.

## Consequences

- Two UIs read one API. A change to the API updates the web page and
  `ReviewAgentCore` together; the Swift tests decode answers captured from
  the real engine.
- The app needs macOS 14 (Observation, inspectors, `ContentUnavailableView`).
- An ad-hoc-signed download is quarantined by Gatekeeper. Clear the flag,
  or build with `--sign` and notarize.
- Reviews run only while the app (or another `review-agent app`) runs.
- The engine keeps one Python process with its SDK child processes for as
  long as the app is open.

## Verification

- Engine: `ruff check src tests packaging` clean. `pytest` passes 80 tests
  on Python 3.11 and 3.13. Among them:
  - shell mode: the ready line, a GET with its token, and the engine
    exiting after a stand-in app that started it goes away;
  - interrupted reviews resumed: events requeued, the round marked failed;
  - `/api/open-pr` and `projects` in the overview;
  - `init`, whose starter config loads;
  - a requirement id that is not a plain file name refused on any event and
    in any memory, and POST bodies with a missing or wrong-typed field
    answered with 400 (both found by the review below).
- Swift: `swift build` and `swift test` on Linux (Swift 6.1.2, Swift 5
  mode) pass 22 tests:
  - models decoded from answers captured from the engine on demo data
    (paths replaced);
  - the client and the engine process against a fake engine: the token and
    `Host` checks, a refused call, a bad config's message, a start timeout,
    a missing program, commands with stdin, and the engine ending with its
    app;
  - `AppModel`: selection, live activity read by offset without repeats,
    messages and feedback, a finished review reported, a PR opened and
    selected once listed, memories and knowledge actions, the starter
    config, an engine that dies, and a deliberate stop.

  A live test passed against the real engine on the demo config: started,
  read, selected, and stopped by SIGTERM in under three seconds.
- `scripts/check-strings.py`: 169 keys, no problems.
- The SwiftUI sources were type-checked on Linux, in Swift 5 mode, against
  stand-in SwiftUI, AppKit and UserNotifications modules. The stand-ins are
  not in the repository. They copy the macOS 14 SDK's actor isolation:
  `body` runs on the main actor, the protocols themselves do not. A
  deliberate missing member and a main-actor property read from a
  nonisolated helper both failed. The app gave no errors and one warning,
  a trailing closure in an `if let` condition, now fixed. The stand-ins
  cannot prove that the real SDK's signatures match the app's calls.
- On a Mac (Apple silicon, Xcode 27.3, Swift 6.4.4), the package was
  exported from commit `7619283f` into a temporary folder and built there:
  - `swift build` (debug) and `swift build -c release --product
    ReviewAgent`, the build the packaging script runs, both finished with no
    errors or warnings;
  - `swift test` ran 23 tests with no failures; the live engine test was
    skipped.
- On the same Mac, `packaging/build_app.py` assembled `Review Agent.app`.
  - The script ran with Python 3.13 through uv; the Mac's own `python3`
    (3.9) is too old for its `tomllib`, which the README now says.
  - The app, with its engine and Codex, is 849 MB. It is signed ad hoc, and
    the build's checks passed: `plutil -lint`, `codesign --verify
    --strict` and the bundled engine's `--help`.
  - Opened with no config, the app showed its setup page. Two flaws there
    were fixed and checked again in the rebuilt app. First, the empty
    states' action buttons were cut short ("Create Starter C…"): each
    button row now keeps its ideal size (`fixedSize()`). Second, the
    language field had no visible label: it now has one.
- On the same Mac, the app reviewed this change (PR 510).
  - The config came from the app's starter (`init`): subscription sign-in,
    Claude only, results written to a file and not posted to GitHub. One
    project was added for this repository. The backend is `local`: the Mac
    has no Docker.
  - The PR was queued with the bundled engine's `emit`; the engine that the
    app started ran it. Round 1 failed when the SDK started ("Control
    request timeout: initialize"). At the time, macOS was asking whether
    Review Agent may access files on a removable volume. The prompt is the
    likely cause; this is not proven. Once the prompt was answered, `retry`
    ran round 2: verdict "comment", $1.35, two minor findings. The app's
    window listed the PR with its verdict, its open findings, the
    session's activity and the credits spent.
  - Both findings were right and are fixed:
    - Requirement ids were checked only on requirement events. A PR event
      could carry `../x`, and the knowledge repository uses the id as a
      file name. Every event that carries an id is now checked, and so is
      every memory written. One pattern, `REQUIREMENT_ID` in `config.py`,
      serves the events, the memories and the knowledge repository.
    - A POST body with a missing field got 404, as if the record were
      missing. A field of the wrong type closed the connection with no
      answer. Both now get 400.
  - The app was rebuilt from commit `8968822`; its files matched the
    commit's, and the bundled engine's changed modules had the commit's
    blob ids. In that build, an event with the requirement `../x` and
    POST bodies with a missing or wrong-typed field were refused with 400.
    A `pr.synchronize` to the new head then ran round 3 in the same
    session: verdict "approve", $2.36, both findings resolved, none open.
    The app's window showed the PR as approved with no open findings.
    One claim in the report was wrong. It said the only memory path fed
    from a stored PR row catches the error. The decision memory saved at
    merge does not. That matters only for PR records saved with a bad id
    before the fix.
- Before posting to GitHub was turned on for this repository, which is
  public, the reports were checked for what they could reveal. The
  existing reports had no absolute paths, but a summary or a check's
  evidence may quote one, and a path under the home directory names the
  account. `redact` now shows the home directory as `~`.
- Not run: Developer ID signing and notarization, Codex as the second
  reviewer (not signed in on the Mac), and posting to GitHub. The
  repository's GitHub Actions runs stay queued.
