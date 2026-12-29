"""Protected stock commissioning job source. No token discovery or signing."""
import hashlib
import json
from pathlib import Path

from alpha_solo_commission import ApprovedProductionPolicy, BOT_ID, REF, REPO, REPO_ID
from initial_alpha_commission_entry import HeldCommissioningRun, run_held
from initial_alpha_commission_subject import hex_id, integer, require
from managed_alpha_solo_observer import unique

POLICY_KEYS = {
    "source", "commissioner_workflow_id", "witness_workflow_id", "environment_id",
    "original_kickoff_run", "bot_child_run", "witness_artifact", "witness_archive_sha256",
    "enrollment_workflow", "enrollment_workflow_blob", "reviewed_statement_sha256",
}

def run_protected_job(read, clock, runtime, approved_policy, approved_policy_sha256, reviewed_subject, destination):
    # Inputs are independently provisioned by protected administration, never
    # workflow_dispatch inputs, checked-out config, or self-produced policy.
    require(type(approved_policy) is bytes and 0 < len(approved_policy) <= 4096
            and hex_id(approved_policy_sha256, 64)
            and hashlib.sha256(approved_policy).hexdigest() == approved_policy_sha256)
    p = json.loads(approved_policy, object_pairs_hook=unique)
    require(type(p) is dict and set(p) == POLICY_KEYS)
    require(hex_id(p["source"], 40) and all(integer(p[k]) for k in (
        "commissioner_workflow_id", "witness_workflow_id", "environment_id",
        "original_kickoff_run", "bot_child_run", "witness_artifact", "enrollment_workflow"))
        and len({p["commissioner_workflow_id"], p["witness_workflow_id"], p["enrollment_workflow"]}) == 3)
    require(runtime.get("GITHUB_REPOSITORY") == REPO
            and runtime.get("GITHUB_REPOSITORY_ID") == str(REPO_ID)
            and runtime.get("GITHUB_ACTOR_ID") == str(BOT_ID)
            and runtime.get("GITHUB_REF") == REF
            and runtime.get("GITHUB_REF_PROTECTED") == "true"
            and runtime.get("GITHUB_RUN_ATTEMPT") == "1"
            and runtime.get("GITHUB_EVENT_NAME") == "workflow_dispatch"
            and runtime.get("GITHUB_SHA") == p["source"]
            and runtime.get("GITHUB_RUN_ID") == str(p["bot_child_run"]))
    held = HeldCommissioningRun(
        ApprovedProductionPolicy(p["source"], p["commissioner_workflow_id"],
                                 p["witness_workflow_id"], p["environment_id"]),
        p["original_kickoff_run"], p["bot_child_run"], p["witness_artifact"],
        p["witness_archive_sha256"], p["enrollment_workflow"],
        p["enrollment_workflow_blob"], p["reviewed_statement_sha256"])
    # run_held independently checks live GitHub actor/triggering actor, exact
    # original run/attempt and single protected reviewer before returning bytes.
    exact = run_held(read, clock, held, reviewed_subject, p["bot_child_run"])
    base = Path(runtime["RUNNER_TEMP"])
    require(base.is_absolute() and base.resolve(strict=True) == base
            and destination == base / "initial-alpha-commissioning.json")
    with destination.open("xb") as output:
        require(output.write(exact) == len(exact))
    return destination