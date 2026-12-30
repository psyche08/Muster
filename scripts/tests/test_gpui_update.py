"""The GPUI viewer has a separate package, binary and signed feed (ADR 0021)."""
import hashlib
import importlib.util
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from zipfile import ZipFile

DESKTOP = Path(__file__).resolve().parents[2] / 'src/muster/deploy/desktop'
spec = importlib.util.spec_from_file_location('gpui_package', DESKTOP / 'gpui_package.py')
package = importlib.util.module_from_spec(spec)
spec.loader.exec_module(package)


class ViewerFeed(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)

    def fixture(self, rid='osx-arm64', *, inner=None, outer=None, binary=None):
        mac = rid.startswith('osx-')
        channel = f'gpui-{rid}'
        feed = self.root / f'releases.{channel}.json'
        name = f'MusterGPUI-1.2.3-{channel}-full.nupkg'
        exe = 'Contents/MacOS/muster-gpui' if mac else 'muster-gpui.exe'
        if binary is None:
            binary = {
                'osx-arm64': bytes.fromhex('cffaedfe0c000001'),
                'osx-x64': bytes.fromhex('cffaedfe07000001'),
                'win-x64': b'MZ' + bytes(58) + (64).to_bytes(4, 'little') + b'PE\0\0\x64\x86',
            }[rid]

        def manifest(overrides):
            fields = dict(id='MusterGPUI', version='1.2.3', mainExe=exe, rid=rid, channel=channel)
            fields.update(overrides or {})
            values = ''.join(f'<{k}>{v}</{k}>' for k, v in fields.items())
            return f'<package xmlns="urn:example"><metadata>{values}</metadata></package>'

        path = self.root / name
        with ZipFile(path, 'w') as archive:
            archive.writestr('MusterGPUI.nuspec', manifest(outer))
            archive.writestr('lib/app/' + ('Contents/Resources/' if mac else '') + 'sq.version', manifest(inner))
            archive.writestr('lib/app/' + exe, binary)
            archive.writestr('lib/app/' + ('Contents/MacOS/UpdateMac' if mac else 'Squirrel.exe'), b'updater')
        asset = dict(PackageId='MusterGPUI', Version='1.2.3', FileName=name, Type='Full',
                     Size=path.stat().st_size, SHA256=hashlib.sha256(path.read_bytes()).hexdigest())
        feed.write_text(json.dumps(dict(Assets=[asset])))
        return feed, asset

    def test_portable_architectures(self):
        for rid in ('osx-arm64', 'osx-x64', 'win-x64'):
            package.check(*self.fixture(rid))

    def test_refuse_a_different_product_or_architecture(self):
        for options in (dict(inner=dict(id='Muster')), dict(outer=dict(mainExe='musterd')),
                        dict(inner=dict(channel='osx-arm64')), dict(outer=dict(version='1.2.4')),
                        dict(binary=bytes.fromhex('cffaedfe07000001'))):
            with self.subTest(options=options), self.assertRaises(ValueError):
                package.check(*self.fixture(**options))
        feed, asset = self.fixture()
        for field, value in [('PackageId', 'Muster'), ('FileName', '../other'), ('Type', 'Delta')]:
            with self.assertRaises(ValueError):
                package.check(feed, {**asset, field: value})

    def test_sign_and_verify_only_against_a_disposable_public_key(self):
        scripts = self.root / 'deploy/desktop'
        scripts.mkdir(parents=True)
        for name in ('sign-feed.py', 'gpui_package.py'):
            shutil.copyfile(DESKTOP / name, scripts / name)
        public = self.root / 'crates/muster-app-core/src/desktop_update/release-public.pem'
        public.parent.mkdir(parents=True)
        private = self.root / 'fixture.pem'
        subprocess.run(['openssl', 'ecparam', '-name', 'prime256v1', '-genkey', '-noout', '-out', private],
                       check=True, capture_output=True)
        subprocess.run(['openssl', 'ec', '-in', private, '-pubout', '-out', public],
                       check=True, capture_output=True)
        feed, asset = self.fixture()
        command = [sys.executable, '-B', scripts / 'sign-feed.py', feed, '--key', private]
        subprocess.run(command, check=True, capture_output=True)
        self.assertTrue(Path(str(feed) + '.sig').is_file())
        with (self.root / asset['FileName']).open('ab') as payload:
            payload.write(b'changed')
        result = subprocess.run(command, capture_output=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(b'checksum mismatch', result.stderr)
