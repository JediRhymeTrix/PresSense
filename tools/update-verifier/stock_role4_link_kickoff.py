"""Issue only one actual original Role 4 review child and immutable metadata.

This origin has no compiler, input-archive access, signing, enrollment or publication.
"""
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time

from alpha_solo_commission import REPO, REF
from hosted_owner_original import exact_run, count, pin, require, canonical, unique, sha, check_registered
from initial_alpha_commission_intake import ScopeRead
from initial_alpha_original_transport import artifact_sha, create, exact_file, read_owner_event, read_original_artifact, returned_id, root_dir
from managed_alpha_solo_observer import api_path, utc, protected_environment
from stock_role4_link_review import KICKOFF, REVIEW, COMMISSION, ENV, ENV_ID, OWNER, BOT, REPO_ID, PLAN, WITNESS, observe_link

SPENT="presense-stock-role4-link-spent-v1"
SLOT_STEP="Reserve this original Role 4 review once"
INPUT="presense-stock-role4-source-proposal-v1"
PINS={"verifier_source","verifier_archive_sha256","go_exe_sha256","go_toolchain_archive_sha256",
      "go_toolchain_projection_sha256","dependencies_sha256","go_mod_sha256","go_sum_sha256"}


def numeric(s):
    require(type(s) is str and re.fullmatch(r"[1-9][0-9]{0,18}",s) is not None,"wrong original numeric input")
    return int(s)


def proposal(env,root,source):
    e=read_owner_event(env,root)
    raw=env.get("ROLE4_PROPOSAL","")
    expected=env.get("ROLE4_PROPOSAL_SHA256")
    require(type(raw) is str and 0<len(raw)<=4096 and raw.isascii() and pin(expected,64) and sha(raw.encode("ascii"))==expected
            and e.get("workflow")==KICKOFF and e.get("ref") in {"main",REF}
            and (e.get("repository") or {}).get("id")==REPO_ID and (e.get("repository") or {}).get("full_name")==REPO
            and (e.get("sender") or {}).get("id")==OWNER and (e.get("sender") or {}).get("type")=="User"
            and e.get("inputs")==dict(proposal=raw,proposal_sha256=expected),"native owner event did not bind the proposal")
    o=json.loads(raw,object_pairs_hook=unique)
    require(type(o) is dict and set(o)=={"schema","source","tree","go_version",*PINS}
            and raw.encode("ascii")==canonical(o) and o["schema"]==INPUT and o["source"]==source
            and pin(o["tree"],40) and pin(o["verifier_source"],40)
            and o["go_version"]=="go1.27.3 windows/amd64"
            and all(pin(o[k],64) for k in PINS-{"verifier_source"}),"wrong exact Role 4 proposed build scope")
    return o,expected


def workflow_ids(api,source):
    result={}
    for name,path in (("kickoff",KICKOFF),("review",REVIEW),("commissioner",COMMISSION)):
        row=api("/actions/workflows/"+Path(path).name)
        blob=api(f"/contents/{path}?ref={source}")
        n,h=row.get("id"),blob.get("sha")
        require(count(n) and pin(h,40),"exact workflow not registered at this source")
        check_registered(api,n,path,source,h)
        result.update({name+"_workflow":n,name+"_blob":h})
    require(len({result[k] for k in ("kickoff_workflow","review_workflow","commissioner_workflow")})==3,
            "Role 4 review cannot reuse a commissioner workflow")
    return result


def parent_original(read,env,root):
    def api(route):
        return read.json(api_path(route))
    source=env.get("GITHUB_SHA")
    run=numeric(env.get("GITHUB_RUN_ID"))
    require((env.get("GITHUB_REPOSITORY"),env.get("GITHUB_REPOSITORY_ID"),env.get("GITHUB_ACTOR_ID"),
              env.get("GITHUB_REF"),env.get("GITHUB_REF_PROTECTED"),env.get("GITHUB_EVENT_NAME"),
              env.get("GITHUB_RUN_ATTEMPT"),env.get("GITHUB_JOB"),env.get("RUNNER_ENVIRONMENT"),env.get("RUNNER_OS"))==
            (REPO,str(REPO_ID),str(OWNER),REF,"true","workflow_dispatch","1","kickoff","github-hosted","Linux")
            and pin(source,40) and env.get("GITHUB_WORKFLOW_REF")==f"{REPO}/{KICKOFF}@{REF}"
            and env.get("GITHUB_WORKFLOW_SHA")==env.get("PS_STOCK_ROLE4_REVIEW_SOURCE")==source,
            "wrong original Role4 kickoff")
    p,pin_=proposal(env,root,source)
    guard=api("/branches/main")
    raw=api(f"/git/commits/{source}")
    require(guard.get("name")=="main" and guard.get("protected") is True and (guard.get("commit") or {}).get("sha")==source
            and raw.get("sha")==source and (raw.get("tree") or {}).get("sha")==p["tree"],"protected Main C changed")
    roles=workflow_ids(api,source)
    parent=api(f"/actions/runs/{run}/attempts/1")
    exact_run(parent,run,roles["kickoff_workflow"],source,OWNER)
    require(parent.get("path") in {KICKOFF,KICKOFF+"@main"} and parent.get("status")=="in_progress"
            and parent.get("conclusion") is None,"Role 4 original owner kickoff is not live")
    protected_environment(read,ENV,ENV_ID)
    return p,pin_,roles,run,int(utc(parent["run_started_at"]))


def read_artifact(read,run,source,ident,digest,name):
    return read_original_artifact(read,lambda route,cap:read.bytes(route),run,source,ident,digest,name,name+".json")


def put_output(root,env,key,value):
    path=Path(env["GITHUB_OUTPUT"])
    require(key=="child_id" and numeric(value)>0 and path.parent==root/"_runner_file_commands"
            and re.fullmatch(r"set_output_[a-f0-9-]{36}",path.name) and path.resolve(strict=True)==path
            and path.is_file() and path.stat().st_size==0,"wrong role4 runner output")
    with path.open("ab") as f:
        f.write(f"{key}={value}\n".encode("ascii"))


def original_job_slot(read,run,source,seen):
    record=read.json(api_path(f"/actions/runs/{run}/attempts/1/jobs?per_page=100"))
    rows=record.get("jobs")
    require(type(rows) is list and record.get("total_count")==len(rows)==1,"wrong orig Role4 kickoff jobs")
    j=rows[0]
    hits=[s for s in j.get("steps",[]) if s.get("name")==SLOT_STEP]
    require(j.get("name")=="kickoff" and j.get("run_id")==run and j.get("run_attempt")==1 and j.get("head_sha")==source
            and j.get("labels")==["ubuntu-24.04"] and j.get("runner_group_name")=="GitHub Actions"
            and (j.get("runner_name") or "").startswith("GitHub Actions ") and j.get("status")=="in_progress"
            and len(hits)==1 and hits[0].get("status")=="completed" and hits[0].get("conclusion")=="success"
            and utc(hits[0]["started_at"])<=utc(seen["created_at"])<=utc(hits[0]["completed_at"]),
            "original Role4 slot is not current successful upload")


def match_child(read,roles,source,child):
    row=read.json(api_path(f"/actions/runs/{child}/attempts/1"))
    exact_run(row,child,roles["review_workflow"],source,BOT)
    require(row.get("path") in {REVIEW,REVIEW+"@main"} and row.get("status") in {"queued","in_progress","waiting","pending"}
            and row.get("conclusion") is None,"wrong returned Role4 reviewer")


def claim(run,source,pin_,begin,until,tick):
    return dict(schema=SPENT,repo_id=REPO_ID,source=source,run=run,attempt=1,proposal_sha256=pin_,
                issued=begin,expires=until,tick_end_ns=tick)


def witness(roles,source,run,child):
    return canonical(dict(schema=WITNESS,repository_id=REPO_ID,source=source,owner_kickoff=run,child_run=child,
                         attempt=1,kickoff_workflow=roles["kickoff_workflow"],review_workflow=roles["review_workflow"]))


def run(phase,read,env,root):
    p,pin_,roles,run_id,began=parent_original(read,env,root)
    source=p["source"]
    if phase=="prepare":
        wall,tick=time.time(),time.monotonic_ns()
        require(began<=int(wall)<began+480,"original kickoff expired")
        create(root,SPENT+".json",canonical(claim(run_id,source,pin_,int(wall),began+480,tick+int((began+480-wall)*1e9))))
        return
    if phase=="dispatch":
        n=numeric(env["ROLE4_CLAIM_ID"])
        h=artifact_sha(env["ROLE4_CLAIM_SHA"])
        meta,raw=read_artifact(read,run_id,source,n,h,SPENT)
        o=json.loads(raw,object_pairs_hook=unique)
        require(all(type(o.get(k)) is int for k in ("issued","expires","tick_end_ns")) and o["expires"]==began+480
                and began<=o["issued"]<=utc(meta["created_at"])<o["expires"]
                and raw==canonical(claim(run_id,source,pin_,o["issued"],o["expires"],o["tick_end_ns"]))
                and raw==exact_file(root,SPENT+".json",4096),"inexact original Role 4 spent receipt")
        original_job_slot(read,run_id,source,meta)
        create(root,f".role4-post-{run_id}-1",canonical(dict(artifact=n,archive=h)))
        require(parent_original(read,env,root)==(p,pin_,roles,run_id,began),"original Role4 scope moved")
        wall=time.time()
        remain=min(o["expires"]-wall,(o["tick_end_ns"]-time.monotonic_ns())/1e9)
        require(o["issued"]<=wall and remain>0,"original Role4 dispatch lease ended")
        route=api_path(f'/actions/workflows/{roles["review_workflow"]}/dispatches')
        res=subprocess.run(["gh","api","--hostname","github.com","--method","POST","--include",
             "-H","X-GitHub-Api-Version: 2026-03-10",route,"--input","-"],
             input=canonical(dict(ref="main",inputs={"kickoff-id":str(run_id)})),env=dict(env),
             stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,timeout=min(30,remain))
        require(res.returncode==0,"ambiguous Role4 dispatch; do not retry")
        child=returned_id(res.stdout,run_id)
        match_child(read,roles,source,child)
        create(root,WITNESS+".json",witness(roles,source,run_id,child))
        put_output(root,env,"child_id",str(child))
        return
    require(phase=="plan","unknown Role 4 kickoff phase")
    child=numeric(env["ROLE4_CHILD"])
    w=numeric(env["ROLE4_WITNESS_ID"])
    h=artifact_sha(env["ROLE4_WITNESS_SHA"])
    _,raw=read_original_artifact(read,lambda route,cap:read.bytes(route),run_id,source,w,h,f"{WITNESS}-{run_id}",WITNESS+".json")
    require(raw==witness(roles,source,run_id,child) and raw==exact_file(root,WITNESS+".json",4096)
            and p.pop("schema")==INPUT and began<=time.time()<began+480,"wrong original Role 4 witness")
    match_child(read,roles,source,child)
    values={**p,**roles,"schema":PLAN,"repo_id":REPO_ID,"environment_id":ENV_ID,"owner_kickoff":run_id,"child_run":child,
            "witness_artifact":w,"witness_sha256":h,"issued":began,"expires":began+3600}
    create(root,PLAN+".json",canonical(values))


def reviewer(read,env):
    source=env.get("GITHUB_SHA")
    require((env.get("GITHUB_REPOSITORY"),env.get("GITHUB_REPOSITORY_ID"),env.get("GITHUB_ACTOR_ID"),
             env.get("GITHUB_REF"),env.get("GITHUB_REF_PROTECTED"),env.get("GITHUB_EVENT_NAME"),
             env.get("GITHUB_RUN_ATTEMPT"),env.get("GITHUB_JOB"),env.get("RUNNER_ENVIRONMENT"),env.get("RUNNER_OS"))==
             (REPO,str(REPO_ID),str(BOT),REF,"true","workflow_dispatch","1","review-role4-build","github-hosted","Linux")
             and pin(source,40) and env.get("GITHUB_WORKFLOW_REF")==f"{REPO}/{REVIEW}@{REF}"
             and env.get("GITHUB_WORKFLOW_SHA")==env.get("PS_STOCK_ROLE4_REVIEW_SOURCE")==source,
             "wrong original Role4 review job")
    observe_link(read,run=numeric(env.get("GITHUB_RUN_ID")),kickoff=numeric(env.get("ROLE4_KICKOFF")),
                 source=source,clock=time.time,reviewing=True)


if __name__=="__main__":
    try:
        require(len(sys.argv)==2,"wrong Role4 protected phase")
        env=os.environ
        reader=ScopeRead(env)
        if sys.argv[1]=="review":
            reviewer(reader,env)
        else:
            run(sys.argv[1],reader,env,root_dir(env))
    except Exception:
        raise SystemExit(1)
