"""Create the local R6P2 frozen-product record from an independently reviewed build.

This does not create approval or a signing key. The reviewer supplies the exact
SHA-256 of the canonical evidence record separately from the held input files.
The R6P2 output must itself be reviewed and pinned before native commissioning.
"""
import argparse
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import stat
import tempfile
import zipfile

import package_windows as core

SCHEMA = "pressense-role6-v2-reviewed-product-1"
REVIEW = "reviewed-product.json"
PACKAGE = "managed-package-manifest.json"
CATALOG = "managed-catalog.bin"
COMMIT = "product-commit.object"
TREE = "product-tree.object"
BUNDLE = "frozen-product.bin"
FACTS = "frozen-product-facts.json"
FACT_FIELDS = {"schema", "product_commit", "product_tree", "package_manifest_sha256",
               "catalog_sha256", "approved_release_sha256", "product_commit_object_sha256", "product_tree_object_sha256", "toolchain"}
TOOLS = {"rustc", "msvc", "cmake"}
ROLES = tuple(core.FILES)  # native Role order: launcher, desktop, cli, helper
DOMAIN = b"PS-MANAGED-CATALOG-v1\0"


def canonical(value):
    return json.dumps(value, ensure_ascii=True, sort_keys=True, separators=(",", ":")).encode("ascii")


def hex_exact(text, size):
    return (type(text) is str and len(text) == 2 * size and all(c in "0123456789abcdef" for c in text)
            and any(c != "0" for c in text))


def git_object_id(kind, raw):
    # Existing Git SHA-1 object encoding. The separate approved SHA-256
    # provenance is checked first; neither object chooses its own pin.
    return hashlib.sha1(kind + b" " + str(len(raw)).encode("ascii") + b"\0" + raw).hexdigest()


def regular(file, limit):
    metadata = os.fstat(file.fileno())
    core.require(stat.S_ISREG(metadata.st_mode) and metadata.st_nlink == 1 and 0 < metadata.st_size <= limit,
                 "input must be one bounded immutable regular file")
    return metadata.st_size


def small(file, cap):
    size = regular(file, cap)
    raw = file.read(cap + 1)
    core.require(len(raw) == size, "held evidence length changed")
    return raw


def reviewed(raw, pin):
    core.require(0 < len(raw) <= 16384 and hex_exact(pin, 32) and core.digest(raw) == pin,
                 "wrong independently reviewed product record")
    facts = json.loads(raw, object_pairs_hook=core.unique)
    core.require(type(facts) is dict and set(facts) == FACT_FIELDS and canonical(facts) == raw
                 and facts["schema"] == SCHEMA, "unexpected product evidence schema")
    core.require(all(hex_exact(facts[name], 20) for name in ("product_commit", "product_tree"))
                 and all(hex_exact(facts[name], 32) for name in ("package_manifest_sha256", "catalog_sha256",
                                                                 "approved_release_sha256", "product_commit_object_sha256",
                                                                 "product_tree_object_sha256")),
                 "invalid original product pins")
    tools = facts["toolchain"]
    core.require(type(tools) is dict and set(tools) == TOOLS and
                 all(type(v) is str and 0 < len(v) <= 160 and v.isascii() and v.isprintable()
                     for v in tools.values()), "missing independently reviewed toolchain facts")
    return facts


def verify_source(facts, commit, tree):
    core.require(core.digest(commit) == facts["product_commit_object_sha256"]
                 and core.digest(tree) == facts["product_tree_object_sha256"]
                 and commit.startswith(b"tree " + facts["product_tree"].encode("ascii") + b"\n")
                 and git_object_id(b"commit", commit) == facts["product_commit"]
                 and git_object_id(b"tree", tree) == facts["product_tree"],
                 "held Git objects differ from reviewed product source/tree")


def verify_archive(file, entries, release_pin):
    original_size = regular(file, core.MAX_PACKAGE)
    core.require(core.sample(file, core.MAX_PACKAGE)[:2] == (original_size, release_pin),
                 "held managed archive differs from reviewed release")
    with zipfile.ZipFile(file, "r") as archive:
        exact = archive.infolist()
        core.require([entry.filename for entry in exact] == sorted(ROLES), "unexpected managed archive names")
        for entry in exact:
            size, digest = entries[entry.filename]
            core.require(entry.file_size == size and entry.compress_size == size and
                         entry.compress_type == zipfile.ZIP_STORED and entry.flag_bits == 0,
                         "unexpected managed archive member")
            sha, count = hashlib.sha256(), 0
            with archive.open(entry) as held:
                while chunk := held.read(core.BLOCK):
                    count += len(chunk)
                    core.require(count <= size, "archive member exceeds reviewed byte count")
                    sha.update(chunk)
            core.require(count == size and sha.hexdigest() == digest,
                         "archive member differs from the held staged role")


def verified_record(facts, review_pin, package, catalog, checked, archive_size):
    inventory = b"".join(bytes.fromhex(checked[name][1]) for name in ROLES)
    core.require(catalog == DOMAIN + inventory and core.digest(catalog) == facts["catalog_sha256"],
                 "catalog does not correspond to the staged role inventory")
    result = b"R6P2" + b"".join(bytes.fromhex(facts[name]) for name in (
        "product_commit", "product_tree", "package_manifest_sha256", "catalog_sha256", "approved_release_sha256"
    )) + inventory
    core.require(len(result) == 268, "incorrect native frozen record size")
    sidecar = {"schema": "pressense-role6-v2-frozen-product-facts-1",
               "disposition": "verified-inputs-not-approved-for-native-use",
               "review_sha256": review_pin, "record_sha256": core.digest(result),
               "product_commit": facts["product_commit"], "product_tree": facts["product_tree"],
               "product_commit_object_sha256": facts["product_commit_object_sha256"],
               "product_tree_object_sha256": facts["product_tree_object_sha256"],
               "package_manifest_sha256": facts["package_manifest_sha256"], "catalog_sha256": facts["catalog_sha256"],
               "approved_release_sha256": facts["approved_release_sha256"], "archive_size": archive_size,
               "tag": package["tag"], "toolchain": facts["toolchain"],
               "roles": {name: {"size": checked[name][0], "sha256": checked[name][1]} for name in ROLES}}
    return result, canonical(sidecar)


@contextmanager
def observe(review_root, stage, independent_pin):
    # Both file closures stay under no-write/no-delete, non-reparse NTFS holds
    # until all checks finish; no trusted input is opened as executable.
    with core.windows_stage(review_root) as (evidence_names, input_file), core.windows_stage(stage) as (names, image):
        facts = reviewed(small(input_file(REVIEW), 16384), independent_pin)
        verify_source(facts, small(input_file(COMMIT), 256 * 1024), small(input_file(TREE), 1024 * 1024))
        package, entries = core.inventory(small(input_file(PACKAGE), core.MAX_MANIFEST), facts["package_manifest_sha256"])
        core.require(package["commit"] == facts["product_commit"], "package source is not the original product")
        asset = f"PresSense-{package['tag']}-windows-x64-managed.zip"
        required = sorted((REVIEW, PACKAGE, CATALOG, COMMIT, TREE, asset))
        core.require(sorted(evidence_names()) == required
                     and sorted(names()) == sorted(ROLES), "unexpected files in frozen input closures")
        archive = input_file(asset)
        verify_archive(archive, entries, facts["approved_release_sha256"])
        checked = {}
        for name in ROLES:
            file = image(name)
            core.require(regular(file, core.MAX_ENTRY) == entries[name][0], "wrong staged role size")
            core.validate_pe(file)
            checked[name] = core.sample(file, entries[name][0])[:2]
            core.require(checked[name] == entries[name], "staged executable differs from reviewed package")
        held_catalog = small(input_file(CATALOG), 4096)
        core.require(sorted(evidence_names()) == required and sorted(names()) == sorted(ROLES),
                     "frozen input names changed while reading")
        yield verified_record(facts, independent_pin, package, held_catalog,
                               checked, regular(archive, core.MAX_PACKAGE))


def prepare(review_root, stage, output, independent_pin):
    core.require(os.name == "nt", "local Windows NTFS is required")
    paths = tuple(Path(p) for p in (review_root, stage, output))
    core.require(all(p.is_absolute() and not any(part in (".", "..") for part in p.parts) for p in paths),
                 "expected fixed absolute local paths")
    a, b, out = paths
    core.require(not a.is_relative_to(b) and not b.is_relative_to(a)
                 and not out.is_relative_to(a) and not out.is_relative_to(b),
                 "input closures and output must be distinct")
    with core.windows_stage(out.parent):
        core.require(not out.exists() and not out.is_symlink(), "will not overwrite any existing output")
        with observe(a, b, independent_pin) as (record, facts):
            # Publish both files together; Windows rename cannot replace an
            # existing destination directory. Never publish to a supplied URL.
            with tempfile.TemporaryDirectory(prefix=".role6-frozen-", dir=out.parent) as scratch:
                new = Path(scratch) / "record"
                new.mkdir()
                for name, data in ((BUNDLE, record), (FACTS, facts)):
                    with (new / name).open("xb") as f:
                        f.write(data)
                        f.flush()
                        os.fsync(f.fileno())
                new.rename(out)


def main():
    flags = argparse.ArgumentParser(description=__doc__)
    flags.add_argument("--review-root", required=True)
    flags.add_argument("--stage", required=True)
    flags.add_argument("--output", required=True)
    flags.add_argument("--independently-reviewed-sha256", required=True)
    a = flags.parse_args()
    try:
        prepare(a.review_root, a.stage, a.output, a.independently_reviewed_sha256)
    except (OSError, ValueError, TypeError, KeyError, zipfile.BadZipFile):
        # Keep paths, artifact metadata and protected values out of tool logs.
        raise SystemExit("Frozen product evidence rejected") from None


if __name__ == "__main__":
    main()
