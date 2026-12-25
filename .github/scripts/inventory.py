"""Collect exactly one file from each release artifact, before publication."""
import argparse
import shutil
from pathlib import Path

FIRMWARE = {
    f"PresSense-firmware-{target}": f"PresSense-{target}-super-mini.zip"
    for target in ("esp32s3", "esp32c3")
}
DESKTOP = {
    "PresSense-Windows-X64": "PresSense-windows-x64.zip",
    "PresSense-Linux-X64": "PresSense-linux-x64.tar.gz",
    "PresSense-macOS-ARM64": "PresSense-macos-arm64.tar.gz",
}


def collect(source, dest, firmware_only):
    expected = FIRMWARE if firmware_only else {**FIRMWARE, **DESKTOP}
    if {p.name for p in source.iterdir()} != set(expected):
        raise ValueError("Missing or unexpected artifact directory")
    for folder, name in expected.items():
        directory = source / folder
        file = directory / name
        if (directory.is_symlink() or list(directory.iterdir()) != [file]
                or file.is_symlink() or not file.is_file() or not file.stat().st_size):
            raise ValueError(f"Invalid artifact inventory for {folder}")
    dest.mkdir()
    for folder, name in expected.items():
        shutil.copyfile(source / folder / name, dest / name)


if __name__ == "__main__":
    cli = argparse.ArgumentParser()
    cli.add_argument("source", type=Path)
    cli.add_argument("dest", type=Path)
    cli.add_argument("--firmware-only", action="store_true")
    args = cli.parse_args()
    collect(args.source, args.dest, args.firmware_only)
