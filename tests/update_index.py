"""Offline release index checks; no GitHub, archives, or signing credentials."""
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

script = Path(__file__).resolve().parents[1] / ".github/scripts/build-update-index.py"
spec = importlib.util.spec_from_file_location("update_index", script)
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)


class UpdateInventory(unittest.TestCase):
    def fixture(self, root, tag):
        for suffix in mod.ASSETS.values():
            (root / f"PresSense-{tag}-{suffix}").write_bytes(suffix.encode())

    def test_deterministic_exact_target_digest(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for tag, channel in [("v1.2.3", "stable"), ("v1.2.4-rc.2", "beta"), ("v2.0.0-alpha.9", "alpha")]:
                self.fixture(root, tag)
                data = mod.build(root, tag, "b" * 40, fixture_mode=True)
                row = json.loads(data)
                self.assertEqual(row["channel"], channel)
                self.assertEqual(row["repository"], mod.REPOSITORY)
                self.assertEqual(len(row["artifacts"]), 3)
                self.assertEqual(mod.build(root, tag, "b" * 40, fixture_mode=True), data)
                for artifact in row["artifacts"]:
                    import hashlib
                    self.assertEqual(artifact["sha256"], hashlib.sha256((root / artifact["asset"]).read_bytes()).hexdigest())

    def test_missing_or_invalid_inputs(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            with self.assertRaises(FileNotFoundError):
                mod.build(root, "v1.2.3", "b" * 40, fixture_mode=True)
            for tag in ["v1.2.3-preview.1", "v1.2.3-alpha.01", "v1.2.3-rc.0"]:
                with self.assertRaises(ValueError):
                    mod.build(root, tag, "b" * 40, fixture_mode=True)
            with self.assertRaises(ValueError):
                mod.build(root, "v1.2.3", "../wrong-source", fixture_mode=True)


    def test_pinned_digest_rejects_link_and_oversized_input(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "artifact"
            source.write_bytes(b"demo")
            self.assertEqual(mod.pinned_digest(source, fixture_mode=True)[0], 4)
            link = root / "redirect"
            try:
                link.symlink_to(source)
            except OSError:
                pass  # Windows without symlink permission; hardened CI is Linux.
            else:
                with self.assertRaises(ValueError):
                    mod.pinned_digest(link, fixture_mode=True)
            with source.open("r+b") as stream:
                stream.truncate(mod.MAX + 1)
            with self.assertRaises(ValueError):
                mod.pinned_digest(source, fixture_mode=True)


if __name__ == "__main__":
    unittest.main()
