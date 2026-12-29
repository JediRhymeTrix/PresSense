"""One original owner dispatch for the detached-review-bound Role4 candidate."""
import json
import os
import re
from pathlib import Path
import subprocess
import sys
import time

from alpha_solo_commission import REPO, REF
from hosted_owner_original import BOT, OWNER, REPO_ID, canonical, check_registered, count, exact_run, pin, require, sha, unique
from initial_alpha_commission_intake import ScopeRead
from initial_alpha_original_transport import artifact_sha, create, exact_file, read_original_artifact, read_owner_event, returned_id, root_dir
from managed_alpha_solo_observer import api_path, protected_environment, utc
from stock_role4_hosted_origin import FLOW as CANDIDATE
from stock_role4_public_data_origin import FLOW as MATERIAL_FLOW,verify_public_pack
from stock_role4_link_kickoff import numeric, put_output, read_artifact
from stock_role4_link_review import COMMISSION, ENV, ENV_ID, KICKOFF as LINK_KICKOFF, REVIEW, observe_link

KICKOFF = ".github/workflows/managed-windows-role4-native-candidate-kickoff.yml"
INPUT = "presense-stock-role4-native-candidate-proposal-v1"
SPENT = "presense-stock-role4-native-candidate-spent-v1"
WITNESS = "presense-stock-role4-native-candidate-witness-v1"
SLOT = "Reserve this original native Role4 candidate once"
MATERIAL = ("material_run", "material_artifact", "material_source", "material_outer_sha256",
            "material_workflow", "material_workflow_path", "material_workflow_blob")


def selected(env, root, source):
    event = read_owner_event(env, root)
    text = env.get("ROLE4_PROPOSAL", "")
    digest = env.get("ROLE4_PROPOSAL_SHA256")
    require(type(text) is str and 0 < len(text) <= 4096 and text.isascii() and pin(digest, 64)
            and sha(text.encode("ascii")) == digest and event.get("workflow") == KICKOFF
            and event.get("ref") in {"main", REF}
            and (event.get("repository") or {}).get("id") == REPO_ID
            and (event.get("repository") or {}).get("full_name") == REPO
            and ((event.get("sender") or {}).get("id"), (event.get("sender") or {}).get("type")) == (OWNER, "User")
            and event.get("inputs") == dict(proposal=text, proposal_sha256=digest),
            "native candidate owner event did not bind exact input")
    o = json.loads(text, object_pairs_hook=unique)
    require(type(o) is dict and set(o) == {"schema", "source", "tree", "review_kickoff", "review_run",
                                          "plan_sha256", "host_assets_sha256", "expires", *MATERIAL}
            and canonical(o) == text.encode("ascii") and o["schema"] == INPUT and o["source"] == source
            and pin(o["tree"], 40) and all(pin(o[x], 64) for x in ("plan_sha256", "host_assets_sha256"))
            and all(count(o[x]) for x in ("review_kickoff", "review_run", "expires"))
            and all(count(o[x]) for x in ("material_run", "material_artifact", "material_workflow"))
            and pin(o["material_source"], 40) and pin(o["material_workflow_blob"], 40)
            and pin(o["material_outer_sha256"], 64)
            and o["material_workflow_path"] == MATERIAL_FLOW and o["material_source"] == source
            and o["review_kickoff"] != o["review_run"], "wrong native candidate original selection")
    return o, digest


def corroborate_public_material(api,p,parent):
    require(p["material_run"] not in {parent,p["review_kickoff"],p["review_run"]}
            and p["material_source"]==p["source"] and p["material_workflow_path"]==MATERIAL_FLOW,
            "public compiler data must come from its distinct exact Main source producer")
    return verify_public_pack(api,run=p["material_run"],workflow=p["material_workflow"],
                              source=p["material_source"],workflow_blob=p["material_workflow_blob"],
                              artifact=p["material_artifact"],outer_sha=p["material_outer_sha256"])


def original(read, env, root, clock):
    def api(path):
        return read.json(api_path(path))

    source = env.get("GITHUB_SHA")
    run = numeric(env.get("GITHUB_RUN_ID"))
    require((env.get("GITHUB_REPOSITORY"), env.get("GITHUB_REPOSITORY_ID"), env.get("GITHUB_ACTOR_ID"),
             env.get("GITHUB_REF"), env.get("GITHUB_REF_PROTECTED"), env.get("GITHUB_EVENT_NAME"),
             env.get("GITHUB_RUN_ATTEMPT"), env.get("GITHUB_JOB"), env.get("RUNNER_ENVIRONMENT"), env.get("RUNNER_OS")) ==
            (REPO, str(REPO_ID), str(OWNER), REF, "true", "workflow_dispatch", "1", "kickoff", "github-hosted", "Linux")
            and pin(source, 40) and env.get("GITHUB_WORKFLOW_REF") == f"{REPO}/{KICKOFF}@{REF}"
            and env.get("GITHUB_WORKFLOW_SHA") == env.get("PS_STOCK_ROLE4_REVIEW_SOURCE") == source,
            "not the original protected native candidate kickoff")
    p, digest = selected(env, root, source)
    require(run not in {p["review_kickoff"], p["review_run"]}, "candidate kickoff cannot be its own prior approval")
    main = api("/branches/main")
    commit = api(f"/git/commits/{source}")
    require(main.get("name") == "main" and main.get("protected") is True
            and (main.get("commit") or {}).get("sha") == source and commit.get("sha") == source
            and (commit.get("tree") or {}).get("sha") == p["tree"], "native candidate protected C changed")
    roles = {}
    for role, path in (("kickoff", KICKOFF), ("candidate", CANDIDATE)):
        ident = api("/actions/workflows/" + Path(path).name).get("id")
        blob = api(f"/contents/{path}?ref={source}").get("sha")
        require(count(ident) and pin(blob, 40), "unregistered native candidate workflow")
        check_registered(api, ident, path, source, blob)
        roles.update({role + "_workflow": ident, role + "_blob": blob})
    require(roles["kickoff_workflow"] != roles["candidate_workflow"], "candidate cannot be its kickoff workflow")
    parent = api(f"/actions/runs/{run}/attempts/1")
    exact_run(parent, run, roles["kickoff_workflow"], source, OWNER)
    require(parent.get("path") in {KICKOFF, KICKOFF + "@main"} and parent.get("status") == "in_progress"
            and parent.get("conclusion") is None, "candidate kickoff is not the active original")
    protected_environment(read, ENV, ENV_ID)
    review = observe_link(read, run=p["review_run"], kickoff=p["review_kickoff"], source=source, clock=clock)
    review_workflows = {api("/actions/workflows/" + Path(path).name).get("id")
                        for path in (LINK_KICKOFF, REVIEW)}
    require(all(count(x) for x in review_workflows) and len(review_workflows) == 2
            and p["material_workflow"] not in {roles["kickoff_workflow"], roles["candidate_workflow"],
                                               review.commissioner_workflow, *review_workflows}
            and p["material_workflow_path"] not in {KICKOFF, CANDIDATE, REVIEW, LINK_KICKOFF, COMMISSION},
            "public compiler material cannot be an authority workflow")
    corroborate_public_material(api, p, run)
    completed = api(f"/actions/runs/{p['review_run']}/attempts/1")
    began = int(utc(parent["run_started_at"]))
    expires = p["expires"]
    require(review.source == source and review.tree == p["tree"] and review.plan_sha256 == p["plan_sha256"]
            and completed.get("status") == "completed" and completed.get("conclusion") == "success"
            and utc(completed["updated_at"]) <= began and began < expires <= min(began + 1800, review.expires)
            and began <= clock() < min(expires, began + 480),
            "candidate must follow its exact completed, unexpired detached review")
    return p, digest, roles, run, began, expires


def claim(p, digest, run, began, expires, until):
    return dict(schema=SPENT, repository_id=REPO_ID, source=p["source"], run=run, attempt=1,
                proposal_sha256=digest, issued=began, expires=expires, tick_end_ns=until)


def witness(p, roles, run, child, began, expires):
    return canonical(dict(schema=WITNESS, repository_id=REPO_ID, attempt=1, source=p["source"], tree=p["tree"],
                          owner_kickoff=run, child_run=child, review_kickoff=p["review_kickoff"],
                          review_run=p["review_run"], plan_sha256=p["plan_sha256"],
                          host_assets_sha256=p["host_assets_sha256"], issued=began, expires=expires, **roles,
                          **{k: p[k] for k in MATERIAL}))


def original_slot(read, run, source, artifact):
    rows = read.json(api_path(f"/actions/runs/{run}/attempts/1/jobs?per_page=100"))
    jobs = rows.get("jobs")
    require(type(jobs) is list and len(jobs) == rows.get("total_count") == 1, "wrong native kickoff jobs")
    j = jobs[0]
    steps = [s for s in j.get("steps", []) if s.get("name") == SLOT]
    require(j.get("name") == "kickoff" and j.get("run_id") == run and j.get("run_attempt") == 1
            and j.get("head_sha") == source and j.get("labels") == ["ubuntu-24.04"]
            and j.get("runner_group_name") == "GitHub Actions" and (j.get("runner_name") or "").startswith("GitHub Actions ")
            and j.get("status") == "in_progress" and len(steps) == 1 and steps[0].get("status") == "completed"
            and steps[0].get("conclusion") == "success"
            and utc(steps[0]["started_at"]) <= utc(artifact["created_at"]) <= utc(steps[0]["completed_at"]),
            "wrong native candidate original claim upload step")


def run(phase, read, env, root, clock=time.time, tick=time.monotonic_ns):
    selection = original(read, env, root, clock)
    p, digest, roles, parent, began, expires = selection
    source = p["source"]
    kickoff_expires = min(expires, began + 480)
    if phase == "prepare":
        wall = clock()
        now = tick()
        require(began <= wall < kickoff_expires, "native kickoff original expired")
        create(root, SPENT + ".json", canonical(claim(p, digest, parent, began, kickoff_expires,
                                                     now + int((kickoff_expires - wall) * 1e9))))
        return
    if phase == "summary":
        child = numeric(env["ROLE4_CHILD"])
        ident = numeric(env["ROLE4_WITNESS_ID"])
        outer = artifact_sha(env["ROLE4_WITNESS_SHA"])
        _, raw = read_original_artifact(read, lambda route, cap: read.bytes(route),
            parent, source, ident, outer, f"{WITNESS}-{child}", WITNESS + ".json")
        require(raw == witness(p, roles, parent, child, began, expires)
                and raw == exact_file(root, WITNESS + ".json", 4096) and clock() < expires,
                "wrong uploaded native witness for review instructions")
        summary = Path(env["GITHUB_STEP_SUMMARY"])
        require(summary.parent == root / "_runner_file_commands" and summary.is_file()
                and re.fullmatch(r"step_summary_[a-f0-9-]{36}", summary.name)
                and summary.resolve(strict=True) == summary and summary.stat().st_size == 0,
                "wrong native candidate summary file")
        line = (f"presense-role4-native-candidate-v1 kickoff={p['review_kickoff']} review={p['review_run']} "
                f"plan={p['plan_sha256']} assets={p['host_assets_sha256']} original={parent} witness={ident} outer={outer}")
        with summary.open("ab") as out:
            out.write(f"Native Role4 candidate run {child}. Approval must use this exact comment:\n\n```text\n{line}\n```\n".encode("ascii"))
        return
    require(phase == "dispatch", "wrong native candidate kickoff phase")
    art = numeric(env["ROLE4_CLAIM_ID"])
    outer = artifact_sha(env["ROLE4_CLAIM_SHA"])
    meta, raw = read_artifact(read, parent, source, art, outer, SPENT)
    o = json.loads(raw, object_pairs_hook=unique)
    cut = o.get("tick_end_ns")
    require(type(cut) is int and cut > 0 and began <= utc(meta["created_at"]) < kickoff_expires
            and raw == canonical(claim(p, digest, parent, began, kickoff_expires, cut))
            and raw == exact_file(root, SPENT + ".json", 4096), "wrong native original spent claim")
    original_slot(read, parent, source, meta)
    create(root, f".role4-native-post-{parent}-1", canonical(dict(artifact=art, archive=outer)))
    require(original(read, env, root, clock) == selection, "native candidate kickoff selection moved")
    remain = min(kickoff_expires - clock(), (cut - tick()) / 1e9)
    require(remain > 0, "native candidate original dispatch deadline spent")
    result = subprocess.run(["gh", "api", "--hostname", "github.com", "--method", "POST", "--include",
        "-H", "X-GitHub-Api-Version: 2026-03-10",
        api_path(f"/actions/workflows/{roles['candidate_workflow']}/dispatches"), "--input", "-"],
        input=canonical(dict(ref="main", inputs={"kickoff-id": str(parent)})), env=dict(env),
        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=min(30, remain))
    require(result.returncode == 0, "ambiguous native candidate dispatch; never retry")
    child = returned_id(result.stdout, parent)
    require(child not in {parent, p["review_kickoff"], p["review_run"]}, "reused original run")
    row = read.json(api_path(f"/actions/runs/{child}/attempts/1"))
    exact_run(row, child, roles["candidate_workflow"], source, BOT)
    require(row.get("path") in {CANDIDATE, CANDIDATE + "@main"}
            and row.get("status") in {"queued", "in_progress", "waiting", "pending"}
            and row.get("conclusion") is None and clock() < expires and tick() < cut,
            "returned native candidate original not verified")
    create(root, WITNESS + ".json", witness(p, roles, parent, child, began, expires))
    put_output(root, env, "child_id", str(child))


if __name__ == "__main__":
    try:
        require(len(sys.argv) == 2, "wrong native candidate kickoff invocation")
        env = os.environ
        run(sys.argv[1], ScopeRead(env), env, root_dir(env))
    except Exception:
        raise SystemExit(1)
