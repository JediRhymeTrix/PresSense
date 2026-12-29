from pathlib import Path
import sys
import unittest

sys.path.insert(0,str(Path(__file__).resolve().parent))
import initial_alpha_commission_intake as m


class ApprovalReadTests(unittest.TestCase):
    def test_actual_history_binding_shape(self):
        env={"id":m.ENV_ID,"name":m.ENVIRONMENT}
        comment="presense-stock-commission-v1 artifact=91 outer="+"a"*64+" policy="+"b"*64
        yes={"environments":[env],"state":"approved","user":{"id":m.OWNER_ID,"type":"User"},"comment":comment}
        class Fake:
            def __init__(self,r): self.r=r
            def json(self,uri):
                if uri!=m.api_path("/actions/runs/90/approvals"):
                    raise AssertionError(uri)
                return self.r
        self.assertEqual(m.owner_review(Fake([yes]),90),(comment,91,"a"*64,"b"*64))
        for rows in ([yes,yes],[{**yes,"comment":comment+"\n"}],
                [{**yes,"user":{"id":m.OWNER_ID,"type":"Bot"}}],
                [{**yes,"environments":[{**env,"id":22}]}],
                [{**yes,"state":"rejected"}]):
            with self.assertRaises(ValueError):
                m.owner_review(Fake(rows),90)

    def test_dead_cli_has_no_scoped_original(self):
        with self.assertRaises(ValueError):
            m.held_review_inputs(None,{},0)
