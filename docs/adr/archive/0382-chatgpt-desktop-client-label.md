# ADR 0382: Name the ChatGPT app "ChatGPT Desktop" in session lists

- Date: 2026-12-04
- Status: Superseded by [ADR 0009](../0009-session-catalog.md) on 2026-12-18 (was: Accepted)
- Domain: session-catalog
- Related: [Session list activity and client](0366-session-list-activity-and-client.md)

## Context

ADR 0366 gave each session row a client badge. Sessions in the ChatGPT desktop
app were labelled "ChatGPT.app", the macOS bundle name, while the Claude app's
were labelled "Claude Desktop". On a Windows host the app is `ChatGPT.exe`, so
the label was wrong there too. The Multica model picker's native-app entry was
likewise named "ChatGPT.app settings".

## Decision

`muster-app-core`'s `client_label` names the ChatGPT desktop app "ChatGPT
Desktop", for Codex threads launched from it, its Chat mode and the `chatgpt`
provider. The Multica scheduler's native-app model entry is "ChatGPT Desktop
settings". Every shell already renders the shared label, so no shell changes.

Executable paths, process matching and diagnostics that name the macOS bundle
keep `ChatGPT.app`: they name a file, not the client.

## Alternatives

- A per-platform name ("ChatGPT.app" on macOS, "ChatGPT.exe" on Windows). The
  label names the client the user recognises, and the row already says which
  device it is on.

## Consequences

- Rows read "ChatGPT Desktop" next to "Claude Desktop" on every platform.
- The label is computed by the viewing app's core, so an older viewer keeps
  showing "ChatGPT.app" until it is updated.

## Verification

- `cargo test -p muster-app-core --lib catalog::` covers Codex desktop threads,
  the `chatgpt` provider, Chat mode and the Claude label.
- `cargo test -p muster-acp` passes.
- Not checked in an installed app.
