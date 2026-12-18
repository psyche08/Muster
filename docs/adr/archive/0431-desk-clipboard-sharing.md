# ADR 0431: Clipboard sharing over `desk.v1`

- Date: 2026-12-10
- Status: Superseded by [ADR 0017](../0017-desk-and-displays.md) on 2026-12-18 (was: Proposed; source and narrow checks only, coordinator checks and device acceptance pending)
- Domain: desk
- Related: slice S11 of the desk plan
  ([desk-plan.md](../../architecture/desk-plan.md)) and
  [desk-and-displays.md](../../architecture/desk-and-displays.md) §3, §4.1,
  §4.2, §4.3, §4.7, §5.9, §6.3, §6.7, §10, §11 (UC 17, 28, 29), §13 (A14),
  §14 item 5; umbrella ADR 0421; ADR 0426 (receiver-owned grants and
  `DeskPolicy.send_clipboard`); ADR 0428 (the `desk.v1` service this slice
  extends); S9 (ADR 0429) wires the macOS adapter and starts the service

> **Note (2026-12-11).** [ADR 0455](0455-one-sharing-switch.md) removes the
> sender's switch "Send this Mac's clipboard" (`DeskPolicy.send_clipboard`,
> `DeskOptions.send_clipboard` and `muster desk options --send-clipboard`):
> the clipboard follows this Mac's one sharing switch and each Mac's one
> share right. The sender's gate also needs the peer's
> `Status.rights_for_you.clipboard` and, over a relayed PeerLink path, the
> peer's relay right; the receiver's fence refuses a clip that came over a
> relayed path while this Mac's `allow_relay` is off. The helper runs while
> some Mac is shared. The clip model, the streams, the helper and the
> exclusion of concealed copies stay as decided here.

## Context

Flowbar shared the clipboard between the Macs of one desk: a copy on one
Mac appeared on the others, with every representation kept, never echoed
back, and with every pasteboard call isolated in a child process so a
stalled pasteboard owner could not stall input. Muster takes this over on
the `desk.v1` service of ADR 0428, under the same receiver-owned grants as
input (ADR 0426):

- each direction needs the receiver's own `clipboard` right for the
  sender, and the sender's own switch, "Send this Mac's clipboard";
- Pause, "Pause Sharing and Quit", the chord, a stopped run and the
  interruption stop must stop the clipboard both ways (§5.9);
- a password manager's concealed copies must never leave the Mac.

The slice landed in two commits. This record covers both:

1. the clipboard model in `muster-desk`, the clip payload in `desk.proto`,
   the pasteboard helper `muster-panel --desk-pasteboard` and musterd's
   client for it;
2. musterd's clipboard service (`desk/clip.rs`): the helper's lifetime,
   clip streams both ways, both halves of the gate,
   `DeskOptions.send_clipboard` and the CLI.

## Decision

### 1. The clipboard model (muster-desk `clipboard`, open module)

- **A clip** is up to 32 pasteboard items, each with representations of
  the supported types (plain text, RTF, HTML, PNG, TIFF, URL), at most
  8 MiB of data in all. File URLs, file promises and private types are
  never sent.
- **Which copies a Mac sends** (`read`, `Watcher`). A board that carries a
  concealed, transient or auto-generated marker (the nspasteboard.org
  conventions), or this desk's remote marker, is not read further and not
  sent. Otherwise every supported representation of each item is kept in
  the board's order. A board that changed while it was read waits for the
  next poll, and the same copy is sent once.
- **Reading** (`Watcher::set_reading`). While reading is off, the watcher
  follows the change count alone: a changed board is taken as seen and
  never read. The first poll after reading turns back on takes the board
  as seen too, so a copy made while it was off is never sent later.
- **No echo.** A received clip is written with the remote marker on every
  item, and the watcher takes the change count after its own write as
  seen. A remote write is never a copy, so it is never sent on.
- **A transfer** is one clip stream: a `ClipHeader` naming the sender's
  run epoch, then 256 KiB `ClipChunk`s whose data is the clip encoded as
  `ClipPayload`. `Receiver` refuses a gap, an overlap, an overrun, a
  misplaced `last` and anything after the end, and checks the clip once
  it is whole.
- **The gate, both halves** (§6.3): `SendGate` for the sender, `Fence` for
  the receiver, and `helper_wanted` for the helper's lifetime. They are
  pure; musterd supplies every fact.

### 2. The payload (desk.proto)

`ClipPayload { repeated ClipItem items }`, `ClipItem { repeated
ClipRepresentation representations }`, `ClipRepresentation { string uti;
bytes data }`. A clip stream's chunks carry it, and musterd and the helper
pass clips to each other in the same encoding.

### 3. The pasteboard helper and its client (muster-platform, MusterMacShim)

- **The helper** is `muster-panel --desk-pasteboard`. It makes every
  pasteboard call on its own main thread through `Desk/Pasteboard.m`, and
  answers one request at a time from stdin: the change count, a read of
  the board, or a write of a received clip. The protocol is
  `pasteboard_wire`: length-prefixed frames, a `Ready` announcement with
  the protocol version first, and stdin's end stops it.
- **The client** (`macos::pasteboard_client`) polls the change count
  every 150 ms and reads the board only when it changed and reading is on.
  Reading starts off; musterd turns it on (`set_reading`). It gives every
  call 2 s (§10, a stalled owner): past that the helper is killed and
  every later call fails. `Ready` must come within 5 s. A stopping helper
  has 500 ms before it is killed, and dropping the client kills it.
- **Responsibility.** musterd spawns the helper as an ordinary child, like
  the other panel modes, so a pasteboard privacy prompt should name
  musterd's responsible identity (§3, §14 item 5). Devices must confirm
  this.

### 4. The clipboard service (musterd `desk/clip.rs`)

The desk engine owns one `Clipboard` and gives it the facts it needs. Each
peer's `Route` is the sender's gate; its `FenceFacts` are the receiver's.

- **Declaring CLIP.** A Mac declares `Features::CLIP` in every `Hello` only
  when its service runs with a pasteboard launcher. Each side keeps the
  peer's features per link.
- **The helper's lifetime** (§3). On every engine tick, the helper runs
  only while `helper_wanted(enabled, run.active, stopped_reason set, any
  grant has clipboard)`. When it stops being wanted:
  - every transfer is aborted both ways;
  - every partial assembly is dropped, and so is the clip waiting to be
    written;
  - the helper is stopped.

  That covers Pause, the interruption stop and the last clipboard right
  removed. "Pause Sharing and Quit" is a Pause (`SetEnabled{false}`,
  menu-bar-ui §4.12): the helper ends and transfers abort on that path,
  and then the app quits while musterd keeps running. The chord, a
  received `run.active = false` and a new epoch also abort every transfer
  at once, in `run_changed`. Separately, when the desk service or musterd
  stops, the engine aborts everything and waits for the helper to end. A
  helper that exits by itself is started again after 1, 2, 4 … 32 s.
- **Reading only when a copy can go somewhere** (§6.3, §14 item 5). Every
  tick also tells the helper whether to read: only while some peer's
  `Route` allows a copy now. With "Send this Mac's clipboard" off, this
  Mac locked or covered, or no peer available, the helper follows the
  change count alone and never reads the board. A Mac that only receives
  therefore reads none of its own copies, and a copy made while reading
  was off is not sent once it is back on.
- **Sending** (X to Y, on X's link to Y). A copy the helper reports goes to
  each peer whose `SendGate` allows it now: X takes part and is neither
  locked nor covered, X's grant for Y has `clipboard` (`authorize(Y,
  Desk(Clipboard))` on X), X's `send_clipboard` is on, Y declared `CLIP`,
  and Y's latest `Status` is `AVAILABLE`. Each transfer opens its own
  stream:
  - `Hello{CLIP}` with the link's nonce, the header under X's run epoch,
    the chunks, then the end of the stream;
  - encoding and writing run on the transfer's own task, never the
    engine's;
  - per peer one transfer is in flight and one copy waits behind it, and a
    newer copy replaces the waiting one (§4.7).

  The transfer is delivered when Y ends its half of the stream; a reset
  is a refusal. Every tick checks each transfer's gate again and aborts
  one that no longer holds (§6.7, loss of `clipboard`), and a closed link
  aborts the transfers on it.
- **Receiving** (Y from X). A clip stream binds to X's control link with
  the same nonce, and parks like an input stream until it does (§4.2). It
  is reset:
  - with `UNBOUND_CODE` if Y declared no `CLIP`, or X declared none on
    that link;
  - with `CLIP_REFUSED_CODE` if Y's helper is not running.

  Y checks the `Fence` at the header, before any chunk is buffered, and
  again at every chunk and every tick:
  - `authorize(X, Desk(Clipboard))` on Y;
  - Y's own `run.active`;
  - `ClipHeader.epoch == run.epoch`;
  - X's last `Status` is not `PAUSED` or `STOPPED`.

  A refusal resets the stream with `CLIP_REFUSED_CODE` and drops what it
  held. A complete clip goes to the helper with the remote marker; the
  latest wins, and the stream's send half is finished. A newer clip stream
  on the same link replaces an older one. A stream that moves nothing for
  10 s is aborted. Malformed clip data counts as a protocol error on X's
  link.
- **Bounded engine inbox.** A clip stream's reader hands the engine one
  header and no more chunk bytes than that header names (at most
  `MAX_PAYLOAD`). A peer cannot queue more than one clip in the inbox that
  input shares.
- **Stream priorities** (§4.2). Control send halves get quinn priority 2,
  input 1 and clips 0, so a large clip never holds up a key or a
  `ReleaseAll` on the same connection.
- **Reset codes.** `CLIP_REFUSED_CODE = 0x6465_0004` (the receiver's fence,
  or no helper) and `CLIP_ABORTED_CODE = 0x6465_0005` (a pause, the chord,
  a stopped run, a lost right or link, a newer transfer, or idle).
- **Status.** `Rights.clipboard` in each `Status` is now
  `authorize(peer, Desk(Clipboard))`, like `input`.
- **The helper on macOS.** `clip::panel::PanelLauncher` starts the bundle's
  `muster-panel --desk-pasteboard` through `PasteboardClient::spawn`. S9
  (ADR 0429) calls it: `Daemon::start_desk_adapter` starts the service
  with `Spec::Mac` and the `PanelLauncher`, so the shipped macOS daemon
  declares `CLIP` and shares the clipboard.
- **Tests.** `FakePasteboard` is a board in memory behind a stand-in
  helper that runs the real `Watcher`, starts not reading like the real
  client, and counts reads of its contents.
  `Daemon::start_desk_with_pasteboard` starts the service with it.
  `Daemon::start_desk` starts without one, and that Mac declares no
  `CLIP`. `DeskSnapshot.clip` (`ClipView`) and
  `DeskHandle::delay_clip_chunks` let tests watch and slow transfers.

### 5. The owner's switch and the CLI

- `DeskOptions.send_clipboard` sets `DeskPolicy.send_clipboard`, the
  sender's master switch. An absent field keeps its value, and the switch
  never widens a grant.
- `muster desk options --send-clipboard on|off` sets it, and `muster desk
  status` prints it.
- The Swift and HarmonyOS bindings were regenerated with the pinned
  generators.

### Departures from the design

- **The receiver also checks the sender's declaration.** §4.1 says a
  sender never opens a clip stream without the peer's `CLIP`. This slice
  also resets a clip stream whose control link did not declare `CLIP`, so
  a peer that never declared it cannot send one.
- **No helper, no stream.** A clip stream that arrives while the
  receiver's helper is not running is refused before it is read. This is
  stricter than "refuse at the header", and it cannot apply anything.
- **Delivery.** The design does not say how a sender learns the outcome.
  Here the receiver finishes its half of the stream on success and resets
  it on refusal, and the sender waits up to 10 s for that.
- **Stream priorities.** §4.2's priorities were not applied by S8 (every
  stream used quinn's default). This slice applies them, since its
  guarantee that input is unaffected depends on them.
- **No read without a route.** The design gates what a sender exports
  and runs the helper while any pair has clipboard rights. This slice
  also keeps the helper from reading the board while no copy could be
  sent, so a receive-only Mac does not fetch the person's copies for
  nothing, and does not risk a pasteboard privacy prompt for them.

### Proto numbers

These numbers are new. On 2026-12-10, `origin/main` (`0517ea64`) and every
local and `origin` branch (53 refs) were checked. No ref uses
`DeskOptions` field 3. `ClipPayload`, `ClipItem` and `ClipRepresentation`
exist only on this branch.

- `muster.proto` `DeskOptions`: `send_clipboard = 3` (`optional bool`),
  the number ADR 0428 left for it.
- `desk.proto` (package `muster.desk.v1`), new messages:
  - `ClipPayload`: 1 `items`;
  - `ClipItem`: 1 `representations`;
  - `ClipRepresentation`: 1 `uti`, 2 `data`.
- `ClipHeader`, `ClipChunk`, `Role.CLIP` and `Hello.features` were
  defined by ADR 0428 and are unchanged.

## Alternatives

- **Reading the pasteboard in musterd.** Rejected: a pasteboard owner can
  take seconds to provide a lazy value. musterd's runtime carries the desk
  links and input, so every call goes through a helper that can be killed
  (Flowbar's `DeskClipboardWorker` did the same).
- **The clip on the control stream.** Rejected (§4.2): an 8 MiB value
  would sit in front of `ReleaseAll` and admission frames, and would break
  the 64 KiB control frame bound.
- **One long-lived clip stream per link.** Rejected: a stream per transfer
  lets either side end one transfer with a reset that carries its reason,
  with no framing of its own for "aborted".
- **Only the sender checks.** Rejected (§6.3): the receiver owns the
  right. A sender that ignores the receiver's pause or a stale epoch must
  still apply nothing.
- **A queue of copies per peer.** Rejected (§4.7): only the latest copy
  matters, so one transfer in flight and one waiting is enough.

## Consequences

- With S9, copies move between Macs of one desk in both directions, under
  each receiver's own right and each sender's own switch. They stop at
  once on Pause, the chord or a stop.
- The helper runs only while some pair has clipboard rights and this Mac
  takes part. With no clipboard grant, no process touches the pasteboard.
  While no copy could be sent (sending off, locked, covered, no peer
  available), the helper reads only the change count.
- `DeskStatus` gains no clipboard state. The menu bar's projection of the
  switch is S16 and S18.
- No display text is added: musterd's log lines are English diagnostics,
  and the CLI's `send clipboard: true|false` follows the existing status
  line. musterd and muster-cli are outside `check-i18n`'s scope.
- **Provenance.** These follow Flowbar's MIT code and carry headers citing
  `docs/third-party/flowbar-MIT.txt`:
  - `clipboard.rs` and its tests (`DeskClipboard.swift`);
  - `Pasteboard.m` (`DeskPasteboard`);
  - `macos/pasteboard.rs` (`DeskClipboardWorker.swift`);
  - `tests/pasteboard.rs`;
  - `desk_service.rs` for UC 17, now included in the notice's S11 test
    entry.

  `desk/clip.rs` is new code. No clean-room module (DESK_INPUT_SPEC) was
  changed.

## Verification

### Run by the slice author (2026-12-10, macOS build Mac)

Every cargo run followed `cargo clean -p muster-proto -p muster-desk
-p muster-platform -p musterd -p muster-cli` in the same build lock, because
other worktrees share the target directory. The runs below are on the tree
of commit 2 and cover both commits.

- `cargo check -p muster-desk -p muster-platform -p musterd -p muster-cli
  --tests`: pass.
- `cargo clippy -p musterd -p muster-cli --tests` and `cargo clippy
  -p muster-desk -p muster-platform --tests`: no warnings in any file this
  slice changed. With `-- -D warnings` the run stops at the existing
  `muster-agent` `projection.rs:240` warning (`clone_on_copy`). Other
  warnings in untouched musterd files are unchanged.
- `rustfmt --edition 2024` on the changed Rust files.
  `cargo fmt -p musterd -p muster-cli -- --check` reports only two
  untouched files (`examples/local-dev.rs`, `desktop_session/occupancy.rs`).
- `cargo test -p muster-desk`: 173 tests pass, including
  `clipboard::representations_kept_remote_write_not_echoed`,
  `clipboard::chunking_rejects_missing_and_unsupported` and
  `clipboard::header_epoch_and_run_active_fence`.
- `cargo test -p muster-platform --lib -- pasteboard`: 6 pass
  (`pasteboard_wire` round trip, malformed frames, the helper loop; the
  client's ready deadline, stall kill and helper exit).
- `cargo test -p muster-platform --test pasteboard`: 2 pass
  (`native_board_reads_and_writes_items`, `private_board_round_trip`), on
  private named pasteboards, never the general one.
- `cargo test -p musterd --test desk_service` with the three new tests by
  name: all pass, three runs in a row (about 9 s together):
  - `clipboard_three_nodes_8mib_no_echo_input_unaffected`: three Macs, each
    copying an 8 MiB text in turn. Each reaches the other two, each Mac
    copied once and applied twice, nothing more moves after 400 ms, every
    key Mac-A typed on Mac-B arrived, Mac-A is still on Mac-B, and
    `INPUT_OVERLOADED` is 0;
  - `clipboard_stops_on_pause_and_chord`;
  - `no_clip_stream_without_feature_bit`.
- One existing test, `two_nodes_bidirectional_input_and_pause`, was also
  run by name after the priority change: pass. No other existing
  `desk_service` test was run.
- `cargo test -p musterd --lib` by name: `desk::clip::tests::
  one_in_flight_and_the_newest_pending`,
  `desk::clip::tests::reader_budget_bounds_a_stream`,
  `desk::tests::send_clipboard_option_written_alone` (new) and
  `desk::tests::desk_requests_refused_from_a_member` (its `SetOptions`
  gained the field): pass.
- `cargo test -p muster-cli --bin muster` by name:
  `desk_options_send_clipboard_alone` (new) and
  `desk_commands_parse_and_reset_needs_json`: pass.
- `xcrun clang -fsyntax-only -Wall -mmacosx-version-min=14.0 -fobjc-arc
  Sources/Desk/Pasteboard.m`: no diagnostics.
- `src/native/apple/MusterApp/scripts/gen-protos.sh` with the pinned
  `protoc-gen-swift` 1.38.1, and the HarmonyOS `gen-protos.sh` with the
  local pbjs: only `DeskOptions.send_clipboard` changed. Then
  `swift build --target MusterCore`: pass.
- `scripts/check-adr.sh origin/main` (decision records present),
  `scripts/check-public-content.py` (0 findings),
  `scripts/check-i18n.py` and `src/muster/scripts/check-layers.py` (29
  crates follow the layer map): pass.

### Review round (2026-12-10, macOS build Mac)

Two reviews found four issues, and all four are fixed:

- `NOTICES` in `clip.rs` was a top-level constant used only by the
  macOS-only `panel` module, so non-macOS builds would warn that it is
  unused, and `-D warnings` would fail. It now lives in `panel`.
- The helper read every copy while nothing could be sent. Reading is now
  gated, as described in section 4 ("Reading only when a copy can go
  somewhere").
- This record and two code comments said "Pause Sharing and Quit" stops
  the desk service. They now describe it as a Pause, and the service-stop
  path as a stop of the service or musterd.
- A test's doc comment in `muster-cli` had moved onto the new test; it is
  back on `printed_layout_applies_as_is`.

Each run below followed `cargo clean -p muster-proto -p muster-desk
-p muster-platform -p musterd -p muster-cli` in the same build lock.

- `cargo check -p muster-desk -p muster-platform -p musterd -p muster-cli
  --tests`: pass, no warnings.
- `cargo clippy` on the same crates with `--tests`: no warnings in any
  changed file. The warnings listed above for untouched files are
  unchanged.
- `rustfmt --edition 2024` on the changed Rust files.
- `cargo test -p muster-desk`: 174 pass, including the new
  `clipboard::not_reading_reads_nothing_and_sends_nothing_later`.
- `cargo test -p muster-platform --lib -- pasteboard`: 6 pass.
  `cargo test -p muster-platform --test pasteboard`: 2 pass.
  `private_board_round_trip` now also checks that a copy made before
  reading is turned on is never reported.
- `cargo test -p musterd --test desk_service` (the whole file): 29 pass.
  These include the new `clipboard_not_read_while_sending_is_off`, which
  checks that with "Send this Mac's clipboard" off, Mac-A receives Mac-B's
  clips but never reads its own board. `clipboard_stops_on_pause_and_chord`
  now also checks that Mac-B does not read its board while its only peer
  is paused. Then the four clipboard tests ran twice more by name: pass.
- `cargo test -p musterd --lib` by name (`desk::clip`,
  `send_clipboard_option_written_alone`,
  `desk_requests_refused_from_a_member`): 4 pass.
- `cargo test -p muster-cli --bin muster` by name
  (`desk_options_send_clipboard_alone`, `printed_layout_applies_as_is`,
  `desk_commands_parse_and_reset_needs_json`): 3 pass.
- `xcrun clang -fsyntax-only` on `Pasteboard.m`: no diagnostics. Both
  `gen-protos.sh` scripts: no diff. `swift build --target MusterCore`:
  pass.
- `check-adr.sh origin/main`, `check-public-content.py`, `check-i18n.py`
  and `check-layers.py`: pass.

No non-macOS target was built. This Mac has no Linux target installed, so
the `NOTICES` fix rests on reading the code. The coordinator's L block
confirms it.

### Coordinator checks still to run

- C;
- R `-p muster-desk -p muster-platform -p musterd` (whole crates, every
  existing `desk_service` test included);
- G;
- X+ios;
- L+apple+swift (L builds musterd for Linux with `-D warnings`; this
  record's own checks never built a non-macOS target).

### Only devices can show (A14 and this slice's own)

- **A14.** Clipboard across three Macs: text, RTF, PNG and an 8 MiB item,
  with no echo. Concealed copies from a real password manager are not
  sent. Record any pasteboard privacy prompt and the identity it names.
- **After Pause.** Pause sharing on Mac-A, then copy on Mac-A: nothing
  arrives on Mac-B.
- **Sending off.** Turn "Send this Mac's clipboard" off on Mac-A, then copy
  on Mac-A: nothing arrives on Mac-B, and macOS raises no pasteboard
  prompt for the copy. Mac-B's copies still arrive on Mac-A.
- All three need S9, which starts the service with the real adapter and
  the `PanelLauncher`.

### Unverified

- Pasteboard privacy prompts on macOS 26 and later for a background helper
  spawned by musterd, and which identity they name (§14 item 5). Also
  whether polling the change count alone, while reading is off, ever
  raises one.
- The concealed types real password managers put on the pasteboard. The
  tests use the nspasteboard.org markers.
- `PanelLauncher` itself: no test starts the bundle's helper through the
  desk service. Its client and helper are tested directly (above).
- Throughput and the effect on input over a real LAN or relay. The tests
  run on loopback.
