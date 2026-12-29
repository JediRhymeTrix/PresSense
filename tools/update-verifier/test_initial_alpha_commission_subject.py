import copy
import hashlib
import unittest
from unittest.mock import patch

import initial_alpha_commission_subject as stock


class StockSubject(unittest.TestCase):
    def setUp(self):
        pin=lambda c:c*64
        r=dict(Archive=dict(Name="PresSense-v0.2.0-alpha.18-windows-x64-first-enrollment.zip",
                            SHA256=pin("e"),AssetID=103,Size=200),
            Tag="v0.2.0-alpha.18",Commit="a"*40,Asset="PresSense-v0.2.0-alpha.18-windows-x64-managed.zip",
            SHA256=pin("1"),IndexSHA256=pin("2"),Target=stock.MANAGED_TARGET,ReleaseID=101,AssetID=102,Size=100)
        b=dict(Release=copy.deepcopy(r),CoreManifest=pin("3"),CompanionManifest=pin("4"),
               Core=list(map(pin,"5678")),Companions=list(map(pin,"9ab")))
        self.statement=dict(Protocol=stock.PROTOCOL,RepositoryID=str(stock.REPO_ID),
            Authority=dict(WorkflowCommit="c"*40,Immutable=r,Held=b),Issued=100,Expires=300)

    def review(self, now=200):
        data=stock.canonical(self.statement)
        return stock.reviewed_subject(data,hashlib.sha256(data).hexdigest(),now)

    def test_exact_go_ordered_shape(self):
        self.assertEqual(self.review(),self.statement)
        self.assertTrue(stock.canonical(self.statement).startswith(b'{"Protocol":'))

    def test_wrong_external_sha_expired_and_noncanonical(self):
        raw=stock.canonical(self.statement)
        for wrong,pin,now in ((raw,"f"*64,200),(raw,hashlib.sha256(raw).hexdigest(),300),
                             (raw+b" ",hashlib.sha256(raw+b" ").hexdigest(),200)):
            with self.assertRaises(ValueError):
                stock.reviewed_subject(wrong,pin,now)

    def test_reject_wrong_role_duplicate_digest_and_release_drift(self):
        original=copy.deepcopy(self.statement)
        self.statement["Protocol"]="disposable"
        with self.assertRaises(ValueError):
            self.review()
        self.statement=copy.deepcopy(original)
        self.statement["Authority"]["Held"]["Core"][0]="1"*64
        with self.assertRaises(ValueError):
            self.review()
        self.statement=original
        self.statement["Authority"]["Held"]["Release"]["Size"]+=1
        with self.assertRaises(ValueError):
            self.review()

    def test_observation_is_required_and_clock_rollback_refuses(self):
        raw=stock.canonical(self.statement)
        pin=hashlib.sha256(raw).hexdigest()
        def run(times):
            return stock.produce_exact(None,raw,pin,clock=iter(times).__next__,
                policy=None,current_id=1,kickoff_id=2,witness_id=3,witness_sha="a"*64,
                enrollment_workflow_id=4,enrollment_workflow_blob="b"*40)
        with patch.object(stock,"observe_release",return_value={}),patch.object(stock,"observe_original",return_value={}):
            with patch.object(stock,"permit_solo_commission",return_value=False),self.assertRaises(ValueError):
                run((200,201))
            with patch.object(stock,"permit_solo_commission",return_value=True):
                with self.assertRaises(ValueError):
                    run((200,199))
                self.assertEqual(run((200,201)),raw)


if __name__=="__main__":
    unittest.main()
