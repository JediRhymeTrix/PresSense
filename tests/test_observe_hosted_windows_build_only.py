"""Focused verifier tests: structure/deny only, never protected GitHub evidence."""
import copy
from datetime import datetime, timezone, timedelta
import hashlib
import io
import importlib.util
from pathlib import Path
import subprocess
import sys
import unittest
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
                  "product_commit":"6"*40,"product_tree":"7"*40,"input_policy_sha256":"9"*64,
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
    def test_protected_intake_cannot_swap_original_input_artifact(self):
        env={"PS_HOSTED_BUILD_ONLY_PLAN_SHA256":"9"*64,"PS_HOSTED_INPUT_ARTIFACT_ID":"80",
             "PS_HOSTED_INPUT_ORIGINAL_RUN_ID":"81","PS_HOSTED_INPUT_ORIGINAL_COMMIT":"a"*40,
             "PS_HOSTED_INPUT_ARCHIVE_SHA256":"b"*64}
        m.validate_approved_input_env(S,env)
        for key in env:
            with self.assertRaises(ValueError):m.validate_approved_input_env(S,{**env,key:"bogus"})
    def test_main_cli_rejects_no_inputs_and_missing_independent_plan(self):
        for args in ([],["C:/unlikely-nonexistent/approved.json","1"*64,"active"]):
            result=subprocess.run([sys.executable,"-B",str(file),*args],capture_output=True,timeout=10)
            self.assertNotEqual(result.returncode,0)

if __name__=="__main__":
    unittest.main()