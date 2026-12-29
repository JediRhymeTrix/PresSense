"""Admit only the distinct stock compiler role through its original owner approval."""
import io
import os
from pathlib import Path
import re
import runpy
import sys
import tomllib
from datetime import datetime, timezone
from zipfile import ZipFile


sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"tools/update-verifier"))
from hosted_owner_original import StockSameRunPlan, stock_same_run_scope

base=runpy.run_path(str(Path(__file__).with_name("observe-hosted-windows-build-only.py")))
BUILD=".github/workflows/managed-windows-build.yml"
KICKOFF=".github/workflows/managed-windows-build-kickoff.yml"
TAG="v0.1.999-alpha.1"
PLAN="presense-stock-hosted-same-run-plan-v1"
WITNESS="presense-stock-hosted-original-witness-v1"
OWNER_REVIEW="presense-stock-hosted-same-run-v1"
WRAP_PLAN="presense-stock-hosted-original-plan"
WRAP_WITNESS="presense-stock-hosted-original-witness"


def read_original_leaf(read,ident,outer,kickoff,source,name,leaf):
    need=base["require"]
    endpoint=f"/actions/artifacts/{ident}"
    metadata=read(endpoint)
    anchor=metadata.get("workflow_run") or {}
    n=metadata.get("size_in_bytes")
    need(metadata.get("id")==ident and metadata.get("name")==name and metadata.get("expired") is False
         and metadata.get("digest")=="sha256:"+outer and type(n) is int and 0<n<=base["MAX_WITNESS"]
         and anchor.get("id")==kickoff and anchor.get("head_sha")==source and anchor.get("head_branch")=="main"
         and anchor.get("repository_id")==anchor.get("head_repository_id")==base["REPO_ID"],"wrong stock carrier")
    raw=read(endpoint+"/zip",True)
    need(len(raw)==n and base["sha"](raw)==outer,"stock original ZIP differs")
    with ZipFile(io.BytesIO(raw)) as z:
        rows=z.infolist()
        need(len(rows)==1 and rows[0].filename==leaf and base["plain_leaf"](rows[0])
             and 0<rows[0].file_size<=8192 and not rows[0].flag_bits&1,"wrong stock original leaf")
        body=z.read(rows[0])
    need(read(endpoint)==metadata,"stock carrier changed during review")
    return body


def observe_stock(read,env,now):
    need=base["require"]
    source=env.get("GITHUB_SHA")
    run=env.get("GITHUB_RUN_ID","")
    kickoff=env.get("APPROVED_STOCK_KICKOFF_ID","")
    need((env.get("GITHUB_REPOSITORY"),env.get("GITHUB_REPOSITORY_ID"),env.get("GITHUB_ACTOR_ID"),
          env.get("GITHUB_REF"),env.get("GITHUB_REF_PROTECTED"),env.get("GITHUB_EVENT_NAME"),
          env.get("GITHUB_RUN_ATTEMPT"),env.get("GITHUB_JOB"),env.get("RUNNER_ENVIRONMENT"),
          env.get("RUNNER_OS"),env.get("RUNNER_ARCH"),env.get("APPROVED_STOCK_TAG"))==
         (base["REPO"],str(base["REPO_ID"]),str(base["BOT"]),"refs/heads/main","true","workflow_dispatch",
          "1","frozen-windows","github-hosted","Windows","X64",TAG)
         and env.get("GITHUB_WORKFLOW_REF")==f'{base["REPO"]}/{BUILD}@refs/heads/main'
         and source==env.get("GITHUB_WORKFLOW_SHA") and base["pin"](source,40)
         and all(re.fullmatch(r"[1-9][0-9]{0,18}",s) for s in (run,kickoff)) and run!=kickoff,
         "wrong exact protected stock Windows producer")
    run,kickoff=map(int,(run,kickoff))
    review=base["environment"](read,run)
    comment=review.get("comment")
    match=re.fullmatch(rf"{OWNER_REVIEW} artifact=([1-9][0-9]{{0,18}}) outer=([a-f0-9]{{64}}) plan=([a-f0-9]{{64}})",
                       comment) if type(comment) is str and len(comment)<=256 else None
    need(match is not None,"owner has not approved the exact stock plan")
    ident,outer,sha=int(match[1]),match[2],match[3]
    raw=read_original_leaf(read,ident,outer,kickoff,source,f"{WRAP_PLAN}-{run}",PLAN+".json")
    scope=stock_same_run_scope(raw,sha,PLAN,StockSameRunPlan,now())
    need((scope.original_run,scope.owner_kickoff,scope.product_commit)==(run,kickoff,source) and ident!=scope.witness_artifact,
         "stock product differs from protected C")
    base["registered"](read,scope.kickoff_workflow,KICKOFF,source,scope.kickoff_workflow_blob)
    base["registered"](read,scope.build_workflow,BUILD,source,scope.build_workflow_blob)
    head=read("/branches/main")
    commit=read(f"/git/commits/{source}")
    need(head.get("protected") is True and (head.get("commit") or {}).get("sha")==source
         and commit.get("sha")==source and (commit.get("tree") or {}).get("sha")==scope.product_tree,
         "protected stock Main advanced or source tree differs")
    root=Path(__file__).resolve().parents[2]
    version=tomllib.loads((root/"desktop/Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
    need(TAG=="v"+version and f"## {TAG}\n" in (root/"CHANGELOG.md").read_text(encoding="utf-8"),
         "stock tag, desktop version and changelog do not agree")
    for ident_,role_id,workflow,is_owner in ((kickoff,scope.kickoff_workflow,KICKOFF,True),
                                            (run,scope.build_workflow,BUILD,False)):
        row=read(f"/actions/runs/{ident_}/attempts/1")
        base["original_run"](row,run=ident_,workflow=role_id,commit=source,owner=is_owner)
        need(row.get("path") in {workflow,workflow+"@main"}
             and (row.get("status")=="completed" and row.get("conclusion")=="success" if is_owner
                  else row.get("status")=="in_progress" and row.get("conclusion") is None),"wrong stock original phase")
    witness=read_original_leaf(read,scope.witness_artifact,scope.witness_archive,kickoff,source,
                                f"{WRAP_WITNESS}-{kickoff}",WITNESS+".json")
    need(witness==base["canonical"](dict(schema=WITNESS,kickoff_workflow_id=scope.kickoff_workflow,
         kickoff_run_id=kickoff,build_workflow_id=scope.build_workflow,build_run_id=run,
         source_commit=source,source_tree=scope.product_tree,product_commit=source,product_tree=scope.product_tree,
         approved_scope_sha256=scope.build_scope_digest,tag=TAG)),"stock witness differs from owner-approved original")
    listing=read(f"/actions/runs/{run}/attempts/1/jobs?per_page=100")
    rows=listing.get("jobs")
    need(type(rows) is list and listing.get("total_count")==len(rows),"stock original job list changed")
    matching=[j for j in rows if j.get("name")=="frozen-windows"]
    need(len(matching)==1,"stock job identity missing")
    j=matching[0]
    need(base["count"](j.get("id")) and base["count"](j.get("runner_id")) and j.get("run_id")==run
         and j.get("run_attempt")==1 and j.get("head_sha")==source and j.get("labels")==["windows-2022"]
         and j.get("runner_group_name")=="GitHub Actions" and (j.get("runner_name") or "").startswith("GitHub Actions ")
         and j.get("status")=="in_progress" and j.get("conclusion") is None,"wrong hosted Windows runner")
    need(base["environment"](read,run)==review,"original stock approval changed during readback")
    scope.check(now())
    return scope


def stage_same_run_environment(scope,env):
    need=base["require"]
    path=Path(env["GITHUB_ENV"])
    temp=Path(env["RUNNER_TEMP"])
    need(path.is_absolute() and temp.is_absolute() and path.parent==temp/"_runner_file_commands"
         and re.fullmatch(r"set_env_[a-f0-9-]{36}",path.name)
         and path.is_file() and not path.is_symlink() and path.resolve(strict=True)==path
         and temp.resolve(strict=True)==temp and path.stat().st_size==0,"wrong stock runner command file")
    values=dict(PS_HOSTED_BUILD_ONLY_PLAN_SHA256=scope.build_scope_digest,
                PS_HOSTED_TOOLCHAIN_SHA256=scope.toolchain_digest,PS_HOSTED_PRODUCT_COMMIT=scope.product_commit,
                PS_HOSTED_PRODUCT_TREE=scope.product_tree,PS_STOCK_NATIVE_PREPARE_SHA256=scope.native_prepare_sha256,
                PS_HOSTED_ORIGINAL_CUTOFF=str(int(datetime.fromisoformat(scope.expires_utc.replace("Z","+00:00")).timestamp())))
    need(all(re.fullmatch(r"[a-f0-9]{1,64}",v) for v in values.values()),"wrong stock same-run environment values")
    need(all(env.get(k) in {None,v} for k,v in values.items()),"same-run stock approval changed after preparation")
    with path.open("ab") as file:
        file.write("".join(f"{k}={v}\n" for k,v in values.items()).encode("ascii"))


if __name__=="__main__":
    try:
        value=observe_stock(base["bounded_gh"],os.environ,lambda:datetime.now(timezone.utc))
        stage_same_run_environment(value,os.environ)
    except Exception:
        raise SystemExit(1)
