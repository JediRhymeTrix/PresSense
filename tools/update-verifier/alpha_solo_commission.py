"""Private solo Alpha commissioning policy. No transport, credentials, or dispatch."""
from dataclasses import dataclass
import re

REPO = "JediRhymeTrix/PresSense"
REPO_ID, OWNER_ID = 1480203745, 26216205
REF = "refs/heads/main"
WORKFLOW = ".github/workflows/initial-alpha-commissioning.yml"
WITNESS = ".github/workflows/initial-alpha-commissioning-kickoff.yml"
ENVIRONMENT = "presense-initial-alpha-commissioning"
BOT_ID, BOT_LOGIN = 41898282, "github-actions[bot]"
SHA = re.compile(r"[0-9a-f]{40}")
DIGEST = re.compile(r"[a-f0-9]{64}")


def positive_id(value):
    return type(value) is int and value > 0


@dataclass(frozen=True)
class ApprovedProductionPolicy:
    # Only an independently approved protected configuration may provide this.
    # The inert probe IDs do not instantiate this production policy.
    source: str
    commissioner_workflow_id: int
    witness_workflow_id: int
    environment_id: int


ACTIVE_PRODUCTION_POLICY = None


def observed_run(run, workflow, path, workflow_id, source, actor_id, actor_type, login=None,
                 *, allow_exact_main_suffix=False):
    displayed_path=(path,path+"@main") if allow_exact_main_suffix else (path,)
    if (not positive_id(run.get("id")) or not positive_id(workflow_id)
        or workflow.get("id") != workflow_id or workflow.get("state") != "active"
        or workflow.get("path") != path or run.get("workflow_id") != workflow_id
        or run.get("path") not in displayed_path or run.get("run_attempt") != 1 or run.get("event") != "workflow_dispatch"
        or run.get("head_branch") != "main" or run.get("head_sha") != source
        or (run.get("head_repository") or {}).get("id") != REPO_ID):
        return False
    for key in ("actor", "triggering_actor"):
        actor = run.get(key) or {}
        if actor.get("id") != actor_id or actor.get("type") != actor_type or (login and actor.get("login") != login):
            return False
    return True


def permit_solo_commission(repo, branch, environment, run, workflow, kickoff_run, kickoff_workflow,
                           witness, approvals, immutable_release, expected_release, profile_sha256,
                           *, current_run_id, policy=ACTIVE_PRODUCTION_POLICY, custom_main_deployment=None):
    """An additive gate after the base protected source, runner and asset proof.

    The witnessed child ID comes from the exact Dispatch API response of the
    reviewed GITHUB_TOKEN-only kickoff, not a user input. The observer verifies
    the exact source-attempt scoped witness artifact and positive GitHub review
    API record before calling this function. This function provisions neither.
    """
    if not isinstance(policy, ApprovedProductionPolicy) or not SHA.fullmatch(policy.source):
        return False
    if (not positive_id(policy.environment_id) or not positive_id(expected_release)
        or policy.commissioner_workflow_id == policy.witness_workflow_id
        or not DIGEST.fullmatch(profile_sha256)
        or repo.get("id") != REPO_ID or repo.get("full_name") != REPO or repo.get("visibility") != "public"
        or repo.get("fork") is not False or repo.get("default_branch") != "main"
        or branch.get("name") != "main" or branch.get("protected") is not True
        or immutable_release.get("id") != expected_release or immutable_release.get("immutable") is not True
        or immutable_release.get("draft") is not False or immutable_release.get("prerelease") is not True):
        return False
    env_id = environment.get("id")
    branches = environment.get("deployment_branch_policy") or {}
    rules = [x for x in environment.get("protection_rules", []) if x.get("type") == "required_reviewers"]
    custom_main=custom_main_deployment is not None
    if custom_main:
        if type(custom_main_deployment) is not dict:
            return False
        rows=custom_main_deployment.get("branch_policies")
        protections=environment.get("protection_rules")
        branches_current=(branches=={"protected_branches":False,"custom_branch_policies":True}
             and custom_main_deployment.get("total_count")==1 and type(rows) is list and len(rows)==1
             and type(rows[0]) is dict and rows[0].get("name")=="main" and rows[0].get("type")=="branch"
             and type(protections) is list and len(protections)==2
             and all(type(rule) is dict for rule in protections)
             and {rule.get("type") for rule in protections}=={"required_reviewers","branch_policy"})
    else:
        # Existing callers must continue to enforce their reviewed policy.
        branches_current=branches.get("protected_branches") is True and branches.get("custom_branch_policies") is False
    if (env_id != policy.environment_id or environment.get("name") != ENVIRONMENT
        or environment.get("can_admins_bypass") is not False or not branches_current or len(rules) != 1
        or rules[0].get("prevent_self_review") is not True):
        return False
    named = rules[0].get("reviewers") or []
    if len(named) != 1 or named[0].get("type") != "User" or named[0].get("reviewer", {}).get("id") != OWNER_ID:
        return False
    if (not observed_run(kickoff_run,kickoff_workflow,WITNESS,policy.witness_workflow_id,policy.source,OWNER_ID,"User",
                         allow_exact_main_suffix=custom_main)
        or not observed_run(run,workflow,WORKFLOW,policy.commissioner_workflow_id,policy.source,BOT_ID,"Bot",BOT_LOGIN,
                            allow_exact_main_suffix=custom_main)
        or kickoff_run.get("conclusion") != "success" or kickoff_run.get("status") != "completed"
        or not positive_id(current_run_id) or run["id"] != current_run_id or run.get("status") != "in_progress"
        or kickoff_run["id"] == run["id"]):
        return False
    # Witness is sealed by the existing first-attempt artifact-ID/digest and
    # job-time gate, then accepted only for the exact active child identity.
    if (witness.get("repository_id") != REPO_ID or witness.get("kickoff_id") != kickoff_run["id"]
        or witness.get("kickoff_attempt") != 1 or witness.get("dispatch_returned_run_id") != run["id"]
        or witness.get("child_attempt") != 1 or witness.get("source") != policy.source
        or witness.get("ref") != REF or witness.get("release_id") != expected_release
        or witness.get("profile_sha256") != profile_sha256
        or not DIGEST.fullmatch(witness.get("nonce") or "")):
        return False
    # Approval observations must come from this exact run's native endpoint,
    # wrapped by the caller; a raw review record must not be reused cross-run.
    if approvals.get("run_id") != run["id"] or approvals.get("attempt") != 1:
        return False
    seen = [r for r in approvals.get("reviews", []) if any(e.get("id") == env_id and e.get("name") == ENVIRONMENT
            for e in r.get("environments", []))]
    return (len(seen) == 1 and seen[0].get("state") == "approved"
            and (seen[0].get("user") or {}).get("type") == "User"
            and (seen[0].get("user") or {}).get("id") == OWNER_ID)
