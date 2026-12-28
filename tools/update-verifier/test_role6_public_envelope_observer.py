import copy
from datetime import datetime, timezone
from io import BytesIO
import json
from pathlib import Path
import re
import unittest
import zipfile

import role6_public_envelope_observer as v2
from managed_alpha_solo_observer import (
    BOT_ID, BOT_LOGIN, DISPOSABLE_V2_ARTIFACT, DISPOSABLE_V2_PHASE, DISPOSABLE_V2_WITNESS, WITNESS_JOB,
)

SOURCE, TREE, COMMITMENT = "a" * 40, "b" * 40, "c" * 64
APPROVAL, WITNESS = 40, 41
CHILD, KICKOFF, APPROVAL_RUN = 21, 22, 23
CHILD_WF, KICKOFF_WF, APPROVAL_WF = 11, 12, 13
ENVIRONMENT = 31
TAG = "v0.2.0-alpha.18"


def stamp(value):
    return datetime.fromtimestamp(value, timezone.utc).isoformat()


def archive(name, raw):
    result = BytesIO()
    with zipfile.ZipFile(result, "w") as sealed:
        sealed.writestr(name, raw)
    return result.getvalue()


class Read:
    def __init__(self):
        self.metadata, self.contents = {}, {}

    def json(self, path):
        return copy.deepcopy(self.metadata[path])

    def bytes(self, path):
        return self.contents[path]


def fixture(approval_extra=None, witness_extra=None):
    files = Read()
    repo = dict(id=v2.REPO_ID, full_name=v2.REPO, default_branch="main", visibility="public", fork=False)
    def add(path, value):
        files.metadata[v2.api_path(path)] = value

    leaf = dict(schema=v2.APPROVAL_SCHEMA, source_commit=SOURCE, source_tree=TREE,
        commitment=COMMITMENT, issued=1000, expires=1600)
    leaf.update(approval_extra or {})
    raw = v2.canonical(leaf)
    leaf_sha = v2.digest(raw)
    public_archive = archive(v2.APPROVAL_LEAF, raw)
    outer_sha = v2.digest(public_archive)
    witness = dict(schema=1, phase=DISPOSABLE_V2_PHASE, repository_id=v2.REPO_ID,
        ref=v2.REF, source=SOURCE, tag=TAG, scope_sha256=leaf_sha, release_id=None,
        release_source=None, kickoff_id=KICKOFF, kickoff_attempt=1, child_id=CHILD,
        child_attempt=1, nonce=leaf_sha, issued=1101, expires=1650,
        prepared_template_sha256=leaf_sha, approval_artifact_id=APPROVAL, approval_archive_sha256=outer_sha)
    witness.update(witness_extra or {})

    files.metadata[f"repos/{v2.REPO}"] = repo
    add("/branches/main", dict(name="main", protected=True, commit=dict(sha=SOURCE)))
    add("/git/commits/" + SOURCE, dict(sha=SOURCE, tree=dict(sha=TREE)))
    for rid, wid, path, actor, kind, state, started, completed in (
        (CHILD, CHILD_WF, v2.SIGNER, BOT_ID, "Bot", "in_progress", 1150, 1152),
        (KICKOFF, KICKOFF_WF, DISPOSABLE_V2_WITNESS, v2.OWNER_ID, "User", "completed", 1100, 1152),
        (APPROVAL_RUN, APPROVAL_WF, v2.APPROVAL_WORKFLOW, v2.OWNER_ID, "User", "completed", 1000, 1050),
    ):
        who = dict(id=actor, type=kind, login=BOT_LOGIN if kind == "Bot" else "owner")
        completed_run = "success" if state == "completed" else None
        add(f"/actions/workflows/{wid}", dict(id=wid, state="active", path=path))
        add(f"/actions/runs/{rid}/attempts/1", dict(id=rid, status=state, conclusion=completed_run,
            workflow_id=wid, path=path, run_attempt=1, event="workflow_dispatch", head_branch="main",
            head_sha=SOURCE, head_repository=repo, actor=who, triggering_actor=who,
            run_started_at=stamp(started), updated_at=stamp(completed)))
        label = "observe" if kind == "Bot" else WITNESS_JOB
        add(f"/actions/runs/{rid}/attempts/1/jobs?per_page=100", dict(total_count=1, jobs=[
            dict(name=label, id=rid + 1000, run_id=rid, run_attempt=1, head_sha=SOURCE,
                runner_group_name="GitHub Actions", runner_name="GitHub Actions 1", labels=["ubuntu"],
                conclusion=completed_run, status=state, started_at=stamp(started), completed_at=stamp(completed))]))

    name = v2.ENVIRONMENT
    add(f"/environments/{name}", dict(id=ENVIRONMENT, name=name, can_admins_bypass=False,
        deployment_branch_policy=dict(protected_branches=False, custom_branch_policies=True),
        protection_rules=[dict(type="required_reviewers", prevent_self_review=True,
            reviewers=[dict(type="User", reviewer=dict(id=v2.OWNER_ID))])]))
    add(f"/environments/{name}/deployment-branch-policies", dict(total_count=1,
        branch_policies=[dict(name="main", type="branch")]))
    add(f"/actions/runs/{CHILD}/approvals", [dict(state="approved", user=dict(id=v2.OWNER_ID, type="User"),
        environments=[dict(id=ENVIRONMENT, name=name)])])

    for aid, rid, aname, data, created in (
        (APPROVAL, APPROVAL_RUN, v2.APPROVAL_NAME, public_archive, 1020),
        (WITNESS, KICKOFF, DISPOSABLE_V2_ARTIFACT,
         archive(DISPOSABLE_V2_ARTIFACT + ".json", v2.canonical(witness, sort_keys=True)), 1151),
    ):
        meta = dict(id=aid, name=aname, expired=False, created_at=stamp(created), digest="sha256:" + v2.digest(data),
            workflow_run=dict(id=rid, repository_id=v2.REPO_ID, head_repository_id=v2.REPO_ID, head_sha=SOURCE))
        add(f"/actions/artifacts/{aid}", meta)
        add(f"/actions/runs/{rid}/artifacts?per_page=100", dict(total_count=1, artifacts=[meta]))
        files.contents[v2.api_path(f"/actions/artifacts/{aid}/zip")] = data

    env = dict(ROLE6_V2_SOURCE_COMMIT=SOURCE, ROLE6_V2_SOURCE_TREE=TREE, ROLE6_V2_COMMITMENT=COMMITMENT,
        ROLE6_V2_APPROVAL_ARCHIVE_SHA256=outer_sha, ROLE6_V2_APPROVAL_LEAF_SHA256=leaf_sha,
        ROLE6_V2_TAG=TAG, ROLE6_V2_POLICY_ENABLED="true", ROLE6_V2_SIGNER_WORKFLOW=v2.SIGNER,
        GITHUB_WORKFLOW_REF=f"{v2.REPO}/{v2.SIGNER}@{v2.REF}", GITHUB_REPOSITORY=v2.REPO,
        GITHUB_REPOSITORY_ID=str(v2.REPO_ID), GITHUB_REF=v2.REF, GITHUB_REF_PROTECTED="true",
        GITHUB_EVENT_NAME="workflow_dispatch", GITHUB_RUN_ATTEMPT="1", GITHUB_SHA=SOURCE, GITHUB_RUN_ID=str(CHILD),
        ROLE6_V2_KICKOFF_ID=str(KICKOFF), ROLE6_V2_WORKFLOW_ID=str(CHILD_WF),
        ROLE6_V2_KICKOFF_WORKFLOW_ID=str(KICKOFF_WF), ROLE6_V2_ENVIRONMENT_ID=str(ENVIRONMENT),
        ROLE6_V2_APPROVAL_ARTIFACT_ID=str(APPROVAL), ROLE6_V2_APPROVAL_RUN_ID=str(APPROVAL_RUN),
        ROLE6_V2_APPROVAL_WORKFLOW_ID=str(APPROVAL_WF))
    return env, files, witness


class Observer(unittest.TestCase):
    def test_exact_role6_v2_expected_reconstructed_bytes(self):
        env, read, witness = fixture()
        raw, sha, expiry = v2.admitted_body(env, read, lambda: 1200)
        body = json.loads(raw)
        self.assertEqual(tuple(body), v2.ENVELOPE_KEYS)
        self.assertEqual(set(body.values()) & {SOURCE, TREE, COMMITMENT}, {SOURCE, TREE, COMMITMENT})
        self.assertEqual(body["ApprovalArtifactDigest"], env["ROLE6_V2_APPROVAL_LEAF_SHA256"])
        self.assertEqual(body["OwnerRunWitnessDigest"], v2.digest(v2.canonical(witness, sort_keys=True)))
        self.assertEqual((sha, expiry), (v2.digest(raw), 1600))
        self.assertNotIn(env["ROLE6_V2_APPROVAL_ARCHIVE_SHA256"].encode(), raw)
        go_fixture = (Path(__file__).parent / "role6_public_envelope_test.go").read_text()
        match = re.search(r'const role6PublicEnvelopeFixture = `(.+)`', go_fixture)
        self.assertIsNotNone(match)
        expected = json.loads(match[1])
        expected.update(ApprovalArtifactDigest=env["ROLE6_V2_APPROVAL_LEAF_SHA256"],
            OwnerRunWitnessDigest=v2.digest(v2.canonical(witness, sort_keys=True)), Expires=1600)
        self.assertEqual(raw, v2.canonical(expected))

    def test_never_echo_native_leaks_or_legacy_witness(self):
        for kwargs in (
            dict(approval_extra=dict(PID=3)), dict(approval_extra=dict(salt="f" * 64)),
            dict(approval_extra=dict(schema="legacy")), dict(witness_extra=dict(OriginalCutoff=1)),
            dict(witness_extra=dict(phase="disposable-qualification")),
            dict(witness_extra=dict(prepared_template_sha256="d" * 64)),
            dict(witness_extra=dict(expires=1500)), dict(witness_extra=dict(approval_artifact_id=99)),
        ):
            with self.subTest(kwargs=kwargs), self.assertRaises(ValueError):
                env, read, _ = fixture(**kwargs)
                v2.admitted_body(env, read, lambda: 1200)

    def test_fail_closed_identity_and_expired_approval(self):
        for key, invalid in (("ROLE6_V2_POLICY_ENABLED", "false"), ("GITHUB_RUN_ATTEMPT", "2"),
                             ("ROLE6_V2_SIGNER_WORKFLOW", v2.SIGNER.replace("-v2", "")),
                             ("ROLE6_V2_WORKFLOW_ID", str(KICKOFF_WF)), ("ROLE6_V2_ENVIRONMENT_ID", "032"),
                             ("ROLE6_V2_SOURCE_TREE", "f" * 40), ("ROLE6_V2_COMMITMENT", "f" * 64)):
            with self.subTest(key=key), self.assertRaises(ValueError):
                env, read, _ = fixture()
                env[key] = invalid
                v2.admitted_body(env, read, lambda: 1200)
        env, read, _ = fixture()
        with self.assertRaises(ValueError):
            v2.admitted_body(env, read, lambda: 1600)
        read.metadata[v2.api_path(f"/actions/runs/{CHILD}/approvals")][0]["user"]["id"] += 1
        with self.assertRaises(ValueError):
            v2.admitted_body(env, read, lambda: 1200)


if __name__ == "__main__":
    unittest.main()
