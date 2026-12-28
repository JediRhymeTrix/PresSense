"""Private observer adapter; absence of reviewed solo observer fails closed."""
from base64 import b64decode, b64encode
from hashlib import sha256
from io import BytesIO
import json
import os
from pathlib import Path
import time
import sys
import zipfile

from managed_alpha_solo_observer import (BOT_ID, BOT_LOGIN, GitHubRead, OWNER_ID, PHASES, REF, REPO, REPO_ID,
                                        WITNESS, api_path, observe_phase, observed_run, positive_id,
                                        protected_environment, require, unique)

PHASE = "disposable-qualification"
WORKFLOW = ".github/workflows/windows-disposable-qualification.yml"
ENVIRONMENT = "windows-disposable-qualification"
MODE = "windows-disposable-qualification-v1"
JOB = "observe"
APPROVAL_ARTIFACT = "disposable-reviewed-approval"
APPROVAL_LEAF = APPROVAL_ARTIFACT + ".json"
SCOPE_KEYS = ("SourceCommit", "SourceTree", "Challenge", "Catalog", "Profile", "Launcher",
    "InstallationExclusion", "ApprovalArtifactDigest", "OwnerRunWitnessDigest", "Root", "Previous",
    "Candidate", "ProfileRecord", "Installation", "ApprovedRelease", "PreviousSlot", "NextSlot",
    "OriginalCutoff", "Creation", "ConsentGeneration", "PID", "Session", "WorkflowRun", "KickoffRun",
    "ApprovalEnvironment")


def held_approval(env, reader, expected):
    artifact_id = int(env["DISPOSABLE_APPROVAL_ARTIFACT_ID"])
    run_id = int(env["DISPOSABLE_APPROVAL_RUN_ID"])
    require(positive_id(artifact_id) and positive_id(run_id))
    meta = reader.json(api_path(f"/actions/artifacts/{artifact_id}"))
    run = meta.get("workflow_run", {})
    outer_sha = env["DISPOSABLE_APPROVAL_ARCHIVE_SHA256"]
    require(meta.get("id") == artifact_id and meta.get("name") == APPROVAL_ARTIFACT
            and meta.get("expired") is False and meta.get("digest") == "sha256:" + outer_sha
            and run.get("id") == run_id and run.get("head_sha") == env["DISPOSABLE_PINNED_COMMIT"]
            and run.get("repository_id") == REPO_ID and run.get("head_repository_id") == REPO_ID)
    outer = reader.bytes(api_path(f"/actions/artifacts/{artifact_id}/zip"))
    require(0 < len(outer) <= 16384 and digest(outer) == outer_sha)
    with zipfile.ZipFile(BytesIO(outer)) as opened:
        files = opened.infolist()
        require(len(files) == 1 and files[0].filename == APPROVAL_LEAF
                and 0 < files[0].file_size <= 4096)
        approved = opened.read(files[0])
    require(digest(approved) == expected)


def canonical(value, sort_keys=False):
    return json.dumps(value, sort_keys=sort_keys, separators=(",", ":"), ensure_ascii=True).encode("ascii")


def digest(raw):
    return sha256(raw).hexdigest()


def admitted_body(env, reader, clock):
    encoded = env["DISPOSABLE_APPROVED_TEMPLATE"]
    require(0 < len(encoded) <= 5464)
    raw = b64decode(encoded, validate=True)
    require(0 < len(raw) <= 4096 and b64encode(raw).decode("ascii") == encoded)
    grant = json.loads(raw, object_pairs_hook=unique)
    require(canonical(grant) == raw and tuple(grant) == ("Mode", "Scope", "Issued", "Expires")
            and grant["Mode"] == MODE and type(grant["Issued"]) is int and type(grant["Expires"]) is int
            and 0 < grant["Expires"] - grant["Issued"] <= 900
            and grant["Issued"] <= clock() < grant["Expires"])
    scope = grant["Scope"]
    require(type(scope) is dict and tuple(scope) == SCOPE_KEYS)
    for key in ("Root", "Previous", "Candidate", "ProfileRecord"):
        require(type(scope[key]) is dict and tuple(scope[key]) == ("Volume", "File"))
    child, kickoff, environment = map(int, (env["GITHUB_RUN_ID"], env["DISPOSABLE_KICKOFF_ID"], env["DISPOSABLE_ENVIRONMENT_ID"]))
    require(type(scope["WorkflowRun"]) is int and scope["WorkflowRun"] == 0
            and scope["OwnerRunWitnessDigest"] == "" and type(scope["KickoffRun"]) is int and scope["KickoffRun"] == 0
            and scope["ApprovalEnvironment"] == environment
            and scope["Challenge"] == env["DISPOSABLE_NONCE"]
            and env["GITHUB_SHA"] == env["DISPOSABLE_PINNED_COMMIT"])
    # The kickoff scope seals the whole preapproved template, including
    # original time bounds and the two exact sentinel values.
    require(digest(raw) == env["DISPOSABLE_APPROVED_SCOPE"])
    held_approval(env, reader, scope["ApprovalArtifactDigest"])
    require(PHASES.get(PHASE) == (WORKFLOW, JOB, ENVIRONMENT))
    witness = observe_phase(reader, phase=PHASE, source=env["GITHUB_SHA"], tag=env["DISPOSABLE_TAG"],
        scope_sha=env["DISPOSABLE_APPROVED_SCOPE"], release_id=None, release_source=None,
        current_id=child, kickoff_id=kickoff, environment_id=environment,
        current_workflow_id=int(env["DISPOSABLE_CHILD_WORKFLOW"]),
        witness_workflow_id=int(env["DISPOSABLE_KICKOFF_WORKFLOW"]),
        child_nonce=env["DISPOSABLE_NONCE"])
    scope["KickoffRun"] = kickoff
    require(witness["prepared_template_sha256"] == digest(canonical(grant))
            and witness["approval_artifact_id"] == int(env["DISPOSABLE_APPROVAL_ARTIFACT_ID"])
            and witness["approval_archive_sha256"] == env["DISPOSABLE_APPROVAL_ARCHIVE_SHA256"]
            and grant["Expires"] <= witness["expires"] and clock() < grant["Expires"])
    # Replacement in-place retains the approved Go canonical field order.
    scope["WorkflowRun"] = child
    scope["OwnerRunWitnessDigest"] = digest(canonical(witness, sort_keys=True))
    final = canonical(grant)
    require(0 < len(final) <= 4096)
    return b64encode(final).decode("ascii"), digest(final), grant["Expires"]


def prejob(env, reader, monotonic=time.monotonic, sleep=time.sleep):
    # No protected environment is referenced by this job. Its success is
    # mandatory before GitHub may schedule the job using that environment.
    source=env["DISPOSABLE_PINNED_COMMIT"]
    require(source==env["GITHUB_SHA"] and env["GITHUB_REF"]==REF
            and env["GITHUB_EVENT_NAME"]=="workflow_dispatch" and env["GITHUB_RUN_ATTEMPT"]=="1"
            and env["GITHUB_REPOSITORY"]==REPO and env["GITHUB_REPOSITORY_ID"]==str(REPO_ID)
            and env["GITHUB_REF_PROTECTED"]=="true")
    child,kick,env_id,child_workflow,kick_workflow=map(int,(
        env["GITHUB_RUN_ID"],env["DISPOSABLE_KICKOFF_ID"],env["DISPOSABLE_ENVIRONMENT_ID"],
        env["DISPOSABLE_CHILD_WORKFLOW"],env["DISPOSABLE_KICKOFF_WORKFLOW"]))
    require(all(map(positive_id,(child,kick,env_id,child_workflow,kick_workflow)))
            and child!=kick and child_workflow!=kick_workflow)
    branch=reader.json(api_path("/branches/main"))
    require(branch.get("name")=="main" and branch.get("protected") is True
            and (branch.get("commit") or {}).get("sha")==source)
    current=reader.json(api_path(f"/actions/runs/{child}/attempts/1"))
    kw=reader.json(api_path(f"/actions/workflows/{kick_workflow}"))
    cw=reader.json(api_path(f"/actions/workflows/{child_workflow}"))
    require(current.get("id")==child and current.get("status")=="in_progress"
            and observed_run(current,cw,WORKFLOW,child_workflow,source,BOT_ID,"Bot",BOT_LOGIN))
    cutoff=monotonic()+20
    while True:
        parent=reader.json(api_path(f"/actions/runs/{kick}/attempts/1"))
        require(parent.get("id")==kick and observed_run(parent,kw,WITNESS,kick_workflow,source,OWNER_ID,"User")
                and monotonic()<cutoff)
        if parent.get("status")=="completed":
            require(parent.get("conclusion")=="success")
            break
        require(parent.get("status")=="in_progress")
        sleep(1)
    protected_environment(reader,ENVIRONMENT,env_id)


def main():
    try:
        if sys.argv[1:] == ["prejob"]:
            prejob(os.environ, GitHubRead(os.environ))
            return
        require(not sys.argv[1:])
        body, checksum, expires = admitted_body(os.environ, GitHubRead(os.environ), time.time)
        with Path(os.environ["GITHUB_OUTPUT"]).open("a", encoding="ascii") as out:
            out.write(f"body={body}\ndigest={checksum}\nexpires={expires}\n")
    except (KeyError, ValueError, OSError, TypeError, RuntimeError, zipfile.BadZipFile):
        raise SystemExit("Disposable qualification approval denied") from None


if __name__ == "__main__":
    main()
