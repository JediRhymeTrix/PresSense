"""Offline public dependency and policy checks, not a hosted approval or acquisition."""
from contextlib import contextmanager
from hashlib import sha256
from io import BytesIO
from pathlib import Path
from tempfile import TemporaryDirectory
import runpy
from unittest import TestCase
from unittest.mock import Mock

from hosted_owner_original import canonical
from stock_role4_public_data_origin import observe_public_data
import stock_role4_public_python_projection as projection

SCRIPT=Path(__file__).resolve().parents[2]/".github/scripts/prepare-role4-public-compiler-inputs.py"
DRIVER=runpy.run_path(str(SCRIPT))


class DataDriver(TestCase):
    def test_refusal_diagnostics_allow_only_fixed_phase_labels(self):
        redact=DRIVER["_refusal"]
        stage=DRIVER["_Phase"]
        self.assertEqual(redact(stage.GO_MODULES),
            "Protected public compiler-input preparation refused (stage=public-go-modules).")
        self.assertEqual(redact("do-not-render-from-any-runtime-input"),
            "Protected public compiler-input preparation refused (stage=runner-setup).")

    def test_initial_original_refusal_labels_gate_before_any_write(self):
        from os import name
        if name!="nt":
            self.skipTest("actual Windows runtime gate")
        stage=DRIVER["_Phase"]
        progress=[stage.SETUP]
        reader=Mock()
        seal=Mock()
        with self.assertRaisesRegex(ValueError,"not the original owner"):
            DRIVER["run"](reader,{},seal=seal,progress=progress)
        self.assertIs(progress[0],stage.ORIGINAL)
        self.assertEqual([],reader.mock_calls)
        self.assertEqual([],seal.mock_calls)

    def test_wrong_job_never_contacts_github_or_uses_ambient_python(self):
        reader=Mock()
        with self.assertRaisesRegex(ValueError,"not the original owner"):
            observe_public_data(reader,{},lambda:123)
        self.assertEqual([],reader.mock_calls)

    def test_exact_public_surface_no_new_storage_or_credential_route(self):
        check=DRIVER["_public_url"]
        url=projection.PUBLIC_PYTHON_EMBED_URL
        self.assertEqual(check("python",url),url)
        with self.assertRaises(ValueError):
            check("python","https://www.python.org/ftp/python/3.12.10/python-3.12.10-amd64.exe")
        with self.assertRaises(ValueError):
            check("python",url,redirect=True)
        official="https://proxy.golang.org/golang.org/toolchain/@v/v0.0.1-go1.27.3.windows-amd64.zip"
        self.assertEqual(check("go",official),official)
        official_signed="https://storage.googleapis.com/proxy-golang-org-prod/abc.zip?public-signed-query"
        self.assertEqual(check("go",official_signed,redirect=True),official_signed)
        for bad in ("http://proxy.golang.org/golang.org/toolchain/@v/a.zip",
                    "https://evil.invalid/golang.org/toolchain/@v/a.zip",
                    "https://storage.googleapis.com/not-go/abc.zip",
                    "https://abc@proxy.golang.org/golang.org/toolchain/@v/a.zip"):
            with self.subTest(bad=bad),self.assertRaises(ValueError):
                check("go",bad,redirect=True)
        self.assertEqual(projection.PTH_BYTES,b"."+bytes([10])+b"python312.zip"+bytes([10]))

    def test_official_archive_and_independent_portable_policy_must_match(self):
        exact_policy=DRIVER["measurement_selection"]
        inventory="e"*64
        policy=dict(schema="presense-role4-public-python-approval-v1",version=DRIVER["PUBLIC_PYTHON_VERSION"],
                    origin=projection.PUBLIC_PYTHON_EMBED_URL,spdx=DRIVER["PUBLIC_PYTHON_SPDX"],
                    distribution_sha256=projection.PUBLIC_PYTHON_EMBED_SHA256,inventory_sha256=inventory)
        raw=canonical(policy)
        env=dict(ROLE4_PUBLIC_APPROVED_PYTHON=raw.decode("ascii"),
                 ROLE4_PUBLIC_APPROVED_PYTHON_SHA256=sha256(raw).hexdigest())
        self.assertEqual(exact_policy(env,inventory),policy)
        with self.assertRaisesRegex(ValueError,"changed after review"):
            exact_policy(env,"9"*64)

        download=DRIVER["fetch_public_embed"]
        @contextmanager
        def public(kind,url,current):
            self.assertTrue(current())
            self.assertEqual((kind,url),("python",projection.PUBLIC_PYTHON_EMBED_URL))
            yield BytesIO(b"fixture wrong official archive body")
        namespace=download.__globals__
        previous=namespace["public_read"]
        namespace["public_read"]=public
        try:
            with TemporaryDirectory() as d,self.assertRaisesRegex(ValueError,"published SPDX checksum"):
                download(Path(d)/projection.PUBLIC_PYTHON_EMBED_ASSET,lambda:True)
        finally:
            namespace["public_read"]=previous
