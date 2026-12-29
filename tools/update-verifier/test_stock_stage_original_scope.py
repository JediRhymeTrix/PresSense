import hashlib
import io
import json
from unittest.mock import Mock, patch
import unittest
from zipfile import ZipFile

import stock_stage_original_scope as scope
from stock_stage_original_scope import checked_scope


def canonical(value):
    return json.dumps(value,sort_keys=True,separators=(",",":")).encode("ascii")


def digest(raw):
    return hashlib.sha256(raw).hexdigest()


class OriginalScopeTests(unittest.TestCase):
    def test_absent_original_rejects_before_reads(self):
        for bad in (b"{}",b'{"source":"previous","source":"different"}',
                    b'{"schema":"presense-original-stock-stage-custody-v1"}'):
            with self.subTest(bad=bad),self.assertRaises(ValueError):
                checked_scope(None,{},bad,100,None)

    def fixture(self):
        source="a"*40
        tree="b"*40
        native_plan="4"*64
        compiler_bytes=b"fixture exact independently reviewed four-image core manifest\n"
        buf=io.BytesIO()
        with ZipFile(buf,"w") as archive:
            archive.writestr("core-manifest.json",compiler_bytes)
        compile_zip=buf.getvalue()
        axis=dict(source=source,tree=tree,run=201)
        freeze=canonical(dict(axis,schema="presense-original-stock-freeze-v1",core_sha256=digest(compiler_bytes),
                              companions_sha256="2"*64,custody_sha256="3"*64))
        review=canonical(dict(axis,schema="presense-independent-stock-freeze-review-v1",
                              native_custody_sha256="3"*64,freeze_plan_sha256=digest(freeze)))
        late=canonical(dict(axis,schema="presense-stock-original-late-freeze-v1",
                            native_plan_sha256=native_plan,native_custody_sha256="3"*64,
                            freeze_plan_sha256=digest(freeze),independent_review_sha256=digest(review),
                            issued=135,expires=168))
        p=dict(schema="presense-original-stock-stage-custody-v2",operation="stock-first-publish",
               issued=175,expires=225,release_run=301,
               source=source,tree=tree,tag="v0.1.999-alpha.1",build_run=201,build_workflow=202,build_job=203,build_runner=204,
               compile_id=205,compile_sha256=digest(compile_zip),
               portable_id=206,portable_sha256="6"*64,core_manifest=digest(compiler_bytes),companion_manifest="2"*64,
               launcher_custody="3"*64,portable_manifest="7"*64,native_observation=native_plan,
               native_freeze_plan=digest(freeze),native_late_receipt=digest(late),native_independent_review=digest(review),
               native_completed_at=153,immutable_release_approved=True,public_artifact_audience_approved=True)
        env={"GITHUB_SHA":source,"GITHUB_WORKFLOW_SHA":source,"RELEASE_TAG":p["tag"],"GITHUB_RUN_ID":"301",
             "GITHUB_JOB":"managed-alpha-provenance","GITHUB_ACTOR_ID":str(scope.OWNER_ID),
             "GITHUB_REPOSITORY":scope.REPO,"GITHUB_REPOSITORY_ID":str(scope.REPO_ID),
             "GITHUB_WORKFLOW_REF":f"{scope.REPO}/{scope.RELEASE}@refs/heads/main","GITHUB_REF":"refs/heads/main",
             "GITHUB_REF_PROTECTED":"true","GITHUB_EVENT_NAME":"workflow_dispatch","GITHUB_RUN_ATTEMPT":"1",
             "RUNNER_OS":"Linux","RUNNER_ENVIRONMENT":"github-hosted","STOCK_FIRST_EXPLICIT_OPT_IN":"true","ORDINARY_PUBLISH":"false"}
        job={"name":"frozen-windows","id":203,"head_sha":source,"run_id":201,"run_attempt":1,
             "status":"completed","conclusion":"success","runner_id":204,"runner_group_name":"GitHub Actions",
             "runner_name":"GitHub Actions 1","labels":["windows-2022"],"completed_at":"1970-01-01T00:02:10Z",
             "steps":[{"name":scope.COMPILE_UPLOAD,"status":"completed","conclusion":"success",
                       "started_at":"1970-01-01T00:02:00Z","completed_at":"1970-01-01T00:02:09Z"}]}
        artifact_metadata={"head_sha":source,"head_branch":"main","head_repository_id":scope.REPO_ID,"id":201}
        read=Mock()
        resources={scope.api_path("/branches/main"):{"name":"main","protected":True,"commit":{"sha":source}},
                   scope.api_path("/git/commits/"+source):{"sha":source,"tree":{"sha":tree}},
                   scope.api_path("/actions/runs/201/attempts/1/jobs?per_page=100"):{"jobs":[job],"total_count":1},
                   scope.api_path("/actions/runs/201/approvals"):[{"state":"approved","user":{"id":scope.OWNER_ID,"type":"User"},
                      "environments":[{"id":scope.ENV_ID,"name":scope.ENV}]}]}
        for ident,name,sha in ((205,"stock-first-compile-proof-201",p["compile_sha256"]),(206,"stock-first-portables-201",p["portable_sha256"])):
            resources[scope.api_path(f"/actions/artifacts/{ident}")]=dict(id=ident,name=name,expired=False,
                 size_in_bytes=len(compile_zip) if ident==205 else 1200,digest="sha256:"+sha,
                 created_at="1970-01-01T00:02:03Z",workflow_run=dict(artifact_metadata))
        read.json.side_effect=resources.__getitem__
        read.bytes.side_effect={scope.api_path("/actions/artifacts/205/zip"):compile_zip}.__getitem__
        return p,env,read,resources,(freeze,late,review)

    def consume(self,p,env,read,records,clock=None):
        with patch.object(scope,"original_run",side_effect=[{"status":"in_progress","conclusion":None},
                                                          {"status":"completed","conclusion":"success"}]), \
             patch.object(scope,"record_path"),patch.object(scope,"protected_environment"):
            return checked_scope(read,env,canonical(p),200,lambda *fields: fields,native_records=records,
                                 native_root=scope.BASE/"301"/scope.NATIVE,clock=clock)

    def test_two_hosted_artifacts_and_native_receipts_remain_distinct(self):
        p,env,read,_,records=self.fixture()
        value=self.consume(p,env,read,records)
        self.assertEqual(value[-3:],(scope.BASE/"301"/scope.NATIVE,206,225))
        observed=[a.args[0] for a in read.json.call_args_list if "/actions/artifacts/" in a.args[0]]
        self.assertEqual(observed,[scope.api_path("/actions/artifacts/205"),scope.api_path("/actions/artifacts/205"),
                                   scope.api_path("/actions/artifacts/206")])

    def test_native_carrier_wrong_digest_axis_or_expiry_refuses(self):
        p,env,read,_,records=self.fixture()
        for altered in ((records[0]+b"\n",*records[1:]),None,records[::-1]):
            with self.subTest(altered=altered is None),self.assertRaises(ValueError):
                self.consume(p,env,read,altered)
        for wrong in ({"native_completed_at":168},{"build_run":901},{"native_observation":"9"*64},
                      {"compile_name":"stock-first-frozen-201"},{"schema":"presense-original-stock-stage-custody-v1"}):
            with self.subTest(wrong=wrong),self.assertRaises(ValueError):
                self.consume({**p,**wrong},env,read,records)
        read.json.assert_not_called()

    def test_wrong_hosted_artifact_origin_or_late_gate_never_returns_scope(self):
        p,env,read,resources,records=self.fixture()
        item=resources[scope.api_path("/actions/artifacts/205")]
        item["workflow_run"]["id"]=301
        with self.assertRaises(ValueError):
            self.consume(p,env,read,records)
        item["workflow_run"]["id"]=201
        with self.assertRaises(ValueError):
            self.consume(p,env,read,records,clock=lambda:225)

    def test_wrong_os_or_distinct_hashed_compile_payload_cannot_match_native(self):
        p,env,read,resources,records=self.fixture()
        job=resources[scope.api_path("/actions/runs/201/attempts/1/jobs?per_page=100")]["jobs"][0]
        job["labels"]=["ubuntu-24.04"]
        with self.assertRaises(ValueError):
            self.consume(p,env,read,records)
        job["labels"]=["windows-2022"]
        archive=io.BytesIO()
        with ZipFile(archive,"w") as z:
            z.writestr("core-manifest.json",b"not the exact original four-image bytes")
        raw=archive.getvalue()
        p["compile_sha256"]=digest(raw)
        item=resources[scope.api_path("/actions/artifacts/205")]
        item.update(size_in_bytes=len(raw),digest="sha256:"+p["compile_sha256"])
        read.bytes.side_effect=None
        read.bytes.return_value=raw
        with self.assertRaises(ValueError):
            self.consume(p,env,read,records)

    def test_preflight_is_not_a_publication_grant(self):
        p,env,read,_,records=self.fixture()
        preflight_env={**env,"GITHUB_JOB":"stock-first-preflight","STOCK_FIRST_EXPLICIT_OPT_IN":"false",
                       "STOCK_FIRST_PREFLIGHT":"true"}
        preflight={**p,"operation":"read-only-preflight","immutable_release_approved":False,
                   "public_artifact_audience_approved":False}
        with self.assertRaises(ValueError):
            self.consume(preflight,env,read,records)
        with self.assertRaises(ValueError):
            self.consume(p,preflight_env,read,records)
        read.json.assert_not_called()
        self.assertEqual(self.consume(preflight,preflight_env,read,records)[-3:],
                         (scope.BASE/"301"/scope.NATIVE,206,225))


if __name__=="__main__":
    unittest.main()
