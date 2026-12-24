# ADR 0506: Find a Claude environment without relying on the menu's group titles

- Date: 2026-12-15
- Status: Superseded by [ADR 0007](../0007-native-desktop-sessions.md) on 2026-12-18 (was: Accepted; source and tests verified, device acceptance pending)
- Domain: native-sessions
- Related: [0230](0230-claude-environment-by-main-folder.md), [0220](0220-background-only-native-creation.md)

## Context

Report 6 in the reports repository showed a new Claude Desktop session
failing with "The environment picker did not open; nothing was submitted".
The Mac was in Locked Use. Muster had opened the new-session form and pressed
the environment picker to choose the local preset whose main folder was the
requested folder (ADR 0230).

Muster looked for that preset only among the menu items under a group titled
exactly "Local". Finding none, it reported that the picker had not opened.
The day before, the same form failed with "Claude offers no This computer
environment": that error is raised only after the picker's menu has opened.
So the menu probably opens and is shaped differently now, and the error
wording hid that.

Other routes were checked and none replaces the form:

- Claude's own Dock menu opens a local preset with
  `claude://code/new?folder=<main folder>`, which only fills the folder.
- The link's `environment` parameter names cloud and Remote Control
  environments, not local presets.
- A session created with the Claude Code CLI and handed to the app
  (`claude --desktop --resume`) carries no environment. Desktop records an
  environment session with `startedFromEnvironmentId`, `envScopeId` and the
  preset's extra folders in `shellFolders`; an adopted CLI session has none of
  them.

## Decision

- **Shared Rust picks the item.**
  `native_runtime::claude_environment_step` decides on the open menu's items.
  Each item is given with the title of the nearest titled group around it.
- **What counts as local.** Any item outside a group whose title names a
  cloud, remote or SSH environment counts, whatever its own group is called.
  - An item with exactly the preset's name is pressed.
  - Two such items are a conflict, unless exactly one sits in a group titled
    "Local".
- **A folded list.** A single "More N" item among the local ones is pressed
  once to show the rest of the list.
- **Errors say what happened.**
  - No menu items at all within two seconds: "the picker did not open".
  - Items, but none named: "Claude does not list the environment".
- **Diagnostics.** Both pickers log the menu's size, and the environment
  picker also its group titles, never item names. The next report then shows
  the menu's shape.

## Consequences

- A renamed or missing "Local" group no longer stops a preset from being
  chosen.
- A cloud, Remote Control or SSH environment with the preset's name is never
  pressed for it.
- A local environment whose group title contains "cloud", "remote" or "ssh"
  would not be found. The error then says the environment is not listed.
- The "This computer" choice for folders without a preset is unchanged.

## Verification

- `cargo test -p muster-agent native_runtime`:
  `the_local_environment_is_found_whatever_its_group_is_called` covers no
  group, renamed groups, cloud/remote/SSH groups with the same name, a tie
  settled by "Local", a folded list, a closed menu and exact names.
- `cargo test -p muster-platform native_create` and
  `cargo clippy -p muster-platform -p muster-agent --tests` pass.
- Device, 2026-12-16: a Developer ID build of main at 267e1dfc, with file
  protection, was installed on a locked second Mac. A temporary dispatch grant
  (ADR 0199), revoked afterwards, created a Claude session in the main folder
  of one of its local presets through Locked Use. The submission was
  reconciled as applied. The new session ran in that preset's environment and
  answered. Claude's form already showed that environment, so Muster did not
  open the picker.
- Not yet verified on a device: switching the picker to another preset, the
  current shape of Claude's environment menu, and a creation started from the
  phone.
- `xcodegen generate` 2.49.1, run by the signed build, writes
  `buildArchitectures = "Automatic"` in every shared scheme. Three committed
  schemes lacked it. They now match the generator, so a build no longer
  leaves them modified.
