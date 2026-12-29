from unittest.mock import patch
import importlib.util
from datetime import datetime, timezone
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location('package_ota', Path(__file__).parents[1] / 'package-ota.py')
ota = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ota)

INFO = {'CFBundleShortVersionString': '1.0.36', 'CFBundleVersion': '26'}
PROFILE = {'ExpirationDate': datetime(2027, 9, 30, tzinfo=timezone.utc), 'Entitlements': {'get-task-allow': True}}
AT = datetime(2026, 10, 3, 15, 50, 3, tzinfo=timezone.utc)


def page(mac_version=None, **downloads):
    return ota.render_page(INFO, PROFILE, 'https://ota.example.org:8443/muster/ios', AT,
                           'manifest-abc.plist', 'Muster-abc.ipa', mac_version, **downloads)


@patch.dict("os.environ", MUSTER_HARMONYOS_HOST="install.example.org")
class PageTests(unittest.TestCase):
    def test_additional_downloads_use_the_product_version_and_are_opt_in(self):
        root = 'https://ota.example.org:8443/muster/'
        win = root + 'desktop/Muster-1.0.36-x64.msi'
        apk = root + 'android/Muster-1.0.36-android.apk'
        for windows in (False, True):
            for android in (False, True):
                html = page('1.0.40', windows=windows, android=android)
                self.assertEqual(win in html, windows)
                self.assertEqual(root + 'desktop/Install-MsiChannel-1.0.36.ps1' in html, windows)
                self.assertNotIn('Apply-Update.cmd', html)
                self.assertEqual(apk in html, android)
                self.assertEqual(root + 'desktop/SHA256SUMS' in html, windows)
                self.assertEqual(root + 'android/SHA256SUMS' in html, android)
                self.assertIn('Muster-osx-arm64-Portable.zip?version=1.0.40', html)
                self.assertIn('itms-services:', html)

    def test_linux_and_harmonyos_are_independent(self):
        root = 'https://ota.example.org:8443/muster/'
        for linux in (False, True):
            for harmonyos in (False, True):
                html = page(linux=linux, harmonyos=harmonyos)
                self.assertEqual(root + 'desktop/Muster-1.0.36-linux-arm64.tar.gz' in html, linux)
                self.assertEqual(root + 'desktop/SHA256SUMS' in html, linux)
                self.assertEqual(root + 'harmonyos/Muster-1.0.36-harmonyos.hap' in html, harmonyos)
                self.assertEqual(root + 'harmonyos/SHA256SUMS' in html, harmonyos)
                install = ('store://enterprise/manifest?url=https%3A%2F%2Finstall.example.org'
                           '%2Fmuster%2Fharmonyos%2FMuster-1.0.36-harmonyos.json5')
                self.assertEqual(f'href="{install}"' in html, harmonyos)
                self.assertEqual('store://enterprise/' in html, harmonyos)
        self.assertEqual(page(windows=True, android=True, linux=True, harmonyos=True).count('<section class="card"'), 6)

    def test_both_cards_show_their_versions(self):
        html = page('1.0.36')
        self.assertIn('版本 1.0.36 · 适用于 macOS 14 或更高版本', html)
        self.assertIn('开发测试版 · 1.0.36 · Build 26', html)
        self.assertIn('2026-10-03T15:50:03+00:00', html)

    def test_install_links_always_resolve_latest_aliases(self):
        from html import unescape
        from urllib.parse import parse_qs, urlparse
        import re
        links = [unescape(x) for x in re.findall(r'href="([^"]+)"', page('1.0.40'))]
        install = next(x for x in links if x.startswith('itms-services:'))
        self.assertEqual(parse_qs(urlparse(install).query)['url'],
                         ['https://ota.example.org:8443/muster/ios/manifest.plist?build=26'])
        self.assertIn('https://ota.example.org:8443/muster/ios/Muster.ipa?build=26', links)
        self.assertIn('https://ota.example.org:8443/muster/desktop/Muster-osx-arm64-Portable.zip?version=1.0.40', links)
        self.assertNotIn('manifest-abc.plist', page())
        self.assertNotIn('Muster-abc.ipa', page())
        self.assertNotIn('TestFlight', page())

    def test_retry_uses_a_distinct_content_addressed_manifest(self):
        from html import unescape
        from urllib.parse import parse_qs, urlparse
        import re
        links = [unescape(x) for x in re.findall(r'href="([^"]+)"', page())]
        installs = [parse_qs(urlparse(x).query)['url'][0]
                    for x in links if x.startswith('itms-services:')]
        self.assertEqual(installs, [
            'https://ota.example.org:8443/muster/ios/manifest.plist?build=26',
            'https://ota.example.org:8443/muster/ios/install-abc.plist'])
        self.assertIn('重新安装 1.0.36（26）', page())

    def test_without_a_mac_version_the_mac_card_is_unchanged(self):
        html = page()
        self.assertIn('<p class="subtitle">适用于 macOS 14 或更高版本</p>', html)
        self.assertNotIn('版本 ', html)


class MacVersionArgumentTests(unittest.TestCase):
    def run_packager(self, version):
        import subprocess, sys, tempfile
        with tempfile.TemporaryDirectory() as tmp:
            return subprocess.run([sys.executable, str(Path(__file__).parents[1] / 'package-ota.py'),
                                   str(Path(tmp) / 'missing.app'), str(Path(tmp) / 'out'), '--mac-version', version],
                                  capture_output=True, text=True)

    def test_accepts_a_prerelease_label(self):
        self.assertNotIn('--mac-version must look like', self.run_packager('1.7.0-beta1').stderr)
        self.assertIn('版本 1.7.0-beta1', page('1.7.0-beta1'))

    def test_rejects_build_metadata_and_text(self):
        for version in ('1.7.0+5', 'beta', '1.7.0-'):
            result = self.run_packager(version)
            self.assertEqual(result.returncode, 2, version)
            self.assertIn('--mac-version must look like', result.stderr)


if __name__ == '__main__':
    unittest.main()
