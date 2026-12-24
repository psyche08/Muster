# ADR 0348: Keep pinned build downloads in a store shared across checkouts

- Date: 2026-11-30
- Status: Superseded by [ADR 0001](../0001-repository-process.md) on 2026-12-18 (was: Accepted)
- Domain: repo-process
- Related: [ADR 0282](0282-source-built-desktop-engines.md), [ADR 0140](0140-resolve-cargo-output-through-cargo-target-dir.md) (Cargo
  target directory), `addons/remote-desktop/build-host.py`

## Context

The desktop engines download five pinned archives (OpenSSL, FFmpeg, Boost,
Opus, nlohmann json; about 180 MB) into `<Cargo target dir>/desktop-host`.
Each session and worktree on a build machine uses its own Cargo target
directory, so each one downloaded them again. On 2026-11-30 a release build
failed twice because two of those downloads were cut off, while complete,
checksummed copies sat in another target directory. Pointing the build at
that directory failed too: its CMake trees are bound to the checkout that
created them.

## Decision

`build-host.py` reads `MUSTER_BUILD_CACHE`. When it names a directory, the
`download()` helper keeps archives in `<MUSTER_BUILD_CACHE>/downloads`
instead of the build cache. Unset, nothing changes.

Only checksummed downloads go to the shared store. Every archive is verified
against its pinned SHA-256 on each use, and a new download is staged in the
store and renamed into place, so concurrent builds can share it. Extracted
sources, dependency checkouts, CMake trees and built libraries stay in the
per-target build cache, because they are bound to a checkout or mutated by
the build.

## Alternatives

- Sharing the whole `desktop-host` directory: CMake refuses a build tree
  generated from another source path, and two builds would write the same
  object directories.
- A fixed machine path in the repository: paths differ per machine; an
  environment variable keeps the default behaviour for everyone else.
- Sharing the dependency checkouts as well: `checkout()` updates submodules
  in place, which is not safe across concurrent builds.

## Consequences

A machine that sets the variable downloads each pinned archive once. The
store is not pruned; an archive whose pin changes is left behind until
removed by hand.

## Verification

- With `MUSTER_BUILD_CACHE` set and the store populated, `cmake_sources()`
  returned the store's Boost and json archives and wrote nothing to an empty
  build cache.
- Not verified: a full application build that takes every archive from the
  store, and the variable reaching the Xcode script phase.
