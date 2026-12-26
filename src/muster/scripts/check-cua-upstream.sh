#!/bin/sh
# Checks that the Cua Driver files in muster-cua-ax are upstream's plus the
# recorded patch, and nothing else (crates/muster-cua-ax/UPSTREAM.md).
set -eu
crate=$(cd "$(dirname "$0")/../crates/muster-cua-ax" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
while read -r _ file; do
  cp "$crate/src/ax/$file" "$work/$file"
done < "$crate/upstream.sha256"
cd "$work"
patch -s -R -p1 < "$crate/upstream.patch"
shasum -a 256 -c "$crate/upstream.sha256"
