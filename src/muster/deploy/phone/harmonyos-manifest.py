#!/usr/bin/env python3
"""Write the HarmonyOS install manifest for a release HAP, and check the signed
one, so that the phone update reminder can hand the package to the system's
installer (ADR 0021).

    harmonyos-manifest.py write Muster-1.9.3-harmonyos.hap OUT
    java -jar manifest-sign-tool-1.0.0.jar -operation sign -mode localjks \\
        -inputFile OUT/Muster-1.9.3-harmonyos.unsigned.json5 \\
        -outputFile OUT/Muster-1.9.3-harmonyos.json5 \\
        -keystore <release .p12> -keystorepasswd <...> -keyaliaspasswd <...> \\
        -privatekey <key alias>
    harmonyos-manifest.py check Muster-1.9.3-harmonyos.hap OUT/Muster-1.9.3-harmonyos.json5

`write` reads the bundle name, version and API levels from the HAP's
module.json and hashes the HAP. It writes the unsigned manifest to OUT,
together with the HAP under its release name and the app icon. Huawei's
manifest signing tool then signs the manifest on the release Mac with the key
that signed the HAP. This script never sees that key or its passwords. `check`
confirms that the signed manifest still describes this HAP and that the
reminder can read it. Then mirror the HAP and the icon, and last the signed
manifest, to the update site's HarmonyOS directory, where the manifest's URLs
point. Do that before `publish-github.py --publish` attaches the HAP to the
release: the reminder asks for a version's manifest once the release carries
its uploaded HAP.
"""
import argparse
import runpy
import codecs
import hashlib
import json
import math
from pathlib import Path
import re
import shutil
import sys
import zipfile

ROOT = Path(__file__).resolve().parents[4]
# The same values as in `muster-app-core/src/app_update.rs`. The installer
# wants the manifest, package and icons on the one host the manifest names,
# with no port and no query.
host = runpy.run_path(str(ROOT / 'scripts/service_hosts.py'))['host']
SITE_DIR = '/muster/harmonyos/'
BUNDLE = 'dev.linsheng.muster'
LABEL = 'Muster'
# The HarmonyOS layered icon's artwork, already flattened for iOS.
ICON = 'Muster-harmonyos-icon.png'
ICON_SOURCE = ROOT / 'src/native/apple/MusterApp/Apps/iOS/Assets.xcassets/AppIcon.appiconset/AppIcon-1024.png'
# The installer refuses a larger manifest (error 10001).
MAX_MANIFEST = 1024 * 1024
# serde_json, which the reminder parses with, refuses nesting past 128 levels;
# a manifest needs four.
MAX_DEPTH = 100
DEVICE_TYPES = ('phone', 'tablet', '2in1')
VERSION = re.compile(r'\d{1,9}\.\d{1,9}\.\d{1,9}')


def sha256(path):
    digest = hashlib.sha256()
    with open(path, 'rb') as f:
        for block in iter(lambda: f.read(1 << 20), b''):
            digest.update(block)
    return digest.hexdigest()


def api_version(code):
    """An API level code from module.json as the manifest spells it: Huawei's
    examples map 50000012 to 5.0.0(12) and 260000026 to 26.0.0."""
    if not isinstance(code, int) or code < 10_000_000:
        raise SystemExit(f'unexpected API level code {code!r} in module.json')
    major, rest = divmod(code, 10_000_000)
    minor, rest = divmod(rest, 100_000)
    patch, api = divmod(rest, 1000)
    if major <= 6:
        return f'{major}.{minor}.{patch}({api})'
    return f'{major}.{minor}.{patch}'


def file_names(version):
    return {
        'hap': f'Muster-{version}-harmonyos.hap',
        'unsigned': f'Muster-{version}-harmonyos.unsigned.json5',
        'manifest': f'Muster-{version}-harmonyos.json5',
    }


def manifest(hap):
    """The manifest's `app` object for this HAP, without the signature."""
    with zipfile.ZipFile(hap) as z:
        info = json.loads(z.read('module.json'))
    app, module = info['app'], info['module']
    if app['bundleName'] != BUNDLE:
        raise SystemExit(f'{hap}: bundle {app["bundleName"]!r}, expected {BUNDLE!r}')
    version = app['versionName']
    if not VERSION.fullmatch(version):
        raise SystemExit(f'{hap}: version name {version!r} is not a product version')
    if module.get('type') != 'entry':
        raise SystemExit(f'{hap}: module {module.get("name")!r} is not an entry module')
    devices = [d for d in module.get('deviceTypes', []) if d in DEVICE_TYPES]
    if not devices:
        raise SystemExit(f'{hap}: no device type the installer knows')
    site = host('MUSTER_HARMONYOS_HOST')
    base = f'https://{site}{SITE_DIR}'
    return {
        'bundleName': app['bundleName'],
        'bundleType': 'app',
        'versionCode': app['versionCode'],
        'versionName': version,
        'label': LABEL,
        'deployDomain': site,
        'icons': {'normal': base + ICON, 'large': base + ICON},
        'minAPIVersion': api_version(app['minAPIVersion']),
        'targetAPIVersion': api_version(app['targetAPIVersion']),
        'modules': [{
            'name': module['name'],
            'type': 'entry',
            'deviceTypes': devices,
            'packageUrl': base + file_names(version)['hap'],
            'packageHash': sha256(hap),
        }],
    }


def write(hap, out):
    app = manifest(hap)
    names = file_names(app['versionName'])
    out.mkdir(parents=True, exist_ok=True)
    unsigned = out / names['unsigned']
    unsigned.write_text(json.dumps({'app': app}, indent=2, ensure_ascii=False) + '\n')
    if (out / names['hap']).resolve() != Path(hap).resolve():
        shutil.copyfile(hap, out / names['hap'])
    shutil.copyfile(ICON_SOURCE, out / ICON)
    print(f'wrote {unsigned}')
    print(f'sign it as {out / names["manifest"]} with the key that signed the HAP, then run check')


def reminder_json(data):
    """Parse `data` as the reminder does (`check_manifest` in app_update.rs,
    with serde_json): UTF-8 JSON after an optional UTF-8 byte order mark, with
    no NaN or Infinity, no number beyond a double's range, no unpaired
    surrogate, and limited nesting. Raises ValueError."""
    if data.startswith(codecs.BOM_UTF8):
        data = data[len(codecs.BOM_UTF8):]
    text = data.decode('utf-8')

    def refuse(name):
        raise ValueError(f'{name} is not JSON')

    def number(literal):
        value = float(literal)
        if not math.isfinite(value):
            raise ValueError(f'{literal[:20]} is out of range')
        return value

    def integer(literal):
        # serde_json reads an integer beyond 64 bits as a double.
        number(literal)
        return int(literal)

    try:
        value = json.loads(text, parse_constant=refuse, parse_float=number, parse_int=integer)
    except RecursionError:
        raise ValueError('nested too deeply') from None
    nested = [(value, 1)]
    while nested:
        item, depth = nested.pop()
        if isinstance(item, (dict, list)):
            if depth > MAX_DEPTH:
                raise ValueError('nested too deeply')
            children = item.values() if isinstance(item, dict) else item
            nested.extend((child, depth + 1) for child in children)
    json.dumps(value, ensure_ascii=False).encode('utf-8')
    return value


def check(hap, signed):
    """Whether `signed` is the published manifest for `hap`; exits if not."""
    app = manifest(hap)
    names = file_names(app['versionName'])
    if Path(signed).name != names['manifest']:
        raise SystemExit(f'{signed}: publish it as {names["manifest"]}, where the reminder looks')
    data = Path(signed).read_bytes()
    if len(data) > MAX_MANIFEST:
        raise SystemExit(f'{signed}: larger than the installer accepts')
    try:
        value = reminder_json(data)
    except ValueError as e:
        raise SystemExit(f'{signed}: the reminder cannot read it: {e}')
    if not isinstance(value, dict):
        raise SystemExit(f'{signed}: not a manifest')
    if not isinstance(value.get('sign'), str) or not value['sign']:
        raise SystemExit(f'{signed}: not signed')
    if value.get('app') != app:
        raise SystemExit(f'{signed}: does not describe {hap}; write and sign it again')
    out = Path(signed).parent
    # Publish order: the reminder offers the installer as soon as the
    # manifest is there, so it goes last.
    files = [out / names['hap'], out / ICON, Path(signed)]
    missing = [str(f) for f in files if not f.is_file()]
    if missing:
        raise SystemExit(f'missing beside the manifest: {", ".join(missing)}')
    if sha256(out / names['hap']) != sha256(hap):
        raise SystemExit(f'{out / names["hap"]} is not {hap}')
    print(f'{signed}: signed manifest for {BUNDLE} {app["versionName"]} ({app["versionCode"]})')
    print(f'mirror to https://{host("MUSTER_HARMONYOS_HOST")}{SITE_DIR} in this order, the manifest last,')
    print('before attaching the HAP with publish-github.py --publish:')
    for f in files:
        print(f'  {f}')


def main():
    parser = argparse.ArgumentParser(description=__doc__.split('\n\n')[0])
    sub = parser.add_subparsers(dest='command', required=True)
    w = sub.add_parser('write', help='write the unsigned manifest and stage the files')
    w.add_argument('hap', type=Path)
    w.add_argument('out', type=Path)
    c = sub.add_parser('check', help='check the signed manifest against the HAP')
    c.add_argument('hap', type=Path)
    c.add_argument('manifest', type=Path)
    args = parser.parse_args()
    if args.command == 'write':
        write(args.hap, args.out)
    else:
        check(args.hap, args.manifest)


if __name__ == '__main__':
    sys.exit(main())
