# ADR 0361: Record Windows capture startup failures

- Date: 2026-12-02
- Status: Superseded by [ADR 0016](../0016-remote-desktop.md) on 2026-12-18 (was: Accepted)
- Domain: remote-desktop
- Related: [0325](0325-ordinary-console-stream-worker.md), [0333](0333-windows-rtsp-time-wait.md)

## Context

The same paired viewer and video profile can stream successfully or fail before the first frame. The viewer receives a generic unavailable response. The Windows worker drops the private engine directory when the lease ends.

## Decision

After verifying the installed daemon, the ordinary console worker tracks the current startup stage in memory. On failure it atomically replaces `capture-startup-failure.log` in the user's Muster log directory. The record includes UTC epoch milliseconds, elapsed milliseconds, a fixed stage and outcome, and the numeric status when available. A successful start preserves the last failure. Diagnostic I/O is best effort.

## Alternatives

Engine output alone cannot distinguish a rejected launch reply from a cancelled lease. Persisting raw requests, responses, or engine logs would expose session data.

## Consequences

Each user keeps one local failure record across worker restarts. The viewer protocol and the installed-process checks remain unchanged. A later failure replaces the earlier record.

## Verification

Exercise the production failure writer and a failed host launch on Windows. Verify replacement, successful startup retention, and the portable build. Installed-device validation requires running the new worker and reproducing a failure from a paired viewer.

On Windows x64, the desktop-session test suite passed 18 tests. Two fixture entry points were ignored. A missing engine executable exercised the production launch path and recorded the engine.spawn stage. A subsequent successful trace preserved the previous failure.
