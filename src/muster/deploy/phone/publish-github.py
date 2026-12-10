#!/usr/bin/env python3
"""Attach the Android APK and HarmonyOS HAP to the product's GitHub release,
where the phone update reminder looks for them (ADR 0419).

    publish-github.py v1.6.2 --apk app-release.apk --hap entry-default-signed.hap
    publish-github.py v1.6.2 --apk app-release.apk --publish

Without --publish it checks the packages, stages them under their release
names and prints what it would upload. The release must already exist: the
Mac release creates it, tagged at the build commit. Each package's version
name must equal the tag; an APK must carry a release signature. Packages
are uploaded before the merged SHA256SUMS, then GitHub's digest of every
uploaded file is compared with the staged one.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile

REPO = 'psyche08/Muster'
SUMS = 'SHA256SUMS'
TAG = re.compile(r'v(\d{1,9}\.\d{1,9}\.\d{1,9})')


def version_of(tag):
    match = TAG.fullmatch(tag)
    if not match:
        raise SystemExit(f'{tag}: expected a tag such as v1.6.2')
    return match.group(1)


def asset_name(platform, version):
    """The names `muster-app-core/src/app_update.rs` looks for."""
    return {
        'android': f'Muster-{version}-android.apk',
        'harmonyos': f'Muster-{version}-harmonyos.hap',
    }[platform]


def sha256(path):
    digest = hashlib.sha256()
    with open(path, 'rb') as f:
        for block in iter(lambda: f.read(1 << 20), b''):
            digest.update(block)
    return digest.hexdigest()


def merge_sums(existing, entries):
    """`existing` SHA256SUMS text with `entries` (name -> hex digest) replacing
    lines for the same names and appended otherwise."""
    lines, seen = [], set()
    for line in existing.splitlines():
        if not line.strip():
            continue
        # `<digest>  <name>`, or `<digest> *<name>` in binary mode.
        _, _, name = line.partition(' ')
        name = name[1:] if name[:1] in (' ', '*') else name
        if name in entries:
            lines.append(f'{entries[name]}  {name}')
            seen.add(name)
        else:
            lines.append(line)
    lines += [f'{digest}  {name}' for name, digest in entries.items() if name not in seen]
    return '\n'.join(lines) + '\n'


def hap_version(path):
    """The app version name packaged in a HAP's module.json."""
    with zipfile.ZipFile(path) as hap:
        return json.loads(hap.read('module.json'))['app']['versionName']


def build_tool(name):
    sdk = os.environ.get('ANDROID_HOME') or os.environ.get('ANDROID_SDK_ROOT') \
        or str(Path.home() / 'Library/Android/sdk')
    tools = sorted(Path(sdk, 'build-tools').glob(f'*/{name}'),
                   key=lambda p: [int(n) for n in re.findall(r'\d+', p.parent.name)])
    if not tools:
        raise SystemExit(f'{name} not found under {sdk}/build-tools')
    return str(tools[-1])


def apk_version(path):
    out = subprocess.check_output([build_tool('aapt2'), 'dump', 'badging', str(path)], text=True)
    match = re.search(r"versionName='([^']*)'", out)
    return match.group(1) if match else None


def apk_signer(path):
    """The signing certificate's subject. Unsigned and debug-signed APKs are
    refused: a debug key differs per machine and marks the app debuggable."""
    result = subprocess.run([build_tool('apksigner'), 'verify', '--print-certs', str(path)],
                            text=True, capture_output=True)
    subject = re.search(r'certificate DN: (.*)', result.stdout)
    if result.returncode or not subject:
        raise SystemExit(f'{path}: not a signed APK; build :app:assembleRelease with '
                         f'MUSTER_ANDROID_SIGNING\n{result.stderr.strip()}')
    if 'CN=Android Debug' in subject.group(1):
        raise SystemExit(f'{path}: signed with a debug key; build :app:assembleRelease with '
                         'MUSTER_ANDROID_SIGNING')
    return subject.group(1)


def gh(*args):
    return subprocess.run(['gh', *args], check=True, text=True, capture_output=True).stdout


def release(tag):
    try:
        return json.loads(gh('api', f'repos/{REPO}/releases/tags/{tag}'))
    except subprocess.CalledProcessError as e:
        raise SystemExit(f'{REPO} has no release {tag}; publish the Mac release first\n'
                         f'{e.stderr.strip()}')


def uploaded_digests(info):
    return {a['name']: a.get('digest') for a in info['assets'] if a['state'] == 'uploaded'}


def main():
    parser = argparse.ArgumentParser(description=__doc__.split('\n\n')[0])
    parser.add_argument('tag')
    parser.add_argument('--apk', type=Path)
    parser.add_argument('--hap', type=Path)
    parser.add_argument('--publish', action='store_true',
                        help='upload; without it only check and stage')
    args = parser.parse_args()
    version = version_of(args.tag)
    if not args.apk and not args.hap:
        parser.error('give --apk, --hap or both')

    stage = Path(tempfile.mkdtemp(prefix='muster-phone-release-'))
    packages = {}
    if args.apk:
        found = apk_version(args.apk)
        if found != version:
            raise SystemExit(f'{args.apk}: versionName {found!r}, expected {version!r}')
        print(f'android: signed by {apk_signer(args.apk)}')
        packages['android'] = args.apk
    if args.hap:
        found = hap_version(args.hap)
        if found != version:
            raise SystemExit(f'{args.hap}: versionName {found!r}, expected {version!r}')
        packages['harmonyos'] = args.hap
    entries = {}
    for platform, source in packages.items():
        target = stage / asset_name(platform, version)
        shutil.copyfile(source, target)
        entries[target.name] = sha256(target)

    info = release(args.tag)
    if info['draft'] or info['prerelease']:
        raise SystemExit(f'{args.tag} is a draft or prerelease; phones ignore it')
    existing = ''
    if SUMS in uploaded_digests(info):
        existing = gh('release', 'download', args.tag, '-R', REPO, '-p', SUMS, '-O', '-')
    (stage / SUMS).write_text(merge_sums(existing, entries))
    entries[SUMS] = sha256(stage / SUMS)
    for name, digest in entries.items():
        print(f'{digest}  {name}')
    if not args.publish:
        print(f'staged in {stage}; run again with --publish to upload')
        return

    files = [str(stage / name) for name in entries if name != SUMS]
    gh('release', 'upload', args.tag, '-R', REPO, '--clobber', *files)
    gh('release', 'upload', args.tag, '-R', REPO, '--clobber', str(stage / SUMS))
    published = uploaded_digests(release(args.tag))
    wrong = [n for n, d in entries.items() if published.get(n) != f'sha256:{d}']
    if wrong:
        raise SystemExit(f'GitHub reports other contents for: {", ".join(wrong)}')
    print(f'published to https://github.com/{REPO}/releases/tag/{args.tag}')
    shutil.rmtree(stage)


if __name__ == '__main__':
    main()
