# ADR 0443. Write Windows folders without the verbatim prefix

- Date: 2026-12-09
- Status: Superseded by [ADR 0019](../0019-windows-app.md) on 2026-12-18 (was: Accepted)
- Domain: windows-app
- Renumbered from 0418 (main took 0418 for Windows MSI patch updates, and 0421–0442 are reserved)
- Related: [0323](0323-cli-session-worktree-trust-and-auto-mode.md), [0389](0389-mobile-devices-sessions-voice-and-keyboard.md), [0415](0415-cli-stream-format-compatibility.md) (Windows follow-up for changed paths)

## Context

On Windows, `std::fs::canonicalize` answers with the verbatim form of a
path: `\\?\D:\Projects\Muster`, or `\\?\UNC\server\share\work` for a share.
Windows accepts that form, but nobody writes a folder that way. The daemon
canonicalizes the folder of every CLI session it creates, each worktree it
opens, and each folder the picker lists. So on a Windows desktop:

- the iPhone session header showed `\\?\D:\Projects\Muster`;
- Codex and Claude were started in the verbatim directory and recorded it
  in their own stores;
- Claude's folder trust was written under the verbatim key, which Claude
  Code (keying projects by its plain working directory) does not look up;
- a folder could appear twice under recent folders, once in each form.

Sessions created before this change keep the verbatim directory in the CLI
runtime store, and a provider app may have recorded one itself.

## Decision

- `muster_agent::local_path` owns the rule. `canonicalize` is
  `std::fs::canonicalize` followed by `plain`, and `plain`/`plain_text` drop
  the verbatim prefix on Windows: `\\?\D:\…` becomes `D:\…` and
  `\\?\UNC\server\share\…` becomes `\\server\share\…`.
- A verbatim path turns off Win32 name parsing, so the plain spelling is
  used only when parsing it gives back the same file. Otherwise the path is
  kept verbatim. Cases that keep it:
  - a reserved device name (`NUL`, `con.txt`, `COM1`, `LPT²`, `CONOUT$`);
  - a name with a trailing dot or space, an empty, `.` or `..` component,
    a control character, or one of `< > : " / | ? *`;
  - a total length over 259 UTF-16 units (programs still bound to
    `MAX_PATH`);
  - any verbatim form other than a drive or a share (`\\?\Volume{…}`,
    `\\?\GLOBALROOT…`).
- Other systems have no verbatim form; every function returns its input
  unchanged there.
- Where folders become plain:
  - CLI session creation (`NativeRuntime::create_with`): the requested
    directory, and so the session's directory and the ledger's record;
  - the worktree path and the `git worktree list` comparison that registers
    it (both sides use the helper, so they still compare equal);
  - the folder picker listing and the Codex project roots it offers.
- Stored values are made plain where sessions leave the daemon: the CLI
  runtime listing and the provider-session projection. The cwd that
  providers and the runtime keep internally, and every comparison they make
  against their own stores, is unchanged. A replayed create compares the
  plain form of the recorded directory, so an operation recorded before
  this change still replays.
- Other canonicalizing flows keep `std::fs::canonicalize` and are out of
  scope:
  - scheduler and dispatch grants require a directory that starts with
    `/`, so they refuse a Windows path before storing it;
  - native create, and the Locked Use receipt taken for it, run only on
    macOS;
  - every other caller compares two paths canonicalized by the same
    function.

## Alternatives

- **Strip the prefix in each shell.** This would repeat one rule in four
  shells. It would also leave agents running in the verbatim directory and
  Claude's trust under the wrong key.
- **Depend on the `dunce` crate.** That crate applies the same rule.
  AGENTS.md asks for no new dependency for a bounded fix, and the rule is
  small enough to keep and test here.
- **Rewrite stored sessions.** A migration of the CLI runtime store would
  touch durable state for a display rule. Making the value plain on the way
  out reaches the same result, including for directories a provider app
  recorded itself.

## Consequences

- Windows session headers, recent folders, the picker and new agent
  processes show and use `D:\…`.
- Claude's folder trust for a new Windows session lands under the key
  Claude Code reads.
- A folder that only has a verbatim spelling (a device name, a path over
  `MAX_PATH`) is still shown verbatim. This is deliberate.
- Codex and Claude sessions that already recorded the verbatim directory
  keep it in their own files. Muster shows those sessions plainly but does
  not rewrite the files.

## Verification

- Source tests in `local_path`, run on every platform:
  - drive, share, lower-case `unc` and non-ASCII names become plain;
  - device names, trailing dots and spaces, `.` and `..`, double
    separators, `/`, `:`, other verbatim kinds and over-long paths stay
    verbatim;
  - only Windows rewrites a path;
  - `canonicalize` of the temporary folder has no prefix and names the
    same folder.
- `places` listing test: the listed folder has no verbatim prefix.
- macOS: `cargo test -p muster-agent --lib` (local_path, places, CLI
  runtime) and `cargo clippy -p muster-agent --all-targets`.
- Integration round 10 (6a897333):
  - Windows x64, `cargo test --lib`: muster-agent passed 773 (769
    before), so the `local_path` tests pass on Windows. The failure set was
    unchanged, and clippy was clean.
  - Linux container: muster-agent clippy clean and 935 tests passed. Two
    `native_cli` tests fail there because the container has no git, as on
    the base.
- Windows test follow-up. Three tests in the files this change touched
  failed on Windows before it and after it. Only their fixtures change:
  - `places::tests::codex_projects_need_one_absolute_root` and
    `claude_environments_are_local_named_main_folders` used `/srv/…`
    folders, which are not absolute on Windows. They now use `C:\srv\…`
    there.
  - `cli::runtime::workspace::tests::trust_waits_out_a_live_lock_and_clears_an_abandoned_one`
    backdated its lock directory through a read-only `File::open`, which
    Windows refuses for a directory (os error 5). It now opens the
    directory with backup semantics and write-attributes access.
  - The Windows-only helper type-checks for `x86_64-pc-windows-gnu`, and
    the three tests pass on macOS.
  - On a Windows x64 test PC the three tests pass, and the full
    `cargo test --lib` run of the touched crates no longer lists them.
    In the Linux test container the workspace tests pass, apart from
    three that need `git`, which the container lacks. GitHub Actions is
    disabled for this repository, so no GitHub CI ran.
- Pending: an installed Windows desktop with the iPhone showing a new and
  an existing Codex session header.
