"""One exact reviewed native source provider, shared by kickoff and private build.

This source is deliberately absent until actual native authority is reviewed.
No pack, path argument, local provisioning, or environment value activates it.
"""
import ast
import ctypes
from dataclasses import dataclass
import hashlib
from pathlib import Path
from types import ModuleType

from hosted_owner_original import pin, require

PROVIDER="tools/managed-update/protected_same_run_stock_native.py"
PROJECTED_PROVIDER="source/"+PROVIDER
LIMIT=256*1024



@dataclass(frozen=True)
class HeldStockNativeRoleKit:
    directory: Path
    run: int
    source: str
    tree: str
    manifest_sha256: str
    job: int
    cancel: int


def exact_isolated_job(value):
    return type(value) is HeldStockNativeRoleKit and exact_original_job_handles(value.job,value.cancel)


def exact_original_job_handles(job,cancel):
    """Corroborate the provider's retained, dedicated nonbreakaway original Job."""
    from ctypes import wintypes as w

    def bind(lib,name,result,*attrs):
        fn=getattr(lib,name)
        fn.argtypes,fn.restype=list(attrs),result
        return fn

    class Basic(ctypes.Structure):
        _fields_=[("process_time",ctypes.c_longlong),("job_time",ctypes.c_longlong),("flags",w.DWORD),
                  ("minimum",ctypes.c_size_t),("maximum",ctypes.c_size_t),("processes",w.DWORD),
                  ("affinity",ctypes.c_size_t),("priority",w.DWORD),("schedule",w.DWORD)]

    class Extended(ctypes.Structure):
        _fields_=[("basic",Basic),("io",ctypes.c_ulonglong*6),("memory",ctypes.c_size_t*4)]

    class Account(ctypes.Structure):
        _fields_=[("process_observations",ctypes.c_longlong*4),("faults",w.DWORD),("total",w.DWORD),
                  ("active",w.DWORD),("ended",w.DWORD)]

    class Unicode(ctypes.Structure):
        _fields_=[("length",w.USHORT),("max_length",w.USHORT),("buffer",ctypes.c_void_p)]

    if any(type(x) is not int or not 0<x<2**63 for x in (job,cancel)):
        return False
    k=ctypes.WinDLL("kernel32",use_last_error=True)
    n=ctypes.WinDLL("ntdll",use_last_error=True)
    running=bind(k,"GetCurrentProcess",w.HANDLE)
    is_member=bind(k,"IsProcessInJob",w.BOOL,w.HANDLE,w.HANDLE,ctypes.POINTER(w.BOOL))
    inspect_job=bind(k,"QueryInformationJobObject",w.BOOL,w.HANDLE,ctypes.c_int,
                     w.LPVOID,w.DWORD,ctypes.POINTER(w.DWORD))
    query=bind(n,"NtQueryObject",w.LONG,w.HANDLE,ctypes.c_int,w.LPVOID,w.ULONG,ctypes.POINTER(w.ULONG))
    event_status=bind(n,"NtQueryEvent",w.LONG,w.HANDLE,ctypes.c_int,w.LPVOID,w.ULONG,ctypes.POINTER(w.ULONG))
    member=w.BOOL()
    scope=Extended()
    counts=Account()
    obj=ctypes.create_string_buffer(512)
    reported=w.ULONG()
    job_access=(w.DWORD*14)()
    cancel_access=(w.DWORD*14)()
    if not (query(job,0,job_access,ctypes.sizeof(job_access),None)==0 and job_access[1] in {0x4,0x100004}
            and query(cancel,0,cancel_access,ctypes.sizeof(cancel_access),None)==0 and cancel_access[1]==0x100001
            and is_member(running(),job,ctypes.byref(member)) and member.value
            and inspect_job(job,9,ctypes.byref(scope),ctypes.sizeof(scope),None)
            and scope.basic.flags&0x2000 and not scope.basic.flags&0x1800
            and inspect_job(job,1,ctypes.byref(counts),ctypes.sizeof(counts),None)
            and counts.active==1
            and query(cancel,2,obj,ctypes.sizeof(obj),ctypes.byref(reported))==0):
        return False
    kind=Unicode.from_buffer(obj)
    registered=ctypes.addressof(obj)
    if not (kind.length==10 and kind.buffer is not None and registered<=kind.buffer<=registered+ctypes.sizeof(obj)-10
            and ctypes.wstring_at(kind.buffer,5)=="Event"):
        return False
    # EVENT_QUERY_STATE|SYNCHRONIZE only. Query, never consume a signaled
    # cancellation edge. Require the original manual-reset NotificationEvent.
    state=(w.LONG*2)()
    return event_status(cancel,0,state,ctypes.sizeof(state),None)==0 and (state[0],state[1])==(0,0)

def checked_checkout(root,expected,read_at_source=None):
    path=root/PROVIDER
    require(pin(expected,64) and root.is_absolute() and path.is_file() and not path.is_symlink()
            and path.resolve(strict=True)==path,"reviewed same-run native stock provider source is absent")
    with path.open("rb") as f:
        data=f.read(LIMIT+1)
    check_bytes(data,expected)
    declarations=[n.name for n in ast.parse(data).body if isinstance(n,ast.FunctionDef)]
    require(all(declarations.count(n)==1 for n in ("prepare_original_stock_source_and_toolchain","hold_original_stock_role_kit")),
            "missing required reviewed native provider entrypoint")
    if read_at_source is not None:
        original=read_at_source(PROVIDER)
        git_blob=hashlib.sha1(f"blob {len(data)}\0".encode()+data).hexdigest()
        require(original.get("path")==PROVIDER and original.get("type")=="file" and original.get("sha")==git_blob,
                "same-run native provider does not match the official protected source object")
    return data


def check_bytes(raw,expected):
    require(pin(expected,64) and type(raw) is bytes and 0<len(raw)<=LIMIT and hashlib.sha256(raw).hexdigest()==expected,
            "wrong reviewed same-run native provider source")


def module_from_bytes(raw,expected,origin):
    check_bytes(raw,expected)
    loaded=ModuleType("pressense_protected_same_run_native_stock")
    loaded.__file__=str(origin)
    exec(compile(raw,loaded.__file__,"exec",dont_inherit=True),loaded.__dict__)
    return loaded
