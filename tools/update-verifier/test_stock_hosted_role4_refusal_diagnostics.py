"""Native candidate refusal labels only; no trusted scope, worker or file effects."""
from pathlib import Path
import os
import runpy
from unittest import TestCase
from unittest.mock import Mock

from stock_hosted_role4_parent import CandidatePhase,run_hosted_role4_candidate


class NativeCandidateDiagnostics(TestCase):
    def test_only_fixed_phase_labels_escape(self):
        source=Path(__file__).resolve().parents[2]/".github/scripts/run-hosted-role4-candidate.py"
        refusal=runpy.run_path(str(source))["_refusal"]
        self.assertEqual(refusal(CandidatePhase.PROTOCOL),
                         "Protected native Role4 candidate refused (stage=private-worker-protocol); no result authorized.")
        self.assertEqual(refusal("arbitrary path or runtime content"),
                         "Protected native Role4 candidate refused (stage=runner-setup); no result authorized.")

    def test_wrong_original_refuses_before_any_read_seal_or_output(self):
        if os.name!="nt":
            self.skipTest("exact Windows parent scope gate")
        phase=[CandidatePhase.SETUP]
        read,seal,out=Mock(),Mock(),Mock()
        with self.assertRaises(ValueError):
            run_hosted_role4_candidate(read,{},seal_entry=seal,capture_result=out,progress=phase)
        self.assertIs(phase[0],CandidatePhase.ORIGINAL)
        self.assertEqual([],read.mock_calls)
        self.assertEqual([],seal.mock_calls)
        self.assertEqual([],out.mock_calls)
