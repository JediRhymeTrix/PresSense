import contextlib
import hashlib
import io
import sys
from unittest.mock import patch
import json
from pathlib import Path
import struct
import tempfile
from types import SimpleNamespace
import unittest

import pressense_flash as fw


def app(target, version="0.2.0-alpha.5", project=fw.PROJECT):
    image = bytearray(256)
    image[0:2] = b"\xe9\x01"
    struct.pack_into("<H", image, 12, fw.TARGETS[target][0])
    struct.pack_into("<I", image, 32, 0xABCD5432)
    image[48:48 + len(version)] = version.encode()
    image[80:80 + len(project)] = project.encode()
    return bytes(image)


def partition():
    return struct.pack("<HBBII16sI", 0x50AA, 0, 0, fw.APP_OFFSET, fw.APP_LIMIT, b"factory", 0) + b"\xff" * 32


class Rom:
    IS_STUB = False
    secure_download_mode = False

    def __init__(self, target, *, existing=None):
        self.IMAGE_CHIP_ID = fw.TARGETS[target][0]
        self.existing = existing if existing is not None else app(target, "0.2.0-alpha.4")
        self.table = partition()
        self.capacity = 0x16
        self.octal = 0
        self.protected = False
        self.port = True
        self.mac = (1, 2, 3, 4, 5, 6)
        self.stub_starts = 0

    def uses_usb_jtag_serial(self):
        return self.port

    def get_flash_encryption_enabled(self):
        return self.protected

    def get_secure_boot_enabled(self):
        return False

    def flash_spi_attach(self, _):
        pass

    def flash_id(self):
        return self.capacity << 16 | 0x40EF

    def flash_set_parameters(self, count):
        if count != fw.FLASH_BYTES:
            raise AssertionError(count)

    def flash_type(self):
        return self.octal

    def read_flash(self, offset, length):
        data = self.existing if offset == fw.APP_OFFSET else self.table
        return data.ljust(length, b"\xff")[:length]

    def read_mac(self):
        return self.mac

    def run_stub(self):
        self.stub_starts += 1
        return Stub(self)


class Stub:
    IS_STUB = True
    WRITE_FLASH_ATTEMPTS = 2

    def __init__(self, rom):
        self._port = rom._port
        self.rom = rom

    def flash_begin(self, size, *args):
        pass

    def flash_defl_begin(self, size, *args):
        pass

    def flash_md5sum(self, *args):
        pass

    def read_flash(self, offset, length):
        return self.rom.read_flash(offset, length)


class Tool:
    def __init__(self, rom):
        self.rom = rom
        self.rom._port = self
        self.port = 'COM42'
        self.modes = []
        self.writes = 0
        self.bad_readback = False
        self.offsets = []

    def detect_chip(self, opened, **settings):
        if opened is not self or settings["connect_attempts"] != 2:
            raise AssertionError("The operation must use the pre-opened ROM port")
        self.modes.append(settings["connect_mode"])
        return self.rom

    def main(self, args, *, esp):
        if esp is not self.rom or "--force" in args or "--erase-all" in args:
            raise AssertionError("Unsafe flash invocation")
        stub = esp.run_stub()
        if stub.WRITE_FLASH_ATTEMPTS != 1:
            raise AssertionError("The vendor must not reconnect after a write")
        stub.flash_defl_begin(256, 12, fw.APP_OFFSET)
        self.writes += 1
        self.offsets = [arg for arg in args if arg.startswith("0x")]
        if not self.bad_readback:
            self.rom.existing = Path(args[args.index("0x10000") + 1]).read_bytes()


def port(name, serial="fixture"):
    return SimpleNamespace(device=name, vid=fw.USB[0], pid=fw.USB[1], serial_number=serial, location="slot")


class Safety(unittest.TestCase):
    def test_probe_and_upgrade_both_chips(self):
        for target in fw.TARGETS:
            with self.subTest(target=target):
                tool = Tool(Rom(target))
                check = lambda: None
                self.assertEqual(fw.maintenance(tool, tool, check, "probe"), {"target": target, "flash_mib": 4})
                self.assertEqual(tool.writes, 0)
                result = fw.maintenance(tool, tool, check, "update", target,
                                        "0.2.0-alpha.5", {fw.APP_OFFSET: app(target)})
                self.assertEqual(result["version"], "0.2.0-alpha.5")
                self.assertEqual(tool.writes, 1)

    def test_windows_open_and_reentry(self):
        class Serial:
            def __init__(self, **options):
                self.port = options["port"]
                self.rts = self.dtr = True

            def open(self):
                if (self.port, self.rts, self.dtr) != ("COM42", False, False):
                    raise AssertionError("Windows opened the port before deasserting DTR/RTS")

        self.assertEqual(fw.open_serial(SimpleNamespace(Serial=Serial), "COM42", "win32").port, "COM42")
        for proceed_automatically in (True, False):
            tool = Tool(Rom("esp32s3"))
            seen = fw.maintenance(tool, tool, lambda: None, "inspect", auto=proceed_automatically)
            check = fw.Diagnostic()
            fw.maintenance(tool, tool, lambda: None, "provision", "esp32s3", "0.2.0-alpha.5",
                           {fw.APP_OFFSET: app("esp32s3")}, auto=proceed_automatically,
                           expected_device=seen["device"], expected_state=[seen["state"], seen["version"]],
                           diagnostic=check)
            self.assertEqual(tool.modes, ["default_reset" if proceed_automatically else "no_reset"] * 2)
            self.assertEqual(tool.rom.stub_starts, 1)
            self.assertEqual(check.write_state, "verified")

    def test_diagnostics_do_not_echo_exception_data(self):
        problem = RuntimeError("Could not connect: No serial data received. COM81 /Users/example")
        reason, message = fw.failure(problem, "rom_auto")
        self.assertEqual(reason, "rom_unreachable")
        self.assertNotIn("COM81", message)
        self.assertNotIn("example", message)

    def test_refuses_ambiguity_geometry_target_and_downgrade(self):
        name = "/dev/cu.fixture"
        self.assertEqual(fw.selected_port([port(name)], name)[0], name)
        self.assertEqual(fw.selected_port([port(name), port("/dev/cu.other", "other")], name)[0], name)
        for inventory in [[], [port(name), port(name, "other")], [port("/dev/cu.other")]]:
            with self.assertRaises(fw.Refused):
                fw.selected_port(inventory, name)
        for variant in ["different chip", "geometry", "octal", "security", "wrong USB", "downgrade", "changed port"]:
            with self.subTest(variant=variant):
                rom = Rom("esp32s3")
                target = "esp32s3"
                if variant == "different chip":
                    target = "esp32c3"
                elif variant == "geometry":
                    rom.capacity = 0x17
                elif variant == "octal":
                    rom.octal = 1
                elif variant == "security":
                    rom.protected = True
                elif variant == "wrong USB":
                    rom.port = False
                elif variant == "downgrade":
                    rom.existing = app("esp32s3", "0.2.0-alpha.6")
                def verify_port():
                    if variant == "changed port":
                        raise fw.Refused("USB changed")
                tool = Tool(rom)
                with self.assertRaises(fw.Refused):
                    fw.maintenance(tool, tool, verify_port, "update", target,
                                   "0.2.0-alpha.5", {fw.APP_OFFSET: app(target)})
                self.assertEqual(tool.writes, 0)

    def test_first_install_is_explicit_and_bad_readback_is_detected(self):
        target = "esp32s3"
        tool = Tool(Rom(target, existing=b"\xff" * 256))
        images = {0: b"boot fixture", fw.PARTITION_OFFSET: partition(), fw.APP_OFFSET: app(target)}
        with self.assertRaises(fw.Refused):
            fw.maintenance(tool, tool, lambda: None, "install", target, "0.2.0-alpha.5", images)
        self.assertEqual(tool.writes, 0)
        tool.bad_readback = True
        with self.assertRaises(fw.Refused):
            fw.maintenance(tool, tool, lambda: None, "install", target, "0.2.0-alpha.5", images, True)
        self.assertEqual(tool.writes, 1)

    def test_same_version_bundle_recovery_is_explicit_and_app_only(self):
        version = "0.2.0-alpha.5"
        for target in fw.TARGETS:
            expected_app = app(target, version) + b"verified payload"
            tool = Tool(Rom(target, existing=app(target, version) + b"corrupt payload!"))
            seen = fw.maintenance(tool, tool, lambda: None, "inspect")
            images = {0: b"fixture bootloader", fw.PARTITION_OFFSET: partition(), fw.APP_OFFSET: expected_app}
            expected = [seen["state"], seen["version"]]
            with self.assertRaises(fw.Refused):
                fw.maintenance(tool, tool, lambda: None, "provision", target, version, images,
                               expected_device=seen["device"], expected_state=expected)
            self.assertEqual(tool.writes, 0)
            diagnostic = fw.Diagnostic()
            tool.bad_readback = True
            with self.assertRaisesRegex(fw.Refused, "app bytes failed readback"):
                fw.maintenance(tool, tool, lambda: None, "recover", target, version, images,
                               expected_device=seen["device"], expected_state=expected, diagnostic=diagnostic)
            self.assertNotEqual(diagnostic.write_state, "verified")
            self.assertEqual(tool.offsets, ["0x10000"])
            tool.bad_readback = False
            fw.maintenance(tool, tool, lambda: None, "recover", target, version, images,
                           expected_device=seen["device"], expected_state=expected, diagnostic=diagnostic)
            self.assertEqual(tool.rom.existing, expected_app)
            self.assertEqual(tool.offsets, ["0x10000"])
            self.assertEqual(diagnostic.write_state, "verified")

    def test_recovery_refuses_changed_rom_layout_product_versions_and_missing_consent(self):
        target, bundled = "esp32s3", "0.2.0-alpha.5"
        images = {0: b"fixture", fw.PARTITION_OFFSET: partition(), fw.APP_OFFSET: app(target)}
        for case in ("newer", "older", "foreign", "layout", "chip", "identity", "unidentified", "partial"):
            with self.subTest(case=case):
                tool = Tool(Rom(target, existing=app(target, bundled)))
                seen = fw.maintenance(tool, tool, lambda: None, "inspect")
                expected = ["pressense", bundled]
                rom_key = seen["device"]
                recovery_images = images
                if case in ("newer", "older"):
                    tool.rom.existing = app(target, "0.2.0-alpha.6" if case == "newer" else "0.2.0-alpha.4")
                elif case == "foreign":
                    tool.rom.existing = app(target, bundled, "other")
                elif case == "layout":
                    tool.rom.table = b"wrong layout"
                elif case == "chip":
                    tool.rom.IMAGE_CHIP_ID = fw.TARGETS["esp32c3"][0]
                elif case == "identity":
                    tool.rom.mac = (9, 2, 3, 4, 5, 6)
                elif case == "unidentified":
                    rom_key = None
                elif case == "partial":
                    recovery_images = {fw.APP_OFFSET: app(target)}
                with self.assertRaises(fw.Refused):
                    fw.maintenance(tool, tool, lambda: None, "recover", target, bundled, recovery_images,
                                   expected_device=rom_key, expected_state=expected)
                self.assertEqual(tool.writes, 0)
        output = io.StringIO()
        with patch.object(sys, "argv", ["pressense_flash.py", "recover", "--target", target]), contextlib.redirect_stdout(output):
            self.assertEqual(fw.main(), 1)
        self.assertIn("Confirm the selected target", json.loads(output.getvalue())["error"])

    def test_wizard_binds_chip_and_factory_state_and_uses_app_only_for_updates(self):
        for target in fw.TARGETS:
            for initial in (True, False):
                with self.subTest(target=target, initial=initial):
                    tool = Tool(Rom(target, existing=b"\xff" * 256 if initial else None))
                    inspect = fw.maintenance(tool, tool, lambda: None, "inspect")
                    self.assertEqual(tool.writes, 0)
                    images = {0: b"boot fixture", fw.PARTITION_OFFSET: partition(), fw.APP_OFFSET: app(target)}
                    expected = [inspect["state"], inspect["version"]]
                    mac = tool.rom.mac
                    tool.rom.mac = (7, 8, 9, 10, 11, 12)
                    with self.assertRaises(fw.Refused):
                        fw.maintenance(tool, tool, lambda: None, "provision", target, "0.2.0-alpha.5",
                                       images, initial, expected_device=inspect["device"], expected_state=expected)
                    self.assertEqual(tool.writes, 0)
                    tool.rom.mac = mac
                    with self.assertRaises(fw.Refused):
                        fw.maintenance(tool, tool, lambda: None, "provision", target, "0.2.0-alpha.5",
                                       images, initial, expected_device=inspect["device"],
                                       expected_state=["foreign", None])
                    self.assertEqual(tool.writes, 0)
                    got = fw.maintenance(tool, tool, lambda: None, "provision", target, "0.2.0-alpha.5",
                                         images, initial, expected_device=inspect["device"], expected_state=expected)
                    self.assertEqual(got["target"], target)
                    self.assertEqual(tool.offsets, ["0x0", "0x8000", "0x10000"] if initial else ["0x10000"])

    def test_health_reports_are_fresh_and_distinct_from_bridge_only(self):
        body = bytearray(33)
        body[:2] = b"\x01\xaa"
        body[-2:] = b"\x55\x00"
        radar = b"\xf4\xf3\xf2\xf1\x21\x00" + body + b"\xf8\xf7\xf6\xf5"
        self.assertEqual(fw.radar_frames(radar), 1)
        self.assertEqual(fw.radar_frames(radar[:-1]), 0)

        class Bridge:
            def __init__(self, mode, frames, wrong_nonce=False):
                self.buffer = []
                self.mode = mode
                self.frames = frames
                self.wrong_nonce = wrong_nonce

            def write(self, request):
                nonce = b"00000000" if self.wrong_nonce else request.split()[1]
                data = b"PSH1 " + nonce + b" esp32s3 0.2.0-alpha.5 " + self.mode + b"\n"
                self.buffer.extend([data[:7], data[7:] + self.frames[:19], self.frames[19:]])

            def read(self, size):
                return self.buffer.pop(0) if self.buffer else b""

        live = fw.health_stream(Bridge(b"ready", radar + radar), read_window=0.03)
        self.assertTrue(live["bridge"])
        self.assertEqual(live["reports"], 2)
        idle = fw.health_stream(Bridge(b"waiting", b""), read_window=0.03)
        self.assertTrue(idle["bridge"])
        self.assertEqual(idle["reports"], 0)
        ignored = fw.health_stream(Bridge(b"ready", radar, wrong_nonce=True), read_window=0.03)
        self.assertFalse(ignored["bridge"])
        self.assertEqual(ignored["reports"], 1)

    def test_package_checks_each_target_hash_offset_and_version(self):
        for target in fw.TARGETS:
            with self.subTest(target=target), tempfile.TemporaryDirectory() as folder:
                root = Path(folder)
                boot = bytearray(24)
                boot[:3] = b"\xe9\x01\x02"
                boot[3] = 0x20 if target == "esp32s3" else 0x10
                struct.pack_into("<H", boot, 12, fw.TARGETS[target][0])
                images = {0: bytes(boot), fw.PARTITION_OFFSET: partition(), fw.APP_OFFSET: app(target)}
                manifest = dict(schema=1, target=target, board="supermini-4m", version="0.2.0-alpha.5",
                                physical_flash_bytes=fw.FLASH_BYTES, image_flash_bytes=fw.TARGETS[target][1], files=[])
                for offset, data in images.items():
                    name = fw.FILES[offset]
                    (root / name).parent.mkdir(parents=True, exist_ok=True)
                    (root / name).write_bytes(data)
                    manifest["files"].append(dict(offset=offset, path=name, size=len(data),
                                                  sha256=hashlib.sha256(data).hexdigest()))
                (root / "firmware.json").write_text(json.dumps(manifest))
                self.assertEqual(fw.read_package(root, target), (manifest["version"], images))
                other = "esp32c3" if target == "esp32s3" else "esp32s3"
                with self.assertRaises(fw.Refused):
                    fw.read_package(root, other)
                (root / fw.FILES[fw.APP_OFFSET]).write_bytes(app(other))
                with self.assertRaises(fw.Refused):
                    fw.read_package(root, target)


if __name__ == "__main__":
    unittest.main()
