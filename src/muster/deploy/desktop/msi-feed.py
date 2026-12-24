"""Write the full x64 Release MSI feed. Sign the feed on the release Mac."""
import argparse
import hashlib
import json
from pathlib import Path
import re

FEED = 'msi.win-x64.json'
UPGRADE = '{4A7EEB7D-76C7-4F19-9E56-0304154596A2}'
VERSION = r'(?:0|[1-9]\d{0,2})\.(?:0|[1-9]\d{0,2})\.(?:0|[1-9]\d{0,4})'
MAX_PACKAGE = 1024 * 1024 * 1024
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


def entry(directory, target, *, managed_only=False):
    if (directory / 'local-build.txt').exists():
        raise ValueError('local runtime builds cannot enter the update feed')
    if not isinstance(target, str) or not re.fullmatch(VERSION, target, re.ASCII):
        raise ValueError('unexpected MSI feed version')
    version(target)
    path = directory / f'Muster-{target}-x64.msi'
    size = path.stat().st_size
    if not 0 < size <= MAX_PACKAGE:
        raise ValueError('unexpected MSI size')
    # Format check only. The packaging job verifies Authenticode and the
    # release key authorizes the exact MSI digest for the service.
    with path.open('rb') as stream:
        if stream.read(8) != COMPOUND:
            raise ValueError('expected an MSI')
        carry = b''
        while chunk := stream.read(1024 * 1024):
            if SIGNATURE_STREAM in carry + chunk:
                break
            carry = chunk[-len(SIGNATURE_STREAM):]
        else:
            if not managed_only:
                raise ValueError('sign the MSI before publishing it')
    return dict(upgrade_code=UPGRADE, version=target, file=path.name, size=size, sha256=sha256(path))


def check(feed, directory, *, managed_only=False):
    if not isinstance(feed, dict) or feed != entry(directory, feed.get('version'), managed_only=managed_only):
        raise ValueError('MSI release metadata or checksum mismatch')


def write(directory, target, *, managed_only=False):
    feed = entry(directory, target, managed_only=managed_only)
    (directory / FEED).write_text(json.dumps(feed, indent=2) + '\n', encoding='utf-8')
    return feed


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('directory', type=Path)
    parser.add_argument('--version', required=True)
    parser.add_argument('--managed-only', action='store_true',
                        help='authorize a service update without Authenticode, never a bootstrap installer')
    args = parser.parse_args()
    try:
        feed = write(args.directory, args.version, managed_only=args.managed_only)
    except ValueError as error:
        parser.error(str(error))
    print(f'Wrote {FEED}: {feed["file"]}')


if __name__ == '__main__':
    main()
