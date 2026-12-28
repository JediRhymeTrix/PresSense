"""Stage the private desktop's setup resources. Called only by CI."""
from pathlib import Path
import argparse
import hashlib
import io
import json
import os
import platform
import sys
import tarfile
import tomllib
import urllib.request
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools" / "firmware"))
from pressense_flash import FILES, TARGETS, read_package

UV = "0.14.0"
PACKAGES = {
    ("Windows", "AMD64"): ("x86_64-pc-windows-msvc.zip", "4599e5fcab7f4eb1c1524c2ead0a95f825971b5d32015cdc22477193b4b7e27f"),
    ("Linux", "x86_64"): ("x86_64-unknown-linux-gnu.tar.gz", "5ef099434875a9c9178db4c6d058b829f9b0619aaf9258ee38dec848acc216b9"),
    ("Darwin", "arm64"): ("aarch64-apple-darwin.tar.gz", "9f29a3f22aff771cb5695eb5e3f77e359177e6d09ea0278b0aa3928ec6b63fb1"),
}
LICENSES = {
    "LICENSE-MIT": "1cc45f0d9906624c92d834f7890c75f1f6fc6e5216743a8a26cb089dd0ca72b3",
    "LICENSE-APACHE": "c71d239df91726fc519c6eb72d318ec65820627232b2f796219e87dcf35d0ab4",
}


def digest(data):
    return hashlib.sha256(data).hexdigest()


def download(url, expected, limit):
    with urllib.request.urlopen(url, timeout=45) as response:
        data = response.read(limit + 1)
    if len(data) > limit or digest(data) != expected:
        raise ValueError("Pinned upstream setup dependency failed integrity check")
    return data


def stage_firmware(input_dir, output, expected_version):
    files = []
    for target in TARGETS:
        package = output / target
        package.mkdir()
        with ZipFile(input_dir / f"PresSense-{target}-super-mini.zip") as source_zip:
            if len(set(source_zip.namelist())) != len(source_zip.namelist()):
                raise ValueError("Firmware archive has duplicate members")
            for name in [*FILES.values(), "firmware.json"]:
                if source_zip.getinfo(name).file_size > 1024 * 1024:
                    raise ValueError("Unexpected size in firmware archive")
                destination = package / name
                destination.parent.mkdir(parents=True, exist_ok=True)
                destination.write_bytes(source_zip.read(name))
                files.append(f"{target}/{name}")
        current, _ = read_package(package, target)
        if current != expected_version:
            raise ValueError(f"{target} firmware {current} does not match desktop release {expected_version}")
    return files


def stage(input_dir, output):
    with (ROOT / "desktop" / "Cargo.toml").open("rb") as manifest:
        version = tomllib.load(manifest)["package"]["version"]
    output.mkdir(parents=True, exist_ok=False)
    # Fail before downloading tools or emitting a usable index on release drift.
    files = stage_firmware(input_dir, output, version)
    suffix, expected = PACKAGES[(platform.system(), platform.machine())]
    source = f"https://github.com/astral-sh/uv/releases/download/{UV}/uv-{suffix}"
    archive = io.BytesIO(download(source, expected, 32 * 1024 * 1024))
    uv = "uv.exe" if os.name == "nt" else "uv"
    if os.name == "nt":
        with ZipFile(archive) as zipped:
            (entry,) = [i for i in zipped.infolist() if Path(i.filename).name == uv]
            if entry.file_size > 80 * 1024 * 1024:
                raise ValueError("Unexpected uv executable size")
            (output / uv).write_bytes(zipped.read(entry))
    else:
        with tarfile.open(fileobj=archive, mode="r:gz") as zipped:
            (entry,) = [i for i in zipped.getmembers() if i.isfile() and Path(i.name).name == uv]
            if entry.size > 80 * 1024 * 1024:
                raise ValueError("Unexpected uv executable size")
            (output / uv).write_bytes(zipped.extractfile(entry).read())
        (output / uv).chmod(0o755)
    for name, checksum in LICENSES.items():
        url = f"https://raw.githubusercontent.com/astral-sh/uv/{UV}/{name}"
        (output / ("uv-" + name)).write_bytes(download(url, checksum, 32 * 1024))
    files.extend([uv, *("uv-" + name for name in LICENSES)])
    index = json.dumps({"version": version, "files": {
        name: digest((output / name).read_bytes()) for name in files}}, sort_keys=True).encode()
    (output / "files.json").write_bytes(index)
    print(digest(index))


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("input", type=Path)
    cli.add_argument("output", type=Path)
    args = cli.parse_args()
    stage(args.input, args.output)
