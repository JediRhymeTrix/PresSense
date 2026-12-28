"""Dormant v2 hosted boundaries; no native facts are accepted or emitted."""
from base64 import b64decode, b64encode
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time
import zipfile

from managed_alpha_solo_observer import (
    BOT_ID, BOT_LOGIN, DISPOSABLE_V2_ARTIFACT, DISPOSABLE_V2_PHASE,
    DISPOSABLE_V2_WITNESS, GitHubRead, OWNER_ID, REF, REPO, REPO_ID, TAG,
    api_path, observed_run, protected_environment, require, unique, utc,
)
from role6_public_envelope_observer import (
    APPROVAL_KEYS, APPROVAL_LEAF, APPROVAL_SCHEMA, APPROVAL_WORKFLOW, ENVELOPE_KEYS,
    MODE, SIGNER, ENVIRONMENT, canonical, configured_id, digest, held_approval, nonzero_hex,
)


def workflow(read, workflow_id):
    return read.json(api_path(f"/actions/workflows/{workflow_id}"))


def run_info(read, run_id):
    return read.json(api_path(f"/actions/runs/{run_id}/attempts/1"))


def numeric(value):
    require(type(value) is str and re.fullmatch(r"[1-9][0-9]{0,18}", value) is not None)
    integer = int(value)
    require(integer < 1 << 63)
    return integer


def source_guard(env, read):
    source, tree, commitment = (env["ROLE6_V2_" + k] for k in ("SOURCE_COMMIT", "SOURCE_TREE", "COMMITMENT"))
    require(env["RUNNER_ENVIRONMENT"] == "github-hosted" and env["GITHUB_REPOSITORY"] == REPO
            and env["GITHUB_REPOSITORY_ID"] == str(REPO_ID) and env["GITHUB_REF"] == REF
            and env["GITHUB_REF_PROTECTED"] == "true" and env["GITHUB_EVENT_NAME"] == "workflow_dispatch"
            and env["GITHUB_RUN_ATTEMPT"] == "1" and env["GITHUB_SHA"] == env["GITHUB_WORKFLOW_SHA"] == source
            and nonzero_hex(source, 40) and nonzero_hex(tree, 40) and nonzero_hex(commitment, 64))
    branch = read.json(api_path("/branches/main"))
    commit = read.json(api_path(f"/git/commits/{source}"))
    require(branch.get("name") == "main" and branch.get("protected") is True
            and (branch.get("commit") or {}).get("sha") == commit.get("sha") == source
            and (commit.get("tree") or {}).get("sha") == tree)
    env_id = configured_id(env, "ROLE6_V2_ENVIRONMENT_ID")
    require(env_id == 32415283730)
    protected_environment(read, ENVIRONMENT, env_id)
    return source, tree, commitment, env_id


def current_run(env, read, *, workflow_id, path, source, actor, actor_type, login=None):
    run_id = configured_id(env, "GITHUB_RUN_ID")
    require(env["GITHUB_WORKFLOW_REF"] == f"{REPO}/{path}@{REF}"
            and env["GITHUB_ACTOR_ID"] == str(actor))
    run = run_info(read, run_id)
    require(run.get("id") == run_id and run.get("status") == "in_progress"
            and observed_run(run, workflow(read, workflow_id), path, workflow_id, source,
                             actor, actor_type, login))
    return run_id, run


def targets(env, read, *, source, tree, commitment, clock):
    child, kickoff, prior = (configured_id(env, "ROLE6_V2_" + k)
        for k in ("WORKFLOW_ID", "KICKOFF_WORKFLOW_ID", "APPROVAL_WORKFLOW_ID"))
    require(len({child, kickoff, prior}) == 3)
    for pk, pf in ((child, SIGNER), (kickoff, DISPOSABLE_V2_WITNESS), (prior, APPROVAL_WORKFLOW)):
        w = workflow(read, pk)
        require(w.get("id") == pk and w.get("state") == "active" and w.get("path") == pf)
    tag = env["ROLE6_V2_TAG"]
    require(TAG.fullmatch(tag) is not None and len(tag) <= 64)
    original_artifact = configured_id(env, "ROLE6_V2_APPROVAL_ARTIFACT_ID")
    original_run = configured_id(env, "ROLE6_V2_APPROVAL_RUN_ID")
    outer = env["ROLE6_V2_APPROVAL_ARCHIVE_SHA256"]
    leaf = env["ROLE6_V2_APPROVAL_LEAF_SHA256"]
    require(nonzero_hex(outer, 64) and nonzero_hex(leaf, 64))
    issued, expires, created = held_approval(read, clock, source=source, tree=tree, commitment=commitment,
        approval_id=original_artifact, approval_run=original_run, approval_workflow=prior, outer_sha=outer, leaf_sha=leaf)
    return child, kickoff, tag, original_artifact, original_run, outer, leaf, issued, expires, created


def approval(env, read, clock):
    source, tree, commitment, _ = source_guard(env, read)
    approval_workflow_id = configured_id(env, "ROLE6_V2_APPROVAL_WORKFLOW_ID")
    _, run = current_run(env, read, workflow_id=approval_workflow_id, path=APPROVAL_WORKFLOW,
                         source=source, actor=OWNER_ID, actor_type="User")
    issued, expires = (numeric(env["ROLE6_V2_" + k]) for k in ("ISSUED", "EXPIRES"))
    require(issued <= utc(run["run_started_at"]) <= clock() < expires <= issued + 900)
    return canonical(dict(zip(APPROVAL_KEYS, (APPROVAL_SCHEMA, source, tree, commitment, issued, expires), strict=True)))


def dispatch(env, workflow_id, kickoff):
    request = canonical({"ref":"main", "inputs":{"kickoff-id":str(kickoff)}})
    answer = subprocess.run(["gh", "api", "--hostname", "github.com", "--method", "POST",
        "-H", "X-GitHub-Api-Version: 2026-03-10", api_path(f"/actions/workflows/{workflow_id}/dispatches"),
        "--input", "-"], input=request, capture_output=True, timeout=40, env=env)
    require(answer.returncode == 0 and 0 < len(answer.stdout) <= 8192)
    response = json.loads(answer.stdout, object_pairs_hook=unique)
    child = response.get("workflow_run_id")
    require(type(child) is int and 0 < child < 1 << 64 and child != kickoff
            and response.get("run_url") == f"https://api.github.com/repos/{REPO}/actions/runs/{child}")
    return child


def kickoff(env, read, clock, send=dispatch):
    source, tree, commitment, _ = source_guard(env, read)
    child_wf, kickoff_wf, tag, item, prior, archive, leaf, issued, expires, created = targets(
        env, read, source=source, tree=tree, commitment=commitment, clock=clock)
    kickoff_id, origin = current_run(env, read, workflow_id=kickoff_wf, path=DISPOSABLE_V2_WITNESS,
                                     source=source, actor=OWNER_ID, actor_type="User")
    now = int(clock())
    require(kickoff_id != prior and issued <= created <= utc(origin["run_started_at"]) <= now < expires)
    child = send(env, child_wf, kickoff_id)  # exactly one POST; ambiguous/late reply cannot give a witness
    require(child not in {kickoff_id, prior} and clock() < expires)
    return canonical(dict(schema=1, phase=DISPOSABLE_V2_PHASE, repository_id=REPO_ID, ref=REF,
        source=source, tag=tag, scope_sha256=leaf, release_id=None, release_source=None,
        kickoff_id=kickoff_id, kickoff_attempt=1, child_id=child, child_attempt=1,
        nonce=leaf, issued=now, expires=expires, prepared_template_sha256=leaf,
        approval_artifact_id=item, approval_archive_sha256=archive), sort_keys=True)


def preflight(env, read, clock):
    source, tree, commitment, _ = source_guard(env, read)
    child_wf, kickoff_wf, _, _, prior, _, _, _, expires, created = targets(
        env, read, source=source, tree=tree, commitment=commitment, clock=clock)
    child_id, actual = current_run(env, read, workflow_id=child_wf, path=SIGNER, source=source,
                                   actor=BOT_ID, actor_type="Bot", login=BOT_LOGIN)
    kickoff_id = configured_id(env, "ROLE6_V2_KICKOFF_ID")
    origin = run_info(read, kickoff_id)
    require(len({child_id, kickoff_id, prior}) == 3 and origin.get("id") == kickoff_id
            and observed_run(origin, workflow(read, kickoff_wf), DISPOSABLE_V2_WITNESS,
                             kickoff_wf, source, OWNER_ID, "User")
            and origin.get("status") in {"in_progress", "completed"}
            and (origin.get("status") != "completed" or origin.get("conclusion") == "success")
            and created <= utc(origin["run_started_at"]) <= utc(actual["run_started_at"]) <= clock() < expires)


def subject(env, clock):
    expires = numeric(env["APPROVED_EXPIRY"])
    encoded = env["APPROVED_BODY"]
    checksum = env["APPROVED_DIGEST"]
    require(clock() < expires and 0 < len(encoded) <= 2732 and nonzero_hex(checksum, 64))
    raw = b64decode(encoded, validate=True)
    require(0 < len(raw) <= 2048 and b64encode(raw).decode("ascii") == encoded and digest(raw) == checksum)
    x = json.loads(raw, object_pairs_hook=unique)
    require(type(x) is dict and tuple(x) == ENVELOPE_KEYS and canonical(x) == raw and x["Mode"] == MODE
            and x["SourceCommit"] == env["GITHUB_SHA"] == env["GITHUB_WORKFLOW_SHA"]
            and x["WorkflowRun"] == configured_id(env, "GITHUB_RUN_ID") and x["RepositoryID"] == REPO_ID
            and type(x["Issued"]) is int and type(x["Expires"]) is int
            and 0 < x["Issued"] <= clock() < x["Expires"] == expires <= x["Issued"] + 900
            and all(nonzero_hex(x[k], 40) for k in ("SourceCommit", "SourceTree"))
            and all(nonzero_hex(x[k], 64) for k in ("Role6Commitment", "ApprovalArtifactDigest", "OwnerRunWitnessDigest"))
            and all(type(x[k]) is int and 0 < x[k] < 1 << 64 for k in
                    ("WorkflowID", "WorkflowRun", "KickoffWorkflowID", "KickoffRun", "ApprovalEnvironment"))
            and x["WorkflowID"] != x["KickoffWorkflowID"] and x["WorkflowRun"] != x["KickoffRun"])
    return raw


def stage_attestation_bundle(root, source, expires, clock):
    # actions/attest v4.2.2 writes one JSON line to a fresh RUNNER_TEMP
    # child directory under its "attestation.json" filename. The native
    # collector's private archive contract uses a .jsonl leaf instead.
    root = root.resolve(strict=True)
    resolved = source.resolve(strict=True)
    require(clock() < expires and source.name == "attestation.json"
            and not source.is_symlink() and resolved.parent.parent == root
            and resolved.is_file())
    with resolved.open("rb") as incoming:
        raw = incoming.read(192 * 1024 + 1)
    require(0 < len(raw) <= 192 * 1024 and raw.endswith(b"\n")
            and raw.count(b"\n") == 1 and clock() < expires)
    # Do not parse/re-encode or trust the signature here. Role 9 authenticates
    # the original Sigstore bytes; this step only preserves the framing.
    with (root / "role6-v2-attestation.jsonl").open("xb") as staged:
        staged.write(raw)
    require(clock() < expires)


def main():
    try:
        require(len(sys.argv) == 2)
        mode = sys.argv[1]
        env, clock = os.environ, time.time
        root = Path(env["RUNNER_TEMP"])
        if mode == "bundle":
            stage_attestation_bundle(root, Path(env["ROLE6_V2_ATTEST_BUNDLE_PATH"]),
                                     numeric(env["APPROVED_EXPIRY"]), clock)
            return
        if mode == "subject":
            raw = subject(env, clock)
            (root / (MODE + ".json")).write_bytes(raw)
            (root / "role6-v2-predicate.json").write_bytes(canonical({"schema": MODE}))
            return
        read = GitHubRead(env)
        if mode == "approval":
            (root / APPROVAL_LEAF).write_bytes(approval(env, read, clock))
        elif mode == "kickoff":
            (root / (DISPOSABLE_V2_ARTIFACT + ".json")).write_bytes(kickoff(env, read, clock))
        elif mode == "preflight":
            preflight(env, read, clock)
        else:
            require(False)
    except (KeyError, ValueError, OSError, TypeError, RuntimeError, subprocess.SubprocessError, zipfile.BadZipFile):
        raise SystemExit("Role6 v2 hosted step denied") from None


if __name__ == "__main__":
    main()
