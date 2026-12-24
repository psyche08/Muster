# Muster Universal Control: macOS input adapter — functional specification

- Date: 2026-12-09
- Status: Draft for implementation (clean-room specification). To be recorded as an ADR numbered 0417 or later (owner decision 8, Appendix B).
- License of the specification and of every artifact built from it: Apache-2.0 (Muster).
- Revision: clean-room specification review, 2026-12-09 (same source rules as the author). Requirements R143–R148, decision row F7b, D21–D25 and OPEN-11/12 were added; existing numbers are unchanged.
- Owner decisions applied (round 2): owner decisions 9–12 (Appendix B), 2026-12-09. Item 9: R133 stands as written (Secure Input at the source keeps edges solid and the pointer home); no open item depended on it. Item 10: R146 now also covers this Mac as a Muster Remote host: a Remote REPLACE revokes a desk visitor first, and a desk visitor never replaces Remote (R139 item 36, D23). Item 11: ⌃⌥⇧X is the only default release chord (R89, R139 item 9, D5); OPEN-6 is resolved. Item 12 needs no change here. No requirement was renumbered.
- Revision: slice S9, 2026-12-10. Section 7.16 (R149–R151) and R139 items 37–48 were added for a stream that the desk layer admits onto a Mac; R145, D17 and D21 gained cross-references only. Existing numbers are unchanged.
- Audience: an implementer who has never read any GPL input-sharing code. This document is meant to be sufficient on its own, together with Apple's public SDK headers and documentation and the USB HID Usage Tables.

Conventions. "MUST", "SHOULD" and "MAY" are used as in RFC 2119. Every requirement is numbered R1, R2, ... and is normative. Text outside numbered requirements is explanation. Items marked **OPEN-n** need an owner decision or a device measurement before the ADR is accepted; section 9 lists them. Hexadecimal values are given as in the SDK headers.

Terms.

- **Source Mac**: the Mac whose physical keyboard and pointing device produce input.
- **Target Mac**: the Mac that receives injected input. A Mac can be its own target ("native").
- **Desk**: the arrangement of every participating Mac's displays in one plane (Flowbar `DeskTopology` semantics: logical points, top-left origin, panels keep their native origin separately from their desk position).
- **Local coordinates**: Quartz global display coordinates of one Mac (points, origin at the top-left of the main display, y grows downward), as returned by `CGEventGetLocation` and `CGDisplayBounds`.
- **Desk coordinates**: positions in the desk plane.
- **Stream**: the input of one source Mac, routed to one destination at a time.
- **Engine**: the Shared Rust desk-input logic (policy).
- **Shim**: the macOS Objective-C/C code in `MusterMacShim` that performs OS calls (mechanism).
- **Adapter**: engine plus shim on one Mac.
- **Injected event**: an event the shim posted on behalf of the engine. **Hardware event**: an event whose source process ID field is 0. **Other synthetic event**: any other event (posted by another process, or by another part of Muster).

---

## 1. Scope and clean-room record

### 1.1 Scope

In scope: on macOS, capturing local keyboard, pointer and scroll input; deciding per event whether it is passed to local applications or suppressed; injecting input received from another Mac; warping, parking, hiding and showing the cursor; reading display geometry; reading Secure Event Input, console lock and Caps Lock state; reporting permissions; the safety mechanisms that restore local input when the engine stops; the portable event model and the macOS key tables; the test plan.

Out of scope (specified elsewhere): the PeerLink wire encoding in `muster-proto`, roster membership and the receiver-owned desk grant (owner decision 5, Appendix B), the arrangement UI, clipboard sharing, display brightness (item 6), and non-macOS adapters. Where this document needs one of those, it states the interface it expects.

### 1.2 Clean-room record

**R1.** The implementation MUST be written only from this specification and the allowed sources in R2. Nobody who writes or reviews the shim or the engine's input code may open the forbidden sources in R3, or reports derived from them, before the implementation is merged.

**R2.** Sources used to write this specification (all allowed):

| Source | License | Used for |
| --- | --- | --- |
| Flowbar `Sources/Flowbar/Universal/DeskInputBridge.swift` | MIT, Copyright (c) 2026 Sheng | What the app expects of an input adapter: `DeskInputDriving` (start, stop, arm with epoch, reset, focus with mode and generation, warp, inject), modes `native/sending/receiving/idle/pointing`, 0.2 s ping cadence, 5 s readiness deadline, 256 pending writes bound, 32 KiB frame bound, "local control restored" on helper exit |
| Flowbar `UniversalController.swift` | MIT | Escape reasons and their consequences (emergency shortcut pauses and forgets the desk; capture disabled by macOS or a stalled helper pauses and resumes; three interruptions within 60 s stop sharing), locked-cursor placement with `CGWarpMouseCursorPosition` only while the lock is the Mac's only suspension, suspensions that make a Mac unavailable (lock, sleep, screens asleep, session resigned, no displays), `focus(show:)` true whenever a stream is incoming, re-injection of suppressed events that route home, warp correction of native motion, Secure Input polling note, readiness before joining the desk, software probes labeled apart from physical capture |
| Flowbar `DeskStreams.swift`, `DeskTopology.swift` | MIT | Arbitration (exclusive destination, a Mac's own input takes it back, 1.5 s idle yield, held keys block takeover, which events may claim: `DeskInput.canClaim`), edge traversal without teleporting, native-motion edge rule, generation/sequence rules, validation bounds (|coordinate| ≤ 1,000,000, |delta| ≤ 100,000), held-key identity carried separately from event bytes, a source that keeps sending while another stream uses its own screens |
| Flowbar `DeskLock.swift`, `DeskPointerMotion.swift`, `DeskWire.swift`, `DeskAcceptanceReceiver.swift`, `System/ScreenLock.swift`, `System/Permissions.swift`, `Views/UniversalDeskView.swift` | MIT | Lock detection via the session dictionary, pointer-only motion from a locked source (hardware events identified by source PID 0), heartbeat and buffer bounds of the peer link, an acceptance window that records source PID and user-data marker, TCC "responsible process" caveat and once-per-identity prompts (Flowbar's documented emergency shortcut is not adopted; Muster keeps only ⌃⌥⇧X, owner decision 11, Appendix B) |
| Flowbar `Tests/FlowbarTests/UniversalControlTests.swift` | MIT | Expected behavior of streams, takeover, held keys, escape reasons, lock suspension |
| Muster `src/native/apple/MusterMacShim` (README, `LockedUse/Console.m`, `Display/Remote.m`), `muster-platform` (`build.rs`, `src/macos/input.rs`, `src/macos/lock.rs`, `src/macos/locked_use.rs` signatures) | Apache-2.0 | Shim conventions (OS calls only, Rust decides), session-dictionary sampling, how the shim is compiled into musterd, HID-state counters |
| Muster `MusterUI/RemoteWorkspaceView.swift`, `MusterCore/Input/RemoteKeys.swift`, `MusterUI/Keyboard/` | Apache-2.0 | Existing capture tap usage (session tap, head insert, re-enable on disable), warp-then-reassociate pattern, held-key release order (other keys before modifiers), release chord ⌃⌥⇧X, Force Quit passthrough, existing VK and HID tables |
| Muster records [archived ADR 0115](adr/archive/0115-target-scoped-local-input.md), [0164](adr/archive/0164-the-daemons-main-thread-serves-the-window-server.md), [0319](adr/archive/0319-macos-remote-hardware-keyboard.md), [0346](adr/archive/0346-desktop-control-includes-the-keyboard.md), [0349](adr/archive/0349-remote-key-forwarding-and-input-capture.md), [0363](adr/archive/0363-mac-remote-activation-click.md) and [0387](adr/archive/0387-windows-remote-host-input-method.md), now consolidated in ADRs 0006, 0018 and 0016; `docs/LOCKED_USE.md` | Apache-2.0 | Target-scoped local input counters, daemon main thread serves AppKit, physical-key forwarding with composition on the receiving side, one control permission, activation click, Locked Use cover semantics |
| Apple SDK headers (macOS SDK 27.2): `CoreGraphics/CGEvent.h`, `CGEventTypes.h`, `CGEventSource.h`, `CGRemoteOperation.h`, `CGDirectDisplay.h`, `CGDisplayConfiguration.h`, `CGSession.h`; `ColorSync/ColorSyncDevice.h`; `IOKit/IOKitLib.h`; `IOKit/hidsystem/IOHIDLib.h`, `IOHIDShared.h`, `IOLLEvent.h`, `ev_keymap.h`, `IOHIDParameter.h`; `IOKit/hid/IOHIDUsageTables.h`; `IOKit/pwr_mgt/IOPMLib.h`; `HIToolbox/Events.h`, `CarbonEventsCore.h`, `Keyboards.h`; `AppKit/NSEvent.h` (event type numbers) | Apple SDK | Every OS call, constant and field number in this document (each name re-checked against SDK 27.2 in the 2026-12-09 review) |
| Apple public developer documentation (NSEvent modifier flags, event taps, TCC privacy panes) and the USB HID Usage Tables | public | Meaning of the Function and NumericPad flags, HID usages |

Owner decisions: Appendix B of this document (2026-12-09), items 1–8 and round 2 items 9–12. Every "owner decision N" in this document refers to that list, not to `docs/architecture/decisions.md`.

**R3.** Forbidden sources (not opened while writing this document, and not to be opened by implementers): Flowbar `Sources/FlowbarInput/` and `LICENSES/`; any Deskflow, Synergy, Barrier or Input Leap source, documentation excerpt or derived report, whether local or on the web. The vendored Moonlight code referenced by ADR 0016 is also not used.

**R4.** Every requirement here derives from Flowbar's MIT Swift expectations, Muster's own Apache-2.0 code and ADRs, Apple's public APIs and documentation, the USB HID Usage Tables, or a design choice stated in this document. Where Flowbar's MIT logic is ported into Rust (topology traversal, stream arbitration, lock policy), the port MUST carry an MIT notice in `docs/third-party/flowbar-MIT.txt` (precedent: `docs/third-party/orca-MIT.txt`; owner decision 7, Appendix B). No Deskflow NOTICE or license text is shipped (item 1).

**R5.** The adapter MUST NOT interoperate with Flowbar's helper protocol (newline-delimited JSON on stdin/stdout, base64 serialized `CGEvent` bytes) or its TCP peer protocol (owner decision 2, Appendix B). Events cross processes and machines only as the typed portable model of section 3.

---

## 2. Responsibility split

### 2.1 Placement

**R6.** The adapter runs inside `musterd` (the executable in `Muster.app/Contents/MacOS`, ADR 0018), so that its permissions are the bundle's and the same as the daemon's existing Accessibility grant. It MUST NOT use the daemon's main thread, which serves the window server's event queue (ADR 0018); the shim creates its own threads (section 4.2).

**R7.** Code layout:

- `src/muster/crates/muster-desk/` (new, platform-independent, builds and tests on Linux CI): portable event model, macOS key and modifier tables, validation, rate limits, held-key tracking, mode state machine, edge crossing and arbitration (ported from Flowbar with MIT notice), escape-chord policy, Secure Input and lock policy, click counting, scroll gesture binding, interruption counting.
- `src/muster/crates/muster-platform/src/macos/desk_input.rs` (new): the only Rust file that declares the shim's `extern "C"` functions; a safe wrapper; the engine thread; conversion between shim records and `muster-desk` types.
- `src/native/apple/MusterMacShim/Sources/Input/DeskInput.m` and `DeskInput.h` (new): the shim. `muster-platform/build.rs` compiles it with the other shim objects into `libmuster_console.a` (same `clang -mmacosx-version-min=14.0 -fobjc-arc -O2` invocation) and links `ApplicationServices`, `IOKit`, `AppKit` and `Carbon` as needed.
- `src/native/apple/MusterMacShim/Tests/DeskInputTests.m` (new): shim tests that need no TCC (section 8.2).

### 2.2 What Rust owns (policy)

**R8.** The engine (Shared Rust) owns, and the shim MUST NOT implement, the following:

1. Mode state machine per Mac: Disarmed, Native, Sending, Pointing (sending to a locked target), Receiving, Idle (Flowbar `DeskInputMode` semantics), including which mode each Mac is told to be in, and the desk epoch, stream generation and sequence numbers.
2. Edge crossing: converting local positions to desk positions, traversing shared edges, sliding along blocked edges, skipping offline tiles, the native-motion edge rule (section 7.1), and the parking and re-entry points.
3. Arbitration and takeover: exclusive destinations, a Mac's own hardware input taking that Mac back, idle yield, held keys and buttons blocking takeover (Flowbar `DeskStreams`). Only a motion with a nonzero delta, a button down, a scroll event or a non-repeat key down may claim a Mac or start a stream; key ups, button ups, flags-changed events, key repeats and zero-delta motion never claim, and an event stamped with a stale generation never claims (Flowbar `DeskInput.canClaim`, `DeskSession.claims`).
4. Held-key and held-button tracking per stream and per target, and their release on every mode exit (section 5.5).
5. Escape-chord policy: which chords exist (passed to the shim as data), and what the desk does after one is pressed.
6. Key and modifier mapping tables between macOS virtual key codes / event flags and the portable code space (section 3.5), and the flags to put on each injected event.
7. Secure Event Input policy (section 7.11) and lock / Locked Use policy (section 5.4).
8. Rate limiting (section 3.7) and validation of every inbound event (section 3.6), and validation of every shim record (R11).
9. Click count computation on the target, scroll gesture binding, key-repeat policy, cursor visibility decisions, interruption counting.

### 2.3 What the shim owns (mechanism)

**R9.** The shim performs OS calls only: creating and running the event tap, the per-event pass-or-suppress decision from a mode snapshot set by Rust, recording events into a bounded queue, posting events, warping, associating, hiding and showing the cursor, reading displays, Secure Input, console and Caps Lock state, permissions, and the tap health check.

**R10.** The shim additionally implements exactly these safety mechanisms, because they must work while Rust is stalled, and no others: (a) matching of the Rust-configured emergency chords while suppressing, (b) the heartbeat watchdog and the tap-thread liveness check (R81), (c) the queue-overflow escape, (d) local restore on tap disable, (e) pass-through of keys and buttons that were physically down when suppression began, and suppression of repeats of keys whose down was suppressed when suppression ends (F7b), (f) bookkeeping of keys and buttons it injected down, and their release, (g) a last-moment console-lock and inhibit check before posting. Each is specified completely in sections 4 and 5; the shim MUST NOT extend them with policy (for example it never decides where the cursor goes, which Mac is targeted, or whether a key is forwarded).

**R11.** Neither side trusts the other's numbers blindly: Rust validates every shim record (ranges, enum values, sequence gaps) before use, and the shim validates every argument (finite numbers, enum ranges, held-set membership) and returns an error code instead of posting.

---

## 3. Portable event model (owned by Rust)

### 3.1 Coordinates and time

**R12.** Positions on the wire and in policy are desk coordinates in logical points (`f64`), top-left origin. Positions at the shim boundary are local coordinates of the Mac making the call. Conversion uses the panel mapping `desk = frame.origin + (local - panel.local.origin)` and its inverse (Flowbar `DeskPanel.localPoint`). Pixel density never enters the model.

**R13.** Each event carries `t_source`, the source Mac's monotonic capture time in nanoseconds (`clock_gettime_nsec_np(CLOCK_UPTIME_RAW)` taken by the shim at callback entry). Only differences between events of the same stream are meaningful; `t_source` is never compared with another Mac's clock and is never written into an injected event. The raw `CGEventGetTimestamp` value is carried in the shim record for diagnostics only (its unit is not relied upon; see section 7.10).

### 3.2 Types

**R14.** `muster-desk` defines these types (names are normative for the crate; field order is not):

```rust
pub struct DeskPoint { pub x: f64, pub y: f64 }        // desk coordinates, points
pub struct LocalPoint { pub x: f64, pub y: f64 }       // one Mac's Quartz global coordinates, points
pub struct Delta { pub dx: f64, pub dy: f64 }          // points; +x right, +y down
pub struct SourceTime(pub u64);                        // ns, CLOCK_UPTIME_RAW of the source Mac

pub enum Button { Left, Right, Middle, Extra(u8) }     // CG button numbers 0, 1, 2, 3..=31

pub enum ScrollPhase { None, MayBegin, Began, Changed, Ended, Cancelled }
pub enum MomentumPhase { None, Begin, Continue, End }

pub struct KeyCode { pub page: u16, pub usage: u16 }   // section 3.3
pub struct Modifiers(u16);                             // bit set, section 3.4
pub struct Locks { pub caps: bool }
pub enum LayoutClass { Ansi, Iso, Jis, Unknown }
pub struct KeyboardType { pub raw: u8, pub class: LayoutClass }

/// What the source engine sends for one stream event.
pub struct DeskEvent {
    pub epoch: Epoch,          // desk activation (UUID)
    pub generation: u64,       // stream generation (Flowbar DeskSession.generation)
    pub sequence: u64,         // strictly increasing per stream
    pub t_source: SourceTime,
    pub body: DeskBody,
}
pub enum DeskBody {
    Motion  { at: DeskPoint, delta: Delta },
    Button  { button: Button, down: bool, at: DeskPoint },
    Scroll  { at: DeskPoint, continuous: bool,
              lines: Delta,          // fixed-point line deltas (axis 1 = dy, axis 2 = dx)
              pixels: Delta,         // point deltas; zero when !continuous
              phase: ScrollPhase, momentum: MomentumPhase },
    Key     { code: KeyCode, down: bool, repeat: bool, mods: Modifiers, locks: Locks, kbd: KeyboardType },
    Lock    { locks: Locks },        // Caps Lock state change (section 7.13)
    Held,                            // keepalive while anything is held on the target (section 7.5)
    ReleaseAll,                      // end of this stream's input on the target
}
```

The stream's source device identity is never a payload field: it comes from the authenticated PeerLink connection (Flowbar `DeskSession`: "Authenticated connections provide `source`; it is never trusted from an input payload").

**R15.** Modifier keys travel as `Key` events (their codes are in the modifier range of section 3.3) with `mods` equal to the modifier state after the transition. There is no separate flags-changed event on the wire.

**R16.** Click counts, drag-versus-move type, event flags, and timestamps of injected events are not carried; the target engine computes them (sections 3.5, 7.3).

### 3.3 Key code space

**R17.** `KeyCode` uses these pages:

- `0x0007` USB HID Keyboard/Keypad page; `usage` is the HID usage ID (for example `0x0004` = Keyboard a and A, `0x00E0`..`0x00E7` = left/right Control, Shift, Alt, GUI).
- `0x000C` USB HID Consumer page, reserved for media keys; not emitted by the macOS adapter in this version (section 7.8).
- `0xFF01` Muster-defined page for keys with no HID usage. Defined usages: `0x0001` = Fn / Globe. No other usage is defined; adding one requires an ADR.

**R18.** Modifier keys are: `0x07:0xE0`..`0x07:0xE7` and `0xFF01:0x0001` (Fn). Caps Lock (`0x07:0x39`) is not a held modifier in this model; it is a lock (R21, R137).

### 3.4 Modifier state

**R19.** `Modifiers` has one bit per physical side: LeftControl, LeftShift, LeftAlt (Option), LeftGui (Command), RightControl, RightShift, RightAlt, RightGui, Fn. Derived predicates `shift()`, `control()`, `option()`, `command()` are true if either side is held.

**R20.** Mapping between `Modifiers` and macOS `CGEventFlags` (values from `IOLLEvent.h` / `CGEventTypes.h`):

| Modifier | Device-independent flag | Device-dependent bit |
| --- | --- | --- |
| LeftControl | `kCGEventFlagMaskControl` 0x00040000 | `NX_DEVICELCTLKEYMASK` 0x00000001 |
| RightControl | `kCGEventFlagMaskControl` | `NX_DEVICERCTLKEYMASK` 0x00002000 |
| LeftShift | `kCGEventFlagMaskShift` 0x00020000 | `NX_DEVICELSHIFTKEYMASK` 0x00000002 |
| RightShift | `kCGEventFlagMaskShift` | `NX_DEVICERSHIFTKEYMASK` 0x00000004 |
| LeftAlt | `kCGEventFlagMaskAlternate` 0x00080000 | `NX_DEVICELALTKEYMASK` 0x00000020 |
| RightAlt | `kCGEventFlagMaskAlternate` | `NX_DEVICERALTKEYMASK` 0x00000040 |
| LeftGui | `kCGEventFlagMaskCommand` 0x00100000 | `NX_DEVICELCMDKEYMASK` 0x00000008 |
| RightGui | `kCGEventFlagMaskCommand` | `NX_DEVICERCMDKEYMASK` 0x00000010 |
| Fn | `kCGEventFlagMaskSecondaryFn` 0x00800000 | none |
| (Caps Lock state) | `kCGEventFlagMaskAlphaShift` 0x00010000 | none |

**R21.** Decoding a captured flags-changed event (shim record with `cg_type == kCGEventFlagsChanged` and the changed key's virtual code): for a modifier with a device-dependent bit, the transition is "down" if that bit is set in the event flags and "up" if it is clear. If the event carries no device-dependent bits at all (some synthetic or third-party sources), the engine toggles relative to its own held set. Fn uses `kCGEventFlagMaskSecondaryFn` set/clear. Caps Lock (`kVK_CapsLock`) produces a `Lock` event with `caps = (flags & kCGEventFlagMaskAlphaShift) != 0`.

**R22.** Flags on every injected event are computed by the target engine, never copied from the source: the union of (a) the device-independent and device-dependent bits of every modifier currently held in the target's injected-held set, (b) `kCGEventFlagMaskAlphaShift` if the target's Caps Lock state is on, (c) the key-intrinsic bits of R23 for key events. `kCGEventFlagMaskNonCoalesced` and `kCGEventFlagMaskHelp` are never set.

**R23.** Key-intrinsic flags, from Apple's public NSEvent modifier-flag documentation (Function flag: F-keys and the navigation keys Help, Forward Delete, Home, End, Page Up, Page Down and the arrows; NumericPad flag: keypad keys and the arrows): the table in Appendix A marks each key `Fn` (add `kCGEventFlagMaskSecondaryFn`) and/or `NumPad` (add `kCGEventFlagMaskNumericPad`). On the source, the engine SHOULD compare captured intrinsic bits with the table and count mismatches per key in diagnostics, so the table is checked by real keyboards.

### 3.5 Mapping tables (Rust)

**R24.** `muster-desk::keymap::macos` holds the table of Appendix A: every one of the 120 named `kVK_*` constants in the macOS SDK 27.2 `HIToolbox/Events.h` (`kVK_ANSI_*`, the layout-independent `kVK_*` keys, `kVK_ISO_Section`, `kVK_JIS_*`), with its virtual key code, its `KeyCode`, and its intrinsic flags. Table contents source: names and codes from `Events.h`; usages from the USB HID Usage Tables as named in `IOKit/hid/IOHIDUsageTables.h`.

**R25.** Coverage rules:

1. The forward table (macOS virtual key → `KeyCode`) is total over the 120 named constants and injective.
2. The reverse table (`KeyCode` → macOS virtual key) is the inverse of the forward table plus these inbound-only aliases: `0x07:0x32` (Non-US # and ~) → `kVK_ANSI_Backslash`; `0x07:0x75` (Help) → `kVK_Help`; `0x07:0x9E` (Return) → `kVK_Return`; `0x07:0x82` (Locking Caps Lock) → `kVK_CapsLock`. Aliases are never produced by the forward table.
3. Virtual key codes without a named constant (for example 0x34, 0x42, 0x44, 0x46, 0x4D, 0x6C, 0x70, values ≥ 0x7F) are unmapped. On capture, an unmapped key is suppressed while sending (never leaked to the local app; ADR 0016 likewise swallows keys the Remote viewer cannot forward), not forwarded, and counted per code in diagnostics.
4. Inbound `KeyCode`s not in the reverse table are rejected (section 3.6).
5. Adding or changing a row requires updating the round-trip tests (section 8.1) and Appendix A in the same change.

**R26.** Mac-to-Mac round trip MUST be the identity: for every named virtual key `v`, `reverse(forward(v)) == v`. Because both ends are Macs, this, plus carrying the source keyboard type (R27), makes the physical key the target sees equal to the one pressed, independently of whether the ISO rows of the table match the HID document's physical description (**OPEN-1**).

**R27.** Key events carry the source event's keyboard type (`kCGKeyboardEventKeyboardType`, field 10) as `KeyboardType.raw` (validated ≤ 255) and its class from `KBGetLayoutType` (`'ANSI'`, `'ISO '`, `'JIS '`, otherwise Unknown). The target sets field 10 of every injected key event to `raw`, so that the target's keyboard layout interprets the virtual key for the same physical keyboard type (this is what makes ISO and JIS keys type the same character as on the source).

### 3.6 Validation of every inbound event (target engine)

**R28.** Before any shim call, the target engine MUST check, and drop the event (counting the reason) if any check fails:

1. The PeerLink connection is authenticated, the source device is in the desk, and this Mac's receiver-owned desk grant for that device includes keyboard and mouse (owner decision 5, Appendix B). Clipboard grant is irrelevant here.
2. `epoch` equals the active epoch; `generation` equals the stream's current generation; `sequence` is greater than the last accepted sequence of the stream (Flowbar `DeskSession.route`). `Held` and `ReleaseAll` take their `sequence` from the same per-stream counter as every other event, so a `ReleaseAll` that arrives first (it travels on the control path, R32) makes every event sent before it and still in flight fail this check: a key or button down cannot re-press after its release. A release (key up, button up, scroll end, `ReleaseAll`) that fails only this check is still applied if what it releases is held, and does not move the last accepted sequence backwards (R31).
3. Every `f64` is finite; |x|, |y| ≤ 1,000,000; |dx|, |dy| ≤ 100,000 (Flowbar `DeskInput.valid`, `DeskRect.valid`).
4. The target-local point computed from `at` lies inside one of this Mac's current display rectangles (Flowbar: `local.panels.contains(point)`); otherwise the event is dropped (motion) or clamped into the panel the stream is on (button and scroll), whichever keeps the press/release pairing intact.
5. `Button`: `Extra(n)` has 3 ≤ n ≤ 31; a down for a button already held, and an up for a button not held, are dropped.
6. `Scroll`: |lines| ≤ 100 per axis; |pixels| ≤ 10,000 per axis; phase and momentum are valid enum values; `Changed`/`Ended`/`Cancelled` require an open gesture and momentum `Continue`/`End` require open momentum on this target for this stream, otherwise the event is dropped.
7. `Key`: `code` is in the reverse table; `repeat == true` only for a key currently held by this stream on this target; a non-repeat down for a held key and an up for a key not held are dropped; `kbd.raw ≤ 255`; `mods` is compared with the engine's own computed state after the transition and, if different, the engine's own state wins and the mismatch is counted.
8. Held-set bounds: at most 64 keys and 32 buttons held per stream; further downs are dropped (ups always processed).
9. `t_source` does not decrease within the stream (a decrease is clamped to the previous value and counted).
10. Policy gates (section 5.4): console unlocked and on console, displays awake and the Mac not going to sleep, no Locked Use transaction, keyboard events not refused by policy.
11. The encoded message is at most 512 bytes.

**R29.** Validation MUST NOT panic on any input (property test in section 8.1) and MUST NOT allocate unboundedly.

### 3.7 Rate limits

**R30.** Source side: consecutive `Motion` events are coalesced into at most one event per 4 ms per stream (deltas summed, latest `at` kept); `Scroll` events in phase `Changed` or momentum `Continue` are coalesced to at most one per 8 ms (deltas summed); key, button, lock and phase-boundary scroll events are never coalesced.

**R31.** Target side token buckets per stream: motion 500/s (burst 100); scroll 250/s (burst 50); key downs including repeats plus button downs 100/s (burst 50); lock changes 10/s (burst 5). Over-limit motion and scroll are dropped and counted. Over-limit downs are dropped and counted. **Releases (key up, button up, scroll end, `ReleaseAll`) are never rate limited or dropped while the corresponding key, button or gesture is held.**

**R32.** Outbound per-peer input buffering is bounded: at most 256 pending events or 256 KiB (Flowbar bounds: 256 pending helper writes, 262,144 queued peer bytes). When the bound would be exceeded the engine first coalesces motion; if a discrete event still cannot be queued, the stream is reset: the target is told `ReleaseAll` (sent on the control path, which is not subject to this bound but holds at most one pending `ReleaseAll` per stream and target, so it is bounded too), the cursor returns home, and the reason "peer cannot keep up" is reported. Inbound buffering on the target (between PeerLink delivery and the engine thread, per stream) is bounded the same way, at 256 events: when it is full, queued motion and `Changed` scroll are merged or dropped first; a release always fits (it replaces a queued motion); if a down still cannot be queued, the target resets the stream with `release_all` and counts it. Suppressed events routed home for re-injection (R107) are re-injected from the drained batch, never queued beyond it; if the stream resets they are dropped and the source calls `release_all` for what it had re-injected.

---

## 4. Shim C ABI

### 4.1 Conventions

**R33.** All exported symbols are prefixed `muster_input_`, use C linkage and only fixed-width integer, `double`, `bool` and pointer-to-struct types. Core Foundation or Objective-C objects never cross the ABI. No heap-allocated string crosses the ABI; strings are fixed `char` arrays inside structs, NUL-terminated.

**R34.** `uint32_t muster_input_abi_version(void)` returns `1`. Rust MUST check it once at startup and refuse to run the adapter on a mismatch. Each struct passed across the ABI has a `_Static_assert` on its size in the shim and a matching `const` assertion in Rust (`repr(C)` mirror types, no generated bindings needed).

**R35.** Every function returns `mi_status` (`int32_t`): `MI_OK = 0`; `MI_NOOP = 1` (accepted, nothing to do, for example an up for a key not injected); `MI_E_ARG = -1`; `MI_E_STATE = -2` (wrong lifecycle state); `MI_E_TAP = -3` (`CGEventTapCreate` returned NULL); `MI_E_DENIED = -4` (preflight refused); `MI_E_LOCKED = -5` (console locked or not on console, nothing posted); `MI_E_INHIBITED = -6` (Rust inhibit set, nothing posted); `MI_E_LATCHED = -7` (local-restore latch set, ack required); `MI_E_STALE = -8` (generation or restore id older than current); `MI_E_CG = -9` (a CoreGraphics call failed; the `CGError` is returned through an out parameter where one exists); `MI_E_FULL = -10` (held set or table capacity reached); `MI_E_THREAD = -11`; `MI_E_INTERNAL = -12` (includes a caught Objective-C exception). Out parameters are written only when the result is `MI_OK` or `MI_NOOP`.

**R36.** Ownership: the handle is allocated by `muster_input_create` and freed only by `muster_input_destroy`. Buffers passed in by Rust are caller-owned, written synchronously and never retained. `notify_ctx` is caller-owned and must stay valid until `muster_input_destroy` returns; the shim never frees it. After `muster_input_destroy` returns, no shim thread exists and no callback can run.

**R37.** Threading contract: all functions taking a handle, except `muster_input_heartbeat`, `muster_input_drain`, `muster_input_wait` and `muster_input_status`, are called from one thread at a time (the Rust engine thread; the Rust wrapper makes the handle `!Sync`). `heartbeat`, `drain`, `wait` and `status` may be called concurrently with the others. Handle-less query functions (permissions, displays, secure input, console, keyboard layout class, idle seconds, cursor location, double-click interval) are callable from any thread; the shim serializes internally where an API is documented as not thread safe (`KBGetLayoutType`).

**R38.** Every exported function wraps its body in `@autoreleasepool` and an `@try/@catch` that returns `MI_E_INTERNAL`; no Objective-C exception and no C++ exception crosses into Rust.

### 4.2 Lifecycle and threads

```c
typedef void (*mi_notify_fn)(void *ctx);

typedef struct {
  uint16_t keycode;          /* macOS virtual key code */
  uint16_t reserved[3];
  uint64_t required_flags;   /* subset of Shift|Control|Alternate|Command (device-independent) */
} mi_chord;                  /* 16 bytes */

typedef struct {
  uint32_t abi_version;            /* = 1 */
  uint32_t queue_capacity;         /* records, power of two, 256..4096; default 1024 */
  uint32_t heartbeat_timeout_ms;   /* default 1000; 500..5000 */
  uint32_t watchdog_period_ms;     /* default 100; 20..500 and <= heartbeat_timeout_ms / 4 */
  uint64_t marker;                 /* nonzero; high 32 bits 0x4D555354 ('MUST') */
  int32_t  inject_state_id;        /* CGEventSourceStateID for injection, default 1 (HIDSystemState) */
  uint32_t chord_count;            /* 1..4; default configuration 1 (R89) */
  mi_chord chords[4];
  mi_notify_fn notify;             /* may be NULL */
  void    *notify_ctx;
} mi_config;

mi_status muster_input_create(const mi_config *cfg, mi_handle **out);
mi_status muster_input_destroy(mi_handle *h);
```

**R39.** `muster_input_create` validates `cfg`, allocates the ring buffer and all bookkeeping at once (no later growth), creates the injection event source (R60), opens the IOHIDSystem parameter connection used for Caps Lock (R76), creates the watchdog dispatch queue and timer (not yet active), caches `getpid()`, and returns a handle in state Created. It does not create the tap and does not touch the cursor.

**R40.** Threads owned by the shim:

- **T1, tap thread** (created by `tap_start`): a `pthread` at `QOS_CLASS_USER_INTERACTIVE` that creates the tap, adds its run-loop source to its own `CFRunLoop`, registers the display reconfiguration callback, and runs the run loop. T1 is the only producer of the ring.
- **T2, watchdog queue**: a private serial dispatch queue at `QOS_CLASS_USER_INTERACTIVE` with a timer source (period `watchdog_period_ms`) and a `DISPATCH_SOURCE_TYPE_DATA_OR` source through which T1 requests a local restore without blocking or allocating.

**R41.** `muster_input_destroy`, from any state: performs a full local restore (R84), stops and invalidates the tap, stops T1's run loop and joins T1, cancels T2's sources and drains T2 synchronously, releases the event source and the IOHIDSystem connection, and frees the handle. It returns within 2 s; if T1 does not exit in time it returns `MI_E_THREAD` after the restore (the process is then expected to exit).

### 4.3 Capture tap

```c
typedef enum { MI_TAP_SESSION = 1, MI_TAP_ANNOTATED_SESSION = 2 } mi_tap_location;
typedef enum { MI_TAP_FILTER = 0, MI_TAP_LISTEN_ONLY = 1 } mi_tap_option;

mi_status muster_input_tap_start(mi_handle *h, mi_tap_location loc, mi_tap_option opt,
                                 uint64_t requested_mask, uint64_t *effective_mask);
mi_status muster_input_tap_stop(mi_handle *h);
```

**R42.** `tap_start` creates T1, which calls `CGEventTapCreate(location, kCGHeadInsertEventTap, option, mask, callback, h)`. `MI_TAP_SESSION` maps to `kCGSessionEventTap` and is the default; `MI_TAP_ANNOTATED_SESSION` to `kCGAnnotatedSessionEventTap` (diagnostics only). `kCGHIDEventTap` is rejected with `MI_E_ARG`: the SDK documents that only root may tap there, and `musterd` is not root. `tap_start` blocks until T1 reports success or failure (at most 2 s).

**R43.** Allowed mask bits (anything else is `MI_E_ARG`): 1, 2, 3, 4, 5, 6, 7 (left/right buttons, moved, left/right dragged), 10, 11, 12 (key down, key up, flags changed), 22 (scroll wheel), 25, 26, 27 (other button down/up/dragged), 23, 24 (tablet pointer/proximity), the gesture types 18, 29, 30, 31, 32, 33, 34 (AppKit `NSEventType` rotate, gesture, magnify, swipe, smart magnify, quick look (force click), pressure), and 40 (`NSEventTypeMouseCancelled`, `API_AVAILABLE(macos(26.0))`; Rust requests it only when running on macOS 26 or later). Types 19 and 20 (`NSEventTypeBeginGesture`/`EndGesture`) are not used: SDK 27.2 marks them deprecated and states they are no longer delivered. With `MI_TAP_LISTEN_ONLY` only bit 5 (mouse moved) is allowed: the pointer of a locked source crosses as plain motion only (Flowbar routes only type 5 from a pointer-only source, and `DeskPointerMotion` observes only mouse-moved); key and button bits are refused so a listen tap can never observe typing or clicks.

**R44.** After creation, the shim reads the tap's actual event mask with `CGGetEventTapList` (the entry whose `tappingProcess == getpid()` and whose `tapPoint` and `options` match this tap; if several match, the one with the highest `eventTapID`) and returns it in `effective_mask`. The SDK documents that key bits are cleared silently when the process may not monitor keys; Rust derives capabilities from this measured mask, not from preflight answers alone (section 6).

**R45.** `tap_stop` disables and invalidates the tap, stops T1 and performs the capture part of a local restore (mode Pass, cursor shown if hidden by the shim, mouse associated if dissociated by the shim). Injection remains usable without a tap (a Receiving-only Mac still injects).

### 4.4 Per-event decision (fast path)

```c
typedef enum { MI_MODE_PASS = 0, MI_MODE_SUPPRESS = 1 } mi_mode;
mi_status muster_input_set_mode(mi_handle *h, mi_mode mode, uint64_t generation);
mi_status muster_input_ack_restore(mi_handle *h, uint64_t restore_id);
```

**R46.** The tap callback never waits for Rust. It decides each event synchronously from shim-local state: the published mode and its generation (one 64-bit atomic word: mode in the low bit, generation above), the restore latch, the chord table, and T1-owned bitmaps. Rust changes the mode asynchronously with `set_mode`. A `set_mode` whose generation is lower than the current one returns `MI_E_STALE`. `set_mode(SUPPRESS)` while the restore latch is set returns `MI_E_LATCHED`.

**R47.** Budget: the callback MUST NOT take locks, allocate, log, send Objective-C messages, or make system calls other than `CGEvent` field accessors, `clock_gettime_nsec_np`, atomic operations, `dispatch_source_merge_data` (restore paths only), `dispatch_semaphore_signal` and the `notify` callback (empty-to-non-empty transitions only, R51, R55), and `CGEventTapEnable`/`CGEventTapIsEnabled` (tap-disabled events only). Target p99 ≤ 50 µs per event, measured and reported in status (R82).

**R48.** Origin classification of each event, in this order: (a) **Ours**: `kCGEventSourceUserData` (field 42) equals the marker. Field 41 (`kCGEventSourceUnixProcessID`) is expected to equal the cached PID; an event with our marker and another PID (including 0) is still Ours and is counted as `marker_pid_mismatch`, because classifying our own injected event as Hardware would feed it back into routing and make a receiving Mac "take itself back" (D24 measures field 41 on posted events). The low 32 bits of the marker are random per `create`; (b) **Hardware**: field 41 equals 0 (Flowbar `DeskPointerMotion` identifies hardware events this way); (c) **Other synthetic**: anything else, including events posted by other Muster components (Remote host input in `Display/Remote.m`, Locked Use keys in `LockedUse/Console.m`) and by other applications.

**R49.** Decision table, evaluated in order for each callback (first matching row wins):

| # | Condition | Action | Return |
| --- | --- | --- | --- |
| F1 | type is `kCGEventTapDisabledByTimeout` (0xFFFFFFFE) or `kCGEventTapDisabledByUserInput` (0xFFFFFFFF) | R86 recovery | event unchanged |
| F2 | origin Ours | count | pass |
| F3 | origin Other synthetic | count per type; not recorded | pass |
| F4 | origin Hardware | update T1 physical-held bitmaps (key codes 0..127 from key down/up; modifier sides from flags-changed device bits; buttons 0..31) | continue |
| F5 | a pending mode generation differs from the one T1 last applied | T1 applies it now: entering Suppress snapshots the physical-held bitmaps into the *pre-held* bitmaps and clears *post-held*; entering Pass snapshots the physically held keys that are not pre-held (their downs were suppressed) into the *post-held* key bitmap and clears pre-held | continue |
| F6 | mode Suppress, key down, not autorepeat, keycode and `flags & (Shift|Control|Alternate|Command)` exactly equal a configured chord | flip mode to Pass, set latch, mark the key as "chord key", request restore through T2 (R84), record notice `CHORD(index)` | suppress |
| F7 | key repeat or key up of a key marked "chord key" | clear the mark on up | suppress |
| F7b | mode Pass, key repeat or key up (not flags-changed) of a *post-held* key | repeat: count; up: clear it from post-held, record with disposition `SUPPRESSED` | suppress |
| F8 | mode Pass | record (R52) | pass |
| F9 | mode Suppress, event is a key up, a flags-changed release, or a button up of a pre-held key/modifier/button | clear it from pre-held; record with disposition `PASSED_PREHELD` | pass |
| F10 | mode Suppress, key repeat of a pre-held key | count | suppress |
| F11 | mode Suppress, gesture (18, 29, 30, 31, 32, 33, 34), mouse-cancelled (40) or tablet (23, 24) type | count | suppress |
| F12 | mode Suppress, any other recorded type | record; if recording fails because the ring is full: flip mode to Pass, set latch, request restore, record notice `OVERFLOW` in the sticky set (R54) | suppress, or pass on overflow |

**R50.** Each record carries the mode generation under which it was decided and its disposition (`PASSED`, `SUPPRESSED`, `PASSED_PREHELD`), so Rust knows exactly which events already acted locally (section 7.1, R106–R107).

### 4.5 Queue to Rust

```c
typedef struct {
  uint64_t seq;             /* +1 per record; a gap means records were lost */
  uint64_t t_capture_ns;    /* CLOCK_UPTIME_RAW at callback entry */
  uint64_t t_cg;            /* CGEventGetTimestamp, diagnostics only */
  uint64_t flags;           /* CGEventGetFlags */
  uint64_t mode_gen;        /* mode generation applied to this event */
  double   x, y;            /* CGEventGetLocation, local coordinates */
  double   dx, dy;          /* kCGMouseEventDeltaX/Y (fields 4, 5) as double */
  double   udx, udy;        /* kCGEventUnacceleratedPointerMovementX/Y (170, 171), 0 if absent */
  double   line_dy, line_dx;/* kCGScrollWheelEventFixedPtDeltaAxis1/2 (93, 94) */
  double   px_dy, px_dx;    /* kCGScrollWheelEventPointDeltaAxis1/2 (96, 97) */
  uint32_t kind;            /* MI_REC_EVENT or MI_REC_NOTICE */
  uint32_t cg_type;         /* raw CGEventType */
  uint32_t keyboard_type;   /* field 10 */
  uint32_t notice_arg;
  int32_t  wheel_dy, wheel_dx; /* kCGScrollWheelEventDeltaAxis1/2 (11, 12) */
  uint32_t lost_motion;     /* motion records dropped (R53) since the previous record */
  uint16_t keycode;         /* field 9 */
  uint16_t notice;          /* MI_NOTICE_* */
  uint8_t  button;          /* field 3, clamped to 0..31 */
  uint8_t  origin;          /* MI_ORIGIN_HARDWARE (others are never recorded) */
  uint8_t  autorepeat;      /* field 8 */
  uint8_t  click_state;     /* field 1, saturated to 255, informational */
  uint8_t  continuous;      /* field 88 */
  uint8_t  scroll_phase;    /* field 99, raw (1, 2, 4, 8, 128 or 0) */
  uint8_t  momentum_phase;  /* field 123, raw 0..3 */
  uint8_t  disposition;     /* PASSED / SUPPRESSED / PASSED_PREHELD */
} mi_event;                 /* _Static_assert(sizeof(mi_event) == 160) */

mi_status muster_input_drain(mi_handle *h, mi_event *buf, uint32_t cap, uint32_t *count);
mi_status muster_input_wait(mi_handle *h, uint32_t timeout_ms);  /* MI_OK if records are ready, MI_NOOP on timeout */
```

**R51.** The queue is a single-producer (T1), single-consumer (Rust engine thread) ring of `queue_capacity` records allocated at create. `drain` copies up to `cap` records in order and never blocks. `wait` blocks up to `timeout_ms` on an internal `dispatch_semaphore` that T1 signals (non-blocking) when the ring goes from empty to non-empty.

**R52.** Recording copies only the fields listed above, read with `CGEventGet*ValueField`, `CGEventGetLocation` and `CGEventGetFlags`. The shim does no key mapping and no coordinate conversion.

**R53.** Motion never starves discrete events: when fewer than 64 slots are free, T1 does not record pointer-motion events (types 5, 6, 7, 27); it adds their deltas (fields 4/5 and 170/171) to a T1-local accumulator and counts them. Before T1 records any later event (a discrete event, or a motion event once 64 slots are free again), it first records one motion record carrying the accumulated deltas, the latest location and, in `lost_motion`, the number of events merged, then clears the accumulator; discrete events may use the reserve for this. Order relative to buttons and keys is therefore preserved. Only when the ring is completely full does F12's overflow path apply. In mode Pass a full ring drops the record and counts it (nothing was suppressed, so nothing is lost locally).

**R54.** Notices: T2 never writes the ring. Notices raised outside T1 (and every notice in case the ring is full) are kept in a sticky atomic bitmask with per-notice counters and arguments; `drain` emits them as `MI_REC_NOTICE` records before any queued event records. Notice codes: `TAP_DISABLED_TIMEOUT`, `TAP_DISABLED_USER`, `TAP_REENABLE_FAILED`, `TAP_THREAD_EXITED`, `CHORD` (arg = chord index), `WATCHDOG_EXPIRED`, `OVERFLOW`, `DISPLAYS_CHANGED`, `RESTORED` (arg = restore id). (An earlier draft's `ASSOCIATION_INEFFECTIVE` notice is removed; the check is engine policy, R70.)

**R55.** `notify` (if non-NULL) is called on T1 at most once per empty→non-empty transition, and on T2 when a sticky notice is first raised. Contract for the Rust implementation: it MUST NOT block, allocate, take a lock, panic, or call any shim function; it MUST return in under 10 µs. Recommended implementations: `std::thread::Thread::unpark` of the engine thread, or a one-byte `write` to a non-blocking pipe (ignoring `EAGAIN`). If `notify` is NULL, Rust uses `wait`.

### 4.6 Injection

```c
mi_status muster_input_post_motion(mi_handle *h, double x, double y, double dx, double dy,
                                   int32_t drag_button /* -1 none, 0..31 */, uint8_t click_state, uint64_t flags);
mi_status muster_input_post_button(mi_handle *h, uint8_t button, bool down, double x, double y,
                                   uint8_t click_state, uint64_t flags);
mi_status muster_input_post_scroll(mi_handle *h, double x, double y, bool continuous,
                                   double line_dy, double line_dx, double px_dy, double px_dx,
                                   uint8_t phase, uint8_t momentum, uint64_t flags);
mi_status muster_input_post_key(mi_handle *h, uint16_t keycode, bool down, bool autorepeat,
                                uint64_t flags, uint8_t keyboard_type);
mi_status muster_input_release_all(mi_handle *h, double x, double y, uint32_t *released);
mi_status muster_input_set_inhibit(mi_handle *h, bool inhibit);
mi_status muster_input_injected_state(mi_handle *h, uint8_t keys_bitmap[16], uint32_t *buttons);
typedef enum { MI_REPAIR_KEY = 0, MI_REPAIR_BUTTON = 1 } mi_repair_kind;
mi_status muster_input_post_repair_up(mi_handle *h, mi_repair_kind kind, uint16_t code,
                                      double x, double y, uint64_t flags);
```

**R56.** All posts go to `CGEventPost(kCGHIDEventTap, event)`, so injected input passes every session-level consumer exactly like hardware input (system shortcuts, input methods). All posts, and the bookkeeping of R58 to R62, run under one internal injection mutex, because the local restore on T2 (R84) also releases injected input; the tap callback never takes it. Each posted event has `kCGEventSourceUserData` set to the marker (also set on the source with `CGEventSourceSetUserData`, so every event created from it carries it).

**R57.** `post_motion` creates `kCGEventMouseMoved`, or, when `drag_button` ≥ 0, `kCGEventLeftMouseDragged` (0), `kCGEventRightMouseDragged` (1) or `kCGEventOtherMouseDragged` with `kCGMouseEventButtonNumber` set (2..31), at (x, y) with `CGEventCreateMouseEvent`; sets fields 4 and 5 to (dx, dy); sets `kCGMouseEventClickState` to `click_state` for drags; sets flags. The engine chooses `drag_button` as the lowest-numbered button held on this target (left before right before others).

**R58.** `post_button` creates left (1/2), right (3/4) or other (25/26 with button number) down/up at (x, y), sets `kCGMouseEventClickState` and flags, and updates the injected-held button mask. A down for a button already in the mask returns `MI_NOOP` without posting; an up for a button not in the mask returns `MI_NOOP`.

**R59.** `post_scroll` creates the event with `CGEventCreateScrollWheelEvent2(source, continuous ? kCGScrollEventUnitPixel : kCGScrollEventUnitLine, 2, round(primary_dy), round(primary_dx), 0)` where primary is pixels when continuous and lines otherwise; then sets field 88 (continuous), fields 93/94 (fixed-point line deltas, with `CGEventSetDoubleValueField`), fields 96/97 (point deltas), field 99 (scroll phase, raw value), field 123 (momentum phase), the location (`CGEventSetLocation`) and flags. The shim tracks whether a scroll gesture or momentum it posted is open (last phase Began/Changed without Ended/Cancelled; momentum Begin/Continue without End) for R62.

**R60.** The injection event source is created once with `CGEventSourceCreate(inject_state_id)` (default `kCGEventSourceStateHIDSystemState`, **OPEN-2**), with `CGEventSourceSetLocalEventsFilterDuringSuppressionState(source, kCGEventFilterMaskPermitAllEvents, state)` for both `kCGEventSuppressionStateSuppressionInterval` and `kCGEventSuppressionStateRemoteMouseDrag`, and `CGEventSourceSetLocalEventsSuppressionInterval(source, 0)`, so that the target's own mouse and keyboard are never suppressed by injected events and can always take the Mac back.

**R61.** `post_key` creates the event with `CGEventCreateKeyboardEvent(source, keycode, down)` (for modifier keys this yields a flags-changed event, per the SDK), sets flags (R22), `kCGKeyboardEventAutorepeat` (field 8) and `kCGKeyboardEventKeyboardType` (field 10), and updates the injected-held key bitmap (128 bits; keycodes ≥ 128 are `MI_E_ARG`). An autorepeat for a key not in the bitmap returns `MI_NOOP` without posting; an up for a key not in the bitmap returns `MI_NOOP`.

**R62.** `release_all` posts, in this order: key ups for every non-modifier key in the injected-held bitmap; key ups for every held modifier; button ups for every held button at (x, y) (or at the current cursor location when x or y is NaN); a scroll event with phase Cancelled and zero deltas if a posted gesture is open, and one with momentum End if posted momentum is open. Flags on these events reflect the shrinking held set, ending at 0 (plus Caps Lock state). It clears the bookkeeping and returns the number of events posted. Ordering follows Muster's existing release order in `RemoteWorkspaceView` (other keys first, then modifiers).

**R63.** Last-moment gate in the shim, for every post except ups of held keys and buttons and the release events of R62: if inhibit is set, return `MI_E_INHIBITED`; if the console sample (R74) says not on console, login not done, or screen locked, return `MI_E_LOCKED`; if the restore latch is set, return `MI_E_LATCHED`. The console sample is refreshed for every key down, button down and scroll; motion uses a sample at most 50 ms old. Ups of held keys and buttons are allowed even when the console is locked (a release cannot type anything and prevents a stuck modifier after unlock), but not while inhibit is set (R64 guarantees nothing is held then).

**R64.** `set_inhibit(true)` first performs `release_all` at the current cursor location, then sets the flag, then returns; from then on every post and every warp returns `MI_E_INHIBITED`. `set_inhibit(false)` clears it. Rust uses it for Locked Use (R94).

**R65.** `injected_state` returns the injected-held bitmaps for diagnostics and for R122's stuck-key check. `post_repair_up` posts exactly one key up (`code` < 128) or one button up (`code` ≤ 31, at (x, y), or at the current cursor location when x or y is NaN) whether or not the shim's bitmaps hold it, and never changes the bitmaps; it is the only way to post an up for something the shim does not record as injected, and it is used only by R122 and R144. It passes the gate of R63 as a release does (allowed on a locked console; refused while inhibit is set).

### 4.7 Cursor

```c
mi_status muster_input_warp(mi_handle *h, double x, double y, bool reassociate, int32_t *cg_error);
mi_status muster_input_associate(mi_handle *h, bool connected, int32_t *cg_error);
mi_status muster_input_cursor_hide(mi_handle *h, int32_t *cg_error);
mi_status muster_input_cursor_show(mi_handle *h, int32_t *cg_error);
mi_status muster_input_cursor_location(double *x, double *y);
```

**R66.** `warp` calls `CGWarpMouseCursorPosition` (no event is generated, per the SDK). With `reassociate == true` it then calls `CGAssociateMouseAndMouseCursorPosition(true)`, which ends the short period after a warp in which local mouse movement is ignored (Muster's `RemoteWorkspaceView` uses the same pair; this is observed behavior, not documented, and D2 confirms it). `warp` is refused with `MI_E_INHIBITED` while inhibit is set, and with `MI_E_LOCKED` when the console sample (R74, at most 50 ms old, as for motion in R63) says not on console or login not done (a session that is not on the console must never move the console user's cursor); it is allowed on a locked console that is on console (cursor placement is the only input a locked Mac accepts, owner decision 5, Appendix B).

**R67.** `associate(false)` calls `CGAssociateMouseAndMouseCursorPosition(false)` and records "dissociated by shim"; `associate(true)` restores it and clears the record. Local restore always re-associates if the shim dissociated. `associate(false)` is refused with `MI_E_STATE` unless the published mode is Suppress, and with `MI_E_LATCHED` while the restore latch is set, so that the shim never leaves the local mouse disconnected while local keys and buttons already pass, and a stale engine decision cannot re-capture the mouse after a restore.

**R68.** `cursor_hide` calls `CGDisplayHideCursor(kCGNullDirectDisplay)` only if the shim has not already hidden it; `cursor_show` calls `CGDisplayShowCursor` only if the shim hid it. The shim therefore changes the system hide count by at most one and never drives it below the value it found. `cursor_hide` is refused like `associate(false)` (mode not Suppress: `MI_E_STATE`; latched: `MI_E_LATCHED`).

**R69.** Hiding from a background process: the SDK gives no non-deprecated way to verify that the cursor is hidden, and a hide request from a process that is not frontmost may have no visible effect (**OPEN-3**, measured by D15). Required handling: (1) the shim reports the `CGError` and Rust records `CursorVisibility::HideRequested` (never "Hidden"); (2) the engine's design MUST be correct with a visible cursor: while sending, the cursor is parked at the exit point (R114, R115), so a visible cursor sits where the pointer left the screen; (3) the engine MAY show a non-activating, click-through badge next to the parked cursor naming the Mac being controlled, built like Muster's notice panel (the precedent of [archived ADR 0087](adr/archive/0087-idle-compaction-on-a-locked-or-busy-mac.md) and [archived ADR 0128](adr/archive/0128-the-panel-helper-keeps-its-own-identity.md)); (4) the private window-server connection property that lets background processes hide the cursor is not used (private API; ADR 0016 rejected private `CGS` calls for the same reason).

**R70.** Association check (engine policy; the shim has no part in it): while this Mac is sending with the mouse dissociated and parked, the engine compares the location (`x`, `y`) of each drained hardware motion record, including merged records of R53, with the park point it chose; if three consecutive locations are more than 2 points away, it concludes once per activation that dissociation is ineffective and uses the re-warp fallback (R115). The check is suspended while another stream is on this Mac (R145). (An earlier draft did this on T1 with a `set_park_point` call; it was moved to Rust because its thresholds are policy and it need not work while the engine is stalled.)

**R71.** `cursor_location` returns the location of `CGEventCreate(NULL)` (as `muster-platform/src/macos/input.rs` does), releasing the event.

### 4.8 Displays

```c
typedef struct {
  uint32_t id;               /* CGDirectDisplayID, session-local */
  char     uuid[37];         /* CFUUIDCreateString(CGDisplayCreateUUIDFromDisplayID(id)) */
  uint8_t  is_main, is_builtin, is_mirror_secondary;
  double   x, y, width, height;  /* CGDisplayBounds, points */
} mi_display;
mi_status muster_input_displays(mi_display *buf, uint32_t cap, uint32_t *count);
```

**R72.** `displays` lists `CGGetActiveDisplayList` (at most 32), marking a display whose `CGDisplayMirrorsDisplay` is not `kCGNullDirectDisplay` as a mirror secondary. Rust builds panels only from non-mirror displays with a UUID, with panel id `<device id>:<display UUID>` (Flowbar convention: "Device UUID plus the stable CoreGraphics display UUID (never display ID)"), and validates geometry with Flowbar's rules (1 to 16 panels per Mac, no overlap, finite bounded rectangles). A Mac with no usable display (for example a closed laptop lid without an external display) is unavailable to the desk, not in error, until a display returns (Flowbar suspension `.displays`).

**R73.** T1 registers `CGDisplayRegisterReconfigurationCallback` and raises `DISPLAYS_CHANGED` when a callback arrives without `kCGDisplayBeginConfigurationFlag`. The callback may run on any thread (the SDK does not say which; in practice the main thread, which `musterd` keeps serving, ADR 0018); it only raises the sticky notice. Because delivery is not documented, Rust also re-reads the display list at least once per second while the desk is active (Flowbar polled every second) and on every `DISPLAYS_CHANGED`. A change in this Mac's usable display set pauses the desk preserving intent (Flowbar: "Displays changed — rearranging the desk"), which releases every stream that touches this Mac and returns a sending cursor home (R96) before any park point or panel computed from the old geometry is used again.

### 4.9 System state

```c
typedef struct { bool on_console, login_done, screen_locked, uid_matches; } mi_console;
mi_status muster_input_console(mi_console *out);
mi_status muster_input_secure_input(bool *enabled);
mi_status muster_input_caps_lock(mi_handle *h, bool *on);
mi_status muster_input_set_caps_lock(mi_handle *h, bool on);
mi_status muster_input_double_click_interval_ms(uint32_t *ms);
mi_status muster_input_keyboard_layout_class(uint32_t keyboard_type, uint32_t *ostype);
mi_status muster_input_key_state(mi_handle *h, uint16_t keycode, bool *down, bool *physically_down);
mi_status muster_input_button_state(mi_handle *h, uint8_t button, bool *down, bool *physically_down);
mi_status muster_input_idle_seconds(double *seconds);
```

**R74.** `console` reads `CGSessionCopyCurrentDictionary`: `kCGSessionOnConsoleKey`, `kCGSessionLoginDoneKey` (public constants in `CGSession.h`), the user ID key compared with `getuid()`, and the screen-lock key `CGSSessionScreenIsLocked` (not in the public header; already relied on by Muster `Console.m`, `muster-platform/src/macos/lock.rs` and Flowbar `ScreenLock`; absent means unlocked). The public key macros expand to the strings `kCGSSessionOnConsoleKey`, `kCGSessionLoginDoneKey` and `kCGSSessionUserIDKey` (`CGSession.h`); the shim uses the macros, not literals. It shares one internal helper with `muster_console_sample` so the two never disagree. Fail closed: if `CGSessionCopyCurrentDictionary` returns NULL or a key has the wrong type, the sample reports not on console and locked (as `muster-platform::macos::lock::session_state` returning `None` is treated as locked), so nothing is posted and no warp happens.

**R75.** `secure_input` returns `IsSecureEventInputEnabled()` (declared in HIToolbox `CarbonEventsCore.h`).

**R76.** `caps_lock` / `set_caps_lock` use `IOHIDGetModifierLockState` / `IOHIDSetModifierLockState` (not deprecated in SDK 27.2) with selector `kIOHIDCapsLockState` (`IOHIDParameter.h`) on a connection opened at create with `IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching(kIOHIDSystemClass))` and `IOServiceOpen(service, mach_task_self(), kIOHIDParamConnectType, &connect)` (`kIOHIDSystemClass` and `kIOHIDParamConnectType` from `IOHIDShared.h`; the deprecated `kIOMasterPortDefault` is not used). `set_caps_lock` is subject to R63's gate. If opening the connection or setting the state fails, the shim returns `MI_E_CG` and Rust marks Caps Lock sync unsupported on that Mac (**OPEN-4**).

**R77.** `double_click_interval_ms` returns `+[NSEvent doubleClickInterval]` × 1000, or 500 if the value is not finite or outside 100..5000 ms. It is called from the engine thread, never on the fast path; Rust caches it for 5 s (**OPEN-5** if a main-thread requirement shows up in testing).

**R78.** `keyboard_layout_class` returns `KBGetLayoutType(keyboard_type)` under an internal mutex (the header marks it not thread safe). Rust caches the answer per keyboard type.

### 4.10 Permissions

```c
typedef enum { MI_ACCESS_GRANTED = 0, MI_ACCESS_DENIED = 1, MI_ACCESS_UNKNOWN = 2 } mi_access;
typedef struct {
  mi_access accessibility;     /* AXIsProcessTrustedWithOptions, prompt = false */
  mi_access input_monitoring;  /* IOHIDCheckAccess(kIOHIDRequestTypeListenEvent) */
  mi_access hid_post;          /* IOHIDCheckAccess(kIOHIDRequestTypePostEvent), diagnostics */
  mi_access listen_event;      /* CGPreflightListenEventAccess */
  mi_access post_event;        /* CGPreflightPostEventAccess */
} mi_permissions;
typedef enum { MI_REQ_ACCESSIBILITY = 0, MI_REQ_INPUT_MONITORING = 1,
               MI_REQ_LISTEN_EVENT = 2, MI_REQ_POST_EVENT = 3 } mi_request;
mi_status muster_input_permissions(mi_permissions *out);
mi_status muster_input_request(mi_request which, mi_permissions *after);
```

**R79.** `permissions` never prompts. `request` calls exactly one of `AXIsProcessTrustedWithOptions` with the prompt option, `IOHIDRequestAccess(kIOHIDRequestTypeListenEvent)`, `CGRequestListenEventAccess`, `CGRequestPostEventAccess`, then re-reads all values (the request functions return the decision they have, which is "no" while the user has not answered; Flowbar `Permissions` notes the same).

### 4.11 Heartbeat, status, recovery

```c
mi_status muster_input_heartbeat(mi_handle *h);
typedef struct {
  bool tap_enabled; uint64_t effective_mask;
  uint32_t queue_depth, queue_capacity;
  uint64_t recorded, dropped_pass, lost_motion, suppressed, passed_preheld, other_synthetic, ours_seen;
  uint64_t marker_pid_mismatch, postheld_suppressed, t1_stall_restores;
  uint64_t tap_disabled_timeout, tap_disabled_user, tap_reenabled, watchdog_trips, overflow_escapes, chord_hits;
  uint64_t last_heartbeat_age_ms, t1_tick;   /* t1_tick advances every 200 ms while T1's run loop is alive */
  uint32_t callback_p50_us, callback_p99_us, callback_max_us;
  bool latched; uint64_t restore_id; bool hidden_by_shim, dissociated_by_shim, inhibit;
} mi_status_report;
mi_status muster_input_status(mi_handle *h, mi_status_report *out);
```

**R80.** `heartbeat` stores the current `CLOCK_UPTIME_RAW` time in an atomic. It is the only liveness signal the watchdog uses (R83).

**R81.** T1 runs a 200 ms run-loop timer that advances `t1_tick`. While a tap exists, T2 checks `t1_tick` on every watchdog period; if it has not advanced for 1 s (T1 exited, or its run loop is blocked), T2 performs a local restore (R84) if there is something to restore and raises `TAP_THREAD_EXITED`, because a dissociated or hidden cursor would otherwise stay captured although macOS has stopped calling the tap. Rust also treats `t1_tick` not advancing for 1 s as `TAP_THREAD_EXITED` (reverse liveness) and handles it as an adapter failure (R143).

**R82.** `status` returns a snapshot read with atomic loads (fields may be from slightly different instants; no lock is taken). Callback latency percentiles cover the last 4096 callbacks, measured on T1 from callback entry to return with `CLOCK_UPTIME_RAW` and kept in a fixed histogram. The engine reads status at least once per second while the desk is active and exposes it in Muster diagnostics; it never logs key codes or characters (counters only), so diagnostics cannot act as a key logger.

---

## 5. Safety requirements

### 5.1 Watchdog

**R83.** Period derivation: Flowbar's `DeskInputBridge` pinged its helper every 0.2 s, and its helper reported "heartbeat expired" when pings stopped. The engine MUST call `heartbeat` at least every 200 ms (the same cadence) from the loop that drains the queue, after draining, so a heartbeat proves the drain loop is alive. The shim watchdog (T2) checks every `watchdog_period_ms` (100 ms) and expires when the last heartbeat is older than `heartbeat_timeout_ms` = 1000 ms, that is five consecutive missed heartbeats. Worst-case time from the engine stalling to local input restored: 1.1 s.

**R84.** Local restore (performed on T2; T1 requests it through the data source and has already flipped the mode itself): (1) mode Pass (atomic, takes effect for the next event); (2) set the restore latch with a new `restore_id`; (3) if dissociated by the shim, `CGAssociateMouseAndMouseCursorPosition(true)`; (4) if hidden by the shim, `CGDisplayShowCursor`; (5) `release_all` at the current cursor location, taking the injection lock with `pthread_mutex_trylock` retried every 10 ms for up to 200 ms (if the lock cannot be taken, steps 1–4 still happen and the failure is counted); (6) raise `RESTORED(restore_id)` plus the triggering notice. The watchdog performs a restore only when there is something to restore (mode Suppress, cursor hidden or dissociated by the shim, or anything injected held); otherwise an expired heartbeat raises `WATCHDOG_EXPIRED` once and does nothing else.

**R85.** The latch prevents a stale engine decision from re-capturing input after a restore: while latched, `set_mode(SUPPRESS)`, `associate(false)`, `cursor_hide` and every post other than releases return `MI_E_LATCHED` (`warp`, `associate(true)` and `cursor_show` stay allowed so the engine can return the cursor home). Rust clears it with `ack_restore(restore_id)` only after it has processed the notice, released the stream's keys on the target, and decided the new mode.

### 5.2 Tap disabled by macOS

**R86.** On `kCGEventTapDisabledByTimeout` or `kCGEventTapDisabledByUserInput`, T1 immediately calls `CGEventTapEnable(tap, true)` and checks `CGEventTapIsEnabled`. If the mode was Suppress, T1 flips it to Pass and requests a restore (events reached local apps while the tap was off, so the stream's state is no longer trustworthy). It raises `TAP_DISABLED_TIMEOUT` or `TAP_DISABLED_USER`, and `TAP_REENABLE_FAILED` if the tap stays disabled. T2 also checks `CGEventTapIsEnabled` once per second and treats a disabled tap the same way (a tap can be disabled without the callback seeing the event).

**R87.** Engine policy for tap-disabled and watchdog notices (Flowbar `interrupted`): release the stream's keys on its target, return the cursor home, pause the desk preserving intent, and resume automatically when every Mac is ready; three interruptions within 60 s stop sharing until the owner starts it again (Flowbar `interruptionLimit = 3`, `interruptionWindow = 60`). On `TAP_REENABLE_FAILED` the engine stops the tap, retries `tap_start` after 3 s at most three times per minute, and otherwise reports the failure in the menu bar panel.

### 5.3 Emergency chord

**R88.** The shim matches the configured chords on T1 (F6) whenever the applied mode is Suppress, including while the engine is stalled; the match flips the mode to Pass on T1 before the callback returns, so the very next event already reaches local apps. In mode Pass a chord is an ordinary key: everything already reaches local apps, and matching there would swallow Muster Remote viewer's own release chord ⌃⌥⇧X (ADR 0016, R146) and stop the desk each time that viewer is released. The chord key's down, repeats and up are suppressed and never forwarded. The modifiers pressed for the chord are not suppressed retroactively; if they were forwarded, the engine releases them on the target (R97).

**R89.** Default chord, passed by Rust in `mi_config` with `chord_count = 1`: Control+Option+Shift+X (`kVK_ANSI_X`, Muster's existing release chord, ADR 0016). It is the only default release chord (owner decision 11; OPEN-6 resolved). ⌃⌥⌘Esc is not a release chord: it is not configured, and while sending it is an ordinary key combination that is forwarded like any other. Matching is exact on Shift, Control, Option and Command and ignores Caps Lock, Fn and NumericPad. The menu bar panel shows the chord whenever this Mac is sending.

**R90.** Engine policy after `CHORD` (Flowbar: "Emergency shortcut pressed" pauses the desk and forgets it; brightness dimmed by the desk is restored): release every stream's held input on every target this Mac's streams touch, return the cursor home, stop sharing on the desk without automatic resume, restore desk-wide dimming, and tell the user. Then `ack_restore`.

### 5.4 Locked and Locked-Use-covered consoles

**R91.** Keys, buttons, scroll and posted motion are never injected into a Mac whose console is locked, not on console, or whose login is not done. The engine refuses them by policy (it reads `muster-platform::macos::lock::session_state()` and the lock notifications), and the shim refuses them again at post time (R63). A Mac that is going to sleep, whose displays are asleep, whose session has resigned the console, or that has no usable display is not a destination at all (Flowbar suspensions `.sleep`, `.screens`, `.session`, `.displays`): nothing is injected and no cursor is placed there, even if its screen is not yet locked, so input never acts on screens nobody can see.

**R92.** A locked target accepts pointer entry only: the engine places the cursor with `warp(reassociate=false)` at the routed point and posts nothing (Flowbar `receiveLockedCursor`; owner decision 5, Appendix B). Placement happens only while the lock is that Mac's only reason to be unavailable (Flowbar `localPointerOnly`: suspensions exactly `[.lock]`), only for a target that has announced it accepts placement, and only for points inside its current displays. Keys typed while the stream is on a locked target are suppressed at the source and dropped (counted), never delivered to the source's own apps.

**R93.** A locked source may still move a pointer across the desk: the engine starts a listen-only tap with bit 5 only (R43) and forwards plain motion only (Flowbar `DeskPointerMotion`: "No key, button, modifiers or archived input event crosses this channel"; it routes only type 5 from a pointer-only source), and only while the lock is this Mac's only suspension (not asleep, displays awake, session on console).

**R94.** Locked Use: a Locked Use transaction temporarily unlocks the console under a privacy cover, so "unlocked" from the session dictionary is not sufficient. Before the Locked Use path requests any console action it MUST call the desk input engine's `inhibit` and wait for its acknowledgement; the engine calls `set_inhibit(true)` (which releases anything injected) and treats the Mac as locked for every purpose, including refusing warps and, as a source, staying pointer-only although the console reads unlocked. If the acknowledgement does not arrive within 2 s (for example the engine thread is stalled), Locked Use fails closed: it does not unlock and reports why. Inhibit is cleared only after Locked Use reports the console relocked and the cover released. If the adapter is not running, the inhibit is recorded and applied when it starts.

**R95.** Injected input MUST be seen as a person at the Mac: it must advance the `kCGEventSourceStateHIDSystemState` event counters that `muster-platform/src/macos/input.rs` reads, so ADR 0006's target-scoped local-input guards and Locked Use's "any local input" rule treat a desk user as a person at the Mac. This is intended and MUST NOT be worked around (for example by posting at session level to hide the input from those counters). Whether it holds depends on the injection source state (OPEN-2) and is measured by D25; if the chosen state does not advance those counters, OPEN-2 is decided for `kCGEventSourceStateHIDSystemState`, or the engine reports each injected event to those guards directly as local input. On the source, hardware input suppressed while sending still advances the source's own counters, so ADR 0006 guards on the source stay conservative while it sends; that is accepted.

**R147.** Injected input is user activity on the target: while a stream is typing or pointing on a Mac, that Mac MUST NOT start its screen saver, sleep its displays or auto-lock for inactivity, since the person using it is at another Mac's keyboard. D25 checks that `CGEventSourceSecondsSinceLastEventType(kCGEventSourceStateHIDSystemState, kCGAnyInputEventType)` on the target resets with injected input; if it does not (for example with a private source state, OPEN-2), the target engine calls `IOPMAssertionDeclareUserActivity(…, kIOPMUserActiveLocal, …)` (`IOKit/pwr_mgt/IOPMLib.h`) at most once per second while it injects. `muster_input_idle_seconds` returns the minimum of `CGEventSourceSecondsSinceLastEventType` for `kCGEventSourceStateHIDSystemState` and `kCGEventSourceStateCombinedSessionState` with `kCGAnyInputEventType` (Flowbar `ScreenLock.idleSeconds`: a Mac's own input, even while it sends it elsewhere, and input posted to it both count); any desk policy that asks whether a person is at a Mac (for example whether a lock was asked for by a person, Flowbar `DeskLockPolicy`) uses it together with the time of the last injected event.

### 5.5 Release on every mode exit

**R96.** The engine MUST send `ReleaseAll` (target side: `release_all`) for a stream on its previous target whenever any of these happens: the stream's position moves to another device; the stream returns to its source Mac; the target Mac's own hardware input takes it back (Flowbar `claims`); the stream's generation changes; the desk is paused, stopped or re-armed with a new epoch; the source or target locks, sleeps, its screens sleep, its session resigns, or Locked Use starts; a chord, watchdog, tap-disabled or overflow notice arrives; Secure Input turns on at the source (R133); the PeerLink connection to either side drops; validation or rate limiting produces a stream reset (R32); the keepalive expires (R120); the adapter stops.

**R97.** The source engine tracks, per stream and target, every key and button it forwarded down and not yet up. When it sends `ReleaseAll` it clears that set. The target engine independently tracks what it injected per stream, and on `ReleaseAll`, stream loss or any local exit trigger calls `release_all`. The shim's bitmaps (R61–R62) are a third layer that does not depend on either engine.

**R98.** Releases are best effort and idempotent: a release for something not held is a no-op at every layer.

**R144.** Termination and crash recovery. Every orderly exit of `musterd` (SIGTERM from launchd or `launchctl kickstart -k` for `restart_required`, the daemon's own restart, an update) MUST call `muster_input_destroy` before the process exits, so injected keys and buttons are released and the cursor is associated and shown (Flowbar: closing the helper's input "restores cursor association and releases synthetic keys before exiting"). A crash or SIGKILL cannot do that, and with `kCGEventSourceStateHIDSystemState` an injected modifier or button can stay down in the system's state table after the process is gone (a stuck Command or Shift turns all later typing into shortcuts). Therefore the target engine keeps, in a file in the daemon's state directory, the set of modifiers (the eight sides and Fn) and buttons it has injected down and not released, rewriting it (no fsync) only when that set changes; on the next adapter start, before arming, it calls `post_repair_up` for every entry that `muster_input_key_state` or `muster_input_button_state` (R122) still reports down and not physically down, then empties the file (a key the person was already holding before `tap_start` may get one extra up; that is harmless). Non-modifier keys are not recorded: injected key downs do not repeat (R119), so a lost letter up has no lasting effect beyond one character. D22 verifies with `kill -9` while a modifier is held from another Mac.

### 5.6 Bounded memory

**R99.** Shim: ring of `queue_capacity` × 160 bytes (default 160 KiB), fixed bitmaps (keys 128 bits, buttons 32 bits, physical-held, pre-held and post-held copies), at most 4 chords, at most 32 displays per query; no allocation after `create` except in `displays` (stack buffer of 32 IDs) and Core Foundation objects released before return. T1 never allocates.

**R100.** Engine: per stream at most 64 held keys and 32 held buttons; per target one open scroll gesture per stream; diagnostics rings capped (32 crossings, 16 lock events, as in Flowbar); outbound buffers per R32. Unknown-key and drop counters are fixed-size maps keyed by bounded codes.

### 5.7 Residual risk

**R101.** If the whole `musterd` process is frozen (for example `SIGSTOP` or a debugger), neither the engine nor T2 runs. macOS then disables the tap by timeout, so keyboard and button events reach local apps again, but a mouse the shim dissociated stays dissociated until the process continues or exits. This risk is accepted for this version and measured by D16; a separate watchdog process is not built.

### 5.8 Readiness and adapter failure

**R143.** Readiness (Flowbar `DeskInputDriving.ready`/`onReady`, 5 s deadline) and failure (`onFailure`, "Local control restored"). A Mac joins an active desk only after its adapter is ready: ABI version checked (R34), handle created, permissions read, and, if this Mac may send, `tap_start` returned with its measured capabilities (R103–R104). The engine reports those capabilities to the desk within 5 s of starting the adapter; until then the Mac is shown as "preparing input" and is neither armed nor a destination, and if 5 s pass without readiness the menu bar panel reports that input could not start and points to the permission panes (Flowbar: "Input helper did not become ready. Check macOS permissions."). After readiness, an adapter failure (a shim call returning `MI_E_INTERNAL` or `MI_E_THREAD`, `TAP_THREAD_EXITED`, `TAP_REENABLE_FAILED` after the retries of R87, a ring `seq` gap the engine cannot reconcile) makes the engine call `destroy` (local restore), mark this Mac unavailable to the desk (the desk pauses preserving intent, R96), and report the reason with "local control restored". The adapter is restarted only by the R87 retry rule or an explicit owner action, never in a tight loop.

---

## 6. Permissions

**R102.** (Placement of grants.) All grants are held by `musterd`, which runs from `Muster.app/Contents/MacOS` and is therefore attributed to the Muster bundle in the privacy panes (the same identity whose Screen Recording grant the daemon already uses). Preflight answers are only valid when asked by `musterd` itself, never by the GUI app or a terminal (Flowbar `Permissions`: the TCC answer is the calling process's responsible process).

**R103.** Which grant each capability needs, reported to the engine as typed values and confirmed by measurement:

| Capability | Needs | How Rust confirms |
| --- | --- | --- |
| Suppressing (filter) tap with keyboard events | Accessibility (`AXIsProcessTrustedWithOptions`); on current macOS also Listen Event / Input Monitoring for key events (**OPEN-7**) | `tap_start(FILTER)` returns `MI_OK` and `effective_mask` still contains bits 10, 11, 12 |
| Pointer capture | none documented for mouse events | `effective_mask` contains bits 5, 6, 7 |
| Listen-only pointer tap (locked source) | none documented for mouse events | `tap_start(LISTEN_ONLY)` succeeds |
| Injection | Post Event (`CGPreflightPostEventAccess`) | preflight `true` and D3 succeeds |

**R104.** Rust types:

```rust
pub enum Access { Granted, Denied, NotDetermined }
pub struct InputPermissions {
    pub accessibility: Access, pub input_monitoring: Access, pub listen_event: Access,
    pub post_event: Access, pub hid_post: Access,
}
pub struct InputCapabilities {
    pub capture_keyboard: bool, pub capture_pointer: bool, pub suppress: bool,
    pub inject: bool, pub restart_required: bool,
}
```

`restart_required` is true when preflight reports a grant but tap creation fails or key bits are cleared; the menu bar panel then offers to restart the daemon (Muster restarts `musterd` with `launchctl kickstart -k`), because grants are cached per process (the same behavior Muster recorded for Screen Recording).

**R105.** Prompts are never shown automatically. The Settings UI in Muster.app asks `musterd` to call `request` for the missing grant on an explicit owner action; because macOS shows a prompt at most once per code identity (Flowbar `Permissions`), the UI also offers to open the pane (`x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility` and `?Privacy_ListenEvent`). Permission state is re-read when Muster.app becomes active and every 5 s while the Settings view is open. A Mac without the injection grant is shown as unable to receive; without keyboard capture it can share its pointer only, and the panel says so.

---

## 7. Tricky behaviours

### 7.1 Edges, crossing order and off-screen relative deltas

**R106.** Events that the shim passed locally (disposition `PASSED`) while the engine's routing says the stream is already on another Mac (the transition window between the crossing decision and `set_mode(SUPPRESS)` taking effect): motion is forwarded (it is harmless twice); keys, buttons and scroll are NOT forwarded because they already acted locally; they are counted as transition leaks.

**R107.** Events that the shim suppressed but that the engine routes to the source's own Mac (the window after deciding to return home and before `set_mode(PASS)` takes effect, and any suppressed event the routing sends home) are re-injected locally through the normal injection path in their original order (Flowbar's test: a non-native event that routes home is delivered to the source by injection).

**R108.** Native motion (stream on its own Mac, disposition `PASSED`): the engine follows the absolute local position, because macOS has already applied pointer acceleration, and adds the outward raw delta when the position is at a display edge (port of Flowbar `DeskSession.route`: if x ≥ maxX − 1 and dx > 0 add max(1, dx); if x ≤ minX and dx < 0 add min(−1, dx); likewise for y). This is how a cursor clamped by macOS at the edge of the last local display can cross to an adjacent desk panel. When the routed point stays on this Mac but differs from the event's local location by more than 0.01 point (the desk places this Mac's own displays differently from macOS's arrangement, so macOS moved the cursor where the desk does not), the engine corrects it with `warp(point, reassociate=true)` so the local mouse stays live (Flowbar sends a `warp` to the source in exactly this case). A blocked outer edge MUST NOT cause repeated corrective warps (Flowbar keeps the native position when the panel does not change).

**R109.** Sending motion (stream on another Mac): the source's absolute position is constant (parked) and ignored; the engine moves the stream by the event deltas (fields 4/5, already accelerated by the source's settings). Deltas from `lost_motion` accumulation are added. Traversal uses Flowbar's `DeskTopology.moved` semantics: real shared edge segments only, no crossing at a corner, no jump over a gap, slide along blocked edges, contiguous offline tiles skipped on the same scan line.

**R110.** Off-screen relative deltas on the target never produce an injected point outside the target's displays: the engine clamps to the panel (R28 item 4), while `delta` is still set on the injected motion (fields 4/5) so applications that read relative motion keep working.

**R111.** No crossing while a mouse button is held in the stream: the edge is solid until every button is up (prevents dropping a dragged item at the parked cursor and keeps drags on one Mac; Flowbar also declined cross-machine dragging). Held keys do not block crossing; they are released on the old target (R96).

**R112.** Leaving the source (Native → Sending), in this order: `set_mode(SUPPRESS, gen)`; `associate(false)`; `warp(park, reassociate=false)`; start the engine's association check (R70); `cursor_hide` (skipped while another stream is on this Mac, R145); then forward. The first injected event on the target is a motion to the entry point (R116).

**R113.** Returning to the source (Sending → Native), in this order: compute the local entry point from the topology; stop the association check; `warp(entry, reassociate=false)`; `associate(true)`; `cursor_show`; `set_mode(PASS, gen)`. Releases on the remote target are sent before this sequence starts.

**R114.** Hot corners and the Dock: the park point is the exit point moved 2 points inward, perpendicular to the crossed edge, and at least 16 points from any corner of that display, so that a parked (possibly visible) cursor does not sit on a hot corner or an edge that reveals the Dock or menu bar.

**R115.** Parking fallback: while sending, the cursor stays at the park point (R114). If the association check (R70) finds dissociation ineffective, the engine re-warps the cursor to the park point after each drained batch of motion records, at most every 8 ms, using `warp(reassociate=false)`. The fallback is suspended while another stream is on this Mac (R145).

**R145.** Sending while receiving. A Mac can send its own input to another Mac while a third Mac's stream is on its screens (Flowbar test `sourceCanContinueWhileItsHomeIsUsedByAnotherStream`; Flowbar's `focus(show:)` is true whenever a stream is incoming, whatever this Mac's own mode). In that state: the tap stays in Suppress for this Mac's own hardware input, which keeps driving its own stream by deltas (R109); the mouse stays dissociated; the cursor belongs to the incoming stream, so the engine calls `cursor_show`, suspends the association check (R70) and the parking fallback (R115), and lets the incoming stream's injected motion position the cursor. Whether a posted mouse event moves a dissociated cursor is OPEN-11 (D21); if it does not, the target engine follows each injected motion with `warp(point, reassociate=false)`. When the incoming stream leaves, the engine warps the cursor back to the park point, hides it, and resumes the association check. This Mac's own stream cannot enter its own screens while the incoming stream reserves them (Flowbar arbitration, R8 item 3; a stream the desk layer seated reserves them the same way, R150 item 3).

### 7.2 No mouse-moved after warp

**R116.** `CGWarpMouseCursorPosition` generates no event, so applications do not update hover and cursor rectangles, and our own tap never sees a motion for a warp. Therefore: (1) on entering an unlocked target the engine posts a motion event at the entry point instead of warping; (2) the engine never waits for an echo of a warp, its own position state is authoritative; (3) after any warp that should leave the local mouse live, the shim is called with `reassociate=true` (or `associate(true)` follows), ending the post-warp ignore period; (4) warps are used only for parking, for returning home, for correcting native motion when the desk arrangement of this Mac's own displays differs from macOS's (R108, with `reassociate=true`), for following injected motion over a dissociated cursor (R145), and for cursor placement on a locked target.

**R117.** Our own injected events reach our own tap marked Ours and are passed without being recorded (F2), so injected motion can never be mistaken for local motion or feed back into routing.

### 7.3 Double-click timing

**R118.** The target engine computes `click_state` for every injected button down from: the previous down of the same button in the same stream on the same target; the interval between the two events' `t_source` values (jitter-free, measured on the source) compared with the target's double-click interval (R77); and the distance between the two target-local points compared with a 5-point radius (Muster's choice; macOS publishes no distance). Within both limits the count increments (up to 255), otherwise it is 1. The count resets when another button goes down, the stream changes target, or a `ReleaseAll` happens. The matching up, and drags while that button is held, carry the same count. The source's own `click_state` field is informational only.

### 7.4 Key repeat

**R119.** Repeat is source-driven. The source forwards its autorepeat key downs (field 8 = 1) as `Key { down: true, repeat: true }`; the target injects them with field 8 = 1 and never synthesizes repeats itself (synthetic key downs are not repeated by the system). Rationale: repeat rate and delay are the source user's settings; a target-generated repeat would keep running when a key up is lost. Repeats for a key not held by the stream on the target are dropped (R28 item 7), and repeats count against the down rate limit (R31). Press-and-hold accent menus on the target therefore see repeat events exactly as from a local keyboard.

### 7.5 Stuck keys

**R120.** Keepalive: while any key or button is held by a stream on a target, the source engine sends `Held` at least every 250 ms. If the target engine receives nothing for that stream for 1 s while something is held, it calls `release_all` for the stream and counts a keepalive expiry. This covers lost key ups and silent links independent of transport heartbeats.

**R121.** Pre-held keys: keys and buttons that were physically down on the source when suppression began are released locally (F9) and their repeats are suppressed (F10); they are never forwarded. Their ups are recorded (`PASSED_PREHELD`) so the engine's own held tracking for arbitration (Flowbar `DeskStreams.held`) stays correct. The reverse case: keys still physically down when suppression ends (their downs were suppressed and possibly forwarded, then released on the target, R96) become *post-held* (F5); their autorepeats are suppressed so that a letter held while returning home, or while a chord or watchdog restores local input, does not type into the source's apps, and their ups are recorded (`SUPPRESSED`) and suppressed (F7b). Modifier releases (flags-changed) are passed, because they only bring the local modifier state in line with the hardware.

**R122.** Verification after release: after `release_all` the target engine SHOULD call `muster_input_key_state(h, vk, &down, &physically_down)` for each key it released (and `muster_input_button_state` for each button). The shim answers `down` from `CGEventSourceKeyState` / `CGEventSourceButtonState` on the injection source's own state table (`CGEventSourceGetSourceStateID` of the source created in R60, so the answer is right for whichever state OPEN-2 chooses) and `physically_down` from T1's physical-held bitmaps. If something it released still reads down and is not physically held, the engine calls `post_repair_up` once (R65; `post_key` would return `MI_NOOP` because the bookkeeping is already clear) and counts a stuck-key repair.

### 7.6 Dead keys and input methods

**R123.** Physical keys are forwarded; characters are composed on the target by the target's keyboard layout and input method (archived ADR 0349's decision for the Remote viewer, applied here). The adapter never posts Unicode strings (`CGEventKeyboardSetUnicodeString` is not used). Consequences: what a key types follows the target's input source; dead keys and composition (pinyin, kana) happen in the target's applications; the source's input method never sees suppressed keys, so nothing is composed on the source while sending.

**R124.** Input source switching: shortcuts such as Control+Space are forwarded like other keys and act on the target if macOS processes them for HID-level posted events (measured by D3). JIS Eisu and Kana keys are forwarded (`0x07:0x91` and `0x07:0x90`). Switching the input source with Caps Lock is not supported from a remote keyboard, because Caps Lock is synchronized as a state, not posted as a key (section 7.13); this is documented to the user.

**R125.** Leaving a target in the middle of a composition leaves the marked text and any pending dead key in the target application, as when a person stops typing; the adapter does not commit or cancel it. Held keys are released (R96).

### 7.7 Scroll, phases and momentum

**R126.** Captured scroll events keep their unit (field 88), fixed-point line deltas (93/94), point deltas (96/97), phase (99) and momentum phase (123). Trackpad momentum is generated by the source's system after the fingers lift and is forwarded as captured; the target never generates momentum.

**R127.** A scroll gesture is bound to the target on which it began (phase Began or the first event without phase). Later events of that gesture, including its momentum, go only to that target; if the stream's position moves to another target mid-gesture, the old target receives a phase Cancelled (or momentum End) event at the stream's last point there and the remaining events of the gesture are dropped. A new gesture starts on the new target.

**R128.** Scroll direction: deltas leave the source after the source's own natural-scrolling setting has been applied. Whether macOS applies the target's setting again to posted events is **OPEN-8** (D11); if it does, the target engine compensates so that the source user's direction wins.

### 7.8 Media keys and function keys

**R129.** F1–F20 are forwarded as keyboard-page usages (Appendix A) with the Function flag computed by the target (R23). Fn (Globe) is forwarded as a modifier (`0xFF01:0x0001`); combinations that the keyboard itself turns into other keys (for example Fn+Left arriving as Home) arrive already converted and are forwarded as those keys. Whether the system's Globe-key action (input source or emoji) also runs on the source is measured in D3.

**R130.** Media and system keys delivered as system-defined events (`NX_SYSDEFINED`, subtype `NX_SUBTYPE_AUX_CONTROL_BUTTONS`, key types `NX_KEYTYPE_*` from `ev_keymap.h`: sound up/down, mute, brightness, illumination, play, next, previous, fast, rewind, eject) and the power key are outside the tap mask: they act on the Mac whose keyboard was pressed and are never forwarded or suppressed. Volume, mute and play therefore stay local while sending; desk-wide brightness is handled by the brightness feature (owner decision 6, Appendix B). The virtual key codes `kVK_VolumeUp`, `kVK_VolumeDown` and `kVK_Mute`, when a keyboard sends them as ordinary key events, are forwarded like other keys (Appendix A).

### 7.9 Gestures

**R131.** Trackpad gestures (rotate, magnify, swipe, smart magnify, quick look / force click, pressure), mouse-cancelled events (type 40, macOS 26 and later; what produces them is OPEN-12, D24) and tablet events are never forwarded. While sending they are suppressed (F11) so that they do not act on the source's hidden apps; whether system gestures handled by the Dock (Mission Control, Spaces, App Exposé) are also suppressed by a session tap is **OPEN-9** (D12). Two-finger scrolling is scroll (section 7.7); three-finger drag arrives as left-button drag events and is forwarded as a drag (and therefore cannot cross an edge, R111).

### 7.10 Event timestamps

**R132.** The shim stamps every record with `CLOCK_UPTIME_RAW` nanoseconds at callback entry; the engine uses only that value (latency measurement, coalescing windows, click intervals, keepalive). `CGEventGetTimestamp` is recorded for diagnostics; its unit is not assumed (device acceptance D18 records the relation to `CLOCK_UPTIME_RAW`). Injected events keep the creation time `CGEventCreate*` gives them; the shim never calls `CGEventSetTimestamp` with a source time.

### 7.11 Secure Event Input

**R133.** At the source: while Secure Event Input is enabled, a session tap does not receive key events, so they would go to the local secure field instead of the remote Mac. The engine polls `secure_input` at least every 200 ms (with the heartbeat). While it is on, the source's edges are solid for crossing out, and if it turns on while sending, the engine returns the cursor home (R113) and releases the stream on its target (R96). The menu bar panel shows "Secure input is on on this Mac" while it blocks sharing. The owner process MAY be shown from the session dictionary's secure-input PID key as a diagnostic only (not a public key; never used for decisions). Owner decision 9 confirms this requirement; it deliberately differs from Flowbar commit b6b9af0.

**R134.** At the target: Secure Event Input does not block injection; typing into a password field of an unlocked target with a keyboard grant is allowed. The lock screen is handled by the console state (R91), not by Secure Input. While the target's Secure Input is on, its own keyboard is invisible to our tap, so local takeover on that Mac happens through its pointer only; this is documented.

**R135.** Flowbar's note that the lock screen's Secure Input and tap disabling can precede the lock notification is honored: on `TAP_DISABLED_*` the engine checks the console state before deciding between "locked" (suspend for lock, no interruption counted) and "interruption" (R87).

### 7.12 ISO and JIS keyboards

**R136.** ISO keys (`kVK_ISO_Section`, and the key that macOS reports as `kVK_ANSI_Grave` on ISO keyboards) and JIS keys (`kVK_JIS_Yen`, `kVK_JIS_Underscore`, `kVK_JIS_KeypadComma`, `kVK_JIS_Eisu`, `kVK_JIS_Kana`) are in Appendix A and covered by the round-trip property (R26) and keyboard-type carriage (R27). D3 verifies on a physical ISO and a JIS keyboard that the character typed on the target equals the character the same key types on the source with the same input source.

### 7.13 Caps Lock

**R137.** Caps Lock is a state. The source's HID system toggles the source's Caps Lock before any tap sees the event, so the source keeps its own state and LED. The engine sends `Lock { caps }` on every Caps Lock change and with the first event after a stream enters a target; the target engine calls `set_caps_lock` when the target's state differs, and includes the Caps Lock flag in injected flags. Leaving a target leaves its Caps Lock as it is. If Caps Lock sync is unsupported (R76), the target's own state is kept and the panel notes it.

### 7.14 Other synthetic input on the source

**R138.** Events posted by other applications (macro tools, accessibility software) and by other Muster components are passed and never forwarded (F3). Only hardware input drives desk streams. This is documented: a tool that posts synthetic shortcuts on the source acts on the source even while sending.

**R146.** Coexistence with Muster's Remote viewer capture (ADR 0016). Muster.app's Remote viewer installs its own head-inserted session tap and swallows keys while it holds keyboard capture; two such taps would race for the same keys (whichever was created last sees them first), so a person who believes they type on another desk Mac could be typing into a remote host, or the reverse. Therefore the two never capture at once: `musterd` does not let this Mac start sending or pointing (its edges are solid, and the panel says why) while the viewer on this Mac reports capture over Muster's existing app-to-daemon connection, and the viewer releases its capture (as with its release chord) before this Mac starts sending, and does not start capture while this Mac is sending. Because F6 matches only while suppressing (R88), the shared default chord ⌃⌥⇧X always means "give local control back" to whichever of the two holds capture.

On the target side, this Mac can be a Muster Remote host while another desk Mac's stream (a desk visitor) is on its screens. Owner decision 10 sets the precedence: Remote MAY replace a desk visitor, and a desk visitor never replaces Remote. When a Remote host offer with REPLACE arrives for a seat held by a desk visitor, the target engine first revokes the visitor (`release_all` for that stream as in R96 and R97, then the desk layer's Revoke with reason `REMOTE_CONTROLLED`, specified outside this document) and only after the release has completed lets the Remote engine bind. While a Remote session is bound, this Mac is not a destination for other Macs' streams (nothing injected, no cursor placement, as for an unavailable Mac in R91); a visitor's stream that reaches the edge stays on its own Mac.

### 7.15 Software probes

**R148.** Diagnostics MAY offer a software probe, as Flowbar's `probeMotion` and `probe` do: the engine synthesizes motion, one click and a short test string as desk events from this Mac and routes them through the real transport and target injection. Probe events are created by the engine, never by posting into this Mac's own tap; they are labeled `origin = probe` in every counter and log and never count as evidence of physical capture; the text is limited to at most 64 characters from `[a-z0-9-]` beginning with a fixed test prefix; and a probe is refused, and stops mid-way, when its source stream or its destination display is in use by any other stream, so that it never types or clicks into an application someone else is using. Probes run only while the desk is active, obey every gate of section 5.4, and are off in release builds unless the owner enables diagnostics.

### 7.16 Streams admitted by the desk layer

Each Mac's engine keeps its own arbitration (`muster_desk::source::Streams`, R8 item 3) and routes only that Mac's own hardware input. A stream from another Mac that the desk layer admitted onto this Mac's displays therefore never passes through this Mac's `route_with`. Unless the desk layer reports it, this Mac's arbitration does not know it: this Mac's own input could not take its displays back (R8 items 1 and 3, R96), and this Mac's own stream could re-enter its screens under the visitor (R145). The desk layer reports such a stream with `Streams::seat`; `Streams::last_input` exposes the activity time that arbitration already keeps. These two functions are the whole interface: nothing else in the public API of `muster_desk::source` changes, and no `Outgoing` variant is added. Both are deterministic and read no clock: `now_ns` is the engine clock (`CLOCK_UPTIME_RAW` on a Mac, R13), passed by the caller. In `muster-platform` the desk layer calls them in a job on the engine thread, which owns `Engine::streams`, with `Engine::now_ns()`.

**R149.** `Streams::seat(&mut self, source: &DeviceId, device: &DeviceId, at: DeskPoint, now_ns: u64) -> Option<Vec<(DeviceId, DeviceId)>>` seats `source`'s stream on `device` (normally this Mac) at desk point `at`. It MUST return `None` and change no state when any of these holds:

- (a) `source == device`;
- (b) the topology has no panel of `device`;
- (c) a stream of a third source (neither `source` nor `device`) is on `device`;
- (d) `device`'s own stream is on `device` and still reserves it under the yield rule that `route_with` applies to a local stream (R8 item 3): its latest routed input is less than `IDLE_YIELD_NS` (1.5 s) before `now_ns`, or `held(device)` is not empty.

Otherwise, in one step:

1. Every other stream on `device` ends exactly as `route_with` ends the streams on a destination it routes onto: its session resets (a new generation), its held set empties and its activity is forgotten.
2. `source`'s stream is placed on the panel of `device` whose desk frame contains `at`, or else on the first panel of `device` in topology order, with the point clamped into that panel's desk frame. A coordinate that is not finite is clamped into the frame too, so the seated point is always inside it (R11). If `source`'s stream was not on `device`, its session replaces any it had: it is owned by `source`, and its generation is one above the one it had (as at a claim, so an input stamped with an earlier generation never claims, R8 item 3). If `source`'s stream was already on `device` (seated by an earlier `seat`, or routed there where one arbitration routes every Mac's input, as in the simulator), the seat only moves it: its owner and generation are unchanged, so no `ReleaseAll` for a generation change is due (R96), the source keeps its forwarded set (R97), and the keys it holds on `device` stay down.
3. `held(source)` is empty if `source`'s stream was not on `device`, and unchanged if it was; `source`'s activity is `now_ns`.
4. `owner()` is unchanged, and so is the session of every source whose stream did not end.

The return value is `Some` of the ended streams as (ended source, `device`) pairs in ascending source order, and empty when nothing ended. Calling `seat` again for the same source and device moves the seat to the new point, keeps its generation and held set, and returns `Some` of an empty list.

**R150.** A seated stream is, for this Mac's arbitration and source engine, a stream that `route_with` routed onto `device`:

1. After a successful seat: `target(source) == Some(device)`, `seated(device) == Some(source)`, `incoming(device) == Some(source)`, and `focus(device)` has `incoming == Some(source)` and `show == true`. Its mode is Receiving unless `device`'s own stream is on another device; then it stays Sending or Pointing (R145).
2. While `device` has no stream of its own (R149 item 1 ended any it had on `device`), an input of `device` that may claim (R8 item 3) claims when `route_with(device, …)` routes it: it ends the seated stream and lists (`source`, `device`) in `Route.ended`, and `SourceEngine::handle_record` then emits `Outgoing::Ended { source, device }`, as for a routed stream (R8 item 1, R96). Inputs that cannot claim (key ups, repeats, flags-changed events, zero-delta motion) leave the seat in place. While `device`'s own stream is on another device, `device` owns that stream and none of its inputs claims: every input of `device`, a button down or nonzero motion included, drives that stream and leaves the seat in place (R145, item 3).
3. While the seat lasts, `device`'s panels are blocked for `device`'s own stream when that stream is on another device: its motion stops at their edges (R145). `SourceEngine::recall` then ends `device`'s own stream instead of returning it home (the rule `Streams::recall` already has).
4. When a seat ended `device`'s own idle stream, the next `SourceEngine::sync` on `device` emits `Outgoing::Release` for `device` itself, counted under `ReleaseTrigger::TakenBack`; afterwards `incoming()` is true and `mode()` is `Mode::Receiving`. This is the existing reconciliation of `sync`, required here as a tested contract. The caller runs `sync` after `seat`; the next turn of the engine loop does.
5. Lifetime: a seat follows its device, not its panel. This Mac's arbitration never routes the seated stream's input, so the seated point stays where the seat put it while the visitor moves across `device`'s displays. `end(source)` removes the seat and returns `Some(device)`; the desk layer calls it when the admission ends. `set_topology` keeps the seat while the topology has a panel of `device`: on its panel when that panel's id remains, else placed as R149 item 2 places a seat, at the point it had, with its generation, held set and activity unchanged. It ends the seat only when no panel of `device` remains. Once `route_with` routes `source`'s own input, or `Streams::recall` brings `source`'s stream home (possible only where one arbitration routes every Mac's input, as in the simulator), the stream is a routed one, and `set_topology` ends it when its panel is gone. `reset` forgets the seat; `SourceEngine::arm` and `SourceEngine::disarm` leave it in place (they act on this Mac's own stream only).

**R151.** `Streams::last_input(&self, source: &DeviceId) -> Option<u64>` returns the `now_ns` recorded by the latest `route_with` that routed `source`'s input (that is, returned `Some`), or by the latest successful `seat` of `source`. It returns `None` if neither happened, and after `source`'s activity was forgotten (`end`, `reset`, or its stream ended by another stream's route or seat). It changes nothing and allocates nothing. Together with `held(source)` and `target(source)`, it lets the desk layer decide whether this Mac's own input is active on its own device with the same clock and the same threshold as arbitration (R8 item 1, R149 (d)).

---

## 8. Test plan

### 8.1 Rust unit tests (`muster-desk`, run on Linux CI and macOS)

**R139.** Required tests (names indicative):

1. `keymap_forward_is_total_over_events_h`: all 120 names present; count matches Appendix A.
2. `keymap_forward_is_injective` and `keymap_round_trip_identity`: `reverse(forward(v)) == v` for every named key.
3. `keymap_aliases_map_inbound_only`: the four aliases of R25 map to their keys and are never produced by `forward`.
4. `keymap_unmapped_codes`: unnamed virtual codes return `None`; unknown `KeyCode`s are rejected by validation.
5. `intrinsic_flags_table`: arrows carry Fn and NumericPad; F1–F20, Help, Forward Delete, Home, End, Page Up, Page Down carry Fn; keypad keys carry NumericPad; letters carry neither.
6. `modifier_flags_compose`: every held-modifier combination produces the device-independent and device-dependent bits of R20; Caps Lock adds AlphaShift.
7. `flags_changed_decoding`: side detection with device bits, toggle fallback without them, Fn, Caps Lock as `Lock`.
8. `release_all_order`: non-modifier keys before modifiers before buttons before scroll end; idempotent; triggered by each trigger of R96 in a state-machine harness with a fake shim that records calls.
9. `escape_chord_policy`: the default configuration has exactly one chord, ⌃⌥⇧X (`chord_count == 1`); ⌃⌥⌘Esc does not match and is forwarded as an ordinary key; after a `CHORD` notice the forwarded modifiers are released on the target, the chord key is never forwarded, sharing stops without resume, and `ack_restore` is called with the notice's id.
10. `validation_rules`: one positive and one negative case for each item of R28; `validation_never_panics` property test over random `DeskEvent`s and random shim records.
11. `rate_limits_never_drop_releases`: floods of downs are limited, every up of a held key passes; motion coalescing preserves the sum of deltas.
12. `click_count_from_source_times`: double and triple clicks within interval and radius; jitter on arrival does not change the count; button change, target change and `ReleaseAll` reset it; ups and drags carry the down's count.
13. `scroll_gesture_bound_to_target`: target change mid-gesture sends Cancelled or momentum End to the old target and drops the rest.
14. `repeat_policy`: repeats for held keys pass, for released keys are dropped; the target never generates repeats.
15. `lock_and_locked_use_policy`: no key, button, scroll or posted motion on a locked target; warp-only placement; inhibit acknowledged before Locked Use proceeds; no warp while inhibited.
16. `secure_input_policy`: crossing out refused while on; turning on while sending returns home and releases.
17. `crossing_call_order` and `return_call_order`: the fake shim records exactly the sequences of R112 and R113.
18. `park_point`: 2-point inset, 16-point corner clearance, on every edge of single and multi-display layouts.
19. `no_crossing_while_button_held`.
20. `keepalive_release_after_one_second`.
21. `transition_window_dispositions`: `PASSED` keys are not forwarded, `PASSED` motion is; suppressed events routed home are re-injected in order.
22. Ported Flowbar tests (with MIT notice): `lostCornerDisplayConnectsRemainingArmsWithoutCrossingAnEmptyGap`, `nativeMotionUsesAcceleratedPositionAndStillFindsRemoteEdges`, `nativeMultiDisplayMotionDoesNotSkipAnInterleavedPeer`, `invalidAndOverlappingGeometryIsRejected`, `simultaneousSourcesKeepTheirOwnPositionsAndDoNotStealBusyScreens`, `heldKeysPreventIdleTakeoverAndReleaseCannotClaim`, `aMacsOwnInputTakesItBackFromTheStreamControllingIt`, `sourceCanContinueWhileItsHomeIsUsedByAnotherStream`, and the lock-policy tests.
23. `interruptions_stop_after_three_in_sixty_seconds`.
24. `heartbeat_cadence`: the engine loop heartbeats at least every 200 ms while draining a saturated queue (simulated clock).
25. `ffi_layout`: `size_of::<MiEvent>() == 160` and the other mirrored structs match their shim sizes.
26. `claim_rules`: only nonzero motion, button downs, scroll and non-repeat key downs claim; ups, repeats, flags-changed, zero-delta motion and stale generations never do (R8 item 3).
27. `release_all_sequence_fences_in_flight_downs`: a `ReleaseAll` that overtakes an earlier key down on another path makes that down fail R28 item 2; an out-of-order release of a held key is still applied.
28. `association_check_in_engine`: three consecutive far motion locations trigger the re-warp fallback once per activation; near locations do not; suspended while another stream is incoming (R70, R145).
29. `sending_while_receiving`: with an incoming stream the fake shim sees `cursor_show`, no park re-warps and no association check; after it leaves, a park warp and `cursor_hide`.
30. `native_warp_correction`: a native motion whose routed point on this Mac differs from the local location yields one `warp(reassociate=true)`; a blocked outer edge yields none (R108).
31. `unavailable_mac_is_not_a_destination`: asleep, displays asleep, session resigned or no displays: no injection and no cursor placement; locked only: placement only (R91–R93).
32. `crash_recovery_file`: injected modifiers and buttons are recorded on change; on start, entries still down and not physically pressed get one `post_repair_up`, then the file is emptied (R144).
33. `readiness_deadline_and_failure`: no report within 5 s marks the Mac not ready; each failure of R143 calls `destroy` and pauses preserving intent.
34. `inbound_queue_bounds`: a full inbound queue drops motion first, always admits releases, and resets the stream when a down cannot be queued (R32).
35. `remote_viewer_exclusion`: sending is refused while the Remote viewer reports capture (R146).
36. `remote_host_replace_revokes_visitor`: with a desk visitor holding keys and a button on this Mac, a Remote host REPLACE produces `release_all` for the visitor's stream and the `REMOTE_CONTROLLED` revoke before the Remote engine is allowed to bind; while Remote is bound, a desk stream reaching this Mac's edge is refused and nothing is injected (R146, decision 10).
37. `seat_places_a_stream_and_ends_the_idle_own_stream`: a seat on a Mac whose own stream idled, of a source that holds a key in arbitration on its own Mac, returns `Some([(that Mac, that Mac)])`; `target`, `seated`, `incoming` and `focus` are as in R150 item 1; the seated stream holds nothing and has a new generation and the seat's time; `owner()` and the other streams are unchanged (R149).
38. `seat_refused_for_own_device_unknown_device_or_third_stream`: R149 (a)–(c) return `None` and leave the arbitration unchanged.
39. `seat_refused_while_own_stream_is_active_or_holding`: R149 (d) refuses at `IDLE_YIELD_NS - 1` after the own stream's latest input and while it holds a key, and allows the seat at `IDLE_YIELD_NS`.
40. `reseat_moves_the_same_source`: a seat replaces the source's session elsewhere, which held a key: a new generation and nothing held; a second seat of the same source on the same device, while it holds a key there, moves the point, keeps the generation and the held set, and returns `Some` of an empty list (R149 items 2 and 3).
41. `seat_clamps_into_the_panel_containing_at_or_the_first_panel`: the panel of the device that contains `at`, else its first panel in topology order (not the nearest), with the point clamped into the frame, also for coordinates that are not finite.
42. `own_claim_ends_a_seated_stream_with_ended`: with a source engine and a fake shim, this Mac's own motion or button down emits `Outgoing::Ended { source, device }` for the seated stream; a key up, a modifier change and zero-delta motion do not (R150 item 2).
43. `seated_device_blocks_own_return_and_recall_ends_own_stream`: this Mac's own stream on another Mac cannot route back onto the seated Mac; a button down of this Mac's own drives that stream and leaves the seat, with no `Ended` (R150 item 2); and `SourceEngine::recall` ends it and leaves the Mac receiving (R150 item 3, R145).
44. `sync_after_seat_releases_own_stream_taken_back_and_receives`: R150 item 4: `Outgoing::Release` for the Mac itself, one `TakenBack` release counted, `incoming()` and `Mode::Receiving`.
45. `seat_survives_arm_and_disarm_and_ends_with_topology_and_reset`: R150 item 5, including a device of two panels that loses only the seated panel (the seat moves to the remaining panel with its generation, held set and activity, and ends when the device's last panel goes) and a seated stream whose source's input was then routed (it ends with its panel).
46. `last_input_follows_route_and_seat_and_clears_on_end`: R151, including a stream ended by another stream's route and by another stream's seat.
47. `seat_matches_a_routed_entry` (simulator): seating Mac-A's stream on Mac-B gives the same `targets()`, positions and `focus()` of both Macs as routing Mac-A's input onto Mac-B, and Mac-B's own claim then produces the same `Ended` for Mac-A's stream (R149, R150).
48. `reseat_keeps_held_keys_on_the_target` (simulator): with Mac-A's stream on Mac-B holding Shift there, a seat of Mac-A's stream on Mac-B moves it and keeps its generation; Mac-B still holds Shift after Mac-A's next motion, nothing is released for a generation change, and Mac-A's Shift up releases it (R149 items 2 and 3, R96, R97).

### 8.2 Shim tests that need no TCC

Creating `CGEvent` objects and setting their fields needs no permission; only posting events and creating taps do. The shim is structured so that the decision table, recording, chord matching, watchdog state machine and event builders are pure functions over a state struct and a `CGEventRef`, called by the tap callback and the post functions, and testable directly. Tests live in `MusterMacShim/Tests/DeskInputTests.m` and build with `clang -fobjc-arc` against `DeskInput.m` (pattern of `Tests/DisplayAwakeTests.m`).

**R140.** Required shim tests:

1. Ring: single-producer/single-consumer correctness under a two-thread stress run; order preserved; `seq` gaps reported; motion reserve of R53 (discrete events still fit when motion is dropped); lost-motion accumulation and its synthetic record; full ring in Pass drops and counts; full ring in Suppress triggers the overflow path.
2. Classification: events built from the injection source carry the marker and the shim's PID and classify as Ours; an event with the marker and field 41 set to 0 or to another PID still classifies as Ours and counts `marker_pid_mismatch`; field 41 set to 0 without the marker classifies as Hardware; any other PID without the marker classifies as Other synthetic.
3. Decision table: every row F1–F12 and F7b in both modes, with and without pre-held and post-held entries, with chord keys and their repeats and ups, with pending generations (snapshot taken on the first event after the change); a chord in mode Pass passes and changes nothing.
4. Chord matcher: exact modifier match; extra modifiers do not match; Caps Lock, Fn, NumericPad ignored; autorepeat ignored; up to four chords; no match while the applied mode is Pass.
5. Watchdog state machine with an injected clock: no restore when there is nothing to restore; restore at the first check after 1000 ms without heartbeat; latch set; `set_mode(SUPPRESS)` refused while latched; `ack_restore` with a wrong id refused, with the right id accepted.
6. Mask validation: disallowed bits (including 19 and 20) rejected; listen-only accepts bit 5 only; `kCGHIDEventTap` rejected.
7. Physical-held tracking from flags-changed device bits, including both Shift keys held and one released.
8. Recording: for synthetic key, mouse, drag, other-button and scroll events with fields set, the record contains exactly the field values (deltas, unaccelerated deltas, fixed-point and point scroll deltas, phases, keyboard type, autorepeat, button number).
9. Builders: the event each post function would post (built but not posted) has the right type, location, button number, click state, flags, autorepeat, keyboard type, marker and scroll fields; drag type chosen from `drag_button`; modifier keycodes produce flags-changed events.
10. Bookkeeping: injected-held bitmaps after sequences of posts; `release_all` order and flags; `MI_NOOP` for ups of non-held keys and repeats of non-held keys; gate order of R63 with a fake console sampler (inhibit, then locked, then latch).
11. (Moved to Rust as R139 item 28; the shim has no association check.) Cursor gates instead: `associate(false)` and `cursor_hide` are refused in mode Pass (`MI_E_STATE`) and while latched (`MI_E_LATCHED`); `warp` is refused when the fake console sampler reports not on console, and allowed when it reports on console and locked.
12. API misuse: NULL handle and NULL out parameters return `MI_E_ARG`; `tap_stop` without `tap_start` and double `tap_start` return `MI_E_STATE`; `destroy` from every state succeeds.
13. Fast-path hygiene: the decision function runs one million synthetic events under a `malloc` interposer that fails the test on any allocation, and reports p50/p99 time.
14. Tap-thread liveness: with an injected clock, a `t1_tick` that stops for 1 s makes the watchdog restore (when there is something to restore) and raise `TAP_THREAD_EXITED`.
15. Repair ups: `post_repair_up` builds exactly one up for a key or button that is not in the bitmaps, leaves the bitmaps unchanged, and is refused while inhibit is set.
16. Console fail-closed: a NULL session dictionary or wrong-typed keys make the sample report not on console and locked.

### 8.3 Device acceptance (two Macs, A and B, installed signed build)

Setup: both Macs paired in the roster, both added to the desk, B holds a keyboard-and-mouse desk grant for A and A for B; an acceptance receiver app on each Mac shows one text window per display and records, per received event, its type, key code, characters, click count, source PID and the marker's high 32 bits (re-implementing the idea of Flowbar's MIT `DeskAcceptanceReceiver`); Muster diagnostics expose the shim status (R82) and engine counters. Evidence (logs, screenshots) is copied to a permanent location, never left in build directories.

**R141.** Required steps and expected observations:

- D1 Permissions: fresh install reports typed states; requests prompt once; Settings panes open; after granting, either capture works or `restart_required` is shown and a daemon restart fixes it; `effective_mask` recorded.
- D2 Crossing: A→B and back across every shared edge and between two displays of one Mac; no motion, hover or click reaches A's apps while on B (hover-tracking window under the park point shows nothing); record whether the cursor actually hides on A (R69), whether the engine's association check (R70) ever fires, and whether `warp` + `associate(true)` ends the post-warp pause of local mouse motion (R66).
- D3 Keys on B from A: letters, digits, punctuation, shortcuts (Command+Tab, Command+Space, Control+Space input-source switch), arrows, F1–F20, Fn+arrows, Globe key; an ISO keyboard (Section, the key beside left Shift) and a JIS keyboard (Eisu, Kana, Yen, Ro, keypad comma) if available; Chinese pinyin with candidate selection on B; the receiver records the marker on every event and the same characters as typing the same key locally.
- D4 Held keys: hold Shift on A, cross to B, release; hold a letter while crossing; Command held while returning; the receiver and `injected_state` show nothing held afterwards; no repeats on A while on B.
- D5 Emergency chord: while sending, the default chord ⌃⌥⇧X returns control to A immediately; B shows no held keys; with the engine stalled by a debug-build switch, the chord still restores A, and the watchdog restores within 1.1 s if no chord is pressed.
- D6 Tap disabled: a debug-build switch makes the callback sleep 2 s; macOS disables the tap; recovery, notices and interruption counting follow R86–R87.
- D7 Locked target: lock B; A's pointer places B's cursor, typing and clicks are refused and counted; start a Locked Use transaction on B while A is sending: inhibit acknowledged before unlock, nothing injected, no warps.
- D8 Secure Input at the source: turn on Terminal's Secure Keyboard Entry on A: crossing out is refused with a notice; turning it on while on B returns the cursor home and releases B.
- D9 Clicks: double- and triple-click on B (Finder open, word and paragraph selection) with and without a debug-build arrival jitter of up to 150 ms; counts match R118.
- D10 Repeat: hold an arrow on A while on B: B repeats at A's rate and stops at release; cut the network while holding: B releases within 1 s.
- D11 Scroll: wheel mouse (line units) and trackpad (pixels, phases, momentum); cross during momentum: the old target ends the gesture; compare direction with different natural-scrolling settings on A and B (OPEN-8).
- D12 Gestures while sending: three- and four-finger swipes, pinch, smart zoom: not forwarded; record whether A's Dock or Spaces react (OPEN-9).
- D13 Media keys while sending: volume and play act on A only.
- D14 Displays: unplug and replug a display on B while sharing; `DISPLAYS_CHANGED` or the 1 s poll updates the desk; panel ids are stable across reconnects.
- D15 Cursor from a background process: with Muster.app not frontmost, record whether `cursor_hide` hides the cursor and whether dissociation holds (OPEN-3).
- D16 Process freeze: `kill -STOP` the daemon on A while sending; record keyboard and pointer behavior; `kill -CONT`; record recovery (R101).
- D17 Local takeover on B: B's own mouse moves while A controls B: B returns to native, A's keys are released on B (B's arbitration knows A's stream through the desk layer's seat, R149, R150 item 2).
- D18 Performance and timestamps: callback p50/p99/max from status; end-to-end motion latency A→B; relation of `CGEventGetTimestamp` to `CLOCK_UPTIME_RAW`.
- D19 Other synthetic input: a tool posting synthetic events on A while sending acts on A and is not forwarded.
- D20 Caps Lock: toggle on A while on B: B's Caps Lock follows; leaving B keeps it; record if unsupported (OPEN-4).
- D21 Sending while receiving (three Macs): B sends to C while A's stream is on B; B's cursor is visible and follows A's stream; B's own mouse still drives its stream on C; record whether posted motion moves B's dissociated cursor (OPEN-11); when A leaves, B's cursor is parked and hidden again (R145, R150 item 3).
- D22 Crash recovery: while A holds Shift and the left button on B, `kill -9` `musterd` on B, then let launchd restart it; B has no stuck modifier or button after restart (R144); repeat with an orderly `launchctl kickstart -k` (R144, destroy path).
- D23 Remote viewer coexistence: with Muster's Remote viewer capturing on A, A cannot start sending; starting to send releases the viewer's capture first; ⌃⌥⇧X while sending restores A and never reaches the viewer as a stray key (R146, R88). Then, with A's stream on B holding Shift, start a Muster Remote session to B with REPLACE from another device: B shows no held keys before the Remote session takes input, A is told `REMOTE_CONTROLLED`, and A cannot cross onto B while the session is bound (R146, decision 10).
- D24 Posted-event fields and new event types: on B, the receiver and a diagnostic listen tap record fields 41 and 42 of injected events (expected: B's `musterd` PID and the marker; any mismatch is counted, R48); on macOS 26 or later record which trackpad or mouse actions produce type 40 on A, and confirm force click (type 33) on A's trackpad while sending does not open Look Up on A.
- D25 Activity and local-input counters: while A types and points on B for longer than B's screen saver and display-sleep delays, B neither starts the screen saver, sleeps its displays nor auto-locks; B's `kCGEventSourceStateHIDSystemState` counters and idle time advance with injected input (R95, R147); repeat with each candidate source state of OPEN-2.

**R142.** The ADR's verification section records, separately: source and tests (8.1, 8.2), builds, installation, and each D-step with date, build, macOS versions and hardware. A build alone is not acceptance.

---

## 9. Open items

- **OPEN-1** ISO row semantics of `kVK_ISO_Section` ↔ `0x07:0x64` and `kVK_ANSI_Grave` ↔ `0x07:0x35`. Mac-to-Mac is unaffected (R26, R27); matters only for a future non-Mac peer. Verify with D3.
- **OPEN-2** Injection event source state: `kCGEventSourceStateHIDSystemState` (default; injected modifiers combine with the target's local keys, as with a second keyboard; an injected modifier can outlive a crash in the shared table, R144) versus `kCGEventSourceStatePrivate` (the SDK's suggestion for "remote control programs"; its table is released with the source, but it may not advance the HID counters and idle time that R95 and R147 require). Decide from D3/D4/D17/D22/D25.
- **OPEN-3** Cursor hiding and dissociation from a background daemon (R69, R70, D15).
- **OPEN-4** Caps Lock state setting through `IOHIDSetModifierLockState` from a user-level daemon (R76, D20).
- **OPEN-5** Whether `+[NSEvent doubleClickInterval]` needs the main thread (R77).
- **OPEN-6** Resolved by owner decision 11 (Appendix B): one default release chord, ⌃⌥⇧X (R89).
- **OPEN-7** Exact grant set for a filtering keyboard tap on current macOS (Accessibility alone, or also Input Monitoring) (R103, D1).
- **OPEN-8** Natural-scrolling double application on the target (R128, D11).
- **OPEN-9** Whether a session tap can keep Dock-handled gestures from acting on the source (R131, D12).
- **OPEN-10** Watchdog timeout of 1000 ms (five missed 200 ms heartbeats): tune from field interruption counts if false expiries appear.
- **OPEN-11** Whether an event posted at `kCGHIDEventTap` with a location moves the cursor while the mouse is dissociated (R145, D21).
- **OPEN-12** What produces `NSEventTypeMouseCancelled` (40, macOS 26 and later) and whether a session tap receives it; until measured it is only suppressed while sending and never forwarded (R43, R131, D24).

---

## Appendix A. macOS virtual key table (source: macOS SDK 27.2 `HIToolbox/Events.h`; usages: USB HID Usage Tables as named in `IOKit/hid/IOHIDUsageTables.h`)

Column "Intrinsic flags": `Fn` = add `kCGEventFlagMaskSecondaryFn`, `NumPad` = add `kCGEventFlagMaskNumericPad` (R23). `KeyCode` is `page:usage`. 120 rows, ordered by virtual key code. The table is injective; inbound aliases are listed in R25.

| Name | VK | KeyCode | HID usage | Intrinsic flags |
| --- | --- | --- | --- | --- |
| `kVK_ANSI_A` | 0x00 | 0x07:0x04 | KeyboardA | - |
| `kVK_ANSI_S` | 0x01 | 0x07:0x16 | KeyboardS | - |
| `kVK_ANSI_D` | 0x02 | 0x07:0x07 | KeyboardD | - |
| `kVK_ANSI_F` | 0x03 | 0x07:0x09 | KeyboardF | - |
| `kVK_ANSI_H` | 0x04 | 0x07:0x0B | KeyboardH | - |
| `kVK_ANSI_G` | 0x05 | 0x07:0x0A | KeyboardG | - |
| `kVK_ANSI_Z` | 0x06 | 0x07:0x1D | KeyboardZ | - |
| `kVK_ANSI_X` | 0x07 | 0x07:0x1B | KeyboardX | - |
| `kVK_ANSI_C` | 0x08 | 0x07:0x06 | KeyboardC | - |
| `kVK_ANSI_V` | 0x09 | 0x07:0x19 | KeyboardV | - |
| `kVK_ISO_Section` | 0x0A | 0x07:0x64 | KeyboardNonUSBackslash | - |
| `kVK_ANSI_B` | 0x0B | 0x07:0x05 | KeyboardB | - |
| `kVK_ANSI_Q` | 0x0C | 0x07:0x14 | KeyboardQ | - |
| `kVK_ANSI_W` | 0x0D | 0x07:0x1A | KeyboardW | - |
| `kVK_ANSI_E` | 0x0E | 0x07:0x08 | KeyboardE | - |
| `kVK_ANSI_R` | 0x0F | 0x07:0x15 | KeyboardR | - |
| `kVK_ANSI_Y` | 0x10 | 0x07:0x1C | KeyboardY | - |
| `kVK_ANSI_T` | 0x11 | 0x07:0x17 | KeyboardT | - |
| `kVK_ANSI_1` | 0x12 | 0x07:0x1E | Keyboard1 | - |
| `kVK_ANSI_2` | 0x13 | 0x07:0x1F | Keyboard2 | - |
| `kVK_ANSI_3` | 0x14 | 0x07:0x20 | Keyboard3 | - |
| `kVK_ANSI_4` | 0x15 | 0x07:0x21 | Keyboard4 | - |
| `kVK_ANSI_6` | 0x16 | 0x07:0x23 | Keyboard6 | - |
| `kVK_ANSI_5` | 0x17 | 0x07:0x22 | Keyboard5 | - |
| `kVK_ANSI_Equal` | 0x18 | 0x07:0x2E | KeyboardEqualSign | - |
| `kVK_ANSI_9` | 0x19 | 0x07:0x26 | Keyboard9 | - |
| `kVK_ANSI_7` | 0x1A | 0x07:0x24 | Keyboard7 | - |
| `kVK_ANSI_Minus` | 0x1B | 0x07:0x2D | KeyboardHyphen | - |
| `kVK_ANSI_8` | 0x1C | 0x07:0x25 | Keyboard8 | - |
| `kVK_ANSI_0` | 0x1D | 0x07:0x27 | Keyboard0 | - |
| `kVK_ANSI_RightBracket` | 0x1E | 0x07:0x30 | KeyboardCloseBracket | - |
| `kVK_ANSI_O` | 0x1F | 0x07:0x12 | KeyboardO | - |
| `kVK_ANSI_U` | 0x20 | 0x07:0x18 | KeyboardU | - |
| `kVK_ANSI_LeftBracket` | 0x21 | 0x07:0x2F | KeyboardOpenBracket | - |
| `kVK_ANSI_I` | 0x22 | 0x07:0x0C | KeyboardI | - |
| `kVK_ANSI_P` | 0x23 | 0x07:0x13 | KeyboardP | - |
| `kVK_Return` | 0x24 | 0x07:0x28 | KeyboardReturnOrEnter | - |
| `kVK_ANSI_L` | 0x25 | 0x07:0x0F | KeyboardL | - |
| `kVK_ANSI_J` | 0x26 | 0x07:0x0D | KeyboardJ | - |
| `kVK_ANSI_Quote` | 0x27 | 0x07:0x34 | KeyboardQuote | - |
| `kVK_ANSI_K` | 0x28 | 0x07:0x0E | KeyboardK | - |
| `kVK_ANSI_Semicolon` | 0x29 | 0x07:0x33 | KeyboardSemicolon | - |
| `kVK_ANSI_Backslash` | 0x2A | 0x07:0x31 | KeyboardBackslash | - |
| `kVK_ANSI_Comma` | 0x2B | 0x07:0x36 | KeyboardComma | - |
| `kVK_ANSI_Slash` | 0x2C | 0x07:0x38 | KeyboardSlash | - |
| `kVK_ANSI_N` | 0x2D | 0x07:0x11 | KeyboardN | - |
| `kVK_ANSI_M` | 0x2E | 0x07:0x10 | KeyboardM | - |
| `kVK_ANSI_Period` | 0x2F | 0x07:0x37 | KeyboardPeriod | - |
| `kVK_Tab` | 0x30 | 0x07:0x2B | KeyboardTab | - |
| `kVK_Space` | 0x31 | 0x07:0x2C | KeyboardSpacebar | - |
| `kVK_ANSI_Grave` | 0x32 | 0x07:0x35 | KeyboardGraveAccentAndTilde | - |
| `kVK_Delete` | 0x33 | 0x07:0x2A | KeyboardDeleteOrBackspace | - |
| `kVK_Escape` | 0x35 | 0x07:0x29 | KeyboardEscape | - |
| `kVK_RightCommand` | 0x36 | 0x07:0xE7 | KeyboardRightGUI | - |
| `kVK_Command` | 0x37 | 0x07:0xE3 | KeyboardLeftGUI | - |
| `kVK_Shift` | 0x38 | 0x07:0xE1 | KeyboardLeftShift | - |
| `kVK_CapsLock` | 0x39 | 0x07:0x39 | KeyboardCapsLock | - |
| `kVK_Option` | 0x3A | 0x07:0xE2 | KeyboardLeftAlt | - |
| `kVK_Control` | 0x3B | 0x07:0xE0 | KeyboardLeftControl | - |
| `kVK_RightShift` | 0x3C | 0x07:0xE5 | KeyboardRightShift | - |
| `kVK_RightOption` | 0x3D | 0x07:0xE6 | KeyboardRightAlt | - |
| `kVK_RightControl` | 0x3E | 0x07:0xE4 | KeyboardRightControl | - |
| `kVK_Function` | 0x3F | 0xFF01:0x0001 | Muster Fn (no HID usage) | - |
| `kVK_F17` | 0x40 | 0x07:0x6C | KeyboardF17 | Fn |
| `kVK_ANSI_KeypadDecimal` | 0x41 | 0x07:0x63 | KeypadPeriod | NumPad |
| `kVK_ANSI_KeypadMultiply` | 0x43 | 0x07:0x55 | KeypadAsterisk | NumPad |
| `kVK_ANSI_KeypadPlus` | 0x45 | 0x07:0x57 | KeypadPlus | NumPad |
| `kVK_ANSI_KeypadClear` | 0x47 | 0x07:0x53 | KeypadNumLock | NumPad |
| `kVK_VolumeUp` | 0x48 | 0x07:0x80 | KeyboardVolumeUp | - |
| `kVK_VolumeDown` | 0x49 | 0x07:0x81 | KeyboardVolumeDown | - |
| `kVK_Mute` | 0x4A | 0x07:0x7F | KeyboardMute | - |
| `kVK_ANSI_KeypadDivide` | 0x4B | 0x07:0x54 | KeypadSlash | NumPad |
| `kVK_ANSI_KeypadEnter` | 0x4C | 0x07:0x58 | KeypadEnter | NumPad |
| `kVK_ANSI_KeypadMinus` | 0x4E | 0x07:0x56 | KeypadHyphen | NumPad |
| `kVK_F18` | 0x4F | 0x07:0x6D | KeyboardF18 | Fn |
| `kVK_F19` | 0x50 | 0x07:0x6E | KeyboardF19 | Fn |
| `kVK_ANSI_KeypadEquals` | 0x51 | 0x07:0x67 | KeypadEqualSign | NumPad |
| `kVK_ANSI_Keypad0` | 0x52 | 0x07:0x62 | Keypad0 | NumPad |
| `kVK_ANSI_Keypad1` | 0x53 | 0x07:0x59 | Keypad1 | NumPad |
| `kVK_ANSI_Keypad2` | 0x54 | 0x07:0x5A | Keypad2 | NumPad |
| `kVK_ANSI_Keypad3` | 0x55 | 0x07:0x5B | Keypad3 | NumPad |
| `kVK_ANSI_Keypad4` | 0x56 | 0x07:0x5C | Keypad4 | NumPad |
| `kVK_ANSI_Keypad5` | 0x57 | 0x07:0x5D | Keypad5 | NumPad |
| `kVK_ANSI_Keypad6` | 0x58 | 0x07:0x5E | Keypad6 | NumPad |
| `kVK_ANSI_Keypad7` | 0x59 | 0x07:0x5F | Keypad7 | NumPad |
| `kVK_F20` | 0x5A | 0x07:0x6F | KeyboardF20 | Fn |
| `kVK_ANSI_Keypad8` | 0x5B | 0x07:0x60 | Keypad8 | NumPad |
| `kVK_ANSI_Keypad9` | 0x5C | 0x07:0x61 | Keypad9 | NumPad |
| `kVK_JIS_Yen` | 0x5D | 0x07:0x89 | KeyboardInternational3 | - |
| `kVK_JIS_Underscore` | 0x5E | 0x07:0x87 | KeyboardInternational1 | - |
| `kVK_JIS_KeypadComma` | 0x5F | 0x07:0x85 | KeypadComma | NumPad |
| `kVK_F5` | 0x60 | 0x07:0x3E | KeyboardF5 | Fn |
| `kVK_F6` | 0x61 | 0x07:0x3F | KeyboardF6 | Fn |
| `kVK_F7` | 0x62 | 0x07:0x40 | KeyboardF7 | Fn |
| `kVK_F3` | 0x63 | 0x07:0x3C | KeyboardF3 | Fn |
| `kVK_F8` | 0x64 | 0x07:0x41 | KeyboardF8 | Fn |
| `kVK_F9` | 0x65 | 0x07:0x42 | KeyboardF9 | Fn |
| `kVK_JIS_Eisu` | 0x66 | 0x07:0x91 | KeyboardLANG2 | - |
| `kVK_F11` | 0x67 | 0x07:0x44 | KeyboardF11 | Fn |
| `kVK_JIS_Kana` | 0x68 | 0x07:0x90 | KeyboardLANG1 | - |
| `kVK_F13` | 0x69 | 0x07:0x68 | KeyboardF13 | Fn |
| `kVK_F16` | 0x6A | 0x07:0x6B | KeyboardF16 | Fn |
| `kVK_F14` | 0x6B | 0x07:0x69 | KeyboardF14 | Fn |
| `kVK_F10` | 0x6D | 0x07:0x43 | KeyboardF10 | Fn |
| `kVK_ContextualMenu` | 0x6E | 0x07:0x65 | KeyboardApplication | - |
| `kVK_F12` | 0x6F | 0x07:0x45 | KeyboardF12 | Fn |
| `kVK_F15` | 0x71 | 0x07:0x6A | KeyboardF15 | Fn |
| `kVK_Help` | 0x72 | 0x07:0x49 | KeyboardInsert | Fn |
| `kVK_Home` | 0x73 | 0x07:0x4A | KeyboardHome | Fn |
| `kVK_PageUp` | 0x74 | 0x07:0x4B | KeyboardPageUp | Fn |
| `kVK_ForwardDelete` | 0x75 | 0x07:0x4C | KeyboardDeleteForward | Fn |
| `kVK_F4` | 0x76 | 0x07:0x3D | KeyboardF4 | Fn |
| `kVK_End` | 0x77 | 0x07:0x4D | KeyboardEnd | Fn |
| `kVK_F2` | 0x78 | 0x07:0x3B | KeyboardF2 | Fn |
| `kVK_PageDown` | 0x79 | 0x07:0x4E | KeyboardPageDown | Fn |
| `kVK_F1` | 0x7A | 0x07:0x3A | KeyboardF1 | Fn |
| `kVK_LeftArrow` | 0x7B | 0x07:0x50 | KeyboardLeftArrow | Fn+NumPad |
| `kVK_RightArrow` | 0x7C | 0x07:0x4F | KeyboardRightArrow | Fn+NumPad |
| `kVK_DownArrow` | 0x7D | 0x07:0x51 | KeyboardDownArrow | Fn+NumPad |
| `kVK_UpArrow` | 0x7E | 0x07:0x52 | KeyboardUpArrow | Fn+NumPad |

---

## Appendix B. Owner decisions (2026-12-09)

The owner's decision list that this document cites as "owner decision N". It is recorded here so that every reference resolves inside the repository; it is unrelated to the numbered decisions of `docs/architecture/decisions.md`. Items 1–8 were given before this specification was written, items 9–12 (round 2) after its design review.

1. Licensing: Flowbar's input helper `FlowbarInput` (GPL-2.0-only; its `main.mm` is derived from Deskflow) is rewritten clean-room inside Muster under Apache-2.0. Nobody who writes the input specification or the input shim opens `Sources/FlowbarInput/` or Deskflow sources, or reads reports derived from them. The specification comes from Flowbar's MIT Swift side (the IPC expectations of `DeskInputBridge.swift`, `UniversalController`, tests) and Apple's public documentation. Logic (edge crossing, arbitration, key and modifier tables) lives in Shared Rust; the macOS shim only captures and injects. No Deskflow NOTICE or LICENSES text is shipped.
2. Flowbar is retired once Muster covers Universal Control and Displays (Flowbar's MLLM gateway stays in Flowbar and is out of scope). There is no wire interoperation with Flowbar's TCP protocol.
3. Transport: Muster's paired-device QUIC PeerLink and roster. No Flowbar TCP port 24804, no pairing code, no coordinator setting typed by the user.
4. Menu bar: an all-in-one panel (sessions that need you or are working, device presence, keyboard and mouse sharing, display brightness); the main window and the Dock icon stay; the menu bar icon can be turned off in Settings; Muster.app launches at login.
5. Membership and authorization: Macs are added to the desk one by one from the paired roster. Each target Mac holds a new receiver-owned "desk" grant (keyboard and mouse, and clipboard, granted separately), revocable at any time. A locked Mac accepts only pointer entry (cursor placement), never typing.
6. Brightness: migrate DisplayServices, DDC and the gamma fallback, per-display sliders, desk-wide dim and restore, and display disconnect and reconnect. DDC pauses during lock, unlock and wake, and while a Locked Use privacy cover is up. No 1 s Auto-sync polling.
7. Flowbar's Swift code is MIT, "Copyright (c) 2026 Sheng". Ported logic carries an MIT notice in `docs/third-party` (precedent: `docs/third-party/orca-MIT.txt`; the notice is `docs/third-party/flowbar-MIT.txt`) unless the owner relicenses.
8. ADR numbers start at 0417 (0409, 0411, 0412, 0415 and 0416 were held by in-flight branches).

Round 2, after the design review:

9. Secure Input: keep the design. While Secure Event Input is on at the source, its edges are solid and the pointer stays home (R133 stands; this deliberately differs from Flowbar commit b6b9af0).
10. Remote versus a desk visitor: Remote MAY replace a desk visitor. A Remote host offer with REPLACE on a seat held by a desk visitor revokes the visitor first (release all held input, Revoke reason `REMOTE_CONTROLLED`) and only then lets the Remote engine bind; a desk visitor never replaces Remote.
11. Release chord: only ⌃⌥⇧X (the Muster Remote release chord). ⌃⌥⌘Esc is not a release chord (OPEN-6 resolved: one default chord).
12. Design approved. The remaining defaults are accepted as designed: new member rights on, off, off (input, clipboard, displays); relay sharing off by default; no desk-wide Pause in v1 (the chord stops sharing, Resume restarts it); Dim All includes this Mac; Quit leaves sharing and software dims running (⌥ turns it into Pause Sharing and Quit); failed turns count as "needs you" until dismissed; Keep Awake on at login; no brightness Auto-sync; File › New Window is removed; the update deferral bound is 5 min; two locked Macs have no destination for each other; the menu copy is "Shared Macs" (zh-Hans `共享的 Mac`).
