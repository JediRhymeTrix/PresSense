"""Read one exact originally approved detached Role 4 link. Read-only, never signs."""
from dataclasses import dataclass
import json
import re

from hosted_owner_original import REPO_ID, OWNER, BOT, canonical, check_registered, count, exact_run, pin, require, sha, unique
from initial_alpha_original_transport import read_original_artifact
from managed_alpha_solo_observer import api_path, protected_environment, utc

ENV="managed-windows-offline-build"
ENV_ID=32358568125
COMMISSION=".github/workflows/initial-alpha-commissioning.yml"
REVIEW=".github/workflows/managed-windows-role4-build-review.yml"
KICKOFF=".github/workflows/managed-windows-role4-build-review-kickoff.yml"
PURPOSE="presense-stock-role4-v1"
PLAN="presense-stock-role4-link-plan-v1"
WITNESS="presense-stock-role4-link-owner-witness-v1"


@dataclass(frozen=True)
class ReviewedLink:
    source: str
    tree: str
    commissioner_workflow: int
    commissioner_blob: str
    verifier_source: str
    verifier_archive_sha256: str
    go_exe_sha256: str
    go_version: str
    go_toolchain_archive_sha256: str
    go_toolchain_projection_sha256: str
    dependencies_sha256: str
    go_mod_sha256: str
    go_sum_sha256: str
    plan_sha256: str
    run: int
    job: int
    expires: int


def _review(read,run):
    protected_environment(read,ENV,ENV_ID)
    rows=read.json(api_path(f"/actions/runs/{run}/approvals"))
    require(type(rows) is list and all(type(a) is dict and type(a.get("environments")) is list
                 and all(type(e) is dict for e in a["environments"]) for a in rows), "Role 4 approval history missing")
    hits=[a for a in rows if any(e.get("name")==ENV or e.get("id")==ENV_ID for e in a["environments"])]
    require(len(hits)==1,"ambiguous Role 4 approval")
    row=hits[0]
    envs=row["environments"]
    user=row.get("user") or {}
    require(len(envs)==1 and envs[0].get("name")==ENV and envs[0].get("id")==ENV_ID
            and row.get("state")=="approved" and (user.get("id"),user.get("type"))==(OWNER,"User"),
            "not the distinct owner approval")
    comment=row.get("comment")
    match=(re.fullmatch(PURPOSE+r" artifact=([1-9][0-9]{0,18}) outer=([a-f0-9]{64}) plan=([a-f0-9]{64})",
                        comment) if type(comment) is str and len(comment)<=256 else None)
    require(match is not None and pin(match[2],64) and pin(match[3],64),"no exact Role 4 link grant")
    return row,(int(match[1]),match[2],match[3])


def _plan(raw,expected,now):
    ids=("commissioner_workflow","review_workflow","kickoff_workflow","owner_kickoff","child_run","witness_artifact")
    git=("source","tree","commissioner_blob","review_blob","kickoff_blob","verifier_source")
    hashes=("witness_sha256","verifier_archive_sha256","go_exe_sha256","go_toolchain_archive_sha256",
            "go_toolchain_projection_sha256","dependencies_sha256","go_mod_sha256","go_sum_sha256")
    p=json.loads(raw,object_pairs_hook=unique)
    require(type(p) is dict and set(p)=={"schema","repo_id","environment_id","go_version","issued","expires",*ids,*git,*hashes}
            and raw==canonical(p) and sha(raw)==expected and p["schema"]==PLAN
            and type(p["repo_id"]) is int and p["repo_id"]==REPO_ID
            and type(p["environment_id"]) is int and p["environment_id"]==ENV_ID
            and all(count(p[x]) for x in (*ids,"issued","expires")) and p["owner_kickoff"]!=p["child_run"]
            and len({p[x] for x in ids[:3]})==3 and all(pin(p[x],40) for x in git)
            and all(pin(p[x],64) for x in hashes) and p["go_version"]=="go1.27.3 windows/amd64"
            and p["issued"]<=now<p["expires"]<=p["issued"]+3600,"wrong or expired Role 4 plan")
    return p


def _done_job(api,run,name,source,active=False):
    rows=api(f"/actions/runs/{run}/attempts/1/jobs?per_page=100")
    listed=rows.get("jobs")
    require(type(listed) is list and rows.get("total_count")==len(listed)==1 and type(listed[0]) is dict,
            "wrong Role 4 job inventory")
    j=listed[0]
    require(j.get("name")==name and count(j.get("id")) and count(j.get("runner_id")) and j.get("run_id")==run
            and j.get("run_attempt")==1 and j.get("head_sha")==source and j.get("labels")==["ubuntu-24.04"]
            and j.get("runner_group_name")=="GitHub Actions" and (j.get("runner_name") or "").startswith("GitHub Actions ")
            and (j.get("status"),j.get("conclusion"))==(("in_progress",None) if active else ("completed","success"))
            and (active or utc(j["started_at"])<=utc(j["completed_at"])),"wrong completed Role 4 original job")
    return j


def observe_link(read,*,run,kickoff,source,clock,reviewing=False):
    """Use protected caller's fixed official repository reader, never a policy URL."""
    require(count(run) and count(kickoff) and run!=kickoff and pin(source,40),"wrong original Role 4 selection")
    approval,(ident,outer,expected)=_review(read,run)
    def fetch(path,cap):
        body=read.bytes(path)
        require(len(body)<=cap,"oversize Role 4 review artifact")
        return body
    row,raw=read_original_artifact(read,fetch,kickoff,source,ident,outer,f"{PLAN}-{run}",PLAN+".json")
    p=_plan(raw,expected,clock())
    require((p["child_run"],p["owner_kickoff"],p["source"])==(run,kickoff,source)
            and p["witness_artifact"]!=ident,"Role 4 plan differs from original")
    def api(path):
        return read.json(api_path(path))
    def head():
        main=api("/branches/main")
        c=api(f"/git/commits/{source}")
        return main.get("name")=="main" and main.get("protected") is True and (main.get("commit") or {}).get("sha")==source and c.get("sha")==source and (c.get("tree") or {}).get("sha")==p["tree"]
    require(head(),"Role 4 link requires exact current protected Main")
    def original(path,prefix,original_id,actor,job,active=False):
        workflow=p[prefix+"_workflow"]
        check_registered(api,workflow,path,source,p[prefix+"_blob"])
        record=api(f"/actions/runs/{original_id}/attempts/1")
        exact_run(record,original_id,workflow,source,actor)
        require(record.get("path") in {path,path+"@main"} and (record.get("status"),record.get("conclusion"))==(("in_progress",None) if active else ("completed","success")),"wrong original Role 4 workflow")
        return _done_job(api,original_id,job,source,active)
    parent=original(KICKOFF,"kickoff",kickoff,OWNER,"kickoff")
    child=original(REVIEW,"review",run,BOT,"review-role4-build",reviewing)
    check_registered(api,p["commissioner_workflow"],COMMISSION,source,p["commissioner_blob"])
    anchor,witness=read_original_artifact(read,fetch,kickoff,source,p["witness_artifact"],p["witness_sha256"],
                      f"{WITNESS}-{kickoff}",WITNESS+".json")
    at=clock()
    require(witness==canonical(dict(schema=WITNESS,repository_id=REPO_ID,source=source,owner_kickoff=kickoff,
              child_run=run,attempt=1,kickoff_workflow=p["kickoff_workflow"],review_workflow=p["review_workflow"]))
            and utc(parent["started_at"])<=utc(anchor["created_at"])<=utc(row["created_at"])<=utc(parent["completed_at"])
            and utc(parent["completed_at"])<=utc(child["started_at"])<=at and (reviewing or utc(child["completed_at"])<=at)
            and p["issued"]<=utc(row["created_at"]) and _review(read,run)==(approval,(ident,outer,expected)) and head(),
            "Role 4 original approval custody changed")
    _plan(raw,expected,clock())
    return ReviewedLink(source,p["tree"],p["commissioner_workflow"],p["commissioner_blob"],p["verifier_source"],
       p["verifier_archive_sha256"],p["go_exe_sha256"],p["go_version"],p["go_toolchain_archive_sha256"],
       p["go_toolchain_projection_sha256"],p["dependencies_sha256"],p["go_mod_sha256"],p["go_sum_sha256"],expected,run,child["id"],p["expires"])
