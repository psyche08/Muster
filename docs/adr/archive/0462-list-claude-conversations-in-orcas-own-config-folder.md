# ADR 0462: List Claude Code conversations in Orca's own config folder

- Date: 2026-12-12
- Status: Superseded by [ADR 0011](../0011-orca.md) on 2026-12-18 (was: Accepted; source tests verified on macOS, installed-device acceptance pending)
- Domain: orca
- Related: [ADR 0340](0340-orca-app-provider.md), [ADR 0413](0413-composer-suggestions-from-every-source.md), [ADR 0446](0446-send-to-a-cli-in-an-orca-terminal-through-orca.md)

## Context

Orca starts Codex and Claude Code in its terminals with per-agent arguments
and environment variables that apply only to the processes it starts. An owner
can route those agents through a local model gateway while their own terminal
and desktop-app sessions keep their subscription. That owner may also want
Orca's agents to keep their state out of `~/.codex` and `~/.claude`.

What the installed tools do (Orca 1.4.306, Codex CLI 0.177.3, Claude Code
2.1.341):

- Claude Code keeps everything under `CLAUDE_CONFIG_DIR` when it is set:
  `.claude.json`, `projects/` (transcripts), `sessions/`, `plugins/`, skills
  and settings. Orca passes `CLAUDE_CONFIG_DIR` from its Claude launch
  environment through to the agent. Orca's status hooks come in through
  `--plugin-dir`, so they work in any config folder.
- Codex keeps everything under `CODEX_HOME`, but Orca does not let its own
  Codex panes use a home the owner chooses. When Orca sees a custom
  `CODEX_HOME`, it switches its Codex panes to its own shared runtime home.
  That home mirrors `~/.codex`, including the login, `AGENTS.md`, skills,
  plugins and configuration, and hard-links session files into
  `~/.codex/sessions`. Orca's Codex therefore stays in `~/.codex`, and Muster
  needs no change for it.
- Orca keeps its launch environment in its active profile's
  `profiles/<id>/profile-state.db`. It is the `agentDefaultEnv` object of the
  `settings` document, whose active profile is named in
  `orca-profile-index.json`.

Muster lists Claude Code conversations from one config folder: musterd's own
`CLAUDE_CONFIG_DIR`, else `~/.claude`. If Orca's Claude Code is given a folder
of its own, its new conversations disappear from Muster:

- no row and no transcript;
- the Orca terminal route of ADR 0446 has no session to attach to.

Those conversations run on the gateway that Orca's settings name. Muster's
temporary forks run with this host's own Claude Code login:

- composer suggestions (ADR 0413);
- side questions.

## Decision

1. `muster_agent::orca_ide::launch_env::claude_config_dir` reads one value,
   `agentDefaultEnv.claude.CLAUDE_CONFIG_DIR`, from the settings document of
   Orca's active profile.
   - The store is opened read-only and `query_only`, never `immutable`, with
     one statement.
   - The profile id must be one plain path component.
   - The value must be an absolute path to an existing directory. Anything
     else reads as no folder.
   - Nothing else in the document is read, kept or logged. Other variables
     there can hold credentials.
   - There is no version gate. The one value is validated as a path, and a
     changed shape reads as no folder, never as a wrong folder.
2. At startup, musterd sets `AgentConfig::orca_claude_home` to that folder
   when Orca's data directory exists and the folder is not musterd's own
   Claude Code home. musterd logs only the path. The value is read once, so a
   changed Orca setting takes effect when the daemon restarts.
3. The Claude Code driver watches and scans `projects/` in both folders: its
   own first, then Orca's.
   - Transcripts are read by path, and a session keeps the newest of its
     files, as before.
   - Routing does not change. A conversation that Orca's terminal is running
     is driven through Orca (ADR 0446). A `cli` conversation without a
     desktop conversation is still refused for desktop input, so Claude.app
     is never asked to open it.
4. A conversation whose transcript is in Orca's folder gets no composer
   suggestion. A side question about it is refused as unavailable
   (`side_chat_orca_claude_config_folder`). Both would otherwise fork it with
   this host's own login.

## Alternatives

- **Read Orca's `claude-observed-config-dirs.json`.** Orca adds a folder there
  only after its hooks report a transcript in it, so a new folder stays
  unlisted until then. The settings value is what Orca launches with.
- **A Muster setting or environment variable that names extra folders.** It
  works without reading Orca, but the owner would have to keep two settings in
  step. The daemon already reads Orca's data directory (ADR 0340).
- **Follow Orca's settings live.** That needs a watcher on a store Orca
  rewrites on every settings change. A restart is rare enough here.
- **Run the forks with Orca's folder and gateway.** That copies the gateway's
  environment into Muster. A fork with only `CLAUDE_CONFIG_DIR` would have no
  login. Refusing is the smaller change.
- **A separate Codex home for Orca's panes.** Orca does not allow it (see
  Context). A wrapper command that sets `CODEX_HOME` behind Orca's back loses
  Orca's status hooks and its identity links (ADR 0446).

## Consequences

- An owner can give Orca's Claude Code a folder of its own (for example
  `~/.orca/claude`), and Muster still lists those conversations and drives
  them through Orca's terminal.
- Orca's Claude Code no longer sees the host's `~/.claude` skills, plugins,
  settings or global `CLAUDE.md`. Its first interactive start asks the
  first-run questions once. With a gateway token, no sign-in is needed.
- Desktop apps never see these conversations, and Muster sends nothing to
  them through Claude.app.
- Not covered: a Claude account managed by Orca. When the owner picks one,
  Orca launches with that account's folder instead.

## Verification

- Source/tests (macOS):
  - `cargo test -p muster-agent`;
  - `cargo test -p musterd`;
  - clippy and rustfmt on both crates;
  - `scripts/check-adr.sh origin/main` and `check-public-content.py`.
- New tests:
  - `orca_ide::launch_env`: reads the folder; no folder for missing, empty,
    relative, non-string or nonexistent values; an unsafe profile id is not
    followed; no store reads nothing.
  - `discovery`: both folders are listed; a change in Orca's folder is
    relevant and rescans only it; the same folder is scanned once.
  - `side_chat`: a conversation in Orca's folder is refused.
- Runtime, outside Muster: an Orca Claude Code tab with
  `CLAUDE_CONFIG_DIR` set ran with that variable and Orca's `--plugin-dir`.
  It created its state in that folder and nothing in `~/.claude/projects`.
  Its first-run questions were not answered in the test.
- Not verified:
  - musterd listing such a conversation on an installed device;
  - an ADR 0446 send to it;
  - Linux and Windows builds. Orca's store reader is used only where Orca's
    data directory exists, which is macOS today.
