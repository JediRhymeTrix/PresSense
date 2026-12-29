"""Original owner kickoff: verify, spend one GitHub claim, dispatch, and bind the review pack."""
import base64
import io
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
from threading import Event, Timer
import time
from types import SimpleNamespace
from zipfile import ZipFile

from alpha_solo_commission import BOT_ID, BOT_LOGIN, OWNER_ID, REF, REPO, REPO_ID, observed_run
from initial_alpha_commission_subject import hex_id, integer, observe_release, require, reviewed_subject
from initial_alpha_enrollment_intake import ENVIRONMENT, ENV_ID, POLICY, REVIEWED
from initial_alpha_enrollment_kickoff import (
    KICKOFF, ENROLLMENT, HeldEnrollmentDispatch, preverify_kickoff, run_verified_kickoff,
)
from initial_alpha_enrollment_kickoff_material import load_original_material
from initial_alpha_original_transport import (artifact_sha, canonical, create, digest, exact_file,
                                              read_original_artifact, read_owner_event, root_dir)
from managed_alpha_solo_observer import (
    GitHubRead, api_path, normalize_stock_enrollment_path, protected_environment, unique, utc,
)

CLAIM_NAME="presense-enrollment-kickoff-spent-v1"
CLAIM_LEAF=CLAIM_NAME+".json"
WITNESS_NAME="initial-alpha-enrollment-kickoff"
WITNESS_LEAF=WITNESS_NAME+".json"
WORKER_STEP="Reserve the original enrollment kickoff"
SCHEMA="presense-initial-stock-enrollment-original-v1"
KEYS={"schema","commission_run","commission_workflow","commission_job","kickoff_workflow",
      "enrollment_workflow","commission_commit","enrollment_commit","subject_sha256","expected_receipt",
      "commission_artifact","commission_bundle_leaf","reader_artifact","reader_leaf","reader_sha256",
      "reader_workflow","reader_workflow_path","reader_job","reader_job_name"}


def decimal(text):
    require(type(text) is str and re.fullmatch(r"[1-9][0-9]{0,18}",text))
    n=int(text)
    require(n<1<<63)
    return n


def rest(read, path):
    return read.json(api_path(path))


def output(root,env,lines):
    p=Path(env.get("GITHUB_OUTPUT",""))
    require(p.parent==root/"_runner_file_commands" and p.resolve(strict=True)==p
          and re.fullmatch(r"set_output_[a-f0-9-]{36}",p.name) and p.is_file() and p.stat().st_size==0)
    require(all(key in {"child_id","policy_sha256"} and re.fullmatch(r"[a-f0-9]{1,64}",value)
                for key,value in lines.items()))
    with p.open("ab") as f:
        f.write("".join(f"{key}={value}\n" for key,value in lines.items()).encode("ascii"))

def owner_event_commitments(event,policy_context,reader_context):
    require(type(event) is dict and type(event.get("inputs")) is dict and set(event["inputs"])=={
                "approved_policy_sha256","approved_reader_sha256"}
            and event.get("ref") in {"main",REF}
            and (event.get("repository") or {}).get("id")==REPO_ID
            and (event.get("repository") or {}).get("full_name")==REPO
            and (event.get("sender") or {}).get("id")==OWNER_ID
            and (event.get("sender") or {}).get("type")=="User"
            and event.get("workflow")==KICKOFF)
    expected=event["inputs"]
    require(hex_id(policy_context,64) and hex_id(reader_context,64)
            and expected=={"approved_policy_sha256":policy_context,"approved_reader_sha256":reader_context})
    return policy_context,reader_context


def policy(env,root):
    # Repository variable delivers the data only. The owner-originated GitHub
    # event is the expected digest provider; it is not obtained from that data.
    want,reader=owner_event_commitments(read_owner_event(env,root),
            env.get("STOCK_ENROLLMENT_OWNER_POLICY_SHA256"),env.get("STOCK_ENROLLMENT_OWNER_READER_SHA256"))
    encoded=env.get("PS_INITIAL_STOCK_ENROLLMENT_KICKOFF_POLICY_B64")
    require(hex_id(want,64) and type(encoded) is str and 0<len(encoded)<=8192)
    raw=base64.b64decode(encoded,validate=True)
    p=json.loads(raw,object_pairs_hook=unique)
    require(type(p) is dict and p.keys()==KEYS and canonical(p)==raw and digest(raw)==want
            and p["schema"]==SCHEMA and all(integer(p[k]) for k in (
            "commission_run","commission_workflow","commission_job","kickoff_workflow","enrollment_workflow",
            "reader_workflow","reader_job"))
            and len({p["commission_workflow"],p["kickoff_workflow"],p["enrollment_workflow"],p["reader_workflow"]})==4
            and p["commission_commit"]==p["enrollment_commit"]
            and hex_id(p["enrollment_commit"],40) and hex_id(p["subject_sha256"],64) and hex_id(p["reader_sha256"],64))
    require(p["reader_sha256"]==reader and type(p["reader_workflow_path"]) is str
            and re.fullmatch(r"\.github/workflows/[a-z0-9][a-z0-9_-]{1,80}[.]yml",p["reader_workflow_path"])
            and p["reader_workflow_path"] not in (KICKOFF,ENROLLMENT,".github/workflows/initial-alpha-commissioning.yml")
            and type(p["reader_job_name"]) is str and re.fullmatch(r"[a-zA-Z0-9_-]{1,70}",p["reader_job_name"]))
    for name in ("commission_artifact","reader_artifact"):
        a=p[name]
        require(type(a) is dict and set(a)=={"artifact_id","run_id","source","archive_sha256"}
                and integer(a["artifact_id"]) and integer(a["run_id"])
                and hex_id(a["source"],40) and hex_id(a["archive_sha256"],64))
        p[name]=SimpleNamespace(**a)
    require(p["commission_artifact"].run_id==p["commission_run"]
            and p["commission_artifact"].source==p["commission_commit"]
            and p["reader_artifact"].run_id!=p["commission_run"]
            and p["reader_artifact"].artifact_id!=p["commission_artifact"].artifact_id)
    expected=p["expected_receipt"]
    require(type(expected) is dict and expected=={
        "protocol":1,"subject":"initial-alpha-commissioning.json","sha256":p["subject_sha256"],
        "source_commit":p["commission_commit"],"repository_id":str(REPO_ID),"signed_at":expected.get("signed_at")}
        and type(expected["protocol"]) is int and integer(expected["signed_at"]))
    for pair in ("commission_bundle_leaf","reader_leaf"):
        require(type(p[pair]) is str and re.fullmatch(r"[A-Za-z0-9_.-]{1,100}",p[pair])
                and p[pair] not in (".",".."))
    p["kickoff_run"]=decimal(env.get("GITHUB_RUN_ID"))
    return SimpleNamespace(**p),want

def active_owner(read,env,p):
    require((env.get("GITHUB_REPOSITORY"), env.get("GITHUB_REPOSITORY_ID"), env.get("GITHUB_REF"),
             env.get("GITHUB_REF_PROTECTED"),env.get("GITHUB_ACTOR_ID"),env.get("GITHUB_EVENT_NAME"),
             env.get("GITHUB_RUN_ATTEMPT"),env.get("RUNNER_OS"),env.get("RUNNER_ARCH"),
             env.get("RUNNER_ENVIRONMENT"),env.get("GITHUB_JOB"))==
             (REPO,str(REPO_ID),REF,"true",str(OWNER_ID),"workflow_dispatch","1","Linux","X64","github-hosted","kickoff")
            and env.get("GITHUB_WORKFLOW_REF")==f"{REPO}/{KICKOFF}@{REF}"
            and env.get("GITHUB_SHA")==env.get("GITHUB_WORKFLOW_SHA")==p.enrollment_commit
            and env.get("PS_INITIAL_STOCK_APPROVED_SOURCE")==p.enrollment_commit)
    b=rest(read,"/branches/main")
    require(b.get("name")=="main" and b.get("protected") is True
            and (b.get("commit") or {}).get("sha")==p.enrollment_commit)
    w=rest(read,f"/actions/workflows/{p.kickoff_workflow}")
    r=rest(read,f"/actions/runs/{p.kickoff_run}/attempts/1")
    require(observed_run(normalize_stock_enrollment_path(r,KICKOFF,True),w,KICKOFF,p.kickoff_workflow,
                         p.enrollment_commit,OWNER_ID,"User")
            and r.get("id")==p.kickoff_run and r.get("status")=="in_progress" and r.get("conclusion") is None
            and (r.get("repository") or {}).get("id")==REPO_ID)
    protected_environment(read,ENVIRONMENT,ENV_ID)
    return r

def reader_origin(read,p):
    pin=p.reader_artifact
    wf=rest(read,f"/actions/workflows/{p.reader_workflow}")
    r=rest(read,f"/actions/runs/{pin.run_id}/attempts/1")
    j=rest(read,f"/actions/jobs/{p.reader_job}")
    require(wf.get("id")==p.reader_workflow and wf.get("state")=="active" and wf.get("path")==p.reader_workflow_path
            and r.get("id")==pin.run_id and r.get("workflow_id")==p.reader_workflow
            and r.get("path") in {p.reader_workflow_path,p.reader_workflow_path+"@main"}
            and all((r.get(k) or {}).get("id")==BOT_ID and (r.get(k) or {}).get("type")=="Bot"
                 and (r.get(k) or {}).get("login")==BOT_LOGIN for k in ("actor","triggering_actor"))
            and r.get("event")=="workflow_dispatch" and r.get("head_branch")=="main" and r.get("head_sha")==pin.source
            and r.get("run_attempt")==1 and r.get("status")=="completed" and r.get("conclusion")=="success"
            and all((r.get(k) or {}).get("id")==REPO_ID for k in ("repository","head_repository"))
            and j.get("id")==p.reader_job and j.get("run_id")==pin.run_id and j.get("run_attempt")==1
            and j.get("name")==p.reader_job_name and j.get("head_sha")==pin.source
            and j.get("status")=="completed" and j.get("conclusion")=="success")

def get_binary(env,endpoint,cap):
    require(endpoint.startswith(f"repos/{REPO}/actions/artifacts/") and endpoint.endswith("/zip")
            and type(cap) is int and 0<cap<=100*1024*1024)
    late=Event()
    with subprocess.Popen(["gh","api","--hostname","github.com","--method","GET","-H",
            "X-GitHub-Api-Version: 2026-03-10",endpoint],env=env,stdout=subprocess.PIPE,stderr=subprocess.DEVNULL) as p:
        def stop():
            late.set()
            if p.poll() is None: p.kill()
        timer=Timer(50,stop); timer.daemon=True; timer.start()
        try:
            out=p.stdout.read(cap+1)
            require(len(out)<=cap and p.wait(timeout=3)==0 and not late.is_set())
        finally:
            timer.cancel()
            if p.poll() is None: p.kill()
    return out

def current_artifact(read, fetch, p, ident, pin, name, leaf, cap=16384):
    return read_original_artifact(read,fetch,p.kickoff_run,p.enrollment_commit,ident,pin,name,leaf,cap)

def marker(p,approval,start,end):
    return {"schema":SCHEMA,"repo":REPO_ID,"role":KICKOFF,"source":p.enrollment_commit,"run":p.kickoff_run,
            "attempt":1,"policy_sha256":approval,"issued":start,"expires":end}

def consume_remote_claim(read,fetch,env,root,p,approval,now,r):
    ident=decimal(env.get("STOCK_ENROLLMENT_FRESH_CLAIM_ID"))
    pin=artifact_sha(env.get("STOCK_ENROLLMENT_FRESH_CLAIM_SHA256"))
    before,raw=current_artifact(read,fetch,p,ident,pin,CLAIM_NAME,CLAIM_LEAF)
    x=json.loads(raw,object_pairs_hook=unique)
    require(type(x) is dict and raw==exact_file(root,CLAIM_LEAF,4096)
            and raw==canonical(marker(p,approval,x.get("issued"),x.get("expires")))
            and integer(x["issued"]) and integer(x["expires"])
            and utc(r["run_started_at"])<=x["issued"]<=utc(before["created_at"])<=now<x["expires"]<=x["issued"]+1800)
    listing=rest(read,f"/actions/runs/{p.kickoff_run}/attempts/1/jobs?per_page=100")
    rows=listing.get("jobs")
    require(type(rows) is list and listing.get("total_count")==len(rows)==1)
    j=rows[0]
    require(j.get("name")=="kickoff" and j.get("run_id")==p.kickoff_run and j.get("run_attempt")==1
            and j.get("head_sha")==p.enrollment_commit and j.get("status")=="in_progress"
            and j.get("conclusion") is None and j.get("labels")==["ubuntu-24.04"])
    hits=[t for t in j.get("steps",[]) if t.get("name")==WORKER_STEP]
    require(len(hits)==1 and hits[0].get("status")=="completed" and hits[0].get("conclusion")=="success"
            and utc(hits[0]["started_at"])<=utc(before["created_at"])<=utc(hits[0]["completed_at"])<=now)
    def reserve(repo,role,run,attempt):
        require((repo,role,run,attempt)==(REPO_ID,KICKOFF,p.kickoff_run,1))
        require(utc(r["run_started_at"])<=x["issued"]<=time.time()<x["expires"])
        # New-upload output is scoped to this job; an existing or listed artifact
        # cannot make the upload step succeed. The local exclusive marker also
        # spends this exact attempt if this Python wrapper is invoked twice.
        create(root,f".enrollment-post-claimed-{run}-1",canonical({"artifact":ident,"archive_sha256":pin}))
        return True
    return reserve,x["expires"]

def fixed_post(env,p,wall_start,expires,tick_end,path,version,body):
    require(path==api_path(f"/actions/workflows/{p.enrollment_workflow}/dispatches")
            and version=="2026-03-10" and body==b'{"ref":"main"}')
    # Bounds descend from the original persisted spent scope. A late read or
    # wall-clock rollback must never turn it into a new POST opportunity.
    now=time.time()
    remaining=min(expires-now,tick_end-time.monotonic())
    require(wall_start<=now and remaining>0)
    run=subprocess.run(["gh","api","--hostname","github.com","--include","--method","POST","-H",
        "X-GitHub-Api-Version: 2026-03-10",path,"--input","-"],input=body,env=env,
        stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,timeout=min(30,remaining))
    require(run.returncode==0 and len(run.stdout)<=8192)
    return run.stdout

def pack(read,fetch,env,root,plan,statement,clock):
    child=decimal(env.get("STOCK_ENROLLMENT_CHILD"))
    witness=decimal(env.get("STOCK_ENROLLMENT_WITNESS_ID"))
    seal=artifact_sha(env.get("STOCK_ENROLLMENT_WITNESS_SHA256"))
    info,encoded=current_artifact(read,fetch,plan,witness,seal,WITNESS_NAME,WITNESS_LEAF)
    exact=exact_file(root,WITNESS_LEAF,4096)
    require(exact==encoded)
    fact=json.loads(exact,object_pairs_hook=unique)
    now=clock(); approved=reviewed_subject(statement,plan.subject_sha256,now)
    release=approved["Authority"]["Immutable"]
    require(type(fact) is dict and canonical(fact)==exact and fact=={
        "schema":1,"phase":"enrollment","repository_id":REPO_ID,"ref":REF,"source":plan.enrollment_commit,
        "tag":release["Tag"],"scope_sha256":plan.subject_sha256,"release_id":release["ReleaseID"],
        "release_source":release["Commit"],"kickoff_id":plan.kickoff_run,"kickoff_attempt":1,
        "child_id":child,"child_attempt":1,"nonce":fact.get("nonce"),"issued":fact.get("issued"),"expires":fact.get("expires")}
        and all(type(fact[k]) is int for k in ("schema","repository_id","release_id","kickoff_id",
                                               "kickoff_attempt","child_id","child_attempt"))
        and hex_id(fact["nonce"],64) and integer(fact["issued"]) and integer(fact["expires"])
        and fact["issued"]<=utc(info["created_at"])<=now<fact["expires"]<=approved["Expires"])
    observe_release(read,release)
    active_owner(read,env,plan)
    b=rest(read,f"/actions/runs/{child}/attempts/1")
    w=rest(read,f"/actions/workflows/{plan.enrollment_workflow}")
    require(observed_run(normalize_stock_enrollment_path(b,ENROLLMENT,True),w,ENROLLMENT,
                        plan.enrollment_workflow,plan.enrollment_commit,BOT_ID,"Bot",BOT_LOGIN)
            and b.get("id")==child and b.get("status") in {"queued","waiting","pending","in_progress"}
            and b.get("conclusion") is None and now<=clock()<fact["expires"])
    target=root/f"presense-stock-enrollment-inputs-{child}"
    target.mkdir(mode=0o700)
    held=canonical({"source":plan.enrollment_commit,"run_id":child,"kickoff_id":plan.kickoff_run,
        "workflow_id":plan.enrollment_workflow,"witness_workflow_id":plan.kickoff_workflow,
        "child_nonce":fact["nonce"],"reviewed_statement_sha256":plan.subject_sha256})
    create(target,POLICY,held); create(target,REVIEWED,statement)
    output(root,env,{"policy_sha256":digest(held)})

def exact_pending_review(rows):
    require(type(rows) is list and all(type(row) is dict and type(row.get("environment")) is dict for row in rows))
    if not rows:
        return False
    require(len(rows)==1)
    item=rows[0]
    e=item["environment"]
    named=item.get("reviewers")
    require(e.get("id")==ENV_ID and e.get("name")==ENVIRONMENT and type(named) is list and len(named)==1
            and type(named[0]) is dict and named[0].get("type")=="User"
            and (named[0].get("reviewer") or {}).get("id")==OWNER_ID)
    return True

def owner_packet_note(read,fetch,env,root,plan,clock):
    child=decimal(env.get("STOCK_ENROLLMENT_CHILD"))
    aid=decimal(env.get("STOCK_ENROLLMENT_PACKET_ID"))
    outer=artifact_sha(env.get("STOCK_ENROLLMENT_PACKET_SHA256"))
    policy_sha=artifact_sha(env.get("STOCK_ENROLLMENT_PACKET_POLICY_SHA256"))
    leaf=f"presense-stock-enrollment-inputs-{child}"
    staged=root/leaf
    require(staged.resolve(strict=True)==staged)
    exact_policy=exact_file(staged,POLICY,4096)
    exact_statement=exact_file(staged,REVIEWED,8192)
    route=api_path(f"/actions/artifacts/{aid}")
    metadata=read.json(route); anchor=metadata.get("workflow_run") or {}; n=metadata.get("size_in_bytes")
    require(metadata.get("id")==aid and metadata.get("name")==leaf and metadata.get("expired") is False
            and metadata.get("digest")=="sha256:"+outer and integer(n) and n<=32768
            and anchor.get("id")==plan.kickoff_run and anchor.get("head_sha")==plan.enrollment_commit
            and anchor.get("head_branch")=="main" and anchor.get("repository_id")==REPO_ID
            and anchor.get("head_repository_id")==REPO_ID)
    downloaded=fetch(route+"/zip",32768)
    require(type(downloaded) is bytes and len(downloaded)==n and digest(downloaded)==outer)
    expected={POLICY:exact_policy,REVIEWED:exact_statement}
    with ZipFile(io.BytesIO(downloaded)) as zipper:
        rows=zipper.infolist()
        require(len(rows)==2 and {z.filename for z in rows}==set(expected)
                and all(z.file_size==len(expected[z.filename]) and not z.flag_bits&1
                    and stat.S_IFMT(z.external_attr>>16) in {0,stat.S_IFREG} for z in rows))
        require(all(zipper.read(z)==expected[z.filename] for z in rows))
    require(read.json(route)==metadata and digest(exact_policy)==policy_sha
            and digest(exact_statement)==plan.subject_sha256)
    witness=json.loads(exact_file(root,WITNESS_LEAF,4096),object_pairs_hook=unique)
    p=json.loads(exact_policy,object_pairs_hook=unique)
    now=clock()
    require(type(p) is dict and set(p)=={"source","run_id","kickoff_id","workflow_id","witness_workflow_id",
                                       "child_nonce","reviewed_statement_sha256"}
            and p["source"]==plan.enrollment_commit and p["run_id"]==child and p["kickoff_id"]==plan.kickoff_run
            and p["workflow_id"]==plan.enrollment_workflow and p["witness_workflow_id"]==plan.kickoff_workflow
            and p["reviewed_statement_sha256"]==plan.subject_sha256 and hex_id(p["child_nonce"],64)
            and witness.get("child_id")==child and witness.get("nonce")==p["child_nonce"]
            and integer(witness.get("issued")) and integer(witness.get("expires"))
            and witness["issued"]<=utc(metadata["created_at"])<=now<witness["expires"])
    subject=reviewed_subject(exact_statement,plan.subject_sha256,now)
    observe_release(read,subject["Authority"]["Immutable"])
    current=rest(read,f"/actions/runs/{child}/attempts/1")
    workflow=rest(read,f"/actions/workflows/{plan.enrollment_workflow}")
    active_owner(read,env,plan)
    require(current.get("id")==child and current.get("status") in {"pending","queued","waiting","in_progress"}
            and current.get("conclusion") is None
            and observed_run(normalize_stock_enrollment_path(current,ENROLLMENT,True),workflow,ENROLLMENT,
                             plan.enrollment_workflow,plan.enrollment_commit,BOT_ID,"Bot",BOT_LOGIN)
            and clock()<witness["expires"])
    cutoff=time.monotonic()+12
    visible=False
    # Propagation may briefly show queued. Read only the already returned child
    # a bounded number of times; never treat an empty pending set as approval.
    for _ in range(3):
        require(time.monotonic()<cutoff and clock()<witness["expires"])
        visible=exact_pending_review(rest(read,f"/actions/runs/{child}/pending_deployments"))
        if visible: break
        time.sleep(1)
    require(visible and time.monotonic()<cutoff and clock()<witness["expires"])
    return f"presense-stock-enrollment-v1 artifact={aid} outer={outer} policy={policy_sha}"

def main(mode,env):
    require(sys.platform=="linux" and mode in {"prepare","dispatch","pack","review"})
    root=root_dir(env); plan,approval=policy(env,root); read=GitHubRead(env)
    fetch=lambda p,c:get_binary(env,p,c)
    clock=lambda:int(time.time())
    original=active_owner(read,env,plan)
    if mode=="review":
        note=owner_packet_note(read,fetch,env,root,plan,clock)
        # This public-safe approval comment identifies pre-reviewed artifacts;
        # it neither signs, supplies a credential, nor approves the child.
        print(note)
        return
    reader_origin(read,plan)
    with load_original_material(read,plan,fetch) as (fd,subject,bundle):
        if mode=="prepare":
            start,end,_,_,_=preverify_kickoff(read,clock,plan,fd,subject,bundle)
            active_owner(read,env,plan)
            require(start<=clock()<end)
            create(root,CLAIM_LEAF,canonical(marker(plan,approval,start,end)))
        elif mode=="dispatch":
            wall_start=time.time()
            tick_start=time.monotonic()
            reserve,end=consume_remote_claim(read,fetch,env,root,plan,approval,clock(),original)
            tick_end=tick_start+(end-wall_start)
            via=HeldEnrollmentDispatch(lambda *x:fixed_post(env,plan,wall_start,end,tick_end,*x),
                                       reserve,plan.kickoff_run,plan.enrollment_workflow)
            witness=run_verified_kickoff(read,clock,plan,fd,subject,bundle,via,original_cutoff=end)
            create(root,WITNESS_LEAF,canonical(witness))
            output(root,env,{"child_id":str(witness["child_id"])})
        else:
            pack(read,fetch,env,root,plan,subject,clock)

if __name__=="__main__":
    try:
        require(len(sys.argv)==2)
        main(sys.argv[1],os.environ.copy())
    except Exception:
        sys.exit("Original stock enrollment kickoff refused; no approved output.")
