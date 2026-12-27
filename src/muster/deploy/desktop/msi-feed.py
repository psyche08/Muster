"""Write the full x64 Release MSI feed. Sign the feed on the release Mac.

With --test, write the feed of test versions, which test-feed.ps1 signs with
its own key (ADR 0021)."""
import argparse
import hashlib
import json
from pathlib import Path
import re

FEED = 'msi.win-x64.json'
TEST_FEED = 'msi.win-x64.test.json'
TEST_VERSIONS = Path(__file__).with_name('test-versions.txt')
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


def signed_tests(path):
    """The versions signed for the test channel so far and their digests."""
    lines = (line.partition('#')[0].split() for line in path.read_text(encoding='utf-8').splitlines())
    return dict(line for line in lines if line)


def check_number(feed, tests, *, test=False):
    """Test versions and releases share one sequence. A PC on the last test
    version takes only what is above it, and its MSI keeps its name for good."""
    last = max(tests, key=version, default=None)
    again = test and feed['version'] == last and feed['sha256'] == tests[last]
    if last and not again and version(feed['version']) <= version(last):
        raise ValueError(f'{feed["version"]} must be numbered above test version {last} (test-versions.txt)')


def check(feed, directory, *, managed_only=False):
    if not isinstance(feed, dict) or feed != entry(directory, feed.get('version'), managed_only=managed_only):
        raise ValueError('MSI release metadata or checksum mismatch')


def write(directory, target, *, managed_only=False, test=False, tests={}):
    # Only installed services read the test feed, as with --managed-only.
    feed = entry(directory, target, managed_only=managed_only or test)
    check_number(feed, tests, test=test)
    (directory / (TEST_FEED if test else FEED)).write_text(json.dumps(feed, indent=2) + '\n', encoding='utf-8')
    return feed


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('directory', type=Path)
    parser.add_argument('--version', required=True)
    channel = parser.add_mutually_exclusive_group()
    channel.add_argument('--managed-only', action='store_true',
                         help='authorize a service update without Authenticode, never a bootstrap installer')
    channel.add_argument('--test', action='store_true',
                         help='write the feed of test versions, for PCs whose administrator allows them')
    parser.add_argument('--test-versions', type=Path, default=TEST_VERSIONS, help=argparse.SUPPRESS)
    args = parser.parse_args()
    try:
        feed = write(args.directory, args.version, managed_only=args.managed_only, test=args.test,
                     tests=signed_tests(args.test_versions))
    except ValueError as error:
        parser.error(str(error))
    print(f'Wrote {TEST_FEED if args.test else FEED}: {feed["file"]}')


if __name__ == '__main__':
    main()
