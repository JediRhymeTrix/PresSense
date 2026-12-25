"""Package exactly the target-matched default bridge images and generated flash plan."""
import argparse
import hashlib
import json
import shlex
import sys
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools" / "firmware"))
sys.path.insert(0, str(ROOT / "tools"))
from guides import guides
from pressense_flash import FILES, FLASH_BYTES, TARGETS, image_identity, read_package


def main(build: Path, archive: Path, target: str) -> None:
    manifest = json.loads((build / "flasher_args.json").read_text(encoding="utf-8"))
    actual = {int(offset, 0): name for offset, name in manifest["flash_files"].items()}
    if manifest["extra_esptool_args"]["chip"] != target or actual != FILES:
        raise ValueError(f"Generated addresses or images do not match the {target} factory layout")
    args = shlex.split((build / "flash_project_args").read_text(encoding="utf-8"))
    if len(args) < 6 or dict(zip((int(v, 0) for v in args[-6::2]), args[-5::2])) != FILES:
        raise ValueError("Generated flash arguments do not contain the same offsets and images")
    _, _, version = image_identity((build / FILES[0x10000]).read_bytes())
    desktop = (ROOT / "desktop" / "Cargo.toml").read_text(encoding="utf-8")
    if f'version = "{version}"' not in desktop.split("[dependencies]", 1)[0]:
        raise ValueError("Firmware and desktop prerelease versions do not match")
    entries = []
    for offset, name in sorted(FILES.items()):
        path = build / name
        entries.append({"offset": offset, "path": name, "size": path.stat().st_size,
                        "sha256": hashlib.sha256(path.read_bytes()).hexdigest()})
    metadata = {"schema": 1, "target": target, "board": "supermini-4m", "version": version,
                "physical_flash_bytes": FLASH_BYTES, "image_flash_bytes": TARGETS[target][1],
                "files": entries}
    (build / "firmware.json").write_text(json.dumps(metadata, indent=2) + "\n", encoding="utf-8")
    read_package(build, target)
    entries = {name: build / name for name in [*FILES.values(), "firmware.json",
                                                    "flasher_args.json", "flash_project_args"]}
    pages = guides()
    entries["pressense_flash.py"] = ROOT / "tools" / "firmware" / "pressense_flash.py"
    with ZipFile(archive, "x", ZIP_DEFLATED) as output:
        for name, text in pages.items():
            output.writestr(name, text.encode())
        for name, path in entries.items():
            if not path.stat().st_size:
                raise ValueError(f"Empty archive member: {name}")
            output.write(path, name)
    with ZipFile(archive) as output:
        if (sorted(output.namelist()) != sorted([*entries, *pages]) or output.testzip() is not None
                or any(output.read(k) != v.encode() for k, v in pages.items())):
            raise ValueError("The firmware archive is incomplete or corrupt")


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("build", type=Path)
    cli.add_argument("archive", type=Path)
    cli.add_argument("--target", required=True, choices=TARGETS)
    options = cli.parse_args()
    main(options.build, options.archive, options.target)
