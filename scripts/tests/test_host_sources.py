from unittest.mock import patch
import importlib.util
from pathlib import Path
import tarfile
import tempfile
import unittest

script = Path(__file__).resolve().parents[2] / "addons/remote-desktop/build-host.py"
spec = importlib.util.spec_from_file_location("build_host", script)
host = importlib.util.module_from_spec(spec)
spec.loader.exec_module(host)


class HostSourcesTest(unittest.TestCase):
    def test_prebuilt_amf_binaries_are_not_source(self):
        keep = host.corresponding_source
        self.assertFalse(keep(Path("third-party/FFmpeg/AMF/Thirdparty/ffmpeg/x64/release/bin/avcodec-62.dll").parts))
        self.assertFalse(keep(Path("third-party/FFmpeg/AMF/Thirdparty").parts))
        self.assertTrue(keep(Path("third-party/FFmpeg/AMF/amf/public/include/core/Factory.h").parts))
        self.assertTrue(keep(Path("third-party/FFmpeg/FFmpeg/libavcodec/h264dec.c").parts))
        self.assertTrue(keep(Path("Thirdparty/notes.txt").parts))
        self.assertFalse(keep(Path("third-party/FFmpeg/x264/.git/HEAD").parts))

    def test_archive_filter_skips_prebuilt_tree(self):
        with tempfile.TemporaryDirectory() as temp:
            tree = Path(temp) / "build-deps"
            for name in ("third-party/FFmpeg/AMF/Thirdparty/bin/avcodec.pdb",
                         "third-party/FFmpeg/AMF/amf/public/include/core/Factory.h",
                         ".git/HEAD", "CMakeLists.txt"):
                (tree / name).parent.mkdir(parents=True, exist_ok=True)
                (tree / name).write_text(name)
            archive = Path(temp) / "sources.tar.gz"
            with tarfile.open(archive, "w:gz") as tar:
                # The same filter build() applies to dependencies/<module>.
                tar.add(tree, "dependencies/build-deps", filter=lambda entry: entry
                        if host.corresponding_source(Path(entry.name).parts[2:]) else None)
            with tarfile.open(archive) as tar:
                files = sorted(m.name for m in tar.getmembers() if m.isfile())
        self.assertEqual(files, ["dependencies/build-deps/CMakeLists.txt",
                                 "dependencies/build-deps/third-party/FFmpeg/AMF/amf/public/include/core/Factory.h"])

    @patch.dict("os.environ", clear=True)
    def test_unconfigured_build_offers_source_on_github_only(self):
        notice = host.sources_notice("archive.tar.gz", "ab" * 32, 42)
        self.assertIn(host.SOURCES_RELEASES, notice)
        self.assertEqual(notice.count("https://"), 1)

    @patch.dict("os.environ", MUSTER_OTA_HOST="ota.example.org")
    def test_notice_names_archive_digest_and_locations(self):
        notice = host.sources_notice("Muster-Host-Sources-macos-arm64-0123456789abcdef.tar.gz", "ab" * 32, 42)
        self.assertIn("  File:    Muster-Host-Sources-macos-arm64-0123456789abcdef.tar.gz\n", notice)
        self.assertIn("  SHA-256: " + "ab" * 32 + "\n", notice)
        self.assertIn("  Size:    42 bytes\n", notice)
        self.assertIn(host.SOURCES_RELEASES, notice)
        self.assertIn("https://ota.example.org:8443/muster/desktop/" + "Muster-Host-Sources-macos-arm64-0123456789abcdef.tar.gz", notice)


if __name__ == "__main__":
    unittest.main()
