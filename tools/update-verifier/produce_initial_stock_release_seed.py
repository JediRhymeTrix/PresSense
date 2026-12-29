"""Produce the exact commissioning seed within its original protected stock release run."""
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import sys
import tempfile
import time
from contextlib import ExitStack

from alpha_solo_commission import OWNER_ID, REPO, REPO_ID, REF
from initial_alpha_commission_kickoff import SEED_POLICY
from initial_alpha_commission_intake import REVIEWED, ScopeRead
from initial_alpha_commission_kickoff_pack import original_run, record_path
from initial_alpha_commission_subject import (
    api_path, hex_id, require, reviewed_subject, unique,
)
import stock_first_immutable_readback as seal

JOB="produce-initial-stock-commissioning-seed"


def held_leaf(stack, root, name, limit):
    f=stack.enter_context(os.fdopen(os.open(root/name,os.O_RDONLY|os.O_NOFOLLOW),"rb"))
    s=os.fstat(f.fileno())
    require(stat.S_ISREG(s.st_mode) and s.st_nlink==1 and 0<s.st_size<=limit)
    return f


def read_leaf(stack, root, name, limit):
    f=held_leaf(stack,root,name,limit)
    raw=f.read(limit+1)
    require(len(raw)==os.fstat(f.fileno()).st_size)
    return raw


def current_original(read,env,run,commit):
    require((env.get("GITHUB_REPOSITORY"),env.get("GITHUB_REPOSITORY_ID"),env.get("GITHUB_REF"),
             env.get("GITHUB_REF_PROTECTED"),env.get("GITHUB_EVENT_NAME"),env.get("GITHUB_RUN_ATTEMPT"),
             env.get("GITHUB_ACTOR_ID"),env.get("GITHUB_JOB"),env.get("RUNNER_OS"),
             env.get("RUNNER_ENVIRONMENT"),env.get("GITHUB_WORKFLOW_REF"),env.get("GITHUB_WORKFLOW_SHA"),
             env.get("GITHUB_RUN_ID"),env.get("GITHUB_SHA"))==
            (REPO,str(REPO_ID),REF,"true","workflow_dispatch","1",str(OWNER_ID),JOB,"Linux","github-hosted",
             f"{REPO}/{seal.WORKFLOW_PATH}@{REF}",commit,str(run),commit))
    require(env.get("STOCK_FIRST_EXPLICIT_OPT_IN")=="true" and env.get("ORDINARY_PUBLISH")=="false")
    record_path(read,seal.WORKFLOW_ID,seal.WORKFLOW_PATH)
    original=original_run(read,run,seal.WORKFLOW_PATH,seal.WORKFLOW_ID,commit,OWNER_ID)
    require(original.get("status")=="in_progress" and original.get("conclusion") is None
            and original.get("head_branch")=="main")
    # Post-publication seed step only: official publish must already be complete.
    jobs=read.json(api_path(f"/actions/runs/{run}/attempts/1/jobs?per_page=100"))
    rows=jobs.get("jobs")
    require(type(rows) is list and len(rows)==jobs.get("total_count"))
    def unique_job(name,status,conclusion):
        q=[j for j in rows if j.get("name")==name]
        require(len(q)==1 and q[0].get("status")==status and q[0].get("conclusion")==conclusion
                and q[0].get("head_sha")==commit and q[0].get("run_id")==run
                and q[0].get("run_attempt")==1)
    unique_job("publish-stock-first","completed","success")
    unique_job(JOB,"in_progress",None)
    unique_job("managed-alpha-provenance","completed","success")


def produce(read,env,root,out,clock=time.time,*,stock_receipt=None):
    expected={k:env.get(k) for k in ("STOCK_SEED_POLICY_SHA256","STOCK_SEED_STAGE_SHA256",
                                     "STOCK_SEED_VERIFIER_SHA256","STOCK_SEED_CORE_MANIFEST_SHA256")}
    require(env.get("GITHUB_JOB")==JOB and all(hex_id(v,64) for v in expected.values()))
    require(sys.platform=="linux" and root.is_absolute() and root.resolve(strict=True)==root
            and out.is_absolute() and out.parent.resolve(strict=True)==out.parent
            and not out.exists() and not out.is_relative_to(root))
    require(stock_receipt is not None and stock_receipt.is_absolute()
            and stock_receipt.resolve(strict=True)==stock_receipt
            and (stock_receipt/"stock-provenance").resolve(strict=True)==stock_receipt/"stock-provenance")
    with ExitStack() as stack:
        raw=read_leaf(stack,root,SEED_POLICY,4096)
        require(hashlib.sha256(raw).hexdigest()==expected["STOCK_SEED_POLICY_SHA256"])
        p=json.loads(raw,object_pairs_hook=unique)
        require(type(p) is dict and set(p)=={"source","commissioner","owner_workflow","enrollment",
                                           "enrollment_blob","subject_sha256"}
                and hex_id(p["source"],40) and hex_id(p["subject_sha256"],64)
                and hex_id(p["enrollment_blob"],40)
                and all(type(p[k]) is int and 0<p[k]<10**19 for k in ("commissioner","owner_workflow","enrollment"))
                and len({p["commissioner"],p["owner_workflow"],p["enrollment"]})==3)
        subject=read_leaf(stack,root,REVIEWED,8192)
        d=reviewed_subject(subject,p["subject_sha256"],int(clock()))
        a=d["Authority"]
        release=a["Immutable"]
        v = tuple(int(x) for x in re.findall(r"[0-9]+",release["Tag"]))
        require(v < (0,2,0,18))
        require(a["WorkflowCommit"]==p["source"] and a["Held"]["CoreManifest"]==expected["STOCK_SEED_CORE_MANIFEST_SHA256"])
        run=int(env.get("GITHUB_RUN_ID","0"))
        current_original(read,env,run,release["Commit"])
        s=read_leaf(stack,stock_receipt,"stock-stage.json",4096)
        bundles={k:read_leaf(stack,stock_receipt/"stock-provenance",k+".sigstore.json",256*1024) for k in seal.BUNDLE_FIELDS}
        verifier=held_leaf(stack,root,"stock-build-readback",96*1024*1024)
        meta=os.fstat(verifier.fileno())
        require(meta.st_uid==0 and not meta.st_mode&0o022 and meta.st_mode&stat.S_IXUSR
                and hashlib.file_digest(verifier,"sha256").hexdigest()==expected["STOCK_SEED_VERIFIER_SHA256"])
        checked=seal._verify_release_after_run_gate(read,s,
             expected_stage_sha=expected["STOCK_SEED_STAGE_SHA256"],release_id=release["ReleaseID"],
             workflow_run=run,bundles=bundles,verifier=f"/proc/{os.getpid()}/fd/{verifier.fileno()}",
             expected_core_manifest=expected["STOCK_SEED_CORE_MANIFEST_SHA256"],
             verifier_env={"PATH":"/usr/bin:/bin"},observe=lambda reader,n,source: current_original(reader,env,n,source))
        verifier.seek(0)
        require(checked["immutable"]==release and checked["build_run"]==run
                and hashlib.file_digest(verifier,"sha256").hexdigest()==expected["STOCK_SEED_VERIFIER_SHA256"])
        current_original(read,env,run,release["Commit"])
        reviewed_subject(subject,p["subject_sha256"],int(clock()))
        with tempfile.TemporaryDirectory(prefix=".stock-seed-",dir=out.parent) as tmp:
            stage=Path(tmp)/"seed"
            stage.mkdir()
            for name,value in ((SEED_POLICY,raw),(REVIEWED,subject)):
                with (stage/name).open("xb") as f: f.write(value)
            require(not out.exists())
            import ctypes as c
            rename=c.CDLL(None,use_errno=True).renameat2
            rename.argtypes=(c.c_int,c.c_char_p,c.c_int,c.c_char_p,c.c_uint)
            rename.restype=c.c_int
            require(rename(-100,os.fsencode(stage),-100,os.fsencode(out),1)==0)


if __name__=="__main__":
    if len(sys.argv)!=4:
        sys.exit("Usage: produce_initial_stock_release_seed.py approved-inputs fresh-output independently-verified-stock-receipt")
    try:
        produce(ScopeRead(os.environ),os.environ,Path(sys.argv[1]),Path(sys.argv[2]),stock_receipt=Path(sys.argv[3]))
    except (ValueError,OSError) as e:
        sys.exit(f"Stock commissioning seed refused: {e}")
