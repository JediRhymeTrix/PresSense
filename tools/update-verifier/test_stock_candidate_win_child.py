"""Windows neutral process-tree fixtures for candidate compiler cancellation."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
from unittest import TestCase, main, skipUnless


@skipUnless(os.name=="nt","Windows Job and real kernel signal fixture")
class CandidateDescendantWin32(TestCase):
    def test_child_success_and_exact_tree_stopped_by_each_original_exit_signal(self):
        import _winapi
        import ctypes as c
        from ctypes import wintypes as w
        k=c.WinDLL("kernel32",use_last_error=True)
        def bind(name,result,*args):
            f=getattr(k,name)
            f.restype,f.argtypes=result,args
            return f
        class Basic(c.Structure):
            _fields_=[("p",c.c_longlong),("j",c.c_longlong),("flags",w.DWORD),("minimum",c.c_size_t),
                ("maximum",c.c_size_t),("active",w.DWORD),("affinity",c.c_size_t),
                ("priority",w.DWORD),("schedule",w.DWORD)]
        class Extended(c.Structure):
            _fields_=[("basic",Basic),("io",c.c_uint64*6),("memory",c.c_size_t*4)]
        current=bind("GetCurrentProcess",w.HANDLE)
        create_job=bind("CreateJobObjectW",w.HANDLE,w.LPVOID,w.LPCWSTR)
        set_job=bind("SetInformationJobObject",w.BOOL,w.HANDLE,c.c_int,w.LPVOID,w.DWORD)
        assign=bind("AssignProcessToJobObject",w.BOOL,w.HANDLE,w.HANDLE)
        create_event=bind("CreateEventW",w.HANDLE,w.LPVOID,w.BOOL,w.BOOL,w.LPCWSTR)
        open_process=bind("OpenProcess",w.HANDLE,w.DWORD,w.BOOL,w.DWORD)
        set_event=bind("SetEvent",w.BOOL,w.HANDLE)
        resume=bind("ResumeThread",w.DWORD,w.HANDLE)
        root=Path(__file__).resolve().parents[2]
        exe=sys.executable
        paths=[str(root/"tools/update-verifier"),str(root/"tools/managed-update")]
        child_src=(
            "import os,sys,subprocess,time;"
            "worker=subprocess.Popen([sys.executable,'-I','-S','-c','import time;time.sleep(30)']);"
            "tmp=sys.argv[1]+'.tmp';open(tmp,'w').write(str(worker.pid));os.replace(tmp,sys.argv[1]);time.sleep(30)"
        )
        runner_source=(
            "import os,sys,time;from pathlib import Path;"
            f"sys.path[:0]={paths!r};"
            "from stock_candidate_win_child import _run_private_descendant as run;"
            "job,event,owner=map(int,sys.argv[1:4]);scratch=Path(sys.argv[4]);mode=sys.argv[5];"
            "env={k:os.environ[k] for k in ('SystemRoot','WINDIR') if k in os.environ};"
            "cmd=[sys.executable,'-I','-S','-c','print(123)'] if mode=='natural' else "
            f"[sys.executable,'-I','-S','-c',{child_src!r},str(scratch/'grandchild.pid')];"
            "\ntry:\n"
            " result=run(cmd,cwd=scratch,env=env,scratch=scratch,deadline_ns=time.monotonic_ns()+(1500000000 if mode=='deadline' else 8000000000),outer_job=job,cancel=event,supervisor=owner)\n"
            " sys.exit(0 if mode=='natural' and result.strip()==b'123' else 3)\n"
            "except ValueError as failure:\n"
            " (scratch/'neutral-reason.txt').write_text(str(failure));\n"
            " sys.exit(0 if mode!='natural' and 'cancelled, supervisor exited' in str(failure) else 4)\n"
        )
        for mode in ("natural","cancel","supervisor-exit","deadline"):
            with self.subTest(mode=mode), tempfile.TemporaryDirectory() as folder:
                scratch=Path(folder)
                handles=[]
                supervisor=subprocess.Popen([exe,"-I","-S","-c","import time;time.sleep(30)"],
                                             creationflags=subprocess.CREATE_NO_WINDOW)
                try:
                    job=create_job(None,None)
                    self.assertTrue(job)
                    handles.append(job)
                    limit=Extended()
                    limit.basic.flags=0x2000
                    self.assertTrue(set_job(job,9,c.byref(limit),c.sizeof(limit)),c.get_last_error())
                    cancel=create_event(None,True,False,None)
                    self.assertTrue(cancel)
                    handles.append(cancel)
                    supervisor_handle=open_process(0x101000,False,supervisor.pid)
                    self.assertTrue(supervisor_handle)
                    handles.append(supervisor_handle)
                    aliases=[_winapi.DuplicateHandle(current(),h,current(),rights,True,0)
                             for h,rights in ((job,4),(cancel,0x100001),(supervisor_handle,0x101000))]
                    handles.extend(aliases)
                    si=subprocess.STARTUPINFO(lpAttributeList={"handle_list":aliases})
                    args=[exe,"-I","-S","-B","-c",runner_source,*map(str,aliases),str(scratch),mode]
                    process,thread,_,_=_winapi.CreateProcess(exe,subprocess.list2cmdline(args),None,None,True,
                             0x4|subprocess.DETACHED_PROCESS,None,str(scratch),si)
                    handles.extend((process,thread))
                    self.assertTrue(assign(job,process),c.get_last_error())
                    self.assertEqual(resume(thread),1)
                    leaf=None
                    if mode!="natural":
                        marker=scratch/"grandchild.pid"
                        until=time.monotonic()+5
                        while not marker.is_file() and time.monotonic()<until and _winapi.WaitForSingleObject(process,0)==0x102:
                            time.sleep(0.03)
                        reason=scratch/"neutral-reason.txt"
                        self.assertTrue(marker.is_file(),reason.read_text() if reason.is_file() else _winapi.GetExitCodeProcess(process))
                        leaf=open_process(0x101000,False,int(marker.read_text()))
                        self.assertTrue(leaf)
                        handles.append(leaf)
                        self.assertEqual(_winapi.WaitForSingleObject(leaf,0),0x102)
                        if mode=="cancel":
                            self.assertTrue(set_event(cancel))
                        elif mode=="supervisor-exit":
                            supervisor.terminate()
                            supervisor.wait(timeout=4)
                    self.assertEqual(_winapi.WaitForSingleObject(process,5000),0)
                    reason=scratch/"neutral-reason.txt"
                    self.assertEqual(_winapi.GetExitCodeProcess(process),0,reason.read_text() if reason.is_file() else "")
                    if leaf:
                        self.assertEqual(_winapi.WaitForSingleObject(leaf,1500),0)
                finally:
                    if supervisor.poll() is None:
                        supervisor.terminate()
                        supervisor.wait(timeout=4)
                    for handle in reversed(handles):
                        _winapi.CloseHandle(handle)


if __name__=="__main__":
    main()
