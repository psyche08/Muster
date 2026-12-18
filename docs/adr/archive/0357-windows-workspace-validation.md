# ADR 0357: Build the Rust workspace on Windows

- Date: 2026-12-01
- Status: Superseded by [ADR 0001](../0001-repository-process.md) on 2026-12-18 (was: Accepted)
- Domain: repo-process
- Related: [0049](0049-web-window-onto-one-origin.md), [0341](0341-provider-registry-and-session-routes.md)

## Context

Windows compilation of the complete workspace on both the development branch and main stops on Unix socket types in the APNs relay helper. Several integration fixtures open Unix sockets directly even though the product uses the local transport abstraction.

## Decision

Use the existing local transport in tests that exercise a desktop endpoint. Compile tests of Unix-specific plugins and Unix filesystem modes on Unix. Keep the APNs probe portable and expose its Unix relay service only where its socket and group permissions exist.

## Alternatives

Excluding whole workspace members or whole desktop test suites would lose coverage of supported Windows behavior. A separate Windows APNs service would require a new deployment and access model.

## Consequences

Windows exercises the same desktop scenarios over its named pipes. The Unix-only relay hook reports an unsupported transport when invoked on Windows.

## Verification

Build and test the entire workspace on Windows, compare failures with main, build the WinForms shell and separately check the portable package. Device input and installation require independent acceptance.

The native Windows workspace build passed after the portability fixes. The full test run reached runtime assertions, including pre-existing failures on main when a fixture requests the device identity already held by the installed daemon. The production UI Automation adapter also focused and invoked a unique button in a separate Edge application and observed its changed accessible name. Run `src/native/tests/windows-uia-fixture.ps1` on an unlocked interactive desktop to repeat that check.
