import datetime
import hashlib
import io
import json
from pathlib import Path
import tempfile
import sys
from types import SimpleNamespace
import unittest
from unittest.mock import patch
from zipfile import ZipFile

import initial_alpha_enrollment_original as entry

def timestamp(n):
    return datetime.datetime.fromtimestamp(n,datetime.timezone.utc).isoformat().replace("+00:00","Z")

@unittest.skipUnless(sys.platform=="linux","official artifact claim runs on Linux")
class ClaimTests(unittest.TestCase):
    def setUp(self):
        self.t=tempfile.TemporaryDirectory()
        self.addCleanup(self.t.cleanup)
        self.root=Path(self.t.name).resolve()
        self.now=1735689640
        self.approval="a"*64
        self.plan=SimpleNamespace(enrollment_commit="b"*40,kickoff_run=91)
        self.original={"run_started_at":timestamp(self.now-30)}
        self.raw=entry.canonical(entry.marker(self.plan,self.approval,self.now-25,self.now+20))
        (self.root/entry.CLAIM_LEAF).write_bytes(self.raw)
        z=io.BytesIO()
        with ZipFile(z,"w") as f: f.writestr(entry.CLAIM_LEAF,self.raw)
        self.archive=z.getvalue()
        s=hashlib.sha256(self.archive).hexdigest()
        self.env={"STOCK_ENROLLMENT_FRESH_CLAIM_ID":"17","STOCK_ENROLLMENT_FRESH_CLAIM_SHA256":s}
        self.meta={"id":17,"name":entry.CLAIM_NAME,"created_at":timestamp(self.now-20),"expired":False,
                   "digest":"sha256:"+s,"size_in_bytes":len(self.archive),"workflow_run":{
                       "id":91,"head_branch":"main","head_sha":"b"*40,"repository_id":entry.REPO_ID,"head_repository_id":entry.REPO_ID}}
        self.step={"name":entry.WORKER_STEP,"status":"completed","conclusion":"success",
                   "started_at":timestamp(self.now-24),"completed_at":timestamp(self.now-18)}
        self.job={"name":"kickoff","run_id":91,"run_attempt":1,"head_sha":"b"*40,"status":"in_progress",
                  "conclusion":None,"labels":["ubuntu-24.04"],"steps":[self.step]}
        self.job_info={"total_count":1,"jobs":[self.job]}
    def get(self,url):
        if url==entry.api_path("/actions/artifacts/17"): return self.meta
        if url==entry.api_path("/actions/runs/91/attempts/1/jobs?per_page=100"): return self.job_info
        self.fail("unexpected route")
    def fetch(self,url,cap):
        self.assertEqual(url,entry.api_path("/actions/artifacts/17/zip"))
        self.assertLessEqual(len(self.archive),cap)
        return self.archive
    def claim(self):
        read=SimpleNamespace(json=self.get)
        return entry.consume_remote_claim(read,self.fetch,self.env,self.root,self.plan,self.approval,self.now,self.original)

    def test_server_created_artifact_and_existing_same_process_scope(self):
        first,cutoff=self.claim()
        self.assertEqual(cutoff,self.now+20)
        second,_=self.claim()
        with patch.object(entry.time,"time",return_value=self.now):
            with self.assertRaises(ValueError): first(entry.REPO_ID,entry.KICKOFF,92,1)
            self.assertTrue(first(entry.REPO_ID,entry.KICKOFF,91,1))
            with self.assertRaises(FileExistsError): second(entry.REPO_ID,entry.KICKOFF,91,1)

    def test_no_fresh_positive_job_output_never_reserves(self):
        self.step["conclusion"]="failure"
        with self.assertRaises(ValueError): self.claim()
        self.step["conclusion"]="success"
        self.env.pop("STOCK_ENROLLMENT_FRESH_CLAIM_ID")
        with self.assertRaises(ValueError): self.claim()
        self.assertEqual([p.name for p in self.root.iterdir()],[entry.CLAIM_LEAF])

    def test_cross_original_or_same_name_from_before_step_rejected(self):
        self.meta["workflow_run"]["id"]=92
        with self.assertRaises(ValueError): self.claim()
        self.meta["workflow_run"]["id"]=91
        self.meta["created_at"]=timestamp(self.now-29)
        with self.assertRaises(ValueError): self.claim()

    def test_local_record_must_match_and_expired_claim_stays_closed(self):
        marker=self.root/entry.CLAIM_LEAF
        marker.write_bytes(b"{}")
        with self.assertRaises(ValueError): self.claim()
        marker.write_bytes(self.raw)
        self.now+=21
        with self.assertRaises(ValueError): self.claim()
        self.assertEqual([p.name for p in self.root.iterdir()],[entry.CLAIM_LEAF])

class OwnerCommitmentTests(unittest.TestCase):
    def test_repo_vars_cannot_choose_verifier_expectation(self):
        p="a"*64; r="9"*64
        x={"inputs":{"approved_policy_sha256":p,"approved_reader_sha256":r},
           "ref":entry.REF,"workflow":entry.KICKOFF,
           "repository":{"id":entry.REPO_ID,"full_name":entry.REPO},
           "sender":{"id":entry.OWNER_ID,"type":"User"}}
        self.assertEqual(entry.owner_event_commitments(x,p,r),(p,r))
        for event,new_p,new_r in [(x,"c"*64,r),(x,p,"c"*64),
                ({**x,"sender":{"id":1,"type":"Bot"}},p,r),({**x,"workflow":"other.yml"},p,r),
                ({**x,"inputs":{**x["inputs"],"third":r}},p,r)]:
            with self.assertRaises(ValueError): entry.owner_event_commitments(event,new_p,new_r)

    def test_actual_post_adapter_refuses_expired_or_reversed_clocks(self):
        p=SimpleNamespace(enrollment_workflow=6)
        path=entry.api_path("/actions/workflows/6/dispatches")
        with patch.object(entry.subprocess,"run") as gh:
            for wall,tick in ((20,5),(12,10),(9,5)):
                with patch.object(entry.time,"time",return_value=wall), \
                     patch.object(entry.time,"monotonic",return_value=tick), self.assertRaises(ValueError):
                    entry.fixed_post({},p,10,20,10,path,"2026-03-10",b'{"ref":"main"}')
            gh.assert_not_called()

@unittest.skipUnless(sys.platform=="linux","official artifact carrier runs on Linux")
class PacketClosureTests(unittest.TestCase):
    def test_exact_witness_yields_only_the_existing_child_intake_packet(self):
        import contextlib
        with tempfile.TemporaryDirectory() as name:
            root=Path(name).resolve(); now=1735689640
            subject=b'{"signed":"offline-fixture"}'
            p=SimpleNamespace(enrollment_commit="b"*40,kickoff_run=91,kickoff_workflow=4,enrollment_workflow=5,
                subject_sha256=hashlib.sha256(subject).hexdigest())
            release={"Tag":"v0.1.999-alpha.1","ReleaseID":7,"Commit":"b"*40}
            evidence={"Authority":{"Immutable":release},"Expires":now+40}
            body={"schema":1,"phase":"enrollment","repository_id":entry.REPO_ID,"ref":entry.REF,
                  "source":p.enrollment_commit,"tag":release["Tag"],"scope_sha256":p.subject_sha256,
                  "release_id":release["ReleaseID"],"release_source":release["Commit"],"kickoff_id":91,
                  "kickoff_attempt":1,"child_id":92,"child_attempt":1,"nonce":"c"*64,"issued":now-9,"expires":now+30}
            exact=entry.canonical(body)
            (root/entry.WITNESS_LEAF).write_bytes(exact)
            event={"STOCK_ENROLLMENT_CHILD":"92","STOCK_ENROLLMENT_WITNESS_ID":"14",
                   "STOCK_ENROLLMENT_WITNESS_SHA256":"a"*64}
            captured=[]
            with contextlib.ExitStack() as patches:
                for key,value in {
                    "current_artifact":lambda *args: ({"created_at":timestamp(now-5)},exact),
                    "reviewed_subject":lambda *args:evidence,
                    "observe_release":lambda *args:release,
                    "active_owner":lambda *args:{},
                    "rest":lambda read,path:{"id":92,"status":"waiting","conclusion":None} if "/runs/" in path else {"id":5},
                    "observed_run":lambda *args: True,
                    "normalize_stock_enrollment_path":lambda row,*args:row,
                    "output":lambda root,env,out:captured.append(out)
                }.items():
                    patches.enter_context(patch.object(entry,key,value))
                entry.pack(None,None,event,root,p,subject,lambda:now)
                with self.assertRaises(ValueError):
                    entry.pack(None,None,{**event,"STOCK_ENROLLMENT_CHILD":"93"},root,p,subject,lambda:now)
            d=root/"presense-stock-enrollment-inputs-92"
            self.assertEqual({x.name for x in d.iterdir()},{entry.POLICY,entry.REVIEWED})
            raw=(d/entry.POLICY).read_bytes()
            self.assertEqual(json.loads(raw),{"source":p.enrollment_commit,"run_id":92,"kickoff_id":91,
                "workflow_id":5,"witness_workflow_id":4,"child_nonce":"c"*64,"reviewed_statement_sha256":p.subject_sha256})
            self.assertEqual((d/entry.REVIEWED).read_bytes(),subject)
            self.assertEqual(captured,[{"policy_sha256":hashlib.sha256(raw).hexdigest()}])

    def test_owner_comment_requires_actual_exact_two_member_archive(self):
        import contextlib
        with tempfile.TemporaryDirectory() as name:
            root=Path(name).resolve(); now=1735689640
            subj=b"fake-verified-commission-for-transport-test"
            plan=SimpleNamespace(kickoff_run=1,enrollment_workflow=3,kickoff_workflow=2,
                enrollment_commit="a"*40,subject_sha256=hashlib.sha256(subj).hexdigest())
            base={"source":plan.enrollment_commit,"run_id":4,"kickoff_id":1,"workflow_id":3,
                  "witness_workflow_id":2,"child_nonce":"c"*64,"reviewed_statement_sha256":plan.subject_sha256}
            b=entry.canonical(base); label="presense-stock-enrollment-inputs-4"
            d=root/label; d.mkdir()
            (d/entry.POLICY).write_bytes(b); (d/entry.REVIEWED).write_bytes(subj)
            (root/entry.WITNESS_LEAF).write_bytes(entry.canonical({"nonce":"c"*64,"child_id":4,
                                                                "issued":now-10,"expires":now+15}))
            z=io.BytesIO()
            with ZipFile(z,"w") as f: f.writestr(entry.POLICY,b); f.writestr(entry.REVIEWED,subj)
            archive=z.getvalue(); outer=hashlib.sha256(archive).hexdigest()
            policy_sha=hashlib.sha256(b).hexdigest()
            env={"STOCK_ENROLLMENT_CHILD":"4","STOCK_ENROLLMENT_PACKET_ID":"6",
                 "STOCK_ENROLLMENT_PACKET_SHA256":outer,"STOCK_ENROLLMENT_PACKET_POLICY_SHA256":policy_sha}
            meta={"id":6,"name":label,"expired":False,"digest":"sha256:"+outer,"size_in_bytes":len(archive),
                  "created_at":timestamp(now-5),"workflow_run":{"id":1,"head_sha":plan.enrollment_commit,
                  "head_branch":"main","repository_id":entry.REPO_ID,"head_repository_id":entry.REPO_ID}}
            read=SimpleNamespace(json=lambda path:meta)
            pending=[{"environment":{"id":entry.ENV_ID,"name":entry.ENVIRONMENT},
                      "reviewers":[{"type":"User","reviewer":{"id":entry.OWNER_ID}}]}]
            self.assertFalse(entry.exact_pending_review([]))
            with self.assertRaises(ValueError):
                entry.exact_pending_review([{"environment":{"id":1,"name":"unexpected"}}])
            with contextlib.ExitStack() as patches:
                for key,value in {
                    "reviewed_subject":lambda *args:{"Authority":{"Immutable":{"ReleaseID":7}}},
                    "observe_release":lambda *args:{},
                    "rest":lambda read,path:pending if path.endswith("/pending_deployments") else (
                        {"id":4,"status":"waiting","conclusion":None} if "/runs/" in path else {"id":3}),
                    "active_owner":lambda *args:{},
                    "observed_run":lambda *args:True,
                    "normalize_stock_enrollment_path":lambda row,*args:row
                }.items(): patches.enter_context(patch.object(entry,key,value))
                note=entry.owner_packet_note(read,lambda *args:archive,env,root,plan,lambda:now)
                self.assertEqual(note,f"presense-stock-enrollment-v1 artifact=6 outer={outer} policy={policy_sha}")
                with self.assertRaises(ValueError):
                    entry.owner_packet_note(read,lambda *args:archive+b"x",env,root,plan,lambda:now)
                with self.assertRaises(ValueError):
                    entry.owner_packet_note(read,lambda *args:archive,env,root,plan,lambda:now+20)

if __name__=="__main__":
    unittest.main()
