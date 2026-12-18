# ADR 0398: Calibrate the Windows Codex desktop send on a device

- Date: 2026-12-04
- Status: Superseded by [ADR 0005](../0005-desktop-writers.md) on 2026-12-18 (was: Accepted; send verified on a device with the CLI; AX-02 pending)
- Domain: desktop-send
- Related: continues [ADR 0384](0384-windows-codex-desktop-diagnosable-and-send-only.md) and [ADR 0281](0281-windows-codex-desktop-send.md); [ADR 0343](0343-snapshot-first-accessibility-engine.md), [ADR 0370](0370-paired-agent-acceptance-harness.md)

## Context

ADR 0384 made the Windows Codex desktop adapter name the stage where it
stops, added `muster debug ax-code`, and left device calibration pending. A
paired Mac still could not send to a Codex desktop thread on a Windows PC.

This ADR records that calibration. It used the owner's Windows PC, running
Codex package 26.1123.13983.0 with CLI 0.173.0-alpha.4.1. For the test, a
Windows build of this branch's `musterd.exe` and CLI was cross-built with
mingw-w64 and swapped into the installed release directory. The originals
were kept beside it. The GUI, services and other binaries stayed at the
installed release.

Two Codex threads were created for the test with the package's own
`codex.exe exec`, in empty scratch folders and with a read-only sandbox.
No other thread received a prompt. Every reading below is a count, a flag,
a control name the app shows in its own chrome, or a hash; no conversation
content was read beyond the test threads.

### What `ax-code` and UI Automation showed

- `muster debug ax-code` worked from a remote shell signed in as the
  console user. The CLI asks the local daemon, and the daemon runs in the
  console session, so the remote shell read the same counts as the console
  would. This answers step 9 of ADR 0384.
- It reported:
  - 1 verified process and 1 window;
  - a complete snapshot of 481–567 nodes in 38–57 ms;
  - 0 dialogs;
  - 1 top-level page whose address is the app's own page;
  - 1 enabled text box and 1 ProseMirror editor, on screen, in the thread
    layout, with a footer;
  - the composer found;
  - 1 Chat actions button, in a toolbar;
  - 0 enabled Send buttons while the composer was empty.
- The adapter's selectors still match this build:
  - The header toolbar is named "Chat toolbar". Its Chat actions button
    supports ExpandCollapse.
  - The "Chat actions" menu has a Copy item that supports ExpandCollapse.
    Copy's submenu has "Copy deeplink", which supports Invoke.
  - The composer is a ProseMirror editor inside `group/thread-scroll-layout`,
    under a `footer-…` element.
  - While the composer is empty, its primary footer button is
    "Start voice chat". Once it holds text, that button is replaced by an
    enabled "Send" that supports Invoke.
  - The page address is `app://-/index.html` with no thread in it, so the
    thread's link can only come from Copy deeplink.
  - No node in the window carries a thread id: none of 321 nodes had a UUID
    in its value, automation id, ARIA properties, help text or class name.
    Nothing is marked as the current thread either.

### Why sends failed

The sends were made one after another from a paired Mac. Each failure, once
fixed, revealed the next.

1. **The thread was still being drawn.** The `codex://` launch completes
   once Windows hands the link to the app, before the app has re-rendered
   the thread. The snapshot taken right after still held the previous
   header's Chat actions button. Expanding it failed with
   `0x80040201` (`UIA_E_ELEMENTNOTAVAILABLE`), and the user saw
   "Close any open Codex menu and retry when the chat is idle".
2. **A menu still looked open.** Another variant of the same race came
   next. On a later send, the second read of the thread's link (after the
   prompt was written) found the Chat actions button still reporting
   Expanded, a moment after Copy deeplink had been chosen. The adapter
   stopped with "the menu is already open". UI Automation, a few seconds
   later, showed the menu closed and the button collapsed.
3. **The prompt stayed behind.** That send had already written its prompt
   and stopped before pressing Send. Codex keeps a draft per thread, so the
   next send to the thread was refused: "Codex contains an existing draft".
4. **An empty composer read as a draft.** Through UI Automation, an empty
   composer's value is one line break. ADR 0281 refused any non-empty value
   as a draft. The same build records the line break in sent messages: 3405
   of the 3416 typed user messages in the owner's recent Codex sessions end
   with one. Only that count was taken from those sessions.
5. **The clipboard could not be borrowed.** The clipboard held a browser
   copy: HTML Format, Unicode text, two Chromium formats, and the locale and
   text that Windows synthesizes. ADR 0281 backed up only the text formats.
   It refused to borrow a clipboard that held anything else, so every send
   stopped at the thread link after the owner last copied from a browser or
   an Electron app.

## Decision

### Shared flow (`muster-agent::native_code_send`)

- After it asks the app to open the thread, `send` waits until the window
  shows that thread (`opened`):
  - It reads the thread's link every 150 ms for up to 4 s.
  - Only another thread's link is waited out. Any other stop the adapter
    reports, and any failed `Window::check`, ends the wait at once.
  - When the wait runs out it stops with "Codex did not open the selected
    thread; nothing submitted", as before.
  - The read after writing (`exact`) stays a single read.
- `blank(value)`: a value of only whitespace holds no draft. The draft
  check before writing uses it, and so does the Windows adapter's `write`.
- `Window::clear(editor, text)` takes back the prompt this send wrote:
  - It runs when any step after writing and before pressing Send stops.
    These steps are the second thread check, the Send button,
    the receipt source, the checks, and arming the receipt.
  - It never runs after the press.
  - It acts only while the composer still holds exactly the prompt. It
    requires the same process and window, but not the same input
    generation, because local input may be why the send stopped. A
    composer the owner has changed stays as it is.
  - When it fails, it logs one WARN line.
- `restorable_clipboard(formats)` decides which clipboard formats to copy
  before borrowing the clipboard, so that all of them can be put back:
  - It copies only formats whose data is a movable memory block:
    - text and locale;
    - SYLK, DIF, TIFF, pen data, RIFF and wave;
    - file lists;
    - DIBs;
    - every registered format. Windows requires memory for these, and they
      include an app's HTML, rich text and private data.
  - It copies both CF_DIB and CF_DIBV5. An app may place each one with its
    own pixels, for example a DIBV5 with transparency beside a plain DIB.
  - It skips a CF_BITMAP that is listed after a DIB. Windows lists the
    formats an app placed before the ones it synthesizes, and it makes the
    handle again from the DIB once the clipboard is back.
  - It refuses, so the clipboard is not borrowed and is left untouched,
    when it finds any of these:
    - a bitmap handle listed before any DIB, which the app placed;
    - metafiles;
    - a palette;
    - owner-display formats;
    - private-range and GDI-object formats.

### Windows adapter (`muster-platform/src/windows/code.rs`)

- Reading the thread's link first waits for a steady header. The Chat
  actions button must be the same element in two snapshots taken 200 ms
  apart. All of reading the link has a 4 s budget (`SETTLE`).
- While the thread is still being drawn, the adapter reads again. "Still
  being drawn" means:
  - a snapshot stopped because a node went away;
  - no Chat actions button is in a toolbar yet;
  - the button went away, is off screen, or is in a state other than
    collapsed or expanded.

  Each retry logs one INFO line with counts only:
  `codex desktop still re-rendering stage=<Stage> <detail>`. When the
  budget runs out, the last stop is reported as before.
- An Expand that fails because the button went away may have opened the
  menu. Before the next read, the adapter collapses the menu on a fresh
  header, and only if that header reports Expanded.
- A Chat actions menu found open is waited out within the same budget,
  because the menu this send just used may still be closing. If it stays
  open, the user sees "Close any open Codex menu and retry when the chat is
  idle", and one WARN line is logged.
- After choosing Copy deeplink, the adapter waits up to 1 s for the button
  to report collapsed.
- `write` uses `blank`.
- `clear` sets the composer to an allocated empty string. The windows
  crate's `BSTR::new()` and `BSTR::from("")` are null pointers, and
  Chromium's value provider refuses a null value. It then reads the
  composer again for up to 1 s, until the value is blank, and stops with a
  conflict if the prompt stayed.
- `muster debug ax-code` also reports:
  - whether the composer holds a draft;
  - how many formats the clipboard holds and whether each of them can be
    put back.

  It prints the data of neither. It reads the composer's value only to
  test whether it is blank, and reads the clipboard's list of formats but
  none of their data.
- `link_clipboard` changes:
  - It lists the formats and saves those that `restorable_clipboard` keeps.
  - It may copy up to 128 MiB, up from 4 MiB, so that a 4K screenshot's
    PNG and both DIBs fit.
  - It puts the clipboard back when local input happened during the copy,
    as long as the clipboard still holds the thread link, and then reports
    the interruption. Before, that input left the link on the clipboard and
    dropped the backup. Now that images, files and HTML are borrowed too,
    losing it would cost more. A clipboard that no longer holds the link
    holds the owner's own copy, and is left as it is.
  - `borrowable()` gives `ax-code` its clipboard line.

No selector changed, because the app's control names and structure still
match. ADR 0384's plan to move these selectors into a Shared Rust profile
remains open.

## Alternatives

- **Find the open thread without the clipboard.** The window exposes no
  thread id anywhere, and its page address is the app's home page. Titles
  repeat. Copy deeplink is still the only exact source.
- **Sleep a fixed time after the launch.** This is slower when the thread is
  already open, and it still races on a slow machine.
- **Retry the whole send in the daemon.** ADR 0281's ledger and receipt rules
  treat a send as one attempt. Waiting inside the thread checks keeps it one
  attempt.
- **Leave a prompt that was written but not sent for the owner.** The owner
  did not write it, and Codex would keep it as a draft that blocks every
  later send to the thread.
- **Copy GDI and metafile formats with `OleDuplicateData`.** Their handles
  need their own release, and they are rare on a clipboard. Refusing them
  keeps the clipboard untouched.

## Consequences

- A paired client can send a prompt to a Codex desktop thread on Windows
  with the current Codex build, including when Codex showed another thread
  and when the clipboard holds a browser copy. A send takes about 4–6 s.
  While it runs, the Chat actions menu briefly opens on the PC.
- A send that stops before pressing Send no longer leaves its prompt in the
  composer.
- The owner's clipboard is put back as it was in common cases. It is left
  untouched, and the send stops, when the clipboard holds handles that
  cannot be put back or more than 128 MiB of data. A copy made by another
  app, or by the owner, before the link is read back stays on the
  clipboard in place of the backup, as before.
- Unchanged from ADR 0384:
  - Windows Codex threads take only prompts and files.
  - Stop, answers, inspection, organization and desktop session creation
    remain unimplemented on Windows.

## Verification

### Source and tests

- New and changed tests:
  - `native_code_send`:
    - `the_previous_thread_is_waited_out_after_opening_the_selected_one`;
    - `a_thread_that_never_opens_is_refused_after_the_wait`;
    - `a_blank_composer_holds_no_draft`;
    - `the_clipboard_is_borrowed_only_when_all_of_it_can_be_put_back`;
    - `target_change_or_user_input_stops_submission`, which now also checks
      that the prompt is taken back.
  - `code` (Windows, ignored, run on a device):
    `a_written_prompt_is_taken_back_out_of_the_composer` writes a prompt into
    the open Codex thread's composer, calls `clear`, and reads the composer
    back.
  - `link_clipboard` (Windows):
    - `copies_memory_formats_and_refuses_handles`;
    - `restores_text_on_private_window_station`. This test now restores a
      registered format byte for byte, and refuses a private-range format
      before anything is copied.
- `cargo test -p muster-agent -p muster-platform --no-fail-fast` on macOS
  passed.
- The Windows `muster-platform` test binary was cross-built and run on the
  Windows PC with `link_clipboard --include-ignored`. Both tests passed,
  including the private window station test, which never opens the
  interactive clipboard.
- `cargo check --tests` and `cargo clippy --tests` passed for
  `x86_64-pc-windows-gnu` on `muster-platform` and `muster-agent`. Clippy
  reports no warning in the lines this change adds. One remaining warning,
  in `submit_control`, predates it.
- `rustfmt --edition 2024 --check` is clean for the changed files.

### Device

The device ran this branch's `musterd` and CLI.

- From the paired Mac, `muster --target <device> send` was used against the
  first test thread:
  - Before the fixes, it failed at the stages listed under Context, in that
    order.
  - After them, the send returned `ok`, and the daemon's ledger recorded the
    send as `applied`. The assistant's reply appeared in the thread's
    history on the Mac.
- Three sends alternated between the first and a second test thread, so
  that Codex had to switch threads each time:
  - Each returned `ok` within 4–6 s.
  - On the first switch, the log shows the re-render retry (`0 Chat actions
    buttons in a toolbar`) and then success.
- The clipboard's fingerprint was taken before and after those three sends:
  the format ids, sizes, and SHA-256 of each memory format. It was identical,
  with HTML and Chromium formats present.
- The delivered user message ends with one line break, like the owner's
  typed messages.
- An adversarial review of the first version of this change found four
  problems, which were fixed before the PR:
  - `clear` passed a null BSTR, which Chromium's value provider rejects
    with `E_INVALIDARG` according to its source;
  - only the first DIB format was copied;
  - local input during the copy left the link on the clipboard;
  - ADR 0384 counted AX-02 as run.

  The final build was then installed and checked again:
  - Two sends that switched threads (first test thread, then second)
    returned `ok` in 4 s and 5 s.
  - The device test `a_written_prompt_is_taken_back_out_of_the_composer`
    passed against the current Codex build. The prompt was written, taken
    back, and the composer read blank.
  - `link_clipboard --include-ignored` passed again (2/2).
  - `ax-code`, run from a remote shell, reported `composer: found, no
    draft` and `clipboard: 7 formats; each can be put back`.

### Not verified

- The Mac and phone hiding Stop, cards, model choice, organization and
  completion for a Windows host's Codex thread (ADR 0384 step 5). The
  installed Mac client predates ADR 0384.
- The packaged `codex.exe` running Muster-run CLI sessions, side chat and
  composer predictions (ADR 0384 steps 6–8).
- `clear` inside a real send that stopped after writing. It was tested on
  the device on its own. The old null-BSTR call was not run there, so its
  failure is known only from Chromium's source.
- The collapse after a failed Expand, on a device: that path did not run
  once the header was waited for.
- On a device:
  - a menu the owner opened;
  - an image or file list on the clipboard;
  - local input during the copy.
- A packaged Windows release with these changes. Only `musterd` and the CLI
  were swapped in, for the test.
- The paired acceptance harness case AX-02 (ADR 0370). The idle send was
  run with the CLI instead.

### Paired desktop verification, 2026-12-04

The paired send-only AX-02 scenario passed on an installed Windows host using two pre-existing disposable native threads. The bound operation was applied once, its exact reply appeared on the target and the control thread had no marker. Native thread creation on Windows remains unsupported.
