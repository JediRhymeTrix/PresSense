"""Read-only role6 v2 boundary. No provider registration, signing or dispatch."""

from base64 import b64encode
from hashlib import sha256
from io import BytesIO
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time
import zipfile

from managed_alpha_solo_observer import (
    DISPOSABLE_V2_ROLE, GitHubRead, OWNER_ID, REF, REPO, REPO_ID, TAG, api_path, observe_disposable_v2,
    observed_run, require, unique, utc,
)

MODE = "windows-disposable-qualification-v2"
SIGNER, _, ENVIRONMENT = DISPOSABLE_V2_ROLE
APPROVAL_WORKFLOW = ".github/workflows/" + MODE + "-approval.yml"
APPROVAL_NAME = "disposable-reviewed-commitment-v2"
APPROVAL_LEAF = APPROVAL_NAME + ".json"
APPROVAL_SCHEMA = "presense-" + APPROVAL_NAME
APPROVAL_KEYS = ("schema", "source_commit", "source_tree", "commitment", "issued", "expires")
ENVELOPE_KEYS = ("Mode", "SourceCommit", "SourceTree", "Role6Commitment", "RepositoryID",
    "WorkflowID", "WorkflowRun", "KickoffWorkflowID", "KickoffRun", "ApprovalEnvironment",
    "ApprovalArtifactDigest", "OwnerRunWitnessDigest", "Issued", "Expires")


def canonical(value, *, sort_keys=False):
    return json.dumps(value, ensure_ascii=True, separators=(",", ":"), sort_keys=sort_keys).encode("ascii")


def digest(raw):
    return sha256(raw).hexdigest()


def nonzero_hex(value, width):
    return type(value) is str and value != "0" * width and re.fullmatch(f"[0-9a-f]{{{width}}}", value) is not None


def configured_id(env, name):
    value = env[name]
    require(re.fullmatch(r"[1-9][0-9]{0,19}", value) is not None)
    integer = int(value)
    require(integer < 1 << 64)
    return integer


def held_approval(reader, clock, *, source, tree, commitment, approval_id, approval_run,
                  approval_workflow, outer_sha, leaf_sha):
    run = reader.json(api_path(f"/actions/runs/{approval_run}/attempts/1"))
    workflow = reader.json(api_path(f"/actions/workflows/{approval_workflow}"))
    require(run.get("id") == approval_run and run.get("status") == "completed" and run.get("conclusion") == "success"
            and observed_run(run, workflow, APPROVAL_WORKFLOW, approval_workflow, source, OWNER_ID, "User"))

    item = reader.json(api_path(f"/actions/artifacts/{approval_id}"))
    ref = item.get("workflow_run") or {}
    require(item.get("id") == approval_id and item.get("name") == APPROVAL_NAME and item.get("expired") is False
            and item.get("digest") == "sha256:" + outer_sha and ref.get("id") == approval_run
            and ref.get("head_sha") == source and ref.get("repository_id") == REPO_ID
            and ref.get("head_repository_id") == REPO_ID)
    start, created, end = map(utc, (run["run_started_at"], item["created_at"], run["updated_at"]))
    require(start <= created <= end <= clock())

    outer = reader.bytes(api_path(f"/actions/artifacts/{approval_id}/zip"))
    require(0 < len(outer) <= 16384 and digest(outer) == outer_sha)
    with zipfile.ZipFile(BytesIO(outer)) as catalog:
        members = catalog.infolist()
        require(len(members) == 1 and members[0].filename == APPROVAL_LEAF and 0 < members[0].file_size <= 1024
                and not members[0].is_dir() and not members[0].flag_bits & 1)
        raw = catalog.read(members[0])
    require(digest(raw) == leaf_sha)
    leaf = json.loads(raw, object_pairs_hook=unique)
    require(type(leaf) is dict and tuple(leaf) == APPROVAL_KEYS and canonical(leaf) == raw
            and leaf["schema"] == APPROVAL_SCHEMA and leaf["source_commit"] == source
            and leaf["source_tree"] == tree and leaf["commitment"] == commitment
            and type(leaf["issued"]) is int and type(leaf["expires"]) is int
            and 0 < leaf["issued"] <= created <= clock() < leaf["expires"] < 1 << 63
            and leaf["expires"] - leaf["issued"] <= 900)
    return leaf["issued"], leaf["expires"], created


def admitted_body(env, reader, clock):
    # No v1 fallback or environment aliases. This configuration is absent
    # until an independently reviewed protected workflow is provisioned.
    source = env["ROLE6_V2_SOURCE_COMMIT"]
    tree = env["ROLE6_V2_SOURCE_TREE"]
    commitment = env["ROLE6_V2_COMMITMENT"]
    outer_sha = env["ROLE6_V2_APPROVAL_ARCHIVE_SHA256"]
    leaf_sha = env["ROLE6_V2_APPROVAL_LEAF_SHA256"]
    tag = env["ROLE6_V2_TAG"]
    require(env["ROLE6_V2_POLICY_ENABLED"] == "true" and env["ROLE6_V2_SIGNER_WORKFLOW"] == SIGNER
            and env["GITHUB_WORKFLOW_REF"] == f"{REPO}/{SIGNER}@{REF}"
            and env["GITHUB_REPOSITORY"] == REPO and env["GITHUB_REPOSITORY_ID"] == str(REPO_ID)
            and env["GITHUB_REF"] == REF and env["GITHUB_REF_PROTECTED"] == "true"
            and env["GITHUB_EVENT_NAME"] == "workflow_dispatch" and env["GITHUB_RUN_ATTEMPT"] == "1"
            and env["GITHUB_SHA"] == source and nonzero_hex(source, 40) and nonzero_hex(tree, 40)
            and all(nonzero_hex(value, 64) for value in (commitment, outer_sha, leaf_sha))
            and TAG.fullmatch(tag) is not None and len(tag) <= 64)
    child, kickoff, current_wf, kickoff_wf, environment, approval_id, approval_run, approval_wf = (
        configured_id(env, name) for name in ("GITHUB_RUN_ID", "ROLE6_V2_KICKOFF_ID",
        "ROLE6_V2_WORKFLOW_ID", "ROLE6_V2_KICKOFF_WORKFLOW_ID", "ROLE6_V2_ENVIRONMENT_ID",
        "ROLE6_V2_APPROVAL_ARTIFACT_ID", "ROLE6_V2_APPROVAL_RUN_ID", "ROLE6_V2_APPROVAL_WORKFLOW_ID"))
    require(len({child, kickoff, approval_run}) == 3 and len({current_wf, kickoff_wf, approval_wf}) == 3)
    branch = reader.json(api_path("/branches/main"))
    source_ref = reader.json(api_path(f"/git/commits/{source}"))
    require(branch.get("name") == "main" and branch.get("protected") is True
            and (branch.get("commit") or {}).get("sha") == source and source_ref.get("sha") == source
            and (source_ref.get("tree") or {}).get("sha") == tree)
    issued, expires, created = held_approval(reader, clock, source=source, tree=tree, commitment=commitment,
        approval_id=approval_id, approval_run=approval_run, approval_workflow=approval_wf,
        outer_sha=outer_sha, leaf_sha=leaf_sha)
    # An already-existing pre-approval leaf hash binds the scope and public-only
    # dispatch correlation. No final-envelope or future artifact hash is an input.
    witness = observe_disposable_v2(reader, source=source, tag=tag, scope_sha=leaf_sha, now=clock(),
        current_id=child, kickoff_id=kickoff, environment_id=environment,
        current_workflow_id=current_wf, witness_workflow_id=kickoff_wf)
    require(witness["prepared_template_sha256"] == leaf_sha and witness["approval_artifact_id"] == approval_id
            and witness["approval_archive_sha256"] == outer_sha
            and issued <= created <= witness["issued"] <= clock() < expires <= witness["expires"])
    # Construct the output from an explicit inventory, never echo an input object.
    body = canonical(dict(zip(ENVELOPE_KEYS, (MODE, source, tree, commitment, REPO_ID, current_wf, child,
        kickoff_wf, kickoff, environment, leaf_sha, digest(canonical(witness, sort_keys=True)), issued, expires), strict=True)))
    require(0 < len(body) <= 2048)
    return body, digest(body), expires


def main():
    try:
        require(not sys.argv[1:])
        body, checksum, expires = admitted_body(os.environ, GitHubRead(os.environ), time.time)
        require(time.time() < expires)
        with Path(os.environ["GITHUB_OUTPUT"]).open("a", encoding="ascii") as out:
            out.write(f"body={b64encode(body).decode('ascii')}\ndigest={checksum}\nexpires={expires}\n")
    except (KeyError, ValueError, OSError, TypeError, RuntimeError, subprocess.SubprocessError, zipfile.BadZipFile):
        raise SystemExit("Role6 v2 qualification approval denied") from None


if __name__ == "__main__":
    main()
