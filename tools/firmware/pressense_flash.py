#!/usr/bin/env python3
"""PresSense USB maintenance. Runs only when the owner explicitly launches it."""
import argparse
import contextlib
import hashlib
import io
import json
import os
from pathlib import Path
import re
import struct
import sys
import tempfile

# Native USB Serial/JTAG identifies an ESP interface, not the attached chip.
USB = (0x303A, 0x1001)
TARGETS = {"esp32s3": (9, 4 * 1024**2), "esp32c3": (5, 2 * 1024**2)}
FLASH_BYTES = 4 * 1024**2
APP_OFFSET = 0x10000
PARTITION_OFFSET = 0x8000
APP_LIMIT = 0x100000
APP_DESCRIPTOR = 24 + 8  # Image header plus first segment header.
FILES = {0: "bootloader/bootloader.bin", PARTITION_OFFSET: "partition_table/partition-table.bin",
         APP_OFFSET: "pressense_bridge.bin"}
PROJECT = "pressense_bridge"


class Refused(ValueError):
    """A redacted, actionable firmware check failure."""


def version_key(version):
    # An older IDF build can prefix a tag with v and append Git description metadata.
    version = re.sub(r"-[0-9]+-g[0-9a-f]+(?:-dirty)?$", "", version.lstrip("v"))
    match = re.fullmatch(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)"
                         r"(?:-(alpha|beta|rc)\.([1-9][0-9]*))?(?:\+[\w.-]+)?", version)
    if not match:
        raise Refused("Cannot establish the installed PresSense version. No flash was written.")
    major, minor, patch, phase, seq = match.groups()
    rank = {"alpha": 0, "beta": 1, "rc": 2, None: 3}
    return int(major), int(minor), int(patch), rank[phase], int(seq or "0")


def image_identity(image):
    if len(image) < 112 or image[0] != 0xE9 or not 1 <= image[1] <= 16:
        raise Refused("Expected an ESP-IDF application image.")
    if struct.unpack_from("<I", image, APP_DESCRIPTOR)[0] != 0xABCD5432:
        raise Refused("The ESP-IDF application descriptor is missing.")
    def field(offset):
        value, end, _ = image[offset:offset + 32].partition(b"\0")
        if not end or not value or any(not 32 <= byte < 127 for byte in value):
            raise Refused("Invalid ESP-IDF application descriptor.")
        return value.decode("ascii")
    return struct.unpack_from("<H", image, 12)[0], field(APP_DESCRIPTOR + 48), field(APP_DESCRIPTOR + 16)


def check_app(image, target, version):
    if len(image) > APP_LIMIT or image_identity(image) != (TARGETS[target][0], PROJECT, version):
        raise Refused("The app image chip, project, version or factory partition limit disagrees.")
    version_key(version)


def check_partitions(data):
    apps = []
    for offset in range(0, len(data) - 31, 32):
        magic, kind, subtype, start, size = struct.unpack_from("<HBBII", data, offset)
        if magic in (0xFFFF, 0xEBEB):
            break
        if magic != 0x50AA:
            raise Refused("The partition table could not be verified.")
        if kind == 0:
            apps.append((subtype, start, size))
    if apps != [(0, APP_OFFSET, APP_LIMIT)]:
        raise Refused("Expected the PresSense single factory app partition at 0x10000.")


def file_bytes(path, size):
    if path.is_symlink() or not path.is_file():
        raise Refused("A firmware package file is missing or is a symbolic link.")
    with path.open("rb") as source:
        data = source.read(size + 1)
    if len(data) != size:
        raise Refused("Firmware package length mismatch.")
    return data


def read_package(root, target):
    manifest_path = root / "firmware.json"
    if not manifest_path.is_file() or manifest_path.is_symlink() or manifest_path.stat().st_size > 8192:
        raise Refused("Extract the firmware archive with its target manifest.")
    manifest = json.loads(file_bytes(manifest_path, manifest_path.stat().st_size))
    if manifest.get("schema") != 1 or manifest.get("target") != target or manifest.get("board") != "supermini-4m":
        raise Refused("The selected board and this firmware package disagree.")
    if manifest.get("physical_flash_bytes") != FLASH_BYTES or manifest.get("image_flash_bytes") != TARGETS[target][1]:
        raise Refused("The package has an incompatible flash geometry.")
    entries = manifest.get("files")
    if not isinstance(entries, list) or len(entries) != len(FILES):
        raise Refused("The firmware manifest has an unexpected flash layout.")
    images = {}
    caps = {0: PARTITION_OFFSET, PARTITION_OFFSET: 0x1000, APP_OFFSET: APP_LIMIT}
    for entry in entries:
        offset, name, size = entry["offset"], entry["path"], entry["size"]
        if offset not in FILES or offset in images or name != FILES[offset] or not 0 < size <= caps[offset]:
            raise Refused("The firmware manifest contains an unexpected address, size or filename.")
        image = file_bytes(root / name, size)
        if hashlib.sha256(image).hexdigest() != entry["sha256"]:
            raise Refused("A firmware image failed its SHA-256 check.")
        images[offset] = image
    boot = images[0]
    if len(boot) < 24 or boot[0] != 0xE9 or struct.unpack_from("<H", boot, 12)[0] != TARGETS[target][0]:
        raise Refused("The bootloader chip does not match the selected board.")
    if boot[2] != 2 or boot[3] >> 4 != {2 * 1024**2: 1, 4 * 1024**2: 2}[TARGETS[target][1]]:
        raise Refused("Unexpected bootloader SPI mode or configured flash size.")
    version = manifest["version"]
    check_partitions(images[PARTITION_OFFSET])
    check_app(images[APP_OFFSET], target, version)
    return version, images


def selected_port(inventory, port):
    def key(name):
        return name.upper() if os.name == "nt" else os.path.realpath(name)
    candidates = [item for item in inventory if (item.vid, item.pid) == USB
                  and (sys.platform != "darwin" or item.device.startswith("/dev/cu."))]
    if len(candidates) != 1:
        raise Refused("Connect exactly one native Espressif USB Serial/JTAG board. Refresh the ports.")
    only = candidates[0]
    if key(only.device) != key(port):
        raise Refused("The selected port no longer matches the attached board. Refresh and select it again.")
    return only.device, only.serial_number, only.location


def chip(esp):
    target = next((name for name, (identifier, _) in TARGETS.items() if esp.IMAGE_CHIP_ID == identifier), None)
    if target is None or esp.IS_STUB or esp.secure_download_mode or not esp.uses_usb_jtag_serial():
        raise Refused("Expected an ESP32-S3 or ESP32-C3 ROM on native USB Serial/JTAG. Reset into BOOT mode.")
    if esp.get_flash_encryption_enabled() or esp.get_secure_boot_enabled():
        raise Refused("A flash protection is active. PresSense will not write to this board.")
    esp.flash_spi_attach(0)
    jedec = esp.flash_id()
    if jedec in {0, 0xFFFFFF}:
        raise Refused("The ROM could not identify the SPI flash.")
    if target == "esp32s3" and esp.flash_type() != 0:
        raise Refused("Octal flash is outside this PresSense package.")
    # Standard and alternate JEDEC 4 MiB density encodings supported by esptool.
    if (jedec >> 16) & 0xFF not in (0x16, 0x36):
        raise Refused("This release requires 4 MiB of physical SPI flash.")
    esp.flash_set_parameters(FLASH_BYTES)
    return target


def update_policy(esp, target, offered, initial, full_install):
    header = esp.read_flash(APP_OFFSET, 256)
    if len(header) != 256:
        raise Refused("Could not read the current factory firmware.")
    if header == b"\xff" * 256:
        if initial and full_install:
            return
        raise Refused("Factory app region is blank. Use the full package's explicit initial-install flow.")
    got_chip, project, installed = image_identity(header)
    if got_chip != TARGETS[target][0]:
        raise Refused("The installed image chip disagrees with the connected ROM.")
    if project != PROJECT:
        if initial and full_install:
            return
        raise Refused("Different firmware is installed. Initial installation requires explicit replacement.")
    if version_key(offered) <= version_key(installed):
        raise Refused("The installed PresSense firmware is the same version or newer.")
    check_partitions(esp.read_flash(PARTITION_OFFSET, 0xC00))


def maintenance(esptool, opened, port_check, operation, target=None, version=None, images=None, initial=False):
    # The official tool uses this same open serial handle for identification, reads and writes.
    esp = esptool.detect_chip(opened, connect_mode="no_reset", connect_attempts=2)
    detected = chip(esp)
    if operation == "probe":
        return {"target": detected, "flash_mib": 4}
    if target != detected:
        raise Refused(f"ROM identified {detected.upper()}. The selected {target.upper()} image was refused.")
    update_policy(esp, target, version, initial, len(images) == len(FILES))
    port_check()
    # Preserve the image's verified mode, size and frequency. Do not force writes or erase all.
    with tempfile.TemporaryDirectory(prefix="pressense-images-") as temporary:
        args = ["--chip", target, "--before", "no_reset", "--after", "no_reset_stub",
                "write_flash", "--flash_mode", "keep", "--flash_freq", "keep", "--flash_size", "keep"]
        for offset, image in sorted(images.items()):
            path = Path(temporary) / f"image-{offset:x}.bin"
            path.write_bytes(image)
            args += [hex(offset), str(path)]
        stub = esp.run_stub()
        esptool.main(args, esp=stub)
        readback = stub.read_flash(APP_OFFSET, 256)
        if image_identity(readback) != (TARGETS[target][0], PROJECT, version):
            raise Refused("The write returned, but the app descriptor failed readback. Keep the board in BOOT mode and check the package.")
    return {"target": detected, "version": version, "flash_mib": 4}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("operation", choices=("probe", "install", "update"))
    parser.add_argument("--port", required=True)
    parser.add_argument("--target", choices=TARGETS)
    parser.add_argument("--package", type=Path)
    parser.add_argument("--image", type=Path)
    parser.add_argument("--version")
    parser.add_argument("--sha256")
    parser.add_argument("--initial-install", action="store_true")
    parser.add_argument("--confirm-write", action="store_true")
    args = parser.parse_args()
    try:
        version, images = None, None
        if args.operation != "probe":
            if not args.confirm_write or not args.target:
                raise Refused("Confirm the selected target and explicit firmware write.")
            if args.operation == "install" and args.package:
                version, images = read_package(args.package, args.target)
            elif args.operation == "update" and args.image and args.version and args.sha256:
                version = args.version
                image = file_bytes(args.image, min(args.image.stat().st_size, APP_LIMIT))
                if hashlib.sha256(image).hexdigest() != args.sha256:
                    raise Refused("The staged signed app image failed its SHA-256 check.")
                check_app(image, args.target, version)
                images = {APP_OFFSET: image}
            else:
                raise Refused("Select a verified package or signed app image for this operation.")
        import esptool
        import serial
        from serial.tools import list_ports
        if not re.fullmatch(r"4\.\d+\.\d+", esptool.__version__) or tuple(map(int, esptool.__version__.split("."))) < (4, 9, 0):
            raise Refused("Use an ESP-IDF 5.4 environment with Espressif esptool 4.9 or newer in the 4.x series.")
        identity = selected_port(list_ports.comports(), args.port)
        def still_selected():
            if selected_port(list_ports.comports(), args.port) != identity:
                raise Refused("The selected port changed during setup. Re-identify it before trying again.")
        # The tool's diagnostic output can include MAC and USB paths. Emit only our redacted result.
        with contextlib.redirect_stdout(io.StringIO()):
            with serial.Serial(identity[0], 115200, timeout=1, exclusive=True if os.name != "nt" else None) as opened:
                still_selected()
                result = maintenance(esptool, opened, still_selected, args.operation, args.target,
                                     version, images, args.initial_install)
        print(json.dumps(result))
        return 0
    except ImportError:
        error = "The selected Python environment needs Espressif esptool and its serial dependencies. Activate ESP-IDF 5.4 first."
    except Refused as problem:
        error = str(problem)
    except (OSError, RuntimeError, ValueError, KeyError, TypeError) as problem:
        error = ("Firmware operation could not complete (" + type(problem).__name__ +
                 "). Check the data cable, standard serial permissions, busy ports and BOOT/RESET mode.")
    print(json.dumps({"error": error}))
    return 1


if __name__ == "__main__":
    sys.exit(main())
