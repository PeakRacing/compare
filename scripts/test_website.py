import tempfile
import unittest
from pathlib import Path

from publish_desktop import passed, prepare
from website import BASE, catalog, names


class TestWebsite(unittest.TestCase):
    def test_catalog(self):
        releases, notes = [], {}
        for tag in ["v1.0.9", "v1.0.10", "v1.0.11"]:
            notes[tag] = {"zh": "更新", "en": "Update"}
            assets = [dict(name=name, size=12, state="uploaded", browser_download_url=f"{BASE}/download/{tag}/{name}")
                      for os in ["windows", "linux"] for name in names(tag, os)]
            releases.append(dict(tag_name=tag, draft=False, prerelease=False, assets=assets, published_at="2026-01-01"))
        releases[-1]["draft"] = True
        releases[1]["assets"][-1]["browser_download_url"] = "https://example.org/wrong-version"
        data = catalog(releases, notes)
        self.assertEqual([item["tag"] for item in data], ["v1.0.10", "v1.0.9"])
        self.assertNotIn("linux", data[0]["files"])
        self.assertIn("linux", data[1]["files"])
        self.assertNotIn("macos", data[0]["files"])

    def test_platform_gate(self):
        bundles = {"bundle (windows-2022)"}
        checks = {"Rust (windows-latest)"}
        self.assertFalse(passed("windows", checks, bundles))
        checks.add("Native GPUI regressions (Windows x64)")
        self.assertTrue(passed("windows", checks, bundles))
        self.assertFalse(passed("macos", checks, bundles))

    def test_checksum(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)
            for name in names("v1.2.3", "windows")[:2]:
                (path / name).write_bytes(b"sample")
            (path / "SHA256SUMS.txt").write_text("stale")
            with self.assertRaises(ValueError):
                prepare(path, "v1.2.3", "windows")


if __name__ == "__main__":
    unittest.main()
