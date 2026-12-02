"""Package only the ESP32-C3 default bridge images and generated flash plan."""
import json
import shlex
import sys
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile


def main(build: Path, archive: Path) -> None:
    paths = {"bootloader/bootloader.bin", "partition_table/partition-table.bin", "pressense_bridge.bin"}
    manifest_path = build / "flasher_args.json"
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    flash_files = manifest["flash_files"]
    if manifest["extra_esptool_args"]["chip"] != "esp32c3" or set(flash_files.values()) != paths:
        raise ValueError("Expected the default ESP32-C3 bootloader, partition table and app")

    arguments = ["flash_project_args", "flasher_args.json"]
    flash_args = shlex.split((build / arguments[0]).read_text(encoding="utf-8"))
    for index, token in enumerate(flash_args):
        if token in flash_files and flash_files[token] != flash_args[index + 1]:
            raise ValueError(f"Flash plan and manifest disagree at {token}")
    if not (set(flash_files) | paths) <= set(flash_args):
        raise ValueError("Flash plan is missing an offset or image")

    expected = {name: build / name for name in sorted(paths | set(arguments))}
    expected["FIRMWARE-START-HERE.md"] = Path("docs/FIRMWARE-START-HERE.md")
    with ZipFile(archive, "x", ZIP_DEFLATED) as output:
        for name, file_path in expected.items():
            if not file_path.stat().st_size:
                raise ValueError(f"Empty firmware package member: {file_path}")
            output.write(file_path, name)

    with ZipFile(archive) as output:
        if set(output.namelist()) != set(expected) or output.testzip() is not None:
            raise ValueError("Firmware archive is incomplete or has a corrupt member")


if __name__ == "__main__":
    main(Path(sys.argv[1]), Path(sys.argv[2]))
