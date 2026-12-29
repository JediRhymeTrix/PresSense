"""Fixed credential-free child of the measured Windows Role4 candidate parent."""
import os
from pathlib import Path
import sys
import time


def main():
    # The independently held parent binds these exact script and interpreter
    # bytes before CreateProcess. No shell command, path or credential is input.
    if (os.name!="nt" or sys.argv[1:]!=["--role4-worker"] or
            not sys.flags.isolated or not sys.flags.no_site or not sys.dont_write_bytecode or
            not {key.upper() for key in os.environ}<={"SYSTEMROOT","WINDIR"}):
        return 1
    tools=Path(__file__).resolve().parents[1]
    sys.path[:0]=[str(tools/"update-verifier"),str(tools/"managed-update")]

    import ctypes as c
    from ctypes import wintypes as w
    from build_detached_stock_role4 import HeldRole4CandidateJob
    from stock_candidate_pipe_transport import accept_candidate_pipes,supervisor_identity
    from stock_hosted_role4_protocol import boot,read_from_parent
    from stock_native_role4_candidate import BASE,HeldSupervisorReview,hold_original_role4_candidate

    k=c.WinDLL("kernel32",use_last_error=True)
    std=k.GetStdHandle
    std.argtypes=(w.DWORD,)
    std.restype=w.HANDLE
    stdin,stdout,operator=(std(w.DWORD(which).value) for which in (-10,-11,-12))
    # Actual inherited process plus physical pipe peer corroboration before
    # parsing a bounded boot frame; this does not establish Role4 authority.
    actual=supervisor_identity(operator)
    initial_cutoff=time.monotonic_ns()+8*10**9
    with accept_candidate_pipes(stdin,stdout,operator,cutoff=initial_cutoff,cancel=None,
                                expected_supervisor=actual,stdio_aliases=True) as frames:
        p=boot(frames.read_frame())
        native=HeldRole4CandidateJob(p["job"],p["cancel"],p["cutoff_ns"])
        native.remaining()
        frames.bind_original(p["cutoff_ns"],p["cancel"])
        parent=HeldSupervisorReview(p["job_twin"],p["cancel_twin"],frames.supervisor_handle)
        mount=BASE/str(p["run"])
        with hold_original_role4_candidate(None,mount=mount,record_sha256=p["record_sha256"],original_job=native,
                         supervisor=parent,read_review=lambda:read_from_parent(frames,p),expected_kickoff=p['kickoff']) as (_,measurement):
            retained=measurement
        # All post-link independent readbacks and candidate binary cleanup must
        # finish before parent can see the sole exported metadata frame.
        native.remaining()
        frames.write_frame(retained)
    return 0


if __name__=="__main__":
    # Standard handles are native protocol only, never print errors to them.
    try:
        status=main()
    except Exception:
        status=1
    raise SystemExit(status)
