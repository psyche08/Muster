# ADR 0522: Install the file access policy before the extension, and stop listed teams by default

- Date: 2026-12-17
- Status: Superseded by [ADR 0023](../0023-file-protection.md) on 2026-12-18 (was: Accepted; verified on a Mac, MDM delivery pending)
- Domain: file-protection
- Related: [0378](0378-endpoint-security-file-protection.md), [0501](0501-desk-fixes-and-file-access-policy-profile.md), [runtime §3.3](../../architecture/runtime.md#33-process-model)

## Context

Activating the file protection extension on current macOS shows a
dialog titled "Choose Folders for “dev.linsheng.muster.fileguard.systemextension”
to Access Instead of Full Disk Access". Its buttons are *Bypass System
Protections*, *Cancel* and *Choose Folders*.

- *Cancel* records the extension's Endpoint Security permission as denied
  (`kTCCServiceEndpointSecurityClient` in the system TCC database).
  `es_new_client` then returns `ES_NEW_CLIENT_RESULT_ERR_NOT_PERMITTED`,
  and the page shows *Needs Full Disk Access*.
- The owner asked whether installing a profile first, then the extension,
  would avoid the dialog.

What a profile can do there:

- Only two payloads make activation silent. A privacy payload
  (`com.apple.TCC.configuration-profile-policy`) grants `SystemPolicyAllFiles`
  to the extension's bundle identifier and code requirement. A system
  extension policy (`com.apple.system-extension-policy`) allows the
  extension.
- macOS honours both only from a user-approved MDM server. A profile
  installed by hand that carries them is refused (ADR 0501).
- Santa's deployment guide orders it so: an MDM server delivers these
  profiles first, then the package activates the extension.
- On the same macOS version, a Santa-based client on a Mac without such
  grants holds its permission from this dialog. Its TCC entry carries the
  reason "system set", not an MDM one.

What can come first without MDM is the policy itself:

- The extension reads the forced managed preference before it creates its
  Endpoint Security client (`CheckManagedPolicy` before `StartClient`).
- Before this change, the page offered *Install profile* only once the
  extension was running. It edited the extension's own rules.

The rules themselves were allow-lists only:

- A rule stopped every process but its exceptions, so a new rule stopped
  Finder, editors and the agents themselves until exceptions were written.
- Santa's file access authorization also has the opposite form,
  `PathsWithDeniedProcesses`: a rule that stops only the processes it
  lists, usually by team ID.
- The owner wants this as the default: the coding agents' own folders
  (`~/.claude`, `~/.codex`) kept from programs of chosen teams, while
  every other program works as before.

## Decision

1. **Rules that stop only the processes they list** (`muster-fileguard`).
   - `Rule` gains `refused: Option<Vec<Allowed>>`.
   - Present, the rule stops only those processes, and `allowed` and
     `allow_platform_binaries` must be empty. Absent, the rule is as
     before.
   - Entries use the exception syntax: `team:`, `signing:`, `path:`,
     `cdhash:`. Validation, sorting, deduplication and the 32-entry limit
     are the same as for exceptions.
   - An empty list is valid and stops nobody (`Rule::inert`). That is a
     default rule whose processes are still to be listed.
   - The stored format stays version 1; the field is optional and left out
     when absent.
2. **Engine.**
   - A listed process is matched by what it claims: team, signing
     identifier, platform flag and cdhash as the kernel reports them,
     sealed signature or not. Exceptions still need a trusted signature.
     A process gains nothing by claiming a team that is stopped.
   - Mounting over the path or above it, and making it a root directory,
     stay refused for every process, as for any rule. Only the process
     that mounts what shows the files elsewhere is judged by the list.
   - When every listed process is named by its code (no `path:` entry), an
     unlisted executable may do anything there. Its answer may be cached
     unless another rule looked at the process.
   - Inert rules are not compiled: nothing is watched for them. The
     extension's apply checks (`blocks_more`, `newly_blocked`, the root
     scan) ignore them.
3. **Default policy.**
   - `DEFAULT_PATHS` is `~/.claude` and `~/.codex`.
   - `Rule::default_for` makes a subtree block rule for each, covering
     every operation including reading, with an empty list.
   - `muster-app-core` resolves the paths as typed paths are resolved. It
     shows them as rules `claude` and `codex` whenever the extension is
     not installed, or runs with no rules and no profile forces them.
   - They are a draft, not applied. The owner lists the team IDs; none
     ship in the repository.
4. **New rules.** The editor opens a new rule as one that stops only
   listed processes, for every operation including reading. A switch
   offers the earlier form ("every process but the exceptions"). A bare
   ten-character team ID is read as `team:`.
5. **Profile first, then the extension.**
   - While the extension is not installed or awaits approval, the page
     edits its own draft. It shows the rules and offers *Install profile*
     ahead of *Install extension*, once a rule stops something.
   - *Apply* needs a running extension.
   - The message after *Install profile* says to install the extension
     next. The not-installed detail explains the order. It also says to
     choose *Bypass System Protections* in the access dialog, because
     *Cancel* or *Choose Folders* leaves the extension unable to run.
6. **MDM access profile.**
   - `access_profile(team)` renders one `.mobileconfig` with two payloads.
   - A system extension policy whose `AllowedSystemExtensions` maps the
     team to `dev.linsheng.muster.fileguard` alone.
   - A privacy payload granting `SystemPolicyAllFiles` (`Authorization`
     `Allow`, `StaticCode` false) to that bundle identifier with
     `extension_requirement(team)`. That is the identifier, Apple's
     Developer ID anchor and the team as the leaf certificate's OU.
   - The policy stays in its own profile, and the identifiers are fixed.
   - The team is the app's own signing team, which the Swift adapter
     reports in `FileGuardFacts.team`.
   - *Export MDM profile* writes the file to Downloads and opens the
     folder rather than the file, since System Settings would refuse it.
7. **Package check.** `check-fileguard.py` also refuses an extension whose
   bundle identifier is not the profile's, whose team is not the app's, or
   whose signature fails `codesign --verify -R=<extension_requirement>`.
8. **Contract.**
   - `app.proto` gains `FileGuardAction.EXPORT_ACCESS_PROFILE`,
     `FileGuardRuleView.refuse_listed` and `refused`,
     `FileGuardView.can_export_access_profile`, `refused_hint` and
     `shows_rules`, and `FileGuardFacts.team`.
   - The Swift bindings take only the generator's additions for this
     schema change. The pinned 1.38.1 output is otherwise unchanged.
   - The HarmonyOS bindings are not regenerated. They already lacked the
     ADR 0501 fields, and no HarmonyOS screen uses file protection.

## Alternatives

- **A profile installed by hand that grants access.** macOS refuses the
  privacy and system extension payloads outside MDM, so the dialog cannot
  be avoided on an unmanaged Mac.
- **`AllowedTeamIdentifiers` in the system extension policy.** It would
  allow every system extension the team signs, not only this one.
- **Default team IDs in the repository.** Which teams to stop depends on
  the Mac's owner, and naming them would publish details of one owner's
  setup.
- **Refusing an empty list.** The default policy could then not exist
  before its teams are known. An inert rule is shown, carried and stored,
  but never watched.
- **Matching listed processes only with a trusted signature.** An unsealed
  build of a listed team would pass.
- **Following the processes a listed program starts.** Some Santa
  derivatives add ancestor constraints. This change leaves child
  processes unlisted; the editor's hint says so.

## Consequences

- Without MDM the dialog still appears once per Mac. *Bypass System
  Protections* lets the extension run. After *Cancel* or *Choose Folders*
  the page shows *Needs Full Disk Access* and opens that pane.
- A list of teams keeps out programs that do not work around it. A listed
  program that starts an unlisted one (`cat`, `sh`) or drives another
  team's program reaches the files through it.
- Earlier extension builds refuse a rule with `refused`. They leave a
  stored one out as a dropped rule and refuse a profile that carries one
  as a whole (`policy_error`). Install this build before such a profile.
- New rules stop only the processes they list. The earlier behaviour is
  one switch away in the editor.
- A path's watch prefixes also take in siblings with the same first
  characters, such as `~/.claude.json`. Those events reach the extension
  and are allowed; when no rule covers them, the answer is cached.

## Verification

- `cargo test -p muster-fileguard`: 66 passed. New:
  - a refusing rule stops only its teams and lets others' answers be
    cached;
  - it believes an unsealed listed process;
  - mounts and new roots stay refused for everyone;
  - a `path:` entry keeps answers out of the cache;
  - an inert rule is not watched;
  - another rule still keeps the answer out of the cache;
  - list validation;
  - default rule round trip;
  - access profile contents, the requirement text, no profile without a
    team.
- `cargo test -p muster-fileguard-ffi`: 19 passed, including inert rules
  in `blocks_more`.
- `cargo test -p muster-app-core file_guard`: 27 passed. New:
  - the default policy as a profile before the extension, then forced;
  - an extension without rules shows it unapplied;
  - a new rule listing processes;
  - the MDM profile for a signed build only.
  - Updated: the new-rule defaults, and the two Time Machine tests now
    switch to the exceptions form.
- Both profiles, rendered once from the tests' inputs, pass `plutil
  -lint`.
- `check-fileguard.py` passes on a signed installed build, and refuses it
  when the requirement names another team. That build's extension
  satisfies `extension_requirement` with `codesign --verify -R`.
- `swift build --target MusterUI` passes.
- On a Mac that never had the extension, with a notarized build:
  - the page showed the two default rules as stopping nothing, and
    *Install profile* ahead of *Install extension*;
  - a new rule opened as "Only the processes listed", with the switch to
    the exceptions form; a bare team ID was saved as `team:`;
  - after *Install profile* and System Settings, the policy was in the
    forced preferences before the extension ran;
  - the extension still needed approval and the access dialog; after
    *Bypass System Protections* it showed the profile's three rules;
  - a test program signed by the listed team got `EPERM` reading the test
    folder; an ad hoc copy, `cat` and the shell could read and write it;
  - the empty default rules stopped nobody;
  - the exported MDM profile passed `plutil -lint`, and both the staged
    and the activated extension satisfied its code requirement.
- An unnotarized build's activation is refused as "code signature
  invalid". The page then hid the draft and *Install profile*; the draft
  now stays while nothing is installed (`a_refused_activation_is_reported_with_the_system_error`).
- Not verified: an MDM server delivering the access profile, and
  activation without the dialog.
