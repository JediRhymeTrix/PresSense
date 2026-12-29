"""Bounded Win32 Role4 worker process containment; not an authority source."""
import os
from pathlib import Path
import subprocess
import time
from typing import Callable
from contextlib import ExitStack, contextmanager
from dataclasses import dataclass

from stock_role4_operational_budget import HOSTED_ROLE4_MAX_SECONDS

ROLE_WORKER_CUTOFF_NS = HOSTED_ROLE4_MAX_SECONDS * 10**9


@dataclass(frozen=True)
class RoleWorker:
    process: int
    pid: int
    job_aliases: tuple[int, int]
    cancel_aliases: tuple[int, int]
    finish: Callable[[], int]


@contextmanager
def own_role4_cancel():
    """Own exactly one unnamed manual-reset Event and its query-only alias."""
    if os.name != "nt":
        raise ValueError("Role4 worker containment requires Windows")
    import _winapi
    import ctypes as c
    from ctypes import wintypes as w
    create = c.WinDLL("kernel32", use_last_error=True).CreateEventW
    create.argtypes = (w.LPVOID, w.BOOL, w.BOOL, w.LPCWSTR)
    create.restype = w.HANDLE
    master = create(None, True, False, None)
    if not master:
        raise c.WinError(c.get_last_error())
    try:
        own = _winapi.GetCurrentProcess()
        query = _winapi.DuplicateHandle(own, master, own, 0x100001, False, 0)
        try:
            yield master, query
        finally:
            _winapi.CloseHandle(query)
    finally:
        _winapi.CloseHandle(master)


@contextmanager
def start_role_worker(executable, script, *, cwd, stdin_read, stdout_write, supervisor, cancel, deadline_ns):
    """Yield one running worker for bounded parent protocol, then call finish().

    Caller owns pipe I/O, including bounds, closes its unused ends, and verifies
    the exact reviewed interpreter/script before supplying them. The Job and
    Event aliases are integers interpreted only inside the child.
    """
    if os.name != "nt":
        raise ValueError("Role4 worker containment requires Windows")
    import _winapi
    import ctypes as c
    from ctypes import wintypes as w

    exe, code, directory = Path(executable), Path(script), Path(cwd)
    if (not exe.is_absolute() or not code.is_absolute() or not directory.is_absolute()
            or type(deadline_ns) is not int
            or not 0 < deadline_ns - time.monotonic_ns() <= ROLE_WORKER_CUTOFF_NS):
        raise ValueError("Role4 worker requires exact absolute paths and a bounded deadline")
    exe = exe.resolve(strict=True)
    code = code.resolve(strict=True)
    directory = directory.resolve(strict=True)
    if (not exe.is_file() or exe.suffix.lower() != ".exe" or not code.is_file() or code.suffix.lower() != '.py'
            or not directory.is_dir()):
        raise ValueError("Role4 worker requires an executable file and a directory")

    k = c.WinDLL("kernel32", use_last_error=True)
    def bind(name, result, *args):
        call = getattr(k, name)
        call.argtypes, call.restype = args, result
        return call

    class Basic(c.Structure):
        _fields_ = [("process_time", c.c_longlong), ("job_time", c.c_longlong),
                    ("flags", w.DWORD), ("minimum", c.c_size_t), ("maximum", c.c_size_t),
                    ("limit", w.DWORD), ("affinity", c.c_size_t),
                    ("priority", w.DWORD), ("schedule", w.DWORD)]

    class Extended(c.Structure):
        _fields_ = [("basic", Basic), ("io", c.c_uint64 * 6), ("memory", c.c_size_t * 4)]

    class Accounting(c.Structure):
        _fields_ = [("times", c.c_longlong * 4), ("faults", w.DWORD),
                    ("total", w.DWORD), ("active", w.DWORD), ("ended", w.DWORD)]

    process = bind("GetCurrentProcess", w.HANDLE)
    create_job = bind("CreateJobObjectW", w.HANDLE, w.LPVOID, w.LPCWSTR)
    set_event = bind("SetEvent", w.BOOL, w.HANDLE)
    set_limits = bind("SetInformationJobObject", w.BOOL, w.HANDLE, c.c_int, w.LPVOID, w.DWORD)
    inspect = bind("QueryInformationJobObject", w.BOOL, w.HANDLE, c.c_int, w.LPVOID, w.DWORD, w.LPVOID)
    assign = bind("AssignProcessToJobObject", w.BOOL, w.HANDLE, w.HANDLE)
    member = bind("IsProcessInJob", w.BOOL, w.HANDLE, w.HANDLE, c.POINTER(w.BOOL))
    image = bind("QueryFullProcessImageNameW", w.BOOL, w.HANDLE, w.DWORD, w.LPWSTR, c.POINTER(w.DWORD))
    resume = bind("ResumeThread", w.DWORD, w.HANDLE)
    terminate = bind("TerminateJobObject", w.BOOL, w.HANDLE, w.UINT)
    pipe_type = bind("GetFileType", w.DWORD, w.HANDLE)
    windows_dir = bind("GetSystemWindowsDirectoryW", w.UINT, w.LPWSTR, w.UINT)

    get_pid = bind("GetProcessId", w.DWORD, w.HANDLE)
    stream_handles = (stdin_read, stdout_write)
    if (len(set(stream_handles)) != 2
            or any(type(h) is not int or h <= 0 or pipe_type(h) != 3 for h in stream_handles)):
        raise ValueError("Role4 worker requires two distinct held stdio pipe endpoints")
    buf = c.create_unicode_buffer(32768)
    if not 0 < windows_dir(buf, len(buf)) < len(buf):
        raise c.WinError(c.get_last_error())
    env = {"SystemRoot": buf.value, "WINDIR": buf.value}
    own = process()
    if (type(supervisor) is not int or supervisor <= 0 or not get_pid(supervisor)
            or _winapi.WaitForSingleObject(supervisor, 0) != 0x102):
        raise ValueError("Role4 worker requires a held supervisor process")

    def remaining_ms(cutoff=deadline_ns):
        return max(0, (cutoff - time.monotonic_ns() + 999999) // 1000000)

    def checked(ok, reason):
        if not ok:
            raise RuntimeError(reason)

    with ExitStack() as stack:
        def hold(handle):
            if not handle:
                raise c.WinError(c.get_last_error())
            stack.callback(_winapi.CloseHandle, handle)
            return handle

        job = hold(create_job(None, None))
        if type(cancel) is not int or cancel <= 0:
            raise ValueError("Role4 worker requires the original parent cancellation Event")
        cancel = hold(_winapi.DuplicateHandle(own, cancel, own, 0x100003, False, 0))
        supervisor = hold(_winapi.DuplicateHandle(own, supervisor, own, 0x101000, False, 0))
        signals = [cancel, supervisor]
        def live():
            return _winapi.WaitForMultipleObjects(signals, False, 0) == 0x102
        checked(live(), "Role4 original cancellation or supervisor is no longer current")
        limits = Extended()
        limits.basic.flags = 0x2000  # last-close kill; descendants stay contained, no breakaway
        checked(set_limits(job, 9, c.byref(limits), c.sizeof(limits)), "Role4 Job fence failed")

        # Duplicates only: never turn original caller handles inheritable.
        with ExitStack() as inherited:
            def child_copy(h, rights=0):
                dup = _winapi.DuplicateHandle(own, h, own, rights, True,
                                              0 if rights else _winapi.DUPLICATE_SAME_ACCESS)
                inherited.callback(_winapi.CloseHandle, dup)
                return dup

            sin, sout = (child_copy(h) for h in stream_handles)
            job_aliases = tuple(child_copy(job, 0x4) for _ in range(2))
            cancel_aliases = tuple(child_copy(cancel, 0x100001) for _ in range(2))
            supervisor_alias = child_copy(supervisor, 0x101000)
            si = subprocess.STARTUPINFO(
                dwFlags=subprocess.STARTF_USESTDHANDLES, hStdInput=sin,
                hStdOutput=sout, hStdError=supervisor_alias,
                lpAttributeList={"handle_list": [sin, sout, supervisor_alias, *job_aliases, *cancel_aliases]},
            )
            checked(remaining_ms(), "Role4 original deadline passed before process creation")
            child, thread, pid, _ = _winapi.CreateProcess(
                str(exe), subprocess.list2cmdline([str(exe), "-I", "-S", "-B", str(code), "--role4-worker"]),
                None, None, True,
                0x4 | subprocess.DETACHED_PROCESS, env, str(directory), si,
            )
            child_refs=stack.enter_context(ExitStack())
            child_refs.callback(_winapi.CloseHandle,child)
            child_refs.callback(_winapi.CloseHandle,thread)

        child_retained = True
        assigned = finished = False
        try:
            checked(assign(job, child), "could not bind suspended Role4 worker to exact Job")
            assigned = True
            inside = w.BOOL()
            counts = Accounting()
            checked(member(child, job, c.byref(inside)) and inside.value
                    and inspect(job, 1, c.byref(counts), c.sizeof(counts), None)
                    and counts.total == counts.active == 1,
                    "Role4 Job is not the original singleton")
            count = w.DWORD(len(buf))
            checked(image(child, 0, buf, c.byref(count))
                    and os.path.normcase(buf.value) == os.path.normcase(str(exe)),
                    "suspended Role4 image does not match the reviewed executable path")
            checked(remaining_ms() and live()
                    and resume(thread) == 1, "Role4 worker could not resume exactly once")

            def finish():
                nonlocal finished, child_retained
                if finished:
                    raise RuntimeError("Role4 worker completion is one use")
                if (_winapi.WaitForMultipleObjects([*signals, child], False, remaining_ms()) != 2
                        or not remaining_ms()):
                    raise TimeoutError("Role4 worker did not exit within the original deadline")
                result = _winapi.GetExitCodeProcess(child)
                if result != 0:
                    checked(terminate(job, 1), "Role4 refused and exact Job cleanup could not be confirmed")
                # Read exact exit before releasing our own references, and
                # require the independently observed held Job to empty.
                child_retained = False
                child_refs.close()
                retire_to = deadline_ns
                while True:
                    checked(inspect(job, 1, c.byref(counts), c.sizeof(counts), None),
                            "could not verify exact Role4 Job retirement")
                    if not counts.active:
                        break
                    wait_ms = min(10, remaining_ms(retire_to))
                    if not wait_ms or _winapi.WaitForMultipleObjects(signals, False, wait_ms) != 0x102:
                        raise TimeoutError("Role4 Job did not retire under its original deadline")
                checked(live() and remaining_ms(), "Role4 original expired during Job retirement")
                finished = True
                return result

            yield RoleWorker(child, pid, job_aliases, cancel_aliases, finish)
            if not finished:
                raise RuntimeError("Role4 worker completion was not observed")
        finally:
            if not finished:
                set_event(cancel)
                if assigned:
                    terminate(job, 1)
                elif child_retained and _winapi.WaitForSingleObject(child, 0) == 0x102:
                    # A never-resumed process created by this exact invocation.
                    _winapi.TerminateProcess(child, 1)
                if child_retained:
                    _winapi.WaitForSingleObject(child, 1000)
