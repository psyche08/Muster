#!/bin/bash
set -euo pipefail
# VPK is a pinned 1.2.158 executable/wrapper, not a shell command string.
: "${VPK:?Set VPK to Velopack 1.2.158 executable}"
: "${SIGN_IDENTITY:?Set Developer ID Application identity}"
: "${MUSTER_RELEASE_KEY:?Set the offline P-256 feed signing key path}"
if [ "$#" -ne 3 ]; then echo 'usage: package-macos.sh Muster.app 1.0.9[-beta1] output-directory' >&2; exit 2; fi
app=$1
version=$2
output=$3
# The package version is the bundle's version, optionally with a prerelease
# label (1.7.0-beta1); Apple bundles cannot carry the label themselves.
bundle_version=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$app/Contents/Info.plist")
case "$version" in
  "$bundle_version"|"$bundle_version"-[0-9A-Za-z]*) ;;
  *) echo "package version $version does not match bundle version $bundle_version" >&2; exit 2;;
esac
case "$(uname -m)" in arm64) channel=osx-arm64;; x86_64) channel=osx-x64;; *) exit 2;; esac
"$VPK" --help | head -8 | /usr/bin/grep -q '1.2.158' || { echo 'Velopack 1.2.158 required' >&2; exit 2; }
# Never package a daemon that drops an earlier release's source or fixes.
"$(dirname "$0")/verify-release.sh" "$app"
# Preserve Xcode-expanded keychain groups; the source plist has build variables.
# vpk 1.2.158 refuses a --signEntitlements path whose name does not end in
# `.entitlements`, which a bare mktemp name does not.
entitlements_dir=$(mktemp -d)
entitlements="$entitlements_dir/exported.entitlements"
trap 'rm -rf "$entitlements_dir"' EXIT
swift "$(dirname "$0")/check-presence-signing.swift" "$app" --export-entitlements "$entitlements"
# Every Mac release carries file protection (ADR 0023); MUSTER_FILEGUARD=NO
# packages a build without it on purpose.
if [ "${MUSTER_FILEGUARD:-YES}" = YES ]; then python3 "$(dirname "$0")/check-fileguard.py" "$app"; fi
# The site's build carries the default policy it was built with, GitHub's
# none (ADR 0023): name the same file here as for the build, or nothing.
bundled="$app/Contents/Resources/FileGuardDefaultPolicy.json"
if [ -n "${MUSTER_FILEGUARD_DEFAULT_POLICY:-}" ]; then
  cmp -s "$MUSTER_FILEGUARD_DEFAULT_POLICY" "$bundled" || { echo "$app does not carry $MUSTER_FILEGUARD_DEFAULT_POLICY as its default file protection policy" >&2; exit 2; }
elif [ -e "$bundled" ]; then
  echo "$app carries a default file protection policy; a GitHub package carries none, and a site package names it in MUSTER_FILEGUARD_DEFAULT_POLICY" >&2; exit 2
fi
# The GPL engines' corresponding source is published beside the packages, not
# in the app (ADR 0016). The app's notice names the archive and its SHA-256;
# the build left it in HostSources beside the app unless
# MUSTER_HOST_SOURCES_DIR names another directory.
notice="$app/Contents/Resources/ThirdParty/Host-Sources.txt"
[ ! -e "$app/Contents/Resources/ThirdParty/Host-Sources.tar.gz" ] || { echo "$app still carries its source archive; rebuild it" >&2; exit 2; }
[ -f "$notice" ] || { echo "$app has no corresponding source notice at $notice" >&2; exit 2; }
sources_name=$(sed -n 's/^  File:    //p' "$notice")
sources_sha=$(sed -n 's/^  SHA-256: //p' "$notice")
case "$sources_name" in Muster-Host-Sources-macos-*.tar.gz) ;; *) echo "unexpected source archive name in $notice" >&2; exit 2;; esac
sources_dir=${MUSTER_HOST_SOURCES_DIR:-$(dirname "$app")/HostSources}
[ -f "$sources_dir/$sources_name" ] || { echo "no $sources_name in $sources_dir; set MUSTER_HOST_SOURCES_DIR" >&2; exit 2; }
[ "$(shasum -a 256 "$sources_dir/$sources_name" | cut -d' ' -f1)" = "$sources_sha" ] || { echo "$sources_dir/$sources_name does not match $notice" >&2; exit 2; }
# Release executables ship stripped (ADR 0018); their symbols live in the
# dSYMs the build wrote beside the app (MUSTER_DSYM_DIR overrides). Each
# stripped executable must have a dSYM with its UUID before anything ships.
dsym_dir=${MUSTER_DSYM_DIR:-$(dirname "$app")}
dsyms=()
for exe in MacOS/Muster MacOS/musterd Helpers/muster Helpers/muster-panel Helpers/muster-browser-host Helpers/muster-codex-desktop Helpers/l4forwarder; do
  name=$(basename "$exe"); [ "$name" = Muster ] && name=Muster.app
  dsym="$dsym_dir/$name.dSYM"
  uuid=$(xcrun dwarfdump --uuid "$app/Contents/$exe" | awk '{print $2}')
  [ -d "$dsym" ] && xcrun dwarfdump --uuid "$dsym" | grep -q "UUID: $uuid " || { echo "no dSYM matching $exe ($uuid) in $dsym_dir; set MUSTER_DSYM_DIR" >&2; exit 2; }
  dsyms+=("$dsym")
done
args=(pack --packId Muster --packTitle Muster --packVersion "$version" --packDir "$app" --mainExe Muster --runtime "$channel" --channel "$channel" --delta None --noInst --outputDir "$output" --signAppIdentity "$SIGN_IDENTITY" --signDisableDeep --signEntitlements "$entitlements")
if [ -n "${MUSTER_NOTARY_PROFILE:-}" ]; then args+=(--notaryProfile "$MUSTER_NOTARY_PROFILE"); fi
"$VPK" "${args[@]}"
# Velopack re-signs the bundle without --deep: the extension must keep its own signature.
if [ "${MUSTER_FILEGUARD:-YES}" = YES ]; then python3 "$(dirname "$0")/check-fileguard.py" "$output/Muster-$channel-Portable.zip"; fi
python3 "$(dirname "$0")/sign-feed.py" "$output/releases.$channel.json" --key "$MUSTER_RELEASE_KEY"
# Publish it with the packages: GitHub release assets and the site's desktop/.
cp "$sources_dir/$sources_name" "$output/$sources_name"
echo "corresponding source: $output/$sources_name"
# Kept with the release, not published: symbolication needs these (ADR 0018).
mkdir -p "$output/symbols"
symbols_stage=$(mktemp -d)
for dsym in "${dsyms[@]}"; do ditto "$dsym" "$symbols_stage/$(basename "$dsym")"; done
ditto -c -k "$symbols_stage" "$output/symbols/Muster-$version-$channel-dSYMs.zip"
rm -rf "$symbols_stage"
echo "symbols: $output/symbols/Muster-$version-$channel-dSYMs.zip"
