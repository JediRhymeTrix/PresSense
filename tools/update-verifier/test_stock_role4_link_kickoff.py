"""Original Role4 workflow preflight. No real GitHub call/dispatch."""
from copy import deepcopy
from pathlib import Path
from unittest import TestCase, main
from unittest.mock import patch

import stock_role4_link_kickoff as k
import stock_role4_link_review as role
from test_stock_role4_link_review import SOURCE,TREE,NOW,ROOT,P,C,PID,CID,COM,official,T


def inputs():
    data=dict(schema=k.INPUT,source=SOURCE,tree=TREE,go_version="go1.27.3 windows/amd64",
              **{x:("f"*40 if x=="verifier_source" else "e"*64) for x in k.PINS})
    raw=k.canonical(data)
    env=dict(ROLE4_PROPOSAL=raw.decode("ascii"),ROLE4_PROPOSAL_SHA256=k.sha(raw))
    event=dict(workflow=k.KICKOFF,ref="main",repository=dict(id=k.REPO_ID,full_name=k.REPO),
               sender=dict(id=k.OWNER,type="User"),inputs=dict(proposal=raw.decode("ascii"),proposal_sha256=k.sha(raw)))
    return data,env,event


class Kickoff(TestCase):
    def test_dispatch_proposal_must_be_native_exact_owner_event(self):
        p,env,event=inputs()
        with patch.object(k,"read_owner_event",return_value=event):
            self.assertEqual(k.proposal(env,Path("/unused"),SOURCE),(p,env["ROLE4_PROPOSAL_SHA256"]))
        for key,value in (("ref","other"),("sender",{"id":k.BOT,"type":"Bot"}),
                          ("inputs",dict(event["inputs"],proposal_sha256="9"*64))):
            with self.subTest(key=key),patch.object(k,"read_owner_event",return_value=dict(event,**{key:value})):
                with self.assertRaises(ValueError):
                    k.proposal(env,Path("/unused"),SOURCE)

    def test_original_role_paths_must_be_registered_at_C(self):
        f,_=official()
        for path,n in ((k.KICKOFF,PID),(k.REVIEW,CID),(k.COMMISSION,COM)):
            f.place("/actions/workflows/"+Path(path).name,f.rows[ROOT+f"/actions/workflows/{n}"])
        checked=k.workflow_ids(lambda route:f.json(k.api_path(route)),SOURCE)
        self.assertEqual((checked["kickoff_workflow"],checked["review_workflow"],checked["commissioner_workflow"]),(PID,CID,COM))
        f.rows[ROOT+f"/actions/workflows/{COM}"]["path"]=k.COMMISSION+".draft"
        with self.assertRaises(ValueError):
            k.workflow_ids(lambda route:f.json(k.api_path(route)),SOURCE)

    def test_live_reviewer_cannot_issue_detached_build_receipt(self):
        f,_=official()
        record=f.rows[ROOT+f"/actions/runs/{C}/attempts/1"]
        record.update(status="in_progress",conclusion=None)
        job=f.rows[ROOT+f"/actions/runs/{C}/attempts/1/jobs?per_page=100"]["jobs"][0]
        job.update(status="in_progress",conclusion=None,completed_at=None)
        with self.assertRaises(ValueError):
            role.observe_link(f,run=C,kickoff=P,source=SOURCE,clock=lambda:NOW)
        env=dict(GITHUB_REPOSITORY=k.REPO,GITHUB_REPOSITORY_ID=str(k.REPO_ID),GITHUB_ACTOR_ID=str(k.BOT),
                 GITHUB_REF=k.REF,GITHUB_REF_PROTECTED="true",GITHUB_EVENT_NAME="workflow_dispatch",GITHUB_RUN_ATTEMPT="1",
                 GITHUB_JOB="review-role4-build",RUNNER_ENVIRONMENT="github-hosted",RUNNER_OS="Linux",
                 GITHUB_SHA=SOURCE,GITHUB_WORKFLOW_SHA=SOURCE,PS_STOCK_ROLE4_REVIEW_SOURCE=SOURCE,
                 GITHUB_WORKFLOW_REF=f"{k.REPO}/{k.REVIEW}@{k.REF}",GITHUB_RUN_ID=str(C),ROLE4_KICKOFF=str(P))
        with patch.object(k.time,"time",return_value=NOW):
            self.assertIsNone(k.reviewer(f,env))
            with self.assertRaises(ValueError):
                k.reviewer(f,dict(env,ROLE4_KICKOFF=str(C)))


if __name__=="__main__":
    main()
