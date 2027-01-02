# Paired Agent acceptance

Run this harness when changing session identity, workspace lookup, routing, delivery, AX interaction, or conversation rendering. Use the installed viewer and host. Run the hardware cases again before promoting a build that changes their path.

## Setup and evidence

1. Choose a paired viewer and target. Record their device IDs, installed versions and daemon commits. Confirm the intended host is reachable through the viewer's installed Muster CLI. For phone-only steps record the phone's build and the operator's visible result.
2. Get permission for real application writes. Use only newly created test conversations in a unique test directory. Label two native conversations A and B, capture their distinct IDs and provider, and verify their directory and marker before writing. Use separate conversations for Codex Desktop, Claude Desktop, their chat modes, Orca and CLI.
3. Keep a private results file outside the checkout. For every row record case, time, viewer, host, build, provider, session ID, operation ID, expected marker, actual host effect and viewer result. Mark PASS, FAIL, BLOCKED (include the observed prerequisite), PARTIAL (name the missing effect), or NOT RUN. Record the first failed step, then continue independent cases.
4. Never infer delivery from a sent request. On timeout, read the original operation status and history. Never repeat an uncertain write under a new ID. Keep transcripts, real identities and device logs outside public fixtures. Do not change scopes, allowlists, locked-use settings or account configuration. Close only this run's temporary windows and terminals.

## CLI workspace regression

On the build host run `cargo test --locked -p musterd --test worktree_preview` from `src/muster` in the authorized build checkout. For installed E2E, run the following from the repository root on the respective machines. Set `QA_PARENT` to an existing scratch directory, `FIXTURE_JSON` and `EVIDENCE` to fresh private paths and `TARGET` to the host's paired identity. Transfer only the fixture JSON to the viewer using the existing device channel.

```sh
# Host
python3 tests/harness/agent_workspace.py prepare "$QA_PARENT" > "$FIXTURE_JSON"
# Paired Mac viewer
python3 tests/harness/agent_workspace.py run "$TARGET" "$FIXTURE_JSON" "$EVIDENCE"
```

The runner creates one session, checks its ID and directory, sends a unique marker, polls for the exact assistant reply and delivery status, then reads the directory, file bytes, commit hash and diff under that same ID. A nonzero exit fails the case. To recheck the same ID after a daemon update, run `python3 tests/harness/agent_workspace.py verify-existing "$TARGET" "$EVIDENCE"`. This reads the original provider reply and fixture through the recorded host and session. Keep the fixture until the second viewer has read it. On a physical iPhone open that exact session under the target host, verify the first marker, send a fresh marker and confirm the second reply on the phone and in history read by the Mac viewer. Reopen the same conversation and verify both turns remain. If a host lacks a supported native provider, record the returned reason and continue its supported cases.

### Experimental GPUI viewer on Mac

Use the completed CLI regression's private JSONL as `EVIDENCE` and a host
fixture created directly under `/private/tmp`. Close the experimental viewer.
From `src/native/gpui`, build the test with `cargo +1.101.0 test --locked --no-run`.
Run the resulting test executable from internal storage. Set `GPUI_TEST` to
its path. The default check opens the exact remote session in a headless
GPUI window and verifies its provider, directory and original reply. It
requires the Files control, filters the directory and verifies the exact
file bytes. It filters Git history, opens the recorded commit, checks the
added line, then returns to the same conversation and checks its editor.
Record this separately from the read-only RPC check above.

```sh
MUSTER_GPUI_PAIRED_EVIDENCE="$EVIDENCE" MUSTER_GPUI_ALLOW_SEND= \
  "$GPUI_TEST" --ignored --nocapture paired_workspace_through_gpui
```

Only with approval for a second synthetic provider turn, repeat the command
with `MUSTER_GPUI_ALLOW_SEND=once`. The test requires an empty editor and
reserves a private sibling report with extension `.gpui.jsonl` before clicking
Send. It checks the draft receipt, the exact new reply and the cleared editor.
Keep that report even on timeout. Check the recorded operation and the single
matching user and assistant turns independently on the host and viewer. This
case covers CLI delivery. Native Accessibility and phone checks remain separate.

## Native Accessibility cases

Start the paired native transcript and routing checks from the viewing Mac. Use the host fixture from the preceding case and a separate evidence file per provider.

```sh
python3 tests/harness/ax_sessions.py "$TARGET" codex "$FIXTURE_JSON" "$CODEX_AX_EVIDENCE"
python3 tests/harness/ax_sessions.py "$TARGET" claude "$FIXTURE_JSON" "$CLAUDE_AX_EVIDENCE"
```

Codex and Claude may require a project the native app already lists. In that case append `--registered-project "$PROJECT_ON_HOST"` to the corresponding command. This creates two new text-only conversations in that project; it does not open an existing conversation or request file access. If no suitable registered project exists, record BLOCKED and have the operator select a dedicated project through the app.

The runner creates A and B through the desktop creation RPC, checks their native identities and first turns, then sends to A and checks that B never received its marker. Observe the native window before and after the return send to verify focus restoration. No automated transcript check can establish window focus.

Run each applicable row in both native Code apps through the Mac viewer. Repeat sending, history and a supported interaction from the physical phone. Select the native desktop provider in Muster. Record the host's native transcript, UI or target-side AX evidence independently of the viewer. A CLI reply cannot satisfy an AX row.

| Case | Agent or operator actions | Required evidence |
| --- | --- | --- |
| AX-01 Attach and observe | Attach to A. Open B in the same application, then attach back to A. Check visible and background states. | Exact IDs, displayed session, idle/running transitions. Neither session acquires the other's history. |
| AX-02 Idle send | Send a unique prompt to idle A asking for a single fresh token. | One user turn in A, assistant's exact reply, original delivery result, matching viewer history. B has no token. |
| AX-03 Navigate and restore | Show B on the host, send to A by its known ID, then inspect both histories and the host's selected row. Test a sidebar row that requires expansion when available. | Host selected the intended A, only A received the token; record whether the prior B selection was restored where promised. |
| AX-04 Running send and queue | Start a benign multi-paragraph reply in A. Observe running before sending a second marker. In Codex inspect the queued message while still running, then allow it to finish. In Claude record the specific supported running-send behavior. | Queue card or provider acknowledgment, ordered transcript with each marker once, no extra sends. If the first turn finishes early, repeat in a new fixture. |
| AX-05 Stop | Start a separate long text-only turn. After seeing running in both places, press Stop once from the viewer. | The intended host turn ends as interrupted, streaming ceases, controls become idle, a subsequent short turn in A works. |
| AX-06 Multi-page question | In dedicated Claude Code A request a two-question form with two benign choices per page. Wait for actual structured controls. Select the first answer, Next, second answer, Submit from Muster. | Both question IDs and selected option IDs match what Claude received. The interaction resolves once; the model continues. Plain-text questions do not qualify. |
| AX-07 Approval | In a test configuration already capable of showing approvals, request a harmless read of the fixture. Respond once to its actual approval card. | The matching interaction resolves, the target reports the chosen outcome and an unrelated pending action is untouched. No grant changes. |
| AX-08 Refresh and history | While streaming, refresh or reopen the same A in a second viewer. Collapse and expand reasoning, read earlier messages and return to the current turn. | No alternating empty transcript, correct session and append order, reasoning initially collapsed and manual disclosure retained on refresh. |
| AX-09 Chat and Orca | In dedicated ChatGPT and Claude chats send a fresh token each. In a dedicated Orca instance test available creation, navigation, send, stop and history. | Separate app and provider receipts for each action. Record missing app, unsupported action or absent binding individually. |
| AX-10 Locked Use | With operator consent, the operator puts ChatGPT in front and locks the test target. From the iPhone send once to a dedicated Codex Desktop session. | Match the original operation, native preparation ready, the exact target reply, cover and relock. Record user-presence timeout/denial independently. |

For window variants, scan comparison and the full consented write matrix, follow the individual rows in [ADR 0006](../../docs/adr/archive/0343-snapshot-first-accessibility-engine.md#pending-device-checks). Record a blocked action when the installed app has no usable native window. Inspect bindings read-only before proceeding; never redirect a failed action into a personal conversation.

### Executing AX actions from the paired Mac

If native creation fails, keep that result. Have the operator create and label dedicated conversations in the native apps. Run the controls separately against an exact ID and marker that appear together in provider history. The following commands take the observed marker verbatim, including any punctuation or backticks in the provider transcript.

```sh
python3 tests/harness/ax_control.py "$TARGET" codex "$SESSION" "$QA_INITIAL_PROMPT" idle "$IDLE_EVIDENCE"
python3 tests/harness/ax_control.py "$TARGET" codex "$SESSION" "$QA_INITIAL_PROMPT" queue "$QUEUE_EVIDENCE"
python3 tests/harness/ax_control.py "$TARGET" codex "$SESSION" "$QA_INITIAL_PROMPT" stop "$STOP_EVIDENCE"
python3 tests/harness/ax_control.py "$TARGET" claude "$CLAUDE_SESSION" "$CLAUDE_MARKER" questions "$CARD_EVIDENCE"
```

The questions case leaves the confirmed card pending for the operator. Record the mobile selection, host receipt and provider response before marking the case passed. A direct RPC response and an actual phone action are separate runs.

Use the installed helper in the viewer. Keep a separate `agent-watch` open for the verified session throughout the case. Write its output to a private file. Capture the pending event before answering; a stale or absent card blocks that case. Close the watcher after collecting the receipt.

```sh
CLI=/Applications/Muster.app/Contents/Helpers/muster
"$CLI" --target "$TARGET" agent-watch "$SESSION" > "$WATCH_LOG"
```

In a second shell in `tests/harness`, use the Python RPC helper below. Set environment variables to the host, verified dedicated native session ID and **exact initial user prompt** from this run. Keep one operation UUID per logical action. This guard applies to operator-created fixtures as well. If two sessions match, select neither until the ambiguity is resolved.

```python
import os, uuid
from agent_workspace import rpc

target, sid = os.environ["TARGET"], os.environ["SESSION"]
def call(method, **args):
    return rpc(target, method, {"session": sid, **args})

history = call("agent_messages", tail=100)["messages"]
assert any(m["role"] == "user" and m["text"].strip() == os.environ["QA_INITIAL_PROMPT"]
           for m in history)
turn = dict(op_id=str(uuid.uuid4()), text="Reply with only " + os.environ["QA_REPLY_TOKEN"])
result = call("agent_send", **turn)
receipt = call("agent_send_status", **turn)
```

For AX-02 on a tabbed Codex desktop, use the primary conversation tab of dedicated session A. From the paired viewer send one fresh token request. Require one user turn, the matching provider reply and an empty search for the token in dedicated session B. If delivery is rejected before drafting, record the operation ID and compare the target AX trace's session match, raw candidate count and resolved composer count. Do not retry until the original operation has a definite outcome.

For AX-04/05, start a text-only multi-paragraph response. Wait for `state=running` on the watcher. For a queued message send a second unique marker with its own UUID and collect the queue and ordered provider history. For Stop use `call("agent_interrupt", op_id=str(uuid.uuid4()))` once while that test's turn is running. Record the interrupted outcome and a subsequent short reply.

A provider queue can drain between two viewer events. If the second reply is visible but its queue card is missing, on the host match the exact second send UUID to both `native preparation ready` and `confirmed by ComposerQueue` in `~/Library/Logs/Muster/musterd.log`. For Stop, match the original interrupt UUID to the applied ledger entry. In the dedicated native Codex transcript find the exact test prompt, take its active `turn_id`, and require a subsequent `turn_aborted` with that ID and reason `interrupted`. Record the follow-up turn independently. Preserve an unsent draft if a local-input guard fires.

For AX-06/07, keep the actual interaction ID from this session's watcher. For questions build `answers` from the observed question IDs and the IDs of the selected harmless options, then issue `call("agent_respond", op_id=str(uuid.uuid4()), interaction=card["id"], answers=answers)`. For a test approval use the returned option string in `option`. Do not invent IDs, approve unrelated requests or reuse an unresolved card. Inspect both native app and watcher for the effect. An operation that ran the page actions without observing provider receipt is PARTIAL; record the missing result.

## Cross-device physical checks

For each supported viewer/host pair use a dedicated native text window. Confirm video by a target-generated changing marker. Move the pointer out and back, activate another viewer-side window, click once into the remote surface, type a fresh marker and save. Confirm one click, exact text in the saved host file, keyboard recapture and continued video. Repeat for IME composition, Cmd/Ctrl, arrows, single tap versus hold/repeat, explicit and automatic release, second-display pointer bounds, and view-only input suppression. Use existing permissions and only the dedicated board. In a separate observation record disconnect initiator and last frame if the viewer unexpectedly returns to Connect. Report each gesture and host independently. Follow [ADR 0016](../../docs/adr/0016-remote-desktop.md).

For every host also check terminal create/input/output/close and project file/Git previews. Record iPhone-as-viewer results separately for each desktop. Mark each unavailable capability explicitly. Physical keystrokes, phone UI, provider effects and protocol playback are separate evidence.

### Physical iPhone through Xcode Device Hub

Select the wired phone in Device Hub. Check the model and the installed Muster build. Drive the actual phone screen from the Mac. Disable any concurrent runner on the same fixture before sending. Keep the run's evidence private.

Without the Device Hub window, `src/native/apple/MusterApp/scripts/ios-remote-debug.py` gives the same screen and touches from a shell: full-screen screenshots, the accessibility tree, taps, typing and swipes on the installed app (ADR 0001). It needs the phone connected and unlocked when the runner starts.

**PHONE-AGENT.** Use the successful CLI workspace run above. Read the session ID, fixture directory and first reply from its evidence. From a second paired viewer call `agent_messages` with that ID and confirm the first assistant reply is present and the new marker is absent. In the phone's Agents list select the host and search for the unique directory suffix. If the first page says **No matches** and offers **Search more conversations**, continue until the expected row appears or all pages are exhausted. Check the host, provider, directory and old assistant reply before typing. In the empty composer enter “Reply only” followed by the new marker. With an IME, commit the candidate and read the complete draft on the phone. Tap Send once. After the reply, go back to Recent and reopen the same row. Require both completed assistant replies on screen. Read the original session ID from the second viewer again. Require precisely one new user turn and one assistant turn equal to the new marker. On timeout inspect that history before considering a retry.

**PHONE-REMOTE.** Prepare a dedicated native test window on each target with a text field, a Verify button and a result label. Give each run and host a distinct marker. On Verify the fixture must record the input, increment its counter and display the received value. Position the controls near the top left of the captured display so they fit on a portrait phone. Start with an empty field and a counter of zero.

1. On the actual phone select Remote, choose the exact host, tap Connect and identify the dedicated window in the decoded video.
2. Tap its field, tap Keyboard, enter the assigned marker, check it in the phone's text field and tap Send once. Locate Verify in the current video frame because opening the keyboard panel moves the image.
3. Tap Verify once and observe the field and result change on the phone. Independently read the host fixture's receipt. Require the exact marker, a counter of one and the corresponding result label. Record any clipped phone text separately from the full host receipt.
4. Disconnect before selecting another target. Repeat with a different marker. Close only the run's fixtures and restore Device Hub's previous keyboard capture setting. Record hardware keyboard capture, window re-entry and long-duration stability as separate cases.
