"""Offline checks for guide rendering, archive parity and release collection."""
from html.parser import HTMLParser
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
inventory = runpy.run_path(str(ROOT / ".github/scripts/inventory.py"))


class Page(HTMLParser):
    def __init__(self):
        super().__init__()
        self.links = []
        self.ids = set()

    def handle_starttag(self, tag, attrs):
        row = dict(attrs)
        if "id" in row:
            self.ids.add(row["id"])
        if tag == "img" and "alt" not in row:
            raise ValueError("Missing image alternative")
        self.links.extend(row[key] for key in ("href", "src") if key in row)


class Delivery(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.path = Path(temp.name)

    def test_guides(self):
        def run(mode, out):
            return subprocess.run([sys.executable, str(ROOT / "tools/guides.py"), mode, out],
                                  text=True, capture_output=True)
        site = self.path / "preview"
        for mode, out in (("site", site), ("stage", self.path), ("verify", self.path)):
            result = run(mode, out)
            self.assertEqual(result.returncode, 0, result.stderr)
        pages = {}
        for path in site.glob("*.html"):
            view = Page()
            view.feed(path.read_text(encoding="utf8"))
            pages[path.name] = view
        self.assertEqual(set(pages), {"index.html"} | {f.stem + ".html" for f in self.path.glob("*.md")})
        for name, view in pages.items():
            for url in view.links:
                if url.startswith("https://"):
                    continue
                target, _, fragment = url.partition("#")
                self.assertTrue((site / (target or name)).is_file(), (name, url))
                if fragment:
                    self.assertIn(fragment, pages[target or name].ids, (name, url))
        (self.path / "camera-presence.md").write_text("outdated")
        self.assertNotEqual(run("verify", self.path).returncode, 0)

    def test_uploaded_bytes(self):
        verify = runpy.run_path(str(ROOT / ".github/scripts/verify-assets.py"))["verify"]
        (self.path / "test.zip").write_bytes(b"abc")
        asset = dict(name="test.zip", size=3, state="uploaded",
                     digest="sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        verify(self.path, {"assets": [asset]})
        for invalid in ([], [asset, asset], [dict(asset, size=4)], [dict(asset, digest=None)],
                        [dict(asset, state="starter")], [dict(asset, name="wrong.zip")]):
            with self.assertRaises(ValueError):
                verify(self.path, {"assets": invalid})
        (self.path / "test.zip").write_bytes(b"abd")
        with self.assertRaises(ValueError):
            verify(self.path, {"assets": [asset]})

    def test_release_inputs(self):
        files = {**inventory["DESKTOP"], **inventory["FIRMWARE"]}
        src = self.path / "inputs"
        for folder, name in files.items():
            (src / folder).mkdir(parents=True)
            (src / folder / name).write_bytes(b"archive")
        out = self.path / "collected"
        inventory["collect"](src, out, False)
        self.assertEqual({p.name for p in out.iterdir()}, set(files.values()))
        extra = src / folder / "PresSense-windows-x64.zip"
        extra.write_bytes(b"collision")
        with self.assertRaises(ValueError):
            inventory["collect"](src, self.path / "collision", False)
        extra.unlink()
        (src / folder / name).unlink()
        with self.assertRaises(ValueError):
            inventory["collect"](src, self.path / "missing", False)


if __name__ == "__main__":
    unittest.main()
