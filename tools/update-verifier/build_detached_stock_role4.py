"""Compile the reviewed detached stock Role 4 PE; no signing, use, or publication."""
from collections import defaultdict
from contextlib import ExitStack, contextmanager
from dataclasses import dataclass
import ctypes
import hashlib
from io import BytesIO
import json
import os
from pathlib import Path, PurePosixPath
import re
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory
import time

from stock_role4_link_review import ReviewedLink, canonical, observe_link, pin, require, unique
from stock_same_run_native_provider import exact_original_job_handles

sys.path.insert(0,str(Path(__file__).resolve().parent.parent/"managed-update"))
import package_reviewed_windows_pair as custody
import package_windows as core
from held_product_projection import CAP as PROJECTION_CAP, DEVICE, go_module_fixture, hold_projection
from reviewed_product_build_inputs import current_runner_sid

ARCHIVE_PREFIX="tools/update-verifier/"
SOURCE_MAX=32*1024**2
MANIFEST_MAX=16*1024**2
ROLE4="pressense-update-verifier-stock-role4.exe"


def _source_files(raw,source):
    with tarfile.open(fileobj=BytesIO(raw),mode="r:") as tar:
        require(tar.pax_headers.get("comment")==source,"archive is not the approved Git source")
        rows=tar.getmembers()
        require(2<=len(rows)<=800,"unexpected Role 4 source inventory")
        seen=set()
        files={}
        for entry in rows:
            if entry.isdir():
                continue
            require(entry.isreg() and entry.name.startswith(ARCHIVE_PREFIX) and 0<=entry.size<=SOURCE_MAX,
                    "unexpected archived Role 4 input")
            name=entry.name[len(ARCHIVE_PREFIX):]
            _leaf(name)
            require(name.casefold() not in seen,"duplicate archived Role 4 input")
            seen.add(name.casefold())
            data=tar.extractfile(entry).read(entry.size+1)
            require(len(data)==entry.size,"truncated Role 4 source member")
            files[name]=data
        require({"go.mod","go.sum","main.go","initial_alpha_commission.go"}<=set(files),"incomplete reviewed Go module")
        return files


def stage_exact_source(raw,destination,source):
    """Materializer may use this inside its separately protected namespace."""
    for name,data in _source_files(raw,source).items():
        path=destination.joinpath(*_leaf(name).parts)
        path.parent.mkdir(parents=True,exist_ok=True)
        with path.open("xb") as f:
            f.write(data)


def _same_run_source_inventory(raw):
    m=json.loads(raw,object_pairs_hook=unique)
    require(type(m) is dict and set(m)=={"schema","module_tree_origin","files"} and raw==canonical(m)
            and m["schema"]=="presense-stock-role4-module-v1"
            and m["module_tree_origin"]=="8caf304abbdb110a5c15e58b17b4d65c45958371"
            and type(m["files"]) is dict and len(m["files"])==45,"wrong same-run reviewed V module manifest")
    for leaf,row in m["files"].items():
        require(re.fullmatch(r"[a-z0-9_]+[.]go|go[.](?:mod|sum)",leaf) is not None
                and type(row) is list and len(row)==3 and type(row[0]) is int and 0<row[0]<=SOURCE_MAX
                and pin(row[1],64) and pin(row[2],40),"invalid same-run V leaf")
    require({"go.mod","go.sum","main.go","initial_alpha_commission.go"}<=set(m["files"]),
            "missing exact same-run V root files")
    return m["files"]


def same_run_archive(reader,manifest,source):
    """Produce deterministic source only; caller holds immutable original files."""
    rows=_same_run_source_inventory(manifest)
    require(pin(source,40),"same-run source commit not identified")
    out=BytesIO()
    with tarfile.open(fileobj=out,mode="w",format=tarfile.PAX_FORMAT,pax_headers={"comment":source}) as tar:
        for leaf,(length,digest,oid) in sorted(rows.items()):
            data=reader(leaf,length)
            blob=hashlib.sha1(f"blob {len(data)}\0".encode()+data).hexdigest()
            require(type(data) is bytes and (len(data),core.digest(data),blob)==(length,digest,oid),
                    "same-run V leaf differs from reviewed raw Git bytes")
            entry=tarfile.TarInfo(ARCHIVE_PREFIX+leaf)
            entry.size=length
            entry.mode=0o644
            tar.addfile(entry,BytesIO(data))
    return out.getvalue()


def _verified_source_inventory(files,approved):
    require(core.digest(files["go.mod"])==approved.go_mod_sha256 and core.digest(files["go.sum"])==approved.go_sum_sha256,
            "reviewed stock Go module locks differ")
    return canonical(dict(schema="presense-role4-go-inputs-v1",kind="verifier-src",
                          files={n:[len(data),core.digest(data)] for n,data in files.items()}))


def _leaf(name,*,modules=False):
    p=PurePosixPath(name)
    require(0<len(name)<=340 and p.as_posix()==name and not p.is_absolute() and
            (modules and go_module_fixture(name) or
             all(re.fullmatch(r"(?:[A-Za-z0-9_. +@-]|![a-z]){1,140}",x) and x not in {".",".."} and x[0]!=" " and x[-1] not in ". "
                 and not DEVICE.fullmatch(x) for x in p.parts)),"unsafe Role 4 input path")
    return p


def _inventory(raw,expected,kind):
    o=json.loads(raw,object_pairs_hook=unique)
    require(type(o) is dict and set(o)=={"schema","kind","files"} and raw==canonical(o)
            and core.digest(raw)==expected and o["schema"]=="presense-role4-go-inputs-v1" and o["kind"]==kind
            and type(o["files"]) is dict and 0<len(o["files"])<=50000,"wrong reviewed Role 4 input inventory")
    folded={}
    dirs=defaultdict(dict)
    for name,row in o["files"].items():
        rel=_leaf(name,modules=kind=="modules")
        require(type(row) is list and len(row)==2 and type(row[0]) is int and 0<=row[0]<=512*1024**2
                and pin(row[1],64),"wrong reviewed Go input leaf")
        for member in (rel,*tuple(x for x in rel.parents if x.parts)):
            key=member.as_posix()
            require(key.casefold() not in folded or folded[key.casefold()]==key,"aliased Role 4 input path")
            folded[key.casefold()]=key
            here=dirs[member.parent]
            marker=row if member==rel else None
            require(member.name not in here or here[member.name]==marker,"conflicting Role 4 input path")
            here[member.name]=marker
    return dirs


def _hold_tree(stack,root,raw,expected,kind):
    dirs=_inventory(raw,expected,kind)
    facts=[]
    admin=custody.admin_owned_handle
    for parts,leaves in dirs.items():
        listing,read=stack.enter_context(core.windows_stage(root.joinpath(*parts.parts),directory_check=admin,
                      file_check=admin,borrow_files=True))
        require(set(listing())==set(leaves),"Role 4 input directory changed")
        facts.append((listing,frozenset(leaves)))
        for name,row in leaves.items():
            if row is not None:
                with read(name)() as image:
                    require(os.fstat(image.fileno()).st_size==row[0] and core.sample(image,row[0])[:2]==tuple(row),
                            "Role 4 reviewed Go input bytes differ")
    return facts


def _safe_env(toolchain,modules,scratch):
    getwin=ctypes.WinDLL("kernel32",use_last_error=True).GetWindowsDirectoryW
    buf=ctypes.create_unicode_buffer(32768)
    require(0<getwin(buf,len(buf))<len(buf),"Windows system root unavailable")
    win=Path(buf.value)
    require(win.is_absolute(),"wrong Windows system root")
    return dict(SystemRoot=str(win),WINDIR=str(win),PATH=str(win/"System32"),TEMP=str(scratch),TMP=str(scratch),
                GOROOT=str(toolchain),GOMODCACHE=str(modules),GOCACHE=str(scratch/"build-cache"),GOPATH=str(scratch/"gopath"),
                GOFLAGS="",GOENV="off",GOPROXY="off",GOSUMDB="off",GOWORK="off",GOTOOLCHAIN="local",
                GOOS="windows",GOARCH="amd64",GOAMD64="v1",CGO_ENABLED="0")



def _checked_windows_file(path):
    from contextlib import contextmanager
    from ctypes import wintypes as w
    import msvcrt

    @contextmanager
    def acquire():
        k=ctypes.WinDLL("kernel32",use_last_error=True)
        create=k.CreateFileW
        create.argtypes=(w.LPCWSTR,w.DWORD,w.DWORD,w.LPVOID,w.DWORD,w.DWORD,w.HANDLE)
        create.restype=w.HANDLE
        close=k.CloseHandle
        close.argtypes=(w.HANDLE,)
        close.restype=w.BOOL
        getname=k.GetFinalPathNameByHandleW
        getname.argtypes=(w.HANDLE,w.LPWSTR,w.DWORD,w.DWORD)
        getname.restype=w.DWORD
        info=k.GetFileInformationByHandleEx
        info.argtypes=(w.HANDLE,ctypes.c_int,w.LPVOID,w.DWORD)
        info.restype=w.BOOL
        set_info=k.SetFileInformationByHandle
        set_info.argtypes=(w.HANDLE,ctypes.c_int,w.LPVOID,w.DWORD)
        set_info.restype=w.BOOL
        raw=create(str(path),0x80010000,1,None,3,0x00200000,None) # GENERIC_READ|DELETE, share read only.
        if not raw or raw==ctypes.c_void_p(-1).value:
            raise ctypes.WinError(ctypes.get_last_error())
        try:
            attrs=(w.DWORD*2)()
            require(info(raw,9,ctypes.byref(attrs),ctypes.sizeof(attrs)) and not attrs[0]&0x410,
                    "not a regular non-reparse output")
            def is_named(wanted):
                buf=ctypes.create_unicode_buffer(32768)
                n=getname(raw,buf,len(buf),0)
                prefix=chr(92)*2+"?"+chr(92)
                return 0<n<len(buf) and buf.value.casefold()==(prefix+str(wanted)).casefold()
            require(is_named(path),"wrong original output inode")
            fd=msvcrt.open_osfhandle(raw,os.O_RDONLY|os.O_BINARY)
        except BaseException:
            close(raw)
            raise
        with os.fdopen(fd,"rb") as image:
            require(os.fstat(image.fileno()).st_nlink==1,"hardlinked output")
            def rename_to(wanted):
                name=str(wanted).encode("utf-16-le")
                class Rename(ctypes.Structure):
                    _fields_=[("Flags",w.DWORD),("RootDirectory",w.HANDLE),("FileNameLength",w.DWORD),
                              ("FileName",ctypes.c_ubyte*(len(name)+2))]
                packet=Rename()
                packet.FileNameLength=len(name)
                packet.FileName[:len(name)]=name
                if not set_info(raw,3,ctypes.byref(packet),ctypes.sizeof(packet)):
                    raise ctypes.WinError(ctypes.get_last_error())
                require(is_named(wanted) and os.fstat(image.fileno()).st_nlink==1,"output rename was not exact")
            yield image,rename_to
    return acquire()

def _run_exact_role4(compiled, src, go, modules, scratch, original, current, remaining, native_child=None,
                     *,hosted_original=False):
    env=_safe_env(go,modules,scratch)

    def invoke(args,bound):
        sampled=time.monotonic_ns()
        seconds=remaining()
        if bound is not None:
            seconds=min(bound,seconds)
        require(seconds>0,"original Role 4 build expired")
        argv=[str(go/"bin/go.exe"),*args]
        if native_child is None:
            data=subprocess.run(argv,cwd=src,env=env,check=True,timeout=seconds,
                                stdout=subprocess.PIPE,stderr=subprocess.PIPE).stdout
        else:
            # Callback/Win32 setup time cannot be added back to the original budget.
            data=native_child(argv,cwd=src,env=env,scratch=scratch,
                              deadline_ns=sampled+int(seconds*10**9))
        remaining()
        return data

    current()
    require(invoke(("version",),15).decode("ascii").strip()=="go version "+original.go_version,
            "wrong held Go runtime version/target")
    invoke(("mod","verify"),120)
    current()
    require(not compiled.exists(),"fresh exact Role 4 output is required")
    flags="-s -w -X main.protectedAlphaCommissionCommit="+original.source
    require(not hosted_original or native_child is not None,"hosted build needs its exact native containment")
    invoke(("build","-mod=readonly","-trimpath","-buildvcs=false","-ldflags",flags,"-o",str(compiled),"."),
           None if hosted_original else 180)
    current()


def projected_role4_inputs(projected,product_map,original):
    """Relate the full independently held product projection to the exact Role 4 approval."""
    source_prefix="source/tools/update-verifier/"
    def read(name,cap):
        require(name in projected,"exact projected Role 4 source leaf absent")
        with projected[name]() as f:
            return f.read(cap+1)
    prefix=source_prefix+"stock-role4-module-inventory.json"
    manifest=read(prefix,16*1024)
    require(len(manifest)<=16*1024,"oversize fixed Role 4 source inventory")
    names=_same_run_source_inventory(manifest)
    require({n[len(source_prefix):] for n in projected
             if n.startswith(source_prefix) and n.endswith((".go","/go.mod","/go.sum"))}
            ==set(names),"the projected Go package contains unapproved role sources")
    archive=same_run_archive(lambda leaf,cap:read(source_prefix+leaf,cap),manifest,original.source)
    require(core.digest(archive)==original.verifier_archive_sha256,"reviewed projected Role 4 source differs")
    _verified_source_inventory(_source_files(archive,original.source),original)
    for root,kind,approved in (("go","go",original.go_toolchain_projection_sha256),
                               ("go-mod-cache","modules",original.dependencies_sha256)):
        key=root+"/"
        leaves={name[len(key):]:row for name,row in product_map.items() if name.startswith(key)}
        require(bool(leaves) and {key+name for name in leaves}=={name for name in projected if name.startswith(key)},
                "incomplete physically held Role 4 tool projection")
        raw=canonical(dict(schema="presense-role4-go-inputs-v1",kind=kind,files=leaves))
        _inventory(raw,approved,kind)
    return archive


def build_projected_once(read,*,run,kickoff,source,tree,root,work,policy_files,
                         projection_sha256,original_job_current,remaining,native_child=None):
    """Consume the exact Role 4 original using the real held product projection.

    The trusted original retains its already protected policy files, dedicated
    Job/cancellation and output namespace throughout. The authenticated official
    reader is that original's read-only interface, not compiler subprocess
    environment or caller-supplied response bytes.
    """
    first_wall,first_mono=time.time_ns(),time.monotonic_ns()
    require(os.name=="nt" and callable(native_child) and original_job_current(),
            "approved isolated Role 4 original required")
    original=observe_link(read,run=run,kickoff=kickoff,source=source,clock=time.time)
    require((original.source,original.tree,original.verifier_source)==(source,tree,source),
            "projected Role 4 source must be independently approved as the exact original C")
    output=work/ROLE4
    require(all(p.is_absolute() and p.resolve(strict=True)==p for p in (root,work))
            and not work.is_relative_to(root) and not root.is_relative_to(work)
            and not output.exists(),"fresh disjoint stock role namespace required")
    def limited():
        require(original_job_current(),"original isolated Role 4 work Job no longer current")
        now,mono=time.time_ns(),time.monotonic_ns()
        custody.require_window(first_wall,first_mono,first_wall,first_mono,original.expires,now,mono)
        return min(remaining(),(original.expires*10**9-now)/10**9,
                   (original.expires*10**9-first_wall-(mono-first_mono))/10**9)
    def current():
        require(limited()>0 and observe_link(read,run=run,kickoff=kickoff,source=source,clock=time.time)==original
                and limited()>0,"original detached Role 4 approval changed")
    # Never accept a detached mapping of opened files: the existing projection
    # validator controls the exact executable path, GOROOT, GOMODCACHE and cwd.
    with (hold_projection(root,policy_files,projection_sha256,source,tree,stock_go=True) as projected,
          core.windows_stage(work,directory_check=custody.admin_owned_handle,file_check=custody.admin_owned_handle)):
        raw=custody.plain_read(policy_files,"compiler-projection.json",PROJECTION_CAP)
        require(core.digest(raw)==projection_sha256,"original stock projection changed")
        product_map=json.loads(raw,object_pairs_hook=unique)["files"]
        projected_role4_inputs(projected,product_map,original)
        with projected["go/bin/go.exe"]() as compiler:
            require(core.sample(policy_files("go-toolchain.zip"),512*1024**2)[1]==original.go_toolchain_archive_sha256,
                    "wrong separately approved held Go toolchain archive")
            core.validate_pe(compiler)
            require(core.sample(compiler,128*1024**2)[1]==original.go_exe_sha256,"wrong held Role 4 compiler")
            with TemporaryDirectory(prefix=".role4-",dir=work) as tmp:
                work_root=Path(tmp)
                binary=work_root/"stock.exe"
                _run_exact_role4(binary,root/"source/tools/update-verifier",root/"go",root/"go-mod-cache",
                                 work_root,original,current,limited,native_child)
                with (core.windows_stage(work_root),_checked_windows_file(binary) as (image,rename)):
                    core.validate_pe(image)
                    length,digest,_=core.sample(image,128*1024**2)
                    current()
                    rename(output)
                    require(limited()>0,"original Role 4 approval expired during output hold")
    return output,dict(protocol="stock-role4-detached-build-v1",commissioner_source=source,verifier_source=source,
                       approval_sha256=original.plan_sha256,sha256=digest,size=length)


def build_once(read,*,run,kickoff,source,root,output,held_runner_sid):
    with _link_original(read,run=run,kickoff=kickoff,source=source,root=root,output=output,
                        held_runner_sid=held_runner_sid,outer_remaining=None) as (_,report):
        return report


@dataclass(frozen=True)
class HeldRole4CandidateJob:
    """Borrowed real query-only handles; the separate original owner keeps the master Job."""
    job: int
    cancel: int
    monotonic_cutoff_ns: int

    def remaining(self):
        left=self.monotonic_cutoff_ns-time.monotonic_ns()
        require(0<left<=3600*10**9 and exact_original_job_handles(self.job,self.cancel),
                "original candidate Job/cancel scope is not current")
        return left/10**9


@contextmanager
def hold_candidate_measurement(read,*,run,kickoff,source,root,work,held_runner_sid,original_job,current_original,
                               native_child=None,read_review=None):
    """First link only: no expected output digest, no export, no role admission.

    The existing detached review is the independently approved compiler intent.
    The separate original Windows parent owns an isolated child Job and the
    protected local source/Go inputs; its independent current_original interface
    must bind that very Job and cancellation object to the observed detached review. This yields the measured PE read-only
    only while the caller retains that original, plus bounded candidate metadata.
    A normal shell, candidate receipt or uncommissioned caller cannot authorize it.
    """
    require(os.name=="nt" and type(original_job) is HeldRole4CandidateJob and callable(current_original)
            and callable(native_child),
            "approved original native candidate Job required")
    original_job.remaining()
    require(work.is_absolute() and work.resolve(strict=True)==work and root.is_absolute()
            and not work.is_relative_to(root) and not root.is_relative_to(work),
            "prepare a fresh separate native candidate work root")
    with _link_original(read,run=run,kickoff=kickoff,source=source,root=root,output=work/ROLE4,
                        held_runner_sid=held_runner_sid,outer_remaining=original_job.remaining,
                        bind_original=lambda observed:current_original(observed,original_job),native_child=native_child,
                        read_review=read_review) as (image,report):
        require(image is not None,"exact linked candidate image was not retained")
        measurement=canonical(dict(schema="presense-detached-stock-role4-candidate-v1",
            repo_id=1480203745,review_run=run,source=report["commissioner_source"],
            verifier_source=report["verifier_source"],review_sha256=report["approval_sha256"],
            bytes=report["size"],sha256=report["sha256"],admission=False))
        original_job.remaining()
        yield image,measurement
        require(core.sample(image,128*1024**2)[:2]==(report["size"],report["sha256"]),
                "Role 4 candidate changed while retained")
        original_job.remaining()


@contextmanager
def _link_original(read,*,run,kickoff,source,root,output,held_runner_sid,outer_remaining,bind_original=None,
                   native_child=None,read_review=None):
    """Link only after the exact historical owner approval and local physical input custody.

    The reviewed protected caller owns this fresh NTFS namespace and private runner/job;
    this has no CLI policy hydrator and does not itself make an output eligible.
    """
    require(os.name=="nt","protected Role 4 build requires Windows")
    first_wall,first_mono=time.time_ns(),time.monotonic_ns()
    clock=time.time
    if outer_remaining is not None:
        outer_remaining()
    require(read_review is None or read is None and outer_remaining is not None and callable(read_review),
            "isolated Role4 review reader is only available to the retained original")
    def observed():
        return (read_review() if read_review is not None
                else observe_link(read,run=run,kickoff=kickoff,source=source,clock=clock))
    original=observed()
    if read_review is not None:
        require(type(original) is ReviewedLink and (original.run,original.source)==(run,source)
                and type(original.expires) is int and first_wall//10**9<original.expires<=first_wall//10**9+3600,
                "isolated Role4 review reply differs from the original")
    require(outer_remaining is None or callable(bind_original) and bind_original(original) is True,
            "native candidate Job belongs to a different detached approval")
    expires=original.expires
    root,output=map(Path,(root,output))
    require(root.is_absolute() and root.resolve(strict=True)==root and output.is_absolute()
            and output.parent.resolve(strict=True)==output.parent and output.name==ROLE4
            and not output.exists() and not output.parent.is_relative_to(root) and not root.is_relative_to(output.parent),
            "fresh disjoint Role 4 build output required")
    admin=custody.admin_owned_handle
    require(type(held_runner_sid) is str and current_runner_sid()==held_runner_sid,"not the approved private Windows runner")
    def writable(handle):
        custody.admin_owned_handle(handle,held_runner_sid)
    def remain():
        now,mono=time.time_ns(),time.monotonic_ns()
        custody.require_window(first_wall,first_mono,first_wall,first_mono,expires,now,mono)
        own=min(expires*10**9-now,expires*10**9-first_wall-(mono-first_mono))/10**9
        return own if outer_remaining is None else min(own,outer_remaining())
    def current():
        require(observed()==original and (outer_remaining is None or bind_original(original) is True),
                "original detached Role 4 approval or native candidate custody changed")
        remain()
    with ExitStack() as h:
        work_names,_=h.enter_context(core.windows_stage(output.parent,directory_check=writable,file_check=writable))
        if outer_remaining is not None:
            require(not work_names(),"protected candidate work root must be empty before first effect")
        listing,files=h.enter_context(core.windows_stage(root/"approval",directory_check=admin,file_check=admin))
        # Two explicit modes are selected by the independently approved identity,
        # never by the presence or absence of an input file.
        same=original.verifier_source==original.source
        source_leaf="stock-role4-module-inventory.json" if same else "verifier-source.tar"
        leaves={source_leaf,"go-toolchain.zip","toolchain-inventory.json","modules-inventory.json"}
        require(set(listing())==leaves,"wrong Role 4 trusted input layout")
        src=root/"verifier-src"
        if same:
            metadata=custody.plain_read(files,source_leaf,16*1024)
            names,source_files=h.enter_context(core.windows_stage(src,directory_check=admin,file_check=admin))
            require(set(names())==set(_same_run_source_inventory(metadata)),"same-run V source inventory differs")
            archive=same_run_archive(lambda leaf,cap:custody.plain_read(source_files,leaf,cap),metadata,original.source)
        else:
            archive=custody.plain_read(files,source_leaf,SOURCE_MAX)
        require(core.digest(archive)==original.verifier_archive_sha256,"reviewed Role 4 source differs")
        gozip=files("go-toolchain.zip")
        require(core.sample(gozip,512*1024**2)[1]==original.go_toolchain_archive_sha256,"wrong Go toolchain archive")
        go,modules=root/"go",root/"modules"
        facts=_hold_tree(h,go,custody.plain_read(files,"toolchain-inventory.json",MANIFEST_MAX),
                         original.go_toolchain_projection_sha256,"go")
        facts+=_hold_tree(h,modules,custody.plain_read(files,"modules-inventory.json",MANIFEST_MAX),
                          original.dependencies_sha256,"modules")
        _,gofiles=h.enter_context(core.windows_stage(go/"bin",directory_check=admin,file_check=admin))
        compiler=gofiles("go.exe")
        core.validate_pe(compiler)
        require(core.sample(compiler,128*1024**2)[1]==original.go_exe_sha256,"wrong held Go compiler")
        # The compiler never reads project source from its writable workspace.
        # Compare the protected materialization to the exact immutable Git tar,
        # then retain all actual directories and files through the final move.
        source_manifest=_verified_source_inventory(_source_files(archive,original.verifier_source),original)
        facts+=_hold_tree(h,src,source_manifest,core.digest(source_manifest),"verifier-src")
        with TemporaryDirectory(prefix=".role4-",dir=output.parent) as tmp:
            scratch=Path(tmp)
            built=scratch/"stock.exe"
            _run_exact_role4(built,src,go,modules,scratch,original,current,remain,native_child,
                             hosted_original=read_review is not None)
            def measured(image):
                core.validate_pe(image)
                length,digest,_=core.sample(image,128*1024**2)
                require(set(listing())==leaves and all(set(list_names())==expected for list_names,expected in facts),
                        "reviewed compiler namespace changed")
                current()
                return dict(protocol="stock-role4-detached-build-v1",commissioner_source=original.source,
                            verifier_source=original.verifier_source,approval_sha256=original.plan_sha256,
                            sha256=digest,size=length)

            if outer_remaining is not None:
                # Direct read-only/no-write-delete hold of the one compiler-created
                # file. Candidate-only never renames, publishes or emits an approved role.
                with core.windows_stage(scratch) as (_,held):
                    image=held(built.name)
                    require(os.fstat(image.fileno()).st_nlink==1,"candidate Role 4 image is hardlinked")
                    report=measured(image)
                    image.seek(0)
                    yield image,report
                    current()
                return
            with core.windows_stage(scratch),_checked_windows_file(built) as (image,rename):
                report=measured(image)
                rename(output) # The actual retained measured inode, never a path-only rename.
                remain()
                yield None,report


if __name__=="__main__":
    raise SystemExit("Protected detached Role 4 original and input custody are not supplied.")
