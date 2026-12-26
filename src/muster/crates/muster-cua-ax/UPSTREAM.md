# Cua Driver sources

`src/ax/{batch,bindings,enablement,menu_reads,responsiveness}.rs` come from
[trycua/cua](https://github.com/trycua/cua), directory
`libs/cua-driver/rust/crates/platform-macos/src/ax`, at commit
`20da509ff4deb66cd95c7201303bb80aeac09ce3` (Cua Driver 0.86.0). They are MIT
licensed; the notice is in `docs/third-party/cua-MIT.txt` and ships in the app
bundle.

- `upstream.sha256` holds the digest of each upstream file at that commit.
- `upstream.patch` holds every change Muster made to them.
- `scripts/check-cua-upstream.sh` takes the patch off the files here and
  compares the result with the digests, so an edit that is not in the patch
  fails. `cargo test -p muster-cua-ax` runs it.

## Changes

| File | Change | Why |
| --- | --- | --- |
| `batch.rs` | `Focused` joins the attributes; `value`, `Reply` and `copy_multiple` are visible to `facade` | A snapshot shows the focused element, and asks for 11 attributes instead of upstream's 18 |
| `bindings.rs` | Strings are read as UTF-16, with U+FFFD for an unpaired surrogate; an action list may hold something that is not a string | CFString's UTF-8 conversion panics on text an app cut inside a surrogate pair |
| `enablement.rs` | `is_chromium_family` is visible to `facade` | An app upstream does not know as Chromium is asked for its web content as the native backend asks |
| `enablement.rs` | `page_may_come` and its test | A window without a page is called incomplete only while a page may still come |

`menu_reads.rs` and `responsiveness.rs` are unchanged. `src/shim.rs` is reduced
from upstream's `apps` and `browser::platform`; `src/ax/mod.rs` and
`src/ax/facade.rs` are Muster's.

## What is left out

Only the Accessibility core is here. The rest of the driver (its MCP server,
recording, screenshots, pointer and keyboard input, window raising, the agent
cursor and the Swift packages) is not: Muster has its own agent, permission
and scheduling layers, and the AX agent works in the background only. ADR 0024
says why the whole crate is not a dependency.

The upstream files keep code for callers Muster does not have. `src/ax/mod.rs`
makes every window raise in them fail before it reaches an app, and nothing
outside `src/ax` can name them: the crate exports `facade` only.

## Updating

1. Run `scripts/check-cua-upstream.sh`: an unrecorded edit would be lost
   below. Check out the new upstream commit and read what changed in the five
   files.
2. Copy them over, apply `upstream.patch`, and resolve what no longer applies.
3. Write both files again:

   ```sh
   up=<checkout>/libs/cua-driver/rust/crates/platform-macos/src/ax
   (cd "$up" && shasum -a 256 batch.rs bindings.rs enablement.rs \
     menu_reads.rs responsiveness.rs) > upstream.sha256
   for f in batch bindings enablement menu_reads responsiveness; do
     diff -u --label a/$f.rs --label b/$f.rs "$up/$f.rs" "src/ax/$f.rs"
   done > upstream.patch
   ```

4. Change the commit above, run `cargo test -p muster-cua-ax`,
   `scripts/check-cua-upstream.sh` and the harness in
   `tests/harness/ax_backend`.
