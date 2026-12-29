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


if __name__=="__main__":
    unittest.main()
