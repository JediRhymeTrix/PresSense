"""Produce the subject of a future release provenance attestation.

This command neither attests nor uploads. Its inputs are the already named
desktop archives from the canonical same-run release inventory.
"""
import argparse
import hashlib
import json
import os
import re
import stat
from pathlib import Path

REPOSITORY = "JediRhymeTrix/PresSense"
TAG = re.compile(r"v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(?:-(alpha|beta|rc)\.([1-9][0-9]{0,8}))?")
COMMIT = re.compile(r"[0-9a-f]{40}")
MAX = 128 * 1024 * 1024
ASSETS = {
    "linux-x64": "linux-x64.tar.gz",
    "macos-arm64": "macos-arm64.tar.gz",
    "windows-x64": "windows-x64.zip",
}


def pinned_digest(path, *, fixture_mode=False):
    no_follow = getattr(os, "O_NOFOLLOW", None)
    if no_follow is None and not fixture_mode:
        raise ValueError("Release inventory requires no-follow open support")
    outside = path.lstat()
    if not stat.S_ISREG(outside.st_mode) or not 0 < outside.st_size <= MAX:
        raise ValueError(f"Invalid desktop artifact: {path.name}")
    identity = lambda info: (info.st_dev, info.st_ino, info.st_mode, info.st_size, info.st_mtime_ns)
    flags = os.O_RDONLY | (no_follow or 0) | getattr(os, "O_BINARY", 0) | getattr(os, "O_NONBLOCK", 0)
    with os.fdopen(os.open(path, flags), "rb") as stream:
        pinned = os.fstat(stream.fileno())
        if identity(outside) != identity(pinned):
            raise ValueError(f"Artifact changed during open: {path.name}")
        digest = hashlib.sha256()
        remaining = pinned.st_size
        while remaining:
            data = stream.read(min(1024 * 1024, remaining))
            if not data:
                raise ValueError(f"Artifact truncated: {path.name}")
            digest.update(data)
            remaining -= len(data)
        if stream.read(1) or identity(os.fstat(stream.fileno())) != identity(pinned) or identity(path.lstat()) != identity(pinned):
            raise ValueError(f"Artifact changed during inventory: {path.name}")
        return pinned.st_size, digest.hexdigest()


def build(root, tag, source_commit, *, fixture_mode=False, managed=False):
    match = TAG.fullmatch(tag)
    if not match or len(tag) > 65 or not COMMIT.fullmatch(source_commit):
        raise ValueError("Expected an exact reviewed release tag and source commit")
    media = []
    artifacts = dict(ASSETS)
    if managed:
        if match.group(4) != "alpha":
            raise ValueError("Managed first-enrollment index is Alpha-only")
        artifacts["windows-x64-managed-v1"] = "windows-x64-managed.zip"
    for target, suffix in artifacts.items():
        name = f"PresSense-{tag}-{suffix}"
        size, digest = pinned_digest(root / name, fixture_mode=fixture_mode)
        media.append(dict(version=tag[1:], target=target, asset=name, size=size, sha256=digest))
    channel = {"alpha": "alpha", "beta": "beta", "rc": "beta", None: "stable"}[match.group(4)]
    return (json.dumps(dict(schema=1, repository=REPOSITORY, tag=tag, channel=channel,
                            source_commit=source_commit, artifacts=media),
                       sort_keys=True, separators=(",", ":")) + "\n").encode("ascii")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("release_output", type=Path)
    parser.add_argument("tag")
    parser.add_argument("source_commit")
    parser.add_argument("index", type=Path)
    parser.add_argument("--managed", action="store_true")
    args = parser.parse_args()
    data = build(args.release_output, args.tag, args.source_commit, managed=args.managed)
    with args.index.open("xb") as dest:
        dest.write(data)
