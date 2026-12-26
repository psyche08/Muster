#!/bin/sh
# Builds the AppKit fixture into the directory given.
#   tests/harness/ax_backend/build_native.sh <dir>
set -eu
here=$(cd "$(dirname "$0")" && pwd)
app="$1/AXFixture.app/Contents"
mkdir -p "$app/MacOS"
cp "$here/native/Info.plist" "$app/Info.plist"
swiftc -O -o "$app/MacOS/AXFixture" "$here/native/main.swift"
echo "$1/AXFixture.app"
