"""Actual local source staging; no toolchain/role admission is supplied by these fixtures."""
from hashlib import sha1,sha256
from pathlib import Path
import tempfile
from unittest import TestCase, main
from unittest.mock import patch

import held_product_projection as projection
import package_reviewed_windows_pair as policy
import stage_stock_raw_git_source as raw_git
from stage_stock_raw_git_source import stage_approved_git_source


class StageStockGitSource(TestCase):
    def test_materializes_exact_source_and_reuses_a_git_tree(self):
        originals={}
        def obj(kind,body):
            oid=sha1(f"{kind} {len(body)}\0".encode()+body).hexdigest()
            originals[kind,oid]=body
            return oid
        def member(mode,name,oid):
            return f"{mode} {name}\0".encode()+bytes.fromhex(oid)
        main_contents=b"cmake_minimum_required(VERSION 3.21)\n"
        cargo_contents=b"# dependency lock source fixture\n"
        c=obj("blob",main_contents)
        k=obj("blob",cargo_contents)
        sub=obj("tree",member(100644,"Cargo.lock",k))
        root=obj("tree",member(100644,"CMakeLists.txt",c)
                 +member(40000,"desktop",sub)+member(40000,"other",sub))
        commit=obj("commit",f"tree {root}\n".encode())
        rows={f"{r}/fixture":[1,"b"*64] for r in sorted(projection.ROOTS|{"go","go-mod-cache"}) if r!="source"}
        for name,body in (("source/CMakeLists.txt",main_contents),("source/desktop/Cargo.lock",cargo_contents),
                          ("source/other/Cargo.lock",cargo_contents)):
            rows[name]=[len(body),sha256(body).hexdigest()]
        plan=policy.canonical(dict(schema="presense-held-product-compiler-inputs-v1",source_commit=commit,
                                   source_tree=root,files=rows))
        def read(kind,oid,cap):
            ret=originals[kind,oid]
            self.assertLessEqual(len(ret),cap)
            return ret
        with tempfile.TemporaryDirectory() as scratch:
            base=stage_approved_git_source(Path(scratch),plan,sha256(plan).hexdigest(),commit,root,read,lambda:True)
            self.assertEqual((base/"projection/source/CMakeLists.txt").read_bytes(),main_contents)
            self.assertEqual((base/"projection/source/other/Cargo.lock").read_bytes(),cargo_contents)
            self.assertEqual(len(list((base/"approval").glob("raw-tree-*"))),2)
            self.assertEqual((base/"approval/compiler-projection.json").read_bytes(),plan)
            self.assertFalse((base/"role-kit").exists())
        with tempfile.TemporaryDirectory() as scratch:
            path=Path(scratch)
            with self.assertRaisesRegex(ValueError,"fresh independently held"):
                stage_approved_git_source(path,plan,sha256(plan).hexdigest(),commit,root,read,lambda:False)
            self.assertFalse(list(path.iterdir()))
        with tempfile.TemporaryDirectory() as scratch:
            path=Path(scratch)
            def wrong(kind,oid,maxsize):
                return b"x"*len(originals[kind,oid]) if kind=="blob" else read(kind,oid,maxsize)
            with self.assertRaisesRegex(ValueError,"raw Git material differs"):
                stage_approved_git_source(path,plan,sha256(plan).hexdigest(),commit,root,wrong,lambda:True)
            self.assertFalse((path/"inputs/approval/compiler-projection.json").exists())
        with tempfile.TemporaryDirectory() as scratch:
            live=[True]
            def expired_on_flush(_):
                live[0]=False
            with patch.object(raw_git.os,"fsync",side_effect=expired_on_flush):
                with self.assertRaisesRegex(ValueError,"original raw source preparation expired"):
                    stage_approved_git_source(Path(scratch),plan,sha256(plan).hexdigest(),commit,root,read,lambda:live[0])



if __name__=="__main__":
    main()
