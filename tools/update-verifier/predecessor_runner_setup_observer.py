"""Read-only commissioning-only observer; never signs, dispatches, or admits a predecessor."""
from base64 import b64decode, b64encode
from hashlib import sha256
from io import BytesIO
import json
import os
import re
from pathlib import Path
import time
import sys
import zipfile

from managed_alpha_solo_observer import GitHubRead
from predecessor_solo_observer import (BOT_ID, BOT_LOGIN, OWNER_ID, RUNNER_SETUP_ROLE, REF, REPO, REPO_ID,
                                        RUNNER_SETUP_WITNESS, api_path, observe_runner_setup, observed_run, positive_id,
                                        protected_environment, require, unique)

WORKFLOW, JOB, ENVIRONMENT = RUNNER_SETUP_ROLE
MODE = "windows-predecessor-runner-setup-only-v1"
APPROVAL_ARTIFACT = "predecessor-runner-setup-reviewed-commitment"
APPROVAL_LEAF = APPROVAL_ARTIFACT + ".json"
APPROVAL_SCHEMA = "presense-predecessor-runner-setup-reviewed-commitment-v1"
ENVELOPE_KEYS = ("Mode", "SourceCommit", "SourceTree", "Commitment",
    "ApprovalArtifactDigest", "OwnerRunWitnessDigest", "WorkflowRun", "KickoffRun",
    "ApprovalEnvironment", "Issued", "Expires")


def held_approval(env, reader, grant):
    artifact_id = int(env["RUNNER_SETUP_APPROVAL_ARTIFACT_ID"])
    run_id = int(env["RUNNER_SETUP_APPROVAL_RUN_ID"])
    require(positive_id(artifact_id) and positive_id(run_id))
    meta = reader.json(api_path(f"/actions/artifacts/{artifact_id}"))
    run = meta.get("workflow_run", {})
    outer_sha = env["RUNNER_SETUP_APPROVAL_ARCHIVE_SHA256"]
    require(meta.get("id") == artifact_id and meta.get("name") == APPROVAL_ARTIFACT
            and meta.get("expired") is False and meta.get("digest") == "sha256:" + outer_sha
            and run.get("id") == run_id and run.get("head_sha") == env["RUNNER_SETUP_PINNED_COMMIT"]
            and run.get("repository_id") == REPO_ID and run.get("head_repository_id") == REPO_ID)
    outer = reader.bytes(api_path(f"/actions/artifacts/{artifact_id}/zip"))
    require(0 < len(outer) <= 16384 and digest(outer) == outer_sha)
    with zipfile.ZipFile(BytesIO(outer)) as opened:
        files = opened.infolist()
        require(len(files) == 1 and files[0].filename == APPROVAL_LEAF
                and 0 < files[0].file_size <= 4096)
        approved = opened.read(files[0])
    require(approved_leaf(grant) == approved and digest(approved) == grant["ApprovalArtifactDigest"])


def canonical(value, sort_keys=False):
    return json.dumps(value, sort_keys=sort_keys, separators=(",", ":"), ensure_ascii=True).encode("ascii")


def approved_leaf(grant):
    return canonical(dict(schema=APPROVAL_SCHEMA, source_commit=grant["SourceCommit"],
        source_tree=grant["SourceTree"], commitment=grant["Commitment"],
        issued=grant["Issued"], expires=grant["Expires"]))


def digest(raw):
    return sha256(raw).hexdigest()


def nonzero_hex(value, width):
    return (type(value) is str and bool(re.fullmatch(f"[0-9a-f]{{{width}}}", value))
            and value != "0" * width)


def uint(value, bits):
    return type(value) is int and 0 < value < (1 << bits)


def admitted_body(env, reader, clock):
    encoded = env["RUNNER_SETUP_APPROVED_TEMPLATE"]
    require(0 < len(encoded) <= 5464)
    raw = b64decode(encoded, validate=True)
    require(0 < len(raw) <= 4096 and b64encode(raw).decode("ascii") == encoded)
    grant = json.loads(raw, object_pairs_hook=unique)
    # Closed public grammar: no raw native scope, identifier, nonce, or salt.
    require(type(grant) is dict and tuple(grant) == ENVELOPE_KEYS and canonical(grant) == raw
            and grant["Mode"] == MODE
            and all(nonzero_hex(grant[k], 40) for k in ("SourceCommit", "SourceTree"))
            and all(nonzero_hex(grant[k], 64) for k in ("Commitment", "ApprovalArtifactDigest"))
            and uint(grant["Issued"], 63) and uint(grant["Expires"], 63)
            and grant["Issued"] <= clock() < grant["Expires"] <= grant["Issued"] + 900)
    child, kickoff, environment = map(int, (env["GITHUB_RUN_ID"], env["RUNNER_SETUP_KICKOFF_ID"],
                                           env["RUNNER_SETUP_ENVIRONMENT_ID"]))
    require(type(grant["WorkflowRun"]) is int and grant["WorkflowRun"] == 0
            and type(grant["KickoffRun"]) is int and grant["KickoffRun"] == 0
            and grant["OwnerRunWitnessDigest"] == ""
            and type(grant["ApprovalEnvironment"]) is int and grant["ApprovalEnvironment"] == environment
            and all(uint(n, 64) for n in (child, kickoff, environment))
            and environment != 32366095919 and grant["SourceCommit"] == env["GITHUB_SHA"]
            and env["GITHUB_SHA"] == env["RUNNER_SETUP_PINNED_COMMIT"]
            and digest(raw) == env["RUNNER_SETUP_APPROVED_SCOPE"])
    source = reader.json(api_path(f"/git/commits/{grant['SourceCommit']}"))
    require(source.get("sha") == grant["SourceCommit"] and
            (source.get("tree") or {}).get("sha") == grant["SourceTree"])
    held_approval(env, reader, grant)
    witness = observe_runner_setup(reader, source=env["GITHUB_SHA"], tag=env["RUNNER_SETUP_TAG"],
        scope_sha=env["RUNNER_SETUP_APPROVED_SCOPE"], now=clock(),
        current_id=child, kickoff_id=kickoff, environment_id=environment,
        current_workflow_id=int(env["RUNNER_SETUP_CHILD_WORKFLOW"]),
        witness_workflow_id=int(env["RUNNER_SETUP_KICKOFF_WORKFLOW"]),
        child_nonce=env["RUNNER_SETUP_NONCE"])
    grant["KickoffRun"] = kickoff
    require(witness["prepared_template_sha256"] == digest(canonical(grant))
            and witness["approval_artifact_id"] == int(env["RUNNER_SETUP_APPROVAL_ARTIFACT_ID"])
            and witness["approval_archive_sha256"] == env["RUNNER_SETUP_APPROVAL_ARCHIVE_SHA256"]
            and grant["Expires"] <= witness["expires"] and clock() < grant["Expires"])
    grant["WorkflowRun"] = child
    grant["OwnerRunWitnessDigest"] = digest(canonical(witness, sort_keys=True))
    final = canonical(grant)
    require(0 < len(final) <= 4096)
    return b64encode(final).decode("ascii"), digest(final), grant["Expires"]


def prejob(env, reader, monotonic=time.monotonic, sleep=time.sleep):
    # No protected environment is referenced by this job. Its success is
    # mandatory before GitHub may schedule the job using that environment.
    source=env["RUNNER_SETUP_PINNED_COMMIT"]
    require(source==env["GITHUB_SHA"] and env["GITHUB_REF"]==REF
            and env["GITHUB_EVENT_NAME"]=="workflow_dispatch" and env["GITHUB_RUN_ATTEMPT"]=="1"
            and env["GITHUB_REPOSITORY"]==REPO and env["GITHUB_REPOSITORY_ID"]==str(REPO_ID)
            and env["GITHUB_REF_PROTECTED"]=="true")
    child,kick,env_id,child_workflow,kick_workflow=map(int,(
        env["GITHUB_RUN_ID"],env["RUNNER_SETUP_KICKOFF_ID"],env["RUNNER_SETUP_ENVIRONMENT_ID"],
        env["RUNNER_SETUP_CHILD_WORKFLOW"],env["RUNNER_SETUP_KICKOFF_WORKFLOW"]))
    require(all(map(positive_id,(child,kick,env_id,child_workflow,kick_workflow)))
            and child!=kick and child_workflow!=kick_workflow and env_id!=32366095919)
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
        require(parent.get("id")==kick and observed_run(parent,kw,RUNNER_SETUP_WITNESS,kick_workflow,source,OWNER_ID,"User")
                and monotonic()<cutoff)
        if parent.get("status")=="completed":
            require(parent.get("conclusion")=="success")
            break
        require(parent.get("status")=="in_progress")
        sleep(1)
    protected_environment(reader,ENVIRONMENT,env_id)


def configured(env):
    # Independent exact signer/source configuration is mandatory even in the
    # detached observer. Nothing is inferred from an approval document.
    pin=env["RUNNER_SETUP_PINNED_COMMIT"]
    require(len(pin)==40 and all(c in "0123456789abcdef" for c in pin) and any(c!="0" for c in pin)
            and env["RUNNER_SETUP_SIGNER_WORKFLOW"]==WORKFLOW
            and env["RUNNER_SETUP_POLICY_ENABLED"]=="true"
            and env["RUNNER_SETUP_KICKOFF_ENABLED"]=="true"
            and env["GITHUB_SHA"]==pin)


def main():
    try:
        configured(os.environ)
        if sys.argv[1:] == ["prejob"]:
            prejob(os.environ, GitHubRead(os.environ))
            return
        require(not sys.argv[1:])
        body, checksum, expires = admitted_body(os.environ, GitHubRead(os.environ), time.time)
        with Path(os.environ["GITHUB_OUTPUT"]).open("a", encoding="ascii") as out:
            out.write(f"body={body}\ndigest={checksum}\nexpires={expires}\n")
    except (KeyError, ValueError, OSError, TypeError, RuntimeError, zipfile.BadZipFile):
        raise SystemExit("Runner setup-only approval denied") from None


if __name__ == "__main__":
    main()
