"""Ephemeral hosted input bootstrap; authenticate original GitHub archive before extraction."""
from functools import lru_cache
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import stat
import subprocess
import sys
import tempfile
from zipfile import ZipFile

sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"tools/managed-update"))
REPO="JediRhymeTrix/PresSense"
LIMIT=1800*1024*1024
ROWS=55000
ROOT=r"C:\PresSense-Hosted-Build-Only"
SHA=re.compile(r"[0-9a-f]{64}")
ID=re.compile(r"[1-9][0-9]{0,15}")
LEAVES={"approval","projection","role-kit","companions"}
COMPONENT=re.compile(r"[A-Za-z0-9_. +@-]{1,140}")
DEV=re.compile(r"(?i)(CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(?:\..*)?")


def require(ok,why):
    if not ok: raise ValueError(why)


def entry_paths(rows):
    paths,types={},{}
    require(0<len(rows)<=ROWS and sum(x.file_size for x in rows)<=LIMIT,"invalid archive cardinality")
    for x in rows:
        name=x.filename
        p=PurePosixPath(name)
        require(p.as_posix()==name and len(p.parts)>=2 and len(name)<=320 and p.parts[0] in LEAVES
                and all(COMPONENT.fullmatch(a) and a[0]!=" " and a[-1] not in ". "
                        and a.lower()!=".git" and not DEV.fullmatch(a) for a in p.parts)
                and not x.is_dir() and not x.flag_bits & 1 and
                stat.S_IFMT(x.external_attr>>16) in (0,stat.S_IFREG)
                and not x.external_attr & 0x400 and 0<=x.file_size<=1024**3,
                "unsafe input archive member")
        for node in (p,*p.parents[:-1]):
            key=node.as_posix().casefold()
            prior=paths.get(key)
            require(prior in (None,node) and (key not in types or types[key]==(node==p)),
                    "input archive alias or path/type overlap")
            paths[key],types[key]=node,node==p
        require(name not in types or paths[p.as_posix().casefold()]==p,"ambiguous archive member")
    require(len({x.filename.casefold() for x in rows})==len(rows),"duplicate archive input")
    require({PurePosixPath(x.filename).parts[0] for x in rows}==LEAVES,"incomplete original input archive")
    return sorted(rows,key=lambda x:x.filename)


def sha(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f,"sha256").hexdigest()



@lru_cache(maxsize=1)
def windows_acl_apis():
    import ctypes as c
    from ctypes import wintypes as w
    kernel=c.WinDLL("kernel32",use_last_error=True)
    adv=c.WinDLL("advapi32",use_last_error=True)
    def bind(lib, name, result, *params):
        api=getattr(lib,name); api.restype=result; api.argtypes=params
        return api
    create=bind(kernel,"CreateFileW",w.HANDLE,w.LPCWSTR,w.DWORD,w.DWORD,w.LPVOID,w.DWORD,w.DWORD,w.HANDLE)
    close=bind(kernel,"CloseHandle",w.BOOL,w.HANDLE)
    local_free=bind(kernel,"LocalFree",w.HLOCAL,w.HLOCAL)
    path_ref=bind(kernel,"GetFinalPathNameByHandleW",w.DWORD,w.HANDLE,w.LPWSTR,w.DWORD,w.DWORD)
    volume=bind(kernel,"GetVolumeInformationByHandleW",w.BOOL,w.HANDLE,w.LPWSTR,w.DWORD,w.LPVOID,w.LPVOID,
                w.LPVOID,w.LPWSTR,w.DWORD)
    attr=bind(kernel,"GetFileInformationByHandleEx",w.BOOL,w.HANDLE,c.c_int,w.LPVOID,w.DWORD)
    drive=bind(kernel,"GetDriveTypeW",w.UINT,w.LPCWSTR)
    dos=bind(kernel,"QueryDosDeviceW",w.DWORD,w.LPCWSTR,w.LPWSTR,w.DWORD)
    convert=bind(adv,"ConvertStringSecurityDescriptorToSecurityDescriptorW",w.BOOL,
                 w.LPCWSTR,w.DWORD,c.POINTER(w.LPVOID),c.POINTER(w.DWORD))
    owner_of=bind(adv,"GetSecurityDescriptorOwner",w.BOOL,w.LPVOID,c.POINTER(w.LPVOID),c.POINTER(w.BOOL))
    dacl_of=bind(adv,"GetSecurityDescriptorDacl",w.BOOL,w.LPVOID,c.POINTER(w.BOOL),
                c.POINTER(w.LPVOID),c.POINTER(w.BOOL))
    set_sec=bind(adv,"SetSecurityInfo",w.DWORD,w.HANDLE,c.c_int,w.DWORD,w.LPVOID,w.LPVOID,w.LPVOID,w.LPVOID)

    class Standard(c.Structure):
        _fields_=[("alloc",c.c_longlong),("end",c.c_longlong),("links",w.DWORD),
                  ("delete_pending",c.c_ubyte),("directory",c.c_ubyte)]
    mapping=c.create_unicode_buffer(1024)
    require(drive(path.anchor)==3 and dos(path.drive,mapping,len(mapping))
            and re.fullmatch(r"\\Device\\HarddiskVolume[0-9]+",mapping.value),"expected actual fixed Windows volume")
    want=0x80|0x20000|0x40000|0x80000  # READ_ATTRIBUTES/CONTROL, WRITE_DAC and WRITE_OWNER
    flags=0x00200000|(0x02000000 if directory else 0)
    handle=create(str(path),want,1,None,3,flags,None)
    require(handle is not None and handle!=c.c_void_p(-1).value,"cannot open original fixed-volume ACL handle")
    desc=w.LPVOID()
    try:
        fixed=c.create_unicode_buffer(32768)
        fs=c.create_unicode_buffer(32)
        data=Standard()
        attributes=(w.DWORD*2)()
        n=path_ref(handle,fixed,len(fixed),0)
        require(0<n<len(fixed) and fixed.value.casefold()==("\\\\?\\"+str(path)).casefold()
                and volume(handle,None,0,None,None,None,fs,len(fs)) and fs.value=="NTFS"
                and attr(handle,9,c.byref(attributes),c.sizeof(attributes)) and not attributes[0]&0x400
                and attr(handle,1,c.byref(data),c.sizeof(data)) and not data.delete_pending
                and bool(data.directory)==directory and (directory or data.links==1),
                "path is not an original nonaliased NTFS object")
        rights="FA" if writable else "0x1200A9"
        require(convert("O:BAD:P(A;;FA;;;SY)(A;;"+rights+";;;BA)",1,c.byref(desc),None),
                "cannot construct fixed build ACL")
        owner,dacl=w.LPVOID(),w.LPVOID()
        present,default=w.BOOL(),w.BOOL()
        require(owner_of(desc,c.byref(owner),c.byref(default)) and owner
                and dacl_of(desc,c.byref(present),c.byref(dacl),c.byref(default)) and present.value and dacl,
                "incomplete fixed build ACL")
        require(set_sec(handle,1,0x80000005,owner,None,dacl,None)==0,"cannot seal fixed build ACL")
        admin_owned_handle(handle)
    finally:
        if desc: local_free(desc)
        close(handle)


def run():
    e=os.environ
    require(os.name=="nt" and e.get("RUNNER_ENVIRONMENT")=="github-hosted" and e.get("RUNNER_OS")=="Windows"
            and e.get("RUNNER_ARCH")=="X64" and e.get("GITHUB_REPOSITORY_ID")=="1480203745"
            and e.get("GITHUB_REF")=="refs/heads/main" and e.get("GITHUB_REF_PROTECTED")=="true"
            and e.get("GITHUB_RUN_ATTEMPT")=="1" and e.get("GITHUB_EVENT_NAME")=="workflow_dispatch"
            and e.get("GITHUB_ACTOR_ID")=="41898282","only approved ephemeral hosted intake")
    run_id=e.get("GITHUB_RUN_ID","")
    artifact=e.get("PS_HOSTED_INPUT_ARTIFACT_ID","")
    source_run=e.get("PS_HOSTED_INPUT_ORIGINAL_RUN_ID","")
    expected
    return create,close,local_free,path_ref,volume,attr,drive,dos,convert,owner_of,dacl_of,set_sec


def protected_entry(path, custody_root, *, directory=False, writable=False):
    """Set and read back only fixed build-run-owned NTFS handles, never arbitrary paths."""
    import ctypes as c
    from ctypes import wintypes as w
    from package_reviewed_windows_pair import admin_owned_handle

    require(path.is_absolute() and path.resolve(strict=True)==path
            and (path==custody_root or path.is_relative_to(custody_root))
            and custody_root.drive.lower()=="c:" and path.anchor.lower()=="c:\\",
            "unsafe custody path")
    create,close,local_free,path_ref,volume,attr,drive,dos,convert,owner_of,dacl_of,set_sec = windows_acl_apis()

    class Standard(c.Structure):
        _fields_=[("alloc",c.c_longlong),("end",c.c_longlong),("links",w.DWORD),
                  ("delete_pending",c.c_ubyte),("directory",c.c_ubyte)]
    mapping=c.create_unicode_buffer(1024)
    require(drive(path.anchor)==3 and dos(path.drive,mapping,len(mapping))
            and re.fullmatch(r"\\Device\\HarddiskVolume[0-9]+",mapping.value),"expected actual fixed Windows volume")
    want=0x80|0x20000|0x40000|0x80000  # READ_ATTRIBUTES/CONTROL, WRITE_DAC and WRITE_OWNER
    flags=0x00200000|(0x02000000 if directory else 0)
    handle=create(str(path),want,1,None,3,flags,None)
    require(handle is not None and handle!=c.c_void_p(-1).value,"cannot open original fixed-volume ACL handle")
    desc=w.LPVOID()
    try:
        fixed=c.create_unicode_buffer(32768)
        fs=c.create_unicode_buffer(32)
        data=Standard()
        attributes=(w.DWORD*2)()
        n=path_ref(handle,fixed,len(fixed),0)
        require(0<n<len(fixed) and fixed.value.casefold()==("\\\\?\\"+str(path)).casefold()
                and volume(handle,None,0,None,None,None,fs,len(fs)) and fs.value=="NTFS"
                and attr(handle,9,c.byref(attributes),c.sizeof(attributes)) and not attributes[0]&0x400
                and attr(handle,1,c.byref(data),c.sizeof(data)) and not data.delete_pending
                and bool(data.directory)==directory and (directory or data.links==1),
                "path is not an original nonaliased NTFS object")
        rights="FA" if writable else "0x1200A9"
        require(convert("O:BAD:P(A;;FA;;;SY)(A;;"+rights+";;;BA)",1,c.byref(desc),None),
                "cannot construct fixed build ACL")
        owner,dacl=w.LPVOID(),w.LPVOID()
        present,default=w.BOOL(),w.BOOL()
        require(owner_of(desc,c.byref(owner),c.byref(default)) and owner
                and dacl_of(desc,c.byref(present),c.byref(dacl),c.byref(default)) and present.value and dacl,
                "incomplete fixed build ACL")
        require(set_sec(handle,1,0x80000005,owner,None,dacl,None)==0,"cannot seal fixed build ACL")
        admin_owned_handle(handle)
    finally:
        if desc: local_free(desc)
        close(handle)


def run():
    e=os.environ
    require(os.name=="nt" and e.get("RUNNER_ENVIRONMENT")=="github-hosted" and e.get("RUNNER_OS")=="Windows"
            and e.get("RUNNER_ARCH")=="X64" and e.get("GITHUB_REPOSITORY_ID")=="1480203745"
            and e.get("GITHUB_REF")=="refs/heads/main" and e.get("GITHUB_REF_PROTECTED")=="true"
            and e.get("GITHUB_RUN_ATTEMPT")=="1" and e.get("GITHUB_EVENT_NAME")=="workflow_dispatch"
            and e.get("GITHUB_ACTOR_ID")=="41898282","only approved ephemeral hosted intake")
    run_id=e.get("GITHUB_RUN_ID","")
    artifact=e.get("PS_HOSTED_INPUT_ARTIFACT_ID","")
    source_run=e.get("PS_HOSTED_INPUT_ORIGINAL_RUN_ID","")
    expected=e.get("PS_HOSTED_INPUT_ARCHIVE_SHA256","")
    policy=e.get("PS_HOSTED_BUILD_ONLY_PLAN_SHA256","")
    head=e.get("PS_HOSTED_INPUT_ORIGINAL_COMMIT","")
    require(all(ID.fullmatch(x) for x in (run_id,artifact,source_run)) and run_id!=source_run
            and all(SHA.fullmatch(x) for x in (expected,policy))
            and re.fullmatch(r"[0-9a-f]{40}",head),"independently pinned immutable input origin required")
    endpoint=f"/repos/{REPO}/actions/artifacts/{artifact}"
    def meta():
        return json.loads(subprocess.check_output(("gh","api",endpoint),timeout=25))
    before=meta()
    run=before.get("workflow_run") or {}
    require(before.get("id")==int(artifact) and before.get("name")=="presense-reviewed-hosted-compiler-inputs"
            and before.get("expired") is False and before.get("digest")=="sha256:"+expected
            and type(before.get("size_in_bytes")) is int and 0<before["size_in_bytes"]<=LIMIT
            and run.get("id")==int(source_run) and run.get("head_repository_id")==1480203745
            and run.get("head_sha")==head,"wrong original input archive identity")
    root=Path(ROOT)
    root.mkdir(exist_ok=False)
    protected_entry(root,root,directory=True,writable=True)
    job=root/run_id
    job.mkdir()
    protected_entry(job,root,directory=True,writable=True)
    with tempfile.TemporaryDirectory(prefix=".intake-",dir=job) as tmp:
        archive=Path(tmp)/"original.zip"
        with subprocess.Popen(("gh","api",endpoint+"/zip"),stdout=subprocess.PIPE) as child, archive.open("xb") as out:
            try:
                remaining=before["size_in_bytes"]
                while chunk:=child.stdout.read(1024*1024):
                    require(len(chunk)<=remaining,"original download exceeded exact archive length")
                    remaining-=len(chunk)
                    out.write(chunk)
                require(remaining==0 and child.wait(timeout=20)==0,"truncated original archive download")
            finally:
                if child.poll() is None: child.kill()
        require(sha(archive)==expected and meta()==before,"original archive digest or metadata changed")
        extracted=Path(tmp)/"inputs"
        extracted.mkdir()
        with ZipFile(archive) as zipped:
            for x in entry_paths(zipped.infolist()):
                path=extracted.joinpath(*PurePosixPath(x.filename).parts)
                path.parent.mkdir(parents=True,exist_ok=True)
                remaining=x.file_size
                with zipped.open(x) as read, path.open("xb") as dest:
                    while b:=read.read(1024*1024):
                        require(len(b)<=remaining,"expanded member exceeded exact directory")
                        remaining-=len(b)
                        dest.write(b)
                require(remaining==0,"expanded member length changed")
        require(sha(extracted/"approval"/"approved-hosted-build-only.json")==policy,
                "independently approved compiler plan is not in the original archive")
        (job/"scratch").mkdir()
        extracted.rename(job/"inputs")
        for d,dirs,leaves in os.walk(job/"inputs",topdown=False):
            for n in leaves:
                protected_entry(Path(d)/n,root)
            for n in dirs:
                protected_entry(Path(d)/n,root,directory=True)
        protected_entry(job/"inputs",root,directory=True)


if __name__=="__main__":
    try: run()
    except (ValueError,OSError,subprocess.SubprocessError) as exc:
        sys.exit(f"Protected hosted intake refused: {exc}")
