"""Stage one independently reviewed protected Windows package pair; never publish or enroll."""
import argparse
from contextlib import ExitStack
import json
import os
from pathlib import Path
import re
import stat
import tempfile
import time
import zipfile

import launcher_custody as custody
import package_windows as core
import package_windows_first_enrollment as enclosure
import prepare_role6_v2_frozen_product as frozen

SCHEMA = "presense-protected-windows-package-pair-v1"
PLAN = "approved-managed-pair.json"
POSITIONS = ("previous", "candidate")
ALPHA = re.compile(r"v(0|[1-9][0-9]{0,8})\.(0|[1-9][0-9]{0,8})\.(0|[1-9][0-9]{0,8})-alpha\.([1-9][0-9]{0,8})")
SHA_FIELDS = {
    "core_manifest_sha256", "companion_manifest_sha256", "custody_sha256", "witness_response_sha256",
    "witness_sha256", "issuer_policy_sha256", "product_commit_object_sha256", "product_tree_object_sha256",
}
ROLE_FIELDS = {"tag", "product_commit", "product_tree", "run_id", "run_attempt"} | SHA_FIELDS


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode("ascii")


def version(tag):
    m = ALPHA.fullmatch(tag) if type(tag) is str else None
    core.require(m is not None, "exact prerelease version required")
    return tuple(map(int, m.groups()))


def approved(raw, expected, now, *, require_original_archives=False):
    core.require(0 < len(raw) <= 8192 and frozen.hex_exact(expected, 32) and core.digest(raw) == expected,
                 "independent protected pair plan was not verified")
    p = json.loads(raw, object_pairs_hook=core.unique)
    core.require(type(p) is dict and set(p) == {"schema", "repository_id", "issued", "expires", *POSITIONS}
                 and raw == canonical(p) and p["schema"] == SCHEMA
                 and type(p["repository_id"]) is int and p["repository_id"] == 1480203745
                 and type(p["issued"]) is int and type(p["expires"]) is int
                 and 0 < p["issued"] <= now < p["expires"] <= p["issued"] + 3600,
                 "not the original reviewed pairing scope")
    archive_scope = {"original_freeze_sha256","original_freeze_artifact_id"} if require_original_archives else set()
    for label in POSITIONS:
        item = p[label]
        core.require(type(item) is dict and set(item) == ROLE_FIELDS | archive_scope and
                      all(frozen.hex_exact(item[k], 32) for k in SHA_FIELDS | (archive_scope - {"original_freeze_artifact_id"})) and
                      all(frozen.hex_exact(item[k], 20) for k in ("product_commit", "product_tree")) and
                      type(item["run_id"]) is int and 0 < item["run_id"] < 10**16 and
                      type(item["run_attempt"]) is int and item["run_attempt"] == 1,
                      "invalid original role custody bindings")
    a, b = (p[label] for label in POSITIONS)
    core.require(version(a["tag"]) < version(b["tag"])
                  and all(a[k] != b[k] for k in ("run_id", "product_commit", "product_tree", "custody_sha256",
                                                  "core_manifest_sha256", "witness_response_sha256")),
                  "predecessor and candidate must be distinct and ordered")
    if require_original_archives:
        core.require(all(type(m["original_freeze_artifact_id"]) is int and
                         0 < m["original_freeze_artifact_id"] < 10**16 for m in (a,b))
                     and a["original_freeze_artifact_id"] != b["original_freeze_artifact_id"]
                     and a["original_freeze_sha256"] != b["original_freeze_sha256"]
                     and b["tag"] == "v0.2.0-alpha.18",
                     "expected distinct original approvals for the predecessor and exact Alpha.18")
    return p


def require_window(first_wall, first_mono, previous_wall, previous_mono, expires, wall, mono):
    expire_ns = expires * 1_000_000_000
    core.require(first_wall <= previous_wall <= wall < expire_ns
                 and first_mono <= previous_mono <= mono and mono - first_mono < expire_ns - first_wall,
                 "original package plan time window changed or expired")


def admin_owned_plan(stream):
    """Independently administered read-only policy file, never a caller-created authority."""
    import msvcrt
    admin_owned_handle(msvcrt.get_osfhandle(stream.fileno()))

def admin_owned_handle(handle, runner_sid=None):
    import ctypes as c
    from ctypes import wintypes as w

    library = c.WinDLL("advapi32", use_last_error=True)
    kernel = c.WinDLL("kernel32", use_last_error=True)
    get = library.GetSecurityInfo
    get.argtypes = [w.HANDLE, c.c_int, w.DWORD, c.POINTER(w.LPVOID), c.POINTER(w.LPVOID),
                    c.POINTER(w.LPVOID), c.POINTER(w.LPVOID), c.POINTER(w.LPVOID)]
    get.restype = w.DWORD
    release = kernel.LocalFree
    release.argtypes = [w.HLOCAL]
    release.restype = w.HLOCAL
    control = library.GetSecurityDescriptorControl
    control.argtypes = [w.LPVOID, c.POINTER(w.WORD), c.POINTER(w.DWORD)]
    control.restype = w.BOOL
    valid_sid = library.IsValidSid
    valid_sid.argtypes, valid_sid.restype = [w.LPVOID], w.BOOL
    known_sid = library.IsWellKnownSid
    known_sid.argtypes, known_sid.restype = [w.LPVOID,c.c_int], w.BOOL
    is_acl = library.IsValidAcl
    is_acl.argtypes, is_acl.restype = [w.LPVOID], w.BOOL
    acl_info = library.GetAclInformation
    acl_info.argtypes, acl_info.restype = [w.LPVOID,w.LPVOID,w.DWORD,c.c_int], w.BOOL
    get_ace = library.GetAce
    get_ace.argtypes, get_ace.restype = [w.LPVOID,w.DWORD,c.POINTER(w.LPVOID)], w.BOOL

    class AclSize(c.Structure):
        _fields_ = [("count",w.DWORD),("used",w.DWORD),("free",w.DWORD)]

    class AllowAce(c.Structure):
        _fields_ = [("kind",c.c_ubyte),("flags",c.c_ubyte),("size",w.WORD),("mask",w.DWORD),("sid_start",w.DWORD)]

    def admin(sid):
        return sid and valid_sid(sid) and (known_sid(sid,22) or known_sid(sid,26))

    convert = library.ConvertSidToStringSidW
    convert.argtypes,convert.restype = [w.LPVOID,c.POINTER(w.LPWSTR)],w.BOOL
    def permitted(sid):
        if admin(sid):
            return True
        if runner_sid is None or not sid or not valid_sid(sid):
            return False
        value = w.LPWSTR()
        if not convert(sid,c.byref(value)):
            return False
        try:
            return value.value == runner_sid
        finally:
            release(c.cast(value,w.HLOCAL))
    owner, acl, desc = (w.LPVOID() for _ in range(3))
    err = get(handle, 1, 5, c.byref(owner), None, c.byref(acl), None, c.byref(desc))
    core.require(err == 0 and bool(desc), "cannot inspect administered pair policy")
    try:
        flags, rev, size = w.WORD(), w.DWORD(), AclSize()
        core.require(permitted(owner) and bool(acl) and is_acl(acl) and
                     control(desc,c.byref(flags),c.byref(rev)) and flags.value & 0x1000
                     and acl_info(acl,c.byref(size),c.sizeof(size),2),
                     "pair plan must have an administrator owner and protected DACL")
        write = 0x10000 | 0x40000 | 0x80000 | 0x02 | 0x04 | 0x10 | 0x40 | 0x100 | 0x10000000 | 0x40000000 | 0x02000000
        for i in range(size.count):
            entry = w.LPVOID()
            core.require(get_ace(acl,i,c.byref(entry)) and bool(entry),"cannot read pair policy ACE")
            ace = AllowAce.from_address(entry.value)
            sid_offset = AllowAce.sid_start.offset
            core.require(ace.kind == 0 and ace.flags == 0 and ace.size >= sid_offset + 8,
                         "unsupported or malformed protected plan ACE")
            sid = entry.value + sid_offset
            sid_size = 8 + 4*c.c_ubyte.from_address(sid+1).value
            core.require(sid_offset+sid_size <= ace.size and (not ace.mask & write or permitted(sid)),
                         "non-administrators can alter protected pair plan")
    finally:
        release(desc)


def plain_read(open_file, name, cap):
    file = open_file(name)
    st = os.fstat(file.fileno())
    core.require(stat.S_ISREG(st.st_mode) and st.st_nlink == 1 and 0 < st.st_size <= cap,
                 "expected one bounded non-aliased evidence file")
    raw = file.read(cap + 1)
    core.require(len(raw) == st.st_size, "held evidence length changed")
    return raw


def original_custody(raw, role, launcher):
    core.require(core.digest(raw) == role["custody_sha256"], "not the independently reviewed custody bytes")
    record = custody.parse(raw, role["product_commit"], role["run_id"])
    core.require(record["source_tree"] == role["product_tree"]
                 and all(record[k] == role[k] for k in ("witness_sha256", "witness_response_sha256", "issuer_policy_sha256")),
                 "native custody no longer describes independently approved original witness")
    custody.require_image(record,launcher)


def hold_member(stack, root, role):
    source = root / "source-witness"
    transport = root / "frozen"
    evidence = stack.enter_context(core.windows_stage(source))[1]
    files = stack.enter_context(core.windows_stage(transport))[1]
    frozen.verify_source(role, plain_read(evidence, "product-commit.object", 256 * 1024),
                         plain_read(evidence, "product-tree.object", 1024 * 1024))
    raw_core = plain_read(files, "core-manifest.json", core.MAX_MANIFEST)
    raw_tools = plain_read(files, "companion-manifest.json", core.MAX_MANIFEST)
    raw_custody = plain_read(files,custody.NAME,custody.MAX)
    shape, inner = core.inventory(raw_core,role["core_manifest_sha256"])
    core.require(shape["commit"] == role["product_commit"] and shape["tag"] == role["tag"],
                 "managed manifest no longer describes approved source and tag")
    original_custody(raw_custody,role,inner["pressense-launcher.exe"])
    tools = enclosure.parse_tools(raw_tools,role["companion_manifest_sha256"],shape,role["core_manifest_sha256"],inner)
    for dirname, entries in (("core",inner),("companions",tools)):
        names, opened = stack.enter_context(core.windows_stage(transport/dirname))
        core.require(sorted(names()) == sorted(entries), "exact held native role set is missing or overlapping")
        for leaf,(size,pin) in entries.items():
            f = opened(leaf)
            core.require(frozen.regular(f,core.MAX_ENTRY) == size,"wrong held native role size")
            core.validate_pe(f)
            core.require(core.sample(f,size)[:2] == (size,pin),"wrong held native role digest")
    return transport,raw_core,raw_tools


def stage_pair(root, policy, expected, output, *, before_stage=None, require_original_archives=False):
    core.require((before_stage is not None) == require_original_archives, "original-archive route incomplete")
    core.require(os.name == "nt", "native Windows NTFS custody required")
    import ctypes as c

    elevated_member = c.WinDLL("shell32", use_last_error=True).IsUserAnAdmin
    elevated_member.argtypes = []
    elevated_member.restype = c.c_int
    core.require(elevated_member() == 0, "pair packager cannot act as its own administrator")
    core.require(all(p.is_absolute() and p.resolve(strict=True) == p and not p.is_symlink()
                     for p in (root,policy,output.parent))
                 and policy.name == PLAN and output.is_absolute() and output.resolve() == output
                 and not output.exists() and not output.is_symlink() and not output.is_relative_to(root)
                 and not policy.is_relative_to(root) and not output.is_relative_to(policy.parent)
                 and not policy.is_relative_to(output), "require fresh private scratch and separate administered inputs")
    with ExitStack() as stack:
        open_policy = stack.enter_context(core.windows_stage(policy.parent))[1]
        plan_file = open_policy(PLAN)
        st = os.fstat(plan_file.fileno())
        core.require(st.st_nlink == 1 and 0 < st.st_size <= 8192, "invalid held plan shape")
        admin_owned_plan(plan_file)
        raw = plan_file.read(8193)
        core.require(len(raw) == st.st_size, "held policy changed")
        origin_mono, origin_wall = time.monotonic_ns(), time.time_ns()
        plan = approved(raw,expected,origin_wall // 1_000_000_000,require_original_archives=require_original_archives)
        last_wall, last_mono = origin_wall, origin_mono

        def current():
            nonlocal last_wall, last_mono
            wall, mono = time.time_ns(), time.monotonic_ns()
            require_window(origin_wall,origin_mono,last_wall,last_mono,plan["expires"],wall,mono)
            last_wall,last_mono = wall,mono
            return wall // 1_000_000_000

        members = {label: hold_member(stack,root/label,plan[label]) for label in POSITIONS}
        if before_stage is not None:
            before_stage(stack,plan)
        current()
        stack.enter_context(core.windows_stage(output.parent))
        with tempfile.TemporaryDirectory(prefix=".reviewed-pair-",dir=output.parent) as temporary:
            result = Path(temporary)/"paired-candidates"
            result.mkdir()
            summary = {"status":"private-unverified-pair-not-enrolled-not-published","reviewed_plan_sha256":expected}
            for label in POSITIONS:
                current()
                member = plan[label]
                transport, raw_core, raw_tools = members[label]
                out = result/label
                out.mkdir()
                stem = f"PresSense-{member['tag']}-windows-x64"
                paired = enclosure.stage(transport/"core",transport/"companions",raw_core,member["core_manifest_sha256"],
                    raw_tools,member["companion_manifest_sha256"],out/(stem+"-first-enrollment.zip"),
                    checked_core_output=out/(stem+"-managed.zip"))
                summary[label]={"commit":member["product_commit"],"tree":member["product_tree"],
                                "original_run_id":member["run_id"],"packages":paired}
            plan_file.seek(0)
            admin_owned_plan(plan_file)
            require_same = approved(plan_file.read(8193),expected,current(),require_original_archives=require_original_archives)
            core.require(require_same == plan and not output.exists(), "original approval changed or expired")
            with (result/"private-pair-evidence.json").open("xb") as receipt:
                receipt.write(canonical(summary))
                receipt.flush()
                os.fsync(receipt.fileno())
            current()
            result.rename(output)
        return summary


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    for name in ("held_pair_root", "independent_pair_policy"):
        cli.add_argument(name,type=Path)
    cli.add_argument("expected_policy_sha256")
    cli.add_argument("fresh_private_output",type=Path)
    a=cli.parse_args()
    try:
        receipt=stage_pair(a.held_pair_root,a.independent_pair_policy,a.expected_policy_sha256,a.fresh_private_output)
        print(canonical(receipt).decode("ascii"))
    except (OSError, ValueError, KeyError, TypeError, zipfile.BadZipFile, zipfile.LargeZipFile):
        cli.exit(1,"Private managed pair refused; no authorized output.\n")


if __name__ == "__main__":
    main()
