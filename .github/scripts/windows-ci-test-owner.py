"""Pin the tested Windows Rust owner for the packaged control smoke."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import sys

FEATURE = "developer-webhooks-transport"
FILENAME = re.compile(r"pressense_desktop-[0-9a-f]+\.exe")
PATH_ENV = "PRESSENSE_CI_TEST_OWNER"
HASH_ENV = "PRESSENSE_CI_TEST_OWNER_SHA256"


def artifact_path(desktop, value):
    path = Path(value)
    deps = desktop / "target/debug/deps"
    if (not path.is_absolute() or path.parent != deps or not FILENAME.fullmatch(path.name)
            or path.resolve(strict=True) != path or not path.is_file()
            or "\r" in str(path) or "\n" in str(path)):
        raise ValueError("expected an exact Windows test executable in desktop/target/debug/deps")
    return path


def select_owner(desktop, messages):
    matches = []
    for line in messages:
        # libtest also writes ordinary test output to this stream.
        if not line.startswith('{"reason":'):
            continue
        item = json.loads(line)
        if item.get("reason") != "compiler-artifact":
            continue
        target = item["target"]
        if (target["name"] != "pressense-desktop" or target["kind"] != ["bin"]
                or item["profile"]["test"] is not True
                or Path(item["manifest_path"]) != desktop / "Cargo.toml"
                or Path(target["src_path"]) != desktop / "src/main.rs"
                or FEATURE not in item["features"]
                or not item["executable"]):
            continue
        matches.append(artifact_path(desktop, item["executable"]))
    if len(matches) != 1:
        raise ValueError("expected exactly one feature-tested Rust desktop owner artifact")
    return matches[0]


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def verify_owner(desktop, environment):
    path = artifact_path(desktop, environment[PATH_ENV])
    digest = environment[HASH_ENV]
    if not re.fullmatch(r"[0-9a-f]{64}", digest) or sha256(path) != digest:
        raise ValueError("feature-tested Rust desktop owner changed before the packaged smoke")
    return path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("record", "verify"))
    parser.add_argument("desktop", type=Path)
    args = parser.parse_args()
    try:
        desktop = args.desktop.resolve(strict=True)
        if args.mode == "record":
            artifact = select_owner(desktop, sys.stdin)
            print(f"{PATH_ENV}={artifact}")
            print(f"{HASH_ENV}={sha256(artifact)}")
        else:
            print(verify_owner(desktop, os.environ))
    except (KeyError, OSError, TypeError, ValueError) as error:
        parser.exit(1, f"Windows CI test owner rejected: {error}\n")


if __name__ == "__main__":
    main()
