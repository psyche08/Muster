#!/bin/sh
# Installs musterd, muster and (optionally) the relay on a Linux server.
#   sudo MUSTER_USER=operator MUSTER_RELAY=relay.example.com:9443 MUSTER_NAME=box scripts/install-linux.sh
# Then, as the chosen user: muster --socket /var/lib/muster/musterd.sock join "<invite>"
# (create the network on a Mac or Windows PC: a Linux device is controlled
# only, ADR 0003), and open the ports members may reach, e.g.
#   muster --socket /var/lib/muster/musterd.sock policy --open-port tcp/22
# Configure the per-account OpenSSH login command as described in docs/OPENSSH.md.
set -eu
cd "$(dirname "$0")/.."
[ "$(id -u)" = 0 ] || { echo "run as root"; exit 2; }
# A Linux device signs with the TPM and nothing else (ADR 0003).
[ -c /dev/tpmrm0 ] || {
  echo "no TPM 2.0 resource manager (/dev/tpmrm0): enable the TPM in the firmware setup"
  exit 2
}
: "${MUSTER_RELAY:?set MUSTER_RELAY=host:port}"
: "${MUSTER_NAME:=$(hostname -s)}"
owner=${MUSTER_USER:-${SUDO_USER:-}}
case "$owner" in
  ''|[!a-zA-Z_]*|*[!a-zA-Z0-9_-]*) echo "set MUSTER_USER to a local account name"; exit 2 ;;
esac
uid=$(id -u "$owner")
[ "$uid" != 0 ] || { echo "the Muster account must be non-root"; exit 2; }
home=$(getent passwd "$owner" | cut -d: -f6)
case "$home" in
  /|*[!a-zA-Z0-9_./-]*|'') echo "unsupported home path"; exit 2 ;;
esac
[ -d "$home" ] && [ "$(realpath "$home")" = "$home" ] || { echo "invalid account home"; exit 2; }
[ "$(systemctl --version | awk 'NR==1 {print $2}')" -ge 253 ] || { echo "systemd OpenFile support required"; exit 2; }
command -v setfacl >/dev/null || { echo "install the acl package first"; exit 2; }
if [ -d /var/lib/muster ] && [ "$(stat -c %u /var/lib/muster)" != "$uid" ]; then
  echo "migrate the existing state directory to the chosen account before changing the service user"
  exit 2
fi
if [ -s /etc/muster/authorized_keys ]; then
  echo "retire the legacy SSH export as described in docs/OPENSSH.md before upgrading"
  exit 2
fi
cargo build --release -p musterd -p muster-cli -p muster-relay
install -d /opt/muster/bin /etc/muster
out="${CARGO_TARGET_DIR:-target}/release"
install -m 0755 "$out/musterd" "$out/muster" "$out/muster-relay" /opt/muster/bin/
setfacl -m "u:$owner:rx,g::---,o::---" /opt/muster/bin/muster /opt/muster/bin/musterd
ln -sf /opt/muster/bin/muster /usr/local/bin/muster
umask 077
printf 'MUSTER_RELAY=%s\nMUSTER_NAME=%s\n' "$MUSTER_RELAY" "$MUSTER_NAME" > /etc/muster/musterd.env
chmod 0600 /etc/muster/musterd.env
sed -e "s/^User=muster$/User=$owner/" \
    -e "s/^Environment=MUSTER_SERVICE_UID=.*/Environment=MUSTER_SERVICE_UID=$uid/" \
    -e "s|^ReadWritePaths=/@MUSTER_HOME@$|ReadWritePaths=$home|" \
    deploy/linux/musterd.service > /etc/systemd/system/musterd.service
chmod 0644 /etc/systemd/system/musterd.service
systemd-analyze verify /etc/systemd/system/musterd.service
systemctl daemon-reload
systemctl enable musterd
systemctl restart musterd
echo "musterd running; socket /var/lib/muster/musterd.sock"
