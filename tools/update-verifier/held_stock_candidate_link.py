"""Reproduce a reviewed Role4 image and link the first stock candidate in its own Job.

Only the actual original with the independently awarded provider source can call
this module. It never runs the resulting issuer, creates FIRST evidence, or
accepts a previously transported verifier executable.
"""
from contextlib import ExitStack, contextmanager
import ctypes
import os
from pathlib import Path
import time

import build_detached_stock_role4 as role4
from held_product_projection import hold_projection
from hosted_owner_original import pin,require
import package_reviewed_windows_pair as custody
import package_windows as core
from stock_candidate_win_child import _run_private_descendant
from stock_native_role4_candidate import _operator_now


CMAKE_TARGET="pressense-reviewed-stock-first-issuer"
PROVIDER="reviewed-stock-provider.cpp"
OWNER_REVIEW="reviewed-stock-first-prelink-approval.json"
ROLE4_MEASUREMENT_SCOPE=frozenset({"source","tree","run","workflow","workflow_blob","native_kickoff",
                                  "review_kickoff","review_run","artifact","outer_sha256","report_sha256"})


def _system_directory():
    from ctypes import wintypes as w
    api=ctypes.WinDLL("kernel32",use_last_error=True).GetWindowsDirectoryW
    api.argtypes=(w.LPWSTR,w.UINT)
    api.restype=w.UINT
    buffer=ctypes.create_unicode_buffer(32768)
    require(0<api(buffer,len(buffer))<len(buffer),"cannot address the native Windows compiler scope")
    return Path(buffer.value)


@contextmanager
def hold_first_stock_issuer_candidate(read, *, source, tree, projection, policy_root, work,
        projection_sha256, prelink_owner_sha256, candidate_measurement_scope, role4_run, role4_kickoff,
        original_job, original_supervisor, supervisor_pid, supervisor_birth, original_current, seal_relinked_file):
    """Hold both actual outputs only long enough for the protected caller to measure.

    The caller supplies a live, independently authenticated Job/cancel/supervisor,
    exact source+compiler policy bytes, a fresh three-directory private namespace,
    and the separately reviewed operator C++ source. The old candidate measurement
    pins byte identity only. The current detached Role4 approval still authorizes
    the new same-run compilation and the new stock prelink approval is distinct.
    """
    require(os.name=="nt" and type(original_job) is role4.HeldRole4CandidateJob
            and callable(original_current) and callable(seal_relinked_file)
            and pin(source,40) and pin(tree,40) and pin(projection_sha256,64) and pin(prelink_owner_sha256,64),
            "no actual approved original Windows stock issuer link")
    def remaining():
        original_job.remaining()
        require(original_current() is True
                and _operator_now(original_supervisor,supervisor_pid,supervisor_birth),
                "original issuer candidate Job or measured custodian ended")
        return original_job.remaining()
    def current():
        return remaining()>0
    require(current() and type(candidate_measurement_scope) is dict
            and set(candidate_measurement_scope)==ROLE4_MEASUREMENT_SCOPE
            and (candidate_measurement_scope["source"],candidate_measurement_scope["tree"])==(source,tree),
            "no independently selected same-C candidate measurement")
    paths=(projection,policy_root,work)
    require(all(isinstance(p,Path) and p.is_absolute() and p.resolve(strict=True)==p and p.is_dir()
                and not any(mark in p.as_posix() for mark in (";","$<",chr(10),chr(13),'"')) for p in paths)
            and all(not a.is_relative_to(b) and not b.is_relative_to(a)
                    for i,a in enumerate(paths) for b in paths[i+1:]),"inexact or overlapping original native inputs")
    from reviewed_stock_issuer_prelink import hold_reviewed_stock_issuer_prelink
    from stock_role4_candidate_measurement import read_candidate_measurement
    expected=read_candidate_measurement(read,**candidate_measurement_scope,clock=time.time)
    role,prelink,link=(work/x for x in ("role4-relink","stock-prelink","stock-issuer-build"))
    admin=custody.admin_owned_handle
    with ExitStack() as held:
        _,policy=held.enter_context(core.windows_stage(policy_root,directory_check=admin,file_check=admin))
        names,_=held.enter_context(core.windows_stage(work,directory_check=admin))
        require(set(names())=={p.name for p in (role,prelink,link)},"wrong original stock work root inventory")
        for directory in (role,prelink,link):
            listing,_=held.enter_context(core.windows_stage(directory,directory_check=admin))
            require(not listing(),"stock issuer candidate work root was previously used")
        original_review=custody.plain_read(policy,OWNER_REVIEW,4096)
        require(core.digest(original_review)==prelink_owner_sha256 and current(),
                "independent stock prelink input review differs")
        held_projected=held.enter_context(hold_projection(projection,policy,projection_sha256,source,tree,stock_go=True))

        def child(argv,*,cwd,env,scratch,deadline_ns):
            require(current(),"original stock descendant scope expired")
            return _run_private_descendant(argv,cwd=cwd,env=env,scratch=scratch,
                deadline_ns=min(deadline_ns,original_job.monotonic_cutoff_ns),outer_job=original_job.job,
                cancel=original_job.cancel,supervisor=original_supervisor)
        role_path,report=role4.build_projected_once(read,run=role4_run,kickoff=role4_kickoff,source=source,tree=tree,
                          root=projection,work=role,policy_files=policy,
                          projection_sha256=projection_sha256,original_job_current=current,
                          remaining=remaining,native_child=child)
        require(role_path==role/role4.ROLE4 and report["commissioner_source"]==source
                and report["verifier_source"]==source and current(),"Role4 did not come from this exact same-run link")
        seal_relinked_file(role_path,role)
        _,files=held.enter_context(core.windows_stage(role,directory_check=admin,file_check=admin))
        role_image=files(role4.ROLE4)
        expected.verify_held(role_image)
        role_image.seek(0)
        with hold_reviewed_stock_issuer_prelink(owner_review_raw=original_review,
                expected_owner_review_sha256=prelink_owner_sha256,candidate_role4_raw=expected.candidate_raw,
                role4_path=role_path,provider_path=policy_root/PROVIDER,work=prelink,current=current) as plan:
            require((plan.source,plan.tree)==(source,tree) and current(),"prelink and original source disagree")
            checkout=projection/"source"
            native=link/"native"
            cmake,ninja,toolchain=(projection/x for x in
                     ("cmake/bin/cmake.exe","ninja/ninja.exe","vc/pressense-x64-toolchain.cmake"))
            require(all(x.relative_to(projection).as_posix() in held_projected for x in (cmake,ninja,toolchain)),
                    "approved held native compiler projection is incomplete")
            win=_system_directory()
            env=dict(SystemRoot=str(win),WINDIR=str(win),TEMP=str(link),TMP=str(link),USERPROFILE=str(link),
                     PATH=os.pathsep.join(map(str,(projection/"vc/bin",projection/"sdk/bin",win/"System32",win))),
                     PRESSENSE_REVIEWED_TOOLCHAIN_ROOT=str(projection))
            def run(*arguments):
                now=time.monotonic_ns()
                allowance=min(180.,remaining())
                require(allowance>0,"original stock candidate compiler budget expired")
                child([cmake,*arguments],cwd=checkout,env=env,scratch=link,deadline_ns=now+int(allowance*10**9))
            run("-S",checkout,"-B",native,"-G","Ninja","-DCMAKE_BUILD_TYPE=Release",
                "-DCMAKE_MAKE_PROGRAM="+ninja.as_posix(),"-DCMAKE_TOOLCHAIN_FILE="+toolchain.as_posix(),
                "-DPRESSENSE_CAMERA_DEPS="+(projection/"sdk/camera").as_posix(),"-DBUILD_TESTING=OFF",*plan.cmake_flags())
            run("--build",native,"--config","Release","--target",CMAKE_TARGET)
            output=native/"reviewed-stock-first-issuer/Release/pressense-launcher.exe"
            _,results=held.enter_context(core.windows_stage(output.parent))
            launcher=results(output.name)
            core.validate_pe(launcher)
            size,sha,_=core.sample(launcher,128*1024**2)
            expected.verify_held(plan.held_role4)
            require(current() and 90<=size and sha!=report["sha256"],"exact first stock candidate output not retained")
            yield launcher,dict(bytes=size,sha256=sha,source=source,tree=tree,admission=False)
            require(current() and core.sample(launcher,128*1024**2)[:2]==(size,sha),
                    "stock issuer candidate changed during the original hold")
