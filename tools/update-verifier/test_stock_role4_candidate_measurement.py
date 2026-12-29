"""Offline Role4 completed measurement binding and held-file checks."""
import tempfile
import unittest
from types import SimpleNamespace as Row
from unittest.mock import patch

import stock_role4_candidate_measurement as m
from stock_hosted_role4_protocol import RESULT
from hosted_owner_original import BOT_LOGIN


S, T, B = "a"*40, "b"*40, "c"*40
EARLY, MID, LATE = ("1970-01-01T00:01:00Z", "1970-01-01T00:01:10Z", "1970-01-01T00:01:20Z")


class Measurement(unittest.TestCase):
    def test_exact_measurement_and_replay_malformed_expiry(self):
        review = Row(run=12, tree=T, expires=100, plan_sha256="e"*64, verifier_source=B)
        origin = Row(run=14, native_kickoff=13, review_kickoff=11, review=review, expires=95)
        candidate = dict(schema=RESULT, repo_id=m.REPO_ID, review_run=12, source=S, verifier_source=B,
                         review_sha256=review.plan_sha256, bytes=4, sha256=m.sha(b"data"), admission=False)
        report = dict(schema=m.MEASUREMENT, repo_id=m.REPO_ID, source=S, tree=T, run=14, attempt=1, workflow=20,
                      job=22, native_kickoff=13, review_kickoff=11, review_run=12, candidate=candidate)
        upload = dict(name=m.UPLOAD_STEP, status="completed", conclusion="success", started_at=EARLY, completed_at=LATE)
        job = dict(name=m.JOB, id=22, runner_id=23, run_id=14, run_attempt=1, head_sha=S, labels=["windows-2022"],
                   runner_group_name="GitHub Actions", runner_name="GitHub Actions 1", status="completed",
                   conclusion="success", steps=[upload], started_at=EARLY, completed_at=LATE)
        actor = dict(id=m.BOT, type="Bot", login=BOT_LOGIN)
        repo = dict(id=m.REPO_ID)
        action = dict(id=14, workflow_id=20, run_attempt=1, event="workflow_dispatch", head_branch="main", head_sha=S,
                      repository=repo, head_repository=repo, path=m.FLOW, status="completed", conclusion="success",
                      actor=actor, triggering_actor=actor, run_started_at=EARLY)
        fixtures = {"/branches/main": dict(name="main", protected=True, commit=dict(sha=S)),
                    f"/git/commits/{S}": dict(sha=S, tree=dict(sha=T)),
                    "/actions/runs/14/attempts/1": action,
                    "/actions/runs/14/attempts/1/jobs?per_page=100": dict(jobs=[job], total_count=1)}
        read = Row(json=lambda route: next(v for k,v in fixtures.items() if route.endswith(k)))

        def consume(o=report, **updates):
            raw = m.canonical(o)
            values = dict(source=S, tree=T, run=14, workflow=20, workflow_blob=B, native_kickoff=13,
                          review_kickoff=11, review_run=12, artifact=31, outer_sha256="f"*64,
                          report_sha256=m.sha(raw), clock=lambda:90)
            values.update(updates)
            with patch.object(m, "check_registered"), patch.object(m, "observe_completed_candidate_origin", return_value=origin), \
                 patch.object(m, "read_original_artifact", return_value=(dict(created_at=MID), raw)):
                return m.read_candidate_measurement(read, **values)

        self.assertEqual(consume(), m.ExpectedRole4Image(S,T,14,4,m.sha(b"data"),m.canonical(candidate)))
        for operation in (lambda:consume(review_run=14), lambda:consume(dict(report, native_kickoff=12)),
                          lambda:consume(dict(report, candidate=dict(candidate, admission=True))),
                          lambda:consume(clock=lambda:95), lambda:consume(report_sha256="8"*64)):
            with self.assertRaises(ValueError):
                operation()

    def test_exact_held_bytes_and_position(self):
        expected = m.ExpectedRole4Image(S,T,14,4,m.sha(b"data"),b"fixture readback metadata")
        for content in (b"data",b"dent"):
            with tempfile.TemporaryFile() as held:
                held.write(content)
                held.flush()
                held.seek(2)
                if content == b"data":
                    self.assertIs(expected.verify_held(held), expected)
                else:
                    with self.assertRaises(ValueError):
                        expected.verify_held(held)
                self.assertEqual(held.tell(),2)


if __name__ == "__main__":
    unittest.main()
