"""Validate actual build messages for the managed Windows combined feature profile."""
import argparse
import json
from pathlib import Path
import sys

OPT_INS = ("developer-webhooks-transport", "verified-app-updates", "windows-transient-settings")
PROFILE = ",".join(OPT_INS)
REQUIRED = frozenset(("default", "informational-update-check", *OPT_INS))
BINS = frozenset(("pressense-desktop", "pressensectl"))


def exact(executable, value):
    return isinstance(value, str) and Path(value).is_absolute() and Path(value).resolve() == executable.resolve()


def check(lines, source, output):
    seen = {}
    finished = []
    for line in lines:
        if len(line) > 1024 * 1024:
            raise ValueError("oversized Cargo build message")
        record = json.loads(line)
        reason = record.get("reason")
        if reason == "build-finished":
            finished.append(record.get("success"))
        if reason != "compiler-artifact":
            continue
        target = record.get("target", {})
        name = target.get("name")
        if name not in BINS or target.get("kind") != ["bin"]:
            continue
        if name in seen or not exact(source, record.get("manifest_path")):
            raise ValueError("missing exact combined build provenance")
        features = record.get("features")
        if type(features) is not list or len(features) != len(REQUIRED) or frozenset(features) != REQUIRED:
            raise ValueError("combined managed Windows Cargo feature mismatch")
        target_path = output / f"{name}.exe"
        if not exact(target_path, record.get("executable")) or not target_path.is_file():
            raise ValueError("Cargo recorded a different managed Windows build target")
        seen[name] = target_path
    if set(seen) != BINS or len(finished) != 1 or finished[0] is not True:
        raise ValueError("did not build both exact managed Windows binaries")


def main():
    if sys.argv[1:] == ["--profile"]:
        print(PROFILE)
        return
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", type=Path)
    parser.add_argument("source", type=Path)
    parser.add_argument("release", type=Path)
    args = parser.parse_args()
    try:
        if not 0 < args.log.stat().st_size <= 32 * 1024 * 1024:
            raise ValueError("unexpected Cargo build output")
        with args.log.open("r", encoding="utf-8") as stream:
            check(stream, args.source, args.release)
    except (OSError, ValueError) as err:
        parser.exit(1, f"Managed desktop qualification denied: {err}\n")


if __name__ == "__main__":
    main()
