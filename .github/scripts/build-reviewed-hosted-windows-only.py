"""Dedicated ephemeral hosted build-only path; no native receipts or signing."""
import argparse
from contextlib import ExitStack
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time

sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"tools/managed-update"))
import check_commissioned_role_kit as kit
from held_product_projection import hold_projection
import package_reviewed_windows_pair as authority
import package_windows as core
import reviewed_product_build_inputs as build
sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"tools/update-verifier"))
from stock_same_run_native_provider import LIMIT, PROJECTED_PROVIDER, HeldStockNativeRoleKit, exact_isolated_job, module_from_bytes

PLAN = "approved-hosted-build-only.json"
LEAF = "windows-hosted-build-only.json"
CANARY = "presense-windows-hosted-build-only-v1"
STOCK_WORKFLOW = "JediRhymeTrix/PresSense/.github/workflows/managed-windows-build.yml@refs/heads/main"
STOCK_TAG = "v0.1.999-alpha.1"


def reviewed_input_plan(raw, expected, now):
    core.require(0<len(raw)<=8192 and kit.exact_hex(expected,64) and core.digest(raw)==expected,
                 "missing independent hosted build-only approval")
    p=json.loads(raw,object_pairs_hook=core.unique)
    keys={"schema","repo_id","product_commit","product_tree","expires",
          "compiler_projection_sha256","native_link_manifest_sha256","normal_check_companions"}
    core.require(type(p) is dict and set(p)==keys and raw==authority.canonical(p)
                 and p["schema"]==CANARY and type(p["repo_id"]) is int and p["repo_id"]==1480203745
                 and type(p["expires"]) is int and now<p["expires"]<=now+2*3600
                 and all(kit.exact_hex(p[k],width) for k,width in (
                     ("product_commit",40),("product_tree",40),
                     ("compiler_projection_sha256",64),("native_link_manifest_sha256",64))),
                 "incorrect hosted build-only provenance scope")
    build.reviewed_companions(p["normal_check_companions"],())
    return p



def reviewed_compiler_scope(raw, expected, env, now):
    p=reviewed_input_plan(raw,expected,now)
    projection=env.get("PS_HOSTED_TOOLCHAIN_SHA256")
    expires=env.get("PS_HOSTED_ORIGINAL_CUTOFF","")
    core.require(kit.exact_hex(projection,64) and p["compiler_projection_sha256"]==projection
                 and p["product_commit"]==env.get("PS_HOSTED_PRODUCT_COMMIT")
                 and p["product_tree"]==env.get("PS_HOSTED_PRODUCT_TREE")
                 and re.fullmatch(r"[1-9][0-9]{9}",expires) and now<int(expires)<=now+3600,
                 "held compiler policy differs from exact approved original scope")
    return p,min(p["expires"],int(expires))


def original_environment(env):
    core.require(os.name=="nt" and env.get("RUNNER_ENVIRONMENT")=="github-hosted"
                 and env.get("RUNNER_OS")=="Windows" and env.get("RUNNER_ARCH")=="X64"
                 and env.get("GITHUB_REPOSITORY_ID")=="1480203745"
                 and env.get("GITHUB_REF")=="refs/heads/main" and env.get("GITHUB_REF_PROTECTED")=="true"
                 and env.get("GITHUB_EVENT_NAME")=="workflow_dispatch" and env.get("GITHUB_RUN_ATTEMPT")=="1",
                 "only the approved hosted Main build-only workflow is eligible")
    run=env.get("GITHUB_RUN_ID","")
    core.require(re.fullmatch(r"[1-9][0-9]{0,15}",run) and kit.exact_hex(env.get("GITHUB_SHA"),40),
                 "wrong original run")
    return int(run),env.get("GITHUB_SHA")


def stock_core_manifest(images,tag,source):
    """Project measured held compiler outputs, not native custody or a signer."""
    core.require(tag==STOCK_TAG and kit.exact_hex(source,40) and set(images)==set(core.FILES),
                 "wrong exact stock compiler output scope")
    entries=[]
    for name,role in sorted(core.FILES.items()):
        f,size,sha=images[name]
        core.require(type(size) is int and 0<size<=core.MAX_ENTRY and kit.exact_hex(sha,64)
                     and core.sample(f,size)[:2]==(size,sha),"stock compiler output changed while held")
        entries.append(dict(name=name,role=role,size=size,sha256=sha))
    raw=(json.dumps(dict(schema=1,format=core.FORMAT,target=core.TARGET,flavor=core.FLAVOR,tag=tag,
                         commit=source,entries=entries),sort_keys=True,separators=(",",":"))+"\n").encode("ascii")
    core.inventory(raw,core.digest(raw))
    return raw


def _compile_stock_check_companions(projection,scratch,remaining):
    """Actual ordinary Go roles, from the same protected and held source."""
    go=projection/"go/bin/go.exe"
    modules=projection/"go-mod-cache"
    native=Path(os.environ["SystemRoot"])
    core.require(go.is_file() and modules.is_dir(),"same-run held Go toolchain/material absent")
    with go.open("rb") as tool:
        core.validate_pe(tool)
    out=scratch/"stock-check-companions"
    out.mkdir()
    env=dict(SystemRoot=str(native),WINDIR=str(native),PATH=str(native/"System32"),TEMP=str(out),TMP=str(out),
             GOROOT=str(projection/"go"),GOMODCACHE=str(modules),GOCACHE=str(out/"go-build"),
             GOPATH=str(out/"go-home"),GOENV="off",GOWORK="off",GOFLAGS="",GOTOOLCHAIN="local",
             GOPROXY="off",GOSUMDB="off",CGO_ENABLED="0",GOOS="windows",GOARCH="amd64",GOAMD64="v1")
    def invoke(source,*cmd):
        remains=remaining()
        core.require(remains>0,"same-run stock compiler original expired")
        return subprocess.run([str(go),*cmd],cwd=source,env=env,check=True,timeout=min(180,remains),
                              stdout=subprocess.PIPE,stderr=subprocess.PIPE).stdout
    checkout=projection/"source/tools"
    core.require(invoke(checkout/"update-verifier","version").strip()==b"go version go1.27.3 windows/amd64",
                 "wrong independently pinned Go toolchain")
    produced={}
    for name,role in build.COMPANIONS.items():
        source=checkout/("update-"+role)
        output=out/name
        invoke(source,"mod","verify")
        # The ordinary companions receive no private tags, linker pins, or GH credentials.
        invoke(source,"build","-mod=readonly","-trimpath","-buildvcs=false","-ldflags","-s -w","-o",str(output),".")
        produced[name]=output
    return produced


def _prepare_stock_native(projected,sha,root,work,run,source,tree,role_manifest,cutoff):
    """Run only the exact reviewed native provider held from protected source C."""
    core.require(kit.exact_hex(sha,64) and PROJECTED_PROVIDER in projected,"no independent same-run native stock producer")
    with projected[PROJECTED_PROVIDER]() as f:
        raw=f.read(LIMIT+1)
    env=module_from_bytes(raw,sha,root/"projection"/PROJECTED_PROVIDER)
    # This provider is an independently reviewed, source-pinned holder; it
    # must keep original native authority and all measured role handles alive.
    # No filepath, uploaded zip, caller receipt or absent-source fallback exists.
    entry=getattr(env,"hold_original_stock_role_kit",None)
    core.require(callable(entry),"reviewed native stock producer has no held entry")
    return entry(root=root,work=work,source=source,tree=tree,run=run,manifest_sha256=role_manifest,cutoff=cutoff)


def compile_hosted_only(incoming, scratch, archive, independently_expected, *, stock_tag=None):
    run,source=original_environment(os.environ)
    if stock_tag is not None:
        core.require(stock_tag==STOCK_TAG and os.environ.get("GITHUB_WORKFLOW_REF")==STOCK_WORKFLOW
                     and os.environ.get("GITHUB_REPOSITORY")=="JediRhymeTrix/PresSense"
                     and os.environ.get("GITHUB_JOB")=="frozen-windows"
                     and os.environ.get("GITHUB_ACTOR_ID")=="41898282"
                     and os.environ.get("GITHUB_WORKFLOW_SHA")==source
                     and archive.name=="core-manifest.json","wrong stock-only compiler producer")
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
            p,cutoff=reviewed_compiler_scope(raw,independently_expected,os.environ,int(time.time()))
            commit,tree=p["product_commit"],p["product_tree"]
            if stock_tag is not None:
                core.require(commit==source,"stock build must compile its exact protected source")
            projection=incoming/"projection"
            projection_digest=p["compiler_projection_sha256"]
            projected=stack.enter_context(hold_projection(projection,files,projection_digest,commit,tree,
                                                           stock_go=stock_tag is not None))
            digest=p["native_link_manifest_sha256"]
            role=incoming/"role-kit"
            if stock_tag is not None:
                core.require(not role.exists() and not (incoming/"companions").exists(),
                             "prebuilt stock role inputs are not accepted")
                held_native=stack.enter_context(_prepare_stock_native(projected,os.environ.get("PS_STOCK_NATIVE_PREPARE_SHA256"),
                              incoming,scratch,run,commit,tree,digest,cutoff))
                role=scratch/"same-run-native-role-kit"
                core.require(type(held_native) is HeldStockNativeRoleKit and held_native.directory==role and role.resolve(strict=True)==role
                             and (held_native.run,held_native.source,held_native.tree,held_native.manifest_sha256)==(run,commit,tree,digest)
                             and exact_isolated_job(held_native),
                             "the native producer did not return this original's private role root")
            names, opened=stack.enter_context(core.windows_stage(role,directory_check=authority.admin_owned_handle,file_check=authority.admin_owned_handle))
            core.require(set(names())=={kit.LEAF,*kit.ROLES.values()},"exact four independently prepared native roles required")
            pins=kit.reviewed(authority.plain_read(opened,kit.LEAF,4096),digest,commit,tree)
            for name,leaf in kit.ROLES.items():
                image=opened(leaf)
                st=os.fstat(image.fileno())
                core.require(st.st_nlink==1 and 0<st.st_size<=core.MAX_ENTRY,"invalid managed role input")
                core.validate_pe(image)
                core.require(core.sample(image,st.st_size)[:2]==(st.st_size,pins[name]),"role image drift")
            def remaining():
                core.require(stock_tag is None or exact_isolated_job(held_native),"original stock build Job no longer exclusive")
                wall,mono=time.time_ns(),time.monotonic_ns()
                authority.require_window(start_wall,start_mono,start_wall,start_mono,cutoff,wall,mono)
                return min(cutoff*10**9-wall,cutoff*10**9-start_wall-(mono-start_mono))/10**9
            companions=build.reviewed_companions(p["normal_check_companions"],tuple(pins.values()))
            if stock_tag is not None:
                local=stack.enter_context(build.hold_compiled_outputs(_compile_stock_check_companions(projection,scratch,remaining)))
                core.require({n:row[2] for n,row in local.items()}==companions,
                             "same-run ordinary companion bytes differ from independently reviewed pins")
            else:
                build.hold_companions(stack,incoming/"companions",companions,require_acl=True)
            inputs=build.Inputs(("-DPRESSENSE_BUILD_MANAGED_LAUNCHER=ON","-DPRESSENSE_REQUIRE_NATIVE_PIN_MANIFEST=ON",
                            "-DPRESSENSE_NATIVE_PIN_MANIFEST="+(role/kit.LEAF).as_posix(),
                            "-DPRESSENSE_NATIVE_PIN_MANIFEST_SHA256="+digest,
                            "-DPRESSENSE_NATIVE_PIN_SOURCE_COMMIT="+commit,"-DPRESSENSE_NATIVE_PIN_SOURCE_TREE="+tree),
                            ":".join(pins[k] for k in kit.ROLES),
                            tuple((f"PRESSENSE_UPDATE_{r.upper()}_SHA256",companions[n])
                                  for n,r in build.COMPANIONS.items()))
            authority.require_window(start_wall,start_mono,start_wall,start_mono,cutoff,
                                     time.time_ns(),time.monotonic_ns())
            locations=build._compile_held(projection,scratch,inputs,remaining=remaining if stock_tag is not None else None)
            if stock_tag is not None:
                remaining()
            with build.hold_compiled_outputs(locations) as images:
                core.require(set(images)==set(core.FILES) and int(time.time())<cutoff,
                             "compiled hosted output does not match reviewed scope")
                if stock_tag is not None:
                    with pending.open("xb") as out:
                        out.write(stock_core_manifest(images,stock_tag,source))
                else:
                    from zipfile import ZipFile, ZIP_STORED
                    subject=dict(schema=CANARY,run=run,attempt=1,workflow_source=source,product_commit=commit,
                                 product_tree=tree,input_policy_sha256=independently_expected,toolchain_sha256=projection_digest,
                                 outputs={n:[s,h] for n,(_,s,h) in images.items()})
                    with ZipFile(pending,"x",compression=ZIP_STORED,allowZip64=False) as z:
                        z.writestr(LEAF,authority.canonical(subject))
                        for n,(f,s,h) in images.items():
                            with z.open(n,"w") as out:
                                core.require(core.sample(f,s,out)[:2]==(s,h),"held hosted output changed")
        authority.require_window(start_wall,start_mono,start_wall,start_mono,cutoff,
                                 time.time_ns(),time.monotonic_ns())
        pending.rename(archive)  # Windows rename refuses to overwrite an existing leaf.

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    for name in ("inputs","scratch","archive"):
        p.add_argument(name,type=Path)
    p.add_argument("--stock-tag")
    a=p.parse_args()
    try:
        compile_hosted_only(a.inputs,a.scratch,a.archive,os.environ.get("PS_HOSTED_BUILD_ONLY_PLAN_SHA256"),
                            stock_tag=a.stock_tag)
    except (ValueError,OSError) as exc:
        p.exit(1,f"Hosted build-only refused: {exc}\n")
