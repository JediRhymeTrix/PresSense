"""Stamp or verify a macOS bundle's release identity from the exact checkout."""
import argparse
import os
import plistlib
import re
import subprocess
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def expected_identity():
    with (ROOT / "desktop" / "Cargo.toml").open("rb") as manifest:
        version = tomllib.load(manifest)["package"]["version"]
    match = re.fullmatch(
        r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)"
        r"(?:-(?:alpha|beta|rc)\.[1-9][0-9]*)?", version,
    )
    if not match and version != "0.2.0-alpha.19.1":
        raise ValueError("Desktop version is not a supported release version")
    source = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    if not re.fullmatch(r"[0-9a-f]{40}", source) or os.environ.get("GITHUB_SHA", source) != source:
        raise ValueError("macOS package checkout does not match the expected source commit")
    return {
        "CFBundleShortVersionString": version.partition("-")[0],
        "PresSenseReleaseVersion": version,
        "PresSenseBuildSource": source,
    }


def bundle_identity(plist_path, stamp):
    expected = expected_identity()
    with plist_path.open("rb") as stream:
        info = plistlib.load(stream)
    if stamp:
        info.update(expected)
        with plist_path.open("wb") as stream:
            plistlib.dump(info, stream, sort_keys=False)
    elif any(info.get(key) != value for key, value in expected.items()):
        raise ValueError("Extracted macOS bundle identity does not match the exact checkout")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=("stamp", "verify"))
    parser.add_argument("info_plist", type=Path)
    args = parser.parse_args()
    bundle_identity(args.info_plist, args.command == "stamp")
