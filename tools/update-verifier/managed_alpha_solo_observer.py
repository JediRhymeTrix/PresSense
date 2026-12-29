"""Draft read-only observer for the three managed Alpha solo phases."""
from datetime import datetime, timezone
from hashlib import sha256
from io import BytesIO
import json
import re
import subprocess
import zipfile

from alpha_solo_commission import BOT_ID, BOT_LOGIN, OWNER_ID, REF, REPO, REPO_ID, observed_run, positive_id

WITNESS=".github/workflows/managed-alpha-solo-kickoff.yml"
WITNESS_JOB="kickoff"
ARTIFACT="managed-alpha-solo-kickoff"
LEAF=ARTIFACT+".json"
PHASES={
    "build":(".github/workflows/managed-windows-build.yml","frozen-windows","managed-windows-offline-build"),
    "build-proof":(".github/workflows/release.yml","managed-alpha-provenance","managed-alpha-build-proof"),
    "disposable-qualification":(".github/workflows/windows-disposable-qualification.yml","observe","windows-disposable-qualification"),
    "enrollment":(".github/workflows/initial-alpha-enrollment.yml","attest-initial-alpha","initial-alpha-enrollment"),
}
TAG=re.compile(r"v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)-alpha\.[1-9][0-9]*")
SHA=re.compile(r"[0-9a-f]{40}")
DIGEST=re.compile(r"[0-9a-f]{64}")


def require(ok):
    if not ok:
        raise ValueError("exact native solo evidence missing")


def api_path(suffix):
    require(isinstance(suffix,str) and suffix.startswith("/"))
    return f"repos/{REPO}{suffix}"


def unique(pairs):
    output={}
    for key,value in pairs:
        require(key not in output)
        output[key]=value
    return output


def utc(value):
    stamp=datetime.fromisoformat(value.replace("Z","+00:00"))
    require(stamp.utcoffset()==timezone.utc.utcoffset(stamp))
    return stamp.timestamp()


class GitHubRead:
    """Read-only API carrier; dedicated positive policy visibility required."""
    def __init__(self,environment):
        self.env=dict(environment)
        require(bool(self.env.get("GH_TOKEN")))

    def bytes(self,path):
        require(path==f"repos/{REPO}" or path.startswith(f"repos/{REPO}/"))
        proc=subprocess.run(["gh","api","--hostname","github.com","-H",
            "X-GitHub-Api-Version: 2026-03-10",path],capture_output=True,timeout=45,env=self.env)
        require(proc.returncode==0 and len(proc.stdout)<=4*1024*1024)
        return proc.stdout

    def json(self,path):
        return json.loads(self.bytes(path),object_pairs_hook=unique)


def expect_scope(phase,source,tag,scope_sha,release_id,release_source):
    require(phase in PHASES and SHA.fullmatch(source) and TAG.fullmatch(tag) and len(tag)<=64 and DIGEST.fullmatch(scope_sha))
    require((phase=="enrollment" and positive_id(release_id) and bool(SHA.fullmatch(release_source or "")))
        or (phase!="enrollment" and release_id is None and release_source is None))


def protected_environment(read,env_name,environment_id):
    e=read.json(api_path(f"/environments/{env_name}"))
    rules=[x for x in e.get("protection_rules",[]) if x.get("type")=="required_reviewers"]
    branch_policy=e.get("deployment_branch_policy") or {}
    require(e.get("id")==environment_id and e.get("name")==env_name and e.get("can_admins_bypass") is False
        and branch_policy.get("protected_branches") is False and branch_policy.get("custom_branch_policies") is True
        and len(rules)==1 and rules[0].get("prevent_self_review") is True)
    deployment=read.json(api_path(f"/environments/{env_name}/deployment-branch-policies"))
    leave=deployment.get("branch_policies",[])
    require(deployment.get("total_count")==1 and len(leave)==1 and leave[0].get("name")=="main"
            and leave[0].get("type")=="branch")
    reviewers=rules[0].get("reviewers",[])
    require(len(reviewers)==1 and reviewers[0].get("type")=="User" and reviewers[0].get("reviewer",{}).get("id")==OWNER_ID)


def observe_phase(read,*,phase,source,tag,scope_sha,release_id,release_source,current_id,kickoff_id,
                  current_workflow_id,witness_workflow_id,environment_id,
                  now=None,child_nonce=None):
    """Observe both current and original run and the sealed witness by numeric IDs.

    The exact reviewed scope and expected IDs are supplied by the protected
    caller, not obtained from the witness or an arbitrary workflow input.
    No publication rights. This source does not wire or authorize dispatch.
    """
    expect_scope(phase,source,tag,scope_sha,release_id,release_source)
    return _observe(read, phase=phase, role=PHASES[phase], source=source, tag=tag,
        scope_sha=scope_sha, release_id=release_id, release_source=release_source,
        current_id=current_id, kickoff_id=kickoff_id, current_workflow_id=current_workflow_id,
        witness_workflow_id=witness_workflow_id, environment_id=environment_id, now=now,
        child_nonce=child_nonce, prepared=phase=="disposable-qualification")


PREDECESSOR_WITNESS = ".github/workflows/windows-predecessor-solo-kickoff.yml"
PREDECESSOR_ARTIFACT = "windows-predecessor-solo-kickoff"
PREDECESSOR_PHASE = "predecessor-custody-quit-only"
PREDECESSOR_ROLE = (".github/workflows/windows-predecessor-custody-quit-only.yml",
                    "observe", "windows-predecessor-custody-quit-only")


def observe_predecessor(read, *, source, tag, scope_sha, current_id, kickoff_id,
                        current_workflow_id, witness_workflow_id, environment_id, now, child_nonce):
    require(SHA.fullmatch(source) and TAG.fullmatch(tag) and len(tag)<=64
            and DIGEST.fullmatch(scope_sha) and environment_id != 32366095919)
    return _observe(read, phase=PREDECESSOR_PHASE, role=PREDECESSOR_ROLE, source=source,
        tag=tag, scope_sha=scope_sha, release_id=None, release_source=None,
        current_id=current_id, kickoff_id=kickoff_id, current_workflow_id=current_workflow_id,
        witness_workflow_id=witness_workflow_id, environment_id=environment_id, now=now,
        child_nonce=child_nonce, prepared=True)


RUNNER_SETUP_PHASE = "predecessor-runner-setup-only"
RUNNER_SETUP_ROLE = (".github/workflows/windows-predecessor-runner-setup-only.yml",
                     "observe", "windows-predecessor-runner-setup-only")
RUNNER_SETUP_WITNESS = ".github/workflows/windows-predecessor-runner-setup-kickoff.yml"
RUNNER_SETUP_ARTIFACT = "windows-predecessor-runner-setup-kickoff"


def observe_runner_setup(read, *, source, tag, scope_sha, current_id, kickoff_id,
                         current_workflow_id, witness_workflow_id, environment_id, now, child_nonce):
    require(SHA.fullmatch(source) and TAG.fullmatch(tag) and len(tag)<=64
            and DIGEST.fullmatch(scope_sha) and environment_id != 32366095919)
    return _observe(read, phase=RUNNER_SETUP_PHASE, role=RUNNER_SETUP_ROLE, source=source,
        tag=tag, scope_sha=scope_sha, release_id=None, release_source=None,
        current_id=current_id, kickoff_id=kickoff_id, current_workflow_id=current_workflow_id,
        witness_workflow_id=witness_workflow_id, environment_id=environment_id, now=now,
        child_nonce=child_nonce, prepared=True)


DISPOSABLE_V2_PHASE = "disposable-qualification-v2"
DISPOSABLE_V2_ROLE = (".github/workflows/windows-disposable-qualification-v2.yml",
                      "observe", "windows-disposable-qualification-v2")
DISPOSABLE_V2_WITNESS = ".github/workflows/windows-disposable-qualification-v2-kickoff.yml"
DISPOSABLE_V2_ARTIFACT = "windows-disposable-qualification-v2-kickoff"


def observe_disposable_v2(read, *, source, tag, scope_sha, current_id, kickoff_id,
                          current_workflow_id, witness_workflow_id, environment_id, now):
    require(SHA.fullmatch(source) and TAG.fullmatch(tag) and len(tag) <= 64 and DIGEST.fullmatch(scope_sha))
    return _observe(read, phase=DISPOSABLE_V2_PHASE, role=DISPOSABLE_V2_ROLE, source=source,
        tag=tag, scope_sha=scope_sha, release_id=None, release_source=None,
        current_id=current_id, kickoff_id=kickoff_id, current_workflow_id=current_workflow_id,
        witness_workflow_id=witness_workflow_id, environment_id=environment_id, now=now,
        child_nonce=scope_sha, prepared=True, witness=(DISPOSABLE_V2_WITNESS, DISPOSABLE_V2_ARTIFACT))


def normalize_stock_enrollment_path(run, expected, enabled):
    if enabled and run.get("path")==expected+"@main":
        return dict(run,path=expected)
    return run

def _observe(read, *, phase, role, source, tag, scope_sha, release_id, release_source,
             current_id, kickoff_id, current_workflow_id, witness_workflow_id,
             environment_id, now, child_nonce, prepared, witness=None, stock_enrollment=False):
    require(all(positive_id(v) for v in (current_id,kickoff_id,current_workflow_id,witness_workflow_id,environment_id))
            and bool(DIGEST.fullmatch(child_nonce or "")) and current_id!=kickoff_id and current_workflow_id!=witness_workflow_id)
    clock=(lambda: datetime.now(timezone.utc).timestamp()) if now is None else lambda:now
    repo=read.json(f"repos/{REPO}")
    branch=read.json(api_path("/branches/main"))
    require(repo.get("id")==REPO_ID and repo.get("full_name")==REPO and repo.get("default_branch")=="main"
            and repo.get("visibility")=="public" and repo.get("fork") is False
            and branch.get("name")=="main" and branch.get("protected") is True)
    path,job_name,env_name=role
    end=f"/actions/runs/{current_id}"
    start=f"/actions/runs/{kickoff_id}"
    predecessor = role == PREDECESSOR_ROLE
    setup = role == RUNNER_SETUP_ROLE
    witness_path = RUNNER_SETUP_WITNESS if setup else PREDECESSOR_WITNESS if predecessor else WITNESS
    artifact_name = RUNNER_SETUP_ARTIFACT if setup else PREDECESSOR_ARTIFACT if predecessor else ARTIFACT
    if witness is not None:
        witness_path, artifact_name = witness
    if stock_enrollment:
        require(phase=="enrollment" and environment_id==32358575995
                and path==".github/workflows/initial-alpha-enrollment.yml"
                and witness_path==".github/workflows/initial-alpha-enrollment-kickoff.yml")
    def check_run(value, workflow, expected, ident, actor_id, actor_type, login=None):
        return observed_run(normalize_stock_enrollment_path(value, expected, stock_enrollment),
                            workflow, expected, ident, source, actor_id, actor_type, login)
    kickoff=read.json(api_path(start+"/attempts/1"))
    run=read.json(api_path(end+"/attempts/1"))
    workflow=read.json(api_path(f"/actions/workflows/{current_workflow_id}"))
    wk=read.json(api_path(f"/actions/workflows/{witness_workflow_id}"))
    require(kickoff.get("id")==kickoff_id and run.get("id")==current_id
            and kickoff.get("status")=="completed" and kickoff.get("conclusion")=="success"
            and run.get("status")=="in_progress"
            and check_run(kickoff,wk,witness_path,witness_workflow_id,OWNER_ID,"User")
            and check_run(run,workflow,path,current_workflow_id,BOT_ID,"Bot",BOT_LOGIN))
    def job_for(prefix,run_id,name,done):
        data=read.json(api_path(prefix+"/attempts/1/jobs?per_page=100"))
        jobs=data.get("jobs",[])
        result=[j for j in jobs if j.get("name")==name]
        require(data.get("total_count")==len(jobs) and len(result)==1)
        j=result[0]
        require(positive_id(j.get("id")) and j.get("run_id")==run_id and j.get("run_attempt")==1
            and j.get("head_sha")==source and j.get("runner_group_name")=="GitHub Actions"
            and (j.get("runner_name") or "").startswith("GitHub Actions ") and "self-hosted" not in j.get("labels",[])
            and (j.get("conclusion")=="success" and j.get("status")=="completed" if done else j.get("status")=="in_progress"))
        return j
    origin_job=job_for(start,kickoff_id,WITNESS_JOB,True)
    job_for(end,current_id,job_name,False)
    protected_environment(read,env_name,environment_id)
    reviews=read.json(api_path(end+"/approvals"))
    scoped=[r for r in reviews if any(v.get("id")==environment_id and v.get("name")==env_name for v in r.get("environments",[]))]
    require(len(scoped)==1 and scoped[0].get("state")=="approved"
            and scoped[0].get("user",{}).get("id")==OWNER_ID and scoped[0].get("user",{}).get("type")=="User")
    if release_id is not None:
        release=read.json(api_path(f"/releases/{release_id}"))
        require(release.get("id")==release_id and release.get("tag_name")==tag and release.get("immutable") is True
                and release.get("draft") is False and release.get("prerelease") is True
                and read.json(api_path(f"/commits/{tag}")).get("sha")==release_source)
    listing=read.json(api_path(start+"/artifacts?per_page=100"))
    artifacts=listing.get("artifacts",[])
    witness=[x for x in artifacts if x.get("name")==artifact_name]
    require(listing.get("total_count")==len(artifacts) and len(witness)==1 and positive_id(witness[0].get("id"))
            and bool(re.fullmatch("sha256:[0-9a-f]{64}",witness[0].get("digest") or "")))
    artifact_id=witness[0]["id"]
    artifact_sha=witness[0]["digest"][7:]
    item=read.json(api_path(f"/actions/artifacts/{artifact_id}"))
    ref=item.get("workflow_run") or {}
    require(item.get("id")==artifact_id and item.get("name")==artifact_name and item.get("expired") is False
            and item.get("digest")=="sha256:"+artifact_sha and ref.get("id")==kickoff_id
            and ref.get("repository_id")==REPO_ID and ref.get("head_repository_id")==REPO_ID and ref.get("head_sha")==source)
    started,ended,created=map(utc,(origin_job["started_at"],origin_job["completed_at"],item["created_at"]))
    require(started<=created<=ended<=clock())
    outer=read.bytes(api_path(f"/actions/artifacts/{artifact_id}/zip"))
    require(0<len(outer)<=16384 and sha256(outer).hexdigest()==artifact_sha)
    with zipfile.ZipFile(BytesIO(outer)) as catalog:
        choices=catalog.infolist()
        require(len(choices)==1 and choices[0].filename==artifact_name+".json" and 0<choices[0].file_size<=4096)
        raw=catalog.read(choices[0])
    record=json.loads(raw,object_pairs_hook=unique)
    require(json.dumps(record,sort_keys=True,separators=(",",":")).encode()==raw)
    shape=dict(schema=1,phase=phase,repository_id=REPO_ID,ref=REF,source=source,tag=tag,scope_sha256=scope_sha,
        release_id=release_id,release_source=release_source,kickoff_id=kickoff_id,kickoff_attempt=1,child_id=current_id,child_attempt=1)
    extra={"prepared_template_sha256","approval_artifact_id","approval_archive_sha256"} if prepared else set()
    if extra:
        require(bool(DIGEST.fullmatch(record.get("prepared_template_sha256") or ""))
                and bool(DIGEST.fullmatch(record.get("approval_archive_sha256") or ""))
                and positive_id(record.get("approval_artifact_id")))
    require(set(record)==set(shape)|{"nonce","issued","expires"}|extra and all(record[k]==v for k,v in shape.items())
        and record["nonce"]==child_nonce and type(record["issued"]) is int and type(record["expires"]) is int
        and started<=record["issued"]<=created<=clock()<record["expires"]<=record["issued"]+1800)
    return record
