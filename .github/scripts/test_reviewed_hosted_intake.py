import runpy
from pathlib import Path
from zipfile import ZipInfo
import unittest

BASE=Path(__file__).parent
m=runpy.run_path(str(BASE/"materialize-reviewed-hosted-windows-inputs.py"))


class HostedIntakeRefusals(unittest.TestCase):
    def test_unsafe_input_refusals(self):
        known=[ZipInfo(p+"/leaf.bin") for p in sorted(m["LEAVES"])]
        for x in ("approval/leaf.bin","approval/LEAF.bin","approval/./bogus",
                  "projection/a:stream","companions/CON","projection/.git/config",
                  "role-kit/../copy"):
            with self.subTest(x=x),self.assertRaises(ValueError):
                m["entry_paths"](known+[ZipInfo(x)])



    def test_real_ordinary_file_is_not_admin_held(self):
        import os
        import tempfile
        if os.name != "nt":
            self.skipTest("native Windows file hold required")
        import ctypes as c
        if c.WinDLL("shell32").IsUserAnAdmin():
            self.skipTest("ordinary standard-user negative only")
        import package_windows as files
        from package_reviewed_windows_pair import admin_owned_handle
        with tempfile.TemporaryDirectory(dir=BASE.parent.parent) as folder:
            root=Path(folder).resolve()
            (root/"ordinary").write_bytes(b"ordinary test file")
            with files.windows_stage(root,file_check=admin_owned_handle) as (_,opened):
                with self.assertRaisesRegex(ValueError,"administrator owner and protected DACL"):
                    opened("ordinary")

    def test_windows_acl_factory_and_protected_entry_use_actual_native_callable_contract(self):
        import os
        import tempfile
        from unittest.mock import patch
        if os.name != "nt":
            self.skipTest("real Windows API binding required")
        original=m["windows_acl_apis"]()
        self.assertIs(m["windows_acl_apis"](),original)
        self.assertEqual(len(original),12)
        self.assertTrue(all(callable(f) for f in original))
        with tempfile.TemporaryDirectory(dir=BASE.parent.parent) as directory:
            root=Path(directory).resolve()
            path=root/"ordinary-scratch"
            path.write_bytes(b"native factory and bounded negative test")
            calls=[]
            def refuse_exact(path_arg,*args):
                calls.append(path_arg)
                return None
            binding=lambda: (refuse_exact,*original[1:])
            with patch.dict(m["protected_entry"].__globals__,windows_acl_apis=binding):
                with self.assertRaisesRegex(ValueError,"cannot open original fixed-volume ACL handle"):
                    m["protected_entry"](path,root)
            self.assertEqual(calls,[str(path)])


    def test_github_outer_rejects_direct_layout_and_surplus_member(self):
        import tempfile
        from zipfile import ZipFile
        with tempfile.TemporaryDirectory() as d:
            root=Path(d)
            for several in (False,True):
                outer=root/("surplus.zip" if several else "direct.zip")
                payload=root/"should-not-exist.zip"
                with ZipFile(outer,"w") as z:
                    z.writestr("approval/approved-hosted-build-only.json",b"not reviewed")
                    if several:
                        z.writestr("presense-reviewed-hosted-compiler-inputs.zip",b"not reviewed")
                with self.assertRaisesRegex(ValueError,"pack-only"):
                    m["unpack_artifact_payload"](outer,payload)
                self.assertFalse(payload.exists())

    def test_outer_payload_budget_refuses_before_copy(self):
        import tempfile
        from unittest.mock import patch
        from zipfile import ZipFile
        with tempfile.TemporaryDirectory() as d:
            root=Path(d)
            outer=root/"outer.zip"
            with ZipFile(outer,"w") as z:
                z.writestr("presense-reviewed-hosted-compiler-inputs.zip",b"test byte budget")
            payload=root/"too-large.zip"
            with patch.dict(m["unpack_artifact_payload"].__globals__,{"LIMIT":2}):
                with self.assertRaisesRegex(ValueError,"pack-only"):
                    m["unpack_artifact_payload"](outer,payload)
            self.assertFalse(payload.exists())

if __name__=="__main__":
    unittest.main()
