import hashlib
import io
import json
import os
from pathlib import Path
import runpy
import tempfile
import unittest
from types import SimpleNamespace
from unittest.mock import Mock, patch


SCRIPTS=Path(__file__).resolve().parent
compiler=runpy.run_path(str(SCRIPTS/"build-reviewed-hosted-windows-only.py"))
portable=runpy.run_path(str(SCRIPTS/"stage-stock-original-portables.py"))
observer=runpy.run_path(str(SCRIPTS/"observe-stock-hosted-original.py"))
kickoff=runpy.run_path(str(SCRIPTS/"kickoff-stock-hosted-original.py"))
TAG="v0.1.999-alpha.1"
SOURCE="a"*40


class StockHostedProducer(unittest.TestCase):
    def test_reserved_lower_tag_cannot_enter_ordinary_publish(self):
        file=Path(__file__).resolve().parents[1]/"workflows"/"release.yml"
        jobs=file.read_text(encoding="utf-8").split("\njobs:\n",1)[1]
        eligibility=jobs.split("\n  build:\n",1)[0]
        publish=jobs.split("\n  publish:\n",1)[1].split("\n  stock-first-preflight:\n",1)[0]
        self.assertIn("!inputs.publish || inputs.tag != 'v0.1.999-alpha.1'",eligibility)
        self.assertIn("inputs.publish && !inputs.stock_first && !inputs.stock_first_preflight && inputs.tag != 'v0.1.999-alpha.1'",publish)

    def test_registered_stock_source_omits_legacy_raw_input_workflow(self):
        workflow=Path(__file__).resolve().parents[1]/"workflows"
        self.assertTrue((workflow/"managed-windows-build.yml").is_file())
        self.assertFalse((workflow/"presense-windows-hosted-build-only.yml").exists())

    def test_exact_canonical_core_manifest_from_measured_holds(self):
        core=compiler["core"]
        samples={n:("fixture "+n).encode("ascii") for n in core.FILES}
        holds={n:(io.BytesIO(buf),len(buf),hashlib.sha256(buf).hexdigest()) for n,buf in samples.items()}
        raw=compiler["stock_core_manifest"](holds,TAG,SOURCE)
        parsed,entries=core.inventory(raw,core.digest(raw))
        self.assertEqual(sorted(parsed["entries"],key=lambda r:r["name"]),parsed["entries"])
        self.assertEqual(parsed["commit"],SOURCE)
        self.assertEqual(entries,{n:v[1:] for n,v in holds.items()})
        self.assertTrue(raw.endswith(b"\n"))
        with self.assertRaises(ValueError):
            compiler["stock_core_manifest"](holds,"v0.2.0-alpha.18",SOURCE)
        n=next(iter(holds))
        holds[n]=(io.BytesIO(b"wrong"),*holds[n][1:])
        with self.assertRaises(ValueError):
            compiler["stock_core_manifest"](holds,TAG,SOURCE)

    def test_stock_observer_has_no_default_or_other_role_admission(self):
        with self.assertRaises(ValueError):
            observer["observe_stock"](None,{},None)

    def test_exact_new_owner_dispatch_never_retries_or_renews_an_expired_claim(self):
        expected={"workflow_run_id":23,"run_url":"https://api.github.com/repos/JediRhymeTrix/PresSense/actions/runs/23",
                  "html_url":"https://github.com/JediRhymeTrix/PresSense/actions/runs/23"}
        record=dict(issued=200,expires=240,tick_end_ns=5_100_000_000)
        s=SimpleNamespace(build_workflow=91,expires_utc="1970-01-01T00:05:00Z")
        dispatch=kickoff["dispatch_original"]
        clock=kickoff["time"]
        runner=kickoff["subprocess"]
        response=Mock(returncode=0,stdout=b"HTTP/2 200 OK\n\n"+json.dumps(expected).encode("ascii"))
        with patch.object(clock,"time",return_value=220.0) as wall, \
             patch.object(clock,"monotonic_ns",return_value=5_000_000_000) as tick, \
             patch.object(runner,"run",return_value=response) as post:
            self.assertEqual(dispatch(s,21,record,"1970-01-01T00:02:00Z",{}),23)
            self.assertIn("repos/JediRhymeTrix/PresSense/actions/workflows/91/dispatches",post.call_args.args[0])
            self.assertEqual(json.loads(post.call_args.kwargs["input"]),dict(ref="main",inputs={"tag":TAG,"kickoff-id":"21"}))
            self.assertAlmostEqual(post.call_args.kwargs["timeout"],0.1)
            post.reset_mock()
            response.stdout=b"HTTP/2 204 No Content\n\n"
            with self.assertRaises(ValueError):
                dispatch(s,21,record,"1970-01-01T00:02:00Z",{})
            post.assert_called_once()
            post.reset_mock()
            tick.return_value=record["tick_end_ns"]
            with self.assertRaises(ValueError):
                dispatch(s,21,record,"1970-01-01T00:02:00Z",{})
            tick.return_value=0
            for invalid in (199,240):
                wall.return_value=invalid
                with self.assertRaises(ValueError):
                    dispatch(s,21,record,"1970-01-01T00:02:00Z",{})
            post.assert_not_called()

    def test_sealing_an_authentic_queued_child_does_not_wait_for_approval_visibility(self):
        fn=kickoff["main"]
        stock=kickoff["stock"]
        held=kickoff["held"]
        body=b"fixture exact plan bytes"
        s=SimpleNamespace(build_workflow=91,product_commit=SOURCE,check=Mock())
        child={"id":23,"workflow_id":91,"run_attempt":1,"event":"workflow_dispatch","head_branch":"main",
               "head_sha":SOURCE,"repository":{"id":held.REPO_ID},"head_repository":{"id":held.REPO_ID},
               "status":"queued","conclusion":None,"path":stock["BUILD"]}
        actor=dict(id=held.BOT,type="Bot",login=held.BOT_LOGIN)
        child.update(actor=actor,triggering_actor=actor)
        read=Mock(side_effect={"/actions/runs/23/attempts/1":child}.__getitem__)
        env={"STOCK_ORIGINAL_CHILD":"23","STOCK_APPROVAL_PLAN_ID":"92","STOCK_APPROVAL_PLAN_SHA256":"b"*64,
             "STOCK_APPROVAL_POLICY_SHA256":held.sha(body)}
        with patch.dict(fn.__globals__,{"root_dir":lambda _env:Path("fixture"),"ScopeRead":Mock(),
                        "owner_original":lambda *_args:(read,s,21,"a"*64,{}),"exact_file":lambda *_args:body}), \
             patch.dict(stock,{"read_original_leaf":Mock(return_value=body)}), \
             patch("builtins.print") as output:
            fn("seal",env)
            read.assert_called_once_with("/actions/runs/23/attempts/1")
            output.assert_called_once_with("Exact original stock compiler plan sealed; no approval granted.")


    def test_stock_scope_accepts_no_public_binary_carrier(self):
        from datetime import datetime,timezone
        held=kickoff["held"]
        now=datetime(2026,12,29,7,40,tzinfo=timezone.utc)
        raw=dict(schema=observer["PLAN"],product_commit=SOURCE,product_tree="b"*40,
            build_workflow=91,kickoff_workflow=90,build_workflow_blob="c"*40,kickoff_workflow_blob="d"*40,
            toolchain_digest="1"*64,build_scope_digest="2"*64,native_prepare_sha256="3"*64,
            issued_utc="2026-12-29T07:35:00Z",expires_utc="2026-12-29T08:00:00Z",
            original_run=23,owner_kickoff=21,witness_artifact=43,witness_archive="4"*64)
        good=held.canonical(raw)
        scope=held.stock_same_run_scope(good,held.sha(good),observer["PLAN"],held.StockSameRunPlan,now)
        self.assertEqual((scope.original_run,scope.native_prepare_sha256),(23,"3"*64))
        for key,value in (("input_artifact_id",87),("input_archive_sha256","f"*64),("input_original_run_id",12)):
            with self.subTest(key=key):
                past=held.canonical(dict(raw,**{key:value}))
                with self.assertRaises(ValueError):
                    held.stock_same_run_scope(past,held.sha(past),observer["PLAN"],held.StockSameRunPlan,now)
        with self.assertRaises(ValueError):
            compiler["_prepare_stock_native"]({},"3"*64,Path("not-read"),Path("not-written"),23,SOURCE,
                                                "b"*40,"c"*64,1200)

    def test_canonical_workflow_only_uses_ordinary_portable_downloads(self):
        text=(SCRIPTS.parent/"workflows/managed-windows-build.yml").read_text()
        native=text.split("  portable-build:",1)[0]
        old="materialize-reviewed-hosted-windows-inputs.py"
        self.assertNotIn(old,text)
        self.assertNotIn("uses: actions/download-artifact",native)
        self.assertIn("prepare-stock-same-run-source.py",native)
        self.assertIn("core-manifest.json",native)
        self.assertNotIn(".exe",native)
        self.assertEqual(text.count("uses: actions/download-artifact"),3)
        self.assertIn("environment: managed-windows-offline-build",native)
        starter=(SCRIPTS.parent/"workflows/managed-windows-build-kickoff.yml").read_text()
        self.assertIn(observer["PLAN"]+".json",starter)
        for raw in ("intent_artifact","intent_outer","role-kit/",".exe"):
            self.assertNotIn(raw,starter)


    def test_go_escape_is_limited_to_actual_stock_go_roots(self):
        from held_product_projection import ROOTS, inventory
        core=compiler["core"]
        base={name+"/sentinel":[1,"a"*64] for name in ROOTS}
        base.update({"source/CMakeLists.txt":[1,"a"*64],"source/desktop/Cargo.lock":[1,"a"*64]})
        smithy="github.com/aws/smithy-go@v1.28.11/transport/http/protocol/internal/json/testdata/test_parsing/n_structure_trailing_#.json"
        openapi="github.com/go-openapi/loads@v0.25.4/testdata/bugs/145/Program Files (x86)/AppName/ref.json"
        tuf=("github.com/theupdateframework/go-tuf@v0.7.1/client/testdata/"
             "go-tuf-transition-M3/consistent-snapshot-true/0/repository/"
             "33b282c1970996734deff944f2862f84b196f0b2b67dfa7383f75f95ef3e8673602aa411e05572075729ead6caa35df6720ce5723fd67c63d4aaa81dd966c5a4.snapshot.json")
        go={"go/src/cmd/go/testdata/mod/rsc.io_!c!g!o_v1.0.0.txt":[1,"a"*64],
            "go-mod-cache/github.com/!proton!mail/go-crypto/module.zip":[1,"a"*64],
            **{"go-mod-cache/"+p:[1,"a"*64] for p in (smithy,openapi,tuf)}}
        encode=kickoff["canonical"]
        p=dict(schema="presense-held-product-compiler-inputs-v1",source_commit=SOURCE,source_tree="b"*40,
               files=dict(base,**go))
        raw=encode(p)
        self.assertIsNotNone(inventory(raw,core.digest(raw),SOURCE,"b"*40,stock_go=True))
        with self.assertRaises(ValueError):
            inventory(raw,core.digest(raw),SOURCE,"b"*40)
        for leaf in ("source/!protonmail","vc/!protonmail","go-mod-cache/github.com/!ProtonMail/file",
                     "go-mod-cache/github.com/!/file","go-mod-cache/github.com/../file",
                     "source/"+smithy,"go/"+openapi,"vc/"+tuf,
                     "go-mod-cache/"+smithy.replace("v1.28.11","v1.28.12"),
                     "go-mod-cache/"+openapi.replace("AppName/ref.json","AppName/../ref.json"),
                     "go-mod-cache/"+tuf.replace("/0/repository/","/6/repository/"),
                     "go-mod-cache/"+tuf.replace(tuf.rsplit("/",1)[-1],"a"*128+".snapshot.json")):
            with self.subTest(leaf=leaf):
                bad=encode(dict(p,files=dict(p["files"],**{leaf:[1,"a"*64]})))
                with self.assertRaises(ValueError):
                    inventory(bad,core.digest(bad),SOURCE,"b"*40,stock_go=True)

    @unittest.skipUnless(os.name=="posix","requires POSIX nofollow input holds")
    def test_stock_portable_producer_preserves_three_exact_original_archives(self):
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory)
            inputs=root/"inputs"
            inputs.mkdir()
            assets={}
            for name,suffix in portable["FILES"].items():
                d=inputs/name
                d.mkdir()
                value=("portable fixture "+name).encode()
                (d/f"PresSense-{suffix}").write_bytes(value)
                assets[f"PresSense-{TAG}-{suffix}"]=value
            dest=root/"staged"
            handoff=lambda pending, output:pending.rename(output)
            portable["retained_portables"](inputs,dest,SOURCE,"b"*40,88,handoff)
            manifest=json.loads((dest/"portable-manifest.json").read_bytes())
            self.assertEqual((manifest["source"],manifest["tree"],manifest["build_run"]),(SOURCE,"b"*40,88))
            self.assertEqual({n:(dest/n).read_bytes() for n in manifest["assets"]},assets)
            self.assertEqual(set(p.name for p in dest.iterdir()),set(assets)|{"portable-manifest.json"})
            (inputs/"linux"/"firmware.zip").write_bytes(b"not a portable")
            with self.assertRaises(ValueError):
                portable["retained_portables"](inputs,root/"unexpected",SOURCE,"b"*40,88,handoff)
            self.assertFalse((root/"unexpected").exists())


if __name__=="__main__":
    unittest.main()
