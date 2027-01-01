"""Dispatch the original release once, then observe its exact protected scope."""
from hashlib import sha256
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(ROOT / "tools/update-verifier"), str(ROOT / "tools/managed-update")]
from alpha_solo_commission import BOT_ID, OWNER_ID, REPO, REPO_ID, REF
from candidate_payload import LOWER, MANAGED_TAGS
from initial_alpha_commission_kickoff_pack import original_run, record_path
from initial_alpha_commission_subject import require, hex_id
from initial_alpha_original_transport import (artifact_sha, read_original_artifact, returned_id,
                                              root_dir, read_owner_event)
from managed_alpha_solo_observer import GitHubRead, api_path, protected_environment, utc

KICK = ".github/workflows/managed-update-kickoff.yml"
RELEASE = ".github/workflows/release.yml"
CLAIM = "managed-update-kickoff"
PHASES = ("rehearse", "first", "candidate")


def release_phase(tag, publish):
    require(tag in MANAGED_TAGS and publish in ("true", "false"))
    return ("first" if tag == LOWER else "candidate") if publish == "true" else "rehearse"


def number(value):
    require(type(value) is str and re.fullmatch(r"[1-9][0-9]{0,15}", value))
    return int(value)


def encode(value):
    return json.dumps(value, separators=(",", ":"), sort_keys=True).encode("ascii")


def workflow(read, path):
    info = read.json(api_path("/actions/workflows/" + path.split("/")[-1]))
    n = info["id"]
    require(type(n) is int and 0 < n < 10**16 and (path != RELEASE or n == 438364100))
    record_path(read, n, path)
    return n


def check_context(env, path, job, actor):
    source = env.get("GITHUB_SHA", "")
    require(hex_id(source, 40) and source == env.get("PS_CANDIDATE_SOURCE") and
            all(env.get(key) == text for key, text in {
                "GITHUB_REPOSITORY": REPO, "GITHUB_REPOSITORY_ID": str(REPO_ID),
                "GITHUB_WORKFLOW_REF": f"{REPO}/{path}@{REF}", "GITHUB_WORKFLOW_SHA": source,
                "GITHUB_ACTOR_ID": str(actor), "GITHUB_REF": REF, "GITHUB_REF_PROTECTED": "true",
                "GITHUB_EVENT_NAME": "workflow_dispatch", "GITHUB_RUN_ATTEMPT": "1", "GITHUB_JOB": job,
                "RUNNER_ENVIRONMENT": "github-hosted",
                "RUNNER_OS": "Windows" if job == "compile-managed-candidate" else "Linux",
                "RUNNER_ARCH": "X64"}.items()))
    return source, number(env.get("GITHUB_RUN_ID"))


def review_environment(env, phase):
    require(phase in PHASES)
    return "managed-windows-offline-build", 32358568125


def main_source(read, source):
    branch = read.json(api_path("/branches/main"))
    require(branch["name"] == "main" and branch["protected"] is True and branch["commit"]["sha"] == source)


def successful_ci(read, source):
    # An owner kickoff may only release the source whose protected-main push
    # passed the repository's original CI. A PR run or a retried run is not it.
    ci = workflow(read, ".github/workflows/ci.yml")
    require(ci == 437934090)
    result = read.json(api_path(
        f"/actions/workflows/{ci}/runs?head_sha={source}&branch=main&event=push&per_page=100"))
    runs = result["workflow_runs"]
    require(result["total_count"] == len(runs) == 1)
    run = runs[0]
    require(run["id"] > 0 and run["workflow_id"] == ci and
            run["head_sha"] == source and run["head_branch"] == "main" and
            run["event"] == "push" and run["run_attempt"] == 1 and
            run["status"] == "completed" and run["conclusion"] == "success" and
            run["repository"]["id"] == run["head_repository"]["id"] == REPO_ID)


def kickoff(env):
    source, start = check_context(env, KICK, "kickoff", OWNER_ID)
    root = root_dir(env)
    phase = env["PHASE"]
    event = read_owner_event(env, root)
    require(event["inputs"] == {"phase": phase} and event["ref"] in {"main", REF} and phase in PHASES
            and event["workflow"] == KICK and event["repository"]["id"] == REPO_ID
            and event["repository"]["full_name"] == REPO and event["sender"]["id"] == OWNER_ID
            and event["sender"]["type"] == "User")
    reader = GitHubRead(env)
    main_source(reader, source)
    successful_ci(reader, source)
    parent = original_run(reader, start, KICK, workflow(reader, KICK), source, OWNER_ID)
    require(parent["status"] == "in_progress" and parent["conclusion"] is None and
            0 <= time.time() - utc(parent["run_started_at"]) < 600)
    protected_environment(reader, *review_environment(env, phase))
    target = workflow(reader, RELEASE)
    inputs = {"managed_kickoff": str(start)}
    import tomllib
    tag = "v" + tomllib.loads((ROOT/"desktop/Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
    publish = phase != "rehearse"
    require(release_phase(tag, str(publish).lower()) == phase)
    inputs.update(tag=tag, managed_candidate=True, publish=publish)
    # Dispatch exactly once. A timeout or an ambiguous HTTP response cannot be retried.
    response = subprocess.run(["gh", "api", "--hostname", "github.com", "--method", "POST", "--include",
        "-H", "X-GitHub-Api-Version: 2026-03-10", api_path(f"/actions/workflows/{target}/dispatches"),
        "--input", "-"], input=encode(dict(ref="main", inputs=inputs)), capture_output=True, timeout=30,
        env=dict(env), check=True)
    child = returned_id(response.stdout, start)
    with (root / (CLAIM + ".json")).open("xb") as out:
        out.write(encode(dict(phase=phase, source=source, kickoff=start, child=child, workflow=target)))
    print(f"Started original {phase} run {child} on {source}")


def corroborate(env, phase, job):
    path = RELEASE
    source, run = check_context(env, path, job, BOT_ID)
    start = number(env.get("MANAGED_KICKOFF"))
    read = GitHubRead(env)
    main_source(read, source)
    successful_ci(read, source)
    target = workflow(read, path)
    active = original_run(read, run, path, target, source, BOT_ID)
    kickoff_id = workflow(read, KICK)
    parent = original_run(read, start, KICK, kickoff_id, source, OWNER_ID)
    # The child can be scheduled before the parent finishes retaining its
    # receipt. Observe the one original briefly, without dispatching again.
    until = time.monotonic() + 75
    while parent["status"] == "in_progress" and time.monotonic() < until:
        time.sleep(3)
        parent = original_run(read, start, KICK, kickoff_id, source, OWNER_ID)
    require(active["status"] == "in_progress" and active["conclusion"] is None and
            parent["status"] == "completed" and parent["conclusion"] == "success" and
            utc(parent["run_started_at"]) <= utc(active["created_at"]) <= utc(parent["updated_at"])
            and 0 <= time.time() - utc(active["created_at"]) < 7200)
    items = read.json(api_path(f"/actions/runs/{start}/artifacts?per_page=100"))
    require(items["total_count"] == len(items["artifacts"]) == 1)
    item = items["artifacts"][0]
    _, raw = read_original_artifact(read, lambda route, cap: read.bytes(route), start, source, item["id"],
                                    artifact_sha(item["digest"]), CLAIM, CLAIM + ".json")
    require(raw == encode(dict(phase=phase, source=source, kickoff=start, child=run, workflow=target)))
    protected_environment(read, *review_environment(env, phase))
    return read, run, source


def review_text(phase, run, source, binding):
    require(phase in PHASES and hex_id(source, 40))
    return f"presense-{phase}-v1 run={run} source={source} scope={sha256(encode(binding)).hexdigest()}"


def owner_review(env, phase, job, binding):
    read, run, source = corroborate(env, phase, job)
    name, ident = review_environment(env, phase)
    approvals = read.json(api_path(f"/actions/runs/{run}/approvals"))
    require(type(approvals) is list)
    rows = [row for row in approvals if any(e.get("name") == name or e.get("id") == ident
                                             for e in row["environments"])]
    require(len(rows) == 1)
    row = rows[0]
    expected = review_text(phase, run, source, binding)
    require(row["state"] == "approved" and row["user"]["id"] == OWNER_ID and row["user"]["type"] == "User"
            and len(row["environments"]) == 1 and row["environments"][0]["id"] == ident
            and row["environments"][0]["name"] == name and row["comment"] == expected)
    return sha256(expected.encode("ascii")).hexdigest()


def retained(read, run, source, ident, digest, name):
    obj = read.json(api_path(f"/actions/artifacts/{number(ident)}"))
    w = obj["workflow_run"]
    require(obj["id"] == int(ident) and obj["name"] == name and obj["expired"] is False
            and obj["digest"] == "sha256:" + artifact_sha(digest)
            and w["id"] == run and w["head_sha"] == source and w["head_branch"] == "main"
            and w["repository_id"] == w["head_repository_id"] == REPO_ID)


if __name__ == "__main__":
    try:
        if sys.argv[1:] == ["confirm"]:
            publish = os.environ["CANDIDATE_PUBLISH"]
            require(publish in {"true", "false"})
            corroborate(os.environ, release_phase(os.environ["RELEASE_TAG"], publish), "confirm-managed-source")
        else:
            require(sys.argv[1:] == ["kickoff"])
            kickoff(os.environ)
    except Exception:
        raise SystemExit("Original managed update kickoff not confirmed. Inspect the run before any retry.") from None
