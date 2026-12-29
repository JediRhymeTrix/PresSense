"""Original owner stock compiler kickoff; no compiler, signer, or release rights."""
import json
import os
from pathlib import Path
import re
import runpy
import subprocess
import sys
import time
from datetime import datetime, timezone

ROOT=Path(__file__).resolve().parents[2]
sys.path.insert(0,str(ROOT/"tools/update-verifier"))
import hosted_owner_original as held
from initial_alpha_commission_intake import ScopeRead
from initial_alpha_original_transport import (artifact_sha, canonical, create, exact_file, read_original_artifact,
                                               read_owner_event, returned_id, root_dir)
from managed_alpha_solo_observer import api_path, protected_environment, unique, utc
from stock_same_run_native_provider import checked_checkout

stock=runpy.run_path(str(Path(__file__).with_name("observe-stock-hosted-original.py")))
CLAIM="presense-stock-hosted-kickoff-spent-v1"
CLAIM_LEAF=CLAIM+".json"
CLAIM_STEP="Reserve the exact original stock compile kickoff"
INTENT="presense-stock-hosted-same-run-intent-v1"
OWNER=held.OWNER
REF=held.REF
BUILD,KICKOFF,TAG=(stock[k] for k in ("BUILD","KICKOFF","TAG"))


def utc_now():
    return datetime.now(timezone.utc)


def id_text(value):
    if type(value) is not str or not value.isascii() or not value.isdecimal() or len(value)>19:
        raise ValueError("wrong original numeric input")
    n=int(value)
    held.require(held.count(n) and str(n)==value,"noncanonical original numeric input")
    return n


def owner_commitments(env,root):
    event=read_owner_event(env,root)
    values={k:env.get("STOCK_ORIGINAL_"+k.upper()) for k in ("intent","intent_sha256")}
    intent,pin=values["intent"],values["intent_sha256"]
    held.require(type(event) is dict and event.get("workflow")==KICKOFF and event.get("ref") in {"main",REF}
                 and (event.get("repository") or {}).get("id")==held.REPO_ID
                 and (event.get("repository") or {}).get("full_name")==held.REPO
                 and (event.get("sender") or {}).get("id")==OWNER and (event.get("sender") or {}).get("type")=="User"
                 and event.get("inputs")==values and type(intent) is str and intent.isascii() and 0<len(intent)<=8192
                 and held.pin(pin,64),"original owner did not bind exact stock same-run source scope")
    return intent.encode("ascii"),pin

def owner_original(env,root,reader):
    def read(path,binary=False):
        return reader.bytes(api_path(path)) if binary else reader.json(api_path(path))
    source=env.get("GITHUB_SHA")
    kickoff=id_text(env.get("GITHUB_RUN_ID"))
    held.require((env.get("GITHUB_REPOSITORY"),env.get("GITHUB_REPOSITORY_ID"),env.get("GITHUB_ACTOR_ID"),
                  env.get("GITHUB_REF"),env.get("GITHUB_REF_PROTECTED"),env.get("GITHUB_EVENT_NAME"),
                  env.get("GITHUB_RUN_ATTEMPT"),env.get("GITHUB_JOB"),env.get("RUNNER_ENVIRONMENT"),
                  env.get("RUNNER_OS"),env.get("RUNNER_ARCH"))==
                 (held.REPO,str(held.REPO_ID),str(OWNER),REF,"true","workflow_dispatch","1","kickoff","github-hosted","Linux","X64")
                 and env.get("GITHUB_WORKFLOW_REF")==f"{held.REPO}/{KICKOFF}@{REF}" and held.pin(source,40)
                 and source==env.get("GITHUB_WORKFLOW_SHA"),"wrong owner stock kickoff role")
    raw,pin=owner_commitments(env,root)
    scope=held.stock_same_run_scope(raw,pin,INTENT,held.StockSameRunInputs,utc_now())
    held.require(scope.product_commit==source,"stock same-run source differs")
    tree=scope.product_tree
    branch=read("/branches/main")
    commit=read(f"/git/commits/{source}")
    held.require(branch.get("protected") is True and (branch.get("commit") or {}).get("sha")==source
                 and commit.get("sha")==source and (commit.get("tree") or {}).get("sha")==tree,"protected C changed")
    held.check_registered(read,scope.kickoff_workflow,KICKOFF,source,scope.kickoff_workflow_blob)
    held.check_registered(read,scope.build_workflow,BUILD,source,scope.build_workflow_blob)
    current=read(f"/actions/runs/{kickoff}/attempts/1")
    held.exact_run(current,kickoff,scope.kickoff_workflow,source,OWNER)
    held.require(current.get("path") in {KICKOFF,KICKOFF+"@main"} and current.get("status")=="in_progress"
                 and current.get("conclusion") is None,"original same-run stock owner role not active")
    protected_environment(reader,stock["base"]["ENV"],stock["base"]["ENV_ID"])
    checked_checkout(ROOT,scope.native_prepare_sha256,lambda leaf:read(f"/contents/{leaf}?ref={source}"))
    held.require(owner_commitments(env,root)==(raw,pin),"original stock owner intent changed")
    scope.check(utc_now())
    return read,scope,kickoff,pin,current


def output(env,root,key,value):
    path=Path(env["GITHUB_OUTPUT"])
    held.require(key in {"child_id","policy_sha256"} and path.parent==root/"_runner_file_commands"
                 and re.fullmatch(r"set_output_[a-f0-9-]{36}",path.name) and path.resolve(strict=True)==path and path.is_file()
                 and re.fullmatch(r"[a-f0-9]{1,64}",value)
                 and path.stat().st_size==0,"wrong generated workflow output")
    with path.open("ab") as f:
        f.write(f"{key}={value}\n".encode("ascii"))


def match_child(read,scope,child):
    row=read(f"/actions/runs/{child}/attempts/1")
    held.exact_run(row,child,scope.build_workflow,scope.product_commit,held.BOT)
    held.require(row.get("path") in {BUILD,BUILD+"@main"}
                 and row.get("status") in {"in_progress","waiting","queued","pending"}
                 and row.get("conclusion") is None,"wrong or no longer pending child")


def witness(scope,kickoff,child):
    return canonical(dict(schema=stock["WITNESS"],kickoff_workflow_id=scope.kickoff_workflow,kickoff_run_id=kickoff,
       build_workflow_id=scope.build_workflow,build_run_id=child,source_commit=scope.product_commit,
       source_tree=scope.product_tree,product_commit=scope.product_commit,product_tree=scope.product_tree,
       approved_scope_sha256=scope.build_scope_digest,tag=TAG))


def claim(scope,kickoff,pin,issued,expires,tick):
    return dict(schema=CLAIM,repository_id=held.REPO_ID,source=scope.product_commit,run=kickoff,attempt=1,
                policy_sha256=pin,issued=issued,expires=expires,tick_end_ns=tick)


def require_claim(scope,kickoff,pin,env,root,reader,active):
    ident=id_text(env.get("STOCK_FRESH_CLAIM_ID"))
    sha=artifact_sha(env.get("STOCK_FRESH_CLAIM_SHA256"))
    before,raw=read_original_artifact(reader,lambda path,_:reader.bytes(path),kickoff,scope.product_commit,
                                      ident,sha,CLAIM,CLAIM_LEAF)
    actual=json.loads(raw,object_pairs_hook=unique)
    held.require(all(type(actual.get(k)) is int for k in ("issued","expires","tick_end_ns"))
                 and raw==exact_file(root,CLAIM_LEAF,4096)
                 and raw==canonical(claim(scope,kickoff,pin,actual["issued"],actual["expires"],actual["tick_end_ns"]))
                 and utc(active["run_started_at"])<=actual["issued"]<=utc(before["created_at"])<actual["expires"],
                 "wrong original stock spent claim")
    listing=reader.json(api_path(f"/actions/runs/{kickoff}/attempts/1/jobs?per_page=100"))
    rows=listing.get("jobs",[])
    held.require(len(rows)==listing.get("total_count")==1,"wrong stock owner job count")
    job=rows[0]
    hits=[x for x in job.get("steps",[]) if x.get("name")==CLAIM_STEP]
    held.require(job.get("name")=="kickoff" and job.get("run_id")==kickoff and job.get("run_attempt")==1
                 and job.get("head_sha")==scope.product_commit and job.get("labels")==["ubuntu-24.04"]
                 and job.get("status")=="in_progress" and job.get("conclusion") is None
                 and len(hits)==1 and hits[0].get("status")=="completed" and hits[0].get("conclusion")=="success"
                 and utc(hits[0]["started_at"])<=utc(before["created_at"])<=utc(hits[0]["completed_at"]),
                 "stock spent upload is not the fresh successful step")
    create(root,f".stock-compile-post-{kickoff}-1",canonical(dict(artifact=ident,archive_sha256=sha)))
    return actual


def dispatch_original(scope,kickoff,rec,run_started,env):
    wall=time.time()
    remain=min(rec["expires"]-wall,(rec["tick_end_ns"]-time.monotonic_ns())/1e9)
    held.require(rec["issued"]<=wall and remain>0 and rec["expires"]<=utc(scope.expires_utc)
                 and rec["expires"]<=utc(run_started)+900,"stock kickoff lease expired")
    path=api_path(f"/actions/workflows/{scope.build_workflow}/dispatches")
    body=canonical(dict(ref="main",inputs={"tag":TAG,"kickoff-id":str(kickoff)}))
    response=subprocess.run(["gh","api","--hostname","github.com","--method","POST","--include",
        "-H","X-GitHub-Api-Version: 2026-03-10",path,"--input","-"],input=body,env=dict(env),
        stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,timeout=min(30,remain))
    held.require(response.returncode==0,"stock dispatch failed or ambiguous; no retry")
    return returned_id(response.stdout,kickoff)


def main(mode,env):
    root=root_dir(env)
    reader=ScopeRead(env)
    read,s,kickoff,pin,active=owner_original(env,root,reader)
    if mode=="prepare":
        tick=time.monotonic_ns()
        wall=time.time()
        expires=min(int(utc(active["run_started_at"])+900),int(utc(s.expires_utc)))
        held.require(utc(active["run_started_at"])<=int(wall)<expires,"original stock kickoff expired")
        create(root,CLAIM_LEAF,canonical(claim(s,kickoff,pin,int(wall),expires,tick+int((expires-wall)*1e9))))
    elif mode=="dispatch":
        rec=require_claim(s,kickoff,pin,env,root,reader,active)
        _,s2,k2,p2,a2=owner_original(env,root,reader)
        held.require((s,kickoff,pin)==(s2,k2,p2),"stock original scope changed")
        child=dispatch_original(s,kickoff,rec,a2["run_started_at"],env)
        match_child(read,s,child)
        s.check(utc_now())
        create(root,stock["WITNESS"]+".json",witness(s,kickoff,child))
        output(env,root,"child_id",str(child))
    elif mode=="pack":
        child=id_text(env.get("STOCK_ORIGINAL_CHILD"))
        wid=id_text(env.get("STOCK_WITNESS_ID"))
        sha=artifact_sha(env.get("STOCK_WITNESS_SHA256"))
        w=stock["read_original_leaf"](read,wid,sha,kickoff,s.product_commit,
                              f'{stock["WRAP_WITNESS"]}-{kickoff}',stock["WITNESS"]+".json")
        held.require(w==witness(s,kickoff,child),"wrong immutable witness")
        match_child(read,s,child)
        s.check(utc_now())
        plan=canonical(dict(schema=stock["PLAN"],build_workflow=s.build_workflow,kickoff_workflow=s.kickoff_workflow,
            build_workflow_blob=s.build_workflow_blob,kickoff_workflow_blob=s.kickoff_workflow_blob,original_run=child,
            owner_kickoff=kickoff,witness_artifact=wid,witness_archive=sha,
            product_tree=s.product_tree,product_commit=s.product_commit,toolchain_digest=s.toolchain_digest,
            build_scope_digest=s.build_scope_digest,native_prepare_sha256=s.native_prepare_sha256,
            issued_utc=s.issued_utc,expires_utc=s.expires_utc))
        create(root,stock["PLAN"]+".json",plan)
        output(env,root,"policy_sha256",held.sha(plan))
    elif mode=="seal":
        child=id_text(env.get("STOCK_ORIGINAL_CHILD"))
        aid=id_text(env.get("STOCK_APPROVAL_PLAN_ID"))
        archive=artifact_sha(env.get("STOCK_APPROVAL_PLAN_SHA256"))
        body=stock["read_original_leaf"](read,aid,archive,kickoff,s.product_commit,
                           f'{stock["WRAP_PLAN"]}-{child}',stock["PLAN"]+".json")
        plan=held.sha(body)
        held.require(body==exact_file(root,stock["PLAN"]+".json",8192) and plan==env.get("STOCK_APPROVAL_POLICY_SHA256"),
                     "wrong stock compiler plan readback")
        match_child(read,s,child)
        # Do not let pending deployment propagation decide whether the
        # authentic parent finishes. No owner review prompt is emitted here;
        # it must separately re-observe this completed parent and real wait.
        s.check(utc_now())
        print("Exact original stock compiler plan sealed; no approval granted.")
    else:
        raise ValueError("stock kickoff phase is not approved")


if __name__=="__main__":
    try:
        held.require(len(sys.argv)==2 and sys.argv[1] in {"prepare","dispatch","pack","seal"},"wrong stock kickoff phase")
        main(sys.argv[1],os.environ)
    except Exception:
        raise SystemExit(1)
