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

if __name__=="__main__":
    unittest.main()
