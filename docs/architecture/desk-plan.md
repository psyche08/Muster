# Flowbar Universal Control and Displays in Muster: Implementation Plan

> **Clean-room modules: do not read on.** Authors and reviewers of the clean-room input modules of `muster-desk` and of the input shim work only from [DESK_INPUT_SPEC.md](../DESK_INPUT_SPEC.md) and the sources its R3 allows; this plan derives from material R3 forbids them.

Part of the [Muster architecture](../ARCHITECTURE.md), §3.6.8. Section numbers are shared across all parts; this part's own sections (§0–§3) are local to it and are cited from elsewhere as "desk-plan §*n*".

- Status: the delivery plan of the desk and displays, kept for its slice scope, checks and device steps. Slices S1–S9, S11, S12 and S14–S18 are built; their records are archived and consolidated in [ADR 0017](../adr/0017-desk-and-displays.md), which holds the decisions in force. S10 has no record of its own: its lock and Locked Use parts landed in other slices and its Remote parts are not built. S13, S19, S20 and S21 are not built. Later desk work amends ADR 0017. [desk-and-displays.md](desk-and-displays.md) §12 and [menu-bar-ui.md](menu-bar-ui.md) §10 summarize this plan.
- Inputs: owner decisions D1–D12 ([archived ADR 0421](../adr/archive/0421-desk-displays-and-menu-bar-design.md); fixed; ADR 0017 holds what is in force); the clean-room input specification [DESK_INPUT_SPEC.md](../DESK_INPUT_SPEC.md), cited as "input-spec" (added unchanged by S2); desk-and-displays.md and menu-bar-ui.md, cited as "desk-and-displays §*n*" and "menu-bar-ui §*n*".

- Paths: `C:` = `src/muster/crates/`, `MA:` = `src/native/apple/MusterApp/`, `SH:` = `src/native/apple/MusterMacShim/`, `F:` = Flowbar `Tests/FlowbarTests/`. Flowbar test files are abbreviated UC (`UniversalControlTests.swift`, 30), AR (`DeskArrangerTests.swift`, 9), DC (`DisplayControllerTests.swift`, 7), DD (`DisplayDisconnectTests.swift`, 8) and MR (`MenuRenderTests.swift`, 11). `desk-and-displays.md` §11 maps every one of them to its Muster test.
- Devices are named Mac-A, Mac-B and Mac-C (`docs/PUBLIC_CONTENT.md`). Committed ADRs, fixtures and tests use these names, never the owner's device aliases.

---

## 0. Rules for every slice

### 0.1 Base and citations

- Each slice branched from the current `origin/main` in its own worktree, and its author re-anchored every `file:line` citation it relied on before writing code. Line numbers in this plan drift; search for the named symbol.
- The Mac app ([ADR 0018](../adr/0018-mac-app.md)), Locked Use ([ADR 0004](../adr/0004-locked-use.md)), remote desktop ([ADR 0016](../adr/0016-remote-desktop.md)), session catalog ([ADR 0009](../adr/0009-session-catalog.md)) and conversation view ([ADR 0010](../adr/0010-conversation-view.md)) records are binding. [Archived ADR 0222](../adr/archive/0222-locked-use-dims-displays.md), superseded by [archived ADR 0223](../adr/archive/0223-locked-use-blackens-displays-with-a-gamma-table.md), is cited only as evidence.

### 0.2 Record numbers

- Desk work amends [ADR 0017](../adr/0017-desk-and-displays.md) and takes no new record numbers.
- Each built slice was recorded in its own record, now archived: S1–S9 are archived ADR 0421–0429, S11 and S12 are 0431 and 0432, and S14–S18 are 0434–0438. The slice headings below link them. Later desk records (0448–0452, 0455, 0497) are archived under ADR 0017 too. Numbers 0430, 0433, 0439, 0440 and 0441 were reserved for slices that never got a record.

### 0.3 Clean-room partition (input-spec R1, R3, R7; D1)

- **Clean-room (CR) slices: S2, S3 and S4.** Their authors and reviewers read only:
  - the input spec (committed in S2 as `docs/DESK_INPUT_SPEC.md`) and the owner decisions D1–D12, handed over as a plain list (archived ADR 0421 also records them, but CR authors do not open it, below);
  - the Flowbar MIT files listed in input-spec R2. `DeskArrangerTests.swift` and `DisplayController*` are not among them;
  - Muster's code and ADRs at a **pinned pre-S1 snapshot** named in each brief (S1's merge base), read with `git show <snapshot>:<path>`, never from a live worktree;
  - the merged CR modules of earlier CR slices (`muster-desk` `event`, `keymap`, `validate`, `rate`, `geometry` for S3; also `source`, `target`, `held`, `policy`, `click`, `scroll`, `sim` for S4) and the `muster-desk` `lib.rs`/`Cargo.toml` lines those modules need;
  - Apple's public documentation and SDK headers.
- **They never open:**
  - `desk-and-displays.md`, `menu-bar-ui.md`, this plan, or the uncommitted research notes, proposals and quarantined material behind the design;
  - the umbrella ADR added by S1, or any ADR added by an open slice (S5–S21), whatever numbers they end up with;
  - files that open slices add or change: `C:muster-desk/src/{arrange,doc,run,admission,clipboard,wire}.rs`, `C:musterd/src/desk/`, `C:musterd/src/monitors/`, `C:muster-monitors/`, `C:muster-platform/src/macos/{session_signals,monitors_client,pasteboard_client}.rs`, `SH:Sources/Display/Monitors.m`, `SH:Sources/Desk/Pasteboard.m`, `C:muster-proto/proto/desk.proto`, the `Desk*`/`Monitors*` messages in `muster.proto`, the `Desk` additions in `C:muster-core/src/policy.rs`, the `muster-cli` desk commands and `C:musterd/tests/desk_service.rs`.
- **Shared registries belong to the coordinator.** CR authors create or edit only CR-owned files: the `muster-desk` CR modules with their `lib.rs` and `Cargo.toml`, `desk_input.rs`, `DeskInput.{h,m}`, `DeskInputTests.m` and their own ADR. The coordinator, who has already read the design, makes every shared-registry edit, as a scaffold commit on the CR branch before hand-off (so the N checks compile) and again at merge: `src/muster/Cargo.toml` members, `check-layers.py` `ALLOWED` and `docs/MODULES.md`, `docs/adr/README.md`, and for S4 `muster-platform` `Cargo.toml`, `build.rs` (object list) and `src/macos/mod.rs`. CR briefs name the exact lines the coordinator will add. The coordinator, not the CR author, rebases CR branches; that edit is mechanical and is not a review.
- **MIT list.** S1 writes `docs/third-party/flowbar-MIT.txt` with every planned ported file already listed (`DeskTopology.swift` → `geometry.rs`, `DeskLock.swift` → `policy.rs`, `DeskArranger.swift` → `arrange.rs`). CR slices only add MIT headers that cite that path; later corrections belong to the coordinator or S20.
- **Briefs.** The coordinator has read the design, so it writes CR briefs from requirement numbers only. A brief contains requirement IDs, file paths, Flowbar test names, the narrow commands and the public API surface that later slices need (types and function names already defined in input-spec). It never contains design text, rationale or excerpts from the documents above.
- **Review.** The coordinator runs the checks and merges, but it does not review CR code or suggest changes to it. Review comes from a fresh session that follows the same reading rules. Check failures are relayed verbatim.
- **After merge.** R1's restriction ends when the CR implementation is merged. Later open slices may read and change CR modules; each such change cites the input-spec requirement it keeps.
- **Merge order.** S2 merges after S1, which adds the MIT notice that its headers cite. S5 adds open modules to the same crate, so it merges after S3, and CR authors never rebase over open code (the coordinator rebases CR branches).

### 0.4 Build discipline

- Builds run serially. Slice authors hand their branch to the coordinator (the main session), which runs the full checks for one slice at a time on the build Mac. Parallel compiles have overloaded build hosts before.
- **Target directory.** Every cargo command uses the shell's own `CARGO_TARGET_DIR`. Never pass `--target-dir`, and never create another target directory.
- **Stale products.** Worktrees that share a target directory reuse each other's workspace crates. Before building a branch, the coordinator runs `cargo clean -p <each workspace crate the branch changes>` from `src/muster`.
- **No GitHub Actions.** Actions are disabled, so "no checks reported" is not a pass (ADR 0001). The Linux job runs in the Linux container, and the macOS checks run natively. Both run before every merge.
- **Signing.** The coordinator builds ad-hoc only (`CODE_SIGN_IDENTITY=-`). Signed builds, installs and notarization are the owner's. Never run `security unlock-keychain` or any variant of it. If a build reports `errSecInternalComponent`, relay the error and stop.

### 0.5 Check blocks referenced below

Rust commands run from `src/muster`. Swift commands run from `MA:`.

- **Warnings are errors.** Every Rust command in C, L, L+apple, L+swift, R and G's `cargo build -p muster-ffi` runs with `RUSTFLAGS='-D warnings'`, as `.github/workflows/muster.yml:19` does for every job. Set it per command or in a subshell, never exported for the session: X's release builds run in the same shell, and an exported `RUSTFLAGS` replaces `.cargo/config.toml`'s `-C force-frame-pointers=yes` for Apple targets, which `docs/PERFORMANCE_DIAGNOSTICS.md:50-53` requires for builds that keep symbols. On macOS use `RUSTFLAGS='-D warnings -C force-frame-pointers=yes'`.
- **Baseline.** Actions have been off since November, so before the first slice the coordinator runs C, L and R once with the flag on bare `origin/main` and records the result. A warning that is already there is not blamed on a slice.

**N (narrow, for the slice author).** Listed per slice. Authors run only these commands. They do not run `cargo test`, `swift test` or `xcodebuild`.

**C (common, coordinator, every slice):**
```sh
scripts/check-adr.sh origin/main
python3 scripts/check-public-content.py
python3 scripts/check-i18n.py
(cd src/muster && cargo fmt --all --check && scripts/check-layers.py)
(cd src/muster && cargo clippy --workspace --tests && cargo clippy -p musterd -p muster-platform)
```

**L (Linux job, in the container; mirrors `.github/workflows/muster.yml` on `origin/main`):**
```sh
cd src/muster && cargo fmt --all --check && scripts/check-layers.py && python3 ../../scripts/check-i18n.py \
  && cargo clippy --workspace --tests && cargo clippy -p musterd -p muster-platform \
  && cargo test --workspace --no-fail-fast
```
- `L+apple`: also run `scripts/check-apple.sh` from `src/muster`. It type-checks macOS-only Rust without the SDK.
- `L+swift`: also run `cargo build -p muster-ffi`, then, in `MA:`, `MUSTER_FFI_LIB=$CARGO_TARGET_DIR/debug/libmuster_ffi.a swift test`. This is the Linux Swift job; MusterUI must stay empty on Linux, so new UI files are gated with `#if canImport(SwiftUI)` or `#if os(macOS)`, as the existing files are.

**R (Rust tests, native macOS):** `cargo test -p <crates listed per slice>` while iterating. Then, once before merge, the equivalent of CI's macOS job: `cargo build --workspace && cargo test --workspace --no-fail-fast`. This applies to every slice that changes Rust (all except S17, S18 and S20).

**G (generated protobuf; every slice that changes `muster.proto` or `app.proto`):**
```sh
cd src/native/apple/MusterApp
swift package resolve
swift build -c release --product protoc-gen-swift --package-path .build/checkouts/swift-protobuf
PATH="$PWD/.build/checkouts/swift-protobuf/.build/release:$PATH" scripts/gen-protos.sh
git diff --exit-code -- Sources/MusterCore/Generated
(cd ../../../muster && cargo build -p muster-ffi)
MUSTER_FFI_LIB="$CARGO_TARGET_DIR/debug/libmuster_ffi.a" swift test --filter <filter listed per slice>
MUSTER_FFI_LIB="$CARGO_TARGET_DIR/debug/libmuster_ffi.a" swift test
```
`desk.proto` is daemon-to-daemon only. It is compiled by `C:muster-proto/build.rs`, not by `gen-protos.sh`.

**O (shim test, native macOS):** build and run the slice's standalone shim test, as `SH:Tests/DisplayAwakeTests.m` documents:
```sh
mkdir -p "$CARGO_TARGET_DIR/shim-tests"
xcrun clang -mmacosx-version-min=14.0 -fobjc-arc <test.m> <sources.m> \
  -framework AppKit -framework ApplicationServices -framework IOKit -framework Carbon -framework CoreGraphics \
  -o "$CARGO_TARGET_DIR/shim-tests/<name>" && "$CARGO_TARGET_DIR/shim-tests/<name>"
```

**X (macOS app build, native, ad-hoc):**
```sh
(cd src/muster && cargo build --release -p musterd -p muster-cli -p muster-platform -p muster-browser)
(cd addons/l4forwarder && cargo build --release --locked)
src/native/apple/MusterApp/scripts/build-ffi.sh
# only if project.yml or app-target files changed:
(cd src/native/apple/MusterApp && scripts/generate-project.sh && git diff --stat -- Muster.xcodeproj)
xcodebuild -project src/native/apple/MusterApp/Muster.xcodeproj -scheme MusterMac -configuration Debug CODE_SIGN_IDENTITY=- build
```
- The post-build steps also need the remote-desktop host inputs (`MA:project.yml:198`).
- `X+ios`: also run `xcodebuild -project src/native/apple/MusterApp/Muster.xcodeproj -scheme MusteriOS -destination 'generic/platform=iOS Simulator' CODE_SIGNING_ALLOWED=NO build`. It applies to **every slice that changes Swift compiled into MusteriOS**: generated Swift (app.proto and muster.proto slices), MusterUI files that are not macOS-only, and `Apps/Shared/Localizable.xcstrings`.

### 0.6 Device acceptance environment (owner)

- **Macs:**
  - Mac-A: a laptop with a built-in display (DisplayServices);
  - Mac-B: a desktop with two external displays, one answering DDC/CI and one without DDC (gamma);
  - Mac-C: a third Mac, needed for the three-Mac steps (A4, A6/D21, A14, M4).
- **Network:** all on one LAN. The relay step needs a way to block the direct path.
- **Build:** a signed build of the slice, installed by the owner on every Mac, with musterd from the system LaunchAgent (ADR 0018).
- **Step IDs:** `A*`, `M*` and `U*` are `desk-and-displays.md` §13; `D*` are `DESK_INPUT_SPEC.md` §8.3; `T*` are `menu-bar-ui.md` §13.
- **Evidence:** record results in a private file outside the repository. A summary with synthetic names goes into each slice's ADR under "Device acceptance". Keep code, test, signing, install and device states separate.

---

## 1. Slices

### S1 · [archived ADR 0421](../adr/archive/0421-desk-displays-and-menu-bar-design.md) · Desk and displays design (umbrella) and the pure `muster-monitors` crate · open

- **Depends on:** none.
- **Scope.**
  - **The umbrella ADR.** It records, citing `desk-and-displays.md` and `menu-bar-ui.md` content in ADR form:
    - the crates and process placement, and the `desk.v1` service over PeerLink (D3);
    - receiver-owned grants (D5) and the display control order and quiet rules (D6);
    - the menu bar design (D4) and this slice list with the clean-room partition.
  - **ADR relations.** It cited and extended the records now consolidated in the Mac app ([ADR 0018](../adr/0018-mac-app.md)), updates ([ADR 0021](../adr/0021-updates-and-distribution.md)), Locked Use ([ADR 0004](../adr/0004-locked-use.md)), remote desktop ([ADR 0016](../adr/0016-remote-desktop.md)), identity ([ADR 0003](../adr/0003-identity-and-access.md)), session catalog ([ADR 0009](../adr/0009-session-catalog.md)) and conversation view ([ADR 0010](../adr/0010-conversation-view.md)) records.
  - **The MIT notice.** It adds the notice (D7) with every planned ported file already listed (§0.3).
  - **The crate.** It adds the pure `muster-monitors` crate:
    - control order, verification and the DDC breaker;
    - DDC VCP framing and checksum;
    - quiet rules (lock, unlock, wake, reconfiguration and cover windows, and no timer reads);
    - the restore-record model, with guarded capture (no re-read while a dim is outstanding), latest-wins `origin`, `pending_restore`, and the "locked: DDC waits, DisplayServices and gamma restore at once" rule (desk-and-displays §7.5, §7.8);
    - the disconnect reconcile, inventory refresh coalescing, the per-display outcome codes, and the Settings detail-line rendering (kind, size, main, resolution, refresh).
- **Files:**
  - its record (now [archived ADR 0421](../adr/archive/0421-desk-displays-and-menu-bar-design.md)) and `docs/adr/README.md`;
  - the design documents: `docs/architecture/desk-and-displays.md`, `docs/architecture/menu-bar-ui.md` and this plan, `docs/architecture/desk-plan.md`, each with a clean-room banner under its title, and their rows 3.6.6–3.6.8 in `docs/ARCHITECTURE.md`, each marked as not for clean-room slices S2–S4;
  - `docs/third-party/flowbar-MIT.txt`: the MIT text, "Copyright (c) 2026 Sheng", and the full planned list (`DeskTopology.swift` → `geometry.rs`, `DeskLock.swift` → `policy.rs`, `DeskArranger.swift` → `arrange.rs`);
  - `C:muster-monitors/{Cargo.toml, src/{lib,control,ddc,quiet,restore,disconnect,inventory,outcome}.rs}`;
  - `src/muster/Cargo.toml` (workspace member);
  - `src/muster/scripts/check-layers.py` (`"muster-monitors": {"muster-core"}`) and `docs/MODULES.md` (the edge table changes with the script, `MODULES.md:66-78`).
- **Flowbar tests ported:**
  - DC 1 (replacement `control::new_display_gets_desired_level_when_steady`), DC 2 (replacement `restore::entry_cleared_only_on_verify`), DC 3, 6, and DC 7's pure half (`inventory::describes_builtin_and_external_alike`, name and detail line);
  - DD 2–6;
  - new: `quiet::no_ddc_near_lock_unlock_wake`, `quiet::no_timer_reads`, `restore::commit_before_change`, `outcome::locked_refuses_dim_defers_only_ddc_restore`, `restore::second_dim_keeps_original_level` (hardware and gamma paths), `restore::slider_entry_does_not_block_dim_save`;
  - new after review: `control::start_puts_back_only_software_levels`, `control::stored_levels_never_undo_a_dim_in_effect`, `control::a_revert_gets_one_answer_per_display`, `control::reads_and_run_steps_share_the_breaker`, `control::leaving_gamma_resets_the_software_scale`, `restore::a_slider_commit_supersedes_a_waiting_restore`, and per-entry decoding in the three kv round-trip tests.
- **N:** `cargo check -p muster-monitors --tests`.
- **Full:** C; R `-p muster-monitors`; L.
- **Unverified without devices:** framing against a real monitor; timing windows against real lock, unlock and wake signals.
- **Device acceptance:** none (pure crate). Its rules are exercised by M1–M7 in S12–S14.

### S2 · [archived ADR 0422](../adr/archive/0422-portable-desk-input-model-and-geometry.md) · `muster-desk` foundation: portable input model, key tables, validation, rate limits and desk geometry · clean-room

- **Depends on:** none. Merges after S1.
- **Scope:**
  - the portable event model and modifier flags (R12–R16);
  - macOS key tables per Appendix A (R17–R27);
  - validation (R28, R29) and rate limits (R30–R32);
  - desk geometry: the R12 mapping, layout validation, and edge traversal without teleporting (R109; MIT port of `DeskTopology.swift`).
  - It also commits the spec to the repository.
- **Files (CR author):**
  - `C:muster-desk/{Cargo.toml, src/{lib,event,keymap,validate,rate,geometry}.rs}` (dependency: `muster-core` only);
  - the MIT header in `geometry.rs`, citing `flowbar-MIT.txt` (S1 already lists the file);
  - its record (now [archived ADR 0422](../adr/archive/0422-portable-desk-input-model-and-geometry.md)).
- **Files (coordinator scaffold, §0.3):** `src/muster/Cargo.toml` members; `check-layers.py` (`"muster-desk": {"muster-core"}`) and `docs/MODULES.md`; `docs/adr/README.md`; `docs/DESK_INPUT_SPEC.md`, copied from the approved input spec with local working paths rewritten and nothing else changed. In R3 the rewrite turns the forbidden `design/architecture.md` into its committed path, `docs/architecture/desk-and-displays.md`, and names beside it the other committed documents §0.3 forbids: `docs/architecture/menu-bar-ui.md`, `docs/architecture/desk-plan.md` and the umbrella design record ([archived ADR 0421](../adr/archive/0421-desk-displays-and-menu-bar-design.md); ADR 0017 now). The uncommitted `design/arch-*` proposals keep their names.
- **Brief (requirement IDs only):** R1–R5, R8, R11–R32, R106–R116 (the geometry parts: R109, R12), R139 items 1–7, 10, 11 and the geometry subset of item 22, and Appendix A.
- **Flowbar tests ported:**
  - UC 1, 5, 6, 7;
  - UC 8 (geometry half: `geometry::invalid_and_overlapping_rejected`);
  - R139 items 1–7, 10 and 11.
- **N:** `cargo check -p muster-desk --tests`.
- **Full:** C; R `-p muster-desk`; L.
- **Unverified without devices:** whether the key tables match real keyboards and layouts (D3, D20; OPEN-1).
- **Device acceptance:** none in this slice. D3 runs in S9.

### S3 · [archived ADR 0423](../adr/archive/0423-desk-input-engine.md) · `muster-desk` engine: modes, crossing, arbitration, held input and safety policy · clean-room

- **Depends on:** S2.
- **Scope:**
  - the R8 mode state machine; crossing and return order (R112, R113); the native-motion rule (R108); the park point;
  - arbitration and takeover, including the busy seat, idle yield and claim rules, and sending while receiving (R145);
  - held keys and buttons with every release path (R96–R100, R120–R122);
  - chord policy (R88–R90), Secure Input policy (R133–R135), and lock and Locked Use input policy (R91–R95, R147);
  - lock-together policy as a pure function (MIT port of `DeskLock.swift`);
  - click counting (R118), scroll gesture binding (R127) and repeat policy;
  - interruption counting (R87), the readiness deadline (R143), the crash-recovery record logic (R144), inbound queue bounds and Remote viewer exclusion (R146);
  - the `sim` feature, an in-memory N-Mac harness with a fake shim.
- **Files (CR author):**
  - `C:muster-desk/src/{source,target,held,policy,click,scroll,sim}.rs` and `Cargo.toml` (feature `sim`);
  - MIT headers on the ported files, citing `flowbar-MIT.txt`;
  - its record (now [archived ADR 0423](../adr/archive/0423-desk-input-engine.md)).
- **Brief:** R8–R10, R33–R101 (engine-side contracts only), R106–R135, R143–R147, and R139 items 8, 9, 12–24 and 26–35.
- **Flowbar tests ported:**
  - UC 2, 3, 4, 9, 16 (layout and peer-loss part), 18, 19 and 24–27. For UC 18 the brief names the Flowbar test only; it covers suspension and recovery, and the CR author chooses the test names;
  - UC 13 (engine half), UC 15 (sim half), UC 21 (replacement `policy::screens_asleep_then_wake_becomes_available`), UC 22 and 30 (pure-policy halves);
  - R139 items 8, 9, 12–24 and 26–35.
- **N:** `cargo check -p muster-desk --tests --features sim`.
- **Full:** C; R `-p muster-desk` and `cargo test -p muster-desk --features sim`; L.
- **Unverified without devices:** real-time behaviour (1.5 s idle yield, 1 s silence release, the 200 ms heartbeat under load), click and scroll feel (D9, D11) and natural scrolling (OPEN-8).
- **Device acceptance:** none in this slice. Its behaviour is accepted through S9 and S10.

### S4 · [archived ADR 0424](../adr/archive/0424-macos-desk-input-adapter.md) · macOS input adapter (clean-room shim) · clean-room

- **Depends on:** S3.
- **Scope:**
  - the shim: event tap on its own threads T1 and T2, never musterd's main thread (R6); injection, cursor and display reads; the watchdog and local restore (R80–R87); chord matching while suppressing (R88);
  - `desk_input.rs`, the only `extern "C"` declarations: a safe wrapper, the engine thread and record conversion (R7, R33–R82).
- **Files (CR author):** `SH:Sources/Input/DeskInput.{h,m}`, `SH:Tests/DeskInputTests.m`, `C:muster-platform/src/macos/desk_input.rs` and its record (now [archived ADR 0424](../adr/archive/0424-macos-desk-input-adapter.md)).
- **Files (coordinator scaffold, §0.3):**
  - `C:muster-platform/src/macos/mod.rs`;
  - `C:muster-platform/build.rs`: add `("Input/DeskInput.m", "desk_input.o")` and link `Carbon` if R7 needs it;
  - `C:muster-platform/Cargo.toml` (dependency on `muster-desk`);
  - the `muster-platform` edge in `check-layers.py` and in `MODULES.md`.
- **Brief:** R6, R7, R9–R11, R33–R87, R133–R135, and R139 item 25 and R140 items 1–16.
- **Flowbar tests ported:** UC 13 (shim half: the input-spec §8.2 origin test), R139 item 25 (`ffi_layout`) and R140 items 1–16.
- **N:**
  - `cargo check -p muster-platform --tests` on macOS (build.rs compiles the shim);
  - `xcrun clang -fsyntax-only -mmacosx-version-min=14.0 -fobjc-arc SH:Sources/Input/DeskInput.m SH:Tests/DeskInputTests.m`.
- **Full:**
  - C; R `-p muster-platform`; `cargo build -p musterd`, which links the new object and frameworks;
  - O with `DeskInputTests.m` + `DeskInput.m`;
  - L+apple.
- **Unverified without devices:** everything that needs TCC: taps, injection, Secure Input and Post Event; OPEN-2, 3, 4, 5, 7, 9 and 11.
- **Device acceptance:** none in this slice. The adapter is not wired yet; D1–D25 run in S9 and S10.

### S5 · [archived ADR 0425](../adr/archive/0425-desk-arrangement-layout-document-and-run-register.md) · Desk arrangement, layout document and run register · open

- **Depends on:** S2 (geometry). Merges after S3. None of its modules or tests use `sim`, so it is written and narrowly checked on an S2-only base in parallel with S3.
- **Scope:**
  - the deterministic arranger (MIT port of `DeskArranger.swift`), called with `remembered: [doc.applied, doc.tiles]`;
  - `DeskDoc`: LWW on `(lamport, author)`, inventory authority against the inventory each owner sent on the current link, the `applied` layer (written only by Apply, exempt from the inventory and overlap checks), lamport `< 2^62` with `checked_add`, `author` of exactly DeviceId length, ≤ 64 tiles (desk-and-displays §5.10);
  - the run register: the chord writes inactive, and Resume mints a new epoch with a stamp above the highest seen (desk-and-displays §5.9);
  - a self dev-dependency in `C:muster-desk/Cargo.toml`: `[dev-dependencies] muster-desk = { path = ".", features = ["sim"] }`. Every later `cargo test`/`cargo clippy --tests` on the workspace or on `muster-desk` then compiles, lints and runs the `sim`-gated R139 and UC tests, in blocks C, L and R, with no per-slice edits. `check-layers.py` ignores dev-dependencies.
- **Files:** `C:muster-desk/src/{arrange,doc,run}.rs`, `C:muster-desk/Cargo.toml` (the dev-dependency), and the MIT header citing `flowbar-MIT.txt`.
- **Flowbar tests ported:**
  - AR 1–9; AR 9 is `arrange::seams_need_shared_stretch`, which calls `geometry`;
  - new: `doc::inventory_authority`, `doc::lww_converges`, `doc::lamport_ceiling_and_author_length_rejected`, `doc::owner_restart_with_lower_rev_replaces_cache`, `doc::auto_rearrange_keeps_applied_layer`, `doc::only_apply_replaces_applied`, `run::epoch_change_kills_old_streams`, `run::chord_writes_inactive`, `run::resume_mints_new_epoch`, `run::resume_writes_above_highest_seen_stamp`.
- **N:** `cargo check -p muster-desk --tests` (no `--features sim`).
- **Full:** C; R: `cargo test -p muster-desk` (runs the `sim` tests through the dev-dependency) and `cargo check -p muster-desk` (library only, without `sim`); L. The coordinator runs Full only after rebasing S5 onto an `origin/main` that contains S3.
- **Unverified without devices:** arrangement against real macOS display arrangements and hotplug (A4).
- **Device acceptance:** A4 in S9.

### S6 · [archived ADR 0426](../adr/archive/0426-receiver-owned-desk-grants.md) · Receiver-owned desk grants · open

- **Depends on:** none.
- **Scope:**
  - `Permission::Desk(DeskRight::{Input, PointerPlacement, Clipboard, Displays})` and `DeskPolicy`: entries, options and defaults `input = true`, `clipboard = false`, `displays = false` (desk-and-displays §6.1). `PointerPlacement` is derived from `input`, so `set_rights` has no separate toggle and the proto and kv grant fields stay `input`, `clipboard` and `displays`;
  - `TargetState.host: Option<DeviceId>` (default `None`, so `authorize_port` and muster-net are unchanged) and `TargetState.covered`, filled at every musterd construction site; the `Desk(r)` branch denies when `host` is `None`, the grant is absent or the pairing does not match `DesktopPairing::current(state, host, subject)`, and passes the looked-up grant to the desk arm (desk-and-displays §6.2);
  - the `allows` desk arms, including `run_active` for Input, Clipboard and PointerPlacement, and `PointerPlacement => enabled && run_active && locked && !covered && grant.input`;
  - exemption from `allow_locked_control`;
  - `Policy.desk = 10`;
  - `Request`/`Response` 346 `DeskRequest`/`DeskStatus` with `add_member`, `set_rights`, `remove_member`, `accept_invite`, `decline_invite` and `watch` (grant fields only), all `LocalOnly`; `Event.ev` 346 `DeskStatus desk` for the watch stream (sent on every change, ending with `Resp::Ack` on cancel, like `TerminalSessions`, `handler.rs:1949-1969`);
  - the `set_policy` carry-over (`C:musterd/src/network.rs:885`) and the lease generation bump (`:961`);
  - kv `desk.*` and `desk.color_slots`.

  `Invite` frames are sent and received in S8.
- **Files:**
  - `C:muster-core/src/policy.rs` (anchors at HEAD `d415ac43`: `Permission` :22, `allows` :358, `LocalPolicy` :269, `allow_locked_control` :280, `TargetState` :417, `authorize` :435; re-anchor);
  - `C:muster-proto/proto/muster.proto`;
  - `C:musterd/src/{network.rs, handler.rs, desk/store.rs}` (every `TargetState` literal, `handler.rs:650, 692, 838-840` and the rest);
  - generated Swift (`MA:Sources/MusterCore/Generated`).
- **Flowbar tests ported:**
  - UC 12 (replacements `policy::desk_not_granted_by_any_scope`, `policy::desk_grant_void_on_pairing_change`);
  - UC 23 (policy half `policy::desk_without_grant_refused`);
  - new: `policy::desk_exempt_from_allow_locked_control`, `policy::desk_rights_independent`, `policy::pointer_placement_only_when_locked_and_input_granted` (allowed locked with `input`; refused unlocked, covered, or without `input`), `policy::desk_denied_without_host`, `policy::desk_arms_need_run_active`, `set_policy_preserves_desk`.
- **N:**
  - `cargo check -p muster-core -p muster-proto -p musterd --tests`;
  - `scripts/gen-protos.sh`, then `swift build --target MusterCore`.
- **Full:** C; R `-p muster-core -p muster-proto -p musterd`; G (filter `MusterCoreTests`); X+ios; L+swift.
- **Unverified without devices:** persistence across a real upgrade of an installed daemon.
- **Device acceptance:** none in this slice. A2 runs in S9.

### S7 · [archived ADR 0427](../adr/archive/0427-macos-session-signals.md) · macOS session signals · open

- **Depends on:** none.
- **Scope:**
  - `session_signals.rs` on its own thread with a `CFRunLoop`; nothing runs on musterd's main thread (ADR 0018):
    - `IORegisterForSystemPower` with its notification port source on that run loop. `kIOMessageCanSystemSleep` is acknowledged at once with `IOAllowPowerChange`, never `IOCancelPowerChange` (musterd must not veto idle sleep). `kIOMessageSystemWillSleep` is acknowledged after the registered will-sleep hooks return, bounded to about 1 s; S7 has no hooks yet, so it acknowledges right after logging. `kIOMessageSystemWillPowerOn`, `kIOMessageSystemHasPoweredOn` and `kIOMessageSystemWillNotSleep` are not acknowledged. Teardown: `IODeregisterForSystemPower`, then `IONotificationPortDestroy`, then `IOServiceClose` on the root port;
    - a `CFRunLoopTimer` of about 250 ms that reads `lock::session_state()` (`C:muster-platform/src/macos/lock.rs:124`) and emits edges for `screen_locked`, `login_done` and `on_console`, plus `CGDisplayIsAsleep` for screens asleep;
    - `notify_register_dispatch` for `kCGNotifyGUISessionUserChanged` and `kCGNotifyGUIConsoleSessionChanged` (login and console changes);
    - distributed and `NSWorkspace` notifications are **not** the source of truth: they arrive only on a main run loop and not at all in unbundled runs. An optional `com.apple.screenIsLocked`/`screenIsUnlocked` hint, if kept, runs in musterd's AppEvents loop (`events.rs:138-170`) and only stores an atomic; the ADR says so.
  - The session-state reader and the power acknowledgement are injectable, so tests drive transitions on a macOS host or Linux.
  - musterd starts and stops it and logs each signal. Its consumers arrive in S9, S12 and S19.
- **Files:** `C:muster-platform/src/macos/{session_signals.rs, mod.rs}` and `C:musterd/src/lib.rs` (start and stop).
- **Flowbar tests ported:** none. New: `session_signals::maps_every_notification` (asserts which power messages are acknowledged and which are not), `session_signals::registers_once_and_stops`, `session_signals::poll_edges_from_injected_reader` (macOS host).
- **N:** `cargo check -p muster-platform -p musterd --tests`.
- **Full:** C; R `-p muster-platform -p musterd`; L+apple.
- **Unverified without devices:** real delivery and ordering of signals, the ±5 s power-change window, and the poll latency.
- **Device acceptance (Mac-A):**
  - **S7-1.** Run lock and unlock, `pmset sleepnow` then wake, `pmset displaysleepnow` then wake, and fast user switching out and back. musterd's log (`log stream --predicate 'process == "musterd"'`) shows each signal once, in order, within 1 s. Muster Remote keeps working throughout, which shows the main thread is unaffected. After `pmset sleepnow`, `pmset -g log` shows the system sleep entry within about 2 s of musterd's logged will-sleep line, and no slow or timed-out application-response entry for musterd.

### S8 · [archived ADR 0428](../adr/archive/0428-desk-v1-service-over-peerlink.md) · `desk.v1` service over PeerLink, with a fake adapter · open

- **Depends on:** S3, S5, S6.
- **Scope:**
  - **The proto.** `desk.proto` (package `muster.desk.v1`; desk-and-displays §4.3), including `Hello.features`, `Heartbeat.generation`, `DeskDoc.applied` and `ClipHeader.epoch`, and the `muster_proto::DESK` constant.
  - **The gate (ADR 0003 for desk.v1).** Before any frame, the peer must be a candidate in the local signed roster: active, `kind == Desktop` (excludes controlled-only and phones), not this Mac, `desk.v1` in its services; otherwise `Refuse{NOT_MEMBER}` and close. `platform` is a compatibility filter only. `DeskDoc` and run frames need an entry here for the connection peer; `Inventory` and `Invite` need only the gate (desk-and-displays §4.1).
  - **The service.** `muster-desk` `wire` and `admission`; musterd's `desk` service:
    - two streams per link; the target replies to `Hello{CONTROL}` only after registering the slot, the source opens input and clip streams only after the reply, unbound streams are parked about 500 ms, and a closed input stream reopens the whole link (desk-and-displays §4.2);
    - heartbeats with the admission generation; silence ends an admission whether or not anything is held; a stale-generation heartbeat ends it; a late `Admit` is answered with `ReleaseAll` + `Leave`; a same-source `Enter` replaces its own admission; the `Enter` timeout is `max(300 ms, 2 × RTT)`, capped at 1 s by ADR 0017 (desk-and-displays §4.6, §5.5);
    - each side sends its `Inventory` unconditionally after every `Hello`; the latest inventory is the one on the current link; `desk.inventory_rev` persisted;
    - bounded queues; unknown frame variants ignored and logged once; an unknown stream role reset without counting as a protocol error;
    - per-target admission in the desk-and-displays §5.5 order;
    - `DeskDoc` replication, the run register, and `Invite` send and receive (from candidates, 1/min, 24 h, one pending per peer);
    - Take Back (`release`), `resume` and `set_options` (`follow_desk_locks`, `allow_relay`);
    - `apply_layout`, with the layout revision pinned per admission (desk-and-displays §5.10);
    - **diagnostics**: `DeskStatus.diagnostics` per link (RTT and path, crossing and Enter-to-Admit p50/p99/max, motion inter-arrival histogram, one-way delay variation, rings of the last crossings and of pause, interruption, lock and revoke events, drop counts), resettable.
  - **Wiring.**
    - the `RemoteService` branch: unknown services are dropped at HEAD `C:musterd/src/lib.rs:1265-1273`; muster-net writes `ACK_OK` at `C:muster-net/src/node.rs:1575`;
    - cfg gates: the fake adapter builds everywhere; on macOS the service runs with the fake adapter for tests only, and **`desk.v1` is not pushed into `DeviceInfo.services` until S9** (a fake adapter answers `Status{UNAVAILABLE, [ADAPTER_DOWN]}` and refuses every `Enter`);
    - layer edge `musterd` → `muster-desk`.
  - **The acceptance CLI.** `muster desk status [--json [--reset]]|add|allow|decline|remove|rights|release|resume|layout`.
- **Files:**
  - `C:muster-proto/{proto/desk.proto, build.rs, src/lib.rs}`;
  - `C:muster-desk/src/{wire,admission}.rs` and `Cargo.toml` (adds `muster-proto`);
  - `C:musterd/Cargo.toml` (the `muster-desk` dependency), `src/muster/scripts/check-layers.py` (`ALLOWED["musterd"]` gains `muster-desk`; `muster-desk` gains `muster-proto`) and `docs/MODULES.md` (the `musterd → …` row at `MODULES.md:59`, in the same change, `MODULES.md:79-80`);
  - `C:musterd/src/desk/{mod,service,engine,policy,diagnostics}.rs` and `C:musterd/src/{lib.rs, network.rs, handler.rs}`;
  - `C:musterd/tests/desk_service.rs`;
  - `C:muster-cli/src/` (desk commands);
  - `muster.proto` (`DeskRequest` operations and `DeskStatus` with `DeskDiagnostics`) and generated Swift.
- **Flowbar tests ported:**
  - UC 8 (wire half: `wire::doc_bounds`), UC 10 (replacements `desk_service::non_member_stream_refused`, `desk_service::payload_identity_ignored`, `desk_service::phone_hello_refused`, `desk_service::controlled_only_hello_refused`), UC 11, UC 14, UC 15 (service half), UC 16 (locked-target part: `admission::locked_is_pointer_only`), UC 18 (service part: `desk_service::sleep_reconnect_resumes_original_layout`), UC 20, UC 23 (service half: `desk_service::invite_never_grants`);
  - new: `admission::check_order`, `admission::locked_is_pointer_only`, `admission::covered_is_unavailable`, `admission::remote_controlled_refused`, `old_peer_ack_then_drop_marks_incompatible`, `replaced_connection_releases_and_resyncs`, `relay_path_refused_unless_allowed`, `pinned_layout_until_next_enter`, `take_back_revokes_with_released`, `desk_service::doc_and_run_from_peer_without_entry_ignored`, `desk_service::invite_from_candidate_without_entry_kept_pending`, `desk_service::late_admit_after_enter_timeout_frees_seat`, `desk_service::same_source_enter_replaces_own_admission`, `desk_service::stale_generation_heartbeat_ends_admission`, `desk_service::input_stream_before_hello_reply_parked`, `unknown_frame_variant_ignored`, `unknown_role_stream_reset_without_penalty`, `desk_service::resume_only_previous_target_after_reconnect`, `desk_service::hand_split_display_returns_after_replug`, `desk_service::diagnostics_percentiles_from_sim_schedule`.
- **N:**
  - `cargo check -p muster-proto -p muster-desk -p musterd -p muster-cli --tests`;
  - `scripts/gen-protos.sh`, then `swift build --target MusterCore`.
- **Full:** C; R `-p muster-proto -p muster-desk -p musterd -p muster-cli`; G; X+ios; L+apple+swift. The desk service tests must also pass in the Linux job with the fake adapter.
- **Unverified without devices:** latency on a real LAN or relay; anything that needs real input.
- **Device acceptance:** none in this slice. The fake adapter moves no pointer, and A2 runs in S9.

### S9 · [archived ADR 0429](../adr/archive/0429-macos-keyboard-and-mouse-sharing.md) · Keyboard and mouse sharing on macOS: adapter wiring, availability and permissions · open

- **Depends on:** S4, S7, S8.
- **Scope:**
  - **The adapter in musterd.** The real adapter replaces the fake on macOS, and only now is `"desk.v1"` pushed into `DeviceInfo.services` (`C:musterd/src/network.rs:335`).
  - **Availability** comes from `session_signals` and the shim's `muster_input_displays`, re-read at least every second while the desk is active (R73).
  - **Will-sleep.** The target engine's `release_all` is registered as a `session_signals` will-sleep hook, so the will-sleep acknowledgement comes after the release, bounded to about 1 s.
  - **Permission state:**
    - `DeviceState.input_monitoring = 22` and `post_event = 23`;
    - `Request.device_request_input_monitoring = 348`;
    - `DeskRequest.request_permission` and `restart_required` (R104, R105).
  - **Crash and exit:** the `desk.held` crash record (R144), and `muster_input_destroy` on an orderly exit.
  - **No first-admission notice.** The driven Mac shows no banner (owner decision; archived ADR 0429 §3). The release hint is in the source Mac's panel while it sends and in Settings (menu-bar-ui §4.11).
  - **Updates while sharing.** `Daemon::update_deferral` returns a desk reason ("keyboard and mouse are being shared with <Mac>") while this Mac's source is Sending or Pointing, or its target has a desk occupant whose input was seen in the last 5 min or that holds anything (desk-and-displays §5.5). Its record states that it extends ADR 0021's deferral set (a continuation, so the update record is not rewritten).
  - **Flowbar guard (D2; desk-and-displays §14 item 16).** musterd refuses to arm, and stops the desk, while Flowbar's Universal Control is live: a running `FlowbarInput` process inside a bundle whose identifier is `local.flowbar.Flowbar` (Flowbar's only tap and injector; it runs only while Flowbar's desk session is connected). It re-checks at every arm and resume. The refusal reads "Disconnect Universal Control in Flowbar", never "quit Flowbar". It does not match the main app's bundle id.
- **Files:**
  - `C:musterd/src/desk/engine.rs` and `C:musterd/src/{handler.rs, lib.rs, network.rs}` (`update_deferral`, the capability push);
  - `C:muster-platform/src/macos/desk_input.rs` (wiring only; the CR API is unchanged);
  - `muster.proto` and generated Swift.
- **Flowbar tests ported:** none new. UC 13, 21 and 22 are accepted on devices here. New: `desk_service::update_deferred_while_sending_or_occupied` (like ADR 0021's `access` test: the unattended lease is `BUSY`, the attended lease is granted), `desk_service::parked_visitor_stops_deferring_after_idle`, `desk_service::flowbar_input_helper_blocks_arm`, `desk_service::release_all_before_will_sleep_ack`.
- **N:**
  - `cargo check -p muster-platform -p musterd --tests`;
  - `scripts/gen-protos.sh`, then `swift build --target MusterCore`.
- **Full:** C; R `-p muster-platform -p musterd`; G; O (`DeskInputTests.m` again); X+ios; L+apple+swift.
- **Unverified without devices:** all input behaviour and all TCC attribution. That includes R102, which expects the bundle's identity while musterd's own entry holds Accessibility today (`DesktopSetupView.swift:59-67`, signed `dev.linsheng.musterd`).
- **Device acceptance (Mac-A, Mac-B, Mac-C; grants and Take Back through the `muster desk` CLI):**
  - input-spec D1–D6, D8–D14, D15, D16–D22, D24, D25;
  - desk-and-displays A1, A2, A3, A4, A5, A6, A11, A12, A13, A16;
  - A10, the input and desk-stop half: the desk stops, there is no auto-resume, and `muster desk resume` on Mac-B starts it again;
  - with Flowbar's Universal Control connected on Mac-A, arming is refused with "Disconnect Universal Control in Flowbar"; after Disconnect in Flowbar (Flowbar still running), arming succeeds;
  - record OPEN-2, 3, 4, 5, 7, 8, 9 and 11, and A13's numbers, which decide S21.

### S10 · no record; partly built · Locked Macs, Locked Use, lock together and Remote exclusion (daemon) · open

- **Status.** No S10 record was written. Pointer-only locked targets and the `REMOTE_CONTROLLED` refusal landed in S8 ([archived ADR 0428](../adr/archive/0428-desk-v1-service-over-peerlink.md)), the Locked Use inhibit fence in S9 ([archived ADR 0429](../adr/archive/0429-macos-keyboard-and-mouse-sharing.md)), and lock together with one chosen source later ([archived ADR 0498](../adr/archive/0498-device-controls.md); desk-and-displays §5.11 says how it differs from the ledger below). **Not built:** `remote_capture`, the typed occupants and Remote's REPLACE path over a desk visitor.
- **Depends on:** S9.
- **Scope:**
  - **Locks.** A locked target accepts pointer placement only (R91, R92), and a locked source sends pointer motion only (R93).
  - **Locked Use.** The inhibit fence is acknowledged within 2 s (R94); a covered Mac is unavailable.
  - **Lock together:**
    - wiring: `LockRequest` frames gated by the receiver's `follow_desk_locks` and `authorize(Desk(Input))`, sent only to peers that declared the `LOCK` feature bit;
    - deferred evaluation: on the lock signal, record the lock time and idle value, wait `LOCK_SHARE_DELAY = 1 s`, then evaluate with the sleeping state and latest power change as they stand; a will-sleep in the delay cancels the share (desk-and-displays §5.11), using the S7 lock and will-sleep events;
    - the self-lock ledger in musterd: `SelfLock` is recorded immediately before every Muster-issued lock, at the Locked Use relock call sites `C:musterd/src/locked_use/actor.rs:113, 582, 627` (`os.lock()`, `LockedUseOs::lock` → `C:muster-platform/src/macos/locked_use.rs:56`), the `g.lock()` (`ConsoleGuard::lock`) calls beside them, and the desk-requested lock. `lock_now()` (`:386-388`) stays the debug and desk-lock primitive. The watchdog's own relocks in `muster-panel` cannot be preceded by a record; the "while Locked Use holds the console" and "5 s after a lease ends" rules cover them.
  - **Remote over a desk visitor (owner decision 10; desk-and-displays §5.5):**
    - `Occupant` gains a kind, `RemoteHost` or `Desk{source}`; each admission marks a new `Desk` occupant; admission check 6 and the `RemoteControlled` suspension test the `RemoteHost` kind;
    - Remote's existing REPLACE path is kept: `desktop_session/host.rs` sends `BUSY` naming the source Mac, the viewer shows its existing takeover prompt, and only `REPLACE` goes on; `reserve(Some(&observed))` replaces only the observed `Desk` occupant (`CHANGED` otherwise). No new viewer reply;
    - replacing cancels the `Desk` occupant's `stop` token; the desk actor runs `release_all`, bumps the generation, sends `Revoke{REMOTE_CONTROLLED}`, frees the seat and acknowledges; `host.rs` waits for the acknowledgement (bounded, 2 s) before `desktop_slot.acquire()` and the engine bind. Without it the takeover fails closed: the admission ends anyway, the Remote engine does not bind, and the viewer gets the existing "still closing" error;
    - a desk visitor never replaces Remote: once `reserve` installs the `RemoteHost` occupant, including during the wait, `Enter` gets `REMOTE_CONTROLLED`;
    - `DeskRequest.remote_capture` is a **held request** (the `DesktopUpdateLease` pattern, `handler.rs:1414-1423`): `RemoteViewerCapture` holds while the call is open and clears on `events.cancelled()`, which covers capture end, app quit, crash, force-quit and socket loss. The viewer's capture makes this Mac's edges solid (R146). The app side lands with this slice, at the next free `app.proto` numbers: a view field that tells the Remote viewer it may not capture, and an intent that holds and cancels the request. S16 allocates none (ADR 0017).
- **Files:** `C:musterd/src/desk/`, `C:musterd/src/locked_use/` (`actor.rs`), `C:musterd/src/desktop_session/{occupancy.rs, host.rs}` (occupant kinds and the release acknowledgement before the bind), `C:musterd/src/lib.rs`, `C:musterd/src/handler.rs`, `muster.proto` (`DeskRequest.remote_capture`) and generated Swift; the app side: `app.proto`, `C:muster-app-core/src/update/desk/` and the Remote viewer's capture call sites (`RemoteWorkspaceView.swift`, `MusterCore/Input/RemoteKeys.swift`).
- **Flowbar tests ported:**
  - UC 16 (locked pointer source: `desk_service::locked_source_sends_pointer_motion_only`);
  - UC 22 (service half `desk_service::lock_request_needs_receiver_switch`);
  - UC 30 (service half `desk_service::self_lock_ledger_blocks_locked_use_relock`);
  - new: `locked_use_inhibit_acked_within_two_seconds`, `remote_capture_makes_edges_solid`, `remote_controlled_target_refuses_visitor`, `desk_service::remote_replace_revokes_visitor_before_bind` (`release_all`, generation + 1 and `Revoke{REMOTE_CONTROLLED}` all precede the engine bind), `desk_service::remote_replace_without_release_ack_fails_closed` (paused clock: no acknowledgement in 2 s, the admission ends and Remote does not bind), `desk_service::remote_replace_after_admission_changed_answers_changed`, `desk_service::visitor_refused_while_remote_holds_seat` (including the wait before the bind), `desk_service::remote_capture_clears_when_request_stream_drops`, `desk_service::lock_then_will_sleep_within_delay_does_not_spread` (paused tokio clock: lock at t, will-sleep at t + 0.5 s, no `LockRequest`), `desk_service::lock_without_power_change_spreads_after_one_second`, `desk_service::lock_while_locked_use_stopping_not_shared`, `desk_service::no_lock_request_without_feature_bit`.
- **N:**
  - `cargo check -p muster-desk -p muster-platform -p musterd --tests`;
  - `scripts/gen-protos.sh`, then `swift build --target MusterCore`.
- **Full:** C; R `-p muster-desk -p muster-platform -p musterd`; G; X+ios; L+apple+swift.
- **Unverified without devices:** real lock and console timing, and the cover's interaction with a live stream.
- **Device acceptance:**
  - A7, A8, A9 (including the lid step) and input-spec D7;
  - A17 (a phone's Remote viewer replaces a desk visitor only after its takeover prompt; the visitor is revoked with nothing held before Remote starts; the visitor is refused while Remote holds the Mac);
  - D23 and A15 need the app-side capture report and run with it, in this slice.

### S11 · [archived ADR 0431](../adr/archive/0431-desk-clipboard-sharing.md) · Clipboard sharing · open

- **Depends on:** S8. Device acceptance needs S9.
- **Scope:**
  - the clip stream with representations, chunking, 8 MiB bounds and no echo, opened only to peers that declared the `CLIP` feature bit;
  - the gates of desk-and-displays §6.3: the sender exports only while its `enabled && run.active && !locked && !covered` and no stop reason, its grant for the peer has `clipboard`, its `send_clipboard` is on, and the peer's latest `Status` is `AVAILABLE`; the receiver checks `authorize(peer, Desk(Clipboard))`, its own `run.active` and `ClipHeader.epoch == run.epoch` at `ClipHeader`, before any chunk is buffered, and drops clips from a peer whose `Status` is PAUSED or STOPPED;
  - the pasteboard helper `muster-panel --desk-pasteboard`, spawned by musterd with ordinary responsibility, running only while this Mac takes part and some pair has clipboard rights. Pause (including "Pause Sharing and Quit"), the chord, a received `run.active = false` and the interruption stop end the helper, abort transfers in both directions and drop partial assemblies;
  - concealed and transient types are never sent.
- **Files:**
  - `C:muster-desk/src/clipboard.rs`;
  - `desk.proto` (clip messages, `ClipHeader.epoch`);
  - `C:musterd/src/desk/clip.rs`;
  - `C:muster-platform/src/{bin/muster-panel.rs, macos/pasteboard_client.rs}`;
  - `SH:Sources/Desk/Pasteboard.m` and `build.rs`;
  - `muster.proto` (`DeskOptions.send_clipboard`) and generated Swift.
- **Flowbar tests ported:** UC 17, UC 28 (with `pasteboard::private_board_round_trip` on a macOS host) and UC 29. New: `clipboard::header_epoch_and_run_active_fence`, `desk_service::clipboard_stops_on_pause_and_chord` (no export after Pause; no export or apply either way after the chord; a stale epoch refused; a transfer in flight aborted; the helper stopped), `desk_service::no_clip_stream_without_feature_bit`.
- **N:**
  - `cargo check -p muster-desk -p muster-platform -p musterd --tests`;
  - `xcrun clang -fsyntax-only -mmacosx-version-min=14.0 -fobjc-arc SH:Sources/Desk/Pasteboard.m`;
  - `scripts/gen-protos.sh`, then `swift build --target MusterCore`.
- **Full:** C; R `-p muster-desk -p muster-platform -p musterd`; G; X+ios; L+apple+swift.
- **Unverified without devices:** pasteboard privacy prompts on macOS 26 and later from a background helper, and which identity they name (desk-and-displays §14 item 5), and real password-manager concealed types.
- **Device acceptance:** A14, plus: copy on Mac-A after pausing sharing on Mac-A; nothing arrives on Mac-B.

### S12 · [archived ADR 0432](../adr/archive/0432-display-brightness-monitors-helper.md) · Display brightness on this Mac: the monitors helper · open

- **Depends on:** S1, S7.
- **Scope:**
  - **The helper.** `muster-panel --monitors` is long-lived. Its main thread runs enumeration with `NSScreen` names, sizes, refresh rate, physical size and the main flag, the reconfiguration callback, DisplayServices (through `dlsym` with fallback), gamma scale and the display configuration. IOAV I2C runs on **one serial DDC worker thread** with a per-operation deadline counted by the breaker (desk-and-displays §7.2). The helper logs every DDC/I2C transaction (monotonic and wall-clock time, UUID, read or write, result).
  - **In musterd:**
    - supervision of the helper, with a main-thread ping (1 s echo, 2 s deadline; 10 s for display configuration), SIGKILL on a miss and the crash path, the in-flight DDC operation counted as a breaker failure and not replayed;
    - the restore-record writer (`monitors.desired`, the restore record, a per-display DDC switch);
    - the quiet rules, fed by `session_signals`;
    - one `muster-monitors::control::Controller` per Mac, told why each display appeared (`Appeared::AtStart` or `Plugged`) and handed the restore record on attach, `set_ddc` and every revert. Every DDC read is bracketed by `ddc_started`/`ddc_finished` so it counts in the breaker.
  - **Covers.** The helper stops before a Locked Use cover or blackout, and its level is reapplied after 3 s steady (desk-and-displays §7.4).
  - **Flowbar brightness sync.** Before automatic or desk-wide writes, musterd reads `followBuiltInBrightness` in the `local.flowbar.Flowbar` preferences domain. While it is true and Flowbar runs, Displays shows a conflict notice ("Flowbar is also changing brightness") and automatic writes are skipped. Flowbar's own sliders write only when moved, so they need only the notice.
  - **Local operations.** `Request`/`Response` 347 `MonitorsRequest` local ops: `watch`, `list`, `set_level` (`commit` false = PREVIEW), `refresh`, `set_ddc`, `set_ask_before_dim` (kv `monitors.ask_before_dim`). `Event.ev` 347 `MonitorsStatus monitors` streams the watch (desk-and-displays §4.4), with the `MonitorPanel` fields of desk-and-displays §4.4.
  - **Layer edges:** `muster-platform` and `musterd` → `muster-monitors`.
- **Files:**
  - `C:muster-platform/src/{bin/muster-panel.rs, macos/monitors_client.rs}`;
  - `SH:Sources/Display/Monitors.m` and `build.rs`;
  - `C:musterd/src/monitors/{mod,helper,record}.rs`, and the `locked_use` and blackout call sites (HEAD `C:musterd/src/lib.rs:271`);
  - `check-layers.py` and `MODULES.md`;
  - `muster.proto` and generated Swift.
- **Flowbar tests ported:**
  - DC 4 (`monitors_helper::enumerates_live_displays`, macOS host);
  - DC 5 (`monitors_helper::reconfiguration_callback_registered_once_and_removed`);
  - DC 7, live half (`monitors_helper::reports_name_and_point_size_for_every_online_display`, macOS host);
  - new: `monitors::helper_stopped_before_cover`, `monitors::helper_hang_killed_and_restore_reported` (a fake helper that stops answering), `monitors::ddc_transaction_log_records_every_request`, `monitors::flowbar_brightness_sync_shows_conflict`.
- **N:**
  - `cargo check -p muster-monitors -p muster-platform -p musterd --tests`;
  - `xcrun clang -fsyntax-only -mmacosx-version-min=14.0 -fobjc-arc SH:Sources/Display/Monitors.m`;
  - `scripts/gen-protos.sh`, then `swift build --target MusterCore`.
- **Full:** C; R `-p muster-monitors -p muster-platform -p musterd`; G; O, if the slice adds a read-only `MonitorsTests.m`; X+ios; L+apple+swift.
- **Unverified without devices:**
  - private symbol availability on the owner's macOS;
  - DDC on real monitors, and real I2C hangs;
  - ColorSync, Night Shift and True Tone interaction with gamma (desk-and-displays §14 items 6–7).
- **Device acceptance:** M1, M2, M3 and M5 (Mac-A built-in, Mac-B DDC and non-DDC); with Flowbar running and brightness sync on, the conflict notice shows.

### S13 · not built · Desk-wide dim and restore, and remote display control · open

- **Status: not built.** Each Mac's Displays page changes only its own displays. Building this amends ADR 0017.
- **Depends on:** S6, S9, S12.
- **Scope:**
  - **Remote operations.** `list`, `watch`, `set_level` and `dim` require `Access::Need(Permission::Desk(DeskRight::Displays))` (with `!covered`) and are routed by `Envelope.target`. A remote `set_level` or `dim` on a locked target is refused with `REFUSED_LOCKED`, never queued. **`restore` has its own `Access::DeskRestore`** (desk-and-displays §7.7): an active, non-controlled-only Desktop member that either holds Displays (cover and lock ignored) or is the requester of the outstanding dim it undoes; dispatch returns `DEFERRED` and persists it.
  - **Remote watch.** A remote `watch` streams the target's `MonitorsStatus`, pushes on every record change, and ends when the Displays right is lost or the link drops. Panel open and Refresh send each watched member a `list` that re-reads DisplayServices and never DDC.
  - **Desk-wide dim and restore.** `dim_desk{targets}` and `restore_desk{targets}` (targets computed by app-core from `KnownHost.services` and the grants) fan out. Targets apply requests in arrival order; the request id is a correlation tag only, and the requester comes from the authenticated principal. An ordinary restore undoes every outstanding entry. Dim captures the pre-dim level only when no dim is outstanding, and `origin` takes the newest dim. On a locked target DisplayServices and gamma restore at once and DDC waits; under a cover the restore is deferred. Each Mac reports its outcome. Restore is never refused locally. A run's `Reach.ddc` comes from `Controller::ddc_reach`; its DDC steps are bracketed by `ddc_started`/`ddc_finished` (a write first waits for `ddc_write_at`), and its gamma writes are reported with `gamma_written`.
  - **The `"monitors.v1"` capability** (`muster_proto::MONITORS`).
  - **The chord** restores only entries whose origin requester is this Mac (R90, desk-and-displays §7.5).
  - **The CLI.** `muster monitors list|dim|restore`; `restore` is the terminal recovery path.
- **Files:** `C:musterd/src/monitors/`, `C:musterd/src/{handler.rs, network.rs}` (the `Access::DeskRestore` variant in `authorize_request`), `C:musterd/src/desk/` (the chord hook), `C:muster-proto/src/lib.rs`, `C:muster-cli/src/`, `muster.proto` and generated Swift.
- **Flowbar tests ported:** UC 16, dim and restore part (`UniversalControlTests.swift:489-493`) → `dim_desk_reports_each_mac`. New:
  - `monitors::chord_restores_only_own_dim`, `monitors::cross_requester_dim_keeps_original_level` (Mac-A dims, Mac-C dims, restore returns the pre-A level; Mac-A's chord no longer restores after Mac-C's dim), `monitors::retry_after_partial_failure_keeps_saved_level`;
  - `monitors::arrival_order_not_id_order` (ids in reverse order, one `u64::MAX`), `monitors::requester_counter_reset_restore_applies`, `monitors::restore_undoes_other_requesters_dim`;
  - `locked_target_refuses_dim_defers_only_ddc_restore`, `restore_never_refused_locally`, `remote_level_needs_displays_right`, `remote_set_level_refused_while_locked`;
  - `restore_deferred_under_cover_then_applied_on_release`, `restore_own_dim_after_displays_revoked`, `restore_of_other_requesters_dim_needs_displays`;
  - `monitors::remote_group_updates_after_peer_change`, `monitors::remote_watch_cancelled_on_displays_revoke`, `monitors::panel_open_rereads_remote_display_services_without_ddc`.
- **N:**
  - `cargo check -p musterd -p muster-cli -p muster-proto --tests`;
  - `scripts/gen-protos.sh`, then `swift build --target MusterCore`.
- **Full:** C; R `-p musterd -p muster-cli -p muster-proto`; G; X+ios; L+apple+swift.
- **Unverified without devices:** outcome timing across three real Macs, and a lock racing a dim.
- **Device acceptance:** M4 (with its lock, Locked Use and cross-requester steps), M7, and A10's dim half (the chord restores Mac-A's own desk-wide dim).

### S14 · [archived ADR 0434](../adr/archive/0434-display-disconnect-and-reconnect.md) · Display disconnect and reconnect · open

- **Depends on:** S12.
- **Scope:**
  - the helper's display-configuration transaction with `.forSession` scope, on its main thread;
  - the last-display guard re-read atomically in the helper;
  - `disconnect`, `connect` and `forget` (local only);
  - kv `monitors.disconnected`, keyed by UUID;
  - [archived ADR 0448](../adr/archive/0448-reconnect-a-display-when-none-is-left-active.md): reconnecting a display by itself when none is left active (`muster-monitors::recover`, the helper's `DisplayActive` refusal, protocol 3).
- **Files:** `SH:Sources/Display/Monitors.m`, `C:muster-platform/src/bin/muster-panel.rs`, `C:musterd/src/monitors/`, `muster.proto` and generated Swift; for archived ADR 0448 `C:muster-monitors/src/recover.rs`, `C:muster-platform/src/monitors_wire.rs`, `C:muster-platform/src/macos/monitors_helper.rs` and `C:musterd/src/monitors/recover.rs`.
- **Flowbar tests ported:**
  - DD 1 (`monitors_helper::configuration_symbol_resolves`, macOS host);
  - DD 7 (`monitors::disconnected_list_persists_by_uuid`);
  - DD 8 as device step M6.
- **N:**
  - `cargo check -p muster-monitors -p muster-platform -p musterd --tests`;
  - `xcrun clang -fsyntax-only -mmacosx-version-min=14.0 -fobjc-arc SH:Sources/Display/Monitors.m`;
  - `scripts/gen-protos.sh`, then `swift build --target MusterCore`.
- **Full:** C; R `-p muster-monitors -p muster-platform -p musterd`; G; X+ios; L+apple+swift.
- **Unverified without devices:** the private configuration call on current macOS, and the behaviour across logout and reboot; for [archived ADR 0448](../adr/archive/0448-reconnect-a-display-when-none-is-left-active.md), whether the call re-enables a display while none is active, whether a disabled display stays online or reads asleep, and whether keys pressed then move the HID idle time.
- **Device acceptance:** M6, and the device steps of [archived ADR 0448](../adr/archive/0448-reconnect-a-display-when-none-is-left-active.md).

### S15 · [archived ADR 0435](../adr/archive/0435-menu-bar-summary-and-ambient-session-feed.md) · Menu bar summary and the ambient session feed (app-core) · open

- **Depends on:** none.
- **Scope:**
  - **Protos.** `ViewModel.menu_bar = 372`, `Intent.menu_panel = 372` and `Intent.menu_action = 373`, with the shared vocabulary (`Tone`, `ActionRole`, `Confirm`, `PanelAction` with `presentation`, `Presence`, `More`, `MenuFocus`) and the menu messages of menu-bar-ui §9.3.
  - **The projection.** `update/menu_bar.rs` derives the badge (PROBLEM › NEEDS_YOU › WORKING), session rows, device rows, the offline-host notices and the summary. The section order stays fixed presentation in Swift (menu-bar-ui §3.1).
  - **The feed.** `menu_watches` holds one existing catalog watch per reachable service device. It never skips a device the main list also watches. It survives `Lifecycle::Background` on the desktop; it is cleared when the item is hidden and by `cancel_all`. Its events arrive as their own `Msg::MenuCatalog{device, menu_epoch, ..}` and land in `state.menu_sessions`, never in `Msg::Agents`/`agents_epoch` or `state.agents.sessions` (desk-and-displays §8.4).
  - **Opening a session.** A session row sends `MenuAction{row_key, "open"}`; app-core resolves the `AgentSession` from `state.menu_sessions`, sets `state.selected` and calls `show_chat` directly, bypassing the main list's listed-session check (`update/agents.rs:407-421`).
  - **Seen failures.** The watermark lives in app-core's desktop state directory and is capped at 500 entries.
  - **Text.** The i18n domain `menu`.
  - **Later rows.** Desk and display attention rows arrive in S16 (ADR 0017).
- **Files:**
  - `C:muster-proto/proto/app.proto`;
  - `C:muster-app-core/src/update/{menu_bar.rs, shell.rs, agents.rs}` and `src/state.rs`;
  - `C:muster-app-core/tests/menu_bar.rs`;
  - the `menu` domain in the `muster-i18n` catalog;
  - generated Swift.
- **Flowbar tests ported:**
  - MR 5 (`menu_bar::caps_rows_and_counts_more`);
  - new, from menu-bar-ui §9.7: badge priority over all 4 × 4 combinations; `waiting_approval` has no `progress` and `running` does (ADR 0010); the offline host row; the watermark; `menu_bar::ambient_watch_survives_background`; `menu_bar::feed_survives_background_while_main_list_watches_all` (a new `waiting_approval` event after Background shows NEEDS_APPROVAL); `menu_bar::feed_survives_filter_change`; `menu_bar::open_feed_only_session_opens_chat` (no toast); `menu_bar::open_after_background_opens_chat`; `menu_bar::open_from_panel_uses_same_draft_key`; embedded gating.
- **N:**
  - `cargo check -p muster-proto -p muster-app-core -p muster-i18n --tests`;
  - `scripts/gen-protos.sh`, then `swift build --target MusterCore`.
- **Full:** C; R `-p muster-app-core -p muster-i18n -p muster-ffi`; G; X+ios; L+swift.

  No paired Agent harness case applies: the slice reads the catalog but changes no identity, routing or delivery (`tests/harness/README.md`).
- **Unverified without devices:** catalog volume across several hosts, and hosts on older Muster versions.
- **Device acceptance:** none in this slice (no UI). U2 runs in S17.

### S16 · [archived ADR 0436](../adr/archive/0436-sharing-and-display-projections.md) · Sharing and display projections (app-core) · open

- **Depends on:** S8–S15 and the one-switch change ([archived ADR 0455](../adr/archive/0455-one-sharing-switch.md)). It projects only what the daemon exposes.
- **Contract.** archived ADR 0436 §2 freezes it: every `app.proto` message, field name and number; which actions are typed intents and which are `menu_action`; every field Swift reads; and every `desk`, `monitors` and `menu` text key with en and zh-Hans (§12). S17 and S18 build against it.
- **Scope:**
  - **S16-0.** [archived ADR 0436](../adr/archive/0436-sharing-and-display-projections.md) and these amendments.
  - **S16-1, daemon prerequisites.** `DeskStatus.sending_to = 11`, `visitor = 12` and `end = 13` (`DeskEnd`), carried through the engine's status so that watches wake; `DeskTile.name = 6` in every literal; `DeskPermissions.holder_path = 6`; `MonitorsStatus.listed = 7`. `MonitorsStatus` 4 and `MonitorsRequest` 4–7 stay free for S13, `DeskRequest` 12–13 for S10.
  - **S16-2, `app.proto`.** `ViewModel.desk = 370`, `monitors = 371` and `settings_section = 373` (`SettingsTarget`, one-shot like `focus_id`); `Intent.desk = 370`, `monitors = 371` and `open_settings = 374`; `Effect.copy_text = 16`; `ATTENTION_CLIPBOARD_NOTICE = 11`. The S15 three-rights types (`DeskRightCode`, `RightOption`, `AllowForm`, `MenuAction.rights`, `PRESENTATION_EXPAND_FORM`) are deleted, their numbers and names reserved. `SettingsSection` has `SETTINGS_SECTION_UNSPECIFIED = 0` ("no page chosen"; macOS renders it as General, iOS as the category list) and `SETTINGS_SECTION_SHARED_MACS = 6`.
  - **S16-3, layer edges.** `muster-app-core` → `muster-desk` and `muster-monitors`.
  - **Watches.** One `DeskRequest.watch` and one `MonitorsRequest.watch` on the local musterd, handled as `Ev::Desk` and `Ev::Monitors` (`Event` 346, 347), while app-core runs on a macOS desktop. Each reopens with backoff (2 s, 4 s, at most 30 s) after every end, and at once on a `Msg::Info` success. No remote watch until S13.
  - **Desk projection.** `DeskView`:
    - the one switch, "Share with other Macs" (ADR 0017), with "Pause Sharing" and "Resume Sharing";
    - modes, including OFF, NEEDS_PERMISSION (read by app-core), INTERRUPTED, Secure Input and INTERFACE_DOWN, and `DESK_STOPPED` with `stopped_by` naming the delivering peer ("via <Mac>" when it is not the stamp's author, desk-and-displays §5.9);
    - members with one share right each ("Share with {mac}") and access lines for both directions: a Mac not shared reads NOT_SHARED both ways, and a peer that lets this Mac in without its clipboard reads KEYBOARD_ONLY ("may run an older Muster");
    - candidates and invites, with a `Confirm` and no checkboxes;
    - permission rows for Accessibility, Input Monitoring and Post Event (no Screen Recording row), with the holder path and Copy;
    - the mini map (tile state, pointer, arrow, context menu) and the arrangement draft, using `muster-desk` arrange; ADR 0017 placement;
    - the interface picker (ADR 0017), relay, `release_chord`, `take_back` and `resume`;
    - the Members tile with "Manage…".
  - **Monitors projection.** `MonitorsView` for this Mac: apply modes, write states, blocks, the Settings detail line (`MonitorRow.detail`), the DDC switch, Disconnect (with its Confirm and the last-display reason), Reconnect, Forget, Refresh, Try Again, the Flowbar brightness-sync notice, and "Ask before dimming" (`ask_before_dim`, `ask_before_dim_label`), musterd's existing stored setting.
  - **Actions.** Every button is a `PanelAction` sent as `menu_action{row_key, action_id}`; controls with a value use `DeskIntent` and `MonitorsIntent` (archived ADR 0436 §2.5). `PanelAction.presentation` is `RAISE_MAIN_WINDOW` on actions that open Muster's own Settings (`OpenSettings{section}`). Add, Allow, Remove, Stop Sharing and Disconnect carry a `Confirm`; a grant never offers "don't ask". `open_settings` on a permission row emits the existing `OpenUrl` effect with the pane for its `PermissionKind`; `restart_service` goes through the existing gated restart path; `copy_path` emits `CopyText`.
  - **Attention rows** for sharing and displays, including the one-time clipboard notice (ADR 0017). Dismissals persist in `menu-dismissed.json`.
  - **Pause Sharing and Quit.** `DeskIntent.pause_for_quit(id)`; the view echoes the id once `set_enabled(false)` answers OK.
  - **Text.** The i18n domains `desk` and `monitors`, and three `menu` keys. Count plurals use two keys chosen in Rust, following `timeline.toml` (menu-bar-ui §11.4).
- **Not in S16.** No field is allocated for S10's `remote_capture` and `remote_capture_allowed`, nor for S13's remote groups, Dim all, Restore and outcome roll-up. "Ask before dimming" was first left to S13 too; ADR 0017 allocates it (`MonitorsView.ask_before_dim = 10`, `ask_before_dim_label = 11`, `MonitorsIntent.set_ask_before_dim = 3`), since the setting already exists in musterd, though nothing dims yet (archived ADR 0436 §6). There is no clipboard switch: `send_clipboard` is gone (ADR 0017).
- **Files:**
  - `muster.proto`; `C:musterd/src/desk/{engine.rs, service.rs, mod.rs}`, `C:musterd/src/monitors/mod.rs`, the `C:muster-cli/src/desk.rs` literals, `C:musterd/tests/desk_service.rs`;
  - `app.proto`, the generated Swift and HarmonyOS copies, and `MA:Sources/MusterUI/MusterModel.swift` (the `copy_text` effect);
  - `C:muster-app-core/src/update/{desk/, monitors.rs, settings.rs, menu_bar.rs, network.rs}`, `render.rs`, `drafts.rs`, `state.rs` and `Cargo.toml`;
  - `check-layers.py` and `MODULES.md`;
  - the `muster-i18n` catalog.
- **Tests.** In-crate app-core tests beside each module on the `desktop()` fixture (`C:muster-app-core/src/update/desk/tests.rs`, `src/update/monitors/tests.rs`, `src/update/menu_bar/tests.rs`), and for S16-1 `desk_service::watch_names_target_visitor_and_end` and `monitors::tests::listed_after_first_list`. Flowbar tests ported:
  - MR 1 (`monitors::tests::monitors_projection_from_status`) and MR 6 (`desk::tests::permission_rows_projection`);
  - the menu-bar-ui §9.7 desk and display tests, as amended there by [archived ADR 0436](../adr/archive/0436-sharing-and-display-projections.md).
- **N:**
  - `cargo check -p muster-proto -p musterd -p muster-cli -p muster-app-core -p muster-i18n --tests`;
  - `scripts/gen-protos.sh`, then `swift build --target MusterCore` and `--target MusterUI`.
- **Full:** C; R `-p musterd -p muster-app-core -p muster-i18n -p muster-ffi`; G; X+ios; L+swift.
- **Unverified without devices:** nothing new. These are pure projections, accepted through S17 and S18.
- **Device acceptance:** none in this slice.

### S17 · [archived ADR 0437](../adr/archive/0437-menu-bar-status-item-and-panel.md) · Menu bar status item and panel · open

- **Depends on:** S16.
- **Scope:**
  - **The delegate owns the model.** `@NSApplicationDelegateAdaptor(MusterAppDelegate.self)`; `MusterAppDelegate` is an `ObservableObject` with `let model = MusterModel()`, and `MusterMacApp` passes `appDelegate.model` to `MusterRootView` and `MusterSettingsCommands` (both already take `@ObservedObject var model`). `applicationDidFinishLaunching` calls `MusterModel.startOnce()`, which holds the former window `.task` body behind one flag (the window `.task` only calls it too), and creates the `NSStatusItem`.
  - **Pre-core states.** While `core == nil` the status item shows one of three Swift-decided states: Starting (dimmed, "Muster is starting"), Needs setup (`gate != nil`; dimmed with the PROBLEM badge) or Could not start (`startError != nil`; dimmed with the PROBLEM badge). In the last two a click opens the main window, which hosts `DesktopGateView` and the retry view; in Starting a click shows a minimal panel (menu-bar-ui §2.1).
  - **The panel.** A non-activating `NSPanel` hosts the SwiftUI panel. Its `NSHostingView` has `sizingOptions = []`; `MenuPanelController` reads the content's fitting height and applies it through the pure `PanelFrame` function (keeps the top edge, ignores differences under 0.5 pt, clamps to `min(visibleFrame.height − 96, 720)`). The panel follows menu-bar-ui §3–§4: sections, rows, the mini map, focus and announcements, against the ADR 0017 contract (the outcome strip is S13's).
  - **Testable parts live in MusterUI** (`#if os(macOS)`): `MenuBar/StatusGlyphs.swift` (the mode × badge table and the compositor of the 12 template images) and `MenuBar/PanelFrame.swift`. The mark, mode-marker and badge template PDFs are plain package resources (`Sources/MusterUI/Resources/StatusGlyphs/*.pdf`, `.process` in `Package.swift`, loaded through `Bundle.module`), not an asset catalog, because command-line SwiftPM does not compile `.xcassets`. `StatusItemController`, `MenuPanelController` and `WindowPresenter` also live in `MenuBar/` (archived ADR 0437 §3); `Apps/macOS` keeps only `@main` and `MusterAppDelegate`, which calls `MusterModel.startOnce()`.
  - **Tokens.** `MusterTokens` (its AppKit appearance lookup under `#if os(macOS)`, with a `UITraitCollection` arm for iOS) and `MusterPrimaryButtonStyle` (accent fill, `onAccent` label, token pairs for pressed and disabled) are built. `scripts/check-design-tokens.py`, scoped by directory to `MusterUI/MenuBar/`, `Monitors/`, `Settings/` and `DesignSystem/` and rejecting `.borderedProminent` there too (menu-bar-ui §7.6), is open (archived ADR 0437 §11, item 8).
  - **Windows.** `WindowGroup(id: "main")` stays. `WindowPresenter.showMain()` first looks for an existing main window (including a minimized one: deminiaturize, then `makeKeyAndOrderFront`), calls the captured `openWindow(id: "main")` from `WindowOpenerBridge` only when none exists, then activates. File › New Window is removed (`CommandGroup(replacing: .newItem)`, as `MusterDev/main.swift:77` does; owner decision 12), so the app has one main window.
  - **Accessibility.** `TurnProgressLabel` is `accessibilityHidden`; the session row's label adds a progress phrase (tokens, then a clock Swift computes at render time) through a new `ChatTurnProgress` overload of `TurnProgress.title`.
  - **The icon setting** (open, archived ADR 0437 §11 item 8). "Show Muster in the menu bar" in Settings › General: `@AppStorage("menuBarShown")`, reported in `MenuPanel.status_item_shown`.
  - **Keep Awake mirror** (open, archived ADR 0437 §11 item 8). "Keep Awake" and "Keep Screen On" toggles in Settings › General reuse the existing catalog keys and call `Caffeinate.shared.apply()` on change, as `KeepAwakeCommands` does (`KeepAwake.swift:68-75`), gated `#if os(macOS)`. Keep Awake stays in the app menu (ADR 0018).
  - **The right-click menu's ⌥ "Pause Sharing and Quit"** is open too (archived ADR 0437 §11 item 8): the menu's Quit always leaves sharing running, and the panel footer's ⌥ Quit pauses first.
  - **Remote capture** is not part of S17: the Remote viewer's capture report was left to S10, which is not built.
- **Files:**
  - `MA:Apps/macOS/{MusterMacApp.swift, MusterAppDelegate.swift}`; run `scripts/generate-project.sh` and commit the project diff;
  - `MA:Sources/MusterUI/MenuBar/*` (panel views, controllers, `WindowPresenter.swift`, `StatusGlyphs.swift`, `PanelFrame.swift`, `SharedMacsSection.swift`), `MA:Sources/MusterUI/MenuBar/SharedMacsMiniMap.swift` (also drawn on Settings › Shared Macs), `MA:Sources/MusterUI/Monitors/{MonitorsPanelSection.swift, BrightnessControl.swift}`, `MA:Sources/MusterUI/Resources/StatusGlyphs/*.pdf` with `MA:scripts/generate-status-glyphs.py`, `MA:Package.swift` (resources);
  - `MA:Sources/MusterUI/DesignSystem/{MusterTokens.swift, MusterPrimaryButtonStyle.swift}`, the file that holds `TurnProgress.title(_:now:)` (a `ChatTurnProgress` overload beside it);
  - open with archived ADR 0437 §11 item 8: `MA:Sources/MusterUI/NetworkScreens.swift` (the General page body, `generalSettings` at `:681`) and `MA:Sources/MusterUI/SettingsGeneral.swift`, and `scripts/check-design-tokens.py`;
  - `Apps/Shared/Localizable.xcstrings` (including "Muster's service needs setup" and "Muster could not start");
  - tests in `MA:Tests/MusterCoreTests/`.

  New UI files are gated `#if os(macOS)`.
- **Flowbar tests ported.** Structural tests replace snapshots: under `swift test`, `NSHostingView` exposes no SwiftUI accessibility tree, so the section order, the focus and VoiceOver order and the spoken text are tested through the pure `PanelLayout`, the sections' element lists and their labels ([archived ADR 0437](../adr/archive/0437-menu-bar-status-item-and-panel.md) Verification):
  - MR 1, 4 and 6 (Swift halves: `MenuPanelLayoutTests`, `SharedMacsSectionTests`, `MonitorsPanelModelTests`), MR 3 (`StatusGlyphsTests.testEveryModeAndBadgeGlyphExistsAndDiffers`), MR 7 (Swift only: `MusterTokensTests`), MR 8 (`MenuPanelLayoutTests.testSectionsKeepTheirFixedOrder`, and the whole panel laid out in `SharedMacsSectionTests.testThePanelLaysOutWithTheSection`);
  - MR 9–11 (`PanelFrameTests.testResizeKeepsTheTopEdge`, `.testSubPointDifferenceDoesNotResize`, `.testClampsToTheVisibleFrameWithEightPointMargins`, and `MenuPanelControllerTests.testOpenPanelShrinksAndGrowsToItsContentKeepingTheTopEdge`);
  - new: `MenuPanelModelTests`, `MenuPanelSpeechTests` (a WORKING row's label carrying the tokens and clock text and a NEEDS_* row's label carrying neither; `testButtonStyleFollowsOnlyTheRole`: style depends only on `role`, PRIMARY's pair is (`onAccent`, `accent`), Swift never branches on `id`), `PauseAndQuitTests`, `StatusItemTests` (the pre-core states and the right-click menu), `WindowPresenterTests`, `PreviewThrottleTests`, `BrightnessControlTests` and `SharedMacsMiniMapTests`. A Keep Awake mirror test comes with the General rows (open).
- **N:** `swift build --target MusterUI`.
- **Full:**
  - C (the token lint is open, archived ADR 0437 §11 item 8);
  - G with filter `MusterTokensTests|StatusGlyphsTests|StatusItemTests|PanelFrameTests|MenuPanel|PauseAndQuitTests|SharedMacs|BrightnessControlTests|MonitorsPanelModelTests`, then the full `swift test`;
  - X+ios (with project regeneration); L+swift (compile checks only, archived ADR 0437 Verification).
- **Unverified without devices:**
  - key focus of the non-activating panel over full-screen Spaces;
  - notch overflow;
  - glyph legibility at 1×;
  - VoiceOver order;
  - Swift-literal Chinese: `swift test` has no String Catalog, so the tests check zh-Hans for Rust text only; Swift literals in zh-Hans are checked on devices (T8, U3).
- **Device acceptance:**
  - U2, U3 and U4; T5, T6 (no window, minimized, already open: exactly one main window each time), T7 and T8;
  - panel run of A2's Allow on Mac-B: one confirmation with no checkboxes, after which keyboard and mouse and the clipboard are shared both ways (ADR 0017);
  - input-spec D23 and desk-and-displays A15 move to S10, with the capture report.

### S18 · [archived ADR 0438](../adr/archive/0438-shared-macs-and-displays-settings-pages.md) · Settings: Shared Macs, Displays, the arrangement sheet and the Access mirror · open

- **Depends on:** S17.
- **Scope:**
  - **Navigation.** The macOS Settings selection follows `vm.settings_section` (`SettingsTarget`, applied once per `id`, with `UNSPECIFIED` rendered as General); a sidebar choice sends `OpenSettings`, so Rust stays the source. It replaces the Swift `@State` category (HEAD `NetworkScreens.swift:566-608`). On iOS, `UNSPECIFIED` shows the category list and Back sends `OpenSettings{UNSPECIFIED}`. Shared Macs and Displays come after This device and before Integrations, shown while `vm.desk.supported` and `vm.monitors.supported`. The reason is deep-linking from the panel; titles are already localized through `Category.title` (`:577-587`).
  - **Shared Macs page** (ADR 0017):
    - "Share with other Macs", with its caption and the concealed note;
    - members with one switch each, "Share with {mac}", and candidates with the Add confirmation;
    - Options: relay, and "Connect over", the interface picker (ADR 0017). Lock together was added later ([archived ADR 0498](../adr/archive/0498-device-controls.md)); there is no clipboard switch;
    - Release: the release chord, ⌃⌥⇧X;
    - permission rows (no Screen Recording row).
  - **Displays page:** per-display rows with the detail line (kind, size, main, resolution, refresh), the "Use DDC/CI" switch, disconnected displays, the Flowbar brightness-sync notice, and "Ask before dimming", bound to musterd's stored setting (archived ADR 0438 §4). Dim all and Restore are S13's.
  - **The arrangement sheet:** canvas, drag, inspector, issues and the conflict banner (menu-bar-ui §4.5–4.6).
  - **The Access page mirror.** Grants are shown read-only with "Manage…" (HEAD `:986-998`).
  - **Members tile.** "Shared Macs: {count}" with "Manage…" (`DeskView.members_tile`, `manage`; HEAD `:1004-1033`), drawn by `SharedMacsTile` like ADR 0004's `DeviceControlTile` but with a button, so `DeviceControlTile` stays private (archived ADR 0438 §6).
  - **Copy fix.** "Enable musterd" replaces the existing text (HEAD `:895`).
- **Files:**
  - `MA:Sources/MusterUI/NetworkScreens.swift` (an existing surface, outside the token lint);
  - `MA:Sources/MusterUI/Settings/` (archived ADR 0438 §7): `SettingsCategory.swift`, `SettingsActions.swift`, `SettingsActionButton.swift`, `SharedMacsSettings.swift`, `SharedMacsTile.swift`, `DisplaysSettings.swift`, `DisplayLevelSlider.swift`, `AccessPolicyDraft.swift`, and for the sheet `ArrangementSheet.swift`, `ArrangementCanvas.swift` and `ArrangementActions.swift` (inside the token lint once it exists);
  - `Localizable.xcstrings`;
  - tests: `SettingsNavigationTests`, `SharedMacsSettingsTests`, `DisplaysSettingsTests`, `AccessAndMembersSettingsTests` and `ArrangementSheetTests` (the canvas fit and the drag in desk points, what each edit, key and button sends, and what VoiceOver says), with the pages laid out in an `NSHostingView` rather than snapshot tests.
- **Flowbar tests ported:** none. The arranger logic was ported in S5 and its projection in S16.
- **N:** `swift build --target MusterUI`.
- **Full:** C (the token lint is open, archived ADR 0437 §11 item 8); G (filter `Arrangement|Settings`, then the full suite); X+ios; L+swift (compile checks only).
- **Unverified without devices:** drag feel and sheet sizing on small displays.
- **Device acceptance:**
  - **S18-1.** On Mac-A, add Mac-B in Settings. On Mac-B, allow it from the panel. Both member rows show both directions.
  - **S18-2.** While Mac-A drives Mac-B, rearrange and apply on Mac-C. The pointer stays where it is, and the new edges apply from the next crossing (desk-and-displays §5.10).
  - **S18-3.** Open a stale Access page draft, change a grant in Shared Macs, then save the Access page. The grant change survives (desk-and-displays §6.6).
  - **S18-4.** Check every page in English and Simplified Chinese on macOS. iOS shows neither page (Universal Control is macOS only), so its Settings list is a compile check only.

### S19 · not built · Open Muster at login · open

- **Status: not built.** The app is not a login item and musterd does not open it (ADR 0018). Building this amends ADR 0017 and ADR 0018.
- **Depends on:** S7, S17.
- **Scope:**
  - **The policy** in `login_handoff.rs`. musterd launches only when all of these hold:
    - the flag `app.open_at_login` is set (default on, D4);
    - musterd runs in the Aqua session, and the console login is done (`session_signals`);
    - `app.login_launched` differs from the current audit session id;
    - no app process runs (`app_pid`), and the shared `STARTING` slot is free.
  - **The record.** `app.login_launched = <asid>` is written once the first check after console login done has run, whatever its outcome (launched, retry window expired, flag off, app running); never before login done or outside Aqua.
  - **The launch.** `/usr/bin/open -n -g -a <this_app()> --args --launched-at-login` through a `launch()` variant that waits for `open` off the main thread and returns its exit status, retried for up to 60 s with `app_pid` and the slot re-checked before every retry (HEAD `C:muster-platform/src/macos/handoff.rs:228`, `:393`, `:420`). `open_arguments` gains `-g` and `--args --launched-at-login`.
  - **ADR 0018's hand-off changes.** `STARTING` becomes `{ urls, reopen_pending, windowless }`; the login path takes it under the same lock; a reopen during a windowless launch, or in the `PROCESS_NOT_READY` branch (`handoff.rs:271-276`), is queued and forwarded, never dropped (desk-and-displays §8.5).
  - **Fields.** `Request.desktop_app = 350` (`DesktopAppRequest{open_at_login}`, LocalOnly), `DeviceState.open_app_at_login = 24` and `Intent.set_open_at_login = 375`.
  - **Settings.** The "Open Muster at login" row in Settings › General.
  - **No window at login.** With `--launched-at-login` the app opens none: `.defaultLaunchBehavior(.suppressed)` on macOS 15 and later, and the delegate closes the window on macOS 14. If the start ends at the setup gate or fails, the app opens the main window. The flag parser is `MA:Sources/MusterUI/LaunchOptions.swift` (testable under `swift test`); `MusterMacApp.swift` only calls it.
  - **ADR relations:**
    - it honours ADR 0018's rule that the app is not a login item;
    - it extends ADR 0018 with a third hand-off path and changes its reopen rule;
    - it extends ADR 0018, because Keep Awake now runs from login (Q5);
    - it cites the LaunchAgent startup rules (ADR 0018).
- **Files:**
  - `C:musterd/src/{login_handoff.rs, lib.rs, handler.rs}` and `C:muster-platform/src/macos/handoff.rs`;
  - `muster.proto`, `app.proto` and `C:muster-app-core/src/update/`;
  - `MA:Apps/macOS/MusterMacApp.swift`, `MA:Sources/MusterUI/LaunchOptions.swift`, `MA:Sources/MusterUI/NetworkScreens.swift` (the General page body) and `MA:Sources/MusterUI/SettingsGeneral.swift`;
  - `MA:Apps/Shared/Localizable.xcstrings` ("Open Muster at login" and its footer, en and zh-Hans);
  - generated Swift.
- **Flowbar tests ported:** none. New:
  - `login_handoff::guard_matrix`: flag off and app running both write the record; a later check in the same session does not launch; not Aqua; retry window; a hand-off launch holding the slot; an app pid present but not ready (-600);
  - `handoff::open_arguments_login`, `handoff::reopen_queued_during_windowless_launch`;
  - an app-core forwarding test;
  - a Swift test of `LaunchOptions` parsing.
- **N:**
  - `cargo check -p muster-platform -p musterd -p muster-app-core --tests`;
  - `scripts/gen-protos.sh`, then `swift build --target MusterUI`.
- **Full:** C; R `-p muster-platform -p musterd -p muster-app-core`; G; X+ios; L+apple+swift.
- **Unverified without devices:** Launch Services readiness early in login, and window suppression on macOS 14.
- **Device acceptance:**
  - U1 (including the "Open at login" off/on steps and the Dock-click race) and T4 (including the gate path);
  - T3 only if U1 fails. Choosing `SMAppService.mainApp` would need an amendment to ADR 0018's rule that the app is not a login item;
  - Keep Awake starts at login with the app (Q5, accepted by owner decision 12).

### S20 · not built · Flowbar parity record and retirement of Flowbar's desk and display roles · open

- **Status: not built.** No parity record was written; desk-and-displays §11 keeps the test map. Building this amends ADR 0017.
- **Depends on:** S1–S19, and S21 if it was built.
- **Scope (documentation only):**
  - the final Flowbar test map, with links to the Muster tests from `desk-and-displays.md` §11;
  - **Flowbar behaviour changes with no test counterpart:** Secure Input now makes the source's edges solid (R133), reversing Flowbar commit `b6b9af0` (per the owner's answer in §3.1); Flowbar's desk-wide "source → target" stream list (`UniversalDeskView.swift:84-86`) is dropped, because with per-target admission no Mac learns about streams between two other Macs (desk-and-displays §5.2); Auto-sync brightness is not ported (D6, Q10);
  - the D2 "no interop" record, and that "retired" means Flowbar's Universal Control and Displays roles: the app stays installed where it hosts the MLLM gateway (D2);
  - the owner's steps on each Mac: in Flowbar, Disconnect Universal Control (this persists `reconnectOnLaunch = false`) and turn off brightness sync (`followBuiltInBrightness`); keep Flowbar and its login item on Macs that serve MLLM; remove Flowbar only on Macs that do not use the gateway, noting that this also removes the gateway there;
  - the final ported-file list in `docs/third-party/flowbar-MIT.txt`;
  - a check of `docs/MODULES.md`.
- **Files:** an amendment to ADR 0017, `docs/third-party/flowbar-MIT.txt`, and `docs/MODULES.md` if the check finds a gap.
- **N:** none.
- **Full:** C only. These are documentation checks; no application build is needed (AGENTS.md).
- **Device acceptance:** on Mac-A, Mac-B and Mac-C, disconnect Flowbar's Universal Control and turn off its brightness sync; confirm that no `FlowbarInput` process runs and musterd's arm refusal clears with Flowbar (and its MLLM gateway) still running; then run the consolidated checklist (§3) on the final signed build.

### S21 · not built · Desk motion datagram (conditional) · open

- **Status: not built.** `MOTION_DATAGRAM` and tag 0x02 stay reserved.
- **Built only if** A13 (S9) misses a threshold in desk-and-displays §4.5.
- **Depends on:** S9 and a failed A13.
- **Scope:**
  - tag 0x02: coalesced `Motion` only, in the 36-byte format of desk-and-displays §4.5, sent only to peers that declared the `MOTION_DATAGRAM` feature bit; without the bit, motion stays on the input stream (the ADR states this fallback);
  - a desk route in the muster-net datagram loop beside `media_routes` (HEAD `C:muster-net/src/node.rs:1438-1448`);
  - musterd's desk sender and receiver.

  It amends the network contracts.
- **Files:** `C:muster-net/src/node.rs`, `C:musterd/src/desk/`, `C:muster-desk/src/wire.rs`.
- **Flowbar tests ported:** none. New: `node::desk_datagram_routed_beside_media`, `desk_service::motion_datagram_coalesces_and_drops_stale_generation`, `desk_service::no_datagram_without_feature_bit`.
- **N:** `cargo check -p muster-net -p muster-desk -p musterd --tests`.
- **Full:**
  - C; R `-p muster-net -p muster-desk -p musterd`;
  - X;
  - L. Its vnet network-namespace step runs in the Linux job because muster-net changes.
- **Device acceptance:** A13 again (the same `muster desk status --json --reset` fields), plus A3 and A12.

---

## 2. Order and parallelism

```
start in parallel: S1, S2, S6, S7, S15
S2 → S3 → S4                     (clean-room chain; S2 merges after S1)
S2 → S5 (merges after S3)
S3, S5, S6 → S8 → S11
S4, S7, S8 → S9 → S10
S1, S7 → S12 → S14 ; S6, S9, S12 → S13
S8–S15 → S16 → S17 → S18
S7, S17 → S19
S1–S19 → S20 ; S21 only after a failed A13
```

- **Critical path:** S2 → S3 → S4 → S9 → S10 → S16 → S17 → S18/S19 → S20.
- **Schema slices:** S6, S8–S16 and S19 touch protos. Each regenerates Swift (block G), runs X+ios, and re-checks the field maxima (`Request`, `Response`, `Event`, `DeviceState`, `Policy`, `ViewModel`, `Intent`) on `origin/main` and every branch before merging. The design numbers are listed in `desk-and-displays.md` §4.4 and §8.1.

---

## 3. Consolidated owner acceptance checklist

### 3.1 Decisions (answer before the named slice merges)

- [x] **Record numbering (resolved).** The slices took 0421–0441 because 0420 was taken. Their records are now archived under ADR 0017, and desk work amends ADR 0017.
- [x] **Secure Input (S3/S9; desk-and-displays §14 item 20). Decided (D9): keep R133.** The source's edges are solid and the pointer stays home while Secure Input is on, deliberately unlike Flowbar commit `b6b9af0`; the reversal is recorded in S20.
- [x] **Two locked Macs (S3/S10; desk-and-displays §14 item 22). Decided (D12): accepted as designed.** A locked source is pointer-only and a locked target accepts only placement, so two locked Macs have no destination for each other (Flowbar had the same limit).
- [x] **Remote versus a desk visitor (S10; desk-and-displays §5.5, §14 item 14). Decided (D10): Remote may replace a visitor.** Remote's existing REPLACE path (takeover prompt, then `REPLACE`) revokes the desk visitor first (`release_all`, generation + 1, `Revoke{REMOTE_CONTROLLED}`); the Remote engine binds only after the desk acknowledges the release, and a missing acknowledgement fails closed after 2 s. A desk visitor never replaces Remote: while Remote holds the seat, `Enter` gets `REMOTE_CONTROLLED`.
- [x] **Updates while sharing (S9; extends ADR 0021). Decided (D12): the 5 min bound stands.** A desk visitor defers unattended updates only while its input was seen in the last 5 min or it holds anything; Sending or Pointing on the source always defers.
- [x] **File › New Window (S17). Decided (D12): removed** (`CommandGroup(replacing: .newItem)`, as `MusterDev/main.swift:77` does), so several main windows never share one `MusterModel` and its `core.lifecycle`.
- [x] **OPEN-6, Q4 (S3/S9). Decided (D11): only ⌃⌥⇧X** (the Muster Remote release chord). ⌃⌥⌘Esc is not a release chord.
- [ ] **R102 attribution (S9).** After A1/D1, confirm which identity each privacy pane lists. Then either amend input-spec R102 ("attributed to the Muster bundle") to say musterd's own entry, or keep it if the bundle is shown.
- [x] **Q2 (S6). Decided (D12).** Default rights on, off, off (Keyboard and mouse, Clipboard, Displays). Superseded by ADR 0017: one share right per Mac, on.
- [x] **Q3, desk-and-displays §14 item 8 (S8). Decided (D12).** No desk-wide Pause in v1; only the chord stops the whole desk, and Resume restarts it.
- [x] **Q7, desk-and-displays §14 item 15 (S8). Decided (D12).** Relay sharing off by default, receiver-owned.
- [ ] **Architecture §14 item 9 (S16).** Macs reachable only through another Mac show as walls until their owner grants input.
- [x] **Q8 (S13). Decided (D12).** Dim All includes this Mac by default. The chord restores only on a Mac that is sending; on a locked target only DDC waits for unlock.
- [x] **Q5 (S19). Decided (D12).** Keep Awake on by default now that the app starts at login.
- [x] **Q6 (S17). Decided (D12).** Quit leaves sharing and software dims running, with ⌥ for "Pause Sharing and Quit".
- [x] **Q9 (S15). Decided (D12).** Failed turns count as "needs you" until dismissed.
- [x] **Q10 (S12). Decided (D12).** Brightness Auto-sync is not ported.
- [x] **Q11 (S16). Decided (D12).** Copy for the set: "Shared Macs / 共享的 Mac".
- [ ] **S21 (after S9).** Build the motion datagram only if A13 misses a threshold.

### 3.2 Device runs (signed build; Mac-A laptop, Mac-B with a DDC and a non-DDC display, Mac-C)

- [ ] **S7:** S7-1, signals, including the `pmset -g log` sleep-acknowledgement check.
- [ ] **S9, input-spec steps:** D1–D6, D8–D22 and D24–D25. Record OPEN-2, 3, 4, 5, 7, 8, 9 and 11.
- [ ] **S9, desk-and-displays steps:**
  - [ ] A1: fresh install; readiness within 5 s; privacy-pane identities.
  - [ ] A2: add and allow through the CLI; a candidate stays a wall.
  - [ ] A3: 50 crossings; `crossing_ms`, `enter_admit_ms` and `motion_interarrival_ms` recorded from `muster desk status --json`.
  - [ ] A4: three Macs and hotplug.
  - [ ] A5: busy rules; own mouse while Home; Take Back.
  - [ ] A6: sending while receiving.
  - [ ] A10: input half. The chord stops the desk, with no auto-resume; Resume on Mac-B.
  - [ ] A11: `kill -9` with Command held.
  - [ ] A12: relay refusal, then allow; connection replaced mid-stream.
  - [ ] A13: baseline and vnet-load runs with `--reset`. It decides S21.
  - [ ] A16: unattended updates deferred while sending and while occupied; installed after Home; not deferred by a visitor idle for 5 min.
  - [ ] Flowbar's Universal Control connected: arming refused; after Disconnect in Flowbar, arming succeeds.
- [ ] **S10:**
  - [ ] A7: a locked target is pointer-only.
  - [ ] A8: the Locked Use inhibit is acknowledged within 2 s, and a relock does not spread.
  - [ ] A9: lock together after about 1 s; only a person's lock spreads; closing a lid does not lock the others.
  - [ ] A17: a phone's Remote viewer replaces a desk visitor only after its takeover prompt; the visitor goes Home with nothing held on the Mac before Remote starts; the visitor is refused while Remote holds the Mac.
  - [ ] D7.
- [ ] **S11:** A14, clipboard across three Macs, 8 MiB, no echo, concealed types not sent, prompts and their identity recorded; no export after Pause.
- [ ] **S12:**
  - [ ] M1: per-display sliders across three methods.
  - [ ] M2: DDC deferred around lock, unlock and wake per the helper's transaction log; no display reconfiguration within 5 s of a Muster DDC request; kernel-log counts recorded against a DDC-off baseline.
  - [ ] M3: the gamma dim and Locked Use; the helper exits before the cover.
  - [ ] M5: `kill -9` of the helper; the record restores.
  - [ ] Flowbar brightness sync on: the conflict notice shows.
- [ ] **S13:**
  - [ ] M4: Dim desk across three Macs; a locked Mac-C refuses; Restore defers until unlock; a lock after the dim restores gamma at once and DDC 3 s after unlock; Locked Use during a dim completes the restore after release; dims from two Macs restore to the original level.
  - [ ] M7: the chord restores only Mac-A's own dim.
  - [ ] A10: dim half.
- [ ] **S14:** M6, disconnect and reconnect; the last display is refused; the list survives a musterd restart; a logout brings the display back and drops its entry (ADR 0017); record whether a lone disconnected built-in display comes back by itself, and that otherwise it comes back about 30 to 40 s after a key press (ADR 0017 device steps 1 to 7).
- [ ] **S17:**
  - [ ] U2: the panel feed stays live for 10 min with the window closed.
  - [ ] U3: every mode × badge state and resize, in English and Simplified Chinese (Swift literals included).
  - [ ] U4: the icon off and on; the Dock and window remain.
  - [ ] T5, T6 (no window, minimized, already open), T7 and T8.
  - [ ] D23 and A15: Remote viewer coexistence, including force-quitting the app while it holds capture.
- [ ] **S18:** S18-1 to S18-4.
- [ ] **S19:**
  - [ ] U1: login launch with no window; `kickstart -k` relaunches neither a quit app nor a second instance; "Open at login" off writes the record and launches nothing; a Dock click during the login launch gives one app and one window.
  - [ ] T4 (macOS 14 and 15 or later, and the gate path).
  - [ ] T3 only if U1 fails.
- [ ] **S21 (if built):** A13 again, A3 and A12.

### 3.3 Completion (S20)

- [ ] Every slice ADR records its device results under "Device acceptance", separate from code, test, signing and install states.
- [ ] On Mac-A, Mac-B and Mac-C, Flowbar's Universal Control is disconnected and its brightness sync is off, no `FlowbarInput` process runs, and musterd's arm refusal clears while Flowbar and its MLLM gateway keep running.
- [ ] `docs/third-party/flowbar-MIT.txt` lists every ported file, and no Deskflow or FlowbarInput text ships (D1, input-spec R4).
- [ ] The parity record (not written; it would amend ADR 0017) maps all 65 Flowbar tests (UC 30, AR 9, DC 7, DD 8, MR 11) to a Muster test, a device step, or a recorded drop with its reason, and lists the behaviour changes with no test counterpart (Secure Input, the desk-wide stream list, Auto-sync).
