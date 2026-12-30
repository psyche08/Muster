"""Verify the standalone viewer's package identity before signing its own feed."""
from pathlib import Path
import re
import struct
from xml.etree import ElementTree
from zipfile import ZipFile

PRODUCT = 'MusterGPUI'
FEEDS = {f'releases.gpui-{rid}.json': rid for rid in ('osx-arm64', 'osx-x64', 'win-x64')}


def check_binary(stream, rid):
    """Accept a thin 64-bit Mach-O or an AMD64 PE at the advertised architecture."""
    if rid == 'win-x64':
        header = stream.read(64)
        if len(header) == 64 and header[:2] == b'MZ':
            offset = int.from_bytes(header[60:64], 'little')
            if 64 <= offset <= 1024 * 1024:
                stream.seek(offset)
                if stream.read(6) == b'PE\0\0\x64\x86':
                    return
    else:
        cpu = {'osx-x64': 0x01000007, 'osx-arm64': 0x0100000c}[rid]
        if stream.read(8) == struct.pack('<II', 0xfeedfacf, cpu):
            return
    raise ValueError('viewer binary does not match the GPUI channel')


def check(feed: Path, asset: dict) -> None:
    rid = FEEDS[feed.name]
    channel = f'gpui-{rid}'
    version = asset['Version']
    if not re.fullmatch(r'[0-9]+\.[0-9]+\.[0-9]+', version):
        raise ValueError('expected a three-part GPUI version')
    filename = f'{PRODUCT}-{version}-{channel}-full.nupkg'
    if asset['PackageId'] != PRODUCT or asset['FileName'] != filename or asset['Type'] != 'Full':
        raise ValueError('wrong GPUI product, architecture or package name')
    mac = rid.startswith('osx-')
    exe = 'Contents/MacOS/muster-gpui' if mac else 'muster-gpui.exe'
    updater = 'Contents/MacOS/UpdateMac' if mac else 'Squirrel.exe'
    manifest = 'Contents/Resources/sq.version' if mac else 'sq.version'
    with ZipFile(feed.parent / filename) as archive:
        names = archive.namelist()
        if len(names) != len(set(names)):
            raise ValueError('duplicate package entries')
        for name in (exe, updater):
            if not archive.getinfo('lib/app/' + name).file_size:
                raise ValueError('missing viewer or updater')
        with archive.open('lib/app/' + exe) as viewer:
            check_binary(viewer, rid)
        for name in (f'{PRODUCT}.nuspec', 'lib/app/' + manifest):
            if archive.getinfo(name).file_size > 64 * 1024:
                raise ValueError('unexpected GPUI manifest size')
            root = ElementTree.fromstring(archive.read(name))
            fields = {'id': PRODUCT, 'mainExe': exe, 'version': version, 'rid': rid, 'channel': channel}
            for field, expected in fields.items():
                values = root.findall(f'{{*}}metadata/{{*}}{field}')
                if len(values) != 1 or values[0].text != expected:
                    raise ValueError(f'GPUI manifest mismatch in {field}')
