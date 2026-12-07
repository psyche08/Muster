#!/bin/sh
# Install the log collector (ADR 0228, 0391, 0394): plain HTTP on 127.0.0.1:9180,
# behind nginx on v.linsheng.dev, which serves muster-logs-cdn.linsheng.dev
# to Cloudflare.
# nginx itself is configured by hand from nginx-muster-logs.conf (README).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
src=$(cd "$here/../.." && pwd)
# cargo's output: $CARGO_TARGET_DIR when set (sudo drops it unless kept),
# else the workspace's own target/.
bin="${CARGO_TARGET_DIR:-$src/target}/release/muster-logs"
[ -x "$bin" ] || { echo "build first: cargo build --release -p muster-logs" >&2; exit 1; }
[ "$(id -u)" = 0 ] || { echo "run as root" >&2; exit 1; }
install -d /opt/muster/bin /etc/muster
id muster-logs >/dev/null 2>&1 || useradd --system --home /nonexistent --shell /usr/sbin/nologin muster-logs
# Replace atomically; never overwrite an executing ELF file in place.
install -m 0755 "$bin" /opt/muster/bin/muster-logs.new
mv -f /opt/muster/bin/muster-logs.new /opt/muster/bin/muster-logs
if [ ! -f /etc/muster/logs.env ]; then
  install -m 0640 -o root -g muster-logs "$here/muster-logs.env" /etc/muster/logs.env
fi
install -m 0644 "$here/muster-logs.service" /etc/systemd/system/muster-logs.service
systemctl daemon-reload
systemctl enable muster-logs
systemctl restart muster-logs
listen=$(sed -n 's/^LOGS_LISTEN=//p' /etc/muster/logs.env)
if command -v curl >/dev/null 2>&1; then
  tries=0
  until curl -fsS "http://$listen/healthz" >/dev/null 2>&1; do
    tries=$((tries + 1))
    [ "$tries" -lt 10 ] || { echo "collector not answering on $listen" >&2; exit 1; }
    sleep 1
  done
fi
systemctl --no-pager --lines=5 status muster-logs
if ! grep -q '^MUSTER_LOGS_GITHUB_REPO=.' /etc/muster/logs.env; then
  echo "problem reports: off (503) until /etc/muster/logs.env sets MUSTER_LOGS_GITHUB_REPO (README)."
elif [ -f /var/lib/muster-logs/github-app.json ] ||
  grep -q '^MUSTER_LOGS_GITHUB_TOKEN=.' /etc/muster/logs.env; then
  echo "problem reports: configured; journalctl -u muster-logs shows how they are filed."
else
  echo "problem reports: off (503) until the GitHub App is set up at http://$listen/setup/github over an SSH tunnel (README)."
fi
echo "log collector: http://$listen (loopback). Next: nginx-muster-logs.conf, see README."
