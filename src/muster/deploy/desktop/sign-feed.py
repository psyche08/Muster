#!/usr/bin/env python3
"""Sign a desktop update feed with an offline P-256 release key; never copy the key.

Velopack feeds (releases.<channel>.json) and the Windows Installer feed
(msi.win-x64.json, written by msi-feed.py; ADR 0021) are signed the same way:
P-256/SHA-256 over UTF8(file name) + LF + the exact JSON bytes.
"""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile

parser = argparse.ArgumentParser()
parser.add_argument('feed', type=Path)
parser.add_argument('--key', type=Path, required=True)
parser.add_argument('--managed-only', action='store_true', help='authorize an MSI update without Authenticode')
args = parser.parse_args()
MSI_FEED = 'msi.win-x64.json'
if args.managed_only and args.feed.name != MSI_FEED:
    parser.error('--managed-only applies only to the MSI feed')
gpui = args.feed.name.startswith('releases.gpui-')
if gpui:
    import gpui_package
    if args.feed.name not in gpui_package.FEEDS:
        parser.error('unknown GPUI release channel')
elif args.feed.name not in {f'releases.{p}.json' for p in ('osx-arm64', 'osx-x64', 'win-arm64', 'win-x64')} | {MSI_FEED}:
    parser.error('expected a platform/architecture release feed or the MSI feed')
data = args.feed.read_bytes()
feed = json.loads(data)


def sha256(path):
    digest = hashlib.sha256()
    with path.open('rb') as f:
        for block in iter(lambda: f.read(1024 * 1024), b''):
            digest.update(block)
    return digest.hexdigest()


if args.feed.name == MSI_FEED:
    # Same rules as msi-feed.py; it is imported, not repeated.
    import importlib.util
    spec = importlib.util.spec_from_file_location('msi_feed', Path(__file__).with_name('msi-feed.py'))
    msi_feed = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(msi_feed)
    try:
        msi_feed.check(feed, args.feed.parent, managed_only=args.managed_only)
    except ValueError as error:
        parser.error(str(error))
    count = 1
else:
    # Only full packages are allowed by the updater. Publish packages before feed.
    for asset in feed['Assets']:
        name = asset['FileName']
        if gpui:
            try:
                gpui_package.check(args.feed, asset)
            except (ValueError, KeyError) as error:
                parser.error(str(error))
        elif Path(name).name != name or '/' in name or '\\' in name or asset['PackageId'] != 'Muster' or asset['Type'] != 'Full':
            parser.error('unexpected update asset')
        package = args.feed.parent / name
        if package.stat().st_size != asset['Size'] or sha256(package) != asset['SHA256'].lower():
            parser.error('package size/checksum mismatch')
    count = len(feed['Assets'])
with tempfile.TemporaryDirectory(prefix='muster-feed-') as directory:
    payload = Path(directory) / 'payload'
    payload.write_bytes(args.feed.name.encode() + b'\n' + data)
    subprocess.run(['openssl', 'dgst', '-sha256', '-sign', str(args.key), '-out', str(args.feed) + '.sig', str(payload)], check=True)
    public_key = Path(__file__).resolve().parents[2] / 'crates/muster-app-core/src/desktop_update/release-public.pem'
    subprocess.run(['openssl', 'dgst', '-sha256', '-verify', str(public_key), '-signature', str(args.feed) + '.sig', str(payload)], check=True)
print(f'Signed {args.feed.name}: {count} packages')
