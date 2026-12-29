"""Protected kickoff: immutable prior stock proof -> original bot -> owner pack.
No runtime falls back to files, a latest workflow run, or a second POST.
"""
import hashlib
import io
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
import time
from zipfile import ZipFile

from alpha_solo_commission import BOT_ID, ENVIRONMENT, OWNER_ID, REF, REPO, REPO_ID, WITNESS, WORKFLOW
from initial_alpha_commission_intake import ENV_ID, REVIEWED, ScopeRead
from initial_alpha_commission_kickoff_pack import WITNESS_LEAF, original_run, prepare_review_pack, record_path
from initial_alpha_commission_subject import ENROLLMENT_PATH, hex_id, observe_release, require, reviewed_subject
from initial_alpha_original_transport import (artifact_sha, canonical, create, exact_file, read_original_artifact,
                                              read_owner_event, returned_id, root_dir)
from managed_alpha_solo_observer import api_path, protected_environment, unique, utc

STOCK_RELEASE_ID=438364100
STOCK_RELEASE=".github/workflows/release.yml"
SEED_POLICY="initial-alpha-commissioning-static-policy.json"
CLAIM_NAME="presense-commission-kickoff-spent-v1"
CLAIM_LEAF=CLAIM_NAME+".json"
CLAIM_STEP="Reserve the original commissioning kickoff"
ORIGINAL_SECONDS=900


def digest(data):
    return hashlib.sha256(data).hexdigest()


def exact_id(x):
    require(type(x) is str and re.fullmatch(r"[1-9][0-9]{0,18}",x))
    return int(x)


def output(env,key,value):
    root=Path(env["RUNNER_TEMP"])
    p=Path(env["GITHUB_OUTPUT"])
    require(root.is_absolute() and p.parent==root/"_runner_file_commands"
         and re.fullmatch(r"set_output_[a-f0-9-]{36}",p.name) and p.is_file()
         and p.resolve(strict=True)==p and p.stat().st_size==0
         and key in {"child_id","policy_sha256"} and re.fullmatch(r"[a-f0-9]{1,64}",value))
    with p.open("ab") as f:
        f.write(f"{key}={value}\n".encode("ascii"))


def current_owner(read,env):
    run=exact_id(env.get("GITHUB_RUN_ID"))
    src=env.get("GITHUB_SHA")
    require(hex_id(src,40) and env.get("PS_INITIAL_STOCK_APPROVED_SOURCE")==src
         and env.get("GITHUB_JOB")=="kickoff" and env.get("RUNNER_ARCH")=="X64"
         and (env.get("GITHUB_REPOSITORY"),env.get("GITHUB_REPOSITORY_ID"),env.get("GITHUB_REF"),env.get("GITHUB_REF_PROTECTED"),
           env.get("GITHUB_EVENT_NAME"),env.get("GITHUB_RUN_ATTEMPT"),env.get("GITHUB_ACTOR_ID"),
           env.get("RUNNER_OS"),env.get("RUNNER_ENVIRONMENT"),env.get("GITHUB_WORKFLOW_REF"),env.get("GITHUB_WORKFLOW_SHA"))==
          (REPO,str(REPO_ID),REF,"true","workflow_dispatch","1",str(OWNER_ID),"Linux","github-hosted",
           f"{REPO}/{WITNESS}@{REF}",src))
    branch=read.json(api_path("/branches/main"))
    require(branch.get("name")=="main" and branch.get("protected") is True and (branch.get("commit") or {}).get("sha")==src)
    protected_environment(read,ENVIRONMENT,ENV_ID)
    return run,src


def read_owner_seed_pin(env,root):
    event=read_owner_event(env,root)
    require(type(event) is dict and event.get("ref") in {"main",REF}
            and event.get("workflow")==WITNESS
            and (event.get("repository") or {}).get("id")==REPO_ID
            and (event.get("repository") or {}).get("full_name")==REPO
            and (event.get("sender") or {}).get("id")==OWNER_ID
            and (event.get("sender") or {}).get("type")=="User")
    names={"approved_seed_artifact":"STOCK_ORIGINAL_SEED_ARTIFACT",
           "approved_seed_archive_sha256":"STOCK_ORIGINAL_SEED_ARCHIVE_SHA256",
           "approved_seed_policy_sha256":"STOCK_ORIGINAL_SEED_POLICY_SHA256"}
    values={k:env.get(v) for k,v in names.items()}
    require(event.get("inputs")==values)
    art=exact_id(values["approved_seed_artifact"])
    outer=values["approved_seed_archive_sha256"]
    pin=values["approved_seed_policy_sha256"]
    require(hex_id(outer,64) and hex_id(pin,64))
    return art,outer,pin


def approved_seed(read,env,source,now):
    art,outer,pin=read_owner_seed_pin(env,root_dir(env))
    endpoint=api_path(f"/actions/artifacts/{art}")
    info=read.json(endpoint)
    wf=info.get("workflow_run") or {}
    n=info.get("size_in_bytes")
    require(info.get("id")==art and info.get("name")=="presense-stock-compiler-and-release-review"
           and info.get("digest")=="sha256:"+outer and info.get("expired") is False and type(n) is int and 0<n<=32768
           and wf.get("head_branch")=="main" and wf.get("head_repository_id")==REPO_ID)
    archive=read.bytes(endpoint+"/zip")
    require(type(archive) is bytes and len(archive)==n and digest(archive)==outer)
    with ZipFile(io.BytesIO(archive)) as z:
        rows=z.infolist()
        require(len(rows)==2 and {x.filename for x in rows}=={SEED_POLICY,REVIEWED}
             and all(0<x.file_size<=(4096 if x.filename==SEED_POLICY else 8192)
                    and not x.flag_bits&1 and stat.S_IFMT(x.external_attr>>16) in {0,stat.S_IFREG} for x in rows))
        raw=z.read(SEED_POLICY)
        subject=z.read(REVIEWED)
    require(digest(raw)==pin and read.json(endpoint)==info)
    p=json.loads(raw,object_pairs_hook=unique)
    require(type(p) is dict and set(p)=={"source","commissioner","owner_workflow","enrollment","enrollment_blob","subject_sha256"}
        and p["source"]==source and all(type(p[a]) is int and 0<p[a]<10**19 for a in ("commissioner","owner_workflow","enrollment"))
        and len({p["commissioner"],p["owner_workflow"],p["enrollment"]})==3
        and hex_id(p["enrollment_blob"],40) and hex_id(p["subject_sha256"],64))
    d=reviewed_subject(subject,p["subject_sha256"],now)
    release=d["Authority"]["Immutable"]
    require(wf.get("head_sha")==release["Commit"]==d["Authority"]["WorkflowCommit"]==source
            and type(wf.get("id")) is int and wf["id"]>0)
    record_path(read,STOCK_RELEASE_ID,STOCK_RELEASE)
    produced=original_run(read,wf["id"],STOCK_RELEASE,STOCK_RELEASE_ID,release["Commit"],OWNER_ID)
    require(produced.get("status")=="completed" and produced.get("conclusion")=="success")
    observe_release(read,release)
    return raw,pin,p,subject,release,(art,outer,pin)


def assert_active_owner(read,env,parent,source,role):
    require(current_owner(read,env)==(parent,source))
    record_path(read,role,WITNESS)
    r=original_run(read,parent,WITNESS,role,source,OWNER_ID)
    require(r.get("status")=="in_progress" and r.get("conclusion") is None)
    return r


def require_enrollment_at_source(read,source,pin):
    installed=read.json(api_path(f"/contents/{ENROLLMENT_PATH}?ref={source}"))
    require(installed.get("type")=="file" and installed.get("path")==ENROLLMENT_PATH
            and installed.get("sha")==pin)


def marker(run,source,static_pin,seed,issue,expires,tick_end):
    return {"schema":CLAIM_NAME,"repo":REPO_ID,"role":WITNESS,"source":source,
            "run":run,"attempt":1,"policy_sha256":static_pin,"seed_artifact":seed[0],
            "seed_archive_sha256":seed[1],"issued":issue,"expires":expires,"tick_end_ns":tick_end}


def reserve_marker(run,source,static_pin,seed,issue,subject_expires,run_started):
    run_wall=utc(run_started)
    # The authenticated timestamp uses float seconds; the canonical protocol
    # uses integer seconds, and may never round a deadline later.
    expires=min(subject_expires,int(run_wall+ORIGINAL_SECONDS))
    tick=time.monotonic_ns()
    wall=time.time()
    remaining=expires-wall
    require(run_wall<=issue<=wall and type(expires) is int and remaining>0)
    return marker(run,source,static_pin,seed,issue,expires,tick+int(remaining*1_000_000_000))


def verify_fresh_claim(read,env,root,run,source,static_pin,seed,actual):
    ident=exact_id(env.get("STOCK_COMMISSION_FRESH_CLAIM_ID"))
    sha=artifact_sha(env.get("STOCK_COMMISSION_FRESH_CLAIM_SHA256"))
    before,raw=read_original_artifact(read,lambda path,_:read.bytes(path),run,source,ident,sha,
                                CLAIM_NAME,CLAIM_LEAF)
    obj=json.loads(raw,object_pairs_hook=unique)
    require(type(obj) is dict and all(type(obj.get(k)) is int and obj[k]>0
            for k in ("issued","expires","tick_end_ns"))
            and raw==canonical(marker(run,source,static_pin,seed,obj["issued"],obj["expires"],obj["tick_end_ns"]))
            and raw==exact_file(root,CLAIM_LEAF,4096))
    issue,expires=obj["issued"],obj["expires"]
    require(utc(actual["run_started_at"])<=issue<=utc(before["created_at"])<expires
            <=utc(actual["run_started_at"])+ORIGINAL_SECONDS)
    matches=read.json(api_path(f"/actions/runs/{run}/attempts/1/jobs?per_page=100"))
    rows=matches.get("jobs")
    require(type(rows) is list and matches.get("total_count")==len(rows)==1)
    job=rows[0]
    require(job.get("name")=="kickoff" and job.get("run_id")==run and job.get("run_attempt")==1
            and job.get("head_sha")==source and job.get("labels")==["ubuntu-24.04"]
            and job.get("status")=="in_progress" and job.get("conclusion") is None)
    steps=[s for s in job.get("steps",[]) if s.get("name")==CLAIM_STEP]
    require(len(steps)==1 and steps[0].get("status")=="completed" and steps[0].get("conclusion")=="success"
            and utc(steps[0]["started_at"])<=utc(before["created_at"])<=utc(steps[0]["completed_at"]))
    create(root,f".commission-post-claimed-{run}-1",canonical({"artifact":ident,"archive_sha256":sha}))
    return issue,expires,obj["tick_end_ns"]


def post_original(env,parent,role,issue,expires,tick_end):
    # This is deliberately last: slow state reads may never mint a new deadline.
    now=time.time()
    remaining=min(expires-now,(tick_end-time.monotonic_ns())/1_000_000_000)
    require(issue<=now and remaining>0)
    endpoint=api_path(f"/actions/workflows/{role}/dispatches")
    answer=subprocess.run(["gh","api","--hostname","github.com","--method","POST","--include",
       "-H","X-GitHub-Api-Version: 2026-03-10",endpoint,"--input","-"],env=dict(env),
       input=b'{"ref":"main"}',stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,timeout=min(30,remaining))
    require(answer.returncode==0)
    return returned_id(answer.stdout,parent)




def main(env,mode):
    require(mode in {"prepare","witness","pack"})
    read=ScopeRead(env)
    parent,source=current_owner(read,env)
    clock=lambda:int(time.time())
    raw,static_pin,p,subject,release,seed=approved_seed(read,env,source,clock())
    for number,path in ((p["owner_workflow"],WITNESS),(p["commissioner"],WORKFLOW),(p["enrollment"],ENROLLMENT_PATH)):
        record_path(read,number,path)
    actual=assert_active_owner(read,env,parent,source,p["owner_workflow"])
    root=root_dir(env)
    require(read_owner_seed_pin(env,root)==seed)
    if mode=="prepare":
        require_enrollment_at_source(read,source,p["enrollment_blob"])
        issue=clock()
        reviewed=reviewed_subject(subject,p["subject_sha256"],issue)
        pending=reserve_marker(parent,source,static_pin,seed,issue,reviewed["Expires"],actual["run_started_at"])
        create(root,CLAIM_LEAF,canonical(pending))
        return
    if mode=="witness":
        require_enrollment_at_source(read,source,p["enrollment_blob"])
        issue,expires,tick_end=verify_fresh_claim(read,env,root,parent,source,static_pin,seed,actual)
        reviewed=reviewed_subject(subject,p["subject_sha256"],clock())
        require(expires<=reviewed["Expires"])
        assert_active_owner(read,env,parent,source,p["owner_workflow"])
        child=post_original(env,parent,p["commissioner"],issue,expires,tick_end)
        accepted=original_run(read,child,WORKFLOW,p["commissioner"],source,BOT_ID)
        require(accepted.get("status") in {"queued","waiting","pending","in_progress"} and accepted.get("conclusion") is None)
        reviewed_subject(subject,p["subject_sha256"],clock())
        nonce=os.urandom(32).hex()
        att={"repository_id":REPO_ID,"kickoff_id":parent,"kickoff_attempt":1,"dispatch_returned_run_id":child,
             "child_attempt":1,"source":source,"ref":REF,"release_id":release["ReleaseID"],
             "profile_sha256":p["subject_sha256"],"nonce":nonce}
        with (root/WITNESS_LEAF).open("xb") as f:
            f.write(json.dumps(att,sort_keys=True,separators=(",",":")).encode("ascii"))
        output(env,"child_id",str(child))
        return
    require(mode=="pack")
    witness_sha=env.get("STOCK_WITNESS_ARCHIVE_SHA256","")
    if witness_sha.startswith("sha256:"):
        witness_sha=witness_sha[7:]
    _,sha=prepare_review_pack(read=read,env=env,clock=clock,approved_static_policy=raw,subject=subject,static_sha=static_pin,
           commissioner=p["commissioner"],owner_workflow=p["owner_workflow"],enrollment=p["enrollment"],
           expected_enrollment_blob=p["enrollment_blob"],original_child=exact_id(env.get("STOCK_ORIGINAL_CHILD")),
           witness_artifact=exact_id(env.get("STOCK_WITNESS_ARTIFACT")),witness_archive=witness_sha)
    output(env,"policy_sha256",sha)


if __name__=="__main__":
    try:
        require(len(sys.argv)==2)
        main(os.environ,sys.argv[1])
    except Exception:
        sys.exit(1)
