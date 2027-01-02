# ADR 0024: Add-ons

- Date: 2026-12-18
- Status: Accepted
- Domain: addons
- Fact document: [l4forwarder](../../addons/l4forwarder/README.md),
  [code-review-agent](../../addons/code-review-agent/README.md),
  [ax-agent](../../addons/ax-agent/README.md)
- Related: [ADR 0002](0002-network.md), [ADR 0003](0003-identity-and-access.md),
  [ADR 0004](0004-locked-use.md), [ADR 0006](0006-accessibility-control.md),
  [ADR 0018](0018-mac-app.md), [ADR 0022](0022-diagnostics.md)

## Context

Some tools are useful next to Muster but do not belong in its Shared Rust
core: a port forwarder, an agent that reviews code, and an agent that works
in one macOS app through Accessibility. Each is kept in `addons/<name>` with
its own build, tests and README, and depends on no Muster crate. Muster
either supervises it (l4forwarder) or offers it a narrow local interface
(the AX agent's `muster ax` commands and loopback gateway).

The web window is a related piece without an add-on directory. It lends a
member's browser for one origin and lives in Muster's own crates.

This record consolidates the archived records listed under "Records it
replaces". Each add-on's README is its fact document.

## Decision

AX discovers only Magpie and refuses the retired loopback endpoint.
Code review meters the local ledger only. Refuse a retired quota source
until the owner reconciles the budget and selects ledger explicitly.

### 1. Add-ons live beside Muster

- An add-on is a directory under `addons/` with its own package, lock file
  and tests. It depends on no Muster crate, is not linked into any app, and
  Muster's layering rules do not apply to it. Nothing in Muster depends on
  it, except that musterd supervises the bundled l4forwarder. (was 0105,
  0507, 0534)
- Each add-on has its own path-filtered workflow
  (`.github/workflows/l4forwarder.yml`, `code-review-agent.yml`,
  `ax-agent.yml`), separate from the Muster core suite. (was 0105, 0507,
  0534)
- The remote desktop engines in `addons/remote-desktop` are decided in
  [ADR 0016](0016-remote-desktop.md), not here.

### 2. l4forwarder

- `addons/l4forwarder` is a standalone Cargo package with its own
  `[workspace]`. Each rule forwards one protocol from one listen address to
  one upstream IP literal: TCP byte for byte with half-close, UDP with one
  connected upstream socket per client, ended after `udp_idle_secs`
  (default 60). No DNS, no protocol awareness. (was 0105)
- Listeners bind specific addresses only; `0.0.0.0` and `::` are refused, so
  a rule for a vnet address never also exposes the upstream on the LAN. A
  listener that cannot bind retries every 2 seconds and never exits.
  (was 0105)
- Muster stays the authority. Reaching a forwarder at a vnet address still
  needs the accessing member's `net:<proto>/<port>` scope and the forwarding
  member's open port ([ADR 0002](0002-network.md)). (was 0105)
- Limits: 1024 TCP connections and 1024 UDP sessions per rule by default; a
  5 second upstream connect timeout. (was 0105)
- The helper ships in the Mac app at `Contents/Helpers/l4forwarder`, signed
  with hardened runtime as `dev.linsheng.muster.l4forwarder`; elsewhere it
  sits beside musterd. The standalone launchd deployment is gone;
  `l4forwarder --config <file>` still runs alone for development. (was 0107)
- musterd (`musterd/src/l4forwarder.rs`) only supervises the process. The
  configuration is `l4forwarder.json` in musterd's state directory: its
  appearance starts the helper, a change restarts it, its removal stops it.
  A file-system watch on the state directory reports each, with a 100 ms
  settle; a 5 second poll is used only where the platform has no watcher.
  The watcher is created on a blocking task. (was 0107, 0108)
- A helper that exits on its own restarts after 1 s, doubling to 60 s; a run
  of 60 s resets the delay. Its standard error goes through a pipe to
  `l4forwarder.log` in musterd's log directory, kept to two files of 8 MiB
  ([ADR 0022](0022-diagnostics.md)). A phone's embedded daemon never starts it. (was 0107)
- The helper cannot outlive musterd: it runs with `--supervised` and exits
  when its standard input closes. Stopping closes the input, waits 2 s, then
  kills; dropping the supervisor kills (`kill_on_drop`). (was 0107)
- SIGTERM and SIGINT end the helper at once, even while its input stays
  open, through `Runtime::shutdown_background()`; musterd then restarts it.
  (was 0328)

### 3. Web window

- The web window lends a member's own browser for exactly one origin. Its
  code is in `src/muster/crates/muster-web` (the window, no I/O of its own),
  `src/muster/crates/musterd/src/web.rs` (gate and upstream),
  `src/muster/crates/muster-browser` (the native messaging bridge) and
  `src/browser/agenthalo-extension` (the extension's `fetch`). It has no
  add-on directory. (was 0049)
- It listens on no TCP port. The owner reaches it on
  `<state>/web/window.sock` (0600 in a 0700 directory); members reach it
  through a `web` service stream, version 1, handed to `Window::serve` in
  process. (was 0049)
- `Permission::Browser` decides: `browser.view` reads (GET, HEAD, OPTIONS),
  `browser.control` acts (any method), both under the machine's
  `offer_agent` ([ADR 0003](0003-identity-and-access.md)). While the screen
  is locked the window is lent only with `allow_locked_control`. A `Gate` is
  asked before every request on a stream, so a revoked scope or a lock stops
  the next request. (was 0049)
- One origin by construction: an absolute request target is a 400, `CONNECT`
  a 405, a stream naming another origin finds no window, and a reply that
  ended off the origin is a 502 whose body is never served. A same-origin
  redirect is passed on as 302, or 303 after a non-GET. (was 0049)
- The browser fetches, not the daemon. The reader sends no `cookie`,
  `authorization` or `host` and receives no `Set-Cookie`;
  `Strict-Transport-Security` and `Content-Security-Policy` are dropped. The
  extension asks for no host permission at install
  (`optional_host_permissions`) and refuses an origin until the person
  grants that site. (was 0049)
- `LocalPolicy::web_window` holds the origin alone and is `None` by default.
  On the reader's side, `muster window <device> <origin>` holds a loopback
  port whose connections each open a `web` stream (`Access::LocalOnly`); a
  refused connection is answered as a 403 with the member's reason.
  (was 0049)
- The bridge has one deadline per operation: 3 s for a tab already on
  screen, 20 s for a `fetch`, whose frame may reach 768 KiB. (was 0049)

### 4. Background AX commands and admission

- `AxRequest` (`Access::LocalOnly`, never forwarded with `--target`) backs
  `muster ax apps`, `snapshot`, `press`, `focus`, `set-value` and `key`. Each
  prints one JSON object. Write verbs carry an op id and `--app`; the
  outcome is `applied`, `rejected` (nothing done) or `unknown` (it may have
  been done). `unknown` is the zero value and is never retried. A repeated op
  id returns the recorded outcome and never acts twice. A write whose reply
  was lost exits 3. (was 0534)
- What an outcome means is decided in Shared Rust: Accessibility errors are
  classified as in [ADR 0006](0006-accessibility-control.md); a key to an app
  in the background through `AXUIElementPostKeyboardEvent` is `unknown`.
  (was 0534)
- No coordinate clicks, pointer events, activation, `AXRaise`, menus, hotkey
  chords, clipboard or screenshots. (was 0534)
- Two backends implement `muster_agent::ax_agent::Os` on macOS, in the
  daemon's process. The Cua one, `muster-platform::macos::cua_ax` over the
  crate `muster-cua-ax`, uses Cua Driver's Accessibility code. The native one,
  `muster-platform::macos::ax_agent`, uses Muster's own. Everything in this
  section holds for both: musterd's checks run around either, and neither can
  relax them. (2026-12-26)
  - `muster debug ax-backend [auto|native|cua|status]` (LocalOnly) picks one.
    The choice is kept in the daemon's store and read for every request, so
    it needs no restart. `auto`, the default, is Cua. A stored value that
    cannot be read counts as `auto`.
  - A reference belongs to the backend that read it. After a switch it is
    refused as stale before its op id is spent.
  - If the Cua backend cannot read a window the app does have, or panics,
    the same snapshot is taken by the native one in what is left of the time,
    or in 1 s if that is more. A write never falls back: it might act twice.
    An app that has no window, stopped answering or used up the time is an
    error in both. The status line counts the fallbacks and gives the last
    reason.
- A snapshot asks an app for its web contents once per process. Both backends
  set `AXManualAccessibility`. Where a Chromium browser refuses it, as Chrome
  does, the Cua backend sets `AXEnhancedUserInterface`, and only for an app
  recognized as Chromium. The first snapshot waits up to 3 s for the page.
  (was 0534, amended 2026-12-26)
- The Cua backend asks a Chromium document for its pending changes, by an
  Accessibility hit test inside it, before it reads it. A covered or hidden
  window otherwise answers with the page from before the last action.
  (2026-12-26)
- `complete` is false when a snapshot stopped at a limit, could not read part
  of the window, or is of a Chromium app whose page may still come. With
  the Cua backend, an element that does not answer is skipped with what it
  holds while the app itself answers; at the third such element the snapshot
  stops. An element whose subrole cannot be read is taken for secure text.
  (2026-12-26)
- The Cua backend writes a value as a number to an AppKit control that holds
  one and as text elsewhere, and refuses words for a control that holds a
  number. It reads what the control holds in the same request that says it is
  not secure text, and sends nothing if that fails. A press answered with
  "unsupported" is `unknown`: some apps say so after acting. The outcome
  carries the value as it reads up to 300 ms later. (2026-12-26)
- Admission lives in `muster_agent::ax_agent`:
  - an optional app list separate from `LocalPolicy.ax_allowlist`. With
    `allowlist_enabled` off (default), all otherwise eligible apps pass.
    When on, only listed bundles pass and an empty list admits none.
    Older populated lists stay active. Editing or disabling the list
    preserves the other setting. Only the local owner changes this mode.
    Unreadable settings deny access and a reset starts restricted.
  - a fixed deny list the owner cannot override: Muster, loginwindow,
    SecurityAgent, System Settings, Keychain Access, Passwords, terminals,
    password managers, and the provider apps Muster drives itself;
  - a signature that satisfies `identifier "<bundle-id>" and (anchor apple
    or anchor apple generic)`; ad-hoc and unsigned apps are refused;
  - an unlocked console with no Locked Use cover or transaction
    ([ADR 0004](0004-locked-use.md)); the agent never opens a lease;
  - Accessibility granted to musterd;
  - local input wins: a write waits up to 3 s for the app's input to be
    quiet and is refused if the owner touched the app since the capture. That
    is checked again right before the write, and input during a write stops
    the next one (amended 2026-12-26). Keys are refused while a modifier is
    held;
  - secure text is never read or written;
  - references `<capture>.<index>` from the latest capture of at most 8 apps
    for 10 minutes; a write re-reads the element and refuses a changed one;
  - writes take the desktop-tasks turn and the Locked Use write guard.
  (was 0534)
- Snapshots cap at 2,000 nodes by default (at most 4,000) and 5 s, and
  truncate each string to 400 characters. (was 0534)
- This is the one exception to the rule in
  [ADR 0006](0006-accessibility-control.md) against arbitrary-app actions,
  and only within the limits above. (was 0534)

### 5. The AX agent's endpoint, key and gateway

- A Mac owner can select a named gateway and AX model in General
  ([ADR 0010 §5a](0010-conversation-view.md)). The daemon resolves this
  pair when opening a session, including for recovery. A change of the
  effective AX route or credential ends proxy sessions. The standalone
  AX endpoint remains the default when no profile is selected. Neither
  route changes the app list or exposes its key to the add-on.

- `AxAgentRequest` (LocalOnly: `GET`, `SAVE`, `TEST`, `CLEAR_KEY`, `SESSION`,
  `END_SESSION`, `ALLOW`, `REMOVE`, `USE_GATEWAY`) holds the base URL (HTTPS, or HTTP to
  loopback; default `https://api.anthropic.com`), the model, the auth style
  (`x-api-key` or `bearer`) and the app list. Changes run under one settings
  lock and carry only the fields they name. (was 0534)
- The base URL is the API root, without `/v1`: the gateway adds `/v1/…`
  itself. A final `/v1` path segment is taken off when the URL is saved, and
  when a URL stored with one is read, so `https://host/v1` and
  `https://host` are the same root. (amended 2026-12-19)
- Standalone discovery only considers
  `~/.config/magpie/gateway.json` for Magpie. A file counts while its `pid`
  is alive and its `addr` is reachable over loopback (a loopback address, or
  every address, then reached on 127.0.0.1 or ::1). Readable settings list
  the running gateways in `AxAgentStatus.gateways`. `USE_GATEWAY` saves its
  root with `x-api-key` through `SAVE`'s own steps. It stores the
  placeholder key `muster-ax-agent` when the root moves or no key is stored,
  and keeps a key already saved for that root; the model and apps stay. The
  app sends `USE_GATEWAY` with `if_unset` once per run, for the first gateway,
  when the settings hold no key and the default root. musterd checks that
  again under the lock and records the fill (`ax_agent.gateway_filled`), so
  settings filled once are never filled in again; the page's **Use** button
  sends it without `if_unset`. (amended 2026-12-21)
- Settings that cannot be read are never taken for the defaults; every
  action that needs them is refused and says why. `CLEAR_KEY` resets an
  undecodable record once the key is gone. (was 0534)
- The key is write-only in musterd's login-keychain item
  `dev.linsheng.musterd.ax-agent` / `api-key`. A key stays with the endpoint
  it was saved for: moving the API root without a new key is refused. The
  roots are compared as the gateway uses them, so another spelling of the
  same root, a trailing slash or a final `/v1` included, is no move.
  (was 0534)
- The add-on never sees the key. `SESSION` returns a loopback endpoint and a
  random 32-byte token valid for 12 hours. `musterd/src/ax_gateway.rs` binds
  127.0.0.1 only, accepts only safe `/v1/` paths with a live token, swaps in
  the real credential, forwards without following redirects and streams the
  reply. At most 32 sessions; a new key, base URL or auth style ends them
  all. (was 0534)
- The Mac has an AX agent page. Rust owns its state
  (`AxAgentStatus`). Swift and the experimental GPUI desktop viewer render
  it. The app core refuses `SESSION` and `END_SESSION` from the shell
  ([ADR 0018](0018-mac-app.md)). The viewer hides standalone credential
  controls when a named route is selected or its configuration is still
  loading. It sends only changed endpoint fields and keeps app list and
  recovery settings in separate requests. (was 0534)

- A local, default-off image setting applies only to native recovery
  ([ADR 0030](0030-native-ax-recovery.md)). It grants no screenshot tool,
  additional applications or image access to the add-on or remote peers.

- An AX selection can name a [managed group](0033-model-gateway.md).
  Under the settings lock, mint a Messages-only lease with a fixed alias.
  A missing or unusable member cannot select the standalone key. End the
  lease on expiry, session end or a successful change to its binding.
  Existing direct sessions keep their endpoint contract. No operation or
  app admission changes.

### 6. The ax-agent add-on

- `addons/ax-agent` is a Python package `ax_agent` (CLI `ax-agent`) on the
  Claude Agent SDK. `ax-agent run --app <bundle-id> "<task>"` opens a session,
  then runs the SDK with only the `mcp__ax__*` tools, `dontAsk`, no setting
  sources, a `PreToolUse` hook that denies everything else, and the loopback
  gateway as its endpoint. Conflicting credential variables are removed
  first. (was 0534)
- Every tool runs `muster ax …` with an allowlisted environment and only for
  the named app. Snapshot text reaches the model as untrusted content, with
  invisible characters removed and closing tags neutralized. (was 0534)
- An action budget (default 40 writes) and `--confirm` bound what a run can
  do; `--confirm` shows each write in full and refuses text over 4,000
  characters. An interrupted write is recorded as `unknown`. (was 0534)
- The Claude Code child runs with `CLAUDE_CONFIG_DIR` in the run's temporary
  directory, deleted afterwards. `ax-agent doctor` checks the CLI, the
  daemon, the settings and the app. (was 0534)

### 7. Code review agent

Its [README](../../addons/code-review-agent/README.md) describes every
setting. The decisions:

**Engine**

- `addons/code-review-agent` is a Python package `review_agent` (CLI
  `review-agent`) on the Claude Agent SDK. `review-agent emit <type>` queues
  an event in SQLite, idempotent by delivery id, and handles it at once or
  leaves it to a worker (`--no-wait`). A newer event for the same PR
  supersedes an older one; a per-review lease keeps workers apart. A worker
  that starts requeues what a dead worker of this host left running. (was
  0507; amended 2026-12-24)
- A review is `pr:<project>#<n>`, with one Claude session and one thread per
  Codex reviewer for all its rounds and operator questions. A requirement
  only groups PRs; the other PRs and related projects are checked out beside
  the reviewed one as read-only context. The database, not a session, is the
  source of truth: each prompt is rebuilt from it. (was 0507; amended
  2026-12-24)
- Findings come back as JSON-schema structured output and are reconciled by
  id and a fingerprint; a finding a person dismissed is never raised again.
  (was 0507)
- The agent is locked down: no setting sources, `dontAsk` with an allow list
  of read tools, its subagents and its MCP tools, and a hook that keeps file
  access inside the review workspace. Only a fix turn may write, inside a
  checkout of its own. (was 0507; amended 2026-12-24)
- Commands run in a fresh Docker container per command by default: no
  network, resource limits, no capabilities, the host uid. The `local`
  backend is for trusted repositories only: it passes an allowlist of
  environment variables, refuses Claude credentials, and turns model-chosen
  commands (`allow_exec`) off. Integration profiles need Docker. (was 0507,
  0508)
- For chat use, `--format im` (or `REVIEW_AGENT_FORMAT=im`) prints a short
  message. `[notify] command` is an argv list that receives the message on
  stdin, with `reply_to` passed back as `REVIEW_AGENT_REPLY_TO`; a failed push
  does not fail the event, and the send program gets no Claude credentials.
  (was 0508)

**Reviewing** (amended 2026-12-24)

- With several reviewers, each reviews on its own, then checks the others'
  findings. A finding that more reviewers refute than confirm is dropped and
  listed. Claude merges the rest. Who found and confirmed a finding is
  computed from ids, not taken from the model. Only Claude's failure fails a
  round.
- Codex reviewers run read-only, without approvals or web search, in a
  `CODEX_HOME` of their own, so the operator's servers, skills and
  instructions do not reach a review. `[codex] models` makes one reviewer per
  model.
- Each new blocker or major finding is then checked in a fresh session that
  sees only the finding and tries to reproduce it. A refuted one is dropped.
  An integration environment can be started for the round and is removed when
  it ends. With `[verify] models`, those models check every finding through
  Codex instead, each in a fresh read-only session, and then debate the
  contested ones with the reviewers. An author can withdraw its finding but
  not save it.
- The files to review are fixed before the round, and what was opened is
  recorded from tool calls, not from the model's word. Files nobody opened
  get one more turn; the report lists what is still unopened.
- Rules by file type are added for the paths in scope. The operator can add
  rules; those in a reviewed repository are never read, because a PR's author
  could steer the review with them.
- A round over 50 files or 5000 changed lines is split by directory into
  groups, one Claude subagent each.
- Reports are redacted before they are published.

**Models, money and sessions** (amended 2026-12-24)

- `auth.mode` is `api_key`, `subscription` or `gateway`; each removes the
  other modes' credentials. A gateway serves Claude and Codex, and no
  Anthropic credential reaches it. Claude and Codex have homes under
  `state_dir` (default `~/.code-review-agent`), apart from the operator's.
- A ledger estimates each turn's cost per model, by `[meters]` rules where a
  gateway charges in a unit of its own. It bounds the month and optionally
  each round.
- With `[desktop]` on, a Claude step can run in a Claude desktop session that
  Muster starts under a dispatch grant
  ([ADR 0004](0004-locked-use.md)). This happens when the budget or the
  gateway's spend cap is used up; with `always`, it is every step except the
  checks of single findings, which prefer the SDK. All sessions open in one
  folder, because Muster never adds a folder to the Claude app.
- A refused creation or send is repeated only when Muster says that nothing
  was sent. Instructions go through a file, because a long prompt does not
  survive the composer. A desktop turn's tool calls, opened files and tokens
  are copied from the session's own record; without the record the step still
  succeeds and coverage is unknown.
- The owner may archive or delete these sessions. An archived one is taken
  out of the archive with the app's own `claude://resume` link, and is
  continued; the app shows the session in its window meanwhile. A deleted
  one, or one the app does not restore in time, is replaced by a new session.
  The same holds when it happens while a turn runs. A session that Muster
  merely stops listing is not sent to again.
- Review Agent's own tools and its folder guard are missing in a desktop
  session, so its commands run on the Mac, outside the sandbox.

**Knowledge** (amended 2026-12-24)

- Memories the agent writes stay pending until a person approves them. They
  can be kept in a Git repository: its files are imported as active
  memories, and local ones are proposed on one branch or pull request.

**MCode through Tusk Server** (amended 2026-12-24)

- `review-agent mcode-notice` turns a notice passed on by Tusk Server into an
  event. Repositories are admitted by the globs in `[mcode] repos`. The Git
  host is the operator's setting and not a default.
- All reads and posts go through `tusk-mcode`. No call is retried. Findings
  are posted on their lines only while the PR is open at the reviewed head.
  The agent resolves its own comments, and approves only another person's PR
  that has the owner as reviewer and no open blocker or major. It never
  rejects a PR.
- In a comment thread the owner started, the agent may reply or resolve;
  elsewhere it only reports to the owner.
- The issues of the owner's own PR can be fixed. The model edits a separate
  checkout; the engine commits and pushes without force, after checking that
  the head has not moved.

**App** (amended 2026-12-24)

- On macOS the agent is a SwiftUI app around `review-agent app --shell`: the
  engine serves a token-guarded loopback API, prints one ready line and ends
  with its parent. The app decides nothing about reviews. Elsewhere the same
  API serves a web page.
- `packaging/build_app.py` builds it with its own Python and both SDKs. On
  the owner's Macs it is signed with a Developer ID, so macOS keeps its
  permissions across builds. It is no part of a Muster package or update
  feed, so the Velopack rule does not apply to it.

## Alternatives

- Per-service forwarding streams in musterd: they put per-service
  forwarding into the core. `ssh -L` and general-purpose forwarders have no
  retry while the vnet address is absent and no session limits. (was 0105)
- An agent the app registers, or one the helper installs itself: the app
  would decide when forwarding runs, or the helper would keep a lifecycle
  apart from Muster's and an old binary after an update. (was 0107)
- Watching the file itself, a reload command, or a shorter poll: an atomic
  save leaves a watch on a deleted file, a reload step can be forgotten, and
  polling wakes the daemon for nothing. (was 0108)
- musterd probing the forwarder's listeners: it would put knowledge of the
  rules into the supervisor. (was 0328)
- Letting a forward stream name a host, or a loopback HTTP proxy: either is
  an open relay. (was 0049)
- The web window on a loopback TCP port: loopback carries no identity, so
  any local process could use the person's session. (was 0049)
- The daemon fetching the origin itself: it would need its own copy of the
  person's cookies. (was 0049)
- A new `web` scope: one more roster word; the browser's view/control split
  already fits. (was 0049)
- Giving the AX agent the key, or spawning it from musterd with the key on a
  pipe: the key would leave musterd. (was 0534)
- Reusing `ax_allowlist` for the agent's apps: it also admits Locked Use, the
  scheduler and native creation. (was 0534)
- The code review agent as a Rust crate: there is no Rust Agent SDK.
  (was 0507)
- Relying on SDK session resume across rounds: sessions are cleaned up and
  grow without bound. (was 0507)
- A virtual model provider that answers the Agent SDK from a desktop session:
  the session runs its own tools, so the SDK would still see only the final
  answer, its repeated calls could start a session twice, and an app sign-in
  would serve as an API. (2026-12-23)
- Asking reviewers which files they read: a claim that may be wrong.
  (2026-12-23)
- The local backend as the default: a new configuration would run PR code
  on the host without saying so. (was 0508)
- Cua Driver's MCP server or its daemon beside musterd: a second process with
  Accessibility, its own permission prompts and its own idea of which app may
  be driven. (2026-12-26)
- Cua Driver's crates as a dependency: `platform-macos` brings screen
  capture, clipboard, pointer and private window-server code that this agent
  must never use, about 235,000 lines with what it depends on, and keeps the
  functions needed here private to itself. Five files of its Accessibility
  core are vendored instead, with their patch and digests
  (`src/muster/crates/muster-cua-ax/UPSTREAM.md`). (2026-12-26)
- Cua Driver's own tree walk: it renders text for a model, leaves out nodes
  it finds uninteresting, reads the menu bar and does not treat secure text
  apart. The walk is Muster's, on Cua's reads. (2026-12-26)

## Consequences

- l4forwarder runs as the logged-in user, so ports below 1024 are not
  available. A configuration change restarts it and drops its connections.
  The upstream sees connections from the forwarder, not the client.
  (was 0105, 0107)
- Granting `browser.view` also lends the web window for reading, and
  `browser.control` for acting. Chrome must run with the extension
  connected, or the window answers 502. Replies are bounded at 5 MiB and
  request bodies at 512 KiB; protocol upgrades are refused (501), so no
  WebSocket. One window carries one origin. (was 0049)
- An LLM can drive apps the owner listed, in the background, while the Mac
  is unlocked and uncovered. Text read from those apps goes to the
  configured endpoint. Prompt injection from app content can steer actions
  within the listed apps; the deny list, the budget and `--confirm` limit
  the damage but do not remove it. (was 0534)
- Any same-user process can call `muster ax` and mint a gateway token, as
  with every LocalOnly request. (was 0534)
- A snapshot leaves Chromium and Electron apps building their accessibility
  tree until they quit. With the Cua backend this includes Chrome, which
  kept its pages to itself before. A key to an app in the background is often
  `unknown`. The AX agent is macOS only; other platforms answer Unavailable.
  (was 0534)
- The review agent's credit ledger is an estimate; the provider's billing is
  authoritative. The local backend runs PR code as the owner. GitHub posting
  is opt-in through `gh`, MCode posting through `[mcode]`. (was 0507, 0508)
- Manual prerequisites: for the review agent, a Console key or plan, Docker
  and the project configuration; for the AX agent, an endpoint, a key, the
  app list and Accessibility for musterd. (was 0507, 0508, 0534)

## Verification

- l4forwarder: `cargo test` in `addons/l4forwarder` (including
  `tests/supervised.rs`); `musterd` unit tests in `l4forwarder.rs` for the
  watch, restarts and stop.
- Web window: `muster-web` unit tests (one origin, refusals, header rules),
  `musterd/src/web.rs` tests for the gate under lock and policy, and
  `src/browser/agenthalo-extension/adapter.test.cjs`.
- AX agent: `muster-agent` `ax_agent` tests (admission, deny list,
  references, outcomes, gateway files), `musterd` `ax_agent` and
  `ax_gateway` tests, the app core's `update::ax_agent` tests, and
  `pytest` in `addons/ax-agent` with a fake `muster` CLI.
- Code review agent: `ruff`, `pytest`, and `swift test` in `macos/`, in
  `addons/code-review-agent`.
- AX backends: `cargo test -p muster-cua-ax` (upstream's own tests
  included), `muster-platform` `cua_ax` and `ax_agent` tests, `musterd`
  `ax_backend` tests, `src/muster/scripts/check-cua-upstream.sh`, and
  `tests/harness/ax_backend`, which compares both backends in AppKit,
  Electron and Chromium apps against what the apps recorded. Last results:
  [AX-BACKEND-2026-12-26](../validation/AX-BACKEND-2026-12-26.md).
- Open: the AX agent against installed Muster with a real model and
  Accessibility; the review agent's Docker backend and a live catch-up
  turn; the web window from a phone WebView.

## Records it replaces

| Archived | Title | Outcome |
|---|---|---|
| [0049](archive/0049-web-window-onto-one-origin.md) | A web window onto one origin, fetched by the person's own browser | In force: §3 |
| [0105](archive/0105-l4forwarder-addon.md) | Forward loopback-only member services with the l4forwarder addon | In force: §1, §2; launchd deployment superseded by 0107 |
| [0107](archive/0107-l4forwarder-in-muster-app.md) | Ship l4forwarder in Muster.app and let musterd run it | In force: §2; 5 s polling superseded by 0108 |
| [0108](archive/0108-watch-l4forwarder-configuration.md) | Watch the l4forwarder configuration instead of polling it | In force: §2 |
| [0328](archive/0328-l4forwarder-exits-on-signal.md) | Let a supervised l4forwarder exit on a signal | In force: §2 |
| [0507](archive/0507-code-review-agent-addon.md) | An event-driven code review agent as an addon | In force: §1, §7; local backend defaults amended by 0508 |
| [0508](archive/0508-review-agent-on-a-personal-machine-via-chat.md) | Run the review agent on a personal machine from a chat | In force: §7 |
| [0534](archive/0534-an-ax-agent-addon-with-background-ax-commands.md) | An AX agent addon, driving owner-chosen apps through background `muster ax` commands | In force: §4–§6; its amendment of the Accessibility control rule is carried in ADR 0006 |

## Amendments

- 2026-12-30. Use the existing local settings contract in the GPUI
  experiment. Avoid unintentional credential or application changes when
  editing a different field. Verify named routes, omitted fields, stale
  confirmations, older host switches and both unreadable states with
  synthetic projections.

- 2026-12-29. Removed retired discovery and quota dependencies to avoid background calls. Verify AX fixtures and both Python add-on suites.

- 2026-12-29. Route AX model calls through a restricted lease so provider
  credentials remain in musterd. Verify the loopback and installed CLI tests.

- 2026-12-25. Move AX settings to their own page. Keep image consent for
  native recovery separate from add-on permissions. Test its default and
  persistence with the isolated settings store.

- 2026-12-24. Make the list optional so eligible apps can be used without
  setup. Verify mode changes, legacy lists, fixed refusals and recovery
  with the AX rules and daemon settings tests.

- 2026-12-24. Allow choosing a named AX gateway and model independently
  of the speech and translation routes. Reuse the existing proxy to keep
  credentials inside musterd. Verify with `llm::` and `ax_gateway::` tests.

Later changes to this decision rewrite the sections above and add a dated
entry here: what changed, why, and how it was verified.

- 2026-12-19: the AX agent's base URL drops a final `/v1` (§5). The gateway
  forwards `{root}/v1/…`, so a root entered as `http://127.0.0.1:3425/v1`,
  the way OpenAI-style settings and many gateways' docs write it, sent every
  request to `/v1/v1/…`. The endpoint answered 404, `muster ax test` said
  only "check the key, the auth style and the API base URL", and the Agent
  SDK reported the 404 as a model that may not exist. Fixing it took a new
  key, because the old rule counted `/v1` as another root. Now
  `ax_agent::Config::saved` stores the root without it, and
  `Config::base_url` reads a root stored with it the same way. A setting
  saved before therefore works as it is, keeps its key, and reads back
  without `/v1`. The key still never reaches another origin, and requests
  still stay under the path the owner entered. Only a whole final `v1`
  segment goes; `/apiv1`, `/v1beta` and `/v1/anthropic` stay. Verified by
  `muster-agent` test `a_root_entered_with_its_v1_is_the_same_root`, and on
  a Mac whose stored root ended in `/v1`: after the upgrade `muster ax status`
  read the root without it with the key still stored, `muster ax test`
  answered HTTP 200, and the gateway's `POST /v1/messages` went from 404 to
  200.
- 2026-12-21: the AX agent fills its endpoint in from a CatBoss or Magpie
  gateway running on the Mac (§5). Setting it up meant finding the gateway's
  port and knowing that it takes any key while it holds no gateway keys.
  Both gateways already write `~/.config/<name>/gateway.json` while they
  serve. musterd now reads it, lists the running gateways in the status,
  and takes `USE_GATEWAY`. The app fills in settings never set up once,
  and the Integrations page offers a **Use** button per gateway. A gateway
  that listens on a LAN address only is left out, because an owner endpoint
  takes plain HTTP to loopback only. A file left behind by a gateway that
  quit names a dead process and is left out too. The fill goes through
  `SAVE`, so a key still never follows a moved root. It is recorded, so an
  owner who moved away from the gateway is not moved back. Verified by
  `muster-agent` tests `a_gateway_is_reached_over_loopback_while_its_process_lives`
  and `catboss_is_preferred_and_odd_files_are_no_gateway`, `musterd` test
  `a_running_gateway_fills_in_settings_never_set_up_once`, and app-core test
  `a_found_gateway_fills_in_unset_settings_once`.
- 2026-12-22. The daemon also runs a constrained AX agent for native
  recovery (ADR 0006). The external add-on still cannot drive providers.
  Inside an authorized operation the agent can select one of the native
  read and recovery tools over its existing model gateway. Only fixed
  stage names, provider type and structural counts leave the controller.
  A generic background session would lose the operation's authority and
  delivery history. No key or general-purpose action handle reaches the
  model. Check refusal, malformed replies, gateway lifetime and real model
  availability separately.
- 2026-12-24: §7 covers what the code review agent became between 2026-12-17
  and 2026-12-23: several reviewers that check each other, checks of single
  findings, coverage, rules and groups, a knowledge repository, MCode through
  Tusk Server, a model gateway, Claude desktop sessions and a native macOS
  app. The pull request's branch held these as records 0537 to 0539 and 0542
  to 0546, written before the numbering restarted. They never reached `main`,
  and three of those numbers name other archived records, so they are merged
  here; the branch's history keeps their text. Verified by the add-on's tests
  and on the owner's Mac: MCode reviews with four reviewers posted through
  Tusk Server; one of 135 files was split into 9 groups with every file
  opened, and its three major findings were checked. Its main session ran on
  the desktop, and the checks moved there because the gateway's cap was used
  up. One fix was pushed and the next round confirmed it.
- 2026-12-24: a desktop session that was archived or deleted no longer fails
  its task (§7). The owner archived ten finished review sessions at once.
  Muster refuses to send to an archived session and says that nothing was
  sent, which the add-on read as a busy window: four tasks asked again every
  minute and would have failed after 30. A session archived while it ran would
  have been waited for until the turn's time limit. Muster has no unarchive
  action. The mark that the Agent SDK's `unarchiveSession` leaves next to a
  session's record was tried first and dropped: the app applies it only when
  its window lists the terminal's sessions, which took 12 seconds once and did
  not happen in 40 minutes another time. The app's resume link
  restored one within 10 seconds. Verified by the add-on's tests, and on the
  owner's Mac: a step continued an archived session in place in 21 seconds.
  Replacing a deleted session is covered by the tests only: at the time Muster
  refused every new session, because the Claude window showed several notices
  at once and Muster dismisses only a single one.
- 2026-12-24: a desktop session's first message starts with the title it
  should have, the repository, the pull request's number and "review" or
  "fix" (§7). The app names a session after its first message, which only
  named an instructions file, so the list showed titles such as "Review log"
  with a time stamp. Opening the message with the name alone was tried first;
  the app reworded it and dropped the repository. Verified by the add-on's
  tests, and on the owner's Mac by the title of one new session. Sessions that
  exist already keep their titles.
- 2026-12-24: findings can be checked by models of their own (§7,
  `[verify] models`), and a capped step continues the pull request's desktop
  session. The checks used one new Claude session per finding. When the
  gateway's cap for Claude was used up, each opened a desktop session, so one
  round showed three sessions with nearly the same title, although the
  gateway's other models have a quota of their own. The owner chose the roles:
  Claude leads on the SDK and moves to the desktop only without budget, one
  other model reviews, three more check, and all of them debate before Claude
  concludes. The price is that these checkers read code and run nothing.
  Verified by the add-on's tests, and with two real checker models on a small
  file: at first they answered with a review, which was filled up into an
  empty list of verdicts, so checkers have a prompt of their own and an answer
  of another kind is asked for again. On the owner's Mac one review round then
  ran with three checkers: they checked six findings two reviewers had both
  reported, the lead continued its desktop session after the cap refused the
  SDK, and no further session was opened. The checks took 21 of its 26
  minutes, because a round waits for its slowest checker.
- 2026-12-24: the review agent does housekeeping at set times (`[schedule]`,
  the add-on's `maintenance.py`). No event ever said that a pull request was
  closed, so 37 reviews were still open, 26 of them of merged or declined
  pull requests, with their checkouts and desktop sessions. The app now asks
  the code host, closes them and removes the checkouts, but keeps unsaved
  work. It does not archive desktop sessions itself: Muster's archive action
  failed three times in a row on the owner's Mac, because the app's menu did
  not appear in time, so a scheduled task of the Claude app archives the
  sessions the agent lists. The lead reviewer can also tidy the memory. It
  only proposes; the code merges pending entries into pending ones, and
  archives an active entry only when another active one covers it, so the
  owner's approval stays the only way in. Verified by the add-on's tests and
  by one closing run on the owner's Mac.
- 2026-12-24: the review agent remembers what it refuted. Each round's
  prompt now lists the findings that earlier rounds of the pull request
  refuted, with the evidence and the commit. On one real pull request the
  same wrong finding was reported and refuted in three rounds in a row. The
  list asks for new evidence and does not filter in code, because a later
  commit can make a refuted finding true. A pull request that has used up
  `max_rounds` is now told so in one comment, since pushes after the limit
  were skipped without a word. Verified by the add-on's tests.
- 2026-12-26: Cua Driver's Accessibility code becomes the default backend of
  the AX agent, in musterd's own process, and the native one stays as a
  switch and a fallback (§4). The native backend never saw a page in Chrome,
  which refuses `AXManualAccessibility`, yet called the snapshot complete. In
  a covered Electron window it read values from before its own writes. Cua
  Driver had solved both. Five of its files are vendored behind a facade that
  cannot raise, activate or post input. The price is that Chrome keeps its
  full accessibility tree until it quits, once the agent has read it. An
  independent review of the change also found that input of the owner's during
  a write's checks or its read-back went unnoticed, in both backends; the
  input is now compared again right before the write, and a write no longer
  moves the baseline. Compared on one Mac in AppKit, Electron and Chromium
  fixtures and, through musterd, in TextEdit. Not tested: the signed and
  installed app, a window on another Space or minimized, and an Intel Mac.
  [Results](../validation/AX-BACKEND-2026-12-26.md).
