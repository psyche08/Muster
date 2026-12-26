# AX backend comparison

Runs the same cases against both backends of the AX agent
([ADR 0024](../../../docs/adr/0024-add-ons.md) §4) in three apps it starts
itself: a small AppKit app, Electron and Chromium. Run it when changing
`muster-cua-ax`, `muster-platform/src/macos/{cua_ax,ax_agent}.rs` or the Cua
sources, and before changing the default backend.

The screen must stay unlocked: behind the lock screen Accessibility shows no
windows, so the harness drops a round the lock cut into and stops.

It works in the background. It starts each app without activating it, acts
only on that process, never presses the pop-up button (its menu would take
the pointer) and quits what it started. The terminal it runs in needs
Accessibility.

What an app did is judged by what the app itself wrote down: the AppKit app
and the page keep a log of clicks, values, focus and keys, which `run.py`
reads from a file or over loopback. Accessibility answers are judged against
it, never the other way round. Which app is in front comes from Launch
Services, sampled through each run. No case brings a fixture to the front on
purpose, so that this sampling notices one is not itself tested.

```sh
cd src/muster
cargo build --release -p muster-platform --example ax_backend
cd ../../tests/harness/ax_backend
./build_native.sh <new-directory>
python3 run.py --driver "$CARGO_TARGET_DIR/release/examples/ax_backend" \
  --native <new-directory>/AXFixture.app \
  --electron <Electron.app> --chromium <Chromium.app> \
  --rounds 3 --samples 20 --out evidence.json
```

`--electron` and `--chromium` take apps already on the disk; the harness
downloads nothing. Chromium runs with a new profile. Give one kind only to
run it alone. `--rounds 0` measures only, `--samples 0` checks only.

`python3 fallback.py <new-directory>/AXFixture.app` checks the automatic
fallback: it makes Cua's read fail, then panic, on the AppKit app's real
window, and acts on the elements the native backend read instead.

The timing part reads one large window with the backends taking turns in one
process, so both read the same tree. A page's contents are there for the
native backend only because the Cua one asked for them first; the functional
rounds, which start a new app for each backend, show what each one sees on
its own.

The last recorded results are in
[AX-BACKEND-2026-12-26](../../../docs/validation/AX-BACKEND-2026-12-26.md).
