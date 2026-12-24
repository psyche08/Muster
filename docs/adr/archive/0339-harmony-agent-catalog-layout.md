# ADR 0339: Give HarmonyOS agent sessions a title-first catalog

- Date: 2026-12-03
- Status: Superseded by [ADR 0020](../0020-mobile-apps.md) on 2026-12-18 (was: Accepted for implementation)
- Domain: mobile-apps
- Related: [HarmonyOS agent catalog](0337-harmony-agent-and-remote.md)

## Context

On the unfolded phone the two creation buttons occupied separate list rows. A filled action button, a repeated provider and small metadata fragments competed with each session title. The creation sheets presented two pickers without field labels.

## Decision

Group the available creation modes under one header action. Give the catalog a common gutter, separate section titles and counts, and reserve filled controls for primary actions. Prioritize the session title, group its source and launch details, and show the projected search excerpt. Keep per-row actions, family expansion, pagination, device selection and the shared Rust intents. Label each creation field and let the sheet scroll on narrow displays.

## Alternatives

Moving every session action into a long press would save width but hide its entry point. Keeping separate primary creation buttons would use two rows on the closed display.

## Consequences

Starting a session takes one menu selection. The same list and sheet fit a single phone pane or the wider unfolded display, with native scrolling for additional rows and longer forms.

## Verification

Run the existing HarmonyOS host suites and release build. Verify the signed package on the phone, including the catalog, section and action controls, and the CLI and desktop creation forms. Distinguish form navigation from submitting a provider request.

During device testing, disclosing a section updated Rust immediately but the old list remained on screen until reentry. Bind lazy group and row content to the current snapshot by stable key. Refresh a device chip when its displayed name or connectivity changes.

The four HarmonyOS host suites passed 48 checks. SDK 26 built the release HAP and verified its release signature. The package installed in place on a paired physical HarmonyOS phone and its entry ability started. In the final build the populated Recent section retained its count through collapse and expansion while its rows disappeared and returned immediately. The unfolded single-pane and narrower side-by-side catalog were inspected; the original layout preference was restored. Both creation forms and the per-session actions menu opened during device acceptance. The operator did not submit a new session or change an existing session's organization in this UI test. No store publication was performed.
