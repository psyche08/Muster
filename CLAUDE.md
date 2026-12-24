# Repository Instructions

Follow [AGENTS.md](AGENTS.md) for repository architecture, development,
validation, commit, and security requirements.

## Mac releases use Velopack

- Every Mac package published to the OTA download site
  (`Muster-osx-arm64-Portable.zip`) or attached to a GitHub release
  (`Muster-<version>-macos-arm64.zip`) must be the Velopack portable that
  `src/muster/deploy/desktop/package-macos.sh` builds with `vpk pack`, from
  the same run as the published `-full.nupkg` and signed feed.
- Never publish a plain Xcode build, an `install-mac.sh` bundle or a
  `ditto` copy of one. It has no `Contents/MacOS/UpdateMac` or `sq.version`,
  so it cannot update itself: every automatic check fails with "not
  properly installed" (ADR 0021).
- Before publishing, check that the zip contains `UpdateMac` and
  `Contents/Resources/sq.version` with the package version.

## Language

- Write pull request titles and descriptions in English.
- Write repository documentation in English. When adding or updating a
  document, keep its prose, headings, captions, and examples in English.
- Exception: `README.zh-CN.md` is the owner-requested Simplified Chinese
  translation of the root `README.md`. Keep it in Chinese and update it
  with `README.md`.
- Preserve code identifiers, commands, paths, protocol literals, and quoted
  source material when translating would change their meaning.
- These rules apply to repository artifacts; respond to users in their
  preferred language.
