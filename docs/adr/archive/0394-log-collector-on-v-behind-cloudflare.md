# ADR 0394: Run the log collector on v.linsheng.dev behind Cloudflare

- Date: 2026-12-07
- Status: Superseded by [ADR 0022](../0022-diagnostics.md) on 2026-12-18 (was: Accepted; collector deployed on v and checked through Cloudflare, reports filed as a GitHub App (ADR 0395), desktop release pending)
- Domain: diagnostics
- Supersedes: [ADR 0229](0229-log-collector-behind-nginx-on-8443.md)
- Related: [ADR 0228](0228-hourly-redacted-log-upload.md), [ADR 0391](0391-problem-reports-to-a-private-repository.md), [deploy/logs](../../../src/muster/deploy/logs/README.md)

## Context

ADR 0229 put the collector behind the home host's nginx as
`muster-logs.linsheng.dev:8443`. It was never deployed there: a `POST` to
that URL gets nginx's own 404. Problem reports (ADR 0391) need a running
collector, and the owner chose two things:

- Run it on `v.linsheng.dev`, a VPS: Ubuntu 24.04, x86_64, one vCPU, 1 GiB.
  It already runs nginx, with a `stream` block on 443 that routes by SNI.
- Reach it through its own Cloudflare-proxied name, as `emrickw-cdn` is.

## Decision

- **Name.** `muster-logs-cdn.linsheng.dev` is a CNAME to `v.linsheng.dev`,
  proxied by Cloudflare. The zone's SSL mode is Full (strict), so the
  origin holds a Let's Encrypt certificate for the name:
  - certbot issues it with `--webroot -w /var/www/acme`;
  - the existing `certbot-renew.timer` renews it;
  - a deploy hook reloads nginx.
- **Path.** Cloudflare connects to v on 443.
  - IPv4 reaches the `stream` block, whose SNI map sends unknown names to
    the default, `127.0.0.1:8443`, where this server listens with TLS.
  - IPv6 `[::]:443` is an `http` listener, so the same server listens there
    too.
  - nginx passes `/v1/logs`, `/v1/reports` and `/healthz` to the collector
    on `127.0.0.1:9180`, unchanged from ADR 0229. `install.sh` and the
    systemd unit are unchanged.
- **Clients.** `wire::DEFAULT_URL` and `report::DEFAULT_URL` become
  `https://muster-logs-cdn.linsheng.dev/v1/logs` and `…/v1/reports`, on 443.
  Desktops already installed keep the old URL until they update. That URL
  never had a collector, so nothing that worked stops working.
- **Client address.** nginx sets `X-Real-IP` from `CF-Connecting-IP`, and
  falls back to the peer address. Behind the `stream` proxy every IPv4 peer
  is `127.0.0.1`, so the peer address alone counts nothing.
- **Timeouts.** On this plan, Cloudflare answers 524 when the origin is
  silent for 100 s. Filing one report now has a 90 s budget (150 s before),
  each GitHub request has 20 s (30 s before), nginx waits 95 s and the
  device waits 120 s.
- **Build.** The VPS has no toolchain and too little memory to build one,
  so the collector is cross-built for `x86_64-unknown-linux-gnu` in a
  Debian bookworm container (glibc 2.36, older than the host's 2.39). The
  README gives the command.

## Consequences

- Cloudflare terminates TLS, so uploads and reports cross it in clear text.
  Both are redacted on the device before they leave it. The device
  signature is still checked at the collector, so the proxy can read them
  but cannot forge them.
- A client that connects to v directly with this SNI can set
  `CF-Connecting-IP` itself. That makes the per-address limits (240 uploads
  and 30 reports an hour) advisory against a determined sender. The
  per-device limits, the global report limit and the signature checks do
  not depend on the address. Cloudflare's Authenticated Origin Pulls would
  close this gap, but it is a zone-wide switch and is not turned on here.
- Cloudflare's free plan accepts request bodies up to 100 MB, above the
  16 MiB upload and 12 MiB report limits.
- A report GitHub is slow to take answers 502 after 90 s instead of 150 s.
  The collector keeps its copy either way.
- Until the owner puts a fine-grained token in `/etc/muster/logs.env`,
  reports answer 503 and log uploads work.

## Verification

On 2026-12-07 the collector was installed on v with `install.sh` from a
cross-built binary, and `/etc/muster/logs.env` names
`psyche08/muster-reports`. Through Cloudflare (`server: cloudflare`):

- `GET /healthz` answers 200;
- an empty `POST /v1/logs` answers 400 (`not a muster upload of this kind`);
- an empty `POST /v1/reports` answers 503 (`reports are not configured`);
- `GET /v1/logs` answers 403.

At the origin, the same answers came over IPv4 (through the `stream` block)
and over IPv6. Port 80 redirects to https.

Still pending:

- the fine-grained token, which only the owner creates;
- a desktop release that carries the new URL;
- an end-to-end upload and report from a desktop.
