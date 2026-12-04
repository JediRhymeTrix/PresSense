import hashlib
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

    def run_stub(self):
        return self


class Tool:
    def __init__(self, rom):
        self.rom = rom
        self.writes = 0
        self.bad_readback = False

    def detect_chip(self, opened, **settings):
        if opened is not self or settings != {"connect_mode": "no_reset", "connect_attempts": 2}:
            raise AssertionError("The operation must use the pre-opened ROM port")
        return self.rom

    def main(self, args, *, esp):
        if esp is not self.rom or "--force" in args or "--erase-all" in args:
            raise AssertionError("Unsafe flash invocation")
        self.writes += 1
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

    def test_refuses_ambiguity_geometry_target_and_downgrade(self):
        name = "/dev/cu.fixture"
        self.assertEqual(fw.selected_port([port(name)], name)[0], name)
        for inventory in [[], [port(name), port("/dev/cu.other", "other")], [port("/dev/cu.other")]]:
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
