"""Candidate compiler subprocess: containment only, never a source of authority."""
from contextlib import ExitStack
import os
from pathlib import Path
import subprocess
import tempfile
import time

import package_windows as core
from stock_same_run_native_provider import exact_original_job_handles


from stock_role4_operational_budget import HOSTED_ROLE4_MAX_SECONDS


def _run_private_descendant(argv, *, cwd, env, scratch, deadline_ns, outer_job, cancel, supervisor):
    return _run_descendant(argv,cwd=cwd,env=env,scratch=scratch,deadline_ns=deadline_ns,
                           outer_job=outer_job,cancel=cancel,supervisor=supervisor,hosted_cutoff_ns=None)


def _run_hosted_role4_descendant(argv, *, cwd, env, scratch, deadline_ns, original_cutoff_ns,
                                outer_job, cancel, supervisor):
    core.require(type(original_cutoff_ns) is int and type(deadline_ns) is int
                 and deadline_ns<=original_cutoff_ns,"compiler exceeded its retained hosted original")
    return _run_descendant(argv,cwd=cwd,env=env,scratch=scratch,deadline_ns=deadline_ns,
                           outer_job=outer_job,cancel=cancel,supervisor=supervisor,
                           hosted_cutoff_ns=original_cutoff_ns)


def _run_descendant(argv, *, cwd, env, scratch, deadline_ns, outer_job, cancel, supervisor, hosted_cutoff_ns):
    """Wait directly on original cancellation/parent and stop only the exact nested job."""
    core.require(os.name=="nt" and argv and Path(argv[0]).is_absolute()
                 and cwd.is_absolute() and scratch.is_absolute()
                 and type(deadline_ns) is int
                 and 0<deadline_ns-time.monotonic_ns()<=(180 if hosted_cutoff_ns is None else HOSTED_ROLE4_MAX_SECONDS)*10**9,
                 "not a bounded candidate compiler descendant")
    import _winapi
    import ctypes as c
    from ctypes import wintypes as w
    import msvcrt

    k=c.WinDLL("kernel32",use_last_error=True)
    def bind(name,result,*args):
        call=getattr(k,name)
        call.argtypes,call.restype=args,result
        return call

    class Basic(c.Structure):
        _fields_=[("process_time",c.c_longlong),("job_time",c.c_longlong),("flags",w.DWORD),
                  ("minimum",c.c_size_t),("maximum",c.c_size_t),("limit",w.DWORD),
                  ("affinity",c.c_size_t),("priority",w.DWORD),("schedule",w.DWORD)]

    class Extended(c.Structure):
        _fields_=[("basic",Basic),("io",c.c_uint64*6),("memory",c.c_size_t*4)]

    class Accounting(c.Structure):
        _fields_=[("times",c.c_longlong*4),("faults",w.DWORD),("total",w.DWORD),
                  ("active",w.DWORD),("ended",w.DWORD)]

    process=bind("GetCurrentProcess",w.HANDLE)
    get_pid=bind("GetProcessId",w.DWORD,w.HANDLE)
    create=bind("CreateJobObjectW",w.HANDLE,w.LPVOID,w.LPCWSTR)
    assign=bind("AssignProcessToJobObject",w.BOOL,w.HANDLE,w.HANDLE)
    set_limits=bind("SetInformationJobObject",w.BOOL,w.HANDLE,c.c_int,w.LPVOID,w.DWORD)
    inspect=bind("QueryInformationJobObject",w.BOOL,w.HANDLE,c.c_int,w.LPVOID,w.DWORD,w.LPVOID)
    member=bind("IsProcessInJob",w.BOOL,w.HANDLE,w.HANDLE,c.POINTER(w.BOOL))
    wait=bind("WaitForMultipleObjects",w.DWORD,w.DWORD,c.POINTER(w.HANDLE),w.BOOL,w.DWORD)
    resume=bind("ResumeThread",w.DWORD,w.HANDLE)
    terminate=bind("TerminateJobObject",w.BOOL,w.HANDLE,w.UINT)

    def in_job(handle,job):
        is_member=w.BOOL()
        return bool(member(handle,job,c.byref(is_member)) and is_member.value)

    def active_count(job):
        facts=Accounting()
        core.require(inspect(job,1,c.byref(facts),c.sizeof(facts),None),
                     "could not read exact descendant Job accounting")
        return facts.active

    own=process()
    core.require(exact_original_job_handles(outer_job,cancel),"candidate inherited Job or cancel identity is not current")
    def remaining_ms(bound):
        return max(0,(bound-time.monotonic_ns()+999999)//1000000)

    with ExitStack() as stack:
        def dup(handle,inherit):
            copied=_winapi.DuplicateHandle(own,handle,own,0,inherit,_winapi.DUPLICATE_SAME_ACCESS)
            stack.callback(_winapi.CloseHandle,copied)
            return copied

        original=dup(outer_job,False)
        cancellation=dup(cancel,False)
        operator=dup(supervisor,False)
        operator_pid=get_pid(operator)
        core.require(exact_original_job_handles(original,cancellation),
                     "retained candidate Job or cancel identity is not current")
        core.require(operator_pid and operator_pid!=os.getpid(),"not a retained separate supervisor capability")
        signals=(w.HANDLE*2)(cancellation,operator)

        def must_live():
            core.require(wait(2,signals,False,0)==0x102,"candidate original was cancelled or its supervisor exited")

        must_live()
        core.require(in_job(own,original),"candidate worker is not inside the retained original Job")
        descendant=create(None,None)
        core.require(descendant,"could not create exact unnamed descendant cleanup Job")
        stack.callback(_winapi.CloseHandle,descendant)
        limits=Extended()
        limits.basic.flags=0x2000  # kill on last close, no breakaway
        core.require(set_limits(descendant,9,c.byref(limits),c.sizeof(limits)),
                     "could not install descendant Job fence")
        nul=stack.enter_context(open(os.devnull,"rb"))
        output=stack.enter_context(tempfile.TemporaryFile(dir=scratch))
        errors=stack.enter_context(tempfile.TemporaryFile(dir=scratch))
        a,b,d=[dup(msvcrt.get_osfhandle(f.fileno()),True) for f in (nul,output,errors)]
        si=subprocess.STARTUPINFO(dwFlags=subprocess.STARTF_USESTDHANDLES,
              hStdInput=a,hStdOutput=b,hStdError=d,lpAttributeList={"handle_list":[a,b,d]})
        must_live()
        core.require(time.monotonic_ns()<deadline_ns,"candidate compiler expired before process creation")
        # The hosted compiler's tools inherit one windowless console instead
        # of allocating a separate console from a detached parent. Stdio and
        # both exact Job assignments still use the existing held capabilities.
        creation=0x4|(subprocess.CREATE_NO_WINDOW if hosted_cutoff_ns is not None else subprocess.DETACHED_PROCESS)
        child,thread,_,_=_winapi.CreateProcess(str(argv[0]),subprocess.list2cmdline([str(v) for v in argv]),
              None,None,True,creation,env,str(cwd),si)
        child_refs=stack.enter_context(ExitStack())
        child_refs.callback(_winapi.CloseHandle,child)
        child_refs.callback(_winapi.CloseHandle,thread)
        child_retained=True
        assigned=False
        finished=False
        try:
            # No child user code runs until membership of both physical Jobs is corroborated.
            core.require(in_job(child,original),"suspended compiler did not inherit the exact original Job")
            core.require(assign(descendant,child),"could not bind suspended compiler to exact descendant Job")
            assigned=True
            core.require(in_job(child,descendant) and active_count(descendant)==1,
                         "unexpected descendant Job before birth")
            must_live()
            core.require(time.monotonic_ns()<deadline_ns and resume(thread)==1,"could not resume original compiler exactly once")
            waits=(w.HANDLE*3)(cancellation,operator,child)
            outcome=wait(3,waits,False,remaining_ms(deadline_ns))
            core.require(outcome==2 and time.monotonic_ns()<deadline_ns,
                         "candidate compiler cancelled, supervisor exited, or original timeout elapsed")
            must_live()
            # Preserve exact signaled child exit before closing only our own
            # references. Do not release the held Job or accept a PID snapshot.
            if hosted_cutoff_ns is not None:
                code=_winapi.GetExitCodeProcess(child)
                child_retained=False
                child_refs.close()
                if code!=0:
                    raise subprocess.CalledProcessError(code,[str(x) for x in argv])
            # Hosted retirement consumes the same earlier original deadline;
            # other callers keep their shorter operational check.
            retire_by=deadline_ns if hosted_cutoff_ns is not None else min(deadline_ns,time.monotonic_ns()+250*10**6)
            while active_count(descendant):
                remaining=remaining_ms(retire_by)
                core.require(remaining>0,"compiler descendants did not retire with the exact child")
                core.require(wait(2,signals,False,min(10,remaining))==0x102,
                             "candidate original cancelled during descendant retirement")
            must_live()
            core.require(time.monotonic_ns()<deadline_ns,"candidate compiler original expired during retirement")
            finished=True
            if hosted_cutoff_ns is None:
                code=_winapi.GetExitCodeProcess(child)
            output.seek(0)
            data=output.read(1024*1024+1)
            core.require(len(data)<=1024*1024,"compiler candidate output exceeded its bound")
            if code!=0:
                raise subprocess.CalledProcessError(code,[str(x) for x in argv])
            return data
        finally:
            if not finished:
                if assigned:
                    # Only the fresh descendant Job; never terminate the app or the original Job.
                    terminate(descendant,1)
                elif child_retained and _winapi.WaitForSingleObject(child,0)==0x102:
                    _winapi.TerminateProcess(child,1)
                if child_retained:
                    _winapi.WaitForSingleObject(child,1000)
