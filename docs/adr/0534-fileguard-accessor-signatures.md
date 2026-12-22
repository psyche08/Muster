# ADR 0534: Match the signed executable on direct file access

- Date: 2026-12-22
- Status: Accepted for local development
- Related: [ADR 0378](0378-endpoint-security-file-protection.md), [ADR 0522](0522-policy-before-extension-and-team-refusal-rules.md), [ADR 0525](0525-file-access-policies-with-block-and-allow-lists.md)

## Context

An explicitly allowed, signed CLI with hardened runtime can be denied a
read of its own settings. Its flags (`0x22010301`) lack both library
validation bits. Requiring either bit even for direct access makes team,
signing ID and cdhash entries ineffective for such programs.

## Decision

This supersedes the library validation requirement in ADR 0378 for the
accessing process only. Shared Rust matches its executable's team, signing
ID with team, or cdhash when the signature is valid and signed, the runtime
is hardened and none of the debugged, get-task-allow or invalid-allowed
flags are set. This also applies when a `tree:` entry names the accessor.

For an ancestor to confer access by signature, keep requiring library
validation for non-platform binaries. Keep Apple's platform checks, path
matching, refusal precedence and the closest-match order from ADR 0525.

## Alternatives

A path exception ties a rule to one installation path and accepts
replacements there. Relaxing ancestor checks too would extend the change
to unrelated executables started by the allowed program.

## Consequences

Existing lists take effect without a format change. The owner now trusts
code the allowed process loads, including third-party plug-ins, to use
its direct access. A team entry covers every qualifying executable from
that team. A signing ID or cdhash narrows the choice of executable.

## Verification

The original engine denied the direct read in the new regression cases.
After the change, 82 engine and 22 FFI tests passed, covering each
identity separately, mismatches, invalid flags, refusal precedence and
ancestor checks. A locally verified CLI reported `0x22010301` at runtime.

Pending with a signed, approved extension on a Mac: verify a listed CLI
reading protected settings and a refused program being denied. The CLI
flag check did not exercise the installed extension.
