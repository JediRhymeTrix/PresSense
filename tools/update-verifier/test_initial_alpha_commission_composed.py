
import copy
import hashlib
import io
import json
from pathlib import Path
import tempfile
from zipfile import ZipFile
from unittest import TestCase
from unittest.mock import Mock, patch

import alpha_solo_commission as permission
import initial_alpha_commission_intake as intake
import initial_alpha_commission_job as job
import initial_alpha_commission_subject as stock
import test_initial_alpha_commission_subject as examples

NOW=200
SOURCE="9"*40
BLOB="c"*40
WFA,WFB,WFC=41,42,43
PARENT,CHILD,WITNESS,PACK=81,82,83,84


def canonical(value):
    return json.dumps(value,ensure_ascii=True,sort_keys=True,separators=(",",":")).encode("ascii")


def packet(leaves):
    f=io.BytesIO()
    with ZipFile(f,"w") as z:
        for k,v in leaves.items():
            z.writestr(k,v)
    return f.getvalue()


def sha(raw):
    return hashlib.sha256(raw).hexdigest()


class OriginalHistory:
    def __init__(self, suffix):
        self.entries={}
        demo=examples.StockSubject()
        demo.setUp()
        self.original=stock.canonical(demo.statement)
        r=demo.statement["Authority"]["Immutable"]
        subject_sha=sha(self.original)
        workflow_of_release=demo.statement["Authority"]["WorkflowCommit"]
        repo={"id":permission.REPO_ID}
        owner={"id":permission.OWNER_ID,"login":"owner","type":"User"}
        bot={"id":permission.BOT_ID,"login":permission.BOT_LOGIN,"type":"Bot"}
        self.put("/",{**repo,"full_name":permission.REPO,"visibility":"public","fork":False,"default_branch":"main"})
        self.put("/branches/main",{"name":"main","protected":True,"commit":{"sha":SOURCE}})
        self.put(f"/contents/{stock.ENROLLMENT_PATH}?ref={workflow_of_release}",
                 {"path":stock.ENROLLMENT_PATH,"type":"file","sha":BLOB})
        e={"id":intake.ENV_ID,"name":permission.ENVIRONMENT}
        self.put(f"/environments/{permission.ENVIRONMENT}",{**e,"can_admins_bypass":False,
             "deployment_branch_policy":{"protected_branches":False,"custom_branch_policies":True},
             "protection_rules":[{"type":"branch_policy"},{"type":"required_reviewers","prevent_self_review":True,
                 "reviewers":[{"type":"User","reviewer":{"id":permission.OWNER_ID}}]}]})
        self.put(f"/environments/{permission.ENVIRONMENT}/deployment-branch-policies",
                 {"total_count":1,"branch_policies":[{"name":"main","type":"branch"}]})
        for ident,n in [(WFA,permission.WITNESS),(WFB,permission.WORKFLOW),(WFC,stock.ENROLLMENT_PATH)]:
            self.put(f"/actions/workflows/{ident}",{"id":ident,"path":n,"state":"active"})
        for n,w,actor,st,c in [(PARENT,WFA,owner,"completed","success"),(CHILD,WFB,bot,"in_progress",None)]:
            self.put(f"/actions/runs/{n}",{"id":n,"path":(permission.WITNESS if n==PARENT else permission.WORKFLOW)+suffix,
                "workflow_id":w,"run_attempt":1,"event":"workflow_dispatch","repository":repo,"head_repository":repo,
                "head_branch":"main","head_sha":SOURCE,"actor":actor,"triggering_actor":actor,"status":st,"conclusion":c,
                "run_started_at":"1970-01-01T00:02:30Z" if n==PARENT else "1970-01-01T00:02:40Z",
                "updated_at":"1970-01-01T00:02:50Z"})
        wit=canonical({"repository_id":permission.REPO_ID,"kickoff_id":PARENT,"kickoff_attempt":1,
             "dispatch_returned_run_id":CHILD,"child_attempt":1,"source":SOURCE,"ref":permission.REF,
             "release_id":r["ReleaseID"],"profile_sha256":subject_sha,"nonce":"f"*64})
        witness=packet({"initial-alpha-commissioning-kickoff.json":wit})
        self.art(WITNESS,"initial-alpha-commissioning-kickoff",witness)
        raw=canonical({"source":SOURCE,"commissioner_workflow_id":WFB,"witness_workflow_id":WFA,
                "environment_id":intake.ENV_ID,"original_kickoff_run":PARENT,"bot_child_run":CHILD,"witness_artifact":WITNESS,
                "witness_archive_sha256":sha(witness),"enrollment_workflow":WFC,"enrollment_workflow_blob":BLOB,
                "reviewed_statement_sha256":subject_sha})
        packed=packet({intake.POLICY:raw,intake.REVIEWED:self.original})
        self.art(PACK,f"presense-stock-commissioning-inputs-{CHILD}",packed)
        comment=f"presense-stock-commission-v1 artifact={PACK} outer={sha(packed)} policy={sha(raw)}"
        self.put(f"/actions/runs/{CHILD}/approvals",[{"state":"approved","user":owner,"environments":[e],"comment":comment}])
        def asset(n,name,d,size):
            return {"id":n,"name":name,"size":size,"state":"uploaded","digest":"sha256:"+d,
                    "url":"https://api.github.com/"+stock.api_path(f"/releases/assets/{n}")}
        self.put(f"/releases/{r['ReleaseID']}",{"id":r["ReleaseID"],"tag_name":r["Tag"],"immutable":True,"draft":False,
                 "prerelease":True,"assets":[asset(r["AssetID"],r["Asset"],r["SHA256"],r["Size"]),
                 asset(104,"update-index.json",r["IndexSHA256"],77),
                 asset(r["Archive"]["AssetID"],r["Archive"]["Name"],r["Archive"]["SHA256"],r["Archive"]["Size"])]})
        self.put(f"/git/ref/tags/{r['Tag']}",{"ref":"refs/tags/"+r["Tag"],"object":{"type":"commit","sha":r["Commit"]}})

    def art(self,n,name,content):
        self.put(f"/actions/artifacts/{n}",{"id":n,"name":name,"expired":False,"digest":"sha256:"+sha(content),
            "size_in_bytes":len(content),"created_at":"1970-01-01T00:02:40Z",
            "workflow_run":{"id":PARENT,"head_sha":SOURCE,"head_branch":"main","head_repository_id":permission.REPO_ID}})
        self.put(f"/actions/artifacts/{n}/zip",content)

    def put(self,path,data):
        self.entries[intake.api_path(path).rstrip("/")]=data

    def json(self,path):
        return copy.deepcopy(self.entries[path])

    def bytes(self,path):
        return self.entries[path]

    def run(self,path):
        env={"GITHUB_REPOSITORY":permission.REPO,"GITHUB_REPOSITORY_ID":str(permission.REPO_ID),
             "GITHUB_REF":permission.REF,"GITHUB_REF_PROTECTED":"true","GITHUB_ACTOR_ID":str(permission.BOT_ID),
             "GITHUB_EVENT_NAME":"workflow_dispatch","GITHUB_RUN_ATTEMPT":"1","RUNNER_OS":"Linux",
             "RUNNER_ENVIRONMENT":"github-hosted","GITHUB_SHA":SOURCE,"GITHUB_WORKFLOW_SHA":SOURCE,
             "GITHUB_RUN_ID":str(CHILD),"GITHUB_WORKFLOW_REF":f"{permission.REPO}/{permission.WORKFLOW}@{permission.REF}",
             "RUNNER_TEMP":str(path)}
        raw,digest,subject=intake.held_review_inputs(self,env,NOW)
        return job.run_protected_job(self,lambda:NOW,env,raw,digest,subject,path/"initial-alpha-commissioning.json").read_bytes()


class ComposedOriginalTests(TestCase):
    def test_composed_exact_custom_main_bare_and_documented_suffix(self):
        for suffix in ("","@main"):
            with tempfile.TemporaryDirectory() as path:
                a=OriginalHistory(suffix)
                self.assertEqual(a.run(Path(path).resolve()),a.original)

    def test_composed_wrong_branch_role_scope_or_bypass_never_outputs(self):
        for mutation in ("suffix","bypass","branch","legacy"):
            with tempfile.TemporaryDirectory() as path:
                a=OriginalHistory("@owner" if mutation=="suffix" else "@main")
                if mutation=="bypass":
                    a.entries[intake.api_path(f"/environments/{permission.ENVIRONMENT}")]["can_admins_bypass"]=True
                elif mutation=="branch":
                    a.entries[intake.api_path(f"/environments/{permission.ENVIRONMENT}/deployment-branch-policies")]["branch_policies"][0]["name"]="other"
                elif mutation=="legacy":
                    a.entries[intake.api_path(f"/environments/{permission.ENVIRONMENT}")]["deployment_branch_policy"]={
                      "protected_branches":True,"custom_branch_policies":False}
                with self.assertRaises(ValueError):
                    a.run(Path(path).resolve())
                self.assertFalse((Path(path)/"initial-alpha-commissioning.json").exists())

class KickoffCarrierTests(TestCase):
    def drive(self,path,corrupt=False):
        import initial_alpha_commission_kickoff_pack as kickoff
        history=OriginalHistory("")
        prior=history.entries[intake.api_path(f"/actions/runs/{PARENT}")]
        prior.update(status="in_progress",conclusion=None)
        queued=history.entries[intake.api_path(f"/actions/runs/{CHILD}")]
        queued.update(status="waiting",conclusion=None)
        witness_bytes=history.bytes(intake.api_path(f"/actions/artifacts/{WITNESS}/zip"))
        witness_sha=sha(witness_bytes)
        env={"GITHUB_REPOSITORY":permission.REPO,"GITHUB_REPOSITORY_ID":str(permission.REPO_ID),
             "GITHUB_REF":permission.REF,"GITHUB_REF_PROTECTED":"true","GITHUB_ACTOR_ID":str(permission.OWNER_ID),
             "GITHUB_EVENT_NAME":"workflow_dispatch","GITHUB_RUN_ATTEMPT":"1","RUNNER_OS":"Linux",
             "RUNNER_ENVIRONMENT":"github-hosted","GITHUB_SHA":SOURCE,"GITHUB_WORKFLOW_SHA":SOURCE,
             "GITHUB_RUN_ID":str(PARENT),"GITHUB_WORKFLOW_REF":f"{permission.REPO}/{permission.WITNESS}@{permission.REF}",
             "RUNNER_TEMP":str(path)}
        data=canonical({"source":SOURCE,"commissioner":WFB,"owner_workflow":WFA,"enrollment":WFC,
                        "enrollment_blob":BLOB,"subject_sha256":sha(history.original)})
        directory,pin=kickoff.prepare_review_pack(read=history,env=env,clock=lambda:NOW,approved_static_policy=data,
            subject=history.original,static_sha="1"*64 if corrupt else sha(data),commissioner=WFB,owner_workflow=WFA,
            enrollment=WFC,expected_enrollment_blob=BLOB,original_child=CHILD,witness_artifact=WITNESS,
            witness_archive=witness_sha)
        payload=(directory/intake.POLICY).read_bytes()
        self.assertEqual((directory/intake.REVIEWED).read_bytes(),history.original)
        self.assertEqual({p.name for p in directory.iterdir()},{intake.POLICY,intake.REVIEWED})
        self.assertEqual(sha(payload),pin)
        self.assertEqual(payload,canonical(json.loads(payload)))
        self.assertEqual(json.loads(payload)["bot_child_run"],CHILD)
        return directory

    def test_actual_carrier_only_for_exact_witnessed_original(self):
        with tempfile.TemporaryDirectory() as temp:
            path=Path(temp).resolve()
            self.assertEqual(self.drive(path).name,f"presense-stock-commissioning-inputs-{CHILD}")
            with self.assertRaises(FileExistsError):
                self.drive(path)

    def test_carrier_does_not_create_any_stage_on_missing_independent_policy(self):
        with tempfile.TemporaryDirectory() as temp:
            path=Path(temp).resolve()
            with self.assertRaises(ValueError):
                self.drive(path,corrupt=True)
            self.assertEqual(list(path.iterdir()),[])

class DispatchResponseTests(TestCase):
    def test_github_returned_id_never_guesses_or_accepts_ambiguous_body(self):
        import initial_alpha_commission_kickoff as k
        exact={"workflow_run_id":32,"run_url":f"https://api.github.com/repos/{permission.REPO}/actions/runs/32",
              "html_url":f"https://github.com/{permission.REPO}/actions/runs/32"}
        data=b"HTTP/2.0 200 OK\r\nContent-Type: application/json\r\n\r\n"+canonical(exact)
        self.assertEqual(k.returned_id(data,17),32)
        for bad in (data.replace(b"200 OK",b"204"),data.replace(b"/runs/32",b"/runs/21"),canonical(exact)):
            with self.assertRaises(ValueError):
                k.returned_id(bad,17)
        with self.assertRaises(ValueError):
            k.returned_id(data,32)

    def test_dispatch_commits_to_exact_native_owner_seed_inputs(self):
        import initial_alpha_commission_kickoff as k
        env={"STOCK_ORIGINAL_SEED_ARTIFACT":"207",
             "STOCK_ORIGINAL_SEED_ARCHIVE_SHA256":"a"*64,
             "STOCK_ORIGINAL_SEED_POLICY_SHA256":"b"*64}
        event={"workflow":permission.WITNESS,"ref":permission.REF,
               "repository":{"id":permission.REPO_ID,"full_name":permission.REPO},
               "sender":{"id":permission.OWNER_ID,"type":"User"},
               "inputs":{"approved_seed_artifact":"207","approved_seed_archive_sha256":"a"*64,
                         "approved_seed_policy_sha256":"b"*64}}
        with patch.object(k,"read_owner_event",return_value=event):
            self.assertEqual(k.read_owner_seed_pin(env,None),(207,"a"*64,"b"*64))
            with self.assertRaises(ValueError):
                k.read_owner_seed_pin({**env,"STOCK_ORIGINAL_SEED_ARCHIVE_SHA256":"c"*64},None)
        with patch.object(k,"read_owner_event",return_value={**event,"workflow":"wrong.yml"}):
            with self.assertRaises(ValueError):
                k.read_owner_seed_pin(env,None)

    def test_same_original_github_claim_cannot_be_replayed_or_borrowed(self):
        import initial_alpha_commission_kickoff as k
        pin="4"*64
        seed=(207,"a"*64,pin)
        claim=k.marker(81,SOURCE,pin,seed,166,210,100_000_000_000)
        metadata={"created_at":"1970-01-01T00:02:48Z"}
        original={"run_started_at":"1970-01-01T00:02:35Z"}
        job={"name":"kickoff","run_id":81,"run_attempt":1,"head_sha":SOURCE,"labels":["ubuntu-24.04"],
             "status":"in_progress","conclusion":None,"steps":[
                {"name":k.CLAIM_STEP,"status":"completed","conclusion":"success",
                 "started_at":"1970-01-01T00:02:47Z","completed_at":"1970-01-01T00:02:49Z"}]}
        state=[]
        def create_once(root,name,raw):
            if name in state:
                raise FileExistsError(name)
            state.append(name)
        env={"STOCK_COMMISSION_FRESH_CLAIM_ID":"99","STOCK_COMMISSION_FRESH_CLAIM_SHA256":"sha256:"+"5"*64}
        read=Mock()
        read.json.return_value={"total_count":1,"jobs":[job]}
        with patch.object(k,"read_original_artifact",return_value=(metadata,canonical(claim))) as actual_transport, \
             patch.object(k,"create",side_effect=create_once), \
             patch.object(k,"exact_file",return_value=canonical(claim)):
            self.assertEqual(k.verify_fresh_claim(read,env,None,81,SOURCE,pin,seed,original),(166,210,100_000_000_000))
            args=actual_transport.call_args.args
            self.assertEqual((args[2],args[3],args[6],args[7]),
                             (81,SOURCE,k.CLAIM_NAME,k.CLAIM_LEAF))
            with self.assertRaises(FileExistsError):
                k.verify_fresh_claim(read,env,None,81,SOURCE,pin,seed,original)
            with self.assertRaises(ValueError):
                k.verify_fresh_claim(read,env,None,81,SOURCE,pin,(208,seed[1],pin),original)
            job["steps"][0]["conclusion"]="failure"
            with self.assertRaises(ValueError):
                k.verify_fresh_claim(read,env,None,81,SOURCE,pin,seed,original)

    def test_original_claim_serializes_run_timestamp_cutoff_as_integer(self):
        import initial_alpha_commission_kickoff as k
        pin="4"*64
        seed=(207,"a"*64,pin)
        with patch.object(k.time,"time",return_value=200.3), \
             patch.object(k.time,"monotonic_ns",return_value=5_000_000_000):
            run="1970-01-01T00:02:35Z"
            obj=k.reserve_marker(81,SOURCE,pin,seed,200,1200,run)
            parsed=json.loads(canonical(obj))
            self.assertIs(type(parsed["expires"]),int)
            self.assertEqual(parsed["expires"],1055)
            self.assertEqual(parsed["tick_end_ns"],859_700_000_000)
            sooner=k.reserve_marker(81,SOURCE,pin,seed,200,208,run)
            self.assertEqual(sooner["expires"],208)
            with self.assertRaises(ValueError):
                k.reserve_marker(81,SOURCE,pin,seed,200,199,run)

    def test_exact_enrollment_blob_is_read_at_c_not_branch_head(self):
        import initial_alpha_commission_kickoff as k
        read=Mock()
        read.json.return_value={"type":"file","path":stock.ENROLLMENT_PATH,"sha":BLOB}
        k.require_enrollment_at_source(read,SOURCE,BLOB)
        read.json.assert_called_once_with(f"repos/{permission.REPO}/contents/{stock.ENROLLMENT_PATH}?ref={SOURCE}")
        with self.assertRaises(ValueError):
            k.require_enrollment_at_source(read,SOURCE,"d"*40)

    def test_post_is_fixed_and_never_starts_after_original_cutoff(self):
        import initial_alpha_commission_kickoff as k
        body={"workflow_run_id":32,"run_url":f"https://api.github.com/repos/{permission.REPO}/actions/runs/32",
              "html_url":f"https://github.com/{permission.REPO}/actions/runs/32"}
        response=Mock(returncode=0,stdout=b"HTTP/2 200 OK\n\n"+canonical(body))
        with patch.object(k.time,"time",return_value=203.3) as wall, \
             patch.object(k.time,"monotonic_ns",return_value=5_000_000_000) as tick, \
             patch.object(k.subprocess,"run",return_value=response) as post:
            self.assertEqual(k.post_original({},81,WFB,200,204,5_200_000_000),32)
            self.assertIn(f"repos/{permission.REPO}/actions/workflows/{WFB}/dispatches",post.call_args.args[0])
            self.assertEqual(post.call_args.kwargs["input"],b'{"ref":"main"}')
            self.assertAlmostEqual(post.call_args.kwargs["timeout"],0.2)
            post.reset_mock()
            tick.return_value=5_200_000_000
            with self.assertRaises(ValueError):
                k.post_original({},81,WFB,200,204,5_200_000_000)
            tick.return_value=5_000_000_000
            for expired in (204,199):
                wall.return_value=expired
                with self.assertRaises(ValueError):
                    k.post_original({},81,WFB,200,204,5_200_000_000)
            post.assert_not_called()
