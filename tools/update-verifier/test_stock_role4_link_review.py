"""Offline exact API-shape tests; no live approval, compiler or protected operation."""
from copy import deepcopy
from datetime import datetime, timezone
from io import BytesIO
from unittest import TestCase, main
from zipfile import ZipFile

import stock_role4_link_review as r

SOURCE, TREE, V = "a"*40,"b"*40,"c"*40
ROOT=f"repos/JediRhymeTrix/PresSense"
P,C,PID,CID,COM=10,20,11,21,31
T="2026-12-29T06:{:02d}:00Z"
NOW=datetime(2026,12,29,6,27,tzinfo=timezone.utc).timestamp()


class Read:
    def __init__(self):
        self.rows={}
        self.archives={}
        self.get_count={}
    def json(self,path):
        self.get_count[path]=self.get_count.get(path,0)+1
        return deepcopy(self.rows[path])
    def bytes(self,path):
        return self.archives[path]
    def place(self,tail,data):
        self.rows[ROOT+tail]=data
    def artifact(self,ident,name,leaf,raw,minute):
        out=BytesIO()
        with ZipFile(out,"w") as z:
            z.writestr(leaf,raw)
        b=out.getvalue()
        digest=r.sha(b)
        endpoint=f"/actions/artifacts/{ident}"
        self.place(endpoint,dict(id=ident,name=name,expired=False,size_in_bytes=len(b),digest="sha256:"+digest,
            created_at=T.format(minute),workflow_run=dict(id=P,head_branch="main",head_sha=SOURCE,
            repository_id=r.REPO_ID,head_repository_id=r.REPO_ID)))
        self.archives[ROOT+endpoint+"/zip"]=b
        return digest


def official():
    f=Read()
    f.place(f"/environments/{r.ENV}",dict(name=r.ENV,id=r.ENV_ID,can_admins_bypass=False,
        deployment_branch_policy=dict(custom_branch_policies=True,protected_branches=False),
        protection_rules=[dict(type="required_reviewers",prevent_self_review=True,
                                   reviewers=[dict(type="User",reviewer={"id":r.OWNER})])]))
    f.place(f"/environments/{r.ENV}/deployment-branch-policies",dict(total_count=1,branch_policies=[dict(name="main",type="branch")]))
    f.place("/branches/main",dict(name="main",protected=True,commit={"sha":SOURCE}))
    f.place(f"/git/commits/{SOURCE}",dict(sha=SOURCE,tree={"sha":TREE}))
    for run,id_,path,blob,actor,job,start,end in (
            (P,PID,r.KICKOFF,"d",r.OWNER,"kickoff",16,21),
            (C,CID,r.REVIEW,"e",r.BOT,"review-role4-build",22,24),
            (None,COM,r.COMMISSION,"f",None,None,None,None)):
        f.place(f"/actions/workflows/{id_}",dict(id=id_,path=path,state="active"))
        f.place(f"/contents/{path}?ref={SOURCE}",dict(path=path,type="file",sha=blob*40))
        if run is None:
            continue
        a=dict(id=actor,type="User" if actor==r.OWNER else "Bot",login="github-actions[bot]" if actor==r.BOT else "owner")
        f.place(f"/actions/runs/{run}/attempts/1",dict(id=run,workflow_id=id_,run_attempt=1,event="workflow_dispatch",
            head_branch="main",head_sha=SOURCE,repository={"id":r.REPO_ID},head_repository={"id":r.REPO_ID},
            actor=a,triggering_actor=a,path=path+"@main",status="completed",conclusion="success"))
        f.place(f"/actions/runs/{run}/attempts/1/jobs?per_page=100",dict(total_count=1,jobs=[dict(id=1000+run,
            run_id=run,runner_id=run,runner_group_name="GitHub Actions",runner_name="GitHub Actions 99",labels=["ubuntu-24.04"],
            head_sha=SOURCE,name=job,run_attempt=1,status="completed",conclusion="success",
            started_at=T.format(start),completed_at=T.format(end))]))
    witness=r.canonical(dict(schema=r.WITNESS,repository_id=r.REPO_ID,source=SOURCE,
                            owner_kickoff=P,child_run=C,attempt=1,kickoff_workflow=PID,review_workflow=CID))
    wsha=f.artifact(71,f"{r.WITNESS}-{P}",r.WITNESS+".json",witness,18)
    p=dict(schema=r.PLAN,repo_id=r.REPO_ID,environment_id=r.ENV_ID,source=SOURCE,tree=TREE,
          commissioner_workflow=COM,commissioner_blob="f"*40,review_workflow=CID,review_blob="e"*40,
          kickoff_workflow=PID,kickoff_blob="d"*40,owner_kickoff=P,child_run=C,witness_artifact=71,witness_sha256=wsha,
          verifier_source=V,verifier_archive_sha256="1"*64,go_exe_sha256="2"*64,go_version="go1.27.3 windows/amd64",
          go_toolchain_archive_sha256="3"*64,go_toolchain_projection_sha256="7"*64,dependencies_sha256="4"*64,go_mod_sha256="5"*64,go_sum_sha256="6"*64,
          issued=int(NOW-600),expires=int(NOW+600))
    raw=r.canonical(p)
    digest=f.artifact(72,f"{r.PLAN}-{C}",r.PLAN+".json",raw,19)
    f.place(f"/actions/runs/{C}/approvals",[dict(state="approved",user=dict(id=r.OWNER,type="User"),
              environments=[dict(id=r.ENV_ID,name=r.ENV)],comment=f"{r.PURPOSE} artifact=72 outer={digest} plan={r.sha(raw)}")])
    return f,p


def observed(f,clock=lambda:NOW):
    return r.observe_link(f,run=C,kickoff=P,source=SOURCE,clock=clock)


class LinkReview(TestCase):
    def test_exact_distinct_review(self):
        f,p=official()
        x=observed(f)
        self.assertEqual((x.source,x.tree,x.verifier_source,x.commissioner_workflow,x.plan_sha256,x.job),
                         (SOURCE,TREE,V,COM,r.sha(r.canonical(p)),1020))
        self.assertEqual(f.get_count[ROOT+f"/actions/runs/{C}/approvals"],2)
        self.assertEqual(f.get_count[ROOT+"/branches/main"],2)

    def test_different_role_or_wrong_original(self):
        for case in ("commission-comment","fork","rerun","blob","self-hosted","owner-child","wrong-artifact","advanced"):
            with self.subTest(case=case):
                f,_=official()
                a=f.rows[ROOT+f"/actions/runs/{C}/approvals"][0]
                run=f.rows[ROOT+f"/actions/runs/{C}/attempts/1"]
                if case=="commission-comment":
                    a["comment"]=a["comment"].replace(r.PURPOSE,"presense-stock-commission-v1")
                elif case=="fork":
                    run["head_repository"]["id"]=42
                elif case=="rerun":
                    run["run_attempt"]=2
                elif case=="blob":
                    f.rows[ROOT+f"/contents/{r.COMMISSION}?ref={SOURCE}"]["sha"]="1"*40
                elif case=="self-hosted":
                    f.rows[ROOT+f"/actions/runs/{C}/attempts/1/jobs?per_page=100"]["jobs"][0]["labels"]=["self-hosted"]
                elif case=="owner-child":
                    run["actor"]={"id":r.OWNER,"type":"User"}
                elif case=="wrong-artifact":
                    f.rows[ROOT+"/actions/artifacts/72"]["workflow_run"]["id"]=C
                elif case=="advanced":
                    f.rows[ROOT+"/branches/main"]["commit"]["sha"]=V
                with self.assertRaises(ValueError):
                    observed(f)

    def test_revoked_during_read(self):
        f,_=official()
        get=f.json
        route=ROOT+f"/actions/runs/{C}/approvals"
        def changed(path):
            row=get(path)
            if path==route and f.get_count[path]>1:
                row[0]["state"]="rejected"
            return row
        f.json=changed
        with self.assertRaises(ValueError):
            observed(f)

    def test_expires_while_reading(self):
        f,p=official()
        ticks=iter([NOW,NOW,p["expires"]])
        with self.assertRaises(ValueError):
            observed(f,lambda:next(ticks))


if __name__=="__main__":
    main()
