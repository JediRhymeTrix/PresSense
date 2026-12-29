"""Actual read-only GitHub worker intake for the protected Role4 signer."""
import base64
import hashlib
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
from zipfile import ZipFile

from alpha_solo_commission import BOT_ID, BOT_LOGIN, OWNER_ID, REF, REPO, REPO_ID
ENVIRONMENT="initial-alpha-enrollment"
WORKFLOW=".github/workflows/initial-alpha-enrollment.yml"
from initial_alpha_enrollment_job import prepare_enrollment
from initial_alpha_commission_subject import reviewed_subject, require
from managed_alpha_solo_observer import api_path, protected_environment, unique

ENV_ID=32358575995
POLICY="initial-alpha-enrollment-held-policy.json"
REVIEWED="initial-alpha-commissioning-reviewed-subject.json"
MAX_PACK=32768
MAX_JSON=4*1024*1024


class ScopeRead:
    def __init__(self,env):
        require(bool(env.get("GH_TOKEN")))
        self.env=dict(env)

    def bytes(self,path):
        require(path==f"repos/{REPO}" or path.startswith(f"repos/{REPO}/"))
        cap=MAX_PACK if path.endswith("/zip") else MAX_JSON
        late=Event()
        with subprocess.Popen(["gh","api","--hostname","github.com","--method","GET",
                "-H","X-GitHub-Api-Version: 2026-03-10",path],env=self.env,
                stdout=subprocess.PIPE,stderr=subprocess.DEVNULL) as proc:
            def stop():
                late.set()
                if proc.poll() is None:
                    proc.kill()
            timer=Timer(25,stop)
            timer.daemon=True
            timer.start()
            try:
                raw=proc.stdout.read(cap+1)
                require(len(raw)<=cap and proc.wait(timeout=3)==0 and not late.is_set())
            finally:
                timer.cancel()
                if proc.poll() is None:
                    proc.kill()
        return raw

    def json(self,path):
        return json.loads(self.bytes(path),object_pairs_hook=unique)


def owner_review(read,run):
    rows=read.json(api_path(f"/actions/runs/{run}/approvals"))
    require(type(rows) is list and all(type(r) is dict and type(r.get("environments")) is list
                  and all(type(e) is dict for e in r["environments"]) for r in rows))
    hits=[r for r in rows if any(e.get("id")==ENV_ID or e.get("name")==ENVIRONMENT for e in r["environments"])]
    require(len(hits)==1)
    r=hits[0]
    envs=r["environments"]
    u=r.get("user") or {}
    require(len(envs)==1 and envs[0].get("id")==ENV_ID and envs[0].get("name")==ENVIRONMENT
            and r.get("state")=="approved" and u.get("id")==OWNER_ID and u.get("type")=="User")
    text=r.get("comment")
    match=re.fullmatch(r"presense-stock-enrollment-v1 artifact=([1-9][0-9]{0,18}) outer=([a-f0-9]{64}) policy=([a-f0-9]{64})",text) \
          if type(text) is str and len(text)<=256 else None
    require(match is not None and all(int(x,16)>0 for x in match.groups()[1:]))
    return text,int(match[1]),match[2],match[3]


def held_review_inputs(read,env,now):
    run_text=env.get("GITHUB_RUN_ID","")
    source=env.get("GITHUB_SHA","")
    require(re.fullmatch(r"[1-9][0-9]{0,18}",run_text) and re.fullmatch(r"[a-f0-9]{40}",source)
            and (env.get("GITHUB_REPOSITORY"),env.get("GITHUB_REPOSITORY_ID"),env.get("GITHUB_REF"),
                 env.get("GITHUB_REF_PROTECTED"),env.get("GITHUB_ACTOR_ID"),env.get("GITHUB_EVENT_NAME"),
                 env.get("GITHUB_RUN_ATTEMPT"),env.get("RUNNER_OS"),env.get("RUNNER_ENVIRONMENT"))==
                (REPO,str(REPO_ID),REF,"true",str(BOT_ID),"workflow_dispatch","1","Linux","github-hosted")
            and env.get("GITHUB_WORKFLOW_REF")==f"{REPO}/{WORKFLOW}@{REF}" and env.get("GITHUB_WORKFLOW_SHA")==source)
    run=int(run_text)
    current=read.json(api_path(f"/actions/runs/{run}"))
    branch=read.json(api_path("/branches/main"))
    expected_path=current.get("path")
    require(current.get("id")==run and current.get("status")=="in_progress" and current.get("run_attempt")==1
             and current.get("event")=="workflow_dispatch" and current.get("head_branch")=="main"
             and current.get("head_sha")==source and expected_path in {WORKFLOW,WORKFLOW+"@main"}
             and all((current.get(x) or {}).get("id")==REPO_ID for x in ("repository","head_repository"))
             and all((current.get(x) or {}).get("id")==BOT_ID and (current.get(x) or {}).get("type")=="Bot"
                  and (current.get(x) or {}).get("login")==BOT_LOGIN for x in ("actor","triggering_actor"))
             and branch.get("protected") is True and (branch.get("commit") or {}).get("sha")==source)
    protected_environment(read,ENVIRONMENT,ENV_ID)
    original=owner_review(read,run)
    _,ident,archive_sha,policy_sha=original
    route=api_path(f"/actions/artifacts/{ident}")
    before=read.json(route)
    wrap=before.get("workflow_run") or {}
    size=before.get("size_in_bytes")
    require(before.get("id")==ident and before.get("name")==f"presense-stock-enrollment-inputs-{run}"
            and before.get("expired") is False and before.get("digest")=="sha256:"+archive_sha
            and type(size) is int and 0<size<=MAX_PACK and wrap.get("head_sha")==source
            and wrap.get("head_branch")=="main" and wrap.get("head_repository_id")==REPO_ID)
    transport=read.bytes(route+"/zip")
    require(type(transport) is bytes and len(transport)==size and hashlib.sha256(transport).hexdigest()==archive_sha)
    with ZipFile(io.BytesIO(transport)) as opened:
        rows=opened.infolist()
        require(len(rows)==2 and {x.filename for x in rows}=={POLICY,REVIEWED}
                and all(0<x.file_size<=(4096 if x.filename==POLICY else 8192)
                      and not x.flag_bits&1 and stat.S_IFMT(x.external_attr>>16) in {0,stat.S_IFREG} for x in rows))
        raw=opened.read(POLICY)
        subject=opened.read(REVIEWED)
    require(hashlib.sha256(raw).hexdigest()==policy_sha)
    p=json.loads(raw,object_pairs_hook=unique)
    require(type(p) is dict and set(p)=={
        "source","run_id","kickoff_id","workflow_id","witness_workflow_id","child_nonce","reviewed_statement_sha256"}
        and p["run_id"]==run and p["source"]==source and p["kickoff_id"]==wrap.get("id")
        and p["workflow_id"]==current.get("workflow_id")
        and read.json(route)==before and owner_review(read,run)==original)
    reviewed_subject(subject,p["reviewed_statement_sha256"],now)
    return p,subject

def main():
    env=os.environ
    live=ScopeRead(env)
    clock=lambda:int(time.time())
    p,subject=held_review_inputs(live,env,clock())
    exact=prepare_enrollment(live,clock,subject,p["reviewed_statement_sha256"],
        enrollment_source=p["source"],kickoff_id=p["kickoff_id"],run_id=p["run_id"],
        workflow_id=p["workflow_id"],witness_workflow_id=p["witness_workflow_id"],
        environment_id=ENV_ID,child_nonce=p["child_nonce"])
    root=Path(env["RUNNER_TEMP"])
    out=Path(env["GITHUB_OUTPUT"])
    require(root.is_absolute() and root.resolve(strict=True)==root
            and out.is_absolute() and out.parent==root/"_runner_file_commands"
            and re.fullmatch(r"set_output_[a-f0-9-]{36}",out.name)
            and out.is_file() and out.resolve(strict=True)==out and out.stat().st_size==0)
    with out.open("ab") as stream:
        stream.write(("subject_b64="+base64.b64encode(exact).decode("ascii")+"\n"+
                      "subject_sha256="+hashlib.sha256(exact).hexdigest()+"\n").encode("ascii"))

if __name__=="__main__":
    try:
        main()
    except Exception:
        sys.exit(1)