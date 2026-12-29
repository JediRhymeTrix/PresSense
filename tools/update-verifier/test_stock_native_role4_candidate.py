"""Native scope kernel checks, no protected approval or candidate link fixtures."""
import os
import subprocess
import sys
import time
from dataclasses import replace
from unittest import TestCase, main, skipUnless
from unittest.mock import Mock, patch

import stock_native_role4_candidate as boot


class NativeRole4Tests(TestCase):
    def proposal(self):
        wall=time.time_ns()//10**9
        mono=time.monotonic_ns()
        expected=boot.custody.canonical(dict(schema=boot.SCHEMA,repo_id=boot.REPO_ID,source="a"*40,tree="b"*40,
                           kickoff=31,review_run=32,review_job=33,review_sha256="c"*64,
                           runner_sid="S-1-5-21-1-2-3-4",expires=wall+30,monotonic_cutoff_ns=mono+15*10**9,
                           supervisor_pid=55,supervisor_birth=999))
        return expected,wall,mono

    def test_exact_native_original_must_match_exact_detached_review(self):
        raw,wall,mono=self.proposal()
        p=boot.reviewed_record(raw,boot.core.digest(raw),wall,mono)
        fields={k:"e"*64 for k in ("verifier_archive_sha256","go_exe_sha256","go_toolchain_archive_sha256",
                           "go_toolchain_projection_sha256","dependencies_sha256","go_mod_sha256","go_sum_sha256")}
        actual=boot.ReviewedLink(source=p["source"],tree=p["tree"],commissioner_workflow=137,
                  commissioner_blob="f"*40,verifier_source=p["source"],go_version="go1.27.3 windows/amd64",
                  plan_sha256=p["review_sha256"],run=p["review_run"],job=p["review_job"],expires=wall+60,**fields)
        self.assertTrue(boot.matches_review(p,actual))
        for different in (replace(actual,run=42),replace(actual,job=43),replace(actual,plan_sha256="d"*64),
                          replace(actual,tree="9"*40),replace(actual,expires=wall+10)):
            self.assertFalse(boot.matches_review(p,different))
        with self.assertRaisesRegex(ValueError,"independently approved"):
            boot.reviewed_record(raw,"f"*64,wall,mono)
        with self.assertRaisesRegex(ValueError,"expired"):
            boot.reviewed_record(raw,boot.core.digest(raw),wall+30,mono)

    def test_missing_supervisor_refuses_before_path_or_link(self):
        reader=Mock()
        with patch.object(boot.linker,"hold_candidate_measurement") as link:
            with self.assertRaisesRegex(ValueError,"genuine held"):
                with boot.hold_original_role4_candidate(reader,mount=None,record_sha256=None,
                                                         original_job=None,supervisor=None):
                    self.fail("unapproved original was accepted")
            reader.assert_not_called()
            link.assert_not_called()

    @skipUnless(os.name=="nt","requires actual Windows kernel comparison")
    def test_same_object_requires_an_actual_kernel_alias(self):
        import ctypes as c
        from ctypes import wintypes as w
        import _winapi
        k=c.WinDLL("kernel32",use_last_error=True)
        create=k.CreateEventW
        create.argtypes=(w.LPVOID,w.BOOL,w.BOOL,w.LPCWSTR)
        create.restype=w.HANDLE
        job=k.CreateJobObjectW
        job.argtypes=(w.LPVOID,w.LPCWSTR)
        job.restype=w.HANDLE
        process=k.GetCurrentProcess
        process.restype=w.HANDLE
        handles=[]
        try:
            one,two=(create(None,True,False,None) for _ in range(2))
            handles.extend((one,two))
            self.assertTrue(one and two)
            twin=_winapi.DuplicateHandle(process(),one,process(),0x100001,False,0)
            handles.append(twin)
            self.assertNotEqual(one,twin)
            self.assertTrue(boot.same_kernel_object(one,twin))
            self.assertFalse(boot.same_kernel_object(one,two))
            first,other=job(None,None),job(None,None)
            handles.extend((first,other))
            self.assertTrue(first and other)
            job_twin=_winapi.DuplicateHandle(process(),first,process(),4,False,0)
            handles.append(job_twin)
            self.assertTrue(boot.same_kernel_object(first,job_twin))
            self.assertFalse(boot.same_kernel_object(first,other))
        finally:
            for handle in reversed(handles):
                if handle:
                    _winapi.CloseHandle(handle)


    @skipUnless(os.name=="nt","requires a neutral real Windows process")
    def test_exact_supervisor_birth_and_natural_liveness_are_required(self):
        import ctypes as c
        from ctypes import wintypes as w
        import _winapi
        k=c.WinDLL("kernel32",use_last_error=True)
        get=k.OpenProcess
        get.argtypes=(w.DWORD,w.BOOL,w.DWORD)
        get.restype=w.HANDLE
        gather=k.GetProcessTimes
        gather.argtypes=(w.HANDLE,)+((c.POINTER(w.FILETIME),)*4)
        gather.restype=w.BOOL
        with subprocess.Popen([sys.executable,"-I","-S","-c","import time; time.sleep(10)"],
                              creationflags=subprocess.CREATE_NO_WINDOW) as neutral:
            h=None
            try:
                h=get(0x101000,False,neutral.pid)
                self.assertTrue(h)
                born,done,kcpu,ucpu=[w.FILETIME() for _ in range(4)]
                self.assertTrue(gather(h,*(c.byref(x) for x in (born,done,kcpu,ucpu))))
                birth=(born.dwHighDateTime<<32)|born.dwLowDateTime
                self.assertTrue(boot._operator_now(h,neutral.pid,birth))
                self.assertFalse(boot._operator_now(h,neutral.pid,birth+1))
                neutral.terminate()
                neutral.wait(timeout=5)
                self.assertFalse(boot._operator_now(h,neutral.pid,birth))
            finally:
                if neutral.poll() is None:
                    neutral.terminate()
                    neutral.wait(timeout=5)
                if h:
                    _winapi.CloseHandle(h)


if __name__=="__main__":
    main()
