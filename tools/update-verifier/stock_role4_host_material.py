
"""Fixed hosted Windows public-toolchain input preparation; never links or enrolls."""
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import subprocess
from threading import Event, Timer
from zipfile import ZipFile

import build_detached_stock_role4 as linker
import package_reviewed_windows_pair as custody
import package_windows as core
from hosted_owner_original import REPO, REPO_ID, pin, require, unique
from managed_alpha_solo_observer import api_path
from stock_hosted_role4_parent import ASSETS, WORKER_INVENTORY, PYTHON_INVENTORY, WORKER, assets
from stock_native_role4_candidate import BASE
from stock_role4_worker_inventory import reviewed_inventory

NAME="presense-role4-native-candidate-public-inputs"
OUTER_MAX=2*1024**3
TOTAL_MAX=3*1024**3
GO_MAX=512*1024**2
MAX_MEMBERS=110_000
MANIFESTS={ASSETS,WORKER_INVENTORY,PYTHON_INVENTORY,"toolchain-inventory.json","modules-inventory.json"}
FIXED=MANIFESTS|{"go-toolchain.zip"}

def _git_blob(raw):
    return hashlib.sha1(f"blob {len(raw)}\0".encode("ascii")+raw).hexdigest()

def _sid_protected(seal, path, root, *, directory=False, writable=False):
    require(path==root or path.is_relative_to(root),"native material escaped its approved root")
    seal(path,root,directory=directory,writable=writable)

def _rows(raw,sha,kind):
    linker._inventory(raw,sha,kind)
    data=json.loads(raw,object_pairs_hook=unique)["files"]
    require(type(data) is dict and sum(row[0] for row in data.values())<=TOTAL_MAX,
            "approved material inventory exceeds the total size bound")
    return data

def _plain_zip(zipper, *, prefix=""):
    found={}
    directories=set()
    seen=set()
    for row in zipper.infolist():
        name=row.filename
        require(name==row.orig_filename and (not prefix or name.startswith(prefix))
                and not row.flag_bits&1 and not row.external_attr&0x400,
                "unsafe material ZIP leaf")
        leaf=name[len(prefix):]
        if not leaf and row.is_dir():
            continue
        key=leaf.rstrip("/") if row.is_dir() else leaf
        require(key and not key.startswith("/") and "\\" not in key and "\0" not in key
                and not any(part in {"",".",".."} or ":" in part for part in key.split("/"))
                and key.casefold() not in seen,"duplicate or escaped material member")
        seen.add(key.casefold())
        mode=stat.S_IFMT(row.external_attr>>16)
        require(mode in ({0,stat.S_IFDIR} if row.is_dir() else {0,stat.S_IFREG})
                and 0<=row.file_size<=GO_MAX and len(seen)<=MAX_MEMBERS,
                "unexpected material member type or extent")
        if row.is_dir():
            require(row.file_size==0,"material directory has an unexpected payload")
            directories.add(key)
        else:
            require(not key.split("/")[-1].casefold().startswith("pressense") or not key.casefold().endswith(".exe"),
                    "a PresSense role image cannot enter the material carrier")
            found[key]=row
    parents=set()
    for name in found:
        while "/" in name:
            name=name.rsplit("/",1)[0]
            parents.add(name)
    require(found and sum(row.file_size for row in found.values())<=TOTAL_MAX and directories<=parents,
            "wrong material ZIP hierarchy or expanded size")
    return found

def _read_small(zipper, rows, leaf, limit):
    require(leaf in rows and 0<rows[leaf].file_size<=limit,"approved material document absent or oversized")
    with zipper.open(rows[leaf]) as file:
        raw=file.read(limit+1)
    require(len(raw)==rows[leaf].file_size,"material document extent changed")
    return raw

def _copy_checked(reader, size, sha, path, *, current, maximum=GO_MAX):
    require(pin(sha,64) and type(size) is int and 0<=size<=maximum and current() is True,
            "exact live material membership required")
    path.parent.mkdir(parents=True,exist_ok=True)
    digest=hashlib.sha256()
    remainder=size
    with path.open("xb") as out:
        while remainder:
            data=reader.read(min(1024*1024,remainder))
            require(data and len(data)<=remainder and current() is True,"material byte stream truncated or expired")
            digest.update(data)
            out.write(data)
            remainder-=len(data)
        require(not reader.read(1) and digest.hexdigest()==sha,"material digest or extent differs")
        out.flush()

def _copy_bytes(raw,path):
    path.parent.mkdir(parents=True,exist_ok=True)
    with path.open("xb") as out:
        out.write(raw)

def _checkout_raw(repo, official_tree, review):
    require(repo.is_absolute() and repo.resolve(strict=True)==repo,"canonical reviewed source checkout required")
    # Local object reads have no network/credential need. In particular, the
    # original job's GH_TOKEN belongs to GitHub readback, never ambient Git.
    clean={k:v for k,v in os.environ.items() if k.upper() in
           {"SYSTEMROOT","WINDIR","PATH","PATHEXT","TEMP","TMP","USERPROFILE"}}
    clean.update(GIT_CONFIG_NOSYSTEM="1",GIT_CONFIG_GLOBAL=os.devnull,GIT_NO_LAZY_FETCH="1",
                 GIT_TERMINAL_PROMPT="0",GIT_OPTIONAL_LOCKS="0")
    def git(*args):
        return subprocess.run(["git","-C",str(repo),*args],env=clean,check=True,
                              stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,timeout=15).stdout
    require(git("rev-parse","HEAD","HEAD^{tree}").decode("ascii").split()==[review.source,review.tree],
            "checkout not the exact protected original C")
    require(official_tree.get("sha")==review.tree and official_tree.get("truncated") is False
            and type(official_tree.get("tree")) is list,"official protected C tree unavailable")
    rows=official_tree["tree"]
    require(all(type(row) is dict and type(row.get("path")) is str for row in rows),"invalid official C tree")
    entries={x["path"]:x for x in rows}
    require(len(entries)==len(rows),"ambiguous official C tree")
    def read(path,limit):
        row=entries.get(path,{})
        oid,size=row.get("sha"),row.get("size")
        require(row.get("type")=="blob" and row.get("mode") in {"100644","100755"}
                and pin(oid,40) and type(size) is int and 0<size<=limit,"exact immutable C source leaf absent")
        raw=git("cat-file","blob",oid)
        require(len(raw)==size and _git_blob(raw)==oid,"raw C Git blob does not match official object")
        return raw
    return read

def _checked_payload(outer,mount,review,assets_sha,git_read,current):
    with ZipFile(outer) as z:
        rows=_plain_zip(z)
        manifests={n:_read_small(z,rows,n,linker.MANIFEST_MAX if n!=ASSETS else 8192) for n in MANIFESTS}
        received=assets(manifests[ASSETS],assets_sha,review)
        worker=_rows(manifests[WORKER_INVENTORY],received["worker_inventory_sha256"],"role4-worker")
        python=_rows(manifests[PYTHON_INVENTORY],received["python_inventory_sha256"],"role4-python")
        go=_rows(manifests["toolchain-inventory.json"],review.go_toolchain_projection_sha256,"go")
        modules=_rows(manifests["modules-inventory.json"],review.dependencies_sha256,"modules")
        require(reviewed_inventory(git_read)==manifests[WORKER_INVENTORY],
                "reviewed worker closure does not match exact protected C source objects")
        require("python.exe" in python and python["python.exe"][1]==received["python_sha256"]
                and "bin/go.exe" in go and go["bin/go.exe"][1]==review.go_exe_sha256,
                "public portable toolchain identities differ")
        require(set(rows)==FIXED|{"python/"+x for x in python}|{"modules/"+x for x in modules},
                "unexpected carrier files or unapproved embedded role images")
        scope,inputs=mount/"host-approval",mount/"role4-inputs"
        for n,raw in manifests.items():
            _copy_bytes(raw,(scope if n in {ASSETS,WORKER_INVENTORY,PYTHON_INVENTORY} else inputs/"approval")/n)
        for folder,table in (("python",python),("modules",modules)):
            root=mount/"python" if folder=="python" else inputs/"modules"
            for name,(length,sha) in sorted(table.items()):
                row=rows[folder+"/"+name]
                require(row.file_size==length,"public dependency leaf extent differs")
                with z.open(row) as payload:
                    _copy_checked(payload,length,sha,root.joinpath(*linker._leaf(name,modules=folder=="modules").parts),current=current)
        # Enforce the same isolated portable Python resolution *before* that
        # interpreter is launched as the parent or worker.
        config_names=[n for n in python if n.endswith("._pth")]
        require(len(config_names)==1 and "/" not in config_names[0],"portable Python path configuration absent")
        raw=_read_small(z,rows,"python/"+config_names[0],1024)
        config=raw.decode("ascii").splitlines()
        require(config and len(config)==len(set(config)) and
                set(config)<={".","Lib","DLLs","python312.zip"} and
                ({"Lib","python312.zip"}&set(config)),"portable Python import path is not isolated")
        with (mount/"python/python.exe").open("rb") as image:
            core.validate_pe(image)
        archive=inputs/"approval/go-toolchain.zip"
        with z.open(rows["go-toolchain.zip"]) as payload:
            _copy_checked(payload,rows["go-toolchain.zip"].file_size,review.go_toolchain_archive_sha256,archive,current=current)

    require(re.fullmatch(r"go[0-9]+\.[0-9]+\.[0-9]+ windows/amd64",review.go_version),
            "wrong approved public Windows Go version")
    prefix="golang.org/toolchain@v0.0.1-"+review.go_version.split()[0]+".windows-amd64/"
    with ZipFile(archive) as public_go:
        rows=_plain_zip(public_go,prefix=prefix)
        require(set(rows)==set(go),"official Go archive differs from its approved expanded inventory")
        for name,(length,sha) in sorted(go.items()):
            require(rows[name].file_size==length,"official Go archive extent differs")
            with public_go.open(rows[name]) as leaf:
                _copy_checked(leaf,length,sha,inputs/"go"/name,current=current)

    # Exact in-C raw Git source bytes, never runnable code from the carrier.
    want=git_read("tools/update-verifier/stock-role4-module-inventory.json",16*1024)
    role4=linker._same_run_source_inventory(want)
    require(review.verifier_source==review.source,"same-run role4 source must be from exact C")
    def get_v(name,limit):
        return git_read("tools/update-verifier/"+name,limit)
    with ThreadPoolExecutor(max_workers=4) as pool:
        result=tuple(pool.map(lambda item:(item[0],get_v(item[0],item[1][0])),sorted(role4.items())))
    v=dict(result)
    rebuilt=linker.same_run_archive(lambda name,cap:v[name],want,review.source)
    require(core.digest(rebuilt)==review.verifier_archive_sha256 and
            core.digest(v["go.mod"])==review.go_mod_sha256 and core.digest(v["go.sum"])==review.go_sum_sha256,
            "exact C Role4 source and lock approval do not agree")
    _copy_bytes(want,inputs/"approval/stock-role4-module-inventory.json")
    for name,data in result:
        _copy_bytes(data,inputs/"verifier-src"/name)
    def worker_leaf(row):
        name,(length,sha)=row
        body=git_read(name,length)
        require(len(body)==length and core.digest(body)==sha,"approved worker raw C object differs")
        return name,body
    with ThreadPoolExecutor(max_workers=4) as pool:
        for name,body in pool.map(worker_leaf,sorted(worker.items())):
            _copy_bytes(body,mount/"worker"/name)
    require(current() is True,"original hosted material preparation expired")

def _observe_artifact(read, pins):
    require(all(type(x) is int and 0<x<10**16 for x in (pins.run,pins.workflow,pins.artifact))
            and pin(pins.source,40) and pin(pins.blob,40) and pin(pins.outer_sha256,64)
            and type(pins.path) is str and re.fullmatch(r"[.]github/workflows/[a-z0-9-]+[.]ya?ml",pins.path),
            "exact independently reviewed material origin required")
    run=read.json(api_path(f"/actions/runs/{pins.run}/attempts/1"))
    workflow=read.json(api_path(f"/actions/workflows/{pins.workflow}"))
    blob=read.json(api_path(f"/contents/{pins.path}?ref={pins.source}"))
    require(pin(pins.source,40) and pin(pins.blob,40) and pin(pins.outer_sha256,64)
            and run.get("id")==pins.run and run.get("run_attempt")==1 and run.get("workflow_id")==pins.workflow
            and run.get("status")=="completed" and run.get("conclusion")=="success"
            and run.get("path") in {pins.path,pins.path+"@main"} and run.get("head_sha")==pins.source
            and run.get("head_branch")=="main"
            and all((run.get(name) or {}).get("id")==REPO_ID for name in ("repository","head_repository"))
            and workflow.get("id")==pins.workflow and workflow.get("path")==pins.path
            and blob.get("path")==pins.path and blob.get("type")=="file" and blob.get("sha")==pins.blob,
            "approved data-only input origin does not match actual GitHub material run")
    endpoint=api_path(f"/actions/artifacts/{pins.artifact}")
    observed=read.json(endpoint)
    window=observed.get("workflow_run") or {}
    require(observed.get("id")==pins.artifact and observed.get("name")==NAME and observed.get("expired") is False
            and observed.get("digest")=="sha256:"+pins.outer_sha256
            and type(observed.get("size_in_bytes")) is int and 0<observed["size_in_bytes"]<=OUTER_MAX
            and (window.get("id"),window.get("head_repository_id"),window.get("head_sha"),window.get("head_branch"))
            ==(pins.run,REPO_ID,pins.source,"main"),"input carrier is not the approved GitHub data artifact")
    return endpoint,observed

def _copy_github_outer(endpoint,pins,observed,env,destination,current,deadline):
    require(endpoint==api_path(f"/actions/artifacts/{pins.artifact}") and bool(env.get("GH_TOKEN")),
            "stream input must be from the exact reviewed GitHub artifact")
    allowed={k:v for k,v in env.items() if k.upper() in {
         "GH_TOKEN","SYSTEMROOT","WINDIR","PATH","PATHEXT","TEMP","TMP","USERPROFILE"}}
    allowed.update(GH_PROMPT_DISABLED="1",GH_NO_UPDATE_NOTIFIER="1")
    expired=Event()
    with subprocess.Popen(["gh","api","--hostname","github.com","--method","GET",
            "-H","X-GitHub-Api-Version: 2026-03-10",endpoint+"/zip"],env=allowed,
            stdout=subprocess.PIPE,stderr=subprocess.DEVNULL) as proc:
        def stop():
            expired.set()
            if proc.poll() is None:
                proc.kill()
        timer=Timer(min(180,deadline()),stop)
        timer.daemon=True
        timer.start()
        try:
            def live():
                return not expired.is_set() and current() is True
            # REST ZIP bytes and the downloaded single-file hash are checked before parsing.
            _copy_checked(proc.stdout,observed["size_in_bytes"],pins.outer_sha256,destination,current=live,maximum=OUTER_MAX)
            require(proc.wait(timeout=2)==0 and not expired.is_set(),"original GitHub material download failed")
        finally:
            timer.cancel()
            if proc.poll() is None:
                proc.kill()

def materialize_hosted_role4(read,env,repo,*,observe,seal,clock,time_ns,monotonic_ns):
    require(os.name=="nt","protected native material staging requires Windows")
    original=observe(read,env,clock)
    review,pins=original.review,original.material
    start_wall,start_mono=time_ns(),monotonic_ns()
    def remaining():
        wall,mono=time_ns(),monotonic_ns()
        custody.require_window(start_wall,start_mono,start_wall,start_mono,original.expires,wall,mono)
        return min(original.expires*10**9-wall,original.expires*10**9-start_wall-(mono-start_mono))/10**9
    def current():
        return remaining()>0
    endpoint,before=_observe_artifact(read,pins)
    official=read.json(api_path(f"/git/trees/{review.tree}?recursive=1"))
    git_read=_checkout_raw(repo,official,review)
    mount=BASE/str(review.run)
    require(type(review.run) is int and 0<review.run<10**16 and mount.parent==BASE and current(),
            "invalid fixed original native material mount")
    # The fixed ancestors are new original directories on a fresh hosted
    # guest, or must independently prove their existing protected custody.
    parent=BASE.parent
    if not parent.exists():
        require(current(),"original ended before its fixed parent could be created")
        parent.mkdir()
        _sid_protected(seal,parent,parent,directory=True,writable=True)
    with core.windows_stage(parent,directory_check=custody.admin_owned_handle):
        if not BASE.exists():
            require(current(),"original ended before its fixed base could be created")
            BASE.mkdir()
            _sid_protected(seal,BASE,BASE,directory=True,writable=True)
    with core.windows_stage(parent,directory_check=custody.admin_owned_handle), \
            core.windows_stage(BASE,directory_check=custody.admin_owned_handle):
        require(not mount.exists() and current(),"native material mount already used")
        mount.mkdir()
        _sid_protected(seal,mount,mount,directory=True,writable=True)
        carrier=mount/"original-public-inputs.zip"
        _copy_github_outer(endpoint,pins,before,env,carrier,current,remaining)
        require(_observe_artifact(read,pins)==(endpoint,before) and observe(read,env,clock)==original,
                "original material artifact or protected candidate approval changed")
        with core.windows_stage(mount,directory_check=custody.admin_owned_handle) as (_, files):
            held=files(carrier.name)
            require(core.sample(held,before["size_in_bytes"])[:2]==(before["size_in_bytes"],pins.outer_sha256),
                    "held material transport bytes changed")
            held.seek(0)
            _checked_payload(held,mount,review,original.assets_sha256,git_read,current)
        carrier.unlink()
        (mount/"role4-private-output").mkdir()
        for parent,dirs,files in os.walk(mount,topdown=False,followlinks=False):
            root=Path(parent)
            for name in sorted(files):
                require(current(),"original ended before file ACL sealing")
                _sid_protected(seal,root/name,mount)
            for name in sorted(dirs):
                path=root/name
                _sid_protected(seal,path,mount,directory=True,writable=path==mount/"role4-private-output")
        require(current() and {p.name for p in mount.iterdir()}==
                 {"host-approval","worker","python","role4-inputs","role4-private-output"}
                 and _observe_artifact(read,pins)==(endpoint,before) and observe(read,env,clock)==original and current(),
                "private material changed before final approved handoff")
        return mount
