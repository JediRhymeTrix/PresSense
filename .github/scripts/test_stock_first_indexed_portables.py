import hashlib
import io
import os
from pathlib import Path
import runpy
import tempfile
import unittest


SCRIPTS=Path(__file__).parent
stage=runpy.run_path(str(SCRIPTS/"prepare-stock-first-publication.py"))
index=runpy.run_path(str(SCRIPTS/"build-update-index.py"))
TAG="v0.1.999-alpha.1"
SOURCE="1"*40


@unittest.skipUnless(os.name=="posix" and hasattr(os,"O_NOFOLLOW"),"requires POSIX held file reads")
class StockIndexedPortableTests(unittest.TestCase):
    def stage_fixture(self, parent, changed=None):
        from types import SimpleNamespace
        root=parent/"verified-stock-stage"
        root.mkdir()
        inputs={f"PresSense-{TAG}-{suffix}":f"protected original {suffix}".encode()
                for suffix in stage["PORTABLES"]}
        managed=f"PresSense-{TAG}-windows-x64-managed.zip"
        archive=f"PresSense-{TAG}-windows-x64-first-enrollment.zip"
        for n,b in {**inputs,managed:b"managed",archive:b"FIRST"}.items():
            (root/n).write_bytes(b)
        idx=index["build"](root,TAG,SOURCE,managed=True)
        names=(managed,"update-index.json",archive)
        signed=(b"managed",idx,b"FIRST")
        pins=[hashlib.sha256(x).hexdigest() for x in signed]
        if changed=="portable":
            first=next(iter(inputs))
            (root/first).write_bytes(b"x"*len(inputs[first]))
        elif changed=="index":
            signed=(signed[0],idx.replace(SOURCE.encode(),b"2"*40),signed[2])
            # A different receipt at this step may still describe the wrong bytes.
            pins[1]=hashlib.sha256(signed[1]).hexdigest()
        expected={**inputs,**dict(zip(names,signed))}
        out=parent/"approved-payload"
        def place_once(pending,output):
            self.assertFalse(output.exists())
            pending.rename(output)
        return (
            lambda: stage["stage_exact_indexed_payload"](root,out,TAG,SOURCE,SimpleNamespace(**index),place_once,
                                            names,tuple(io.BytesIO(x) for x in signed),pins),
            out,expected,
        )

    def test_verbatim_three_original_portable_bytes_and_signed_subjects(self):
        with tempfile.TemporaryDirectory() as directory:
            run,out,expected=self.stage_fixture(Path(directory))
            run()
            self.assertEqual({p.name:p.read_bytes() for p in out.iterdir()},expected)

    def test_modified_archive_or_index_does_not_leave_a_payload(self):
        for mode in ("portable","index"):
            with self.subTest(mode=mode),tempfile.TemporaryDirectory() as directory:
                run,out,_=self.stage_fixture(Path(directory),mode)
                with self.assertRaises(ValueError):
                    run()
                self.assertFalse(out.exists())


if __name__=="__main__":
    unittest.main()
