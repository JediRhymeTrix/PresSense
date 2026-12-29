"""Receipt admission refuses before holding, writing or granting any role."""
import os
from pathlib import Path
import tempfile
from unittest import TestCase, main, skipUnless
from unittest.mock import Mock, patch

import stock_native_kit_material as material
from stock_same_run_native_provider import HeldStockNativeRoleKit


class SameRunRoleKit(TestCase):
    def test_absent_original_does_not_read_files(self):
        current=Mock(return_value=True)
        with patch.object(material.core,"windows_stage") as fs:
            with self.assertRaisesRegex(ValueError,"protected same-run"):
                with material.hold_measured_native_role_kit(scope=None,raw_manifest=None,outputs=None,
                                                           seal_entry=Mock(),current_native=current):
                    self.fail("unapproved kit received")
            fs.assert_not_called()
            current.assert_not_called()

    def test_compatible_kernel_objects_cannot_stand_in_for_approval(self):
        fake=HeldStockNativeRoleKit(None,123,"a"*40,"b"*40,"2"*64,42,43)
        independent=Mock(return_value=False)
        with (patch.object(material.os,"name","nt"),patch.object(material,"exact_isolated_job",return_value=True),
              patch.object(material.core,"windows_stage") as fs):
            with self.assertRaisesRegex(ValueError,"independently retained original"):
                with material.hold_measured_native_role_kit(scope=fake,raw_manifest=None,outputs=None,
                                                           seal_entry=Mock(),current_native=independent):
                    self.fail("foreign scope created a kit")
            independent.assert_called_once_with(fake)
            fs.assert_not_called()

    @skipUnless(os.name=="nt","Windows kernel granted rights")
    def test_native_rights_refuse_write_capable_file_objects(self):
        with tempfile.TemporaryDirectory() as scratch:
            path=Path(scratch)/"neutral.txt"
            with path.open("w+b") as writer:
                writer.write(b"neutral NTFS fixture")
                self.assertFalse(material.read_only_native_image(writer))
            with path.open("rb") as reader:
                self.assertTrue(material.read_only_native_image(reader))

    def test_incomplete_measured_roles_are_not_a_kit(self):
        with self.assertRaisesRegex(ValueError,"exact measured four-role"):
            material.measured_native_roles({},{})


if __name__=="__main__":
    main()
