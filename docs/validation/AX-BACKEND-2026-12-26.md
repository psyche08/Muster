# AX agent backends: Cua and native compared — 2026-12-26

What ran: the two backends of the AX agent
([ADR 0024](../adr/0024-add-ons.md) §4) on the same three fixture apps, and
the `muster ax` commands through a development daemon. This is a runtime
record of the backends only. It is not a signing, installation or release
record: no installed Muster was changed.

## Result

- The Cua backend passed every case the native one passed, and more: 279 of
  309 against 153 of 207. The native backend could not run most Chromium
  cases, because it never sees a page there.
- Warm reads cost the same: within 3 % in all three apps.
- `auto`, the default, is therefore Cua. The native backend stays, as the
  switch `muster debug ax-backend native` and as the automatic fallback.

## Environment

- One Apple silicon Mac (Apple M1 Max), macOS 27.3, in daily use meanwhile.
- Upstream: trycua/cua at `20da509ff4deb66cd95c7201303bb80aeac09ce3`.
- Release build of the driver `ax_backend`, which calls the platform adapter
  directly; `tests/harness/ax_backend` with 3 rounds, each with a new app
  process and a new driver process per backend.
- An AppKit fixture, Electron 35.1.3 and Chrome for Testing 145.0.7632.6 with
  a new profile, all in the background behind other windows.
- What happened is judged by the apps' own logs, not by Accessibility.

## Cases

Passed of run, over three rounds. Cases not listed passed in every round with
both backends: the whole tree, an iframe, contents added by a press, secure
text (flagged, no value, not settable), a press exactly once, a checkbox, a
disabled button, focus reaching the field, text with accents, Chinese, emoji
and line breaks reaching the app, a replaced control noticed and not pressed
through its old reference, a stopped app (refused in time, and a write that
landed never reported as not made), a write the app takes only after the
backend gave up (made once, reported `unknown`), and the foreground never
taken.

| App | Case | Native | Cua |
| --- | --- | --- | --- |
| AppKit | Slider takes a number, and reads back | 0/3 | 3/3 |
| AppKit | A closed menu is not asked for its items | 0/3 | 3/3 |
| AppKit | One slow element does not hide the rest | 0/3 | 3/3 |
| AppKit | Backspace reaches the background app | 0/3 | 0/3 |
| Electron | Name, notes, rich text and number read back after a write | 0/3 each | 3/3 each |
| Electron | A slider refuses words, and the outcome says so | 0/3 | 3/3 |
| Electron | The app names the field it focused | 0/3 | 0/3 |
| Electron | Slider takes a number, and reads back | 0/3 | 0/3 |
| Electron | Backspace reaches the background app | 0/3 | 0/3 |
| Chromium | The page is in the tree | 0/3 | 3/3 |
| Chromium | All other cases but the next two | not run | 3/3 each |
| Chromium | Slider takes a number, and reads back | not run | 0/3 |
| Chromium | Backspace reaches the background app | not run | 0/3 |

- **Chromium page.** Chrome refuses `AXManualAccessibility`, so the native
  backend read 27 elements of browser chrome and called that complete. Cua
  read 187.
- **Read-back in Electron.** A covered window kept answering the native
  backend with the values from before its write, for as long as it was asked
  (1.5 s). With Cua the new value was there 2–14 ms after the app had it.
- **Slow element.** With one element that takes 1.15 s, native returned 21 of
  110 elements, Cua all of them.
- **Closed menu.** Native asked it for its items on every read. Real menus
  run app code on the app's main thread when asked.

What still fails does so with both backends:

- **A key to an app in the background** does not arrive. The outcome is
  `unknown`, as ADR 0006 has it, and never `applied`.
- **A web slider** ignores a written value. The outcome carries the value the
  slider still has, and says that it differs.
- **Electron in the background** does not name its focused element, so a key
  to it is refused before it is sent.

## Time

30 warm reads of one large window per backend, taking turns in one process,
with the Mac about 80 % idle:

| App | Elements | Native median / p95 | Cua median / p95 |
| --- | --- | --- | --- |
| AppKit | 831 | 78.4 / 83.6 ms | 79.8 / 83.7 ms |
| Electron | 1,250 | 102.9 / 112.9 ms | 105.5 / 111.2 ms |
| Chromium | 1,267 | 159.4 / 168.6 ms | 162.7 / 171.3 ms |

The Chromium page is there for the native backend only because Cua had asked
for it in the same process.

| First read of a new app (3 rounds) | Native | Cua |
| --- | --- | --- |
| AppKit | 61–95 ms | 60–66 ms |
| Electron | 371–376 ms | 122–260 ms |
| Chromium | 44–47 ms, without the page | 2.2 s, with the page |
| A stopped app is given up on after | 0.77 s | 1.0 s |

A write to a page field took 23–32 ms with Cua against under 1 ms, because it
waits for the value to read back.

## Through musterd

A debug build of `musterd` and `muster` in a state directory of its own, with
the network, agent, cloud and terminal services off, driving TextEdit on a
scratch file in the background:

- Snapshot, focus, a write with Chinese text and its read-back worked with
  each backend, and the app in front did not change.
- `muster debug ax-backend` switched at once in both directions. A reference
  taken before the switch was refused as stale. The setting survived a
  restart of the daemon.
- An op id used again for another write was refused.
- Terminal was refused, as with the native backend. While the screen was
  locked, every command was refused.
- The automatic fallback was run on the AppKit fixture with Cua's read made to
  fail and to panic (`fallback.py`): the native backend read the window, and
  each press on its elements landed once.

## Automated checks

- `cargo test --workspace`: 3,532 passed, 0 failed, 46 ignored. It ran with an
  empty `HOME`: the test
  `desktop_invites_phone_and_each_device_owns_its_policy` reads the owner's
  model gateway from the login keychain, as it did before this change, and
  otherwise waits for macOS to ask the owner.
- `cargo clippy --workspace --tests --examples -- -D warnings`, `cargo fmt`,
  the layer, translation, public-content and decision-record checks: clean.
- `scripts/check-cua-upstream.sh`: the vendored files are upstream's plus the
  recorded patch.
- `cargo check` for `aarch64-apple-ios` and `x86_64-pc-windows-gnu`: builds.
- Linux (aarch64, natively): the same clippy run is clean, and
  `cargo test --workspace` has 3,196 passed, 0 failed, 18 ignored.
- Release builds of `musterd`, `muster` and the driver; the first and last
  hold both backends.
- The Mac app, unsigned: it compiles and links, and the bundle has this
  `musterd` and Cua's license. The build was stopped at the remote desktop
  engines, which this change does not touch, so no complete app was made.
- Windows and the `ax-agent` add-on's own tests run in the pull request's CI,
  not here.

## Independent review

Four reviewers, each checked by a second, read the change, and a fifth read
the fixes. Every finding held and is fixed. The runs above are of the code
after both. The findings that changed behaviour:

- The owner's input during the checks before a write, or while its value was
  read back, went unnoticed in both backends. It now stops the write, or the
  next one.
- An element whose subrole could not be read was not taken for secure text,
  in either backend.
- One element that did not answer ended the snapshot.
- A Chromium page replaced while it was being brought up to date ended the
  snapshot. The window is now read once more, and what was read before stays
  the answer if that fails.
- Harness cases that could not fail: the foreground, the closed menu, the
  honesty of a key's outcome, and a write made twice. They were rewritten or
  replaced.

## Not verified

- The signed and installed app, its Accessibility grant and an update to it.
- A session of the `ax-agent` add-on with a real model.
- Windows that are minimized or on another Space, full-screen windows, and
  menus while they are open.
- Safari and other WebKit pages; Chromium browsers other than the one above.
- An Intel Mac, and macOS versions other than 27.3.
- Whether the foreground sampling would notice a fixture coming to the front:
  bringing one there on purpose would have taken the owner's.

## Going back

```sh
muster debug ax-backend native   # at once, kept over restarts
muster debug ax-backend status   # the backend in use, and any fallbacks
muster debug ax-backend auto     # this build's default again
```

No data changes with the backend. To remove Cua altogether, revert the change
that added `muster-cua-ax`; a stored setting is then ignored. A Chromium
browser the agent has read keeps its full accessibility tree until it quits.
