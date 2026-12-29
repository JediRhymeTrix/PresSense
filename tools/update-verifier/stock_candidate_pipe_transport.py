
"""One fixed, bounded, measured-parent native direction pair.

This transport carries bytes only. It cannot mint recipient approval or make
an arbitrary inherited handle a protected role. The caller launches the
already-approved measured child with the exact explicit handle allowlist;
none of these handles are stdout/stdin aliases.
"""
from contextlib import ExitStack, contextmanager
from dataclasses import dataclass
import ctypes as c
from ctypes import wintypes as w
import os
import secrets
import time

LIMIT = 4096
MAX_FRAMES = 16
_READ, _WRITE, _ATTR, _SET_MODE, _SYNC = 1, 2, 0x80, 0x100, 0x100000
_READ_PORT, _WRITE_PORT = _READ | _ATTR | _SYNC, _WRITE | _ATTR | _SYNC
_PROCESS = 0x1000 | _SYNC
_CANCEL = 1 | _SYNC
_INVALID = c.c_void_p(-1).value
_TIMEOUT = 258

def require(ok, message):
    if not ok:
        raise ValueError(message)

class _SA(c.Structure):
    _fields_ = [("size", w.DWORD), ("descriptor", c.c_void_p), ("inherit", w.BOOL)]

class _Logon(c.Structure):
    _fields_ = [("count", w.DWORD), ("sid", c.c_void_p), ("attributes", w.DWORD)]

class _IO(c.Structure):
    _fields_ = [("status_or_pointer", c.c_void_p), ("count", c.c_size_t)]

def _apis():
    require(os.name == "nt", "native Windows required")
    k, n, a = (c.WinDLL(x, use_last_error=True) for x in ("kernel32.dll", "ntdll.dll", "advapi32.dll"))
    H, D, U, B, P, W = w.HANDLE, w.DWORD, w.ULONG, w.BOOL, c.c_void_p, w.LPCWSTR
    DP, HP = c.POINTER(D), c.POINTER(H)
    def bind(lib, name, result, *args):
        func=getattr(lib,name)
        func.argtypes,func.restype=args,result
        return func
    for name,ret,args in (
        ("GetCurrentProcess",H,()),("GetCurrentProcessId",D,()),("GetProcessId",D,(H,)),
        ("WaitForSingleObject",D,(H,D)),("CloseHandle",B,(H,)),("LocalFree",P,(P,)),
        ("GetFileType",D,(H,)),("GetHandleInformation",B,(H,DP)),
        ("SetHandleInformation",B,(H,D,D)),("GetStdHandle",H,(D,)),("SetStdHandle",B,(D,H)),("DuplicateHandle",B,(H,H,H,HP,D,B,D)),
        ("ProcessIdToSessionId",B,(D,DP)),("GetProcessTimes",B,(H,)*(1)+(c.POINTER(w.FILETIME),)*4),
        ("CreateNamedPipeW",H,(W,D,D,D,D,D,D,c.POINTER(_SA))),
        ("CreateFileW",H,(W,D,D,P,D,D,H)),("ConnectNamedPipe",B,(H,P)),
        ("GetNamedPipeInfo",B,(H,DP,DP,DP,DP)),("SetNamedPipeHandleState",B,(H,DP,DP,DP)),
        ("GetNamedPipeHandleStateW",B,(H,DP,DP,DP,DP,P,D)),
        ("GetNamedPipeServerProcessId",B,(H,DP)),("GetNamedPipeServerSessionId",B,(H,DP)),
        ("GetNamedPipeClientProcessId",B,(H,DP)),("GetNamedPipeClientSessionId",B,(H,DP)),
        ("ReadFile",B,(H,P,D,DP,P)),("WriteFile",B,(H,P,D,DP,P)),
    ):
        bind(k,name,ret,*args)
    bind(n,"NtQueryObject",w.LONG,H,c.c_int,P,U,c.POINTER(U))
    bind(n,"NtQueryEvent",w.LONG,H,c.c_int,P,U,c.POINTER(U))
    bind(n,"NtQueryInformationFile",w.LONG,H,c.POINTER(_IO),P,U,c.c_int)
    bind(a,"OpenProcessToken",B,H,D,HP)
    bind(a,"GetTokenInformation",B,H,c.c_int,P,D,DP)
    bind(a,"ConvertSidToStringSidW",B,P,c.POINTER(P))
    bind(a,"ConvertStringSecurityDescriptorToSecurityDescriptorW",B,W,D,c.POINTER(P),DP)
    return k,n,a

@dataclass(frozen=True)
class SupervisorIdentity:
    pid: int
    session: int
    creation_filetime: int

def _process(k,handle):
    pid=k.GetProcessId(handle)
    session=w.DWORD()
    times=tuple(w.FILETIME() for _ in range(4))
    require(pid and k.WaitForSingleObject(handle,0)==_TIMEOUT
            and k.ProcessIdToSessionId(pid,c.byref(session))
            and k.GetProcessTimes(handle,*(c.byref(x) for x in times)), "exact live process unavailable")
    birth=(times[0].dwHighDateTime<<32) | times[0].dwLowDateTime
    require(birth and k.WaitForSingleObject(handle,0)==_TIMEOUT,"process birth unavailable")
    return SupervisorIdentity(pid,session.value,birth)

def supervisor_identity(handle):
    """Observe exact inherited process identity solely to corroborate pipe peer."""
    k,n,_=_apis()
    require(_flags(k,handle)&1 and _access(n,handle,_PROCESS),"exact supervisor descriptor required")
    identity=_process(k,handle)
    require(identity.pid!=k.GetCurrentProcessId(),"candidate supervisor must be a distinct process")
    return identity

def _flags(k,h):
    flags=w.DWORD()
    require(h and h!=_INVALID and k.GetHandleInformation(h,c.byref(flags)),"invalid native handle")
    return flags.value

def _access(n,h,expected):
    info=(w.DWORD*14)()
    return n.NtQueryObject(h,0,info,c.sizeof(info),None)==0 and info[1]==expected

def _cancel_clear(n,h):
    state=(w.LONG*2)()
    # NotificationEvent/manual reset. Query does not consume cancellation.
    return _access(n,h,_CANCEL) and n.NtQueryEvent(h,0,state,c.sizeof(state),None)==0 and tuple(state)==(0,0)

def _dup(k,h,rights,inherit,stack):
    result=w.HANDLE()
    self=k.GetCurrentProcess()
    require(k.DuplicateHandle(self,h,self,c.byref(result),rights,bool(inherit),0),f"native duplicate refused ({c.get_last_error()})")
    stack.callback(k.CloseHandle,result.value)
    return result.value

def _kernel_pipe(k,n,h,*,server,reader,identity,inherit,require_own_client):
    rights=_READ_PORT if reader else _WRITE_PORT
    require(_flags(k,h)&1==inherit and _access(n,h,rights) and k.GetFileType(h)==3,
            "wrong inherited pipe capability")
    kind,quota,mode=w.DWORD(),w.DWORD(),w.DWORD()
    pid,session,cpid,csession=(w.ULONG() for _ in range(4))
    ntmode=w.ULONG()
    io=_IO()
    require(n.NtQueryInformationFile(h,c.byref(io),c.byref(ntmode),c.sizeof(ntmode),16)==0
            and io.count==c.sizeof(ntmode) and ntmode.value&0x30==0x20
            and k.GetNamedPipeInfo(h,c.byref(kind),c.byref(quota),None,None)
            and bool(kind.value&1)==server and kind.value&4
            and k.GetNamedPipeHandleStateW(h,c.byref(mode),None,None,None,None,0)
            and mode.value&1 and (not reader or mode.value&2)
            and k.GetNamedPipeServerProcessId(h,c.byref(pid)) and pid.value==identity.pid
            and k.GetNamedPipeServerSessionId(h,c.byref(session)) and session.value==identity.session,
            "wrong native pipe mode or measured server")
    if require_own_client:
        require(k.GetNamedPipeClientProcessId(h,c.byref(cpid)) and cpid.value==identity.pid
                and k.GetNamedPipeClientSessionId(h,c.byref(csession)) and csession.value==identity.session,
                "candidate pair connection is not the supervisor's original one")

def _local_security(k,a,stack):
    token=w.HANDLE()
    require(a.OpenProcessToken(k.GetCurrentProcess(),8,c.byref(token)),"supervisor token unavailable")
    stack.callback(k.CloseHandle,token.value)
    buf=c.create_string_buffer(256)
    got=w.DWORD()
    require(a.GetTokenInformation(token.value,28,buf,len(buf),c.byref(got)) and got.value>=c.sizeof(_Logon),
            "own logon SID unavailable")
    row=_Logon.from_buffer(buf)
    sid=c.c_void_p()
    require(row.count==1 and row.attributes&0xc0000000==0xc0000000
            and a.ConvertSidToStringSidW(row.sid,c.byref(sid)),"own logon SID rejected")
    stack.callback(k.LocalFree,sid.value)
    desc=c.c_void_p()
    sddl="D:P(A;;0x00100183;;;"+c.wstring_at(sid.value)+")"
    require(a.ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl,1,c.byref(desc),None),
            "cannot scope candidate pipe ACL")
    stack.callback(k.LocalFree,desc.value)
    return _SA(c.sizeof(_SA),desc.value,False)

def _new_direction(k,n,security,identity,stack,child_stack,server_reads):
    name=r"\\.\pipe\PresSense-Candidate-"+secrets.token_hex(16)
    with ExitStack() as setup:
        server = k.CreateNamedPipeW(name,3|0x80000,4|2|1|8,1,LIMIT,LIMIT,0,c.byref(security))
        require(server and server!=_INVALID,"candidate first-instance pipe creation refused")
        setup.callback(k.CloseHandle,server)
        client_rights=_WRITE_PORT if server_reads else _READ_PORT
        client = k.CreateFileW(name,client_rights|_SET_MODE,0,None,3,0x00110000,None)
        require(client and client!=_INVALID,f"candidate original pipe connection refused ({c.get_last_error()})")
        setup.callback(k.CloseHandle,client)
        mode=w.DWORD(1 if server_reads else 3)
        require(k.SetNamedPipeHandleState(client,c.byref(mode),None,None)
                and (k.ConnectNamedPipe(server,None) or c.get_last_error()==535),"candidate pipe pair not connected")
        kept=_dup(k,server,_READ_PORT if server_reads else _WRITE_PORT,False,stack)
        inherited=_dup(k,client,client_rights,True,child_stack)
    _kernel_pipe(k,n,kept,server=True,reader=server_reads,identity=identity,inherit=0,require_own_client=True)
    _kernel_pipe(k,n,inherited,server=False,reader=not server_reads,identity=identity,inherit=1,require_own_client=True)
    return kept,inherited

class _Frames:
    def __init__(self,k,n,read,write,cutoff,cancel,supervisor,identity):
        self._k,self._n=k,n
        self._read,self._write=read,write
        self._cutoff,self._cancel,self._supervisor,self._identity=cutoff,cancel,supervisor,identity
        self._read_count=self._write_count=0
        self._bootstrap=cancel is None
    def _live(self):
        require(time.monotonic_ns()<self._cutoff and (self._bootstrap or _cancel_clear(self._n,self._cancel))
                and _process(self._k,self._supervisor)==self._identity,"original candidate transport scope ended")
    @property
    def supervisor_handle(self):
        """Borrow the exact retained query/sync process in this local context."""
        self._live()
        return self._supervisor

    def bind_original(self,cutoff,cancel):
        """Bind separately checked native original after reading the one boot frame."""
        self._live()
        now=time.monotonic_ns()
        require(self._bootstrap and self._read_count==1 and type(cutoff) is int
                and now<cutoff<=now+1_800_000_000_000 and _cancel_clear(self._n,cancel),
                "candidate original cancellation or deadline refused")
        self._cutoff,self._cancel,self._bootstrap=cutoff,cancel,False
        self._live()

    def write_frame(self,data):
        require(not self._bootstrap and self._write_count<MAX_FRAMES and type(data) is bytes and 0<len(data)<=LIMIT,"bounded candidate write count exceeded")
        self._write_count+=1
        self._live()
        raw=c.create_string_buffer(data)
        count=w.DWORD()
        require(self._k.WriteFile(self._write,raw,len(data),c.byref(count),None)
                and count.value==len(data),"candidate frame write refused")
        self._live()
    def read_frame(self):
        require(self._read_count<(1 if self._bootstrap else MAX_FRAMES),"bounded candidate read count exceeded")
        self._read_count+=1
        raw=c.create_string_buffer(LIMIT+1)
        count=w.DWORD()
        while True:
            self._live()
            if self._k.ReadFile(self._read,raw,len(raw),c.byref(count),None):
                require(0<count.value<=LIMIT,"candidate frame length refused")
                self._live()
                return raw.raw[:count.value]
            require(c.get_last_error()==232,"candidate frame read refused")
            remain=self._cutoff-time.monotonic_ns()
            if remain>0:
                time.sleep(min(remain/1e9,0.005))

@dataclass(frozen=True)
class CandidatePipePair:
    frames: _Frames
    child_handles: tuple
    supervisor_identity: SupervisorIdentity
    _inherited: ExitStack

    def retire_child_aliases(self):
        """Call immediately once the caller's measured child has been created."""
        self._inherited.close()

@contextmanager
def open_candidate_pipe_pair(*,cutoff,cancel):
    """Caller owns independently approved launch, exact child and original event."""
    k,n,a=_apis()
    with ExitStack() as stack, ExitStack() as child_stack:
        require(type(cutoff) is int and cutoff>time.monotonic_ns() and _cancel_clear(n,cancel),"original candidate lease absent")
        cancel_hold=_dup(k,cancel,_CANCEL,False,stack)
        child_cancel=_dup(k,cancel,_CANCEL,True,child_stack)
        supervisor=k.GetCurrentProcess()
        identity=_process(k,supervisor)
        supervisor_hold=_dup(k,supervisor,_PROCESS,False,stack)
        child_supervisor=_dup(k,supervisor,_PROCESS,True,child_stack)
        security=_local_security(k,a,stack)
        tx,rx_child=_new_direction(k,n,security,identity,stack,child_stack,False)
        rx,tx_child=_new_direction(k,n,security,identity,stack,child_stack,True)
        frames=_Frames(k,n,rx,tx,cutoff,cancel_hold,supervisor_hold,identity)
        frames._live()
        yield CandidatePipePair(frames,(rx_child,tx_child,child_supervisor,child_cancel),identity,child_stack)

def _detach_stdio(k,fd,slot,raw):
    # The host chose these explicit aliases. Never write to any of them
    # from Python logging or the verifier after wire acceptance.
    crt=c.CDLL("ucrtbase.dll")
    get=crt._get_osfhandle
    get.argtypes,get.restype=(c.c_int,),c.c_ssize_t
    cached=get(fd)
    require(k.GetStdHandle(slot)==raw and cached in (raw,-2),"candidate CRT startup alias differs")
    require(k.SetStdHandle(slot,None),"candidate std handle could not be cleared")
    if cached==-2:
        require(k.CloseHandle(raw),"candidate raw startup handle could not be closed")
    else:
        os.close(fd)
    require(k.GetStdHandle(slot) is None,"candidate std slot is still live")

@contextmanager
def accept_candidate_pipes(read_handle,write_handle,exact_supervisor_process,*,cutoff,cancel,expected_supervisor,
                           stdio_aliases=False):
    """Only a separately accepted authority supplies these inherited native handles."""
    k,n,_=_apis()
    now=time.monotonic_ns()
    handles=(read_handle,write_handle,exact_supervisor_process) if cancel is None else (
        read_handle,write_handle,exact_supervisor_process,cancel)
    rights=(_READ_PORT,_WRITE_PORT,_PROCESS,_CANCEL)[:len(handles)]
    require(type(expected_supervisor) is SupervisorIdentity and expected_supervisor.pid!=k.GetCurrentProcessId()
            and type(cutoff) is int and cutoff>now and (cancel is not None or cutoff<=now+10_000_000_000)
            and all(type(h) is int for h in handles) and len(set(handles))==len(handles)
            and all(_flags(k,h)&1 for h in handles)
            and _access(n,exact_supervisor_process,_PROCESS) and (cancel is None or _cancel_clear(n,cancel))
            and _process(k,exact_supervisor_process)==expected_supervisor,"wrong original candidate handles")
    _kernel_pipe(k,n,read_handle,server=False,reader=True,identity=expected_supervisor,inherit=1,require_own_client=True)
    _kernel_pipe(k,n,write_handle,server=False,reader=False,identity=expected_supervisor,inherit=1,require_own_client=True)
    with ExitStack() as stack:
        copies=tuple(_dup(k,h,r,False,stack) for h,r in zip(handles,rights,strict=True))
        if stdio_aliases:
            for fd,raw in enumerate(handles[:3]):
                _detach_stdio(k,fd,0xfffffff6-fd,raw)
            if cancel is not None:
                require(k.CloseHandle(cancel),"candidate inherited cancel alias could not be closed")
        else:
            for h in handles:
                require(k.CloseHandle(h),"candidate inherited alias could not be closed")
        rx,tx,supervisor=copies[:3]
        event=copies[3] if cancel is not None else None
        _kernel_pipe(k,n,rx,server=False,reader=True,identity=expected_supervisor,inherit=0,require_own_client=True)
        _kernel_pipe(k,n,tx,server=False,reader=False,identity=expected_supervisor,inherit=0,require_own_client=True)
        require(_access(n,supervisor,_PROCESS),"candidate supervisor duplicate access differs")
        frames=_Frames(k,n,rx,tx,cutoff,event,supervisor,expected_supervisor)
        frames._live()
        yield frames
