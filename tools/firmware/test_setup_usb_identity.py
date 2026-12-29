"""Synthetic Windows Plug and Play catalogs. Never open a real device."""
from dataclasses import replace
import unittest

import pressense_flash as fw


KEY = b"S" * 32
SERIAL = "AA:BB:CC:DD:EE:01"
BASE = fw.SetupUsbRow(
    port="COM7", vendor=0x303A, product=0x1001, serial=SERIAL,
    parent_instance=fr"USB\VID_303A&PID_1001\{SERIAL}",
    interface_instance=r"USB\VID_303A&PID_1001&MI_00\1&FIXTURE&2",
    interface_path=r"\\?\usb#opaque-fixture#7", present=True, serial_backed=True,
)


class SetupUsbIdentityTests(unittest.TestCase):
    def test_confirmed_source_retains_identity_across_safe_rechecks(self):
        identity = fw.setup_usb_identity([BASE], "COM7", KEY)
        self.assertEqual(len(identity), 32)
        casing = replace(BASE, port="com7", serial=SERIAL.lower(),
                         parent_instance=BASE.parent_instance.lower(),
                         interface_instance=BASE.interface_instance.lower(),
                         interface_path=BASE.interface_path.upper())
        for seen in ([BASE], [casing], [BASE, replace(BASE, present=False)]):
            self.assertEqual(fw.setup_usb_identity(seen, "com7", KEY, expected=identity), identity)
        self.assertNotEqual(fw.setup_usb_identity([BASE], "COM7", b"X" * 32), identity)
        self.assertNotIn(SERIAL, repr(BASE))

    def test_nonserialized_instance_invalid_flags_and_duplicate_devices_fail_closed(self):
        different_port = replace(BASE, port="COM19",
                                 interface_instance=r"USB\VID_303A&PID_1001&MI_01\1&OTHER&2",
                                 interface_path=r"\\?\usb#opaque-fixture#19")
        for rows in (
            [replace(BASE, serial_backed=False)],
            [replace(BASE, serial=None)],
            [replace(BASE, present=False)],
            [replace(BASE, parent_instance=r"USB\VID_303A&PID_1001\5&GENERATED&0")],
            [replace(BASE, serial="6")],  # pyserial fallback is not a real USB serial.
            [BASE, different_port],
            [BASE, replace(different_port, serial_backed=False)],
            [BASE, replace(different_port, port="com7", vendor=0x8888)],
            [BASE, replace(different_port, serial="SERIAL01", interface_path=BASE.interface_path)],
            [BASE, BASE],
        ):
            with self.subTest(catalog_size=len(rows)):
                with self.assertRaisesRegex(fw.Refused, "could not be verified uniquely") as error:
                    fw.setup_usb_identity(rows, "COM7", KEY)
                self.assertNotIn(SERIAL, str(error.exception))
                self.assertNotIn("COM7", str(error.exception))

    def test_unresolved_relevant_row_and_malformed_absence_cannot_hide_duplicates(self):
        serial = "AA:BB:CC:DD:EE:02"
        known_other = replace(BASE, port="COM9", serial=serial,
                              parent_instance=fr"USB\VID_303A&PID_1001\{serial}",
                              interface_instance=r"USB\VID_303A&PID_1001&MI_00\ROUTE2",
                              interface_path=r"\\?\usb#fixture#9")
        unresolved = replace(known_other, serial=None, parent_instance="", serial_backed=False)
        for row in (unresolved, replace(unresolved, vendor=0, product=0),
                    replace(known_other, present=0), replace(known_other, present="false"),
                    replace(known_other, present=False, vendor=True),
                    replace(known_other, present=False, serial_backed=1)):
            with self.assertRaises(fw.Refused):
                fw.setup_usb_identity([BASE, row], "COM7", KEY)
        unrelated = replace(unresolved, vendor=0, product=0,
                            interface_instance=r"USB\VID_9999&PID_1001\UNRELATED")
        witness = fw.setup_usb_identity([BASE], "COM7", KEY)
        self.assertEqual(fw.setup_usb_identity([BASE, known_other, unrelated], "COM7", KEY), witness)

    def test_same_com_or_same_board_with_changed_physical_route_cannot_keep_proof(self):
        start = fw.setup_usb_identity([BASE], "COM7", KEY)
        new_serial = "AA:BB:CC:DD:EE:02"
        for changed in (
            replace(BASE, serial=new_serial, parent_instance=fr"USB\VID_303A&PID_1001\{new_serial}"),
            replace(BASE, interface_path=r"\\?\usb#other-route"),
            replace(BASE, interface_instance=r"USB\VID_303A&PID_1001&MI_00\1&CHANGED&2"),
        ):
            with self.assertRaisesRegex(fw.Refused, "changed"):
                fw.setup_usb_identity([changed], "COM7", KEY, expected=start)

    def test_catalogs_and_identity_fields_are_bounded_without_truncating_duplicates(self):
        absent = replace(BASE, present=False)
        self.assertEqual(len(fw.setup_usb_identity([BASE] + [absent] * 63, "COM7", KEY)), 32)
        for rows, port, key, expected in (
            ([BASE] + [absent] * 64, "COM7", KEY, None),
            (iter([BASE]), "COM7", KEY, None),
            ([BASE], "COM7\n", KEY, None),
            ([BASE], "COM7", b"", None),
            ([BASE], "COM7", KEY, "deadbeef"),
            ([replace(BASE, interface_path="Z" * 513)], "COM7", KEY, None),
        ):
            with self.assertRaises(fw.Refused):
                fw.setup_usb_identity(rows, port, key, expected=expected)


if __name__ == "__main__":
    unittest.main()
