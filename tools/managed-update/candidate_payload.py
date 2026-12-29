"""Byte handoff for the Windows pilot. No credentials or authorization live here."""
import json
import os
import stat
import tempfile
from pathlib import Path
from zipfile import ZipFile

import package_windows as core
from stock_enrollment_payload import _stored
from managed_full_archive import TAGS as FULL_TAGS, inspect_full, package_full

LOWER = "v0.1.999-alpha.1"
UPPER = "v0.2.0-alpha.18"
QA = "v0.2.0-alpha.19"
BETA = "v0.2.0-beta.1"
CANDIDATE_CHANNELS = {UPPER: "alpha", QA: "alpha", BETA: "beta"}
MANAGED_TAGS = (LOWER, *CANDIDATE_CHANNELS)
INDEX = "update-index.json"
REPO = "JediRhymeTrix/PresSense"


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode("ascii") + b"\n"


def asset(tag):
    core.require(tag in MANAGED_TAGS, "unsupported managed package")
    return f"PresSense-{tag}-windows-x64-managed.zip"


def core_manifest(source, tag, entries):
    raw = canonical(dict(schema=1, format=core.FORMAT, target=core.TARGET, flavor=core.FLAVOR,
                         tag=tag, commit=source, entries=entries))
    core.inventory(raw, core.digest(raw))
    return raw


def inspect_archive(stream, tag, source):
    """Remeasure even if a caller already supplied the outer ZIP digest."""
    name = asset(tag)
    if tag in FULL_TAGS:
        return inspect_full(stream, tag, source, name)
    info = os.fstat(stream.fileno())
    core.require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1 and 0 < info.st_size <= core.MAX_PACKAGE,
                 "invalid managed archive file")
    size, sha, _ = core.sample(stream, info.st_size)
    entries = []
    with ZipFile(stream) as z:
        _stored(stream, z, set(core.FILES), core.MAX_ENTRY)
        for leaf, role in sorted(core.FILES.items()):
            row = z.getinfo(leaf)
            with z.open(leaf) as image:
                core.validate_pe(image)
                length, pin, _ = core.sample(image, row.file_size)
                core.require(length == row.file_size, "truncated role")
                entries.append(dict(name=leaf, role=role, size=length, sha256=pin))
    manifest = core_manifest(source, tag, entries)
    core.require(size == info.st_size and core.sample(stream, size)[:2] == (size, sha),
                 "managed archive changed during inspection")
    return dict(format=core.FORMAT, target=core.TARGET, flavor=core.FLAVOR, tag=tag,
                commit=source, asset=name, size=size, sha256=sha,
                input_manifest_sha256=core.digest(manifest)), manifest


def package_holds(images, tag, source, output):
    """Copy directly from the four measured compiler handles, never from their old paths."""
    name = asset(tag)
    core.require(set(images) == set(core.FILES), "incomplete compiler handoff")
    entries = []
    with tempfile.TemporaryDirectory(prefix="candidate-", dir=output.parent) as folder:
        stage = Path(folder)
        for leaf, role in sorted(core.FILES.items()):
            held, size, pin = images[leaf]
            core.require(type(size) is int and 0 < size <= core.MAX_ENTRY, "invalid role size")
            held.seek(0)
            core.validate_pe(held)
            with (stage / leaf).open("xb") as copy:
                core.require(core.sample(held, size, copy)[:2] == (size, pin),
                             "compiled role changed before packaging")
            entries.append(dict(name=leaf, role=role, size=size, sha256=pin))
        manifest = core_manifest(source, tag, entries)
        result = core.package(stage, manifest, core.digest(manifest), output / name)
    with (output / name).open("rb") as stream:
        core.require(inspect_archive(stream, tag, source) == (result, manifest),
                     "compiled roles and retained archive differ")
    return result, manifest


def candidate_index(record):
    """Bind the reviewed tag and channel to its sole managed Windows asset."""
    tag = record["tag"]
    core.require(tag in CANDIDATE_CHANNELS and record["asset"] == asset(tag)
                 and record["target"] == core.TARGET, "wrong candidate")
    row = dict(version=tag[1:], **{key: record[key] for key in ("target", "asset", "size", "sha256")})
    return canonical(dict(schema=1, repository=REPO, tag=tag, channel=CANDIDATE_CHANNELS[tag],
                          source_commit=record["commit"], artifacts=[row]))


def stage_candidate(images, tag, source, output, *, full_stage=None, setup_expect=None):
    output.mkdir()
    if tag in FULL_TAGS:
        core.require(full_stage is not None, "full managed candidate requires camera and setup")
        record, manifest = package_full(full_stage, tag, source, output / asset(tag), setup_expect)
    else:
        core.require(full_stage is None and setup_expect is None, "legacy managed shape unchanged")
        record, manifest = package_holds(images, tag, source, output)
    with (output / INDEX).open("xb") as handle:
        handle.write(candidate_index(record))
    return record, manifest


def checked_candidate(root, tag, source, expected):
    """Independently reconstruct all three pins from a fresh artifact download."""
    lock = core.windows_stage if os.name == "nt" else core.posix_stage
    with lock(root) as (names, opened):
        leaves = {asset(tag), INDEX}
        core.require(set(names()) == leaves, "unexpected candidate files")
        with opened(asset(tag)) as subject:
            record, manifest = inspect_archive(subject, tag, source)
        with opened(INDEX) as stream:
            info = os.fstat(stream.fileno())
            raw = stream.read(8193)
            core.require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1 and len(raw) == info.st_size
                         and raw == candidate_index(record), "index does not describe this candidate")
        pins = dict(managed=record["sha256"], index=core.digest(raw), manifest=core.digest(manifest))
        core.require(pins == expected and len(set(pins.values())) == 3 and set(names()) == leaves,
                     "candidate differs from the original measured subjects")
        return record
