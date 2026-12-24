# ADR 0395: File problem reports as a GitHub App

- Date: 2026-12-07
- Status: Superseded by [ADR 0022](../0022-diagnostics.md) on 2026-12-18 (was: Accepted; App set up and installed on v, first real report pending)
- Domain: diagnostics
- Related: [ADR 0391](0391-problem-reports-to-a-private-repository.md), [ADR 0394](0394-log-collector-on-v-behind-cloudflare.md), [deploy/logs](../../../src/muster/deploy/logs/README.md)

## Context

ADR 0391 files each problem report through the GitHub REST API with a
fine-grained personal access token. The collector reads the token from
`/etc/muster/logs.env`. Getting the token there means the owner creates it
on GitHub, copies it, and types it on the host. The owner asked to just
authorize on GitHub instead, with no token passing through anyone's hands.

A token also has costs:

- it expires, and the owner must notice that and renew it;
- issues it opens appear under the owner's own account, so GitHub does not
  notify the owner of new reports.

## Decision

The collector files as a **GitHub App**. The App is created once from a
manifest, and GitHub gives its key to the collector directly.

- **Setup pages.** The collector serves three pages:
  - `GET /setup/github` holds two forms that post a manifest to GitHub's
    "create App" page, one for a personal account and one for an
    organization. The manifest asks for an App named
    `muster-reports-<6 hex>` that is private, has no webhook, and has
    Contents and Issues read/write plus Metadata read.
  - GitHub sends the browser back to `/setup/github/callback` with a
    one-time code. The collector exchanges it at
    `POST /app-manifests/{code}/conversions` for the App's id, slug and
    private key, and redirects to the installation page.
  - After the owner installs the App on the repository, GitHub returns the
    browser to `/setup/github/installed`. That page checks the installation
    and says where reports now go.
- **Storage.** The id, slug and PEM key go in
  `/var/lib/muster-logs/github-app.json` (mode 0600). The collector writes
  the file with a hard link, so a saved App is never replaced. It keeps
  neither the client secret nor the webhook secret that GitHub also
  returns. The new App takes effect at once, without a restart.
- **Filing.**
  - Before filing, the collector signs an RS256 JWT with `ring`, which is
    already in the tree through rustls. The JWT has `iat` a minute back and
    lives nine minutes.
  - It looks up `GET /repos/{repo}/installation` and takes
    `POST /app/installations/{id}/access_tokens` for that repository only.
  - It reuses the token for 50 minutes; GitHub's last an hour. A 401 drops
    the cached token.
  - Each request now carries its own `Authorization` header.
- **Who may set up.** A wrong App would send reports to someone else's
  repository, so setup is fenced:
  - nginx forwards only `/v1/logs`, `/v1/reports` and `/healthz`.
  - The collector answers setup paths only on its plain loopback listener,
    never on the TLS listener.
  - The request's `Host` must be `127.0.0.1`, `localhost` or `[::1]`
    (optionally with a port), which also defeats DNS rebinding.
  - The request must carry no proxy header (`X-Real-IP`,
    `X-Forwarded-For`, `X-Forwarded-Host`, `Forwarded`,
    `CF-Connecting-IP`).
  - The callback needs the random 128-bit `state` from the page. It works
    once, within an hour.
  - The owner reaches the pages through `ssh -L`. The redirect URL is built
    from that loopback `Host`.
  - Pages are `no-store`, `no-referrer`, frame-denied, and run under a
    script-free CSP.
- **Precedence.** A saved App wins. `MUSTER_LOGS_GITHUB_TOKEN` still works
  when no App is saved. `MUSTER_LOGS_GITHUB_REPO` stays required, and
  `MUSTER_LOGS_GITHUB_WEB` joins `MUSTER_LOGS_GITHUB_API` for GitHub
  Enterprise.

## Alternatives

- **The owner pastes a token, typed on the host.** This works and stays as
  the fallback. It still means handling a secret, renewing it before it
  expires, and getting no notifications.
- **Each reporter signs in with their own GitHub account** (device flow on
  the desktop). The repository is private, so each reporter would need
  write access to it, and each desktop would hold a GitHub token. It also
  reverses the choice in ADR 0391 that the collector files reports.
- **An App created by hand on GitHub.** The owner would then download the
  key and copy it to the host: the same secret handling this ADR removes.
- **Setup on the public name behind a password.** That exposes a
  credential-bearing flow to the internet for a one-time step. The SSH
  tunnel uses access the owner already has.

## Consequences

- The owner authorizes twice on GitHub, "Create GitHub App" and "Install",
  and never sees a secret. Nothing expires that the owner must renew.
- Issues are opened by `muster-reports-<hex>[bot]`, so the owner is notified
  of new reports.
- If v is compromised, the attacker can mint tokens for the App's
  installation. That is the reports repository unless the owner installs
  the App more widely. A token on v carried the same exposure. Uninstalling
  or deleting the App on GitHub revokes it at once.
- Replacing the App takes the owner's hand: delete it on GitHub, remove
  `github-app.json`, and restart.
- Tests make a throwaway RSA key with the `openssl` CLI, because no private
  key belongs in source control (`docs/PUBLIC_CONTENT.md`). A machine
  without `openssl` fails those tests with that message.

## Verification

- **Source and tests:** `cargo fmt --check`, `cargo clippy -p muster-logs
  --features server --all-targets -D warnings` and `cargo test -p
  muster-logs --features server` pass, 60 tests, in a Debian bookworm
  container on an arm64 Mac. `cargo check -p muster-logs
  --no-default-features`, the client half musterd links, passes. The new
  tests use a fake GitHub API on loopback that checks every JWT against the
  test key. They cover:
  - setup through the pages, with a forged `state` refused and a replay
    refused;
  - two reports filed with one installation token scoped to one
    repository;
  - an App that is not installed, shown on the page and answering 502;
  - a saved file that is never replaced;
  - proxy headers and a public `Host` answering 404;
  - JWT claims and signature, key and slug checks, and `Debug` output
    without secrets.
- **Deployment:** on 2026-12-07 the cross-built collector was installed on v.
  Its journal says reports are off until the App is set up.
  - Over `ssh -L` the setup page answers 200 with the `no-store` and CSP
    headers, and its forms post to `https://github.com/settings/apps/new`
    and to the organization variant. The manifest's `redirect_url` names
    the tunnel's own port.
  - Through Cloudflare, `/setup/github` answers 404, `/healthz` 200, and
    `POST /v1/reports` 503.
- **Owner's setup:** on 2026-12-07 the owner opened the setup page over the
  tunnel and created the App, named `muster-reports` (id 6097669), under
  their account. They installed it on `psyche08/muster-reports`.
  - The collector logged `set up for psyche08/muster-reports` and then
    `is installed on psyche08/muster-reports`.
  - It saved `github-app.json` as `muster-logs:muster-logs 0600`, holding
    only `id`, `pem` and `slug`.
  - The installed page answered `Reports are filed in
    psyche08/muster-reports by muster-reports[bot]`.
  - After a restart, the journal shows `filed in psyche08/muster-reports via
    https://api.github.com as GitHub App muster-reports`. Through
    Cloudflare, an empty `POST /v1/reports` now answers 400 instead of 503.
- **Pending:** a real report filed end to end from a desktop.
