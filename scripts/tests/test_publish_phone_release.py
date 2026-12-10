import importlib.util
import json
from pathlib import Path
import tempfile
import unittest
import zipfile

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location('publish', ROOT / 'src/muster/deploy/phone/publish-github.py')
m = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m)


class PublishPhoneReleaseTests(unittest.TestCase):
    def test_tags_are_plain_product_versions(self):
        self.assertEqual(m.version_of('v1.6.2'), '1.6.2')
        for tag in ('1.6.2', 'v1.6', 'v1.6.2-rc1', 'v+1.6.2', 'v1.6.2/'):
            with self.assertRaises(SystemExit):
                m.version_of(tag)

    def test_asset_names_match_the_reminder(self):
        # The same names as Platform::asset_name in app_update.rs.
        self.assertEqual(m.asset_name('android', '1.6.2'), 'Muster-1.6.2-android.apk')
        self.assertEqual(m.asset_name('harmonyos', '1.6.2'), 'Muster-1.6.2-harmonyos.hap')
        source = (ROOT / 'src/muster/crates/muster-app-core/src/app_update.rs').read_text()
        self.assertIn('"Muster-{version}-android.apk"', source)
        self.assertIn('"Muster-{version}-harmonyos.hap"', source)

    def test_checksums_keep_other_files_and_replace_republished_ones(self):
        existing = 'a' * 64 + '  Muster-1.6.2-macos-arm64.zip\n' + 'b' * 64 + ' *Muster-1.6.2-android.apk\n\n'
        merged = m.merge_sums(existing, {
            'Muster-1.6.2-android.apk': 'c' * 64,
            'Muster-1.6.2-harmonyos.hap': 'd' * 64,
        })
        self.assertEqual(merged.splitlines(), [
            'a' * 64 + '  Muster-1.6.2-macos-arm64.zip',
            'c' * 64 + '  Muster-1.6.2-android.apk',
            'd' * 64 + '  Muster-1.6.2-harmonyos.hap',
        ])
        self.assertEqual(m.merge_sums('', {'x.apk': 'e' * 64}), 'e' * 64 + '  x.apk\n')

    def test_reads_the_version_name_packaged_in_a_hap(self):
        with tempfile.TemporaryDirectory() as tmp:
            hap = Path(tmp, 'entry.hap')
            with zipfile.ZipFile(hap, 'w') as z:
                z.writestr('module.json', json.dumps({
                    'app': {'bundleName': 'com.example.app', 'versionCode': 51, 'versionName': '1.6.2'},
                    'module': {'name': 'entry'},
                }))
            self.assertEqual(m.hap_version(hap), '1.6.2')
            self.assertEqual(len(m.sha256(hap)), 64)


if __name__ == '__main__':
    unittest.main()
