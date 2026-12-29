"""Protected stock FIRST package adapter. No sign, release, or upload operations."""
import ctypes
import json
from dataclasses import dataclass
from contextlib import ExitStack
from pathlib import Path
import os
import re

import stat
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools" / "managed-update"))
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools" / "update-verifier"))
from stock_stage_original_scope import BASE, NATIVE, obtain
import package_windows as core
import package_windows_first_enrollment as first
import launcher_custody as custody
from importlib import import_module

index = import_module("build-update-index")
freeze = import_module("stage-managed-windows-frozen")

REPO = "JediRhymeTrix/PresSense"
REPO_ID = "1480203745"
WORKFLOW = REPO + "/.github/workflows/release.yml@refs/heads/main"

@dataclass(frozen=True)
class ApprovedStage:
    source_commit: str
    source_tree: str
    tag: str
    workflow_run: int
    build_run: int
    runner_environment: str
    protected_environment_id: int
    protected_workflow_id: int
    core_manifest: str
    companion_manifest: str
    launcher_custody: str
    portable_manifest: str
    native_frozen: Path
    portable_artifact_id: int
    expires: int

def original_scope(env):
    return obtain(env,ApprovedStage)

def authorized(scope, env):
    return (
        isinstance(scope, ApprovedStage)
        and all(re.fullmatch(r"[0-9a-f]{40}", v) and v != "0" * 40 for v in (scope.source_commit, scope.source_tree))
        and all(core.HASH.fullmatch(v) and v != "0" * 64 for v in
                (scope.core_manifest, scope.companion_manifest, scope.launcher_custody, scope.portable_manifest))
        and len({scope.core_manifest, scope.companion_manifest, scope.launcher_custody, scope.portable_manifest}) == 4
        and freeze.ALPHA.fullmatch(scope.tag)
        and all(type(n) is int and 0 < n < 10**16 for n in (scope.workflow_run, scope.build_run, scope.protected_environment_id, scope.protected_workflow_id, scope.portable_artifact_id))
        and scope.protected_workflow_id == 438364100
        and scope.native_frozen == BASE/str(scope.workflow_run)/NATIVE
        and type(scope.expires) is int and time.time()<scope.expires
        and scope.runner_environment == "github-hosted"
        and all(env.get(k) == v for k, v in {
            "GITHUB_REPOSITORY": REPO, "GITHUB_REPOSITORY_ID": REPO_ID,
            "GITHUB_WORKFLOW_REF": WORKFLOW, "GITHUB_WORKFLOW_SHA": scope.source_commit,
            "GITHUB_SHA": scope.source_commit, "GITHUB_REF": "refs/heads/main",
            "GITHUB_REF_PROTECTED": "true", "GITHUB_EVENT_NAME": "workflow_dispatch",
            "GITHUB_RUN_ATTEMPT": "1", "GITHUB_RUN_ID": str(scope.workflow_run),
            "RUNNER_ENVIRONMENT": scope.runner_environment,
        }.items())
    )

def read_exact(path, limit, expected):
    before = path.lstat()
    core.require(stat.S_ISREG(before.st_mode) and before.st_nlink == 1 and 0 < before.st_size <= limit,
                 "expected bounded unaliased transport record")
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as stream:
        core.require(os.path.samestat(before, os.fstat(stream.fileno())), "transport record changed")
        raw = stream.read(limit + 1)
    core.require(len(raw) == before.st_size and core.digest(raw) == expected, "unreviewed transport record")
    return raw

def place_once(directory, destination):
    flags = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
    source = os.open(directory.parent, flags)
    try:
        parent = os.open(destination.parent, flags)
        try:
            rename = ctypes.CDLL(None, use_errno=True).renameat2
            rename.argtypes = (ctypes.c_int, ctypes.c_char_p, ctypes.c_int, ctypes.c_char_p, ctypes.c_uint)
            rename.restype = ctypes.c_int
            if rename(source, os.fsencode(directory.name), parent, os.fsencode(destination.name), 1):
                code = ctypes.get_errno()
                raise OSError(code, os.strerror(code), destination)
        finally:
            os.close(parent)
    finally:
        os.close(source)

def portable_inventory(desktops, scope):
    raw = read_exact(desktops / "portable-manifest.json", core.MAX_MANIFEST, scope.portable_manifest)
    data = json.loads(raw, object_pairs_hook=core.unique)
    leaves = {f"PresSense-{scope.tag}-{suffix}" for suffix in index.ASSETS.values()}
    core.require(type(data) is dict and set(data) == {"schema", "source", "tree", "tag", "build_run", "assets"}
                 and type(data["schema"]) is int and data["schema"] == 1
                 and data["source"] == scope.source_commit and data["tree"] == scope.source_tree
                 and data["tag"] == scope.tag and type(data["build_run"]) is int
                 and data["build_run"] == scope.build_run and type(data["assets"]) is dict
                 and set(data["assets"]) == leaves, "portable manifest does not prove the exact original inventory")
    expected = {}
    for leaf, row in data["assets"].items():
        core.require(type(row) is dict and set(row) == {"sha256", "size"}
                     and isinstance(row["sha256"], str) and core.HASH.fullmatch(row["sha256"])
                     and row["sha256"] != "0" * 64 and type(row["size"]) is int
                     and 0 < row["size"] <= index.MAX, "invalid reviewed portable bytes")
        expected[leaf] = (row["size"], row["sha256"])
    return expected


def native_manifests(scope):
    transport=scope.native_frozen
    core.require(os.statvfs(transport).f_flag&os.ST_RDONLY, "native adapter requires independent read-only custody")
    core.require({p.name for p in transport.iterdir()} ==
                 {"core", "companions", "core-manifest.json", "companion-manifest.json", custody.NAME},
                 "stock FIRST requires the exact frozen transport")
    raw_core = read_exact(transport / "core-manifest.json", core.MAX_MANIFEST, scope.core_manifest)
    raw_tools = read_exact(transport / "companion-manifest.json", core.MAX_MANIFEST, scope.companion_manifest)
    raw_custody = read_exact(transport / custody.NAME, custody.MAX, scope.launcher_custody)
    proof = custody.parse(raw_custody, scope.source_commit, scope.build_run)
    plan, roles = core.inventory(raw_core, scope.core_manifest)
    core.require(proof["source_tree"] == scope.source_tree and plan["commit"] == scope.source_commit
                 and plan["tag"] == scope.tag, "frozen source tree, commit or tag does not match approval")
    custody.require_image(proof, roles["pressense-launcher.exe"])
    tools=first.parse_tools(raw_tools,scope.companion_manifest,plan,scope.core_manifest,roles)
    return raw_core,raw_tools,roles,tools


def verify_held_inputs(scope,env,desktops):
    core.require(env.get("GITHUB_JOB")=="stock-first-preflight" and authorized(scope,env),
                 "requires exact read-only stock preflight")
    root=Path(env["RUNNER_TEMP"])
    core.require(root.is_absolute() and root.resolve(strict=True)==root
                 and desktops==root/"stock-preflight-portables" and desktops.resolve(strict=True)==desktops,
                 "requires originally downloaded preflight portables")
    _,_,roles,tools=native_manifests(scope)
    portables=portable_inventory(desktops,scope)
    with ExitStack() as stack:
        for directory,inventory,extra,pe in ((scope.native_frozen/"core",roles,set(),True),
                                              (scope.native_frozen/"companions",tools,set(),True),
                                              (desktops,portables,{"portable-manifest.json"},False)):
            names,opened=stack.enter_context(core.posix_stage(directory))
            core.require(set(names())==set(inventory)|extra,"wrong original preflight inventory")
            for name,(size,sha) in inventory.items():
                f=opened(name)
                info=os.fstat(f.fileno())
                core.require(stat.S_ISREG(info.st_mode) and info.st_nlink==1 and info.st_size==size,
                             "wrong original preflight file")
                if pe:
                    core.validate_pe(f)
                core.require(core.sample(f,size)[:2]==(size,sha),"wrong original preflight bytes")
            core.require(set(names())==set(inventory)|extra,"original preflight inventory drift")
        core.require(authorized(scope,env),"original preflight expired")


def stage_protected(scope, env, desktops, output):
    core.require(env.get("GITHUB_JOB")=="managed-alpha-provenance" and authorized(scope, env),
                 "stock FIRST protected scope is not provisioned")
    core.require(sys.platform.startswith("linux"), "requires protected Linux package runner")
    transport, desktops, output = scope.native_frozen, Path(desktops), Path(output)
    core.require(all(p.is_absolute() and p == p.resolve() for p in (transport, desktops, output))
                 and not output.exists() and output.parent.is_dir(), "fixed fresh absolute stage paths required")
    roots = (transport, desktops, output)
    core.require(not any(a.is_relative_to(b) for a in roots for b in roots if a is not b),
                 "transport, release assets and staged output must be disjoint")
    raw_core,raw_tools,_,_=native_manifests(scope)
    with tempfile.TemporaryDirectory(prefix=".stock-first-", dir=output.parent) as tmp:
        stage = Path(tmp) / "assets"
        stage.mkdir()
        prefix = f"PresSense-{scope.tag}-windows-x64-"
        managed = stage / (prefix + "managed.zip")
        envelope = stage / (prefix + "first-enrollment.zip")
        result = first.stage(transport / "core", transport / "companions", raw_core, scope.core_manifest,
                             raw_tools, scope.companion_manifest, envelope, checked_core_output=managed)
        expected_portables = portable_inventory(desktops, scope)
        with core.posix_stage(desktops) as (names, opened):
            leaves = {*expected_portables, "portable-manifest.json"}
            core.require(set(names()) == leaves, "unexpected portable inventory")
            for leaf, expected in expected_portables.items():
                with opened(leaf) as image, (stage / leaf).open("xb") as dst:
                    info = os.fstat(image.fileno())
                    core.require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1 and info.st_size == expected[0]
                                 and core.sample(image, expected[0], dst)[:2] == expected, "portable bytes differ from review")
            core.require(set(names()) == leaves, "portable inventory changed")
        raw_index = index.build(stage, scope.tag, scope.source_commit, managed=True)
        with (stage / "update-index.json").open("xb") as dst:
            dst.write(raw_index)
        core.require(authorized(scope,env) and not output.exists() and not output.is_symlink(),
                     "refusing to settle expired or replaced stage")
        place_once(stage, output)
    return {"commit": scope.source_commit, "tag": scope.tag, "managed": result["core"],
            "archive_sha256": result["envelope_sha256"], "archive_size": result["envelope_size"],
            "index_sha256": core.digest(raw_index)}

if __name__ == "__main__":
    import argparse
    import json
    parser = argparse.ArgumentParser(description=__doc__)
    try:
        scope = original_scope(os.environ)
    except (ValueError,OSError):
        parser.exit(1, "Stock FIRST protected original scope is not approved.\n")
    if not authorized(scope, os.environ):
        parser.exit(1, "Stock FIRST protected scope does not match current job.\n")
    if sys.argv[1:] == ["--check-original-scope"]:
        sys.exit(0)
    if len(sys.argv)==3 and sys.argv[1]=="--verify-held-preflight":
        verify_held_inputs(scope,os.environ,Path(sys.argv[2]))
        print("Verified hosted original portables and separate held native stock files; no publication or install.")
        sys.exit(0)
    if os.environ.get("GITHUB_JOB")=="stock-first-preflight" and sys.argv[1:] != ["--approved-artifact-ids"]:
        parser.exit(1,"Stock proof preflight cannot stage release files.\n")
    if sys.argv[1:] == ["--approved-artifact-ids"]:
        with open(os.environ["GITHUB_OUTPUT"], "a", encoding="ascii") as out:
            for key, number in (("portable_artifact_id", scope.portable_artifact_id),
                                ("build_run_id", scope.build_run)):
                print(f"{key}={number}", file=out)
        sys.exit(0)
    for name in ("desktops", "output"):
        parser.add_argument(name)
    args = parser.parse_args()
    print(json.dumps(stage_protected(scope, os.environ, args.desktops, args.output),
                     sort_keys=True))
