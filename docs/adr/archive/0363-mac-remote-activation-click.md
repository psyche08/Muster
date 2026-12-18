# ADR 0363: Deliver the macOS viewer's activation click to the remote surface

- Date: 2026-12-02
- Status: Superseded by [ADR 0016](../0016-remote-desktop.md) on 2026-12-18 (was: Accepted)
- Domain: remote-desktop
- Related: [0349](0349-remote-key-forwarding-and-input-capture.md), [0362](0362-fresh-private-capture-launch-connection.md)

## Context

In an AppKit fixture, moving out of the controlling view and back while its window stayed key preserved button and key delivery. Making a second window key released capture. The remote surface declined the first click used to reactivate its window, so its mouse-down handler could not recapture the keyboard on that click.

## Decision

Accept the activation click while a pointer action is attached. The existing mouse-down handler requests capture and forwards the click. Hovering over a released view has no effect. Keyboard capture still requires its grant and an active key window.

## Alternatives

Reacquiring on mouse entry could capture keys when the user only intended to move the pointer. Reconnecting would discard an otherwise healthy video session.

## Consequences

A controlling viewer can click back into the remote content after changing windows. AppKit focus and pointer input remain local to the native view.

## Verification

Exercise a key window, a second window, return clicks, and key delivery on macOS. Check the activation-click decision with and without an attached pointer action. Distinguish native event tests from paired host input and physical interaction in the installed app.


On macOS, an app-local two-window fixture compiled from the remote surface recorded a button down/up and B down/up after pointer return with the window key. On deactivation, the original surface declined the activation click. The updated surface accepted it and delivered the button and B transitions after the window regained focus. The fixture used synthetic AppKit events and a local event monitor.

The integrated macOS 1.3.1 (150) application at `b3391daf` includes `cf35965f`. All 21 targeted AppKit transcript and remote keyboard tests passed. Three Mac installations passed recursive signature and full daemon-stamp checks, launched the GUI, and received fresh paired-device confirmations. The Windows host remained at 1.3.0 (`4157a4f`). The handoff reported 15 successful decode checks in 15 earlier reconnections. At installation, the paired input and video check was pending. The viewer was locked when the dedicated Windows input window was prepared; the window was closed without injecting input.

On 2026-12-03, the installed macOS viewer 1.3.1 (150, `b3391daf`) controlled the paired Windows 1.3.0 host (`4157a4f`). OS-generated mouse and keyboard events entered the normal viewer window. A separate local test window took focus, and a dedicated Windows text box recorded only its own mouse, key and text events.

| Step in one connected run | Viewer and host observations |
| --- | --- |
| Establish capture | The viewer reported capture. The host received one left-button down/up pair and the digit 1. |
| Move outside and return while the viewer stays active | Capture stayed active. After one click, the host received a left-button down/up pair, D2 down/up and the appended digit 2. |
| Activate a different local window, then click the remote surface once | The viewer reported release while the local test window was active. That single return click activated the viewer, restored capture and reached the host as exactly one left-button down/up pair. D3 down/up appended the digit 3. |
| Check video across the focus switch | The viewer displayed host-generated frame marker 1050 before the switch and 1068 after the return click, with the newly typed digit visible. These are test-window markers, not a frame-rate measurement. |

An earlier connection returned to the Connect screen during setup. The cause was not established. The successful run above required no reconnection between steps. The test disconnected the viewer, restored the Agents workspace and closed both test windows.
