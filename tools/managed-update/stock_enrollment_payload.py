"""Read final stock assets independently; never admit, sign or publish them."""
import hashlib
import json
from zipfile import ZIP_STORED, ZipFile

import package_windows as core
import package_windows_first_enrollment as enrollment

MAX_DESCRIPTOR = 8192
ROLE_ORDER = ("pressense-launcher.exe", "pressense-desktop.exe", "pressensectl.exe", "pressense.exe")
DESCRIPTOR = "ENROLLMENT-CANDIDATE.json"


def _stored(stream, archive, names, cap):
    """Check the strict uncompressed ZIP layout, including exact plain leaves."""
    rows = archive.infolist()
    core.require(len(rows) == len(names) and {row.filename for row in rows} == names
                 and not archive.comment, "unexpected final stock ZIP inventory")
    end = 0
    for row in rows:
        name = row.filename.encode("ascii")
        core.require(not row.is_dir() and not row.extra and not row.comment and row.flag_bits == 0
                     and row.compress_type == ZIP_STORED and row.compress_size == row.file_size
                     and 0 < row.file_size <= cap and row.header_offset == end,
                     "noncanonical or oversized final stock ZIP member")
        end += 30 + len(name) + row.file_size
    core.require(archive.start_dir == end and stream.seek(0, 2) ==
                 end + sum(46 + len(row.filename) for row in rows) + 22,
                 "appended, prefixed or malformed stock ZIP data")


def _measure(image, expected_size, expected_sha=None):
    size, sha, _ = core.sample(image, expected_size)
    core.require(size == expected_size and (expected_sha is None or sha == expected_sha),
                 "final stock payload member differs from its measured subject")
    return sha


def verify_stock_enrollment_payload(managed, envelope, *, tag, source, measured_managed,
                                    managed_manifest_sha256, companion_manifest_sha256,
                                    archive_sha256, archive_size):
    """Bind an already held final envelope to the distinct managed subject.

    The existing publisher supplies separately verified provenance and approved
    manifest pins. This check requires the actual two assets, not prepackaged
    roles, a pathname, or a caller assertion that a signature was validated.
    """
    core.require(type(tag) is str and core.TAG.fullmatch(tag) and type(source) is str
                 and len(source) == 40 and all(ch in "0123456789abcdef" for ch in source)
                 and source != "0" * 40 and all(type(h) is str and core.HASH.fullmatch(h) and h != "0" * 64
                    for h in (managed_manifest_sha256, companion_manifest_sha256, archive_sha256))
                 and type(archive_size) is int and 0 < archive_size <= enrollment.MAX_OUTER,
                 "invalid independently scoped stock subjects")
    asset = f"PresSense-{tag}-windows-x64-managed.zip"
    core.require(type(measured_managed) is dict and set(measured_managed) ==
                 {"format", "target", "flavor", "tag", "commit", "asset", "size", "sha256", "input_manifest_sha256"}
                 and (measured_managed["format"],measured_managed["target"],measured_managed["flavor"]) ==
                     (core.FORMAT,core.TARGET,core.FLAVOR)
                 and (measured_managed["tag"],measured_managed["commit"],measured_managed["asset"],
                      measured_managed["input_manifest_sha256"]) == (tag,source,asset,managed_manifest_sha256)
                 and type(measured_managed["size"]) is int and 0 < measured_managed["size"] <= core.MAX_PACKAGE
                 and type(measured_managed["sha256"]) is str and core.HASH.fullmatch(measured_managed["sha256"]),
                 "unexpected measured managed package")
    _measure(envelope, archive_size, archive_sha256)
    _measure(managed, measured_managed["size"], measured_managed["sha256"])
    digests = {}
    with ZipFile(managed) as native_core:
        _stored(managed, native_core, set(ROLE_ORDER), core.MAX_ENTRY)
        for leaf in ROLE_ORDER:
            row=native_core.getinfo(leaf)
            with native_core.open(row) as image:
                core.validate_pe(image)
                digests[leaf]=_measure(image,row.file_size)
    core.require(len(set(digests.values()))==len(digests), "aliased final core role measurements")
    catalog=hashlib.sha256(b"PS-MANAGED-CATALOG-v1\0"+
              b"".join(bytes.fromhex(digests[leaf]) for leaf in ROLE_ORDER)).hexdigest()
    core_member=f"core/{asset}"
    names={DESCRIPTOR,core_member,*("companions/"+leaf for leaf in enrollment.TOOLS)}
    with ZipFile(envelope) as archive:
        _stored(envelope,archive,names,core.MAX_PACKAGE)
        descriptor=archive.getinfo(DESCRIPTOR)
        core.require(descriptor.file_size<=MAX_DESCRIPTOR,"oversized stock candidate descriptor")
        raw=archive.read(descriptor)
        item=json.loads(raw,object_pairs_hook=core.unique)
        core.require(type(item) is dict and
            raw==(json.dumps(item,sort_keys=True,separators=(",",":"))+"\n").encode() and
            set(item)=={"schema","format","disposition","target","tag","commit","core",
                        "core_catalog_sha256","companions_manifest_sha256","companions"} and
            type(item["schema"]) is int and item["schema"]==1 and
            (item["format"],item["disposition"],item["target"],item["tag"],item["commit"])==
                (enrollment.CANDIDATE_FORMAT,"unverified-release-candidate",core.TARGET,tag,source) and
            item["core"]==measured_managed and type(item["core"]["size"]) is int and
            item["core_catalog_sha256"]==catalog and
            item["companions_manifest_sha256"]==companion_manifest_sha256 and
            type(item["companions"]) is list and len(item["companions"])==len(enrollment.TOOLS),
            "stock candidate descriptor differs from signed core or original manifests")
        inner=archive.getinfo(core_member)
        core.require(inner.file_size==measured_managed["size"],"stock enrollment contains a different core")
        with archive.open(inner) as candidate:
            _measure(candidate,inner.file_size,measured_managed["sha256"])
        seen=set(digests.values())
        roles=set()
        for row in item["companions"]:
            core.require(type(row) is dict and set(row)=={"name","role","size","sha256"} and
                         type(row["name"]) is str and row["name"] in enrollment.TOOLS and row["name"] not in roles and
                         row["role"]==enrollment.TOOLS[row["name"]] and type(row["size"]) is int and
                         0<row["size"]<=core.MAX_ENTRY and type(row["sha256"]) is str and
                         core.HASH.fullmatch(row["sha256"]) and row["sha256"] not in seen,
                         "unexpected final stock companion")
            roles.add(row["name"])
            seen.add(row["sha256"])
            info=archive.getinfo("companions/"+row["name"])
            core.require(info.file_size==row["size"],"wrong final stock companion size")
            with archive.open(info) as image:
                core.validate_pe(image)
                _measure(image,row["size"],row["sha256"])
    return True
