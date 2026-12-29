"""Freeze exact native build outputs for managed Windows provenance, never enrollment."""
import argparse
import json
import os
from pathlib import Path
import re
import stat
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools" / "managed-update"))
import package_windows as core
import package_windows_first_enrollment as enrollment
import launcher_custody as custody

ALPHA = re.compile(r"v(0|[1-9][0-9]{0,8})\.(0|[1-9][0-9]{0,8})\.(0|[1-9][0-9]{0,8})-alpha\.[1-9][0-9]{0,8}")


def canonical(value):
    return (json.dumps(value, sort_keys=True, separators=(",", ":")) + "\n").encode("ascii")


def capture(directory, output, roles):
    lock = core.windows_stage if os.name == "nt" else core.posix_stage
    with lock(directory) as (names, opened):
        core.require(sorted(names()) == sorted(roles), "exact build role directory required")
        inventory = []
        for name, role in sorted(roles.items()):
            image = opened(name)
            info = os.fstat(image.fileno())
            core.require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1
                         and 0 < info.st_size <= core.MAX_ENTRY, "build output is not an unaliased regular image")
            core.validate_pe(image)
            with (output / name).open("xb") as dst:
                size, digest, _ = core.sample(image, info.st_size, dst)
                core.require(size == info.st_size, "build image length changed while pinned")
            inventory.append(dict(name=name, role=role, size=size, sha256=digest))
        core.require(sorted(names()) == sorted(roles), "build inventory changed while pinned")
    return inventory


def freeze(stage, companions, output, tag, commit, custody_path, run_id, custody_sha256):
    core.require(ALPHA.fullmatch(tag) and re.fullmatch(r"[0-9a-f]{40}", commit)
                 and commit != "0" * 40, "explicit exact Alpha commit and tag required")
    stage, companions, output, custody_path = map(Path, (stage, companions, output, custody_path))
    core.require(all(p.is_absolute() and ".." not in p.parts for p in (stage, companions, output, custody_path)),
                 "absolute disjoint build paths required")
    a, b, o = stage.resolve(strict=True), companions.resolve(strict=True), output.resolve()
    core.require(not output.exists() and not output.is_symlink() and output.parent.is_dir()
                 and not a.is_relative_to(b) and not b.is_relative_to(a)
                 and not o.is_relative_to(a) and not o.is_relative_to(b), "unaltered disjoint role stages required")
    flags = getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_BINARY", 0)
    stat_before = custody_path.lstat()
    core.require(custody_path.name == custody.NAME and stat.S_ISREG(stat_before.st_mode)
                 and not (getattr(stat_before, "st_file_attributes", 0) & 0x400)
                 and stat_before.st_nlink == 1, "expected a separate plain launcher custody record")
    with os.fdopen(os.open(custody_path, os.O_RDONLY | flags), "rb") as stream:
        core.require(os.path.samestat(stat_before, os.fstat(stream.fileno())), "launcher custody record changed")
        raw_custody = stream.read(custody.MAX + 1)
    core.require(core.HASH.fullmatch(custody_sha256) and core.digest(raw_custody) == custody_sha256,
                 "custody record differs from held witness output")
    qualified = custody.parse(raw_custody, commit, run_id)
    with tempfile.TemporaryDirectory(prefix=".frozen-win-", dir=output.parent) as scratch:
        target = Path(scratch) / "transport"
        inner, outer = target / "core", target / "companions"
        inner.mkdir(parents=True)
        outer.mkdir()
        roles = capture(stage, inner, core.FILES)
        launcher = next(row for row in roles if row["name"] == "pressense-launcher.exe")
        custody.require_image(qualified, (launcher["size"], launcher["sha256"]))
        tools = capture(companions, outer, enrollment.TOOLS)
        identity = dict(schema=1, target=core.TARGET, tag=tag, commit=commit)
        core_raw = canonical(dict(identity, format=core.FORMAT, flavor=core.FLAVOR, entries=roles))
        core_pin = core.digest(core_raw)
        tools_raw = canonical(dict(identity, format=enrollment.FORMAT, tool_protocol=1,
                                   core_manifest_sha256=core_pin, entries=tools))
        tools_pin = core.digest(tools_raw)
        plan, validated = core.inventory(core_raw, core_pin)
        enrollment.parse_tools(tools_raw, tools_pin, plan, core_pin, validated)
        (target / custody.NAME).write_bytes(raw_custody)
        (target / "core-manifest.json").write_bytes(core_raw)
        (target / "companion-manifest.json").write_bytes(tools_raw)
        core.require(not output.exists(), "frozen transport must not replace existing data")
        target.rename(output)
    return dict(core_manifest_sha256=core_pin, companion_manifest_sha256=tools_pin, launcher_custody_sha256=core.digest(raw_custody))


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("stage", type=Path)
    cli.add_argument("companions", type=Path)
    cli.add_argument("output", type=Path)
    cli.add_argument("tag")
    cli.add_argument("commit")
    cli.add_argument("custody", type=Path)
    cli.add_argument("run_id", type=int)
    cli.add_argument("custody_sha256")
    args = cli.parse_args()
    try:
        print(json.dumps(freeze(args.stage, args.companions, args.output, args.tag, args.commit, args.custody, args.run_id, args.custody_sha256), sort_keys=True))
    except (OSError, ValueError) as exc:
        cli.exit(1, f"Managed frozen inventory denied: {exc}\n")
