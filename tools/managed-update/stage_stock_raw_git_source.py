"""Exact raw-Git source part of the protected stock compiler projection.

No public artifact, checkout/worktree filters, compiler, role, or authority is
accepted here. A separate original already pins the compiler projection,
supplies the bounded raw Git reader and owns the private destination namespace.
"""
import hashlib
import json
from pathlib import Path
import os

import held_product_projection as projection
import package_windows as core


def stage_approved_git_source(prepared,raw_projection,projection_sha,commit,tree,read_raw,current):
    """Create the held-preparation source tree and bounded raw policy objects, only once."""
    core.require(prepared.is_absolute() and prepared.resolve(strict=True)==prepared and prepared.is_dir()
                 and not any(prepared.iterdir()) and callable(read_raw) and callable(current)
                 and current() is True,"fresh independently held stock source preparation required")
    projection.inventory(raw_projection,projection_sha,commit,tree,stock_go=True)
    approved=json.loads(raw_projection,object_pairs_hook=core.unique)["files"]
    def require_current():
        core.require(current() is True,"original raw source preparation expired")

    base=prepared/"inputs"
    evidence=base/"approval"
    require_current()
    evidence.mkdir(parents=True)
    physical=base/"projection"
    require_current()
    (physical/"source").mkdir(parents=True)

    def metadata(kind,oid,cap):
        require_current()
        body=read_raw(kind,oid,cap)
        core.require(type(body) is bytes and 0<len(body)<=cap
                     and hashlib.sha1(f"{kind} {len(body)}\0".encode()+body).hexdigest()==oid,
                     "raw Git metadata differs from the original C object")
        filename="product-commit.object" if kind=="commit" else f"raw-tree-{oid}.object"
        path=evidence/filename
        require_current()
        try:
            with path.open("xb") as out:
                out.write(body)
        except FileExistsError:
            # Git may reference the same directory object at multiple names.
            with path.open("rb") as previous:
                core.require(previous.read(cap+1)==body,"reused raw Git tree differs from the original")
        return body

    def project_leaf(name,oid):
        # This receives only a safe literal descendant already walked inside the
        # exact raw tree by bind_source_tree, and binds to a separate SHA-256 plan.
        require_current()
        out=physical.joinpath(*name.split("/"))
        extent,pin=approved[name]
        raw=read_raw("blob",oid,extent)
        core.require(type(raw) is bytes and len(raw)==extent and core.digest(raw)==pin,
                     "raw Git material differs from the independent compiler projection")
        require_current()
        out.parent.mkdir(parents=True,exist_ok=True)
        require_current()
        with out.open("xb") as new:
            new.write(raw)
        require_current()
        return lambda:out.open("rb")

    obj=metadata("commit",commit,256*1024)
    projection.bind_source_tree(approved,obj,commit,tree,lambda oid:metadata("tree",oid,1024*1024),
                                None,project_from_git=project_leaf)
    require_current()
    # These bytes are not a grant: physical admin sealing and revalidation by
    # hold_projection remain mandatory before a compiled output may be used.
    with (evidence/"compiler-projection.json").open("xb") as out:
        out.write(raw_projection)
        out.flush()
        os.fsync(out.fileno())
    require_current()
    return base
