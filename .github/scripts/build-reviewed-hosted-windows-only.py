"""Dedicated ephemeral hosted build-only path; no native receipts or signing."""
import argparse
from contextlib import ExitStack
import json
import os
from pathlib import Path
import re
import sys
import tempfile
import time

sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"tools/managed-update"))
import check_commissioned_role_kit as kit
from held_product_projection import hold_projection
import package_reviewed_windows_pair as authority
import package_windows as core
import reviewed_product_build_inputs as build

PLAN = "approved-hosted-build-only.json"
LEAF = "windows-hosted-build-only.json"
CANARY = "presense-windows-hosted-build-only-v1"


def reviewed_plan(raw, expected, now, source, run):
    core.require(0<len(raw)<=8192 and kit.exact_hex(expected,64) and core.digest(raw)==expected,
                 "missing independent hosted build-only approval")
    p=json.loads(raw,object_pairs_hook=core.unique)
    keys={"schema","repo_id","product_commit","product_tree","expires",
          "compiler_projection_sha256","native_link_manifest_sha256","normal_check_companions"}
    core.require(type(p) is dict and set(p)==keys and raw==authority.canonical(p)
                 and p["schema"]==CANARY and type(p["repo_id"]) is int and p["repo_id"]==1480203745
                 and kit.exact_hex(source,40) and type(run) is int and 0<run<10**16
                 and type(p["expires"]) is int and now<p["expires"]<=now+2*3600
                 and all(kit.exact_hex(p[k],width) for k,width in (
                     ("product_commit",40),("product_tree",40),
                     ("compiler_projection_sha256",64),("native_link_manifest_sha256",64))),
                 "incorrect hosted build-only provenance scope")
    build.reviewed_companions(p["normal_check_companions"],())
    return p


def original_environment(env):
    core.require(os.name=="nt" and env.get("RUNNER_ENVIRONMENT")=="github-hosted"
                 and env.get("RUNNER_OS")=="Windows" and env.get("RUNNER_ARCH")=="X64"
                 and env.get("GITHUB_REPOSITORY_ID")=="1480203745"
                 and env.get("GITHUB_REF")=="refs/heads/main" and env.get("GITHUB_REF_PROTECTED")=="true"
                 and env.get("GITHUB_EVENT_NAME")=="workflow_dispatch" and env.get("GITHUB_RUN_ATTEMPT")=="1",
                 "only the approved hosted Main build-only workflow is eligible")
    run=env.get("GITHUB_RUN_ID","")
    core.require(re.fullmatch(r"[1-9][0-9]{0,15}",run),"wrong original run")
    return int(run),env.get("GITHUB_SHA")


def compile_hosted_only(incoming, scratch, archive, independently_expected):
    run,source=original_environment(os.environ)
    core.require(all(x.is_absolute() and x.resolve(strict=True)==x
                     for x in (incoming,scratch,archive.parent))
                 and incoming.parent==scratch.parent==archive.parent and incoming!=scratch
                 and not archive.exists() and not any(scratch.iterdir()),"fresh scoped host scratch required")
    start_wall,start_mono=time.time_ns(),time.monotonic_ns()
    with tempfile.TemporaryDirectory(prefix=".hosted-build-only-",dir=archive.parent) as tmp:
        pending=Path(tmp)/archive.name
        with ExitStack() as stack:
            _, files=stack.enter_context(core.windows_stage(incoming/"approval",
                                                           directory_check=authority.admin_owned_handle, file_check=authority.admin_owned_handle))
            raw=authority.plain_read(files,PLAN,8192)
            p=reviewed_plan(raw,independently_expected,int(time.time()),source,run)
            commit,tree=p["product_commit"],p["product_tree"]
            projection=incoming/"projection"
            stack.enter_context(hold_projection(projection,files,p["compiler_projection_sha256"],commit,tree))
            role=incoming/"role-kit"
            names, opened=stack.enter_context(core.windows_stage(role,directory_check=authority.admin_owned_handle, file_check=authority.admin_owned_handle))
            core.require(set(names())=={kit.LEAF,*kit.ROLES.values()},"exact four separately reviewed native roles required")
            digest=p["native_link_manifest_sha256"]
            pins=kit.reviewed(authority.plain_read(opened,kit.LEAF,4096),digest,commit,tree)
            for name,leaf in kit.ROLES.items():
                image=opened(leaf)
                st=os.fstat(image.fileno())
                core.require(st.st_nlink==1 and 0<st.st_size<=core.MAX_ENTRY,"invalid managed role input")
                core.validate_pe(image)
                core.require(core.sample(image,st.st_size)[:2]==(st.st_size,pins[name]),"role image drift")
            companions=build.reviewed_companions(p["normal_check_companions"],tuple(pins.values()))
            build.hold_companions(stack,incoming/"companions",companions,require_acl=True)
            inputs=build.Inputs(("-DPRESSENSE_BUILD_MANAGED_LAUNCHER=ON","-DPRESSENSE_REQUIRE_NATIVE_PIN_MANIFEST=ON",
                            "-DPRESSENSE_NATIVE_PIN_MANIFEST="+(role/kit.LEAF).as_posix(),
                            "-DPRESSENSE_NATIVE_PIN_MANIFEST_SHA256="+digest,
                            "-DPRESSENSE_NATIVE_PIN_SOURCE_COMMIT="+commit,"-DPRESSENSE_NATIVE_PIN_SOURCE_TREE="+tree),
                            ":".join(pins[k] for k in kit.ROLES),
                            tuple((f"PRESSENSE_UPDATE_{r.upper()}_SHA256",companions[n])
                                  for n,r in build.COMPANIONS.items()))
            locations=build._compile_held(projection,scratch,inputs)
            with build.hold_compiled_outputs(locations) as images:
                core.require(set(images)==set(core.FILES) and int(time.time())<p["expires"],
                             "compiled hosted output does not match reviewed scope")
                from zipfile import ZipFile, ZIP_STORED
                subject=dict(schema=CANARY,run=run,attempt=1,workflow_source=source,product_commit=commit,
                             product_tree=tree,input_policy_sha256=independently_expected,
                             outputs={n:[s,h] for n,(_,s,h) in images.items()})
                with ZipFile(pending,"x",compression=ZIP_STORED,allowZip64=False) as z:
                    z.writestr(LEAF,authority.canonical(subject))
                    for n,(f,s,h) in images.items():
                        with z.open(n,"w") as out:
                            core.require(core.sample(f,s,out)[:2]==(s,h),"held hosted output changed")
        authority.require_window(start_wall,start_mono,start_wall,start_mono,p["expires"],
                                 time.time_ns(),time.monotonic_ns())
        pending.rename(archive)  # Windows rename refuses to overwrite an existing leaf.

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    for name in ("inputs","scratch","archive"):
        p.add_argument(name,type=Path)
    a=p.parse_args()
    try:
        compile_hosted_only(a.inputs,a.scratch,a.archive,os.environ.get("PS_HOSTED_BUILD_ONLY_PLAN_SHA256"))
    except (ValueError,OSError) as exc:
        p.exit(1,f"Hosted build-only refused: {exc}\n")
