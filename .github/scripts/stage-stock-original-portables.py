"""Retain the three already-built original stock portables without signing or release."""
import json
import os
from pathlib import Path
import re
import runpy
import stat
import subprocess
import sys
import tempfile
import tomllib

SCRIPTS=Path(__file__).resolve().parent
ROOT=SCRIPTS.parents[1]
sys.path.insert(0,str(ROOT/"tools/managed-update"))
import package_windows as core

TAG="v0.1.999-alpha.1"
WORKFLOW="JediRhymeTrix/PresSense/.github/workflows/managed-windows-build.yml@refs/heads/main"
FILES={"linux":"linux-x64.tar.gz","macos":"macos-arm64.tar.gz","windows":"windows-x64.zip"}
MAX=128*1024*1024


def retained_portables(inputs,destination,source,tree,run,place_once):
    with tempfile.TemporaryDirectory(prefix=".stock-original-portables-",dir=destination.parent) as scratch:
        held=Path(scratch)/"portables"
        held.mkdir(mode=0o700)
        assets={}
        for role,suffix in FILES.items():
            leaf=f"PresSense-{suffix}"
            name=f"PresSense-{TAG}-{suffix}"
            with core.posix_stage(inputs/role) as (names,opened):
                exact=set(names())
                core.require(leaf in exact and exact<={leaf,"UI-PREVIEW-SHA256SUMS.txt"},
                             "unexpected original desktop artifact members")
                raw=opened(leaf)
                st=os.fstat(raw.fileno())
                core.require(stat.S_ISREG(st.st_mode) and st.st_nlink==1 and 0<st.st_size<=MAX,
                             "wrong original desktop archive")
                with (held/name).open("xb") as out:
                    size,sha,_=core.sample(raw,st.st_size,out)
                core.require(size==st.st_size and set(names())==exact,"original desktop archive drift")
                assets[name]=dict(size=size,sha256=sha)
        body=dict(schema=1,source=source,tree=tree,tag=TAG,build_run=run,assets=assets)
        with (held/"portable-manifest.json").open("xb") as out:
            out.write(json.dumps(body,sort_keys=True,separators=(",",":")).encode("ascii"))
        place_once(held,destination)


def main(env):
    source=env.get("GITHUB_SHA","")
    run=env.get("GITHUB_RUN_ID","")
    core.require(sys.platform=="linux" and env.get("GITHUB_WORKFLOW_REF")==WORKFLOW
                 and env.get("GITHUB_REPOSITORY_ID")=="1480203745" and env.get("GITHUB_JOB")=="stock-portables"
                 and env.get("GITHUB_REF_PROTECTED")=="true" and env.get("GITHUB_REF")=="refs/heads/main"
                 and env.get("GITHUB_WORKFLOW_SHA")==source and env.get("GITHUB_EVENT_NAME")=="workflow_dispatch"
                 and env.get("GITHUB_RUN_ATTEMPT")=="1" and env.get("GITHUB_ACTOR_ID")=="41898282"
                 and env.get("RUNNER_ENVIRONMENT")=="github-hosted" and env.get("APPROVED_STOCK_TAG")==TAG
                 and re.fullmatch(r"[1-9][0-9]{0,15}",run) and re.fullmatch(r"[a-f0-9]{40}",source),
                 "wrong original protected stock portable role")
    r=subprocess.run(["git","rev-parse","HEAD","HEAD^{tree}"],cwd=ROOT,check=True,capture_output=True,
                     timeout=10,text=True)
    commit,tree=r.stdout.splitlines()
    core.require(commit==source and re.fullmatch(r"[a-f0-9]{40}",tree)
                 and TAG=="v"+tomllib.loads((ROOT/"desktop/Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
                 and f"## {TAG}\n" in (ROOT/"CHANGELOG.md").read_text(encoding="utf-8"),"wrong stock version/source")
    temp=Path(env["RUNNER_TEMP"])
    inputs=temp/"stock-original-portable-input"
    stage=temp/"stock-original-portables"
    core.require(temp.is_absolute() and temp.resolve(strict=True)==temp and inputs.resolve(strict=True)==inputs
                 and {e.name for e in inputs.iterdir()}==set(FILES) and not stage.exists(),
                 "wrong fresh hosted portable input scope")
    place=runpy.run_path(str(SCRIPTS/"stage-protected-stock-first.py"))["place_once"]
    retained_portables(inputs,stage,source,tree,int(run),place)


if __name__=="__main__":
    try:
        main(os.environ)
    except Exception:
        raise SystemExit(1)
