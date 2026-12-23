#!/bin/sh
# Builds Muster.app for macOS signed with the Developer ID identity and
# installs it into /Applications together with the Locked Use system plugin.
# TCC and launchd keep a stable identity for the bundled daemon. The plugin
# installation is requested by musterd through its SMAppService root helper.
# launchd runs musterd from the system LaunchAgent
# /Library/LaunchAgents/dev.linsheng.musterd.plist (ADR 0018).
# This script never writes it: when it is usable and already matches the
# new bundle the daemon is loaded again as the console user; otherwise
# the app requests administrator approval to generate a new plist.
#
#   scripts/install-mac.sh                       # Developer ID Application: <team 89LGY6BD53>
#   TEAM=XXXXXXXXXX scripts/install-mac.sh
#
# Prerequisites, all of them (the build phase fails on a missing one):
#   scripts/build-ffi.sh                                       # the Rust core
#   cd src/muster && cargo build --release -p musterd --features sep
#   cd src/muster && cargo build --release -p muster-cli       # Helpers/muster
#   cd src/muster && cargo build --release -p muster-browser   # browser host
#   cd src/muster && cargo build --release -p muster-platform --bin muster-panel
#                                                              # Helpers/muster-panel
#   cd addons/l4forwarder && cargo build --release --locked
# all in one shell: with CARGO_TARGET_DIR set they land there and the build
# reads them from there, else from each workspace's target/ (ADR 0001).
# The app's provisioning profile (MUSTER_MAC_PROFILE, default "Muster
# Developer ID Presence G2") must be installed, or xcodebuild refuses the
# Presence entitlement ("requires a provisioning profile"); see
# docs/PRESENCE_ENROLLMENT.md. File protection is built in (ADR
# 0023): the extension's profile (MUSTER_FILEGUARD_PROFILE, default "Muster
# File Guard Developer ID") must be installed too, and the app's must carry
# the system-extension entitlement. MUSTER_FILEGUARD=NO leaves it out.
# MUSTER_FILEGUARD_DEFAULT_POLICY names a rule set exported with Settings ›
# 文件保护 › 导出策略 for the app to carry as its default policy, as the
# site's builds do; GitHub's carry none. The Developer ID certificate has to be in the login keychain -- unlock it
# yourself if signing fails with errSecInternalComponent.
set -eu
default_policy="${MUSTER_FILEGUARD_DEFAULT_POLICY:-}"
if [ -n "$default_policy" ]; then
  [ -f "$default_policy" ] || { echo "no file at $default_policy" >&2; exit 1; }
  default_policy="$(cd "$(dirname "$default_policy")" && pwd)/$(basename "$default_policy")"
fi
cd "$(dirname "$0")/.."
install_uid=$(id -u)
[ "$install_uid" -gt 0 ] || { echo "Run this script as the console user; SMAppService manages privileged helper approval." >&2; exit 1; }
team="${TEAM:-89LGY6BD53}"
identity=$(security find-identity -v -p codesigning | grep "Developer ID Application" | grep "($team)" | head -1 | sed -E 's/.*"(.*)"/\1/')
[ -n "$identity" ] || { echo "no Developer ID Application identity for team $team in the keychain" >&2; exit 1; }
xcodegen generate
# project.pbxproj is generated from project.yml on every build, so a version or
# setting edited in the generated project is reverted right here, silently.
# That is how 1.1.20 (110) came back as 1.1.15 (105); say so instead (ADR 0021).
if git rev-parse --is-inside-work-tree >/dev/null 2>&1 &&
   ! git diff --quiet -- Muster.xcodeproj/project.pbxproj; then
  echo "Muster.xcodeproj/project.pbxproj no longer matches project.yml:" >&2
  git --no-pager diff --stat -- Muster.xcodeproj/project.pbxproj >&2
  echo "move the edit into project.yml, or commit the regenerated project." >&2
  exit 1
fi
fileguard="${MUSTER_FILEGUARD:-YES}"
mac_profile="${MUSTER_MAC_PROFILE:-Muster Developer ID Presence G2}"
fileguard_profile="${MUSTER_FILEGUARD_PROFILE:-Muster File Guard Developer ID}"
scheme=MusterMac
[ "$fileguard" = YES ] && scheme=MusterMacFileGuard
xcodebuild -project Muster.xcodeproj -scheme "$scheme" -configuration Release \
  -derivedDataPath build/DerivedData CODE_SIGN_STYLE=Manual "DEVELOPMENT_TEAM=$team" \
  "CODE_SIGN_IDENTITY=$identity" OTHER_CODE_SIGN_FLAGS=--timestamp \
  "MUSTER_FILEGUARD=$fileguard" "MUSTER_MAC_PROFILE=$mac_profile" \
  "MUSTER_FILEGUARD_PROFILE=$fileguard_profile" \
  "MUSTER_FILEGUARD_DEFAULT_POLICY=$default_policy" build
app=build/DerivedData/Build/Products/Release/Muster.app
codesign --verify --deep --strict "$app"
if [ "$fileguard" = YES ]; then
  /usr/bin/python3 ../../../muster/deploy/desktop/check-fileguard.py "$app"
fi
plugin="$app/Contents/PlugIns/MusterLockedUse.bundle"
installer="$app/Contents/Resources/LockedUse/install.py"
socket="$HOME/Library/Application Support/Muster/locked-use.sock"
# Validate policy and signature before replacing the app.
/usr/bin/python3 "$installer" "$plugin" "$socket" "$install_uid"
# Keep the normal first launch. During replacement, an unknown foreground
# owner defaults to a hidden launch, just as in install-staged-macos.py.
set -- /Applications/Muster.app
if [ -d /Applications/Muster.app ]; then
  front=$(/usr/bin/osascript -l JavaScript -e "ObjC.import('AppKit'); $.NSWorkspace.sharedWorkspace.frontmostApplication.executableURL.path.js" 2>/dev/null || true)
  if [ "$front" != /Applications/Muster.app/Contents/MacOS/Muster ]; then
    set -- -n -g -j /Applications/Muster.app
  fi
fi
# Stop the daemon that the previous copy registered, then replace the app.
# pkill only asks; a SwiftUI app takes a moment to go. Deleting the bundle
# while it is still running strands it: Launch Services loses the bundle, the
# process keeps its event loop but no window-server connection, and the Dock
# shows it as not responding forever (ADR 0021). So wait for it to leave,
# escalating once, and refuse to delete the bundle while anything holds it.
pkill -x Muster >/dev/null 2>&1 || true
waited=0
while pgrep -x Muster >/dev/null 2>&1; do
  waited=$((waited + 1))
  if [ "$waited" -eq 10 ]; then
    pkill -KILL -x Muster >/dev/null 2>&1 || true
  fi
  if [ "$waited" -gt 20 ]; then
    echo "Muster is still running after SIGTERM and SIGKILL; not replacing the bundle underneath it." >&2
    exit 1
  fi
  sleep 0.5
done
old_pid=$(/usr/bin/python3 scripts/update_launchagent.py current-pid)
if ! launchctl bootout "gui/$(id -u)/dev.linsheng.musterd"; then
  [ "$old_pid" = 0 ] || { echo "Could not stop the running musterd; aborting installation." >&2; exit 1; }
fi
rm -rf /Applications/Muster.app
ditto "$app" /Applications/Muster.app
agent=/Library/LaunchAgents/dev.linsheng.musterd.plist
template=/Applications/Muster.app/Contents/Resources/SystemLaunchAgent/dev.linsheng.musterd.plist
if [ -f "$agent" ] && [ "$(stat -f %u "$agent")" = 0 ] && cmp -s "$agent" "$template" \
    && ! /usr/bin/xattr -p com.apple.quarantine "$agent" >/dev/null 2>&1; then
  # Unchanged, usable definition: no password, the user's own launchd domain.
  /usr/bin/python3 scripts/update_launchagent.py restore "$old_pid"
  echo "musterd loaded from $agent"
else
  echo "musterd's system LaunchAgent is missing, outdated, or quarantined."
  echo "Muster will request the administrator's approval to write a new plist when it opens."
fi
echo "Locked Use installation will be verified by musterd through the root helper after launch."
echo "installed /Applications/Muster.app ($(codesign -dv /Applications/Muster.app 2>&1 | grep Authority= | head -1))"
# LaunchServices needs a moment after the bundle is replaced (-609 otherwise).
for _ in 1 2 3 4 5; do
  sleep 2
  # A CLI/developer MUSTER_DIR override means "manually managed daemon" to
  # the GUI. This installer targets the production bundle; do not leak it.
  if [ "$1" = -n ] && pgrep -x Muster >/dev/null; then break; fi
  env -u MUSTER_DIR open "$@" 2>/dev/null && break
done
