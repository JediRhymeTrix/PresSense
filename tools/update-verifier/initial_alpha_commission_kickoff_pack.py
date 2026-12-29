"""Emit the exact immutable input carrier for an already witnessed stock kickoff.

No dispatch, signing, enrollment, path/source resolver or default activation.
The real protected kickoff invokes this after its one owner-bound bot dispatch
and after it receives the authentic upload result for the original witness.
"""
import hashlib
import io
import json
from pathlib import Path
import re
import stat
from zipfile import ZipFile

from alpha_solo_commission import BOT_ID, BOT_LOGIN, ENVIRONMENT, OWNER_ID, REF, REPO, REPO_ID, WITNESS, WORKFLOW
from initial_alpha_commission_intake import ENV_ID, POLICY, REVIEWED
from initial_alpha_commission_subject import ENROLLMENT_PATH, hex_id, integer, observe_release, reviewed_subject, require
from managed_alpha_solo_observer import api_path, protected_environment, unique

WITNESS_LEAF="initial-alpha-commissioning-kickoff.json"


def record_path(read,n,name):
    row=read.json(api_path(f"/actions/workflows/{n}"))
    require(row.get("id")==n and row.get("path")==name and row.get("state")=="active")


def actor(run,who):
    return all((run.get(key) or {}).get("id")==who
             and (run.get(key) or {}).get("type")==("User" if who==OWNER_ID else "Bot")
             and (who==OWNER_ID or (run.get(key) or {}).get("login")==BOT_LOGIN)
             for key in ("actor","triggering_actor"))


def original_run(read,n,path,workflow,source,kind):
    row=read.json(api_path(f"/actions/runs/{n}"))
    require(row.get("id")==n and row.get("workflow_id")==workflow and row.get("run_attempt")==1
        and row.get("path") in {path,path+"@main"} and row.get("event")=="workflow_dispatch"
        and row.get("head_branch")=="main" and row.get("head_sha")==source
        and all((row.get(key) or {}).get("id")==REPO_ID for key in ("repository","head_repository"))
        and actor(row,kind))
    return row


def witnessed_child(read,item,sha,kickoff,child,source,scope,release):
    path=api_path(f"/actions/artifacts/{item}")
    info=read.json(path)
    wf=info.get("workflow_run") or {}
    n=info.get("size_in_bytes")
    require(info.get("id")==item and info.get("name")=="initial-alpha-commissioning-kickoff"
            and info.get("digest")=="sha256:"+sha and info.get("expired") is False
            and type(n) is int and 0<n<=16384 and wf.get("id")==kickoff and wf.get("head_branch")=="main"
            and wf.get("head_sha")==source and wf.get("head_repository_id")==REPO_ID)
    raw=read.bytes(path+"/zip")
    require(type(raw) is bytes and len(raw)==n and hashlib.sha256(raw).hexdigest()==sha)
    with ZipFile(io.BytesIO(raw)) as z:
        entries=z.infolist()
        require(len(entries)==1 and entries[0].filename==WITNESS_LEAF and 0<entries[0].file_size<=4096
            and not entries[0].flag_bits&1 and stat.S_IFMT(entries[0].external_attr>>16) in {0,stat.S_IFREG})
        actual=json.loads(z.read(entries[0]),object_pairs_hook=unique)
    expected={"repository_id":REPO_ID,"kickoff_id":kickoff,"kickoff_attempt":1,"dispatch_returned_run_id":child,
              "child_attempt":1,"source":source,"ref":REF,"release_id":release,"profile_sha256":scope}
    require(type(actual) is dict and actual=={**expected,"nonce":actual.get("nonce")}
            and all(type(actual[k]) is type(v) for k,v in expected.items()) and hex_id(actual.get("nonce"),64)
            and read.json(path)==info)


def prepare_review_pack(*,read,env,clock,approved_static_policy,subject,static_sha,
                        commissioner,owner_workflow,enrollment,expected_enrollment_blob,
                        original_child,witness_artifact,witness_archive):
    # This is an activation-required protected invocation. The caller's
    # approved static policy is independently held and exactly binds the stock
    # subject digest. The latest kickoff run is never searched or inferred.
    pins=approved_static_policy
    require(type(pins) is bytes and 0<len(pins)<=4096 and hex_id(static_sha,64)
          and hashlib.sha256(pins).hexdigest()==static_sha)
    p=json.loads(pins,object_pairs_hook=unique)
    require(type(p) is dict and set(p)=={"source","commissioner","owner_workflow","enrollment","enrollment_blob","subject_sha256"}
            and p["commissioner"]==commissioner and p["owner_workflow"]==owner_workflow and p["enrollment"]==enrollment
            and p["enrollment_blob"]==expected_enrollment_blob and hex_id(p["subject_sha256"],64)
            and all(integer(x) for x in (commissioner,owner_workflow,enrollment,original_child,witness_artifact))
            and len({commissioner,owner_workflow,enrollment})==3 and hex_id(expected_enrollment_blob,40)
            and hex_id(witness_archive,64))
    source=env.get("GITHUB_SHA")
    run=env.get("GITHUB_RUN_ID","")
    require(hex_id(source,40) and p["source"]==source and re.fullmatch(r"[1-9][0-9]{0,18}",run)
            and (env.get("GITHUB_REPOSITORY"),env.get("GITHUB_REPOSITORY_ID"),env.get("GITHUB_REF"),
                 env.get("GITHUB_REF_PROTECTED"),env.get("GITHUB_EVENT_NAME"),env.get("GITHUB_RUN_ATTEMPT"),
                 env.get("GITHUB_ACTOR_ID"),env.get("RUNNER_ENVIRONMENT"),env.get("RUNNER_OS"))==
                (REPO,str(REPO_ID),REF,"true","workflow_dispatch","1",str(OWNER_ID),"github-hosted","Linux")
            and env.get("GITHUB_WORKFLOW_REF")==f"{REPO}/{WITNESS}@{REF}" and env.get("GITHUB_WORKFLOW_SHA")==source)
    kickoff=int(run)
    require(kickoff!=original_child)
    protected_environment(read,ENVIRONMENT,ENV_ID)
    authority=reviewed_subject(subject,p["subject_sha256"],clock())["Authority"]
    release=authority["Immutable"]
    initial=observe_release(read,release)
    for wf,path in ((owner_workflow,WITNESS),(commissioner,WORKFLOW),(enrollment,ENROLLMENT_PATH)):
        record_path(read,wf,path)
    branch=read.json(api_path("/branches/main"))
    require(branch.get("protected") is True and (branch.get("commit") or {}).get("sha")==source)
    mounted=read.json(api_path(f"/contents/{ENROLLMENT_PATH}?ref={authority['WorkflowCommit']}"))
    require(mounted.get("type")=="file" and mounted.get("path")==ENROLLMENT_PATH
          and mounted.get("sha")==expected_enrollment_blob)
    own=original_run(read,kickoff,WITNESS,owner_workflow,source,OWNER_ID)
    bot=original_run(read,original_child,WORKFLOW,commissioner,source,BOT_ID)
    require(own.get("status")=="in_progress" and own.get("conclusion") is None
            and bot.get("status") in {"queued","pending","waiting","in_progress"} and bot.get("conclusion") is None)
    witnessed_child(read,witness_artifact,witness_archive,kickoff,original_child,source,p["subject_sha256"],release["ReleaseID"])
    require(initial==observe_release(read,release))
    reviewed_subject(subject,p["subject_sha256"],clock())
    policy={"source":source,"commissioner_workflow_id":commissioner,"witness_workflow_id":owner_workflow,
           "environment_id":ENV_ID,"original_kickoff_run":kickoff,"bot_child_run":original_child,
           "witness_artifact":witness_artifact,"witness_archive_sha256":witness_archive,
           "enrollment_workflow":enrollment,"enrollment_workflow_blob":expected_enrollment_blob,
           "reviewed_statement_sha256":p["subject_sha256"]}
    raw=json.dumps(policy,sort_keys=True,separators=(",",":"),ensure_ascii=True).encode("ascii")
    root=Path(env["RUNNER_TEMP"])
    require(root.is_absolute() and root.resolve(strict=True)==root)
    pending=root/f"presense-stock-commissioning-inputs-{original_child}"
    pending.mkdir(mode=0o700,exist_ok=False)
    for name,data in ((POLICY,raw),(REVIEWED,subject)):
        with (pending/name).open("xb") as stream:
            require(stream.write(data)==len(data))
    return pending,hashlib.sha256(raw).hexdigest()


if __name__=="__main__":
    raise SystemExit(1)
