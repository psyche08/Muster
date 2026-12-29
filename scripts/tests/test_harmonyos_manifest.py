from unittest.mock import patch
import contextlib
import importlib.util
import io
import json
from pathlib import Path
import re
import tempfile
import unittest
import zipfile

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location(
    'manifest', ROOT / 'src/muster/deploy/phone/harmonyos-manifest.py')
m = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m)


def hap(path, **app):
    """A synthetic HAP carrying only module.json."""
    fields = {
        'bundleName': 'dev.linsheng.muster', 'versionCode': 58, 'versionName': '1.9.3',
        'minAPIVersion': 60000020, 'targetAPIVersion': 260000026,
    }
    fields.update(app)
    with zipfile.ZipFile(path, 'w') as z:
        z.writestr('module.json', json.dumps({
            'app': fields,
            'module': {'name': 'entry', 'type': 'entry', 'deviceTypes': ['phone', 'tablet', 'car']},
        }))
    return path


def sign(out, version='1.9.3', edit=None):
    """Stands in for Huawei's signing tool: the same app object plus `sign`."""
    value = json.loads((out / f'Muster-{version}-harmonyos.unsigned.json5').read_text())
    value['sign'] = 'c2lnbmF0dXJl'
    if edit:
        edit(value)
    signed = out / f'Muster-{version}-harmonyos.json5'
    signed.write_text(json.dumps(value))
    return signed


@patch.dict("os.environ", MUSTER_HARMONYOS_HOST="install.example.org")
class HarmonyOsManifestTests(unittest.TestCase):
    def test_api_levels_are_spelled_as_huawei_documents_them(self):
        self.assertEqual(m.api_version(50000012), '5.0.0(12)')
        self.assertEqual(m.api_version(50001013), '5.0.1(13)')
        self.assertEqual(m.api_version(60000020), '6.0.0(20)')
        self.assertEqual(m.api_version(260000026), '26.0.0')
        for code in (12, '50000012', None):
            with self.assertRaises(SystemExit):
                m.api_version(code)

    def test_the_manifest_describes_the_hap_on_one_portless_host(self):
        with tempfile.TemporaryDirectory() as tmp:
            app = m.manifest(hap(Path(tmp, 'entry.hap')))
        self.assertEqual(app['versionCode'], 58)
        self.assertEqual(app['minAPIVersion'], '6.0.0(20)')
        self.assertEqual(app['targetAPIVersion'], '26.0.0')
        self.assertEqual(app['deployDomain'], 'install.example.org')
        module = app['modules'][0]
        self.assertEqual(module['deviceTypes'], ['phone', 'tablet'])
        self.assertEqual(module['packageUrl'],
                         'https://install.example.org/muster/harmonyos/Muster-1.9.3-harmonyos.hap')
        self.assertRegex(module['packageHash'], r'^[0-9a-f]{64}$')
        for url in [module['packageUrl'], *app['icons'].values()]:
            self.assertRegex(url, r'^https://install\.example\.org/[^?:#]*\.(hap|png)$')

    def test_write_then_sign_then_check(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp, 'out')
            package = hap(Path(tmp, 'entry-default-signed.hap'))
            m.write(package, out)
            self.assertEqual(sorted(p.name for p in out.iterdir()), [
                'Muster-1.9.3-harmonyos.hap',
                'Muster-1.9.3-harmonyos.unsigned.json5',
                'Muster-harmonyos-icon.png',
            ])
            unsigned = out / 'Muster-1.9.3-harmonyos.unsigned.json5'
            with self.assertRaises(SystemExit):
                m.check(package, unsigned)
            printed = io.StringIO()
            with contextlib.redirect_stdout(printed):
                m.check(package, sign(out))
            # Mirrored in this order: the manifest last.
            listed = [line.strip() for line in printed.getvalue().splitlines()
                      if line.startswith('  ')]
            self.assertEqual([Path(f).name for f in listed], [
                'Muster-1.9.3-harmonyos.hap',
                'Muster-harmonyos-icon.png',
                'Muster-1.9.3-harmonyos.json5',
            ])

    def test_check_reads_the_manifest_as_the_reminder_does(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp, 'out')
            package = hap(Path(tmp, 'entry.hap'))
            m.write(package, out)
            signed = sign(out)
            text = signed.read_text()
            # serde_json reads it after the byte order mark the reminder skips.
            signed.write_bytes(b'\xef\xbb\xbf' + text.encode())
            with contextlib.redirect_stdout(io.StringIO()):
                m.check(package, signed)
            # An extra key changes nothing check compares.
            extra = lambda v: text[:-1] + f', "x": {v}}}'
            signed.write_bytes(extra('[[1.5, 2]]').encode())
            with contextlib.redirect_stdout(io.StringIO()):
                m.check(package, signed)
            # Python reads these; serde_json does not.
            for data in (text.encode('utf-16'), text.encode('utf-16-le'),
                         extra('NaN').encode(), extra('-Infinity').encode(),
                         extra('1e400').encode(), extra('9' * 400).encode(),
                         extra('"\\ud800"').encode(),
                         extra('[' * 200 + ']' * 200).encode(),
                         extra('[' * 50000 + ']' * 50000).encode(),
                         b'[]'):
                signed.write_bytes(data)
                with self.assertRaises(SystemExit):
                    m.check(package, signed)

    def test_check_refuses_a_manifest_the_reminder_or_installer_would_refuse(self):
        def other_hash(value):
            value['app']['modules'][0]['packageHash'] = '0' * 64

        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp, 'out')
            package = hap(Path(tmp, 'entry.hap'))
            m.write(package, out)
            for edit in (other_hash, lambda v: v.update(sign='')):
                with self.assertRaises(SystemExit):
                    m.check(package, sign(out, edit=edit))
            signed = out / 'Muster-1.9.3-harmonyos.json5'
            signed.write_text("{app: {versionName: '1.9.3'}, sign: 'x',}")
            with self.assertRaises(SystemExit):
                m.check(package, signed)
            # A HAP rebuilt after the manifest was signed.
            sign(out)
            with self.assertRaises(SystemExit):
                m.check(hap(Path(tmp, 'rebuilt.hap'), versionCode=59), signed)
            with self.assertRaises(SystemExit):
                m.manifest(hap(Path(tmp, 'other.hap'), bundleName='com.example.app'))

    def test_constants_match_the_reminder_and_the_app(self):
        source = (ROOT / 'src/muster/crates/muster-app-core/src/app_update.rs').read_text()
        self.assertIn('const HARMONYOS_SITE_HOST: &str = env!("MUSTER_HARMONYOS_HOST");', source)
        self.assertIn(f'const HARMONYOS_SITE_DIR: &str = "{m.SITE_DIR}";', source)
        self.assertIn(f'const HARMONYOS_BUNDLE: &str = "{m.BUNDLE}";', source)
        self.assertIn('"{HARMONYOS_SITE_DIR}Muster-{version}-harmonyos.json5"', source)
        app = (ROOT / 'src/native/harmonyos/muster/AppScope/app.json5').read_text()
        self.assertEqual(re.search(r'"bundleName":\s*"([^"]+)"', app).group(1), m.BUNDLE)
        self.assertTrue(m.ICON_SOURCE.is_file())


if __name__ == '__main__':
    unittest.main()
