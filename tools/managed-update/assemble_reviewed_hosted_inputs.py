"""Assemble reviewed held hosted inputs, never attest, authorize, upload, or select a run."""
import argparse
from contextlib import ExitStack, contextmanager
import importlib.util
import io
import json
import os
from pathlib import Path
import re
import tempfile
import time
from zipfile import ZipFile, ZipInfo, ZIP_STORED

import check_commissioned_role_kit as kit
import held_product_projection as projection
import package_reviewed_windows_pair as authority
import package_windows as core

SCRIPTS=Path(__file__).resolve().parents[2]/".github/scripts"
def load(name,leaf):
    spec=importlib.util.spec_from_file_location(name,SCRIPTS/leaf)
    mod=importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod
host=load("host_build","build-reviewed-hosted-windows-only.py")
intake=load("host_intake","materialize-reviewed-hosted-windows-inputs.py")
ARCHIVE="presense-reviewed-hosted-compiler-inputs.zip"


@contextmanager
def memory(raw):
    with io.BytesIO(raw) as read:
        yield read


@contextmanager
def retained(stream):
    stream.seek(0)
    yield stream


def assemble(root, output, expected):
    core.require(os.name=="nt" and root.is_absolute() and root.resolve(strict=True)==root
                 and output.is_absolute() and output.parent.resolve(strict=True)==output.parent
                 and not output.exists() and not output.is_relative_to(root) and not root.is_relative_to(output),
                 "exact held original input and fresh separate private output required")
    core.require(kit.exact_hex(expected,64),"independent approved compiler plan digest required")
    first_wall,first_mono=time.time_ns(),time.monotonic_ns()
    with tempfile.TemporaryDirectory(prefix=".hosted-input-pack-",dir=output.parent) as tmp:
        seed=Path(tmp)/"pack"
        seed.mkdir()
        archive=seed/ARCHIVE
        measured={}
        with ExitStack() as stack:
            def held(path):
                return stack.enter_context(core.windows_stage(path,directory_check=authority.admin_owned_handle,
                                                              file_check=authority.admin_owned_handle))
            listing,files=held(root/"approval")
            raw=authority.plain_read(files,host.PLAN,8192)
            p=host.reviewed_input_plan(raw,expected,first_wall//10**9)
            opens={}
            def add(name, opener, size, pin=None):
                core.require(name not in opens,"duplicate held input")
                opens[name]=(opener,size,pin)
            def record(name,payload):
                add("approval/"+name,lambda: memory(payload),len(payload),core.digest(payload))
            record(host.PLAN,raw)
            raw_projection=authority.plain_read(files,"compiler-projection.json",projection.CAP)
            record("compiler-projection.json",raw_projection)
            # Only copy raw trees that the genuine original Git tree walk consumed.
            proofs={}
            def approved_files(name):
                if name in proofs:
                    proofs[name].seek(0)
                    return proofs[name]
                f=files(name)
                proofs[name]=f
                if name!="compiler-projection.json":
                    core.require(name=="product-commit.object" or re.fullmatch(r"raw-tree-[0-9a-f]{40}\.object",name),
                                 "unexpected original source object")
                    add("approval/"+name,lambda:retained(f),os.fstat(f.fileno()).st_size)
                return f
            projected=stack.enter_context(projection.hold_projection(root/"projection",approved_files,
                        p["compiler_projection_sha256"],p["product_commit"],p["product_tree"]))
            inventory=json.loads(raw_projection,object_pairs_hook=core.unique)["files"]
            core.require(set(projected)==set(inventory),"projection handle set changed")
            for name,(size,pin) in inventory.items():
                add("projection/"+name,projected[name],size,pin)
            core.require(set(listing())=={name.partition("/")[2] for name in opens if name.startswith("approval/")},
                         "unexpected original approval-object leaves")
            role_names, role_files=held(root/"role-kit")
            role_raw=authority.plain_read(role_files,kit.LEAF,4096)
            role_pins=kit.reviewed(role_raw,p["native_link_manifest_sha256"],p["product_commit"],p["product_tree"])
            core.require(set(role_names())=={kit.LEAF,*kit.ROLES.values()},"wrong independent role kit")
            add("role-kit/"+kit.LEAF,lambda:memory(role_raw),len(role_raw),p["native_link_manifest_sha256"])
            companion_pins=host.build.reviewed_companions(p["normal_check_companions"],tuple(role_pins.values()))
            companion_names, companion_files=held(root/"companions")
            core.require(set(companion_names())==set(companion_pins),"wrong independently reviewed Check companion set")
            for group, maker, pins in (
                    ("role-kit",role_files,{leaf:role_pins[role] for role,leaf in kit.ROLES.items()}),
                    ("companions",companion_files,companion_pins)):
                for leaf,pin in pins.items():
                    stream=maker(leaf)
                    st=os.fstat(stream.fileno())
                    core.require(st.st_nlink==1 and 0<st.st_size<=core.MAX_ENTRY,"non-original PE input")
                    core.validate_pe(stream)
                    add(group+"/"+leaf,lambda f=stream:retained(f),st.st_size,pin)
            entries=[]
            for name,(_,size,_) in opens.items():
                info=ZipInfo(name)
                info.file_size=size
                info.create_system=3
                info.external_attr=0o100444<<16
                info.compress_type=ZIP_STORED
                entries.append(info)
            rows=intake.entry_paths(entries)
            with ZipFile(archive,"x",compression=ZIP_STORED,allowZip64=False) as z:
                for info in rows:
                    opener,size,pin=opens[info.filename]
                    with opener() as stream,z.open(info,"w") as member:
                        length,digest,_=core.sample(stream,size,member)
                        core.require(length==size and (pin is None or pin==digest),"held input digest changed")
                    measured[info.filename]=[size,digest]
        with archive.open("rb") as stream:
            size,digest,_=core.sample(stream,intake.LIMIT)
        receipt={"schema":"presense-hosted-windows-build-input-pack-v1",
                 "status":"private-transport-only-no-authorization",
                 "product_commit":p["product_commit"],"product_tree":p["product_tree"],
                 "input_policy_sha256":expected,"archive":ARCHIVE,"size":size,"sha256":digest,
                 "files":measured}
        (seed/"hosted-input-pack-receipt.json").write_bytes(authority.canonical(receipt))
        authority.require_window(first_wall,first_mono,first_wall,first_mono,p["expires"],
                                 time.time_ns(),time.monotonic_ns())
        seed.rename(output)
        return receipt


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("held_input_root",type=Path)
    p.add_argument("independently_approved_compiler_plan_sha256")
    p.add_argument("new_private_pack_directory",type=Path)
    a=p.parse_args()
    try:
        r=assemble(a.held_input_root,a.new_private_pack_directory,a.independently_approved_compiler_plan_sha256)
        print(r["sha256"])
    except (ValueError,OSError) as e:
        p.exit(1,f"Hosted input pack refused: {e}\n")
