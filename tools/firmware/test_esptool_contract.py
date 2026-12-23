"""Run the pinned Espressif API against a memory-only transport. No serial I/O."""
import contextlib
import hashlib
import io
from pathlib import Path
import sys
from types import SimpleNamespace
from unittest.mock import create_autospec, patch
import zlib

# -I ignores PYTHONPATH. Only the staged, desktop-embedded helper is imported.
sys.path.insert(0, str(Path(__file__).resolve().parent))
import pressense_flash as fw
import esptool
from serial import SerialException


class Rom:
    IS_STUB = False
    secure_download_mode = False
    stub_is_disabled = False
    BOOTLOADER_FLASH_OFFSET = 0

    def __init__(self, target, opened, interrupt=False):
        self.CHIP_NAME = {"esp32s3": "ESP32-S3", "esp32c3": "ESP32-C3"}[target]
        self.IMAGE_CHIP_ID = fw.TARGETS[target][0]
        self._port = opened
        self.interrupt = interrupt
        self.load_count = 0
        self.begin_count = 0
        self.flash = {}
        self.factory = b"\xff" * 256

    def uses_usb_jtag_serial(self):
        return True

    def get_flash_encryption_enabled(self):
        return False

    def get_encrypted_download_disabled(self):
        return False

    def get_secure_boot_enabled(self):
        return False

    def get_chip_description(self):
        return self.CHIP_NAME

    def get_chip_features(self):
        return ["fixture"]

    def get_crystal_freq(self):
        return 40

    def get_usb_mode(self):
        return "USB-Serial/JTAG"

    def get_chip_revision(self):
        return 3

    def get_major_chip_version(self):
        return 0

    def get_minor_chip_version(self):
        return 3

    def flash_spi_attach(self, pins):
        assert pins == 0

    def flash_type(self):
        return 0

    def flash_id(self):
        return 0x1640EF

    def read_spiflash_sfdp(self, address, bits):
        return 0xEF

    def flash_set_parameters(self, capacity):
        assert capacity == fw.FLASH_BYTES

    def read_mac(self, mac_type="BASE_MAC"):
        return (1, 2, 3, 4, 5, 6) if mac_type == "BASE_MAC" else None

    def read_flash(self, offset, length):
        value = self.flash.get(offset, self.factory if offset == fw.APP_OFFSET else b"")
        return value.ljust(length, b"\xff")[:length]

    def flash_md5sum(self, address, size):
        return hashlib.md5(self.read_flash(address, size), usedforsecurity=False).hexdigest()

    def run_stub(self):
        self.load_count += 1
        assert self.load_count == 1
        return Stub(self)


class Stub:
    IS_STUB = True
    WRITE_FLASH_ATTEMPTS = 2
    FLASH_SECTOR_SIZE = 4096
    FLASH_WRITE_SIZE = 0x4000

    def __init__(self, rom):
        self.rom = rom
        self._port = rom._port

    def __getattr__(self, name):
        return getattr(self.rom, name)

    def run_stub(self):
        raise esptool.FatalError("Fixture rejected a second RAM loader upload")

    def flash_defl_begin(self, size, compressed, address):
        assert size > 0
        self.rom.begin_count += 1
        if self.rom.interrupt:
            raise SerialException("Synthetic interruption on private-path")
        self.address = address
        self.decode = zlib.decompressobj()
        self.rom.flash[address] = b""
        return (compressed + self.FLASH_WRITE_SIZE - 1) // self.FLASH_WRITE_SIZE

    def flash_defl_block(self, data, sequence, timeout):
        self.rom.flash[self.address] += self.decode.decompress(data)

    def flash_md5sum(self, address, size):
        return self.rom.flash_md5sum(address, size)

    def read_reg(self, address, timeout):
        return 0

    def flash_begin(self, size, address):
        # The pinned implementation uses a zero-length command when finishing.
        assert size == 0

    def flash_defl_finish(self, reboot):
        assert not reboot


def forbid(*args, **kwargs):
    raise AssertionError("The fixture must never discover, open or reopen a real serial port")


def exercise(target, package):
    version, images = fw.read_package(package, target)
    opened = SimpleNamespace(port="COM42", open=forbid, close=forbid)
    loader = {"esp32s3": esptool.targets.ESP32S3ROM,
              "esp32c3": esptool.targets.ESP32C3ROM}[target].STUB_CLASS
    for outcome in ("success", "interrupted", "manual", "api_error"):
        interrupted = outcome == "interrupted"
        restart = create_autospec(loader.hard_reset)
        if outcome == "manual":
            restart.side_effect = SerialException("Synthetic disconnect")
        elif outcome == "api_error":
            restart.side_effect = TypeError("Synthetic restart API error")
        # Supply a distinct fresh ROM object for the reconnection after the
        # read-only inspection. Preserve only the physical chip identity.
        inspected = Rom(target, opened)
        confirmed = Rom(target, opened)
        roms = iter([inspected, confirmed])

        def detect(port, connect_mode, connect_attempts):
            assert port is opened
            assert connect_mode == "default_reset" and connect_attempts == 2
            return next(roms)

        diagnostic = fw.Diagnostic()
        with patch.object(esptool, "detect_chip", detect), patch.object(
            Stub, "hard_reset", restart, create=True
        ):
            known = fw.maintenance(esptool, opened, lambda: None, "inspect", auto=True)
            assert inspected.load_count == inspected.begin_count == 0
            confirmed.interrupt = interrupted
            try:
                observed = fw.maintenance(
                    esptool, opened, lambda: None, "provision", target, version, images,
                    initial=True, auto=True, reset=True, expected_device=known["device"],
                    expected_state=[known["state"], known["version"]], diagnostic=diagnostic,
                    confirm_write=True,
                )
            except SerialException as failure:
                assert interrupted
                restart.assert_not_called()
                assert diagnostic.write_state == "may_have_started"
                assert diagnostic.phase == "flash_write"
                assert confirmed.begin_count == 1
                assert "private-path" not in fw.failure(failure, diagnostic.phase)[1]
            else:
                assert not interrupted and observed["version"] == version
                assert diagnostic.write_state == "verified"
                assert confirmed.begin_count == 3
                assert diagnostic.phase == ("restart_manual" if outcome != "success" else "restart")
                assert restart.call_count == 1
                assert restart.call_args.args[0].rom is confirmed
                assert restart.call_args.kwargs == ({"uses_usb": True} if target == "esp32c3" else {})
                for address, data in images.items():
                    assert confirmed.flash[address][:len(data)] == data
            assert confirmed.load_count == 1


if __name__ == "__main__":
    assert esptool.__version__ == "4.9.0"
    with contextlib.redirect_stdout(io.StringIO()), patch.object(esptool, "get_port_list", forbid), \
         patch.object(esptool, "get_default_connected_device", forbid):
        for target, package in zip(("esp32s3", "esp32c3"), map(Path, sys.argv[1:]), strict=True):
            exercise(target, package)
    print("Pinned Espressif main passed single RAM-loader, verified write and no-retry fixtures for S3 and C3")
