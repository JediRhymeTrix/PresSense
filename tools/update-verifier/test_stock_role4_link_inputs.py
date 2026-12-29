"""Offline input boundary tests for the detached Role 4 linker."""
from io import BytesIO
from pathlib import Path
import tarfile
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest import TestCase, main
from unittest.mock import Mock, patch

import build_detached_stock_role4 as link


class Inputs(TestCase):
    def test_role4_inventory_exact_path(self):
        goods={"schema":"presense-role4-go-inputs-v1","kind":"go",
               "files":{"bin/go.exe":[1,"1"*64],"pkg/tool/compile.exe":[2,"2"*64]}}
        raw=link.canonical(goods)
        names={x.as_posix() for x in link._inventory(raw,link.core.digest(raw),"go")}
        self.assertEqual(names,{".","bin","pkg","pkg/tool"})
        for name in ("bin/Go.exe","bin/CON","bin/go.exe/trailer","../x","bin/x ","bin//x"):
            with self.subTest(name=name):
                item=dict(goods,files=dict(goods["files"],**{name:[0,"3"*64]}))
                modified=link.canonical(item)
                with self.assertRaises(ValueError):
                    link._inventory(modified,link.core.digest(modified),"go")
        with self.assertRaises(ValueError):
            link._inventory(raw,"4"*64,"go")

    def test_source_archive_rejects_wrong_original(self):
        out=BytesIO()
        with tarfile.open(fileobj=out,mode="w",format=tarfile.PAX_FORMAT,pax_headers={"comment":"a"*40}) as t:
            for leaf in ("go.mod","go.sum","main.go","initial_alpha_commission.go"):
                member=tarfile.TarInfo("tools/update-verifier/"+leaf)
                member.size=1
                t.addfile(member,BytesIO(b"x"))
        with TemporaryDirectory() as path:
            sane=Path(path)
            link.stage_exact_source(out.getvalue(),sane,"a"*40)
            self.assertEqual(sorted(x.name for x in sane.iterdir()),["go.mod","go.sum","initial_alpha_commission.go","main.go"])
        with TemporaryDirectory() as path:
            with self.assertRaises(ValueError):
                link.stage_exact_source(out.getvalue(),Path(path),"b"*40)
            self.assertFalse(list(Path(path).iterdir()))

    def test_source_projection_binds_actual_go_body_and_locks(self):
        fields={"go.mod":b"go mod","go.sum":b"go sum","main.go":b"original"}
        pin=SimpleNamespace(go_mod_sha256=link.core.digest(fields["go.mod"]),go_sum_sha256=link.core.digest(fields["go.sum"]))
        raw=link._verified_source_inventory(fields,pin)
        inv=link._inventory(raw,link.core.digest(raw),"verifier-src")
        self.assertEqual(inv[link.PurePosixPath()]["main.go"],[8,link.core.digest(b"original")])
        with self.assertRaises(ValueError):
            link._verified_source_inventory(dict(fields,**{"go.sum":b"wrong lock"}),pin)
        with self.assertRaises(ValueError):
            link._inventory(link._verified_source_inventory(dict(fields,**{"main.go":b"replaced"}),pin),
                            link.core.digest(raw),"verifier-src")

    def test_same_run_archive_uses_exact_tracked_go_leaves(self):
        module=Path(link.__file__).parent
        manifest=(module/"stock-role4-module-inventory.json").read_bytes()
        def reader(leaf,length):
            return (module/leaf).read_bytes()
        archive=link.same_run_archive(reader,manifest,"a"*40)
        material=link._source_files(archive,"a"*40)
        self.assertEqual(len(material),45)
        self.assertEqual(archive,link.same_run_archive(reader,manifest,"a"*40))
        self.assertNotEqual(archive,link.same_run_archive(reader,manifest,"b"*40))
        def changed(leaf,length):
            raw=reader(leaf,length)
            return b"!" + raw[1:] if leaf=="main.go" else raw
        with self.assertRaises(ValueError):
            link.same_run_archive(changed,manifest,"a"*40)

    def test_actual_projected_go_source_and_separately_reviewed_root_pins(self):
        module=Path(link.__file__).parent
        prefix="source/tools/update-verifier/"
        manifest=(module/"stock-role4-module-inventory.json").read_bytes()
        names=link._same_run_source_inventory(manifest)
        material={prefix+n:(module/n).read_bytes() for n in (*names,"stock-role4-module-inventory.json")}
        material.update({"go/bin/go.exe":b"tool-measurement-fixture","go-mod-cache/cache/x.zip":b"cache-fixture"})
        mapping=lambda files:{n:lambda raw=raw:BytesIO(raw) for n,raw in files.items()}
        rows={n:[len(raw),link.core.digest(raw)] for n,raw in material.items()}
        def digest(root,kind):
            return link.core.digest(link.canonical(dict(schema="presense-role4-go-inputs-v1",kind=kind,
                files={name[len(root):]:row for name,row in rows.items() if name.startswith(root)})))
        archive=link.same_run_archive(lambda leaf,_:material[prefix+leaf],manifest,"a"*40)
        original=SimpleNamespace(source="a"*40,verifier_archive_sha256=link.core.digest(archive),
            go_mod_sha256=link.core.digest(material[prefix+"go.mod"]),go_sum_sha256=link.core.digest(material[prefix+"go.sum"]),
            go_toolchain_projection_sha256=digest("go/","go"),dependencies_sha256=digest("go-mod-cache/","modules"))
        self.assertEqual(link.projected_role4_inputs(mapping(material),rows,original),archive)
        extra=dict(material,**{prefix+"extra.go":b"package main"})
        with self.assertRaisesRegex(ValueError,"unapproved role sources"):
            link.projected_role4_inputs(mapping(extra),rows,original)
        deleted=dict(material)
        del deleted["go-mod-cache/cache/x.zip"]
        with self.assertRaisesRegex(ValueError,"incomplete physically held"):
            link.projected_role4_inputs(mapping(deleted),rows,original)
        changed=dict(rows,**{"go/bin/go.exe":[2,"2"*64]})
        with self.assertRaisesRegex(ValueError,"wrong reviewed Role 4 input inventory"):
            link.projected_role4_inputs(mapping(material),changed,original)

    def test_shared_link_effect_commands_are_exact_and_no_late_attempt(self):
        with TemporaryDirectory() as tmp:
            root=Path(tmp)
            original=SimpleNamespace(source="a"*40,go_version="go1.27.3 windows/amd64")
            approvals=Mock()
            with patch.object(link,"_safe_env",return_value={"GOTOOLCHAIN":"local","GOPROXY":"off"}), \
                 patch.object(link.subprocess,"run") as run:
                run.return_value.stdout=b"go version go1.27.3 windows/amd64\n"
                link._run_exact_role4(root/"role4.exe",root,root,root,root,original,approvals,lambda:8)
                self.assertEqual([call.args[0][1] for call in run.call_args_list],["version","mod","build"])
                self.assertIn("-s -w -X main.protectedAlphaCommissionCommit="+"a"*40,run.call_args.args[0])
                self.assertEqual(run.call_args.kwargs["timeout"],8)
                self.assertEqual(approvals.call_count,3)
                self.assertNotIn("GH_TOKEN",run.call_args.kwargs["env"])
                run.reset_mock()
                with self.assertRaisesRegex(ValueError,"build expired"):
                    link._run_exact_role4(root/"role4.exe",root,root,root,root,original,approvals,lambda:0)
                run.assert_not_called()

    def test_projected_original_refuses_before_observer_or_subprocess(self):
        with patch.object(link,"observe_link") as readback, patch.object(link.subprocess,"run") as run:
            with self.assertRaisesRegex(ValueError,"approved isolated Role 4 original required"):
                link.build_projected_once(None,run=1,kickoff=2,source="a"*40,tree="b"*40,root=None,work=None,
                    policy_files=None,projection_sha256=None,original_job_current=lambda:False,remaining=lambda:0)
            readback.assert_not_called()
            run.assert_not_called()

    def test_candidate_job_rejects_missing_kernel_scope_or_expired_clock(self):
        with patch.object(link,"exact_original_job_handles",return_value=False) as kernel:
            with self.assertRaisesRegex(ValueError,"Job/cancel scope"):
                link.HeldRole4CandidateJob(1,2,link.time.monotonic_ns()+10**9).remaining()
            kernel.assert_called_once_with(1,2)
            kernel.reset_mock()
            with self.assertRaisesRegex(ValueError,"Job/cancel scope"):
                link.HeldRole4CandidateJob(1,2,link.time.monotonic_ns()-1).remaining()
            kernel.assert_not_called()

    def test_candidate_without_approved_job_does_not_touch_link_or_reader(self):
        read=Mock()
        with patch.object(link,"_link_original") as linker:
            with self.assertRaisesRegex(ValueError,"approved original native candidate Job"):
                with link.hold_candidate_measurement(read,run=1,kickoff=2,source="a"*40,root=None,
                        work=None,held_runner_sid=None,original_job=None,current_original=None):
                    self.fail("unapproved native link")
            linker.assert_not_called()
            self.assertFalse(read.mock_calls)

    def test_wrong_independent_job_binding_refuses_before_files_or_build(self):
        original=SimpleNamespace(expires=int(link.time.time())+30)
        admission=Mock(return_value=False)
        with patch.object(link,"observe_link",return_value=original), patch.object(link.core,"windows_stage") as fs:
            with self.assertRaisesRegex(ValueError,"candidate Job belongs to a different"):
                with link._link_original(Mock(),run=1,kickoff=2,source="a"*40,root=None,output=None,
                        held_runner_sid=None,outer_remaining=lambda:10,bind_original=admission):
                    self.fail("mismatched native custody gained compiler access")
            admission.assert_called_once_with(original)
            fs.assert_not_called()

    def test_locked_upstream_go_fixture_names_are_modules_only(self):
        exact="github.com/go-openapi/spec@v1.0.2/testdata/bugs/145/Program Files (x86)/AppName/ref.json"
        self.assertEqual(link._leaf(exact,modules=True).as_posix(),exact)
        for name,modules in ((exact,False),(exact.replace("ref.json","bad#.json"),True),
                             (exact.replace("ref.json","ref.json:stream"),True),
                             (exact.replace("AppName","../AppName"),True)):
            with self.assertRaisesRegex(ValueError,"unsafe Role 4 input path"):
                link._leaf(name,modules=modules)

    def test_native_child_receives_fixed_absolute_budget_not_a_duration(self):
        with TemporaryDirectory() as tmp:
            root=Path(tmp)
            original=SimpleNamespace(source="a"*40,go_version="go1.27.3 windows/amd64")
            native=Mock(side_effect=[b"go version go1.27.3 windows/amd64\n",b"",b""])
            with (patch.object(link,"_safe_env",return_value={"GOENV":"off"}),
                  patch.object(link.time,"monotonic_ns",side_effect=[100*10**9,105*10**9,110*10**9]),
                  patch.object(link.subprocess,"run") as fallback):
                link._run_exact_role4(root/"role4.exe",root,root,root,root,original,lambda:None,lambda:8,native)
                fallback.assert_not_called()
            self.assertEqual([c.kwargs["deadline_ns"] for c in native.call_args_list],
                             [108*10**9,113*10**9,118*10**9])


if __name__=="__main__":
    main()
