#!/usr/bin/env python3
"""Write the Windows Installer patch feed (msi.win-x64.json; ADR 0418).

Run it in the publication directory after the release signing provider has
signed every patch: the feed records the size and SHA-256 of the signed bytes.
Then sign the feed with sign-feed.py, and publish the patches before the feed
and its signature.

    python3 msi-feed.py <publication-dir> --version 1.6.5
"""
import argparse
import hashlib
import json
from pathlib import Path
import re

FEED = 'msi.win-x64.json'
PRODUCT = '{85A4C336-C706-4CBC-A475-2E29F27B938B}'
VERSION = r'(?:0|[1-9]\d{0,2})\.(?:0|[1-9]\d{0,2})\.(?:0|[1-9]\d{0,4})'
NAME = re.compile(rf'Muster-({VERSION})-from-({VERSION})-x64\.msp', re.ASCII)
MAX_PATCH = 1024 * 1024 * 1024
# An MSP is an OLE compound file; Authenticode stores the signature in this
# stream. Its presence proves only that a signature was attached: Windows
# Installer verifies it against MsiPatchCertificate before elevating.
COMPOUND = bytes.fromhex('d0cf11e0a1b11ae1')
SIGNATURE_STREAM = '\x05DigitalSignature'.encode('utf-16-le')


def version(text):
    parts = tuple(int(p) for p in text.split('.'))
    if any(n > limit for n, limit in zip(parts, (255, 255, 65535))):
        raise ValueError(f'version {text} exceeds Windows Installer limits')
    return parts


def sha256(path):
    digest = hashlib.sha256()
    with path.open('rb') as f:
        for block in iter(lambda: f.read(1024 * 1024), b''):
            digest.update(block)
    return digest.hexdigest()


def signed(path):
    data = path.read_bytes()
    return data.startswith(COMPOUND) and SIGNATURE_STREAM in data


def entry(path, target):
    match = NAME.fullmatch(path.name)
    if not match or match[1] != target:
        raise ValueError(f'{path.name}: expected Muster-{target}-from-<baseline>-x64.msp')
    if version(match[2]) >= version(target):
        raise ValueError(f'{path.name}: the baseline must be older than the release')
    size = path.stat().st_size
    if not 0 < size <= MAX_PATCH:
        raise ValueError(f'{path.name}: unexpected size')
    if not signed(path):
        raise ValueError(f'{path.name}: sign the patch before publishing it')
    return dict(baseline=match[2], file=path.name, size=size, sha256=sha256(path))


def check(feed, directory):
    """The rules the updater applies (desktop_update/msi.rs), checked against
    the files beside the feed."""
    if set(feed) != {'product_code', 'version', 'patches'} or feed['product_code'] != PRODUCT:
        raise ValueError('unexpected MSI feed')
    target = feed['version']
    if not re.fullmatch(VERSION, target, re.ASCII):
        raise ValueError('unexpected MSI feed version')
    version(target)
    baselines = set()
    for patch in feed['patches']:
        if set(patch) != {'baseline', 'file', 'size', 'sha256'} or Path(patch['file']).name != patch['file']:
            raise ValueError('unexpected MSI feed entry')
        if entry(directory / patch['file'], target) != patch:
            raise ValueError(f'{patch["file"]}: size/checksum mismatch')
        if patch['baseline'] in baselines:
            raise ValueError(f'two patches for baseline {patch["baseline"]}')
        baselines.add(patch['baseline'])
    if not baselines:
        raise ValueError('no patches')


def write(directory, target):
    patches = [entry(p, target) for p in sorted(directory.glob(f'Muster-{target}-from-*-x64.msp'))]
    feed = dict(product_code=PRODUCT, version=target, patches=patches)
    check(feed, directory)
    (directory / FEED).write_text(json.dumps(feed, indent=2) + '\n', encoding='utf-8')
    return feed


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('directory', type=Path)
    parser.add_argument('--version', required=True)
    args = parser.parse_args()
    try:
        feed = write(args.directory, args.version)
    except ValueError as error:
        parser.error(str(error))
    baselines = ', '.join(p['baseline'] for p in feed['patches'])
    print(f'Wrote {FEED}: {feed["version"]} from {baselines}')


if __name__ == '__main__':
    main()
