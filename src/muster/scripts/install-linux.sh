#!/bin/sh
# Installs musterd, muster and (optionally) the relay on a Linux server.
#   sudo MUSTER_RELAY=relay.example.com:9443 MUSTER_NAME=box scripts/install-linux.sh
# Then: muster --socket /var/lib/muster/musterd.sock join "<invite>"
# (create the network on a Mac or Windows PC: a Linux device is controlled
# only, ADR 0404), and open the ports members may reach, e.g.
#   muster --socket /var/lib/muster/musterd.sock policy --open-port tcp/22
# Configure the per-account OpenSSH login command as described in docs/OPENSSH.md.
set -eu
cd "$(dirname "$0")/.."
[ "$(id -u)" = 0 ] || { echo "run as root"; exit 2; }
# A Linux device signs with the TPM and nothing else (ADR 0404).
[ -c /dev/tpmrm0 ] || {
  echo "no TPM 2.0 resource manager (/dev/tpmrm0): enable the TPM in the firmware setup"
  exit 2
}
: "${MUSTER_RELAY:?set MUSTER_RELAY=host:port}"
: "${MUSTER_NAME:=$(hostname -s)}"
cargo build --release -p musterd -p muster-cli -p muster-relay
install -d /opt/muster/bin /var/lib/muster /etc/muster
out="${CARGO_TARGET_DIR:-target}/release"
install -m 0755 "$out/musterd" "$out/muster" "$out/muster-relay" /opt/muster/bin/
ln -sf /opt/muster/bin/muster /usr/local/bin/muster
printf 'MUSTER_RELAY=%s\nMUSTER_NAME=%s\n' "$MUSTER_RELAY" "$MUSTER_NAME" > /etc/muster/musterd.env
install -m 0644 deploy/linux/musterd.service /etc/systemd/system/musterd.service
systemctl daemon-reload
systemctl enable --now musterd
echo "musterd running; socket /var/lib/muster/musterd.sock"
