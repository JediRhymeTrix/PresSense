"""Focused verifier tests: structure/deny only, never protected GitHub evidence."""
import copy
from datetime import datetime, timezone, timedelta
import hashlib
import io
import importlib.util
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
from zipfile import ZipFile

file=Path(__file__).resolve().parents[1]/".github"/"scripts"/"observe-hosted-windows-build-only.py"
spec=importlib.util.spec_from_file_location("hosted_windows_observer",file)
m=importlib.util.module_from_spec(spec)
sys.modules[spec.name]=m
spec.loader.exec_module(m)
now=datetime(2026,12,29,2,0,tzinfo=timezone.utc)
S=m.ApprovedHostedBuild(20,21,"1"*40,"2"*40,55,56,57,"3"*64,"4"*40,"5"*40,
                        "6"*40,"7"*40,80,81,"a"*40,"b"*64,"8"*64,"9"*64,now,now+timedelta(minutes=10))
def job(name,**kwargs):
    answer={"name":name,"id":60 if name=="build-hosted-windows" else 61,"run_id":55,"run_attempt":1,
            "head_sha":"4"*40,"runner_id":99,"runner_group_name":"GitHub Actions","status":"in_progress","conclusion":None,
            "labels":["windows-2022"] if name=="build-hosted-windows" else ["ubuntu-24.04"]}
    answer.update(kwargs); return answer
def meta(*items):
    return {"jobs":list(items),"total_count":len(items)}

class HostedOriginalChecks(unittest.TestCase):
    def test_active_accepts_only_exact_running_hosted_job_without_unallocated_attester(self):
        b=job("build-hosted-windows")
        self.assertEqual(m.jobs(meta(b),S,finished_build=False),(60,None))
        for wrong in (job("unknown-job"),job("build-hosted-windows",runner_group_name="Default"),
                      job("build-hosted-windows",labels=["self-hosted","windows","x64"]),
                      job("build-hosted-windows",run_attempt=2),job("build-hosted-windows",head_sha="a"*40)):
            with self.assertRaises(ValueError):m.jobs(meta(wrong),S,finished_build=False)
        with self.assertRaises(ValueError):m.jobs(meta(b,job("attest-hosted-windows")),S,finished_build=False)
    def test_attest_demands_exact_completed_compile_step_and_distinct_hosted_attester(self):
        b=job("build-hosted-windows",status="completed",conclusion="success",
            steps=[{"name":"Build only from independently held original inputs","status":"completed","conclusion":"success"}])
        a=job("attest-hosted-windows")
        self.assertEqual(m.jobs(meta(b,a),S,finished_build=True),(60,61))
        for wrong in ({**b,"steps":[]},{**b,"steps":[{"name":"Unrelated","status":"completed","conclusion":"success"}]}):
            with self.assertRaises(ValueError):m.jobs(meta(wrong,a),S,finished_build=True)
        self.assertTrue(m.PREDICATE.endswith("/attestations/windows-hosted-build-only/v1"))
    def test_clock_expiry_and_cross_run_are_distinct(self):
        S.check(now)
        with self.assertRaises(ValueError):S.check(S.expires_utc)
        with self.assertRaises(ValueError):m.ApprovedHostedBuild(**{**S.__dict__,"owner_kickoff":55}).check(now)
    def test_inner_manifest_and_four_real_members_cannot_substitute_bytes_or_product(self):
        raw={k:k.encode("ascii")+b"-fixture-file" for k in m.OUTPUTS}
        manifest={"schema":"presense-windows-hosted-build-only-v1","run":55,"attempt":1,"workflow_source":"4"*40,
                  "product_commit":"6"*40,"product_tree":"7"*40,"input_policy_sha256":"9"*64,"toolchain_sha256":"8"*64,
                  "outputs":{k:[len(v),hashlib.sha256(v).hexdigest()] for k,v in raw.items()}}
        def fixture(files,p):
            fs=io.BytesIO()
            with ZipFile(fs,"w") as a:
                a.writestr(m.MANIFEST,m.canonical(p))
                for k,v in files.items():a.writestr(k,v)
            fs.seek(0);return fs
        self.assertEqual(m.output_manifest(fixture(raw,manifest),S),manifest)
        leaf=sorted(raw)[0]
        with self.assertRaises(ValueError):m.output_manifest(fixture({**raw,leaf:b"x"*len(raw[leaf])},manifest),S)
        with self.assertRaises(ValueError):m.output_manifest(fixture(raw,{**manifest,"product_commit":"7"*40}),S)
        with self.assertRaises(ValueError):m.output_manifest(fixture(raw,{**manifest,"toolchain_sha256":"7"*64}),S)
        with self.assertRaises(ValueError):
            m.output_manifest(fixture(raw,{k:v for k,v in manifest.items() if k!="toolchain_sha256"}),S)
    def test_protected_intake_exports_only_the_exact_original_input(self):
        env={"PS_HOSTED_BUILD_ONLY_PLAN_SHA256":"9"*64,"PS_HOSTED_TOOLCHAIN_SHA256":"8"*64,
             "PS_HOSTED_ORIGINAL_CUTOFF":str(int(S.expires_utc.timestamp())),
             "PS_HOSTED_PRODUCT_COMMIT":"6"*40,"PS_HOSTED_PRODUCT_TREE":"7"*40,"PS_HOSTED_INPUT_ARTIFACT_ID":"80",
             "PS_HOSTED_INPUT_ORIGINAL_RUN_ID":"81","PS_HOSTED_INPUT_ORIGINAL_COMMIT":"a"*40,
             "PS_HOSTED_INPUT_ARCHIVE_SHA256":"b"*64}
        self.assertEqual(m.approved_input_environment(S),env)

    def test_small_api_attachment_budget_is_enforced_on_actual_pipe(self):
        create=subprocess.Popen
        def wire(total):
            def launch(_argv,**opts):
                return create([sys.executable,"-B","-c",
                               f"import sys; sys.stdout.buffer.write(bytes({total}))"],**opts)
            return launch
        with patch.object(m.subprocess,"Popen",side_effect=wire(m.MAX_WITNESS)):
            self.assertEqual(len(m.bounded_gh("/unused",True)),m.MAX_WITNESS)
        with patch.object(m.subprocess,"Popen",side_effect=wire(m.MAX_WITNESS+1)):
            with self.assertRaises(ValueError):
                m.bounded_gh("/unused",True)

    def test_github_step_projection_requires_fresh_generated_command_file(self):
        with tempfile.TemporaryDirectory() as root:
            base=Path(root).resolve()
            commands=base/"_runner_file_commands"
            commands.mkdir()
            path=commands/"set_env_00000000-0000-0000-0000-000000000000"
            path.touch()
            settings={"RUNNER_TEMP":str(base),"GITHUB_ENV":str(path)}
            m.stage_approved_input_environment(S,settings)
            self.assertEqual(path.read_bytes(), "".join(f"{key}={value}\n"
                for key,value in m.approved_input_environment(S).items()).encode("ascii"))
            with self.assertRaises(ValueError):
                m.stage_approved_input_environment(S,settings)
            with self.assertRaises(ValueError):
                m.stage_approved_input_environment(S,{**settings,"GITHUB_ENV":str(base/"arbitrary.txt")})

    def test_actual_native_approval_pins_one_immutable_plan(self):
        value={**S.__dict__,"schema":"presense-hosted-windows-original-run-plan-v1"}
        for k in ("issued_utc","expires_utc"):
            value[k]=value[k].strftime("%Y-%m-%dT%H:%M:%SZ")
        body=m.canonical(value)
        out=io.BytesIO()
        with ZipFile(out,"w") as bundle:
            bundle.writestr(m.PLAN_LEAF,body)
        blob=out.getvalue()
        comment=f"{m.PLAN_REVIEW} artifact=73 outer={m.sha(blob)} plan={m.sha(body)}"
        review={"state":"approved","comment":comment,
                "environments":[{"id":m.ENV_ID,"name":m.ENV}],"user":{"id":m.OWNER,"type":"User"}}
        artifact={"id":73,"name":"presense-hosted-build-original-plan-55","expired":False,
                  "digest":"sha256:"+m.sha(blob),"size_in_bytes":len(blob),
                  "workflow_run":{"id":56,"head_sha":"4"*40,"head_branch":"main","head_repository_id":m.REPO_ID}}
        def fetch(rows,metadata,data=blob,after=None):
            reads=0
            def read(key,binary=False):
                nonlocal reads
                if key=="/actions/runs/55/approvals":
                    reads+=1
                    return rows if reads==1 or after is None else after
                if key=="/actions/artifacts/73":
                    return metadata
                self.assertEqual(key,"/actions/artifacts/73/zip")
                self.assertTrue(binary)
                return data
            return read
        got=m.acquire_exact_original_plan(55,56,"4"*40,fetch([review],artifact),lambda:now)
        self.assertEqual(got,(S,comment))
        cases=[([review,review],artifact,blob,None),
               ([{**review,"user":{"id":m.OWNER,"type":"Bot"}}],artifact,blob,None),
               ([{**review,"comment":comment+"\n"}],artifact,blob,None),
               ([{**review,"environments":[{"id":1,"name":m.ENV}]}],artifact,blob,None),
               ([review],{**artifact,"workflow_run":{**artifact["workflow_run"],"head_repository_id":42}},blob,None),
               ([review],artifact,blob+b"extra",None),
               ([review],artifact,blob,[{**review,"comment":comment+"changed"}])]
        for rows,metadata,data,after in cases:
            with self.subTest(rows=rows,metadata=metadata):
                with self.assertRaises(ValueError):
                    m.acquire_exact_original_plan(55,56,"4"*40,fetch(rows,metadata,data,after),lambda:now)
        with self.assertRaises(ValueError):
            m.acquire_exact_original_plan(55,56,"4"*40,fetch([review],artifact),lambda:S.expires_utc)


    def test_main_cli_rejects_no_inputs_and_missing_independent_plan(self):
        for args in ([],["active"],["attest","123","1"*64,"C:/unlikely-nonexistent/destination"]):
            result=subprocess.run([sys.executable,"-B",str(file),*args],capture_output=True,timeout=10)
            self.assertNotEqual(result.returncode,0)

if __name__=="__main__":
    unittest.main()