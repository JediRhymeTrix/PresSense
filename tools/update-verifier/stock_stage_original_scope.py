"""Read-only, officially corroborated custody for the original stock stage."""
from contextlib import ExitStack
import hashlib
import io
import json
import os
from pathlib import Path
import re
import stat
import time
from zipfile import ZipFile

from alpha_solo_commission import BOT_ID, OWNER_ID, REPO, REPO_ID
from initial_alpha_commission_kickoff_pack import original_run, record_path
from initial_alpha_commission_subject import hex_id, integer, require
from managed_alpha_solo_observer import GitHubRead, api_path, protected_environment, unique, utc

RELEASE_ID=438364100
RELEASE=".github/workflows/release.yml"
BUILD=".github/workflows/managed-windows-build.yml"
ENV="managed-windows-offline-build"
ENV_ID=32358568125
BASE=Path("/var/lib/presense-stock-review")


NATIVE="native-frozen"
LATE_RECEIPT="approved-late-freeze-receipt.json"
NATIVE_REVIEW="independent-freeze-review.json"
FREEZE_PLAN="approved-freeze.json"
CORE_FILES={"pressense-launcher.exe","pressense-desktop.exe","pressensectl.exe","pressense.exe"}
COMPANION_FILES={f"pressense-update-{name}.exe" for name in ("verifier","metadata","artifact")}
MANIFESTS={"core-manifest.json","companion-manifest.json","launcher-custody.json"}
COMPILE_LEAF="core-manifest.json"
COMPILE_UPLOAD="Retain the exact hosted compiler core manifest"


def hosted_core_manifest(read,artifact,metadata,pin,expected):
    route=api_path(f"/actions/artifacts/{artifact}")
    raw=read.bytes(route+"/zip")
    require(type(raw) is bytes and 0<len(raw)<=32768 and len(raw)==metadata["size_in_bytes"]
            and hashlib.sha256(raw).hexdigest()==pin)
    with ZipFile(io.BytesIO(raw)) as archive:
        rows=archive.infolist()
        require(len(rows)==1 and rows[0].filename==COMPILE_LEAF and 0<rows[0].file_size<=16384
                and not rows[0].flag_bits&1 and stat.S_IFMT(rows[0].external_attr>>16) in {0,stat.S_IFREG})
        exact=archive.read(rows[0])
    require(hashlib.sha256(exact).hexdigest()==expected and read.json(route)==metadata)


def _read_protected(directory,name,limit=8192):
    flags=os.O_RDONLY|os.O_NOFOLLOW|os.O_NONBLOCK
    with os.fdopen(os.open(name,flags,dir_fd=directory),"rb") as stream:
        fd=stream.fileno()
        st=os.fstat(fd)
        require(stat.S_ISREG(st.st_mode) and st.st_uid==0 and st.st_nlink==1 and not st.st_mode&0o022
                and st.st_dev==os.fstat(directory).st_dev and os.fstatvfs(fd).f_flag&os.ST_RDONLY
                and 0<st.st_size<=limit)
        raw=stream.read(limit+1)
        require(len(raw)==st.st_size)
        return raw


def _held_tree(native,flags):
    require(set(os.listdir(native))==MANIFESTS|{"core","companions"})
    device=os.fstat(native).st_dev
    limits=[(native,MANIFESTS,16384)]
    with ExitStack() as stack:
        for name,expected in (("core",CORE_FILES),("companions",COMPANION_FILES)):
            child=os.open(name,flags,dir_fd=native)
            stack.callback(os.close,child)
            st=os.fstat(child)
            require(st.st_dev==device and st.st_uid==0 and not st.st_mode&0o022
                    and os.fstatvfs(child).f_flag&os.ST_RDONLY and set(os.listdir(child))==expected)
            limits.append((child,expected,96*1024*1024))
        for directory,expected,max_bytes in limits:
            for name in sorted(expected):
                fd=os.open(name,os.O_RDONLY|os.O_NOFOLLOW|os.O_NONBLOCK|os.O_CLOEXEC,dir_fd=directory)
                try:
                    st=os.fstat(fd)
                    require(stat.S_ISREG(st.st_mode) and st.st_dev==device and st.st_uid==0 and st.st_nlink==1
                            and not st.st_mode&0o022 and os.fstatvfs(fd).f_flag&os.ST_RDONLY and 0<st.st_size<=max_bytes)
                finally:
                    os.close(fd)


def administered(scope_root, run_id):
    """Read the existing independent mount; this code cannot provision it."""
    require(scope_root==BASE and integer(run_id))
    flags=os.O_RDONLY|os.O_NOFOLLOW|os.O_DIRECTORY|os.O_CLOEXEC
    with ExitStack() as stack:
        f=os.open("/",flags)
        stack.callback(os.close,f)
        for part in (*scope_root.parts[1:],str(run_id)):
            f=os.open(part,flags,dir_fd=f)
            stack.callback(os.close,f)
            st=os.fstat(f)
            require(st.st_uid==0 and not st.st_mode&0o022 and stat.S_ISDIR(st.st_mode))
        require(os.fstatvfs(f).f_flag&os.ST_RDONLY)
        native=os.open(NATIVE,flags,dir_fd=f)
        stack.callback(os.close,native)
        st=os.fstat(native)
        require(st.st_uid==0 and not st.st_mode&0o022 and st.st_dev==os.fstat(f).st_dev
                and os.fstatvfs(native).f_flag&os.ST_RDONLY)
        _held_tree(native,flags)
        return (_read_protected(f,"approved-original-stage.json"),
                (_read_protected(f,FREEZE_PLAN),_read_protected(f,LATE_RECEIPT),_read_protected(f,NATIVE_REVIEW)),
                scope_root/str(run_id)/NATIVE)


def _canonical(raw,keys,schema):
    require(type(raw) is bytes and 0<len(raw)<=8192)
    obj=json.loads(raw,object_pairs_hook=unique)
    require(type(obj) is dict and set(obj)==keys and obj["schema"]==schema
            and json.dumps(obj,sort_keys=True,separators=(",",":")).encode("ascii")==raw)
    return obj


def native_freeze_evidence(value, raws):
    require(type(raws) is tuple and len(raws)==3 and all(type(raw) is bytes for raw in raws))
    plan,late,review=raws
    for raw,key in zip(raws,("native_freeze_plan","native_late_receipt","native_independent_review")):
        require(hashlib.sha256(raw).hexdigest()==value[key])
    f=_canonical(plan,{"schema","source","tree","run","core_sha256","companions_sha256","custody_sha256"},
                 "presense-original-stock-freeze-v1")
    l=_canonical(late,{"schema","source","tree","run","issued","expires","native_plan_sha256",
                        "native_custody_sha256","freeze_plan_sha256","independent_review_sha256"},
                 "presense-stock-original-late-freeze-v1")
    r=_canonical(review,{"schema","source","tree","run","native_custody_sha256","freeze_plan_sha256"},
                 "presense-independent-stock-freeze-review-v1")
    require(all(x["source"]==value["source"] and x["tree"]==value["tree"]
                and integer(x["run"]) and x["run"]==value["build_run"] for x in (f,l,r))
            and f["core_sha256"]==value["core_manifest"] and f["companions_sha256"]==value["companion_manifest"]
            and f["custody_sha256"]==l["native_custody_sha256"]==r["native_custody_sha256"]==value["launcher_custody"]
            and l["freeze_plan_sha256"]==r["freeze_plan_sha256"]==value["native_freeze_plan"]
            and l["independent_review_sha256"]==value["native_independent_review"]
            and l["native_plan_sha256"]==value["native_observation"]
            and integer(l["issued"]) and integer(l["expires"])
            and l["issued"]<=value["native_completed_at"]<l["expires"]
            and value["native_completed_at"]<=value["issued"])


def checked_scope(read,env,raw,now,approved_type,*,native_records=None,native_root=None,clock=None):
    value=json.loads(raw,object_pairs_hook=unique)
    keys={"schema","operation","issued","expires","release_run","source","tree","tag","build_run","build_workflow","build_job","build_runner",
          "compile_id","compile_sha256","portable_id","portable_sha256","core_manifest","companion_manifest",
          "native_freeze_plan","native_late_receipt","native_independent_review","native_observation","native_completed_at",
          "launcher_custody","portable_manifest","immutable_release_approved","public_artifact_audience_approved"}
    job=env.get("GITHUB_JOB")
    preflight=job=="stock-first-preflight"
    require(type(value) is dict and set(value)==keys
            and json.dumps(value,sort_keys=True,separators=(",",":")).encode("ascii")==raw
            and value["schema"]=="presense-original-stock-stage-custody-v2"
            and value["operation"]==("read-only-preflight" if preflight else "stock-first-publish")
            and value["immutable_release_approved"] is (not preflight)
            and value["public_artifact_audience_approved"] is (not preflight)
            and all(integer(value[k]) and value[k]<10**16 for k in
                    ("release_run","build_run","build_workflow","build_job","build_runner","compile_id","portable_id",
                     "issued","expires","native_completed_at"))
            and value["issued"]<=now<value["expires"]<=value["issued"]+3600
            and value["build_run"]!=value["release_run"] and value["compile_id"]!=value["portable_id"]
            and all(hex_id(value[k],40) for k in ("source","tree"))
            and all(hex_id(value[k],64) for k in ("compile_sha256","portable_sha256","core_manifest",
                    "companion_manifest","launcher_custody","portable_manifest","native_freeze_plan","native_late_receipt",
                    "native_independent_review","native_observation"))
            and value["compile_sha256"]!=value["portable_sha256"]
            and value["source"]==env.get("GITHUB_SHA")==env.get("GITHUB_WORKFLOW_SHA")
            and value["tag"]==env.get("RELEASE_TAG")
            and env.get("GITHUB_RUN_ID")==str(value["release_run"])
            and job in {"managed-alpha-provenance","publish-stock-first","stock-first-preflight"}
            and env.get("GITHUB_ACTOR_ID")==str(OWNER_ID)
            and env.get("GITHUB_REPOSITORY")==REPO and env.get("GITHUB_REPOSITORY_ID")==str(REPO_ID)
            and env.get("GITHUB_WORKFLOW_REF")==f"{REPO}/{RELEASE}@refs/heads/main"
            and env.get("GITHUB_REF")=="refs/heads/main" and env.get("GITHUB_REF_PROTECTED")=="true"
            and env.get("GITHUB_EVENT_NAME")=="workflow_dispatch" and env.get("GITHUB_RUN_ATTEMPT")=="1"
            and env.get("RUNNER_OS")=="Linux" and env.get("RUNNER_ENVIRONMENT")=="github-hosted"
            and env.get("STOCK_FIRST_EXPLICIT_OPT_IN")==("false" if preflight else "true")
            and (env.get("STOCK_FIRST_PREFLIGHT")=="true") is preflight and env.get("ORDINARY_PUBLISH")=="false")
    source=value["source"]
    require(native_root==BASE/str(value["release_run"])/NATIVE)
    native_freeze_evidence(value,native_records)
    record_path(read,RELEASE_ID,RELEASE)
    active=original_run(read,value["release_run"],RELEASE,RELEASE_ID,source,OWNER_ID)
    require(active.get("status")=="in_progress" and active.get("conclusion") is None)
    branch=read.json(api_path("/branches/main"))
    require(branch.get("protected") is True and branch.get("name")=="main"
            and (branch.get("commit") or {}).get("sha")==source)
    commit=read.json(api_path("/git/commits/"+source))
    require(commit.get("sha")==source and (commit.get("tree") or {}).get("sha")==value["tree"])
    record_path(read,value["build_workflow"],BUILD)
    prior=original_run(read,value["build_run"],BUILD,value["build_workflow"],source,BOT_ID)
    require(prior.get("status")=="completed" and prior.get("conclusion")=="success")
    protected_environment(read,ENV,ENV_ID)
    jobs=read.json(api_path(f"/actions/runs/{value['build_run']}/attempts/1/jobs?per_page=100"))
    rows=jobs.get("jobs")
    require(type(rows) is list and jobs.get("total_count")==len(rows))
    selected=[j for j in rows if j.get("id")==value["build_job"] and j.get("name")=="frozen-windows"]
    require(len(selected)==1 and selected[0].get("head_sha")==source and
            selected[0].get("run_id")==value["build_run"] and selected[0].get("run_attempt")==1 and
            selected[0].get("status")=="completed" and selected[0].get("conclusion")=="success"
            and selected[0].get("runner_id")==value["build_runner"]
            and selected[0].get("runner_group_name")=="GitHub Actions"
            and (selected[0].get("runner_name") or "").startswith("GitHub Actions ")
            and selected[0].get("labels")==["windows-2022"]
            and utc(selected[0]["completed_at"])<=value["native_completed_at"])
    uploaded=[step for step in selected[0].get("steps",[]) if step.get("name")==COMPILE_UPLOAD]
    require(len(uploaded)==1 and uploaded[0].get("status")=="completed"
            and uploaded[0].get("conclusion")=="success")
    approvals=read.json(api_path(f"/actions/runs/{value['build_run']}/approvals"))
    require(type(approvals) is list)
    rows=[x for x in approvals if any(e.get("id")==ENV_ID and e.get("name")==ENV
                                    for e in x.get("environments",[]))]
    require(len(rows)==1 and rows[0].get("state")=="approved" and
            (rows[0].get("user") or {}).get("id")==OWNER_ID and (rows[0].get("user") or {}).get("type")=="User"
            and len(rows[0]["environments"])==1)
    for key,name in (("compile",f"stock-first-compile-proof-{value['build_run']}"),
                     ("portable",f"stock-first-portables-{value['build_run']}")):
        ident=value[key+"_id"]
        art=read.json(api_path(f"/actions/artifacts/{ident}"))
        w=art.get("workflow_run") or {}
        require(art.get("id")==ident and art.get("name")==name
                and art.get("expired") is False and integer(art.get("size_in_bytes"),512*1024*1024)
                and art.get("digest")=="sha256:"+value[key+"_sha256"]
                and w.get("id")==value["build_run"] and w.get("head_sha")==source
                and w.get("head_branch")=="main" and w.get("head_repository_id")==REPO_ID)
        if key=="compile":
            require(utc(uploaded[0]["started_at"])<=utc(art["created_at"])<=utc(uploaded[0]["completed_at"])
                    <=utc(selected[0]["completed_at"]) and art["size_in_bytes"]<=32768)
            hosted_core_manifest(read,ident,art,value["compile_sha256"],value["core_manifest"])
    if clock is not None:
        require(now<=clock()<value["expires"])
    return approved_type(source,value["tree"],value["tag"],value["release_run"],value["build_run"],
                         "github-hosted",ENV_ID,RELEASE_ID,value["core_manifest"],value["companion_manifest"],
                         value["launcher_custody"],value["portable_manifest"],native_root,value["portable_id"],value["expires"])


def obtain(env,approved_type):
    require(os.name=="posix")
    raw_run=env.get("GITHUB_RUN_ID","")
    require(re.fullmatch(r"[1-9][0-9]{0,15}",raw_run))
    raw,records,root=administered(BASE,int(raw_run))
    clock=lambda:time.time()
    return checked_scope(GitHubRead(env),env,raw,int(clock()),approved_type,native_records=records,native_root=root,clock=clock)
