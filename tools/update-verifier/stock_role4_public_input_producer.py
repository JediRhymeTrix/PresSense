
"""Data-only assembler for the approved hosted Role4 public input artifact.

Caller holds the separately reviewed public materials and real raw C source.
This module does not upload, download, launch a compiler or issue admission.
"""
from contextlib import ExitStack
from dataclasses import dataclass
import hashlib
import os
from pathlib import Path
from zipfile import ZipFile

import build_detached_stock_role4 as linker
import package_reviewed_windows_pair as custody
import package_windows as core
from hosted_owner_original import canonical, pin, require
from stock_hosted_role4_parent import ASSETS, WORKER_INVENTORY, PYTHON_INVENTORY
from stock_role4_host_material import NAME, _copy_bytes, _copy_checked, _plain_zip, _rows
from stock_role4_worker_inventory import reviewed_inventory

from stock_role4_public_python_projection import (
    PUBLIC_PYTHON_EMBED_SHA256, extract_public_python_embed, measure_public_python_embed,
)

@dataclass(frozen=True)
class PublicCarrierMeasurement:
    directory: Path
    assets_sha256: str
    worker_inventory_sha256: str
    python_inventory_sha256: str
    python_sha256: str


def _source_rows(review, raw_worker, go_zip, go_inventory, module_inventory):
    exact_go=_rows(go_inventory,review.go_toolchain_projection_sha256,"go")
    exact_modules=_rows(module_inventory,review.dependencies_sha256,"modules")
    require(not any(n.split("/")[-1].casefold().startswith("pressense") and n.casefold().endswith(".exe")
                    for n in exact_modules),"public module projection cannot carry a PresSense role image")
    require("bin/go.exe" in exact_go and exact_go["bin/go.exe"][1]==review.go_exe_sha256,
            "reviewed Go compiler is not in exact official toolchain projection")
    require(type(review.go_version) is str and review.go_version=="go1.27.3 windows/amd64",
            "unexpected original public Go toolchain")
    size=os.fstat(go_zip.fileno()).st_size
    require(core.sample(go_zip,512*1024**2)[:2]==(size,review.go_toolchain_archive_sha256),
            "public Go archive digest changed")
    go_zip.seek(0)
    with ZipFile(go_zip) as package:
        members=_plain_zip(package,prefix="golang.org/toolchain@v0.0.1-go1.27.3.windows-amd64/")
        require(set(members)==set(exact_go) and
                all(members[n].file_size==row[0] for n,row in exact_go.items()),
                "official public Go ZIP and its approved inventory differ")
    go_zip.seek(0)
    return exact_go,exact_modules,core.digest(raw_worker)


def _emit_modules(source_root,destination,rows,*,current):
    grouped={}
    for n,facts in rows.items():
        name=linker._leaf(n,modules=True)
        grouped.setdefault(name.parent,[]).append((name.name,facts))
    guard=custody.admin_owned_handle
    with core.windows_stage(source_root,directory_check=guard):
        for directory,leaves in sorted(grouped.items(),key=lambda x:x[0].as_posix()):
            src=source_root.joinpath(*directory.parts)
            dst=destination.joinpath(*directory.parts)
            with core.windows_stage(src,directory_check=guard,file_check=guard,borrow_files=True) as (_,held):
                for (name,(size,sha)) in leaves:
                    with held(name)() as opened:
                        require(os.fstat(opened.fileno()).st_size==size,"public source leaf extent changed")
                        _copy_checked(opened,size,sha,dst/name,current=current)


def measure_public_role4_source_metadata(*,review,read_raw,go_zip,go_inventory,module_inventory):
    """Read-only preparation for public materials; never a runtime authority."""
    worker=reviewed_inventory(read_raw)
    go,modules,worker_sha=_source_rows(review,worker,go_zip,go_inventory,module_inventory)
    return canonical(dict(schema="presense-role4-public-material-source-plan-v1",
        source=review.source,tree=review.tree,worker_inventory_sha256=worker_sha,
        go_toolchain_archive_sha256=review.go_toolchain_archive_sha256,
        go_toolchain_projection_sha256=review.go_toolchain_projection_sha256,
        dependencies_sha256=review.dependencies_sha256,go_exe_sha256=review.go_exe_sha256,
        go_version=review.go_version,go_files=len(go),module_files=len(modules),
        python_original_available=False))


def assemble_public_role4_input_carrier(*,review,read_raw,role4_inputs,held_python_zip,python_distribution_sha256,
                                        python_inventory,output,current):
    """Create fresh exact direct artifact staging. Candidate bytes only.

    The caller supplies an authenticated same-run original, held original
    Git source resolver, and reviewed official public Python source custody.
    The generated assets digest is output for later independent review, not
    an input authorization (and is never a signing credential).
    """
    require(os.name=="nt" and callable(current) and current() is True and
            output.name==NAME and output.is_absolute() and output.parent.resolve(strict=True)==output.parent
            and not output.exists() and role4_inputs.is_absolute()
            and role4_inputs.resolve(strict=True)==role4_inputs and
            not output.is_relative_to(role4_inputs) and not role4_inputs.is_relative_to(output),
            "exact protected public Role4 data producer scope and fresh output required")
    require(python_distribution_sha256==PUBLIC_PYTHON_EMBED_SHA256 and
            measure_public_python_embed(held_python_zip,python_distribution_sha256,current=current)==python_inventory,
            "exact independently reviewed held official embeddable archive required")
    python_inventory_sha256=core.digest(python_inventory)
    python=_rows(python_inventory,python_inventory_sha256,"role4-python")
    raw_worker=reviewed_inventory(read_raw)
    with ExitStack() as stack:
        stack.enter_context(core.windows_stage(role4_inputs,directory_check=custody.admin_owned_handle))
        _,held=stack.enter_context(core.windows_stage(role4_inputs/"approval",
                                     directory_check=custody.admin_owned_handle,file_check=custody.admin_owned_handle))
        go_raw=custody.plain_read(held,"toolchain-inventory.json",linker.MANIFEST_MAX)
        mod_raw=custody.plain_read(held,"modules-inventory.json",linker.MANIFEST_MAX)
        go_zip=held("go-toolchain.zip")
        _,modules,worker_sha=_source_rows(review,raw_worker,go_zip,go_raw,mod_raw)
        require(current() is True,"approved original public data scope ended")
        policy=canonical(dict(schema="presense-hosted-role4-worker-assets-v1",source=review.source,tree=review.tree,
                         review_run=review.run,worker_inventory_sha256=worker_sha,
                         python_inventory_sha256=python_inventory_sha256,python_sha256=python["python.exe"][1]))
        output.mkdir()
        require(extract_public_python_embed(held_python_zip,python_distribution_sha256,python_inventory,
                    output/"python",current=current)==python,"held embeddable Python changed at emission")
        _emit_modules(role4_inputs/"modules",output/"modules",modules,current=current)
        _copy_checked(go_zip,os.fstat(go_zip.fileno()).st_size,review.go_toolchain_archive_sha256,
                      output/"go-toolchain.zip",current=current)
        for n,raw in ((ASSETS,policy),(WORKER_INVENTORY,raw_worker),(PYTHON_INVENTORY,python_inventory),
                      ("toolchain-inventory.json",go_raw),("modules-inventory.json",mod_raw)):
            require(current() is True,"public data producer expired before manifest publication")
            _copy_bytes(raw,output/n)
        here={x.name for x in output.iterdir()}
        require(current() is True and here=={ASSETS,WORKER_INVENTORY,PYTHON_INVENTORY,
            "toolchain-inventory.json","modules-inventory.json","go-toolchain.zip","python","modules"},
            "exact original public carrier output differs")
        return PublicCarrierMeasurement(output,core.digest(policy),worker_sha,
                                        python_inventory_sha256,python["python.exe"][1])
