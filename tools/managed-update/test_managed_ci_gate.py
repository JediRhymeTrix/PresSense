"""The protected owner kickoff accepts only original CI for its exact source."""
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / ".github/scripts"))
import managed_review

SOURCE = "3be45fa7b76000f90b1f339859d94c0a75cc8bc6"
CI = 437934090


class Reader:
    def __init__(self, run):
        self.run = run

    def json(self, path):
        assert path == (f"repos/JediRhymeTrix/PresSense/actions/workflows/{CI}/runs"
                        f"?head_sha={SOURCE}&branch=main&event=push&per_page=100")
        return {"total_count": 1, "workflow_runs": [self.run]}


def good_run():
    return {"id": 53184234716, "workflow_id": CI, "head_sha": SOURCE,
            "head_branch": "main", "event": "push", "run_attempt": 1,
            "status": "completed", "conclusion": "success",
            "repository": {"id": 1480203745},
            "head_repository": {"id": 1480203745}}


class ManagedCiGate(unittest.TestCase):
    def test_exact_original_success(self):
        with patch.object(managed_review, "workflow", return_value=CI):
            managed_review.successful_ci(Reader(good_run()), SOURCE)

    def test_wrong_source_ref_failed_or_replayed_run(self):
        with patch.object(managed_review, "workflow", return_value=CI):
            for field, bad in (("head_sha", "a" * 40), ("head_branch", "review"),
                               ("event", "pull_request"), ("run_attempt", 2),
                               ("status", "in_progress"), ("conclusion", "failure"),
                               ("workflow_id", CI + 1)):
                run = good_run()
                run[field] = bad
                with self.subTest(field=field), self.assertRaises(Exception):
                    managed_review.successful_ci(Reader(run), SOURCE)

    def test_duplicate_and_missing_runs(self):
        with patch.object(managed_review, "workflow", return_value=CI):
            for total, runs in ((0, []), (2, [good_run(), good_run()])):
                reader = Reader(good_run())
                reader.json = lambda path: {"total_count": total, "workflow_runs": runs}
                with self.assertRaises(Exception):
                    managed_review.successful_ci(reader, SOURCE)


if __name__ == "__main__":
    unittest.main()
