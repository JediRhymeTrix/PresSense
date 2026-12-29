import io
from types import SimpleNamespace
import unittest
import zipfile

from initial_alpha_enrollment_kickoff_material import checked_archive, digest, REPO_ID


class MaterialArchiveTest(unittest.TestCase):
    def test_exact_held_zip_and_changed_origin(self):
        packaged = io.BytesIO()
        with zipfile.ZipFile(packaged, "w") as z:
            z.writestr("good.json", b"{}")
        raw = packaged.getvalue()
        pin = SimpleNamespace(artifact_id=17, run_id=20, source="a"*40, archive_sha256=digest(raw))
        meta = dict(id=17, name="fixed", expired=False, digest="sha256:"+pin.archive_sha256,
                    size_in_bytes=len(raw), workflow_run=dict(id=20, head_sha=pin.source,
                    repository_id=REPO_ID, head_repository_id=REPO_ID))
        read = SimpleNamespace(json=lambda _: meta)
        self.assertEqual(checked_archive(read, lambda *_: raw, pin, "fixed", {"good.json": 2}),
                         {"good.json": b"{}"})
        with self.assertRaises(ValueError):
            checked_archive(read, lambda *_: raw, pin, "fixed", {"bad.json": 2})
        with self.assertRaises(ValueError):
            checked_archive(read, lambda *_: raw+b"X", pin, "fixed", {"good.json": 2})

        def changed(*_):
            meta["workflow_run"]["head_repository_id"] += 1
            return raw
        with self.assertRaises(ValueError):
            checked_archive(read, changed, pin, "fixed", {"good.json": 2})
