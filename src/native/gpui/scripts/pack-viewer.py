"""Build a local GPUI viewer with Velopack. No installer, release key or upload."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tempfile
from zipfile import ZipFile

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / 'muster/deploy/desktop'))
import gpui_package


def run(*args):
    subprocess.run(args, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('input', type=Path, help='Muster GPUI.app or the Windows x64 executable')
    parser.add_argument('version')
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    if not re.fullmatch(r'[0-9]+\.[0-9]+\.[0-9]+', args.version):
        parser.error('expected a three-part version')
    vpk = os.environ.get('VPK') or shutil.which('vpk') or str(Path.home() / '.dotnet/tools/vpk')
    if (Path.home() / '.dotnet/dotnet').exists():
        os.environ.setdefault('DOTNET_ROOT', str(Path.home() / '.dotnet'))
    os.environ['DOTNET_CLI_TELEMETRY_OPTOUT'] = '1'
    if 'Velopack CLI 1.2.158,' not in subprocess.check_output([vpk, '--skip-updates', '--help'], text=True):
        parser.error('Velopack CLI 1.2.158 required')
    mac = args.input.name == 'Muster GPUI.app' and args.input.is_dir()
    if mac and (args.output / args.input.name).exists():
        parser.error('choose an output directory without an existing GPUI app')
    if not mac and (args.input.suffix.lower() != '.exe' or not args.input.is_file()):
        parser.error('expected a GPUI app or executable')
    args.output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=args.output) as stage:
        release = Path(stage) / 'packages'
        tool = [vpk]
        options = []
        if mac:
            binary = args.input / 'Contents/MacOS/muster-gpui'
            arch = subprocess.check_output(['lipo', '-archs', binary], text=True).strip()
            rid = {'arm64': 'osx-arm64', 'x86_64': 'osx-x64'}[arch]
            source = args.input
            options = ['--signAppIdentity', '-', '--signDisableDeep']
        else:
            if platform.system() != 'Windows':
                tool.append('[win]')
            rid = 'win-x64'
            source = Path(stage) / 'win'
            source.mkdir()
            binary = source / 'muster-gpui.exe'
            shutil.copyfile(args.input, binary)
        channel = f'gpui-{rid}'
        run(*tool, '--skip-updates', '-x', '-y', 'pack', '--packId', gpui_package.PRODUCT,
            '--packTitle', 'Muster GPUI', '--packVersion', args.version, '--packDir', source,
            '--mainExe', binary.name, '--runtime', rid, '--channel', channel, '--delta', 'None',
            '--noInst', '--outputDir', release, *options)
        feed = release / f'releases.{channel}.json'
        asset, = json.loads(feed.read_bytes())['Assets']
        gpui_package.check(feed, asset)
        package = release / asset['FileName']
        digest = hashlib.sha256()
        with package.open('rb') as data:
            for block in iter(lambda: data.read(1024 * 1024), b''):
                digest.update(block)
        if asset['Version'] != args.version or asset['Size'] != package.stat().st_size or digest.hexdigest() != asset['SHA256'].lower():
            parser.error('GPUI feed does not match the package')
        portable = release / f'MusterGPUI-{channel}-Portable.zip'
        if mac:
            destination = Path(stage) / 'extracted'
            run('ditto', '-x', '-k', portable, destination)
            bundle = destination / args.input.name
            run('codesign', '--verify', '--deep', '--strict', bundle)
            with ZipFile(package) as archive:
                manifest = 'Contents/Resources/sq.version'
                if (bundle / manifest).read_bytes() != archive.read('lib/app/' + manifest):
                    parser.error('portable manifest mismatch')
            run('ditto', bundle, args.output / bundle.name)
        else:
            with ZipFile(portable) as archive, ZipFile(package) as full:
                if not {'.portable', 'Update.exe', 'current/muster-gpui.exe'} <= set(archive.namelist()):
                    parser.error('missing Windows portable updater')
                if archive.read('current/sq.version') != full.read('lib/app/sq.version'):
                    parser.error('portable manifest mismatch')
        for path in (package, portable, feed):
            os.replace(path, args.output / path.name)
    print(f'Local GPUI {args.version} ({channel}). The feed is unsigned.')


if __name__ == '__main__':
    main()
