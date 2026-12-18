# ADR 0400: Validate paired test directories on the host platform

- Date: 2026-12-04
- Status: Superseded by [ADR 0001](../0001-repository-process.md) on 2026-12-18 (was: Accepted)
- Domain: repo-process
- Related: ADR 0370 and ADR 0398

## Context

The Mac viewer rejected an absolute drive-qualified Windows fixture before it could exercise either the CLI or native desktop flow. Both runners interpreted the directory using the viewer's filesystem.

## Decision

Use the paired host's device information to select the path syntax. Require an absolute fixture directory whose final component matches the test marker. Apply the same platform syntax to registered projects and directory comparisons. Keep the original host spelling on the wire.

## Alternatives

Changing the fixture separator on the Mac would alter the path sent to Windows. Removing the directory check would lose the binding to the dedicated fixture.

## Consequences

Windows drive and UNC paths can be tested from macOS. A drive-relative or unrooted fixture still fails before any session write.

## Verification

Exercise Windows and POSIX paths, including relative paths and mismatched fixture names. Run both paired harness entry points and record host capability, delivery and provider receipt separately.

### Paired desktop verification, 2026-12-04

A Mac viewer verified CLI create, send, exact reply, operation status, file contents, commit and diff on Windows. The same checks passed from a Windows viewer against a signed Mac installation. The native Windows send-only case is recorded in ADR 0398.
