# Deploying muster-logs

Use the same private `MUSTER_LOG_HOST` for the release build and the Nginx
template. Render it with [the deployment helper](../../../../docs/DESKTOP_UPDATES.md#private-service-hosts).
`MUSTER_LOG_ORIGIN` denotes the operator's separate origin server.

`muster-logs` is the collector for desktop log uploads
([ADR 0022](../../../../docs/adr/0022-diagnostics.md)) and for
problem reports (ADR 0022, [below](#problem-reports)).
Release builds of musterd send to
**`https://${MUSTER_LOG_HOST}/v1/logs`**, once an hour
([ADR 0022](../../../../docs/adr/0022-diagnostics.md)).
The collector runs on `${MUSTER_LOG_ORIGIN}`, and Cloudflare proxies the name.

```text
device ──TLS──▶ Cloudflare edge ──TLS (Full strict)──▶ ${MUSTER_LOG_ORIGIN}:443
   IPv4: nginx stream (ssl_preread) ─▶ 127.0.0.1:8443 ─┐
   IPv6: [::]:443 ─────────────────────────────────────┤ nginx http, SNI muster-logs-cdn
                                                       └─ http ─▶ 127.0.0.1:9180 muster-logs serve --plain
```

On v, port 443 already belongs to nginx. For IPv4 it is a `stream` block that
routes by SNI and sends unknown names to `127.0.0.1:8443`. For IPv6 it is an
`http` listener. The collector's server block listens on both, so it needs no
port of its own. nginx terminates the origin TLS and passes the upload to the
collector on loopback, with the client's address in `X-Real-IP`, taken from
Cloudflare's `CF-Connecting-IP`.

## What arrives

Each upload is one `POST` of a signed envelope (`application/x-muster-logs`).
It holds what the device's log files gained since its last acknowledged
upload: whole lines only, at most 2 MiB of raw text per file. The text is
already redacted on the device:

- credentials, tokens, keys and email addresses are removed;
- device names, account names, user paths, MAC addresses and public IP
  addresses are replaced with per-device pseudonyms.

The collector:

- verifies the device signature, the payload digest and every chunk's
  length;
- drops ranges it already holds;
- appends the rest as gzip members.

## Layout

```text
/var/lib/muster-logs/networks/<network id | unjoined>/<device id>/
    device.json                 kind, version, commit, OS, first/last upload
    state.json                  per-file high-water marks, today's bytes
    <YYYY-MM-DD>/musterd.log.gz app.log.gz  l4forwarder.log.gz
```

Read a day with `zcat` (the members concatenate). The network id is the hex
genesis hash a member sees in its roster. The device id is the hex SHA-256 of
the device's public key.

```bash
sudo zcat /var/lib/muster-logs/networks/<network>/<device>/2026-11-17/musterd.log.gz | less
```

The network id is what the device claims. The signature proves the device
key, not membership of that network.

## Install

Prerequisites, by hand:

1. In Cloudflare, a CNAME for `${MUSTER_LOG_HOST}` → `${MUSTER_LOG_ORIGIN}`. Leave it
   **DNS only** until the origin answers, then turn on **Proxied**. The
   zone's SSL mode is Full (strict), so the origin needs a valid certificate.
2. On v, a certificate from the webroot. nginx serves
   `/.well-known/acme-challenge/` from `/var/www/acme` on port 80, and the
   existing `certbot-renew.timer` renews it:

   ```bash
   sudo mkdir -p /var/www/acme
   ```

   ```bash
   sudo certbot certonly --non-interactive --webroot -w /var/www/acme -d ${MUSTER_LOG_HOST} --deploy-hook "systemctl reload nginx"
   ```

v has one vCPU and 1 GiB of memory, too little for a Rust build. Cross-build
on an arm64 Mac with Apple's `container`, in Debian bookworm (glibc 2.36,
older than the host's 2.39). Inside the container, install
`gcc-x86-64-linux-gnu`, `libc6-dev-amd64-cross` and rustup with the
`x86_64-unknown-linux-gnu` target, point
`CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER` at `x86_64-linux-gnu-gcc`, and
build:

```bash
cargo build --locked --release -p muster-logs --target x86_64-unknown-linux-gnu
```

Pass `--dns` to `container run` if the container cannot resolve names. Copy
`target/x86_64-unknown-linux-gnu/release/muster-logs` and this directory to
v. Point `CARGO_TARGET_DIR` at a directory whose `release/muster-logs` is
that binary, and run the installer:

```bash
sudo CARGO_TARGET_DIR="$CARGO_TARGET_DIR" deploy/logs/install.sh
```

The installer:

1. creates the `muster-logs` system user;
2. installs `/opt/muster/bin/muster-logs`, `/etc/muster/logs.env` (once; an
   operator's edits are kept) and the systemd unit;
3. restarts the service and waits for `http://127.0.0.1:9180/healthz`.

It does not touch nginx. Copy the rendered `nginx-muster-logs.conf` to
`/etc/nginx/conf.d/muster-logs-cdn.conf` and reload:

```bash
sudo nginx -t
```

```bash
sudo systemctl reload nginx
```

Keep the body limit at 16 MiB and the `X-Real-IP` header: the collector
counts its per-address limits by that header. Behind the `stream` proxy every
IPv4 peer is `127.0.0.1`, so the header must come from `CF-Connecting-IP`. A
client that reaches v directly with this name can set that header itself,
which makes the per-address limits advisory (ADR 0022). The per-device limits
and the signatures do not depend on it. It trusts the header because it
listens on loopback only (`--plain` refuses any other address), so only
processes on the host reach it. Its only writable path is
`/var/lib/muster-logs` (mode 0700). Its outbound connections are not
filtered; see [Outbound network](#outbound-network). nginx reloads after a certificate
renewal as it does for its other sites; the collector holds no certificate.

No firewall change is needed: nothing new listens publicly.

Cloudflare answers 524 when the origin is silent for 100 s. nginx waits 95 s
for the collector, and the device waits 120 s.

## Limits and retention (`/etc/muster/logs.env`)

| Setting | Default | Meaning |
|---|---|---|
| `LOGS_LISTEN` | `127.0.0.1:9180` | plain HTTP listener for nginx; loopback only |
| `LOGS_RETENTION_DAYS` | `30` | day directories older than this are deleted hourly; the privacy page promises 30 |
| `LOGS_DEVICE_DAILY_MIB` | `128` | compressed MiB one device may add per UTC day |

Fixed in code:

- 12 uploads an hour per device;
- 240 an hour per client address (`X-Real-IP` from nginx);
- a 16 MiB body;
- `created_at` within 24 hours of the server clock;
- 256 concurrent connections.

A refusal for rate or quota answers 429. The device keeps its place and tries
again the next hour.

## Problem reports

A problem report is what an owner chooses to send from a desktop: a title, a
description, and up to 16 files (the tails of its logs and the sessions they
picked). The device redacts every file and signs the report with the device
key. musterd posts it to `https://${MUSTER_LOG_HOST}/v1/reports`
(`application/x-muster-report`).

The collector files each report as an issue in the owner's **private** GitHub
repository, as a GitHub App whose key only the collector holds
([ADR 0022](../../../../docs/adr/0022-diagnostics.md)).
Devices hold no GitHub credential.

```text
desktop ──TLS──▶ nginx ─▶ 127.0.0.1:9180  POST /v1/reports
                             ├─ /var/lib/muster-logs/reports/<day>/<id>/
                             └─ HTTPS ─▶ api.github.com: the files, then one issue
```

### Set up

1. Create a **private** repository for reports, for example
   `example-owner/muster-reports`. Keep it private: redaction works by
   pattern, and free text can still hold personal data.
2. Optionally create the label `report` in it. If GitHub refuses the issue
   for its label, the collector files it once more without labels.
3. Name the repository in `/etc/muster/logs.env` on the collector host, and
   restart:

   ```bash
   MUSTER_LOGS_GITHUB_REPO=example-owner/muster-reports
   ```

   ```bash
   sudo systemctl restart muster-logs
   ```

   The installer copies the template only when the file is missing, so a
   host installed earlier needs the line added by hand.
4. From your own computer, forward a local port to the collector over SSH,
   and keep the session open:

   ```bash
   ssh -N -L 9180:127.0.0.1:9180 collector-host
   ```

5. Open `http://127.0.0.1:9180/setup/github` in a browser signed in to
   GitHub as the repository's owner. Press the button for your account (or
   for the organization, if it owns the repository). GitHub shows the App it
   is about to create:
   - the name `muster-reports-<6 hex digits>`;
   - private, with no webhook;
   - permissions Contents and Issues, read and write, plus Metadata,
     read-only.

   Press **Create GitHub App**. GitHub sends the browser back through the
   tunnel, and the collector exchanges GitHub's one-time code for the App's
   id and private key. It saves them in
   `/var/lib/muster-logs/github-app.json` (mode 0600). The client secret and
   webhook secret GitHub also returns are not kept.
6. The browser goes on to the App's installation page. Choose **Only select
   repositories**, pick the reports repository, and press **Install**.
   GitHub returns to the setup page, which says
   `Reports are filed in … by muster-reports-…[bot]`. Close it and the SSH
   session.

The journal shows `problem reports: GitHub App … is installed on …`. From then
on, before filing, the collector signs a nine-minute JWT with the App's key,
looks up the installation, and takes an installation token for the
reports repository alone. It reuses that token for 50 minutes; GitHub's last an
hour. Nothing expires that the owner has to renew. Issues are opened by
`muster-reports-…[bot]`, so GitHub notifies the owner of each one.

nginx does not forward `/setup/…`. The collector also answers those paths
only on its plain loopback listener, only to a request whose `Host` is
`127.0.0.1`, `localhost` or `[::1]` and that carries no proxy header, and
only while no App is saved. The button works once, for an hour. To replace
the App, delete it on GitHub (Settings → Developer settings → GitHub Apps),
remove `github-app.json`, restart, and set up again. To revoke it at once,
uninstall or delete it on GitHub.

`MUSTER_LOGS_GITHUB_API` (default `https://api.github.com`) and
`MUSTER_LOGS_GITHUB_WEB` (default `https://github.com`) are only for a
GitHub Enterprise server. They must be https; plain http is accepted only
on loopback.

#### A token instead

Without a saved App, the collector files with `MUSTER_LOGS_GITHUB_TOKEN`
from `/etc/muster/logs.env` if it is set. Use a fine-grained personal access
token:

- only that repository;
- Contents and Issues, read and write;
- an expiry date.

Type it on the host yourself; never put it in `deploy/logs/muster-logs.env`
in the repository. A saved App takes precedence over a token. Issues then
appear under your own account, and GitHub does not notify you of your own
issues.

### What happens to a report

1. The collector verifies it like an upload: the signature under the report
   domain, the payload digest, file names and sizes, and `created_at` within
   24 hours of its clock. A name used twice, or the name `report.json`, is
   refused.
2. It stores the report:

   ```text
   /var/lib/muster-logs/reports/<YYYY-MM-DD>/
       counts.json          reports per device that UTC day
       <id>/report.json     the manifest without key and digest, the device id,
                            and issue_url once filed
       <id>/<name>          each file as the device redacted it (mode 0600)
   ```

   `<id>` is 16 random hex digits.
3. It commits each file to `reports/<YYYY-MM-DD>/<id>/<name>` in the
   repository, one commit per file (`Report <id>: <name>`). Then it opens one
   issue labelled `report`:
   - The title is the owner's title, or `Problem report from <kind>
     <version>` when it is empty. A zero-width joiner after each `@` keeps
     the title from mentioning anyone.
   - The body has four parts:
     - the description, in a fenced block inside a quote, so no Markdown,
       HTML, link or mention in it takes effect;
     - a table: report id, short device and network ids, kind, version,
       commit, OS and creation time;
     - links to the committed files, with their sizes;
     - a note that redaction is by pattern.

     File text never goes into the issue.
4. It answers the device.

| Answer | Meaning |
|---|---|
| 200 `{"id", "issue_url"}` | Filed. |
| 400 / 403 | Malformed, or a bad signature. |
| 413 | Larger than 12 MiB. |
| 429 | Over a limit below. |
| 502 `GitHub <step>: <status>` | Stored, but GitHub refused it or did not answer in time. The copy is kept; the journal has GitHub's message. |
| 503 `reports are not configured` | No repository, or neither an App nor a token. |

Limits, fixed in code:

- 3 reports an hour and 20 per UTC day per device. The daily count is kept in
  `counts.json`, so a restart does not reset it.
- 30 an hour per client address (`X-Real-IP`).
- 20 an hour from all devices together. A report is up to 17 writes to
  GitHub, and GitHub allows about 500 content-creating requests an hour.
- 16 files, 2 MiB of text each, and a 12 MiB body.
- One report at a time goes to GitHub, because concurrent commits to one
  branch conflict. Each report gets at most 90 s, and each request 20 s, which fits
  Cloudflare's 100 s.

The collector's copy follows `LOGS_RETENTION_DAYS`, as the logs do. The
committed files and the issues stay in the repository until the owner deletes
them.

### Outbound network

The unit used to carry `IPAddressDeny=any` and `IPAddressAllow=localhost`. It
no longer does, whether or not reports are configured. The reasons:

- Reports need HTTPS to `api.github.com`. systemd filters by address, not by
  name, and GitHub's API addresses change, so an allow list would break
  without warning.
- Dropping the filter only where reports are configured would need a manual
  drop-in. The installed unit would then differ from this one, and a
  forgotten drop-in would turn every report into a 502.
- The filter's inbound role is kept without it: `--plain` listens on loopback
  only, and nginx is the only way in.

Everything else in the hardening stays: a strict read-only system, one
writable directory, no new privileges, no capabilities, and only IP and Unix
sockets. What is lost is the egress block: a compromised collector could open
outbound connections. A host that never files reports can restore the filter
with a drop-in:

```ini
# /etc/systemd/system/muster-logs.service.d/loopback-only.conf
[Service]
IPAddressDeny=any
IPAddressAllow=localhost
```

### Test

- In the source tree, against a fake GitHub API on loopback (no real GitHub
  contact):

  ```bash
  cargo test -p muster-logs --features server server::
  ```

- On the host, without filing anything:

  ```bash
  curl -sS -X POST https://${MUSTER_LOG_HOST}/v1/reports
  ```

  `not a muster upload of this kind` (400) means reports are configured;
  `reports are not configured` (503) means they are not.
- End to end: send a report from a desktop. The issue appears in the
  repository, and the journal shows `report <id> stored` and `report <id>
  filed`:

  ```bash
  journalctl -u muster-logs --no-pager | grep 'report '
  ```

## Check

```bash
curl -sS https://${MUSTER_LOG_HOST}/healthz
```

```bash
journalctl -u muster-logs -n 50 --no-pager
```

`refused upload: …` and `refused report: …` lines at info level name the
reason, for example a bad signature (403) or a malformed body (400). Storage
errors, and reports GitHub did not take, are warnings.

## Devices

- Release desktops upload by default. Phones never upload.
- Debug builds upload only with `--log-upload-url <URL>` or
  `MUSTER_LOG_UPLOAD=<URL>`.
- `muster-logs serve --listen 0.0.0.0:<port> --cert … --key …` still serves
  TLS directly, for a host without nginx.
- An owner switches uploads off with any of: `"enabled": false` in
  `log-upload.json` in the Muster data folder, `musterd --no-log-upload`, or
  `MUSTER_LOG_UPLOAD=off`.
- To preview locally what redaction does to a log file, without sending
  anything:

```bash
cargo run -p muster-logs --example redact_preview -- ~/Library/Logs/Muster/musterd.log
```
