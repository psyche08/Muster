import os
from pathlib import Path
import runpy
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
hosts = runpy.run_path(str(ROOT / "scripts/service_hosts.py"))
host = hosts["host"]
render = hosts["render"]


class ServiceHostsTests(unittest.TestCase):
    def test_unconfigured_and_invalid_hosts_do_not_render(self):
        with patch.dict(os.environ, {}, clear=True):
            self.assertIsNone(host("MUSTER_OTA_HOST", required=False))
            for value in ("", "https://example.org", "x.example.org:443", "name",
                          "x..example.org", "-x.example.org", "x.example.org/path",
                          "x.example.org\nfoo", "127.0.0.1", "x@foo.example.org"):
                os.environ["MUSTER_OTA_HOST"] = value
                with self.subTest(value=value), self.assertRaises(ValueError):
                    render("https://{{MUSTER_OTA_HOST}}:8443/muster/")

    @patch.dict(os.environ, MUSTER_LOG_HOST="collector.example.org",
                MUSTER_SUPPORT_HOST="support.example.org",
                MUSTER_OTA_HOST="ota.example.org")
    def test_render_preserves_paths_and_server_variables(self):
        def template(path):
            result = render((ROOT / path).read_text())
            self.assertNotIn("{{MUSTER_", result)
            return result

        server = template("src/muster/deploy/logs/nginx-muster-logs.conf")
        self.assertIn("server_name collector.example.org;", server)
        self.assertIn("live/collector.example.org/fullchain.pem", server)
        self.assertIn("$remote_addr", server)
        page = template("deploy/public/download.html")
        self.assertIn("https://ota.example.org:8443/muster/desktop/", page)
        self.assertIn("https://support.example.org/muster/privacy.html", page)
        self.assertIn("ota.example.org%3A8443%2Fmuster%2Fios%2F", page)
        ios = template("src/native/apple/MusterApp/deploy/nginx-ios.conf")
        self.assertIn("https://ota.example.org:8443/muster/ios/", ios)

    @patch.dict(os.environ, MUSTER_OTA_HOST="private.example.invalid")
    def test_private_hosts_are_detected_without_disclosing_values(self):
        check = runpy.run_path(str(ROOT / "scripts/check-public-content.py"))
        self.assertEqual(list(check["findings"]("https://sub.PRIVATE.example.invalid/")),
                         [(1, "private-service-host")])
        self.assertEqual(list(check["findings"]("https://private.example.invalid-other/")), [])
