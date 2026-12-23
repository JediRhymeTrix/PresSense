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
import time
import secrets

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


class Diagnostic:
    def __init__(self):
        self.started = time.monotonic()
        self.phase = "package"
        self.write_state = "not_started"
        self.steps = []

    def mark(self, phase):
        self.phase = phase
        self.steps.append({"phase": phase, "ms": round((time.monotonic() - self.started) * 1000)})

    def record(self, reason=None):
        return {"phase": self.phase, "reason": reason, "write_state": self.write_state, "steps": self.steps}


def failure(problem, phase):
    # Derive a fixed code and message. Never copy raw vendor exceptions, which
    # can contain paths, COM names, MAC addresses and arbitrary serial bytes.
    if isinstance(problem, Refused):
        return "guard_refused", str(problem)
    if isinstance(problem, ImportError):
        return "runtime_missing", "The managed tool is missing a dependency. Reset setup tools and prepare them again."
    message = str(problem).casefold()
    errno = getattr(problem, "errno", None)
    if type(problem).__name__ == "SerialTimeoutException":
        if phase == "heartbeat":
            return "heartbeat_timeout", "The bridge did not accept the health request. Check that it has verified firmware and has booted normally before checking the radar."
        return "serial_timeout", "The selected board did not accept a serial write. Check its USB connection and BOOT state."
    if phase == "open_port" and (errno in (1, 5, 13, 16) or "access is denied" in message or "permission denied" in message):
        return "port_busy_or_denied", "Close other serial tools and check USB accessory permissions."
    if phase in ("usb_select", "open_port", "usb_recheck") and (
        errno in (2, 6, 19) or "cannot find the file" in message or "could not open port" in message
    ):
        return "port_unavailable", "Refresh the USB list and identify the selected board again."
    if "wrong boot mode" in message:
        return "wrong_boot_mode", "Hold BOOT, tap RESET, then identify the selected board again."
    if "no serial data received" in message or "no sync reply" in message or "failed to connect" in message:
        return "rom_unreachable", "The ROM did not respond. Use BOOT and RESET, then identify the board again."
    if "failed to start stub" in message or "overlap" in message and "stub" in message:
        return "ram_loader_failed", "The ROM could not start the RAM loader. Re-enter BOOT mode and identify the board again."
    if "requires chip revision" in message:
        return "chip_revision_unsupported", "The verified package requires a different chip revision."
    if "md5" in message or "does not match" in message and phase == "flash_verify":
        return "flash_verify_failed", "The flash checksum did not match the staged image. Inspect the board again before another write."
    if "secure download" in message or "secure boot" in message or "flash encryption" in message:
        return "flash_protected", "Espressif reported a flash protection. Keep the board unchanged."
    if "packet" in message or "stopiteration" == type(problem).__name__.casefold():
        return "serial_protocol_error", "Serial communication was interrupted. Check the direct USB data connection and identify the board again."
    return "tool_error", "Espressif did not complete this stage. Identify the same board again before further maintenance."


def open_serial(serial, port, platform=None):
    # Passing a pre-opened port to detect_chip bypasses esptool's Windows
    # preparation. Set both active-low outputs inactive before opening, as
    # ESPLoader does for a port name.
    windows = (sys.platform if platform is None else platform) == "win32"
    opened = serial.Serial(port=None, baudrate=115200, timeout=1,
                           exclusive=None if windows else True)
    if windows:
        opened.rts = False
        opened.dtr = False
    opened.port = port
    opened.open()
    return opened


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
    matches = [item for item in candidates if key(item.device) == key(port)]
    if len(matches) != 1:
        raise Refused("The selected native USB data port no longer matches. Refresh and select the board again.")
    only = matches[0]
    if len(candidates) > 1 and not (only.serial_number or only.location):
        raise Refused("The selected USB interface cannot be distinguished. Disconnect the other boards and refresh.")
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


def installed_state(esp, target):
    header = esp.read_flash(APP_OFFSET, 256)
    if len(header) != 256:
        raise Refused("Could not read the current factory firmware.")
    if header == b"\xff" * 256:
        table = esp.read_flash(PARTITION_OFFSET, 0xC00)
        if len(table) != 0xC00:
            raise Refused("Could not read the existing partition map.")
        if table != b"\xff" * len(table):
            check_partitions(table)
        return "blank", None
    got_chip, project, installed = image_identity(header)
    if got_chip != TARGETS[target][0]:
        raise Refused("The installed image chip disagrees with the connected ROM.")
    if project != PROJECT:
        return "foreign", None
    version_key(installed)
    check_partitions(esp.read_flash(PARTITION_OFFSET, 0xC00))
    return "pressense", installed


def update_policy(esp, target, offered, initial, full_install, expected=None, recovery=False):
    state, installed = installed_state(esp, target)
    if expected is not None and [state, installed] != expected:
        raise Refused("The installed firmware changed after inspection. Identify the board again.")
    if recovery:
        if initial or not full_install or expected != ["pressense", offered] or state != "pressense" or installed != offered:
            raise Refused("Recovery requires the identified PresSense version and exactly matching bundled firmware.")
        return state
    if state == "blank":
        if initial and full_install:
            return state
        raise Refused("Factory app region is blank. Use the full package's explicit initial-install flow.")
    if state == "foreign":
        if initial and full_install:
            return state
        raise Refused("Different firmware is installed. Initial installation requires explicit replacement.")
    if version_key(offered) <= version_key(installed):
        raise Refused("The installed PresSense firmware is the same version or newer.")
    return state


def device_key(esp, salt):
    mac = bytes(esp.read_mac())
    if len(mac) != 6 or not any(mac) or mac == b"\xff" * 6:
        raise Refused("The connected ROM did not provide a device identity.")
    return salt + "." + hashlib.sha256(bytes.fromhex(salt) + mac).hexdigest()


def usb_key(identity, salt):
    return hashlib.sha256(bytes.fromhex(salt) + json.dumps(identity, ensure_ascii=True).encode()).hexdigest()


def invoke_write(esptool, esp, opened, port_check, args, diagnostic):
    # esptool 4.9.0 main(esp=...) expects the connected ROM and loads the stub
    # itself, even if passed an existing stub. Capture its single RAM loader
    # without replacing the vendor flash, compatibility, or verify logic.
    rom_run_stub = esp.run_stub
    stub = None

    def load_once():
        nonlocal stub
        diagnostic.mark("ram_loader")
        if stub is not None:
            raise Refused("The flasher attempted to start another RAM loader.")
        stub = rom_run_stub()
        if not stub.IS_STUB or stub._port is not opened:
            raise Refused("The RAM loader did not retain the checked serial handle.")
        stub.WRITE_FLASH_ATTEMPTS = 1

        def track_write(method):
            def begin(size, *arguments, **keywords):
                if size:
                    if diagnostic.write_state == "not_started":
                        diagnostic.mark("usb_recheck")
                        port_check()
                    diagnostic.write_state = "may_have_started"
                    diagnostic.mark("flash_write")
                return method(size, *arguments, **keywords)
            return begin

        flash_md5sum = stub.flash_md5sum

        def verify(*arguments, **keywords):
            diagnostic.mark("flash_verify")
            return flash_md5sum(*arguments, **keywords)

        stub.flash_begin = track_write(stub.flash_begin)
        stub.flash_defl_begin = track_write(stub.flash_defl_begin)
        stub.flash_md5sum = verify
        diagnostic.mark("usb_recheck")
        port_check()
        diagnostic.mark("flash_preflight")
        return stub

    if getattr(esp, "stub_is_disabled", False):
        raise Refused("Espressif disabled the RAM loader for this chip configuration.")
    diagnostic.mark("flash_preflight")
    esp.run_stub = load_once
    try:
        esptool.main(args, esp=esp)
    finally:
        del esp.run_stub
    if stub is None or diagnostic.write_state != "may_have_started":
        raise Refused("Expected flash operations were not reported. Inspect the board again before retrying.")
    return stub


def maintenance(esptool, opened, port_check, operation, target=None, version=None, images=None,
                initial=False, auto=False, expected_device=None, expected_state=None, reset=False,
                diagnostic=None):
    diagnostic = diagnostic if diagnostic is not None else Diagnostic()
    # Each write is authorized again against this same open serial handle.
    diagnostic.mark("rom_auto" if auto else "rom_manual")
    esp = esptool.detect_chip(opened, connect_mode="default_reset" if auto else "no_reset",
                             connect_attempts=2)
    diagnostic.mark("chip_flash")
    detected = chip(esp)
    if operation == "probe":
        return {"target": detected, "flash_mib": 4}
    if operation == "inspect":
        diagnostic.mark("factory_read")
        state, installed = installed_state(esp, detected)
        port_check()
        return {"target": detected, "flash_mib": 4, "version": installed,
                "state": state, "device": device_key(esp, secrets.token_hex(16))}
    if target != detected:
        raise Refused(f"ROM identified {detected.upper()}. The selected {target.upper()} image was refused.")
    diagnostic.mark("physical_identity")
    if expected_device is not None and device_key(esp, expected_device.split(".")[0]) != expected_device:
        raise Refused("A different physical chip answered after inspection. No flash was written.")
    diagnostic.mark("factory_read")
    recovery = operation == "recover"
    if recovery and not expected_device:
        raise Refused("Identify the physical chip before requesting recovery.")
    full_install = len(images) == len(FILES)
    if recovery:
        full_install = set(images) == {0, PARTITION_OFFSET, APP_OFFSET}
    state = update_policy(esp, target, version, initial, full_install, expected_state, recovery)
    # Existing PresSense installs use an app-only write even if the bundle contains all images.
    if operation in ("provision", "recover") and state == "pressense":
        images = {APP_OFFSET: images[APP_OFFSET]}
    diagnostic.mark("usb_recheck")
    port_check()
    # Preserve the image's verified mode, size and frequency. Do not force writes or erase all.
    with tempfile.TemporaryDirectory(prefix="pressense-images-") as temporary:
        args = ["--chip", target, "--port", opened.port, "--before", "no_reset", "--after", "no_reset_stub",
                "write_flash", "--flash_mode", "keep", "--flash_freq", "keep", "--flash_size", "keep"]
        for offset, image in sorted(images.items()):
            path = Path(temporary) / f"image-{offset:x}.bin"
            path.write_bytes(image)
            args += [hex(offset), str(path)]
        stub = invoke_write(esptool, esp, opened, port_check, args, diagnostic)
        diagnostic.mark("app_readback")
        readback = stub.read_flash(APP_OFFSET, 256)
        if image_identity(readback) != (TARGETS[target][0], PROJECT, version):
            raise Refused("The write returned, but the app descriptor failed readback. Keep the board in BOOT mode and check the package.")
        if recovery and stub.read_flash(APP_OFFSET, len(images[APP_OFFSET])) != images[APP_OFFSET]:
            raise Refused("The recovery app bytes failed readback. Identify the board before retrying.")
        diagnostic.write_state = "verified"
        if reset:
            diagnostic.mark("restart")
            # A confirmed write stays successful if this board needs a manual RESET.
            try:
                # esptool 4.9's S3 override handles boot flags and USB mode itself.
                if detected == "esp32s3":
                    stub.hard_reset()
                else:
                    stub.hard_reset(uses_usb=True)
            except (OSError, RuntimeError, ValueError, TypeError, AttributeError):
                diagnostic.mark("restart_manual")
    return {"target": detected, "version": version, "flash_mib": 4}


def radar_frames(buffer):
    count = 0
    for start in range(max(0, len(buffer) - 42)):
        if buffer[start:start + 4] != b"\xf4\xf3\xf2\xf1":
            continue
        length = int.from_bytes(buffer[start + 4:start + 6], "little")
        if length not in (33, 35) or len(buffer) < start + length + 10:
            continue
        body = buffer[start + 6:start + 6 + length]
        if (body[:2] == b"\x01\xaa" and body[2] <= 3 and max(body[11:13]) < 9
                and max(body[13:31]) <= 100 and body[-2:] == b"\x55\x00"
                and buffer[start + 6 + length:start + 10 + length] == b"\xf8\xf7\xf6\xf5"):
            count += 1
    return count


def health_stream(opened, read_window=6.0):
    nonce = secrets.token_hex(4)
    pattern = re.compile(rb"PSH1 " + nonce.encode() + rb" (esp32s3|esp32c3) ([0-9A-Za-z.+-]{1,31}) (ready|waiting)\n")
    deadline = time.monotonic() + read_window
    next_query = 0.0
    tail = b""
    heartbeat = None
    count = 0
    while time.monotonic() < deadline:
        now = time.monotonic()
        if now >= next_query:
            opened.write(f"PSH? {nonce}\n".encode())
            next_query = now + 0.75
        chunk = opened.read(256)
        if chunk:
            data = tail + chunk
            words = pattern.search(data)
            if words:
                heartbeat = [value.decode("ascii") for value in words.groups()]
            # Count only complete frames ending in this chunk. Keep enough context for
            # both the longest report and a fragmented heartbeat.
            end = len(tail)
            count += radar_frames(data) - radar_frames(data[:end])
            tail = data[-128:]
        if heartbeat and count >= 2:
            break
    if heartbeat:
        target, version, radar_mode = heartbeat
        return {"target": target, "version": version, "bridge": True,
                "radar_mode": radar_mode, "reports": min(count, 999)}
    return {"bridge": False, "reports": min(count, 999)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("operation", choices=("probe", "inspect", "install", "provision", "update", "recover", "health", "runtime-check"))
    parser.add_argument("--port")
    parser.add_argument("--target", choices=TARGETS)
    parser.add_argument("--package", type=Path)
    parser.add_argument("--image", type=Path)
    parser.add_argument("--version")
    parser.add_argument("--sha256")
    parser.add_argument("--initial-install", action="store_true")
    parser.add_argument("--confirm-write", action="store_true")
    parser.add_argument("--auto-boot", action="store_true")
    parser.add_argument("--resume-bridge", action="store_true")
    parser.add_argument("--expected-device")
    parser.add_argument("--expected-usb")
    parser.add_argument("--expected-state", choices=("blank", "foreign", "pressense"))
    parser.add_argument("--expected-version")
    args = parser.parse_args()
    diagnostic = Diagnostic()
    diagnostic.mark("package")
    try:
        version, images = None, None
        write = args.operation in ("install", "update", "provision", "recover")
        if write:
            if not args.confirm_write or not args.target:
                raise Refused("Confirm the selected target and explicit firmware write.")
            if args.operation in ("install", "provision", "recover") and args.package:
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
        # Only writes depend on the pinned callback contract. Retain the
        # supported ESP-IDF 4.x read-only probe used by the build and bench.
        if write and esptool.__version__ != "4.9.0":
            raise Refused("Use the app-managed Espressif esptool 4.9.0 runtime for writes.")
        if not re.fullmatch(r"4\.\d+\.\d+", esptool.__version__) or tuple(map(int, esptool.__version__.split("."))) < (4, 9, 0):
            raise Refused("The read-only check requires Espressif esptool 4.9 or newer in the 4.x series.")
        if args.operation == "runtime-check":
            if (sys.version_info[:3] != (3, 12, 16) or esptool.__version__ != "4.9.0"
                    or serial.VERSION != "3.5"):
                raise Refused("The app-managed flasher does not match its pinned versions.")
            print(json.dumps({"runtime": "ready", "esptool": esptool.__version__}))
            return 0
        if not args.port or args.port.startswith("-"):
            raise Refused("Select the native USB data port in Setup.")
        expected_state = None
        if args.operation in ("provision", "recover") or (args.operation == "update" and args.expected_device):
            if not args.expected_device or not re.fullmatch(r"[a-f0-9]{32}\.[a-f0-9]{64}", args.expected_device):
                raise Refused("Identify the chip in Setup before confirming a firmware write.")
            if not args.expected_usb or not re.fullmatch(r"[a-f0-9]{64}", args.expected_usb):
                raise Refused("Identify the selected USB interface in Setup before confirming a firmware write.")
            if not args.expected_state or ((args.expected_state == "pressense") != bool(args.expected_version)):
                raise Refused("Inspect the installed firmware in Setup before confirming a firmware write.")
            expected_state = [args.expected_state, args.expected_version]
            if args.operation == "recover" and (args.initial_install or expected_state != ["pressense", version]):
                raise Refused("Recovery requires the same installed PresSense version as the verified bundle.")
        diagnostic.mark("usb_select")
        identity = selected_port(list_ports.comports(), args.port)
        if expected_state is not None and usb_key(identity, args.expected_device.split(".")[0]) != args.expected_usb:
            raise Refused("The USB interface changed after inspection. Refresh the list and identify the board again.")

        def still_selected():
            if selected_port(list_ports.comports(), args.port) != identity:
                raise Refused("The selected port changed during setup. Re-identify it before trying again.")
        # The tool's diagnostic output can include MAC and USB paths. Emit only our redacted result.
        diagnostic.mark("open_port")
        with contextlib.redirect_stdout(io.StringIO()):
            with contextlib.closing(open_serial(serial, identity[0])) as opened:
                diagnostic.mark("usb_recheck")
                still_selected()
                if args.operation == "health":
                    diagnostic.mark("heartbeat")
                    opened.timeout = 0.2
                    opened.write_timeout = 0.5
                    opened.reset_input_buffer()
                    result = health_stream(opened)
                    still_selected()
                else:
                    result = maintenance(esptool, opened, still_selected, args.operation, args.target,
                                         version, images, args.initial_install, args.auto_boot,
                                         args.expected_device, expected_state, args.resume_bridge, diagnostic)
                    if args.operation == "inspect":
                        result["usb"] = usb_key(identity, result["device"].split(".")[0])
        result["diagnostic"] = diagnostic.record()
        print(json.dumps(result))
        return 0
    except (ImportError, OSError, RuntimeError, ValueError, KeyError, TypeError, AttributeError, StopIteration) as problem:
        reason, error = failure(problem, diagnostic.phase)
    print(json.dumps({"error": error, "diagnostic": diagnostic.record(reason)}))
    return 1


if __name__ == "__main__":
    sys.exit(main())
