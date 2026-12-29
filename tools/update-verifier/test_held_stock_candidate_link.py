"""Original-scope denials for candidate-only stock CMake assembly."""
from pathlib import Path
from unittest import TestCase
from unittest.mock import Mock,patch

import held_stock_candidate_link as stock
import build_detached_stock_role4 as role4


class NativeStockLink(TestCase):
    def invoke(self,reader,job,scope=None):
        with stock.hold_first_stock_issuer_candidate(reader,source="a"*40,tree="b"*40,
                projection=Path("."),policy_root=Path("."),work=Path("."),projection_sha256="c"*64,
                prelink_owner_sha256="d"*64,candidate_measurement_scope={} if scope is None else scope,
                role4_run=41,role4_kickoff=42,original_job=job,original_supervisor=31,supervisor_pid=400,
                supervisor_birth=1234,original_current=lambda:True,seal_relinked_file=Mock()):
            self.fail("invalid native stock candidate entered link")

    def test_missing_windows_original_never_reads_or_launches(self):
        reader=Mock()
        with self.assertRaisesRegex(ValueError,"no actual approved original"):
            self.invoke(reader,None)
        self.assertEqual(reader.mock_calls,[])

    def test_wrong_same_c_stops_before_consumer_subprocess_or_seal(self):
        reader=Mock()
        test_fields={key:1 for key in stock.ROLE4_MEASUREMENT_SCOPE}
        test_fields.update(source="e"*40,tree="b"*40)
        job=role4.HeldRole4CandidateJob(11,12,1234)
        with patch.object(stock.os,"name","nt"),patch.object(role4.HeldRole4CandidateJob,"remaining",return_value=90), \
             patch.object(stock,"_operator_now",return_value=True),patch.object(stock,"_run_private_descendant") as run:
            with self.assertRaisesRegex(ValueError,"selected same-C candidate"):
                self.invoke(reader,job,test_fields)
            run.assert_not_called()
        self.assertEqual(reader.mock_calls,[])
