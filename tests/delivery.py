"""Offline checks for guide rendering, archive parity and release collection."""
from html.parser import HTMLParser
from pathlib import Path
import os
import re
import runpy
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
from zipfile import ZipFile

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

    def test_setup_rejects_verified_images_for_the_wrong_desktop_release(self):
        stage = runpy.run_path(str(ROOT / ".github/scripts/stage-setup.py"))
        stage_fn = stage["stage"]
        manifest = stage_fn.__globals__["tomllib"].loads((ROOT / "desktop/Cargo.toml").read_text(encoding="utf-8"))
        desktop_version = manifest["package"]["version"]
        for wrong_target in stage["TARGETS"]:
            with self.subTest(target=wrong_target):
                inputs = self.path / ("input-" + wrong_target)
                inputs.mkdir()
                for target in stage["TARGETS"]:
                    with ZipFile(inputs / f"PresSense-{target}-super-mini.zip", "w") as archive:
                        for name in [*stage["FILES"].values(), "firmware.json"]:
                            archive.writestr(name, b"fixture")
                # Simulate the output of the existing real image/package checks.
                # Version drift is rejected even after those checks succeed.
                def verified_package(_path, target):
                    return ("0.0.0-alpha.1" if target == wrong_target else desktop_version), {}
                output = self.path / ("setup-" + wrong_target)
                globals_ = stage_fn.__globals__
                with patch.dict(globals_, {"read_package": verified_package,
                                            "download": lambda *_: self.fail("Network attempted after release drift")}):
                    with self.assertRaisesRegex(ValueError, rf"{wrong_target} firmware .* does not match desktop release"):
                        stage_fn(inputs, output)
                self.assertFalse((output / "files.json").exists())

    def test_readme_navigation(self):
        text = (ROOT / "README.md").read_text(encoding="utf8")
        view = Page()
        view.feed(text)
        for url in view.links + re.findall(r"\]\(([^)\s]+)\)", text):
            if url.startswith("https://"):
                continue
            name, _, fragment = url.partition("#")
            target = ROOT / (name or "README.md")
            self.assertTrue(target.exists(), url)
            if fragment:
                headings = re.findall("^#+ (.*)$", target.read_text(encoding="utf8"), re.M)
                self.assertIn(fragment, [re.sub(r"[^\w -]", "", h.lower()).replace(" ", "-")
                                         for h in headings], url)

    def test_container_guides_without_git(self):
        command = [sys.executable, str(ROOT / "tools/guides.py"), "stage", self.path]
        env = dict(os.environ, GITHUB_ACTIONS="true", GITHUB_SHA="a" * 40, PATH="")
        result = subprocess.run(command, env=env, text=True, capture_output=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("/blob/" + "a" * 40 + "/CHANGELOG.md",
                      (self.path / "releases.md").read_text(encoding="utf8"))
        env["GITHUB_SHA"] = "main"
        result = subprocess.run(command, env=env, text=True, capture_output=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("Invalid source commit", result.stderr)

    def test_guides(self):
        def run(mode, out):
            return subprocess.run([sys.executable, str(ROOT / "tools/guides.py"), mode, out],
                                  text=True, capture_output=True)
        site = self.path / "preview"
        for mode, out in (("site", site), ("stage", self.path), ("verify", self.path)):
            result = run(mode, out)
            self.assertEqual(result.returncode, 0, result.stderr)
        notice = self.path / "eframe-LICENSE-MIT.txt"
        source = ROOT / "desktop/vendor/eframe-0.31.1/LICENSE-MIT"
        self.assertEqual(notice.read_bytes(), source.read_bytes())
        resources = self.path / "PresSense.app/Contents/Resources"
        resources.mkdir(parents=True)
        embedded = resources / notice.name
        self.assertIn("Missing or changed eframe license", run("verify", self.path).stderr)
        embedded.write_bytes(source.read_bytes())
        self.assertEqual(run("verify", self.path).returncode, 0)
        for target in (notice, embedded):
            target.write_bytes(b"truncated")
            self.assertIn("Missing or changed eframe license", run("verify", self.path).stderr)
            target.write_bytes(source.read_bytes())
        sha = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
        self.assertIn("](hardware.md)", (self.path / "START-HERE.md").read_text(encoding="utf8"))
        self.assertIn(f"/blob/{sha}/CHANGELOG.md", (self.path / "releases.md").read_text(encoding="utf8"))
        for guide in self.path.glob("*.md"):
            text = guide.read_text(encoding="utf8")
            self.assertNotIn("libfile_", text)
            self.assertNotIn("JediRhymeTrix/PresSense/blob/main/", text)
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
