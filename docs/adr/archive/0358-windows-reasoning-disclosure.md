# ADR 0358: Honor reasoning disclosure in the Windows transcript

- Date: 2026-12-01
- Status: Superseded by [ADR 0019](../0019-windows-app.md) on 2026-12-18 (was: Accepted)
- Domain: windows-app
- Related: [0342](0342-codex-typography-tokens.md), [0352](0352-reasoning-collapsed-by-default.md)

## Context

Reasoning bodies and code were rendered unconditionally by the Windows shell, including children of expanded work groups.

## Decision

Honor the projected initial disclosure on each reasoning block. Offer a local menu action for visible reasoning and retain the reader's choice by stable block ID within the current device and session.

Apply the WinForms scale in ADR 0342 to the surrounding session UI. Use Segoe UI at 10.5 points for body text, 9.75 for secondary descriptions and 9 for metadata. Use Consolas at 9 points for transcript code and source previews. Keep native line layout and the interactive terminal zoom.

## Alternatives

Changing the default again in Rust would leave Windows rendering the body. Hiding only text would still expose images and copyable code.

## Consequences

The heading stays visible when collapsed. Switching sessions clears local choices and invalidates menus.

## Verification

Exercise top-level and nested blocks, menu clicks, refresh, copy visibility and session switches using a synthetic WinForms projection.

WindowsWorktree exercised both reasoning menu actions, refresh and session switching. The native RichEdit control reported Segoe UI at 10.5 points and Consolas at 9 points for body and code runs.
