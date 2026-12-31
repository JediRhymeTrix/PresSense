"""Exact managed Windows ZIP for reviewed full releases; never accepts a legacy subset."""
import contextlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import stat
import tempfile
from zipfile import ZIP_STORED, ZipFile, ZipInfo

import package_windows as core
from stock_enrollment_payload import _stored

FULL_CHANNELS = {"v0.2.0-alpha.19": "alpha", "v0.2.0-alpha.19.1": "alpha",
                 "v0.2.0-alpha.20": "alpha", "v0.2.0-beta.1": "beta"}
TAGS = frozenset(FULL_CHANNELS)
FORMAT = "pressense-windows-managed-full-zip32-v1"
CAMERA = ("pressense-camera.exe", "onnxruntime.dll", "onnxruntime_providers_shared.dll",
          "person.onnx", "License-onnxruntime.txt", "License-person.txt",
          "ThirdPartyNotices-onnxruntime.txt")
FIRMWARE = {"firmware.json": 8192, "bootloader/bootloader.bin": 32768,
            "partition_table/partition-table.bin": 4096, "pressense_bridge.bin": 1024 * 1024}
SETUP = {"files.json": 8192, "uv.exe": 80 * 1024 * 1024,
         "uv-LICENSE-APACHE": 32768, "uv-LICENSE-MIT": 32768,
         **{f"{target}/{name}": cap for target in ("esp32c3", "esp32s3")
            for name, cap in FIRMWARE.items()}}
CAPS = {**dict.fromkeys(core.FILES, core.MAX_ENTRY),
        **{f"camera/{p}": core.MAX_ENTRY for p in CAMERA},
        **{f"setup/{p}": cap for p, cap in SETUP.items()}}
NAMES = tuple(sorted(CAPS))
EXTERNAL = 0o100644 << 16


def checked_setup(raw, entries, tag):
    core.require(tag in TAGS and 0 < len(raw) <= SETUP["files.json"], "invalid setup subject")
    expected = {"version": tag[1:], "files": {p: entries[p] for p in SETUP if p != "files.json"}}
    core.require(raw == json.dumps(expected, sort_keys=True).encode("utf8"),
                 "setup index differs from the release version or its exact files")
    return core.digest(raw)


def _rooted(names):
    tree = {}
    for name in names:
        pieces = PurePosixPath(name).parts
        for i, leaf in enumerate(pieces):
            tree.setdefault(pieces[:i], set()).add(leaf)
    return tree


@contextlib.contextmanager
def hold_tree(root, limits):
    core.require(root.is_absolute(), "expected a fixed absolute stage")
    ops = core.windows_stage if os.name == "nt" else core.posix_stage
    tree = _rooted(limits)
    with contextlib.ExitStack() as stack:
        held, views = {}, {}
        for parts, names in sorted(tree.items()):
            view, opener = stack.enter_context(ops(root.joinpath(*parts)))
            core.require(set(view()) == names, "unexpected full stage member")
            views[parts] = view
            for name in sorted(names):
                full = "/".join((*parts, name))
                if full not in limits:
                    continue
                stream = opener(name)
                facts = os.fstat(stream.fileno())
                core.require(stat.S_ISREG(facts.st_mode) and facts.st_nlink == 1
                             and 0 < facts.st_size <= limits[full], "invalid full stage member")
                held[full] = stream
        yield held
        core.require(all(set(view()) == tree[parts] for parts, view in views.items()),
                     "changed full stage inventory")


def stage_resources(camera, setup, stage, tag):
    """Copy existing pinned build resources and return the compile-time setup SHA."""
    sha = {}
    with hold_tree(camera, dict.fromkeys(CAMERA, core.MAX_ENTRY)) as camera_files, \
            hold_tree(setup, SETUP) as setup_files:
        for folder, files in (("camera", camera_files), ("setup", setup_files)):
            for name, data in sorted(files.items()):
                dest = stage / folder / name
                dest.parent.mkdir(parents=True, exist_ok=True)
                with dest.open("xb") as out:
                    _, pin, _ = core.sample(data, CAPS[f"{folder}/{name}"], out)
                if folder == "setup":
                    sha[name] = pin
        return checked_setup((stage / "setup" / "files.json").read_bytes(), sha, tag)


def _measure(tag, source, files, emit=None):
    core.require(tag in TAGS and re.fullmatch("[a-f0-9]{40}", source)
                 and source != "0" * 40 and set(files) == set(NAMES), "invalid full release scope")
    records, setup_sha, setup_meta, setup = [], {}, {}, b""
    for name in NAMES:
        f = files[name]
        if name.endswith((".exe", ".dll")):
            core.validate_pe(f, dll=name.endswith(".dll"))
        size, pin, crc = core.sample(f, CAPS[name])
        core.require(size > 0, "empty full release leaf")
        records.append({"name": name, "size": size, "sha256": pin})
        if name.startswith("setup/"):
            leaf = name.removeprefix("setup/")
            setup_sha[leaf] = pin
            if leaf == "files.json" or leaf.endswith("/firmware.json"):
                f.seek(0)
                raw_meta = f.read(CAPS[name] + 1)
                core.require(len(raw_meta) == size and core.digest(raw_meta) == pin, "changed setup metadata")
                if leaf == "files.json":
                    setup = raw_meta
                else:
                    setup_meta[leaf.split("/")[0]] = json.loads(raw_meta, object_pairs_hook=core.unique)
        if emit is not None:
            emit(name, f, (size, pin, crc))
    core.require(len({row["sha256"] for row in records if row["name"] in core.FILES}) == len(core.FILES),
                 "identical core role measurements")
    pin = checked_setup(setup, setup_sha, tag)
    rows = {row["name"]: row for row in records}
    for target in ("esp32c3", "esp32s3"):
        info = setup_meta[target]
        core.require(type(info) is dict and info.get("schema") == 1 and info.get("target") == target
                     and info.get("board") == "supermini-4m" and info.get("version") == tag[1:],
                     "firmware manifest does not match signed product version and target")
        entries = info.get("files")
        expected = set(FIRMWARE) - {"firmware.json"}
        core.require(type(entries) is list and len(entries) == len(expected)
                     and {entry["path"] for entry in entries} == expected, "wrong firmware image inventory")
        for entry in entries:
            original = rows[f"setup/{target}/{entry['path']}"]
            core.require(entry["size"] == original["size"] and entry["sha256"] == original["sha256"],
                         "firmware image does not match its manifest")
    manifest = {"schema": 1, "format": FORMAT, "target": core.TARGET, "tag": tag, "commit": source,
                "setup_index_sha256": pin, "entries": records}
    return (json.dumps(manifest, sort_keys=True, separators=(",", ":")) + "\n").encode("ascii")


def inspect_full(stream, tag, source, asset):
    facts = os.fstat(stream.fileno())
    core.require(stat.S_ISREG(facts.st_mode) and facts.st_nlink == 1 and 0 < facts.st_size <= core.MAX_PACKAGE,
                 "invalid held full release archive")
    size, digest, _ = core.sample(stream, core.MAX_PACKAGE)
    with ZipFile(stream) as archive, contextlib.ExitStack() as stack:
        _stored(stream, archive, set(NAMES), core.MAX_ENTRY)
        rows = archive.infolist()
        core.require(tuple(x.filename for x in rows) == NAMES
                     and all(x.file_size <= CAPS[x.filename] and x.external_attr == EXTERNAL
                             and x.create_system == 3 and x.date_time == (1980, 1, 1, 0, 0, 0)
                             for x in rows), "noncanonical full release leaves")
        raw = _measure(tag, source, {x.filename: stack.enter_context(archive.open(x)) for x in rows})
    core.require(core.sample(stream, size)[:2] == (size, digest), "full release archive changed")
    return dict(format=FORMAT, target=core.TARGET, flavor="managed-full", tag=tag, commit=source,
                asset=asset, size=size, sha256=digest, input_manifest_sha256=core.digest(raw)), raw


def package_full(stage, tag, source, target, setup_expect):
    core.require(target.is_absolute() and not target.is_relative_to(stage)
                 and target.name == f"PresSense-{tag}-windows-x64-managed.zip", "invalid full archive path")
    core.require(type(setup_expect) is str and core.HASH.fullmatch(setup_expect), "missing compiler setup pin")
    with hold_tree(stage, CAPS) as contents:
        total = 22 + sum(76 + 2 * len(n) + os.fstat(f.fileno()).st_size for n, f in contents.items())
        core.require(total <= core.MAX_PACKAGE, "full archive exceeds signed download limit")
        fd, tmp = tempfile.mkstemp(prefix=".full-managed-", dir=target.parent)
        try:
            with os.fdopen(fd, "w+b") as out:
                with ZipFile(out, "w", compression=ZIP_STORED, allowZip64=False) as archive:
                    def emit(name, f, measured):
                        item = ZipInfo(name)
                        item.create_system = 3
                        item.external_attr = EXTERNAL
                        item.file_size = measured[0]
                        with archive.open(item, "w") as dest:
                            core.require(core.sample(f, measured[0], dest) == measured, "input changed during ZIP copy")
                    expected = _measure(tag, source, contents, emit)
                out.flush()
                os.fsync(out.fileno())
                record, raw = inspect_full(out, tag, source, target.name)
                core.require(record["size"] == total and raw == expected
                             and json.loads(raw)["setup_index_sha256"] == setup_expect,
                             "full archive differs from the compiler input")
            os.link(tmp, target)
        finally:
            os.unlink(tmp)
    return record, raw
