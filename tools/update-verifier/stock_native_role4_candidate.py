"""Role4-only native candidate entry for the existing independently held supervisor.

No CLI, workflow dispatch, access token, Job acquisition by name, or admitted
role output. The commissioned supervisor supplies already-retained actual
kernel capabilities and the digest of its separately approved local record.
"""
from contextlib import contextmanager
from dataclasses import dataclass
import ctypes
import json
import os
from pathlib import Path
import time

import build_detached_stock_role4 as linker
import package_reviewed_windows_pair as custody
import package_windows as core
from hosted_owner_original import REPO_ID,pin
from stock_role4_link_review import ReviewedLink
from stock_candidate_win_child import _run_hosted_role4_descendant,_run_private_descendant


BASE=Path("C:/PresSense-Qualification-Scratch/stock-original")
RECORD="approved-native-role4-candidate.json"
SCHEMA="presense-native-role4-candidate-original-v1"


@dataclass(frozen=True)
class HeldSupervisorReview:
    """Borrowed capability twins from the separately commissioned original owner."""
    job: int
    cancel: int
    supervisor: int


def _handle(x):
    return type(x) is int and 0<x<2**63


def same_kernel_object(a,b):
    """Never derive a kernel object from a name, PID or caller string."""
    if os.name!="nt" or not _handle(a) or not _handle(b):
        return False
    from ctypes import wintypes as w
    # Use the same already loaded system export as the native owner enable.
    # kernel32 does not export it on every supported build.
    k=ctypes.WinDLL("kernel32",use_last_error=True)
    loaded=k.GetModuleHandleW
    loaded.argtypes=(w.LPCWSTR,)
    loaded.restype=w.HMODULE
    resolve=k.GetProcAddress
    resolve.argtypes=(w.HMODULE,w.LPCSTR)
    resolve.restype=ctypes.c_void_p
    module=loaded("kernelbase.dll")
    symbol=resolve(module,b"CompareObjectHandles") if module else None
    if not symbol:
        return False
    same=ctypes.WINFUNCTYPE(w.BOOL,w.HANDLE,w.HANDLE)(symbol)
    return bool(same(a,b))


def _operator_now(handle,pid,birth):
    if os.name!="nt" or not _handle(handle):
        return False
    from ctypes import wintypes as w
    k=ctypes.WinDLL("kernel32",use_last_error=True)
    n=ctypes.WinDLL("ntdll")
    q=n.NtQueryObject
    q.argtypes=(w.HANDLE,w.LONG,w.LPVOID,w.ULONG,w.LPVOID)
    q.restype=w.LONG
    get_pid=k.GetProcessId
    get_pid.argtypes=(w.HANDLE,)
    get_pid.restype=w.DWORD
    query_times=k.GetProcessTimes
    query_times.argtypes=(w.HANDLE,)+((ctypes.POINTER(w.FILETIME),)*4)
    query_times.restype=w.BOOL
    wait=k.WaitForSingleObject
    wait.argtypes=(w.HANDLE,w.DWORD)
    wait.restype=w.DWORD
    facts=(w.DWORD*14)()
    started,ended,cpu_kernel,cpu_user=(w.FILETIME() for _ in range(4))
    # Query process type first through the process-only PID call; never wait
    # on a supplied event/semaphore/mutex. The supervisor must be separate.
    return (pid!=os.getpid() and q(handle,0,facts,ctypes.sizeof(facts),None)==0
            and facts[1]==0x101000 and get_pid(handle)==pid
            and query_times(handle,ctypes.byref(started),ctypes.byref(ended),
                            ctypes.byref(cpu_kernel),ctypes.byref(cpu_user))
            and (started.dwHighDateTime<<32|started.dwLowDateTime)==birth
            and wait(handle,0)==0x102)


def reviewed_record(raw,expected,wall,mono):
    keys={"schema","repo_id","source","tree","kickoff","review_run","review_job","review_sha256",
          "runner_sid","expires","monotonic_cutoff_ns","supervisor_pid","supervisor_birth"}
    core.require(type(raw) is bytes and 0<len(raw)<=8192 and pin(expected,64) and core.digest(raw)==expected,
                 "separate native Role4 original record was not independently approved")
    p=json.loads(raw,object_pairs_hook=core.unique)
    import re
    core.require(type(p) is dict and set(p)==keys and raw==custody.canonical(p) and p["schema"]==SCHEMA
                 and type(p["repo_id"]) is int and p["repo_id"]==REPO_ID
                 and all(pin(p[x],40) for x in ("source","tree")) and pin(p["review_sha256"],64)
                 and all(type(p[x]) is int and 0<p[x]<10**16 for x in ("kickoff","review_run","review_job"))
                 and p["kickoff"]!=p["review_run"] and type(p["expires"]) is int
                 and wall<p["expires"]<=wall+3600 and type(p["monotonic_cutoff_ns"]) is int
                 and 0<p["monotonic_cutoff_ns"]-mono<=3600*10**9
                 and type(p["runner_sid"]) is str
                 and re.fullmatch(r"S-1-5-21-(?:[1-9][0-9]{0,9}-){3}[1-9][0-9]{0,9}",p["runner_sid"])
                 and type(p["supervisor_pid"]) is int and 0<p["supervisor_pid"]<2**32
                 and type(p["supervisor_birth"]) is int and 0<p["supervisor_birth"]<2**64,
                 "wrong, expired or noncanonical native Role4 original record")
    return p


def matches_review(p,observed):
    return (type(observed) is ReviewedLink and
            (observed.run,observed.job,observed.source,observed.tree,observed.plan_sha256)==
            (p["review_run"],p["review_job"],p["source"],p["tree"],p["review_sha256"])
            and p["expires"]<=observed.expires)


@contextmanager
def hold_original_role4_candidate(read, *, mount, record_sha256, original_job, supervisor, read_review=None, expected_kickoff=None):
    """Run the existing measured linker under the same approved kernel original, or do nothing."""
    core.require(os.name=="nt" and type(original_job) is linker.HeldRole4CandidateJob
                 and type(supervisor) is HeldSupervisorReview,"genuine held Role4 candidate supervisor required")
    core.require(mount.is_absolute() and mount.parent==BASE and mount.resolve(strict=True)==mount,
                 "fixed original Role4 candidate mount required")
    original_job.remaining()
    wall0,mono0=time.time_ns(),time.monotonic_ns()
    with core.windows_stage(mount/"candidate-approval",directory_check=custody.admin_owned_handle,
                            file_check=custody.admin_owned_handle) as (names,files):
        core.require(set(names())=={RECORD},"exact independent native Role4 record required")
        file=files(RECORD)
        st=os.fstat(file.fileno())
        core.require(st.st_nlink==1 and 0<st.st_size<=8192,"native Role4 record must be a single bounded file")
        raw=file.read(8193)
        core.require(len(raw)==st.st_size,"native Role4 record extent changed")
        p=reviewed_record(raw,record_sha256,wall0//10**9,mono0)
        core.require(mount.name==str(p["review_run"]) and p["monotonic_cutoff_ns"]==original_job.monotonic_cutoff_ns
                     and (expected_kickoff is None or p["kickoff"]==expected_kickoff),
                     "native Role4 Job cutoff or mounted review run differs")
        # Parent and child cannot atomically sample UTC+QPC; the parent’s exact
        # retained cap is a ceiling, not a conversion the child must reproduce.
        # Apply the independently observed wall cap without extending either.
        effect_cap_ns=min(original_job.monotonic_cutoff_ns,mono0+p["expires"]*10**9-wall0)

        def current_kernel():
            original_job.remaining()
            core.require(time.monotonic_ns()<effect_cap_ns,"native Role4 child wall-derived cap elapsed")
            custody.require_window(wall0,mono0,wall0,mono0,p["expires"],time.time_ns(),time.monotonic_ns())
            core.require(original_job.job!=supervisor.job and original_job.cancel!=supervisor.cancel
                         and same_kernel_object(original_job.job,supervisor.job)
                         and same_kernel_object(original_job.cancel,supervisor.cancel)
                         and _operator_now(supervisor.supervisor,p["supervisor_pid"],p["supervisor_birth"]),
                         "not the same retained original Job, cancel Event and live supervisor")
            custody.admin_owned_plan(file)
            file.seek(0)
            core.require(file.read(8193)==raw,"retained native Role4 original record changed")
            original_job.remaining()

        def current_review(observed,job):
            current_kernel()
            return job is original_job and matches_review(p,observed)

        def native_child(argv,*,cwd,env,scratch,deadline_ns):
            current_kernel()
            arguments=dict(cwd=cwd,env=env,scratch=scratch,deadline_ns=min(deadline_ns,effect_cap_ns),
                          outer_job=original_job.job,cancel=original_job.cancel,supervisor=supervisor.supervisor)
            if read_review is not None:
                return _run_hosted_role4_descendant(argv,**arguments,original_cutoff_ns=effect_cap_ns)
            return _run_private_descendant(argv,**arguments)

        current_kernel()
        with linker.hold_candidate_measurement(read,run=p["review_run"],kickoff=p["kickoff"],source=p["source"],
                root=mount/"role4-inputs",work=mount/"role4-private-output",held_runner_sid=p["runner_sid"],
                original_job=original_job,current_original=current_review,native_child=native_child,
                read_review=read_review) as held:
            current_kernel()
            yield held
            current_kernel()
