"""Scoped original owner→Actions path tests, no hosted connections."""
from datetime import datetime,timezone
import dataclasses
import io
import json
from pathlib import Path
import sys
import unittest
from unittest.mock import patch
from zipfile import ZipFile

sys.path.insert(0,str(Path(__file__).resolve().parents[1]/"tools"/"update-verifier"))
import hosted_owner_original as m

NOW=datetime(2026,12,29,2,0,tzinfo=timezone.utc)
ARGS=m.OriginalInputs("a"*40,"b"*40,71,72,"1"*40,"2"*40,"c"*40,73,74,
    ".github/workflows/verified-input-only.yml","3"*40,75,"d"*64,900,"e"*64,"f"*64,
    "2026-12-29T02:00:00Z","2026-12-29T02:45:00Z")
RAW=m.canonical({**dataclasses.asdict(ARGS),"schema":"presense-hosted-build-initial-intent-v1"})
SOURCE="4"*40
TREE="5"*40
ENV={"GITHUB_REPOSITORY":m.REPO,"GITHUB_REPOSITORY_ID":str(m.REPO_ID),"GITHUB_REF":m.REF,
     "GITHUB_REF_PROTECTED":"true","GITHUB_EVENT_NAME":"workflow_dispatch","GITHUB_RUN_ATTEMPT":"1",
     "GITHUB_ACTOR_ID":str(m.OWNER),"RUNNER_ENVIRONMENT":"github-hosted","RUNNER_OS":"Linux",
     "GITHUB_WORKFLOW_REF":f"{m.REPO}/{m.KICKOFF}@{m.REF}","GITHUB_SHA":SOURCE,
     "GITHUB_WORKFLOW_SHA":SOURCE,"GITHUB_RUN_ID":"76"}


class HostedKickoffTests(unittest.TestCase):
    def setUp(self):
        self.posted=[]
        self.values={"/branches/main":{"protected":True,"commit":{"sha":SOURCE}},
                     f"/git/commits/{SOURCE}":{"sha":SOURCE,"tree":{"sha":TREE}},
                     f"/git/commits/{ARGS.product_commit}":{"sha":ARGS.product_commit,
                         "tree":{"sha":ARGS.product_tree}}}
        for w,p,sc,bl in ((71,m.CHILD,SOURCE,ARGS.build_workflow_blob),
                          (72,m.KICKOFF,SOURCE,ARGS.kickoff_workflow_blob),
                          (74,ARGS.input_workflow_path,ARGS.input_original_commit,ARGS.input_workflow_blob)):
            self.values[f"/actions/workflows/{w}"]={"id":w,"path":p,"state":"active"}
            self.values[f"/contents/{p}?ref={sc}"]={"type":"file","path":p,"sha":bl}
        for n,w,source,a,st,result in ((73,74,ARGS.input_original_commit,m.BOT,"completed","success"),
             (76,72,SOURCE,m.OWNER,"in_progress",None),(77,71,SOURCE,m.BOT,"queued",None)):
            actor={"id":a,"type":"Bot" if a==m.BOT else "User","login":m.BOT_LOGIN if a==m.BOT else "test-owner"}
            self.values[f"/actions/runs/{n}"]={"id":n,"workflow_id":w,"run_attempt":1,"event":"workflow_dispatch",
                "head_branch":"main","head_sha":source,"actor":actor,"triggering_actor":actor,
                "status":st,"conclusion":result,"repository":{"id":m.REPO_ID},"head_repository":{"id":m.REPO_ID}}
        self.values["/actions/artifacts/75"]={"id":75,"name":m.INPUT_NAME,"expired":False,
            "digest":"sha256:"+ARGS.input_archive_sha256,"size_in_bytes":ARGS.input_archive_bytes,
            "workflow_run":{"id":73,"head_sha":ARGS.input_original_commit,"head_branch":"main",
                            "head_repository_id":m.REPO_ID}}
    def send(self,url,body):
        self.posted.append((url,body))
        return 200,{"workflow_run_id":77,"run_url":f"https://api.github.com/repos/{m.REPO}/actions/runs/77",
                    "html_url":f"https://github.com/{m.REPO}/actions/runs/77"}
    def read(self,path,binary=False):
        return self.values[path]
    def start(self,env=ENV,retain=lambda *_:True):
        return m.one_child(RAW,env,self.read,self.send,retain,now=lambda:NOW)

    def test_default_and_untrusted_intent_refuse_before_any_post(self):
        with self.assertRaises(ValueError):
            self.start()
        with patch.object(m,"ENROLLED_INTENT_SHA256","3"*64):
            with self.assertRaises(ValueError):
                self.start()
        self.assertEqual(self.posted,[])

    def test_one_actual_returned_bot_child(self):
        with patch.object(m,"ENROLLED_INTENT_SHA256",m.sha(RAW)):
            run,witness=self.start(retain=lambda r,d:r==76 and d==m.sha(RAW) and not self.posted)
        self.assertEqual(run,77)
        self.assertEqual(json.loads(witness)["build_run_id"],77)
        self.assertEqual(self.posted,[("/actions/workflows/71/dispatches",{"ref":"main","inputs":{"kickoff-id":"76"}})])

    def test_changed_input_artifact_or_approval_scope_never_posts(self):
        with patch.object(m,"ENROLLED_INTENT_SHA256",m.sha(RAW)):
            with self.assertRaises(ValueError):
                self.start(retain=lambda *_:False)
            self.values["/actions/artifacts/75"]["digest"]="sha256:"+"9"*64
            with self.assertRaises(ValueError):
                self.start()
        self.assertEqual(self.posted,[])

    def test_plan_matches_c7_exact_actual_original_witness(self):
        out=io.BytesIO()
        with ZipFile(out,"w") as files:
            files.writestr(m.WITNESS_LEAF,m.make_witness(ARGS,76,77,SOURCE,TREE))
        content=out.getvalue()
        digest=m.sha(content)
        self.values["/actions/artifacts/78"]={"id":78,"name":"presense-hosted-build-owner-kickoff-76",
            "digest":"sha256:"+digest,"expired":False,"size_in_bytes":len(content),
            "workflow_run":{"id":76,"head_sha":SOURCE,"head_branch":"main","head_repository_id":m.REPO_ID}}
        self.values["/actions/artifacts/78/zip"]=content
        with patch.object(m,"ENROLLED_INTENT_SHA256",m.sha(RAW)):
            plan=m.original_plan(RAW,ENV,77,78,digest,self.read,now=lambda:NOW)
        self.assertEqual(json.loads(plan)["original_run"],77)
        self.assertEqual(json.loads(plan)["input_archive_sha256"],ARGS.input_archive_sha256)
        self.assertEqual(json.loads(plan)["witness_archive"],digest)
        self.assertEqual(self.posted,[])
