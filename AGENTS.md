# Agent Development Rules

These rules apply to the entire repository.

The target architecture is `docs/ARCHITECTURE.md`, an entry page that links to
its parts in `docs/architecture/`; read the page, then only the parts a change
touches. Its §4 and §5 (`docs/architecture/migration.md`) say which existing
code is kept, ported or deleted, and give the migration phases. Do not add
capabilities to code on the delete list. Superseded documents live in
`docs/history/` and are records, not requirements.

## Cross-platform architecture

- Put all platform-independent business logic in Shared Rust. This includes product state machines, protocol and authorization decisions, validation, provider/session semantics, network orchestration, durable transition rules, and security/trust-critical behavior.
- Keep every platform App thin: it may render UI, collect user input, bridge application lifecycle, call Shared Rust through the supported ABI, and adapt APIs that only the operating system can provide (for example local authentication, hardware-backed keys, secure storage, camera, notifications, and native terminal integration).
- Platform code must not duplicate, reconstruct, or independently infer Shared Rust business state from JSON, booleans, HTTP success, cached metadata, or other serializable projections. Trust-bearing state and transitions must remain Rust-owned and use opaque handles or narrowly scoped platform callbacks.
- When a product capability is missing from the Shared Rust ABI, extend Shared Rust and its ABI first. Do not implement a platform-specific business-logic fallback.

For Windows GUI development and debugging, see [the agent guide](docs/WINDOWS_AGENT_DEVELOPMENT.md).

## Small-change execution defaults

- Treat bounded edits (such as wording, styling or a localized input behavior) as small changes by default. Make the smallest coherent fix; do not add unrelated refactors, dependencies or a new test framework.
- Keep context narrow: search for the relevant symbols, read only needed files and ADRs, and batch independent reads/checks. Reuse verified findings instead of repeatedly rereading broad documentation or dumping large files and logs.
- Choose focused verification before editing. Prefer existing checks and meaningful regression tests for changed behavior. Documentation-only edits need documentation checks, not application builds. After checks pass, broaden or repeat them only for new changes, failures or an unresolved risk.
- Use completion notifications or bounded waits for builds and CI. Avoid repeated short polls with no new information; keep progress updates concise and batch status checks.
- Explain any material scope expansion before undertaking it, including the evidence and necessary extra verification. Security, authorization, protocol, concurrency and data-integrity risks can require deeper work even for a small diff. Continue already-authorized work; ask only when a decision or permission is actually missing.
- Prefer a short, focused chat and a lighter model/lower reasoning effort when adequate, but do not create a chat, change model settings or delegate without authorization. In an existing long chat, keep new context and tool output minimal; do not claim that shorter replies alone remove prior context costs.
- These defaults do not waive architecture, ADR, public-content, commit, PR, CI or landing requirements. Group the required work efficiently and report verification limits honestly.

For changes to Agent identity, workspace reads, cross-device delivery, native AX
operations or transcript rendering, run the applicable [paired Agent harness](tests/harness/README.md)
cases and report installed-device results separately from CI.

## Architecture Decision Records (ADR)

- A decision about architecture, security, a protocol, a permission or authorization policy, or a cross-platform boundary needs a decision record in `docs/adr/` in the same change. Before changing a domain, read its record and its fact document (`docs/adr/README.md` lists both).
- Changes that make no such decision (pure bug fixes, tests, documentation, refactors, version bumps) need no record. Give each such commit the trailer `ADR: none — <reason>`, in the trailer block with `Co-Authored-By`.
- A change on a subject an existing record covers amends that record: rewrite its sections so they state the decision in force, and add a dated entry under its `## Amendments` (what changed, why, verification). Take a new number only for a subject no record covers. Do not open a new record that supersedes one in force.
- There is one record per domain, with a `- Domain:` tag and a fact document. Keep the fact document current in the same change: it is the single source of truth for the domain's current state, and the record holds the decisions and their reasons.
- A replaced record moves to `docs/adr/archive/` with its old number and a Status line naming the record that replaced it. Numbering restarted at 0001 on 2026-12-18 (ADR 0001): archived numbers are not ADR numbers any more. Cite current records ("ADR 0004"); a precise reference to an archived record says "archived ADR 0436 §10" and links its file.
- Releases are recorded in `docs/RELEASES.md`, not as decision records.
- Use `docs/adr/template.md` for a new record and add it to `docs/adr/README.md`. Link the records a pull request adds or amends in its description, and record unresolved validation or manual prerequisites honestly.
- Run `scripts/check-adr.sh origin/main` before a direct push, or before opening and before merging a pull request. It passes when the branch adds or amends a record directly under `docs/adr/`, or when every commit that is not a merge carries an `ADR: none — <reason>` trailer; an index or template edit alone does not satisfy it.

## Turn completion and commits

- At the end of every development turn that changes repository files, create a Git commit for the changes owned by that turn before sending the final response.
- Stage files explicitly. Do not include unrelated pre-existing changes, another agent's work in progress, generated build products, secrets, credentials, or local runtime state.
- Run checks proportional to the change before committing. Report code, tests, signing/notarization, installation, runtime, and end-to-end verification as separate states.
- A failed test, signing step, or deployment does not justify leaving completed source edits uncommitted; commit the coherent source change and report the failed verification truthfully. If the change itself is incomplete or unsafe to commit, do not claim the turn is complete.
- Read-only investigation turns and turns with no repository changes do not require an empty commit.

## Branches, worktrees, and landing work

- Keep the primary checkout on `main`. Do each session's development in its own linked worktree on a new branch started from `origin/main`; do not switch the primary checkout to a session branch.
- For the repository owner's own updates, land verified work directly from the session worktree without a pull request unless the owner requests one. Fetch `origin/main`, verify it is an ancestor of HEAD, run `scripts/check-adr.sh origin/main`, then `git push origin HEAD:main`. Verify the remote commit and run `scripts/worktree-gc.sh`. If the host rejects direct landing, report the block. Do not force push, change protection rules or open a fallback pull request.
- For other contributors, when the work the user asked for is complete and its verification is reported, land it in the same turn from the session's worktree: run `scripts/check-adr.sh origin/main`, push the branch, and open a pull request with an English title and description. Wait for its CI checks (`gh pr checks <number> --watch`), merge it with a merge commit (`gh pr merge <number> --merge`), delete the remote branch (`git push origin --delete <branch>`), then run `scripts/worktree-gc.sh`. "No checks reported" means CI did not answer, not that it passed (ADR 0001); say so in the report.
- If landing fails (CI failure, merge conflict, missing credentials), fix it, or report the failure and the pull request link in the final response. Do not leave finished work unmerged without saying so.
- Do not remove worktrees or branches by hand. `scripts/worktree-gc.sh` removes only worktrees that are clean, landed on `origin/main`, not in use, and idle, and deletes their branches; it never discards uncommitted or unmerged work. Run it with `--dry-run` to see what it would do.

## Security

- Never run or cause any process, script, SSH session, or remote host to run `security unlock-keychain` (including `/usr/bin/security unlock-keychain`). Never request or handle a Keychain password. If signing requires an unlocked Keychain, ask the user to unlock it interactively in Keychain Access and wait for confirmation.

## Release coordination

- Publish an iOS build whenever publishing a macOS update, unless the user explicitly requests otherwise. Keep both release results visible in the delivery report.
- Publish both platforms using the operator-provided private SSH destination, port and release root (`MUSTER_RELEASE_HOST`, `MUSTER_RELEASE_SSH_PORT`, `MUSTER_RELEASE_ROOT`), preserving the desktop and iOS directories documented in `docs/DESKTOP_UPDATES.md`. Do not commit private deployment access details; see `docs/PUBLIC_CONTENT.md`.

- Default Xcode Cloud builds must not automatically submit or distribute to TestFlight external testers. External testing is opt-in for an explicitly selected build; preserve this default when creating or changing workflows. See `docs/adr/0021-updates-and-distribution.md`.

## Public content

- Use synthetic identities, tasks and device records in examples and fixtures. Follow `docs/PUBLIC_CONTENT.md` and run `python3 scripts/check-public-content.py` for source/documentation changes.
