"""Public protected predecessor observations. No signing, dispatch, or credentials."""
from datetime import datetime, timezone
from hashlib import sha256
from io import BytesIO
import json
import re
import zipfile

from managed_alpha_solo_observer import (
    BOT_ID, BOT_LOGIN, DIGEST, OWNER_ID, REF, REPO, REPO_ID, SHA, TAG, WITNESS_JOB,
    api_path, observed_run, positive_id, protected_environment, require, unique, utc,
)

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


def _observe(read, *, phase, role, source, tag, scope_sha, release_id, release_source,
             current_id, kickoff_id, current_workflow_id, witness_workflow_id,
             environment_id, now, child_nonce, prepared):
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
    require(predecessor or setup)
    witness_path = RUNNER_SETUP_WITNESS if setup else PREDECESSOR_WITNESS
    artifact_name = RUNNER_SETUP_ARTIFACT if setup else PREDECESSOR_ARTIFACT
    kickoff=read.json(api_path(start+"/attempts/1"))
    run=read.json(api_path(end+"/attempts/1"))
    workflow=read.json(api_path(f"/actions/workflows/{current_workflow_id}"))
    wk=read.json(api_path(f"/actions/workflows/{witness_workflow_id}"))
    require(kickoff.get("id")==kickoff_id and run.get("id")==current_id
            and kickoff.get("status")=="completed" and kickoff.get("conclusion")=="success"
            and run.get("status")=="in_progress"
            and observed_run(kickoff,wk,witness_path,witness_workflow_id,source,OWNER_ID,"User")
            and observed_run(run,workflow,path,current_workflow_id,source,BOT_ID,"Bot",BOT_LOGIN))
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
