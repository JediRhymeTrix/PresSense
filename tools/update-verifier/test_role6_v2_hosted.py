import json
from base64 import b64encode
from pathlib import Path
import unittest

import role6_v2_hosted as hosted
import role6_public_envelope_observer as v2
from test_role6_public_envelope_observer import (
    APPROVAL_RUN, CHILD, KICKOFF, SOURCE, fixture,
)


EXPECTED_ENV = 32415283730


def status(meta, run_id, state, conclusion):
    item = meta[v2.api_path(f"/actions/runs/{run_id}/attempts/1")]
    item.update(status=state, conclusion=conclusion)


def context(path, role, actor):
    env, read, _ = fixture()
    env.update(RUNNER_ENVIRONMENT="github-hosted", GITHUB_WORKFLOW_SHA=SOURCE,
        GITHUB_WORKFLOW_REF=f"{v2.REPO}/{path}@{v2.REF}", GITHUB_RUN_ID=str(role),
        GITHUB_ACTOR_ID=str(actor), ROLE6_V2_ENVIRONMENT_ID=str(EXPECTED_ENV))
    read.metadata[v2.api_path(f"/environments/{v2.ENVIRONMENT}")]["id"] = EXPECTED_ENV
    read.metadata[v2.api_path(f"/actions/runs/{CHILD}/approvals")][0]["environments"][0]["id"] = EXPECTED_ENV
    return env, read


class Hosted(unittest.TestCase):
    def test_owner_commitment_is_fixed_and_deadline_is_original(self):
        env, read = context(v2.APPROVAL_WORKFLOW, APPROVAL_RUN, v2.OWNER_ID)
        env.update(ROLE6_V2_ISSUED="1000", ROLE6_V2_EXPIRES="1600")
        status(read.metadata, APPROVAL_RUN, "in_progress", None)
        raw = hosted.approval(env, read, lambda: 1020)
        self.assertEqual(tuple(json.loads(raw)), v2.APPROVAL_KEYS)
        self.assertEqual(v2.digest(raw), env["ROLE6_V2_APPROVAL_LEAF_SHA256"])
        with self.assertRaises(ValueError):
            hosted.approval(env, read, lambda: 1600)
        env["ROLE6_V2_EXPIRES"] = "1901"
        with self.assertRaises(ValueError):
            hosted.approval(env, read, lambda: 1020)

    def test_kickoff_rechecks_real_archive_before_exact_single_dispatch(self):
        env, read = context(hosted.DISPOSABLE_V2_WITNESS, KICKOFF, v2.OWNER_ID)
        status(read.metadata, KICKOFF, "in_progress", None)
        calls = []
        def send(config, workflow_id, kickoff_id):
            calls.append((workflow_id, kickoff_id))
            return CHILD
        rec = json.loads(hosted.kickoff(env, read, lambda: 1101, send))
        self.assertEqual(calls, [(int(env["ROLE6_V2_WORKFLOW_ID"]), KICKOFF)])
        self.assertEqual((rec["child_id"], rec["nonce"], rec["expires"]),
            (CHILD, env["ROLE6_V2_APPROVAL_LEAF_SHA256"], 1600))
        self.assertNotIn("commitment", rec)
        env["ROLE6_V2_APPROVAL_ARCHIVE_SHA256"] = "d" * 64
        with self.assertRaises(ValueError):
            hosted.kickoff(env, read, lambda: 1101, send)
        self.assertEqual(len(calls), 1)

    def test_preflight_binds_bot_and_exact_environment(self):
        env, read = context(v2.SIGNER, CHILD, hosted.BOT_ID)
        hosted.preflight(env, read, lambda: 1200)
        for change in ({"GITHUB_ACTOR_ID":str(v2.OWNER_ID)}, {"ROLE6_V2_ENVIRONMENT_ID":"32366095919"},
                       {"GITHUB_RUN_ATTEMPT":"2"}, {"ROLE6_V2_KICKOFF_ID":str(APPROVAL_RUN)}):
            with self.subTest(keys=tuple(change)), self.assertRaises(ValueError):
                hosted.preflight(dict(env, **change), read, lambda: 1200)

    def test_signing_subject_rechecks_canonical_public_only_shape(self):
        env, read = context(v2.SIGNER, CHILD, hosted.BOT_ID)
        raw, sha, expires = v2.admitted_body(env, read, lambda: 1200)
        env.update(APPROVED_BODY=b64encode(raw).decode(), APPROVED_DIGEST=sha, APPROVED_EXPIRY=str(expires))
        self.assertEqual(hosted.subject(env, lambda: 1200), raw)
        for replacement in (dict(json.loads(raw), NativeCutoff=22),
                            dict(json.loads(raw), Mode="windows-disposable-qualification-v1"),
                            dict(json.loads(raw), WorkflowRun=999)):
            wrong = v2.canonical(replacement)
            with self.assertRaises(ValueError):
                hosted.subject(dict(env, APPROVED_BODY=b64encode(wrong).decode(),
                                    APPROVED_DIGEST=v2.digest(wrong)), lambda: 1200)
        with self.assertRaises(ValueError):
            hosted.subject(env, lambda: expires)

    def test_workflows_default_deny_and_leave_existing_registrations(self):
        import yaml
        root = Path(__file__).resolve().parents[2] / ".github" / "workflows"
        for filename, job, actor in ((v2.APPROVAL_WORKFLOW, "owner-commitment", "26216205"),
                                     (hosted.DISPOSABLE_V2_WITNESS, "kickoff", "26216205"),
                                     (v2.SIGNER, "preflight", "41898282")):
            data = yaml.load((root / Path(filename).name).read_text(encoding="utf8"), Loader=yaml.BaseLoader)
            self.assertEqual(set(data["on"]), {"workflow_dispatch"})
            self.assertEqual(data["permissions"], {})
            gate = data["jobs"][job]["if"]
            for pin in ("github.ref_protected", "github.run_attempt == 1",
                        f"github.actor_id == '{actor}'", "PS_ROLE6_V2_ENABLED == 'true'",
                        f"PS_ROLE6_V2_ENVIRONMENT_ID == '{EXPECTED_ENV}'"):
                self.assertIn(pin, gate)
        signer = yaml.load((root / Path(v2.SIGNER).name).read_text(encoding="utf8"), Loader=yaml.BaseLoader)
        self.assertEqual(signer["jobs"]["observe"]["environment"], v2.ENVIRONMENT)
        self.assertEqual(signer["jobs"]["observe"]["needs"], "preflight")
        self.assertEqual(signer["jobs"]["attest"]["needs"], "observe")
        sign = next(step for step in signer["jobs"]["attest"]["steps"] if step.get("id") == "sign")
        self.assertTrue(sign["with"]["subject-path"].endswith("/" + v2.MODE + ".json"))
        self.assertTrue(sign["with"]["predicate-type"].endswith("/windows-disposable-qualification/v2"))
        for name in ("windows-predecessor-custody-quit-only.yml", "windows-predecessor-runner-setup-kickoff.yml",
                     "windows-predecessor-runner-setup-only.yml", "windows-predecessor-solo-kickoff.yml"):
            data = yaml.load((root / name).read_text(encoding="utf8"), Loader=yaml.BaseLoader)
            self.assertIn("false", data["jobs"]["registration-only"]["if"])


if __name__ == "__main__":
    unittest.main()
