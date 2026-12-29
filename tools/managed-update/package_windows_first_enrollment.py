"""Assemble a reproducible first-enrollment qualification envelope, never install.

Both manifest digests must come from independently reviewed channels. This
assembler checks byte custody/role binding only; it cannot enroll a launcher.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import stat
import tempfile
import zipfile

import package_windows as core

FORMAT = "pressense-windows-first-enrollment-staging-v1"
TOOLS = {
    "pressense-update-verifier.exe": "verifier",
    "pressense-update-metadata.exe": "metadata",
    "pressense-update-artifact.exe": "artifact",
}
MAX_OUTER = 240 * 1024 * 1024
CANDIDATE_FORMAT = "pressense-windows-first-enrollment-v1"


def parse_tools(raw, approved, plan, approved_core, inner):
    need = core.require
    need(len(raw) <= core.MAX_MANIFEST and core.HASH.fullmatch(approved) and core.digest(raw) == approved,
         "companion manifest is not the reviewed object")
    obj = json.loads(raw, object_pairs_hook=core.unique)
    need(type(obj) is dict and set(obj) == {"schema", "format", "target", "tag", "commit",
         "core_manifest_sha256", "tool_protocol", "entries"}, "wrong companion manifest fields")
    need(type(obj["schema"]) is int and obj["schema"] == 1 and obj["format"] == FORMAT
         and type(obj["tool_protocol"]) is int and obj["tool_protocol"] == 1
         and obj["target"] == core.TARGET and obj["tag"] == plan["tag"] and obj["commit"] == plan["commit"]
         and obj["core_manifest_sha256"] == approved_core, "companion role/version is not bound to this seed")
    rows = obj["entries"]
    need(type(rows) is list and len(rows) == len(TOOLS), "exact companion inventory required")
    seen = {sha for _size, sha in inner.values()}
    entries = {}
    for r in rows:
        need(type(r) is dict and set(r) == {"name", "role", "size", "sha256"}, "wrong companion entry fields")
        name, size, sha = r["name"], r["size"], r["sha256"]
        need(type(name) is str and name in TOOLS and name not in entries and TOOLS[name] == r["role"]
             and type(size) is int and 0 < size <= core.MAX_ENTRY
             and type(sha) is str and core.HASH.fullmatch(sha) and sha not in seen,
             "unexpected, mixed, reused or invalid companion image")
        entries[name] = (size, sha)
        seen.add(sha)
    return entries


def stage(core_stage, tools_stage, raw_core, approved_core, raw_tools, approved_tools, output,
          *, checked_core_output=None):
    candidate = checked_core_output is not None
    plan, inner = core.inventory(raw_core, approved_core)
    tools = parse_tools(raw_tools, approved_tools, plan, approved_core, inner)
    root, other, target = map(Path, (core_stage, tools_stage, output))
    need = core.require
    need(all(p.is_absolute() and all(x not in (".", "..") for x in p.parts) for p in (root, other, target)),
         "expected absolute fixed staging paths")
    suffix = "" if candidate else "-staging"
    need(target.name == f"PresSense-{plan['tag']}-windows-x64-first-enrollment{suffix}.zip",
         "wrong staging filename; never use the portable or managed asset name")
    a, b, out = root.resolve(strict=True), other.resolve(strict=True), target.parent.resolve(strict=True)
    need(not a.is_relative_to(b) and not b.is_relative_to(a)
         and not out.is_relative_to(a) and not out.is_relative_to(b), "stages and output must be disjoint")
    need(not target.exists(), "refusing to overwrite an existing envelope")
    pin = core.windows_stage if os.name == "nt" else core.posix_stage
    inner_name = f"PresSense-{plan['tag']}-windows-x64-managed.zip"
    sibling = Path(checked_core_output) if candidate else None
    if sibling is not None:
        need(sibling.is_absolute() and sibling.parent == target.parent and sibling.name == inner_name
             and not sibling.exists(), "expect a separate absent canonical managed output")
    with tempfile.TemporaryDirectory(prefix=".first-enrollment-", dir=out) as tmp, pin(other) as (names, open_image):
        work = Path(tmp)
        need(sorted(names()) == sorted(TOOLS), "companion stage must contain only the three role images")
        images = {}
        for name, (size, sha) in sorted(tools.items()):
            image = open_image(name)
            st = os.fstat(image.fileno())
            need(stat.S_ISREG(st.st_mode) and st.st_nlink == 1 and st.st_size == size,
                 "companion is not one regular image of the exact size")
            core.validate_pe(image)
            need(core.sample(image, size)[:2] == (size, sha), "companion bytes differ from the reviewed manifest")
            images[name] = image
        made = core.package(root, raw_core, approved_core, work / inner_name)
        need(made["size"] + sum(size for size, _ in tools.values()) + 4096 <= MAX_OUTER,
             "outer package exceeds the staging limit")
        roles = ["pressense-launcher.exe", "pressense-desktop.exe", "pressensectl.exe", "pressense.exe"]
        catalog = hashlib.sha256(b"PS-MANAGED-CATALOG-v1\0" + b"".join(bytes.fromhex(inner[name][1]) for name in roles))
        descriptor = dict(schema=1, format=CANDIDATE_FORMAT if candidate else FORMAT,
                          disposition="unverified-release-candidate" if candidate else "unverified-staging-only",
                          target=core.TARGET,
                          tag=plan["tag"], commit=plan["commit"], core=made,
                          core_catalog_sha256=catalog.hexdigest(), companions_manifest_sha256=approved_tools,
                          companions=[dict(name=name, role=TOOLS[name], size=size, sha256=sha)
                                      for name, (size, sha) in sorted(tools.items())])
        packed = work / "envelope.zip"
        with zipfile.ZipFile(packed, "x", compression=zipfile.ZIP_STORED, allowZip64=False) as archive:
            def member(name):
                ix = zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0))
                ix.create_system = 0
                ix.external_attr = 0x20
                return ix
            archive.writestr(member("ENROLLMENT-CANDIDATE.json" if candidate else "ENROLLMENT-STAGING.json"),
                             json.dumps(descriptor, sort_keys=True, separators=(",", ":")).encode() + b"\n")
            with (work / inner_name).open("rb") as seed, archive.open(member("core/" + inner_name), "w") as dst:
                need(core.sample(seed, made["size"], dst)[:2] == (made["size"], made["sha256"]),
                     "managed ZIP changed while assembling")
            for name, item in images.items():
                with archive.open(member(("companions/" if candidate else "companion-staging/") + name), "w") as dst:
                    need(core.sample(item, tools[name][0], dst)[:2] == tools[name], "companion changed while assembling")
        need(sorted(names()) == sorted(TOOLS), "companion inventory changed while assembling")
        with packed.open("r+b") as chk:
            chk.flush()
            os.fsync(chk.fileno())
            length, sha, _ = core.sample(chk, MAX_OUTER)
        if sibling is not None:
            os.link(work / inner_name, sibling)
        os.link(packed, target)
    return dict(descriptor, envelope=target.name, envelope_size=length, envelope_sha256=sha)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    for flag in ("core-stage", "companion-stage", "core-manifest", "expected-core-manifest-sha256",
                 "companion-manifest", "expected-companion-manifest-sha256", "output"):
        p.add_argument("--" + flag, required=True)
    args = p.parse_args()
    def read(path):
        with open(path, "rb") as src:
            return src.read(core.MAX_MANIFEST + 1)
    try:
        result = stage(args.core_stage, args.companion_stage,
                       read(args.core_manifest), args.expected_core_manifest_sha256,
                       read(args.companion_manifest), args.expected_companion_manifest_sha256, args.output)
        print(json.dumps(result, sort_keys=True))
    except (OSError, ValueError, zipfile.LargeZipFile) as error:
        p.exit(1, f"Enrollment staging refused: {error}\n")


if __name__ == "__main__":
    main()
