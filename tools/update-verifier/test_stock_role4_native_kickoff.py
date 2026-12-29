"""Offline should-not-dispatch and fixed-scope native kickoff fixtures."""
import json
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import stock_role4_native_kickoff as k
import stock_role4_public_data_origin as data


P = dict(schema=k.INPUT, source="a"*40, tree="b"*40, review_kickoff=10, review_run=11,
         plan_sha256="c"*64, host_assets_sha256="d"*64, expires=160, material_run=8, material_artifact=9,
         material_source="a"*40, material_outer_sha256="f"*64, material_workflow=12,
         material_workflow_path=data.FLOW, material_workflow_blob="a"*40)
ROLES = dict(kickoff_workflow=18, candidate_workflow=19, kickoff_blob="2"*40, candidate_blob="3"*40)


class NativeKickoff(unittest.TestCase):
    def test_event_is_exact_and_material_blob_is_required(self):
        p = dict(P)
        for valid in (True, False):
            if not valid:
                del p["material_workflow_blob"]
            text = k.canonical(p).decode("ascii")
            digest = k.sha(text.encode("ascii"))
            event = dict(workflow=k.KICKOFF, ref=k.REF, repository=dict(id=k.REPO_ID, full_name=k.REPO),
                         sender=dict(id=k.OWNER, type="User"), inputs=dict(proposal=text, proposal_sha256=digest))
            with patch.object(k, "read_owner_event", return_value=event):
                env = dict(ROLE4_PROPOSAL=text, ROLE4_PROPOSAL_SHA256=digest)
                if valid:
                    self.assertEqual(k.selected(env, None, P["source"]), (p, digest))
                else:
                    with self.assertRaises(ValueError):
                        k.selected(env, None, P["source"])

    def test_one_original_post_and_canonical_child_bound_witness(self):
        digest = "7"*64
        selection = (P, digest, ROLES, 20, 100, 160)
        read = SimpleNamespace(json=lambda _: dict(path=k.CANDIDATE, status="waiting", conclusion=None))
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            options = dict(clock=lambda: 105., tick=lambda: 1_000_000_000)
            env = dict(ROLE4_CLAIM_ID="30", ROLE4_CLAIM_SHA="f"*64)
            def create(root, name, content):
                with (root / name).open("xb") as out:
                    out.write(content)
            def read_exact(root, name, cap):
                return (root / name).read_bytes()
            with patch.object(k, "create", side_effect=create), patch.object(k, "exact_file", side_effect=read_exact), \
                 patch.object(k, "original", return_value=selection), patch.object(k, "original_slot"), \
                 patch.object(k, "exact_run"), patch.object(k, "put_output"), \
                 patch.object(k, "returned_id", return_value=21), patch.object(k.subprocess, "run") as post:
                k.run("prepare", read, env, root, **options)
                raw = (root / (k.SPENT + ".json")).read_bytes()
                with patch.object(k, "read_artifact", return_value=({"created_at":"1970-01-01T00:01:45Z"}, raw)):
                    post.return_value.returncode = 0
                    k.run("dispatch", read, env, root, **options)
                    with self.assertRaises((ValueError, FileExistsError)):
                        k.run("dispatch", read, env, root, **options)
            self.assertEqual(post.call_count, 1)
            self.assertEqual(post.call_args.kwargs["input"], k.canonical(dict(ref="main", inputs={"kickoff-id":"20"})))
            result = json.loads((root / (k.WITNESS + ".json")).read_bytes())
            self.assertEqual((result["owner_kickoff"], result["child_run"], result["review_run"]), (20,21,11))
            self.assertEqual(result["material_workflow_blob"], P["material_workflow_blob"])


    def test_material_digest_and_run_mismatch_fail_before_post(self):
        path, source = P["material_workflow_path"], P["material_source"]
        material_run = dict(id=8, run_attempt=1, head_sha=source, head_branch="main", workflow_id=12,
                            path=path, repository=dict(id=k.REPO_ID), head_repository=dict(id=k.REPO_ID),
                            status="completed", conclusion="success",event="workflow_dispatch",
                            actor=dict(id=k.OWNER,type="User"),triggering_actor=dict(id=k.OWNER,type="User"))
        artifact = dict(id=9, name="presense-role4-native-candidate-public-inputs",
                        digest="sha256:" + P["material_outer_sha256"], expired=False, size_in_bytes=10,
                        created_at="2026-12-29T08:10:20Z",
                        workflow_run=dict(id=8, head_branch="main", head_sha=source,
                                          repository_id=k.REPO_ID, head_repository_id=k.REPO_ID))
        jobs=dict(total_count=1,jobs=[dict(name=data.JOB,id=80,runner_id=81,run_id=8,run_attempt=1,
                  head_sha=source,labels=["windows-2022"],runner_group_name="GitHub Actions",
                  runner_name="GitHub Actions 21",status="completed",conclusion="success",
                  started_at="2026-12-29T08:10:00Z",completed_at="2026-12-29T08:10:40Z",
                  steps=[dict(name=data.PACK_STEP,status="completed",conclusion="success",
                              started_at="2026-12-29T08:10:10Z",completed_at="2026-12-29T08:10:30Z")])])
        scope = {"/actions/runs/8/attempts/1": material_run, "/actions/artifacts/9": artifact,
                 "/actions/runs/8/attempts/1/jobs?per_page=100":jobs}
        with patch.object(data,"check_registered"):
            k.corroborate_public_material(scope.__getitem__, P, 20)
            for key in ("digest", "id"):
                with self.subTest(key=key):
                    rows = dict(scope)
                    endpoint = "/actions/artifacts/9" if key == "digest" else "/actions/runs/8/attempts/1"
                    rows[endpoint] = dict(scope[endpoint], **{key: "wrong"})
                    def original(*args):
                        k.corroborate_public_material(rows.__getitem__, P, 20)
                        self.fail("mismatched material progressed")
                    with patch.object(k, "original", side_effect=original), patch.object(k.subprocess, "run") as post:
                        with self.assertRaises(ValueError):
                            k.run("dispatch", None, {}, None)
                    post.assert_not_called()


if __name__ == "__main__":
    unittest.main()
