import pathlib
import tempfile
import unittest

import reviewed_product_build_inputs as build


class ReviewedMsvcEnvironment(unittest.TestCase):
    def test_pinned_paths_shared_without_inherited_overrides(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            for name in ("vc/bin/cl.exe", "vc/bin/link.exe", "vc/bin/lib.exe", "sdk/bin/rc.exe", "sdk/bin/mt.exe",
                         "vc/pressense-x64-toolchain.cmake", "source/tools/managed-update/pressense-x64-toolchain.cmake"):
                leaf = root/name
                leaf.parent.mkdir(parents=True, exist_ok=True)
                leaf.write_bytes(b"same exact fixture source")
            for name in ("vc/include", "sdk/include/ucrt", "sdk/include/shared", "sdk/include/um",
                         "sdk/include/winrt", "sdk/include/cppwinrt", "vc/lib/x64", "sdk/lib/ucrt/x64",
                         "sdk/lib/um/x64"):
                (root/name).mkdir(parents=True, exist_ok=True)
            env = build.reviewed_msvc_environment(root)
            self.assertEqual(env["LIB"].split(";"), [str(root/n) for n in
                             ("vc/lib/x64", "sdk/lib/ucrt/x64", "sdk/lib/um/x64")])
            self.assertEqual(len(env["INCLUDE"].split(";")), 6)
            self.assertTrue(all(not env[name] for name in ("LIBPATH", "CL", "_CL_", "LINK", "_LINK_")))
            replaced = root/"vc/pressense-x64-toolchain.cmake"
            replaced.write_bytes(b"different fixture source")
            with self.assertRaisesRegex(Exception, "differs from the protected Git source"):
                build.reviewed_msvc_environment(root)
            replaced.unlink()
            with self.assertRaisesRegex(Exception, "canonical toolchain leaf missing"):
                build.reviewed_msvc_environment(root)


if __name__ == "__main__":
    unittest.main()
