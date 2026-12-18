# ADR 0362: Use a fresh connection for the private capture launch

- Date: 2026-12-02
- Status: Superseded by [ADR 0016](../0016-remote-desktop.md) on 2026-12-18 (was: Accepted)
- Domain: remote-desktop
- Related: [0361](0361-windows-capture-startup-diagnostics.md)

## Context

A Windows worker completed the authenticated application list and intermittently failed to send the subsequent launch request. The Sunshine application list handler writes an HTTP/1.1 response with a content length, then closes the connection. The response headers allow the client to consider the connection reusable until it observes the close.

## Decision

Disable idle connection pooling on the private host HTTP client. Read the application list and send the single launch request over separate mutually authenticated loopback connections. Keep certificate verification, response checks and engine ownership checks in place.

## Alternatives

Retrying a failed launch can duplicate a request whose response was lost. Delaying launch would make success depend on scheduling.

## Consequences

Starting capture costs one additional local TLS handshake when the client would otherwise have reused a connection. Input and video transport continue to use the negotiated session.

## Verification

Run the Windows desktop session tests. On an installed Windows host, repeatedly disconnect and reconnect from a paired macOS viewer at the same settings. Check decoded frames for each connection and compare the worker's failure timestamp before and after the series.
