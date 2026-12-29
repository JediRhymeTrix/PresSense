"""Neutral native transport integration, not a Role4 approval or compiler fixture."""
from collections import deque
from datetime import datetime,timezone
import hashlib
import json
from io import BytesIO
import os
import runpy
from pathlib import Path
import sys
import tempfile
import time
from unittest import TestCase,main,skipUnless
from unittest.mock import Mock,patch
from zipfile import ZipFile

from hosted_owner_original import BOT,BOT_LOGIN,OWNER,REF,REPO,REPO_ID,canonical
import stock_hosted_role4_protocol as wire
from stock_role4_hosted_origin import CandidateMaterial,ENV,ENV_ID,FLOW,HostedCandidate,JOB,KICKOFF,MATERIAL,WITNESS,observe_hosted_candidate
from stock_role4_link_review import ReviewedLink
from stock_role4_public_data_origin import FLOW as MATERIAL_FLOW,JOB as MATERIAL_JOB,PACK_STEP
from managed_alpha_solo_observer import api_path


_FIXTURE_EXPIRY=int(time.time())+120


def fixture_review():
    digests={k:"7"*64 for k in ("verifier_archive_sha256","go_exe_sha256","go_toolchain_archive_sha256",
                             "go_toolchain_projection_sha256","dependencies_sha256","go_mod_sha256","go_sum_sha256")}
    return ReviewedLink(source="a"*40,tree="b"*40,commissioner_workflow=4,commissioner_blob="c"*40,
                       verifier_source="a"*40,go_version="go1.27.3 windows/amd64",plan_sha256="1"*64,
                       run=9999999999999991,job=88,expires=_FIXTURE_EXPIRY,**digests)


def boot_bytes(job=(101,102),cancel=(201,202)):
    review=fixture_review()
    return canonical(dict(schema=wire.BOOT,run=review.run,kickoff=93,record_sha256="2"*64,source=review.source,
                        tree=review.tree,review_sha256=review.plan_sha256,cutoff_ns=time.monotonic_ns()+15*10**9,
                        job=job[0],job_twin=job[1],cancel=cancel[0],cancel_twin=cancel[1]))


def measurement():
    r=fixture_review()
    return canonical(dict(schema=wire.RESULT,repo_id=REPO_ID,review_run=r.run,source=r.source,
                   verifier_source=r.verifier_source,review_sha256=r.plan_sha256,bytes=17,sha256="3"*64,admission=False))


class HostScope(TestCase):
    def test_child_window_rounds_down_and_never_outlives_the_original(self):
        from stock_hosted_role4_parent import child_window
        ns=10**9
        # Existing 900s outer ceiling stays, without a separate 180s
        # child deadline cutting short the already retained original.
        self.assertEqual(child_window(1000, 950*ns, 100*ns, 50*ns), (1000,950*ns))
        self.assertEqual(child_window(1100, 1200*ns, 100*ns, 50*ns), (1000,950*ns))
        self.assertEqual(child_window(115, 54*ns, 100*ns, 50*ns), (104,54*ns))
        self.assertEqual(child_window(103, 100*ns, 100*ns, 50*ns), (103,53*ns))
        expiry,cutoff=child_window(1000, 950*ns, 100*ns+1, 50*ns)
        self.assertEqual((expiry,cutoff),(1000,950*ns-1))
        for limits in ((100, 51*ns), (200, 50*ns), (200, 50*ns+1)):
            with self.assertRaises(ValueError):
                child_window(*limits,100*ns+1,50*ns)


    def test_wrong_job_never_reaches_github(self):
        reader=Mock()
        with self.assertRaisesRegex(ValueError,"not the original"):
            observe_hosted_candidate(reader,{},time.time)
        self.assertEqual(reader.mock_calls,[])

    def test_broker_rejects_early_output_and_data_bearing_command(self):
        r=fixture_review()
        for frames in ([measurement()],[b"confirm",b"https://not-a-command.invalid"]):
            queue=deque(frames)
            channel=Mock()
            channel.read_frame.side_effect=queue.popleft
            with self.assertRaises(ValueError):
                wire.serve_parent(channel,boot_bytes(),r,lambda:r,lambda:True)
            self.assertLessEqual(channel.write_frame.call_count,2)

    def test_broker_reobserves_once_per_confirmation_and_finishes_exact_metadata(self):
        r=fixture_review()
        channel=Mock()
        channel.read_frame.side_effect=deque([b"confirm"]*wire.MAX_CONFIRM+[measurement()]).popleft
        observe=Mock(return_value=r)
        self.assertEqual(wire.serve_parent(channel,boot_bytes(),r,observe,lambda:True),measurement())
        self.assertEqual(observe.call_count,wire.MAX_CONFIRM+1)

    def test_closed_review_never_accepts_admission_or_changed_official_review(self):
        raw=boot_bytes()
        p=wire.boot(raw)
        r=fixture_review()
        with self.assertRaises(ValueError):
            wire.result_packet(p,r,measurement().replace(b"false",b"true"))
        channel=Mock()
        channel.read_frame.return_value=b"confirm"
        with self.assertRaises(ValueError):
            wire.serve_parent(channel,raw,r,Mock(return_value=None),lambda:True)


    def test_hosted_job_admits_its_exact_review_before_any_windows_effect(self):
        review=fixture_review()
        run,kickoff,flow_id=99,93,94
        native_start,owner_flow,witness_art=95,96,97
        material_run,material_workflow,material_id=105,106,107
        material_workflow_path=MATERIAL_FLOW
        now=int(time.time())
        stamp=lambda when:datetime.fromtimestamp(when,timezone.utc).isoformat()
        raw=canonical(dict(schema=WITNESS,repository_id=REPO_ID,attempt=1,source=review.source,tree=review.tree,
                owner_kickoff=native_start,child_run=run,review_kickoff=kickoff,review_run=review.run,
                plan_sha256=review.plan_sha256,host_assets_sha256="4"*64,kickoff_workflow=owner_flow,kickoff_blob="b"*40,
                candidate_workflow=flow_id,candidate_blob="a"*40,issued=now-110,expires=now+90,
                material_run=material_run,material_artifact=material_id,material_source=review.source,
                material_outer_sha256="d"*64,material_workflow=material_workflow,
                material_workflow_path=material_workflow_path,material_workflow_blob="c"*40))
        archive=BytesIO()
        with ZipFile(archive,"w") as pack:
            pack.writestr(WITNESS+".json",raw)
        body=archive.getvalue()
        witness_digest=hashlib.sha256(body).hexdigest()
        env=dict(GITHUB_REPOSITORY=REPO,GITHUB_REPOSITORY_ID=str(REPO_ID),GITHUB_ACTOR_ID=str(BOT),
            GITHUB_REF=REF,GITHUB_REF_PROTECTED="true",GITHUB_EVENT_NAME="workflow_dispatch",GITHUB_RUN_ATTEMPT="1",
            GITHUB_JOB=JOB,RUNNER_ENVIRONMENT="github-hosted",RUNNER_OS="Windows",RUNNER_ARCH="X64",
            GITHUB_WORKFLOW_REF=f"{REPO}/{FLOW}@{REF}",GITHUB_SHA=review.source,GITHUB_WORKFLOW_SHA=review.source,
            PS_STOCK_ROLE4_REVIEW_SOURCE=review.source,GITHUB_RUN_ID=str(run),ROLE4_NATIVE_KICKOFF=str(native_start))
        actor=dict(id=BOT,type="Bot",login=BOT_LOGIN)
        listed_job=dict(name=JOB,id=101,runner_id=21,run_id=run,run_attempt=1,head_sha=review.source,
                labels=["windows-2022"],runner_group_name="GitHub Actions",runner_name="GitHub Actions 21",
                status="in_progress",conclusion=None,started_at=stamp(now-10))
        expected=dict(name=ENV,id=ENV_ID)
        approval=dict(environments=[expected],state="approved",user=dict(id=OWNER,type="User"),
                comment=f"presense-role4-native-candidate-v1 kickoff={kickoff} review={review.run} "
                        f"plan={review.plan_sha256} assets="+"4"*64+
                        f" original={native_start} witness={witness_art} outer={witness_digest}")
        def artifact(ident,name,outer,size,origin):
            return dict(id=ident,name=name,expired=False,digest="sha256:"+outer,size_in_bytes=size,
                   created_at=stamp(now-80),workflow_run=dict(id=origin,head_branch="main",head_sha=review.source,
                   repository_id=REPO_ID,head_repository_id=REPO_ID))
        def official_run(ident,workflow,path,role):
            return dict(id=ident,workflow_id=workflow,run_attempt=1,event="workflow_dispatch",
                 head_branch="main",head_sha=review.source,repository=dict(id=REPO_ID),head_repository=dict(id=REPO_ID),
                 actor=role,triggering_actor=role,path=path+"@main",status="completed",conclusion="success",
                 run_started_at=stamp(now-110))
        material_artifact=artifact(material_id,MATERIAL,"d"*64,10240,material_run)
        facts={
            "/branches/main":dict(name="main",protected=True,commit=dict(sha=review.source)),
            "/actions/workflows/"+FLOW.rsplit("/",1)[-1]:dict(id=flow_id),
            f"/actions/workflows/{flow_id}":dict(id=flow_id,path=FLOW,state="active"),
            f"/contents/{FLOW}?ref={review.source}":dict(path=FLOW,type="file",sha="a"*40),
            f"/actions/runs/{run}/attempts/1":dict(id=run,workflow_id=flow_id,run_attempt=1,event="workflow_dispatch",
                 head_branch="main",head_sha=review.source,repository=dict(id=REPO_ID),head_repository=dict(id=REPO_ID),
                 actor=actor,triggering_actor=actor,path=FLOW+"@main",status="in_progress",conclusion=None),
            f"/actions/runs/{run}/attempts/1/jobs?per_page=100":dict(jobs=[listed_job],total_count=1),
            f"/environments/{ENV}":dict(**expected,can_admins_bypass=False,
                 deployment_branch_policy=dict(protected_branches=False,custom_branch_policies=True),
                 protection_rules=[dict(type="required_reviewers",prevent_self_review=True,
                                   reviewers=[dict(type="User",reviewer=dict(id=OWNER))])]),
            f"/environments/{ENV}/deployment-branch-policies":dict(total_count=1,branch_policies=[dict(name="main",type="branch")]),
            f"/actions/workflows/{owner_flow}":dict(id=owner_flow,path=KICKOFF,state="active"),
            f"/contents/{KICKOFF}?ref={review.source}":dict(path=KICKOFF,type="file",sha="b"*40),
            f"/actions/artifacts/{witness_art}":artifact(witness_art,f"{WITNESS}-{run}",witness_digest,len(body),native_start),
            f"/actions/runs/{native_start}/attempts/1":official_run(native_start,owner_flow,KICKOFF,dict(id=OWNER,type="User")),
            f"/actions/runs/{native_start}/attempts/1/jobs?per_page=100":dict(total_count=1,jobs=[dict(
                 name="kickoff",id=102,runner_id=22,run_id=native_start,run_attempt=1,head_sha=review.source,
                 labels=["ubuntu-24.04"],runner_group_name="GitHub Actions",runner_name="GitHub Actions 22",
                 status="completed",conclusion="success",started_at=stamp(now-105),completed_at=stamp(now-60))]),
            f"/actions/workflows/{material_workflow}":dict(id=material_workflow,path=material_workflow_path,state="active"),
            f"/contents/{material_workflow_path}?ref={review.source}":dict(
                 path=material_workflow_path,type="file",sha="c"*40),
            f"/actions/runs/{material_run}/attempts/1":official_run(
                 material_run,material_workflow,material_workflow_path,dict(id=OWNER,type="User")),
            f"/actions/runs/{material_run}/attempts/1/jobs?per_page=100":dict(total_count=1,jobs=[dict(
                 name=MATERIAL_JOB,id=104,runner_id=24,run_id=material_run,run_attempt=1,head_sha=review.source,
                 labels=["windows-2022"],runner_group_name="GitHub Actions",runner_name="GitHub Actions 24",
                 status="completed",conclusion="success",started_at=stamp(now-100),completed_at=stamp(now-60),
                 steps=[dict(name=PACK_STEP,status="completed",conclusion="success",started_at=stamp(now-90),
                             completed_at=stamp(now-70))])]),
            f"/actions/artifacts/{material_id}":material_artifact,
            f"/actions/runs/{run}/approvals":[approval],
        }
        reader=Mock()
        reader.json.side_effect={api_path(k):v for k,v in facts.items()}.__getitem__
        reader.bytes.side_effect={api_path(f"/actions/artifacts/{witness_art}/zip"):body}.__getitem__
        with patch("stock_role4_hosted_origin.observe_link",return_value=review) as approved:
            self.assertEqual(observe_hosted_candidate(reader,env,time.time),(run,kickoff,review,"4"*64))
            approved.assert_called_once_with(reader,run=review.run,kickoff=kickoff,source=review.source,clock=time.time)
            listed_job["runner_group_name"]="Self-hosted"
            with self.assertRaisesRegex(ValueError,"exact hosted Windows runner"):
                observe_hosted_candidate(reader,env,time.time)
            self.assertEqual(approved.call_count,1)
            listed_job["runner_group_name"]="GitHub Actions"
            material_artifact["digest"]="sha256:"+"e"*64
            with self.assertRaisesRegex(ValueError,"immutable compiler-input archive"):
                observe_hosted_candidate(reader,env,time.time)
            material_artifact["digest"]="sha256:"+"d"*64
            reader.bytes.side_effect=None
            reader.bytes.return_value=body[:-1]+b"x"
            with self.assertRaises(ValueError):
                observe_hosted_candidate(reader,env,time.time)


    def test_local_git_reads_approved_objects_without_the_github_token(self):
        from stock_role4_host_material import _checkout_raw,_git_blob
        review=fixture_review()
        repo=Path(__file__).resolve().parents[2]
        path="tools/update-verifier/stock_hosted_role4_worker.py"
        raw=b"reviewed source object"
        oid=_git_blob(raw)
        tree=dict(sha=review.tree,truncated=False,tree=[
            dict(path=path,mode="100644",type="blob",sha=oid,size=len(raw))])
        rev=(review.source+" "+review.tree).encode()
        with patch.dict(os.environ,{"GH_TOKEN":"not-for-git","ACTIONS_RUNTIME_TOKEN":"not-for-git",
                                     "HTTP_PROXY":"not-for-git","GIT_DIR":"not-for-git"}), \
                patch("stock_role4_host_material.subprocess.run",side_effect=[
                                   Mock(stdout=rev),Mock(stdout=raw)]) as git:
            self.assertEqual(_checkout_raw(repo,tree,review)(path,len(raw)),raw)
            self.assertEqual(git.call_count,2)
            for invoke in git.call_args_list:
                env={k.upper():v for k,v in invoke.kwargs["env"].items()}
                self.assertTrue(set(env).isdisjoint({"GH_TOKEN","ACTIONS_RUNTIME_TOKEN","HTTP_PROXY","GIT_DIR"}))
                self.assertEqual(env["GIT_NO_LAZY_FETCH"],"1")


    def test_worker_inventory_exact_raw_closure_has_no_ambient_packages(self):
        from stock_role4_worker_inventory import WORKER,WORKER_FILES,reviewed_inventory
        root=Path(__file__).resolve().parents[2]
        raw={p:(root/p).read_bytes() for p in WORKER_FILES}
        def load(path,cap):
            self.assertLessEqual(len(raw[path]),cap)
            return raw[path]
        basis=reviewed_inventory(load)
        self.assertEqual(set(json.loads(basis)["files"]),WORKER_FILES)
        previous=raw[WORKER]
        raw[WORKER]=b"import random_protected_provider"+bytes([10])+previous
        with self.assertRaisesRegex(ValueError,"ambient Python package"):
            reviewed_inventory(load)


    def test_single_canonical_handback_has_no_native_binary_or_admission(self):
        recipe=Path(__file__).resolve().parents[2]/".github/scripts/run-hosted-role4-candidate.py"
        a=runpy.run_path(str(recipe))
        scope=HostedCandidate(99,94,101,93,fixture_review(),"4"*64,95,_FIXTURE_EXPIRY,
                      CandidateMaterial(107,105,"a"*40,"d"*64,106,MATERIAL_FLOW,"c"*40))
        raw=a["result_record"](scope,measurement())
        packet=json.loads(raw)
        self.assertEqual(raw,canonical(packet))
        self.assertEqual(packet["candidate"],wire._decode(measurement()))
        self.assertIs(packet["candidate"]["admission"],False)
        self.assertEqual((packet["native_kickoff"],packet["run"],packet["workflow"],packet["job"]),(95,99,94,101))
        with self.assertRaises(ValueError):
            a["result_record"](scope,measurement().replace(b"false",b"true"))
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory).resolve(strict=True)
            a["retain_exact_metadata"](root,scope,measurement())
            self.assertEqual(list(root.iterdir()),[root/a["MEASUREMENT_LEAF"]])
            self.assertEqual((root/a["MEASUREMENT_LEAF"]).read_bytes(),raw)
            with self.assertRaises(FileExistsError):
                a["retain_exact_metadata"](root,scope,measurement())


@skipUnless(os.name=="nt","neutral actual Windows Job and local pipe endpoints")
class NeutralCandidateTransport(TestCase):
    def test_actual_child_has_no_inherited_secret_and_only_returns_candidate_shape(self):
        from stock_candidate_pipe_transport import open_candidate_pipe_pair
        from stock_role4_win_child import own_role4_cancel,start_role_worker

        root=Path(__file__).resolve().parents[2]
        executable=Path(sys.executable).resolve(strict=True)
        paths=[str(root/"tools/update-verifier"),str(root/"tools/managed-update")]
        review=fixture_review()
        neutral=(
            "import ctypes as c,os,sys,time;from ctypes import wintypes as w;from pathlib import Path\n"
            f"sys.path[:0]={paths!r}\n"
            "from stock_candidate_pipe_transport import accept_candidate_pipes,supervisor_identity\n"
            "from stock_hosted_role4_protocol import boot,read_from_parent,MAX_CONFIRM\n"
            "from stock_native_role4_candidate import same_kernel_object\n"
            "from stock_candidate_win_child import _run_private_descendant\n"
            "from stock_same_run_native_provider import exact_original_job_handles\n"
            "assert sys.flags.isolated and sys.flags.no_site and set(os.environ)<={'SYSTEMROOT','WINDIR'}\n"
            "std=c.WinDLL('kernel32').GetStdHandle;std.argtypes=(w.DWORD,);std.restype=w.HANDLE\n"
            "i,o,s=(std(w.DWORD(x).value) for x in (-10,-11,-12))\n"
            "with accept_candidate_pipes(i,o,s,cutoff=time.monotonic_ns()+8000000000,cancel=None,"
            "expected_supervisor=supervisor_identity(s),stdio_aliases=True) as pipe:\n"
            " p=boot(pipe.read_frame())\n"
            " assert exact_original_job_handles(p['job'],p['cancel'])\n"
            " assert same_kernel_object(p['job'],p['job_twin']) and same_kernel_object(p['cancel'],p['cancel_twin'])\n"
            " pipe.bind_original(p['cutoff_ns'],p['cancel'])\n"
            " assert read_from_parent(pipe,p).plan_sha256==p['review_sha256']\n"
            " system=Path(os.environ['SYSTEMROOT'])/'System32'/'cmd.exe'\n"
            " data=_run_private_descendant([system,'/d','/c','echo Role4NeutralNested'],cwd=Path.cwd(),"
            "env=dict(os.environ),scratch=Path.cwd(),deadline_ns=p['cutoff_ns'],outer_job=p['job'],cancel=p['cancel'],"
            "supervisor=pipe.supervisor_handle)\n"
            " assert data.strip()==b'Role4NeutralNested'\n"
            " for _ in range(MAX_CONFIRM-1): assert read_from_parent(pipe,p).plan_sha256==p['review_sha256']\n"
            f" pipe.write_frame({measurement()!r})\n"
        )
        with tempfile.TemporaryDirectory() as directory, patch.dict(os.environ,{"GH_TOKEN":"fixture-must-not-cross"}):
            scratch=Path(directory)
            child=scratch/"neutral.py"
            child.write_text(neutral,encoding="utf-8")
            from stock_hosted_role4_parent import child_window
            wall,mono=time.time_ns(),time.monotonic_ns()
            _,deadline=child_window(wall//10**9+900,mono+900*10**9,wall,mono)
            with own_role4_cancel() as (master,query), open_candidate_pipe_pair(cutoff=deadline,cancel=query) as pair:
                stdin,stdout,supervisor,_=pair.child_handles
                with start_role_worker(executable,child,cwd=scratch,stdin_read=stdin,stdout_write=stdout,
                        supervisor=supervisor,deadline_ns=deadline,cancel=master) as worker:
                    pair.retire_child_aliases()
                    raw=boot_bytes(worker.job_aliases,worker.cancel_aliases)
                    original=wire.boot(raw)
                    # Fixture must not mint a new deadline beyond the native launch.
                    original["cutoff_ns"]=deadline
                    self.assertEqual(wire.serve_parent(pair.frames,canonical(original),review,lambda:review,lambda:True),
                                     measurement())
                    self.assertEqual(worker.finish(),0)
                    self.assertFalse((scratch/"role4.exe").exists())


    def test_cancelled_original_cannot_start_worker_under_a_fresh_deadline(self):
        import ctypes as c
        from ctypes import wintypes as w
        from stock_candidate_pipe_transport import open_candidate_pipe_pair
        from stock_hosted_role4_parent import child_window
        from stock_role4_win_child import own_role4_cancel,start_role_worker

        set_event=c.WinDLL("kernel32",use_last_error=True).SetEvent
        set_event.argtypes=(w.HANDLE,)
        set_event.restype=w.BOOL
        wall,mono=time.time_ns(),time.monotonic_ns()
        _,deadline=child_window(wall//10**9+900,mono+900*10**9,wall,mono)
        with tempfile.TemporaryDirectory() as directory:
            scratch=Path(directory)
            script=scratch/"never-runs.py"
            script.write_text("raise RuntimeError('stale child was started')",encoding="ascii")
            with own_role4_cancel() as (master,query), open_candidate_pipe_pair(cutoff=deadline,cancel=query) as pair:
                stdin,stdout,supervisor,_=pair.child_handles
                self.assertTrue(set_event(master))
                with self.assertRaisesRegex(RuntimeError,"cancellation or supervisor"):
                    with start_role_worker(Path(sys.executable).resolve(strict=True),script,cwd=scratch,
                            stdin_read=stdin,stdout_write=stdout,supervisor=supervisor,deadline_ns=deadline,cancel=master):
                        self.fail("canceled original started a child")


    def test_shipped_worker_refuses_no_original_without_a_review_request(self):
        from stock_candidate_pipe_transport import open_candidate_pipe_pair
        from stock_native_role4_candidate import BASE
        from stock_role4_win_child import own_role4_cancel,start_role_worker
        executable=Path(sys.executable).resolve(strict=True)
        script=Path(__file__).with_name("stock_hosted_role4_worker.py").resolve(strict=True)
        self.assertFalse((BASE/str(fixture_review().run)).exists())
        with tempfile.TemporaryDirectory() as directory:
            deadline=time.monotonic_ns()+12*10**9
            with own_role4_cancel() as (master,query), open_candidate_pipe_pair(cutoff=deadline,cancel=query) as pair:
                stdin,stdout,supervisor,_=pair.child_handles
                with start_role_worker(executable,script,cwd=Path(directory),stdin_read=stdin,stdout_write=stdout,
                        supervisor=supervisor,deadline_ns=deadline,cancel=master) as worker:
                    pair.retire_child_aliases()
                    original=wire.boot(boot_bytes(worker.job_aliases,worker.cancel_aliases))
                    original["cutoff_ns"]=deadline
                    pair.frames.write_frame(canonical(original))
                    with self.assertRaises((OSError,ValueError)):
                        pair.frames.read_frame()
                    self.assertEqual(worker.finish(),1)
                    self.assertEqual(list(Path(directory).iterdir()),[])


if __name__=="__main__":
    main()
