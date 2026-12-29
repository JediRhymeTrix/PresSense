"""Dedicated enrollment kickoff validation; does not acquire credentials."""
import hashlib
import json
import os
import secrets
import stat
import sys
import threading
import subprocess

from managed_alpha_solo_observer import normalize_stock_enrollment_path
from initial_alpha_linux_seals import immutable_readonly
from alpha_solo_commission import BOT_ID, BOT_LOGIN, OWNER_ID, REPO_ID, observed_run
from initial_alpha_original_transport import returned_id
from initial_alpha_commission_subject import hex_id, integer, observe_release, require, reviewed_subject
from managed_alpha_solo_observer import api_path, unique

COMMISSIONER=".github/workflows/initial-alpha-commissioning.yml"
KICKOFF=".github/workflows/initial-alpha-enrollment-kickoff.yml"
ENROLLMENT=".github/workflows/initial-alpha-enrollment.yml"

def sealed_reader_matches(fd, expected_digest):
    """Require a read-only Linux file capability with irreversible write seals."""
    if sys.platform != "linux" or type(fd) is not int or fd < 0:
        return False
    try:
        if not immutable_readonly(fd):
            return False
        meta = os.fstat(fd)
        if not stat.S_ISREG(meta.st_mode) or not 64 <= meta.st_size <= 96 * 1024 * 1024:
            return False
        header = os.pread(fd, 64, 0)
        if (len(header) != 64 or header[:7] != b"\x7fELF\x02\x01\x01"
                or header[16:18] not in (b"\x02\x00", b"\x03\x00")
                or header[18:20] != b"\x3e\x00"):
            return False
        digest = hashlib.sha256()
        offset = 0
        while offset < meta.st_size:
            block = os.pread(fd, min(131072, meta.st_size - offset), offset)
            if not block:
                return False
            digest.update(block)
            offset += len(block)
        return digest.hexdigest() == expected_digest
    except (AttributeError, ImportError, OSError, OverflowError):
        return False


class HeldEnrollmentDispatch:
    """One-shot transport held by the original protected owner kickoff.

    The supervisor, not the statement or request, must supply the scoped POST
    capability. There is deliberately no ambient credential or fallback.
    """
    def __init__(self, protected_post, durable_reserve, kickoff_id, workflow_id):
        self._lock = threading.Lock()
        self._post = protected_post
        self._reserve = durable_reserve
        self._scope = (kickoff_id, workflow_id)

    def consume(self, kickoff_id, workflow_id, recheck):
        with self._lock:
            require(callable(self._post) and callable(self._reserve)
                    and self._scope == (kickoff_id, workflow_id))
            post, self._post = self._post, None
            reserve, self._reserve = self._reserve, None
        # The commissioned transport must reserve the original attempt across
        # all host instances; an uncertain outcome is spent, never retried.
        require(reserve(REPO_ID, KICKOFF, kickoff_id, 1) is True)
        recheck()
        raw = post(api_path(f"/actions/workflows/{workflow_id}/dispatches"),
                   "2026-03-10", b'{"ref":"main"}')
        require(type(raw) is bytes and 0 < len(raw) <= 8192)
        return returned_id(raw, kickoff_id)


def preverify_kickoff(read, clock, plan, measured_reader_fd, reviewed_statement, signed_bundle, *, original_cutoff=None):
    """Check exact original and measured standalone reader without dispatch.
    The host must supply a read-only deny-write held descriptor and independently
    approved plan/run/digests, not values from the bundle or workflow inputs.
    """
    now=clock()
    require(type(reviewed_statement) is bytes and 0<len(reviewed_statement)<=8192
            and type(signed_bundle) is bytes and 0<len(signed_bundle)<=1024*1024)
    commission=reviewed_subject(reviewed_statement,plan.subject_sha256,now)
    release=commission["Authority"]["Immutable"]
    require(commission["Authority"]["WorkflowCommit"]==plan.enrollment_commit
            and all(integer(v) for v in (plan.commission_run,plan.commission_workflow,plan.commission_job,
                                        plan.kickoff_run,plan.kickoff_workflow,plan.enrollment_workflow))
            and len({plan.commission_workflow,plan.kickoff_workflow,plan.enrollment_workflow})==3
            and hex_id(plan.reader_sha256,64) and hex_id(plan.commission_commit,40)
            and hex_id(plan.enrollment_commit,40))
    def get(path):
        return read.json(api_path(path))
    origin=get(f"/actions/runs/{plan.commission_run}/attempts/1")
    kickoff=get(f"/actions/runs/{plan.kickoff_run}/attempts/1")
    job=get(f"/actions/jobs/{plan.commission_job}")
    commissioner=get(f"/actions/workflows/{plan.commission_workflow}")
    owner=get(f"/actions/workflows/{plan.kickoff_workflow}")
    enroll=get(f"/actions/workflows/{plan.enrollment_workflow}")
    require(observed_run(normalize_stock_enrollment_path(origin, COMMISSIONER, True),commissioner,COMMISSIONER,plan.commission_workflow,plan.commission_commit,BOT_ID,"Bot",BOT_LOGIN)
            and origin.get("id")==plan.commission_run and origin.get("conclusion")=="success"
            and observed_run(normalize_stock_enrollment_path(kickoff, KICKOFF, True),owner,KICKOFF,plan.kickoff_workflow,plan.enrollment_commit,OWNER_ID,"User")
            and kickoff.get("id")==plan.kickoff_run and kickoff.get("status")=="in_progress"
            and job.get("id")==plan.commission_job and job.get("run_id")==plan.commission_run
            and job.get("run_attempt")==1 and job.get("head_sha")==plan.commission_commit
            and job.get("name")=="attest" and job.get("conclusion")=="success"
            and enroll.get("id")==plan.enrollment_workflow and enroll.get("path")==ENROLLMENT
            and enroll.get("state")=="active")
    immutable=observe_release(read,release)
    bundle=json.loads(signed_bundle,object_pairs_hook=unique)
    envelope=b'{"Statement":'+reviewed_statement+b',"Bundle":'+json.dumps(bundle,ensure_ascii=True,separators=(",",":")).encode("ascii")+b"}"
    require(sys.platform == "linux" and type(measured_reader_fd) is int and measured_reader_fd >= 0)
    owned_reader_fd=os.dup(measured_reader_fd)
    try:
        require(sealed_reader_matches(owned_reader_fd, plan.reader_sha256))
        result=subprocess.run([f"/proc/self/fd/{owned_reader_fd}","--protected-initial-alpha-commission-only-v1"],
            input=envelope,stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,timeout=14,
            pass_fds=(owned_reader_fd,),env={},cwd="/")
        require(result.returncode==0 and 0<len(result.stdout)<=1024
                and sealed_reader_matches(owned_reader_fd, plan.reader_sha256))
    finally:
        os.close(owned_reader_fd)
    receipt=json.loads(result.stdout,object_pairs_hook=unique)
    # The reader pins the exact first run/commit/subject. Validate its closed
    # receipt shape separately before the actual one-shot dispatch.
    require(receipt==plan.expected_receipt and observe_release(read,release)==immutable
            and get(f"/actions/jobs/{plan.commission_job}")==job
            and get(f"/actions/runs/{plan.commission_run}/attempts/1")==origin)
    cutoff=min(commission["Expires"], now+1800)
    if original_cutoff is not None:
        require(integer(original_cutoff) and now<original_cutoff)
        cutoff=min(cutoff,original_cutoff)
    issued=clock(); require(integer(issued) and now<=issued<cutoff)
    return issued,cutoff,release,owner,enroll


def run_verified_kickoff(read, clock, plan, measured_reader_fd, reviewed_statement,
                         signed_bundle, held_dispatch, *, original_cutoff=None):
    issued,cutoff,release,owner,enroll=preverify_kickoff(
        read,clock,plan,measured_reader_fd,reviewed_statement,signed_bundle,
        original_cutoff=original_cutoff)
    def get(path):
        return read.json(api_path(path))
    nonce=secrets.token_hex(32)
    require(type(held_dispatch) is HeldEnrollmentDispatch)
    def recheck_active_owner():
        latest_owner=get(f"/actions/workflows/{plan.kickoff_workflow}")
        current=get(f"/actions/runs/{plan.kickoff_run}/attempts/1")
        branch=get("/branches/main")
        # No remote read may occur after the cutoff sample and before POST.
        checked=clock()
        require(latest_owner==owner
                and observed_run(normalize_stock_enrollment_path(current, KICKOFF, True),
                             latest_owner, KICKOFF, plan.kickoff_workflow, plan.enrollment_commit,
                             OWNER_ID,"User")
                and current.get("id")==plan.kickoff_run
                and current.get("status")=="in_progress" and current.get("conclusion") is None
                and branch.get("name")=="main" and branch.get("protected") is True
                and (branch.get("commit") or {}).get("sha")==plan.enrollment_commit
                and integer(checked) and issued<=checked<cutoff)
    child=held_dispatch.consume(plan.kickoff_run, plan.enrollment_workflow, recheck_active_owner)
    accepted=get(f"/actions/runs/{child}/attempts/1")
    require(observed_run(normalize_stock_enrollment_path(accepted, ENROLLMENT, True),
                         enroll, ENROLLMENT, plan.enrollment_workflow, plan.enrollment_commit,
                         BOT_ID,"Bot",BOT_LOGIN)
            and accepted.get("id")==child
            and accepted.get("status") in {"queued","waiting","pending","in_progress"}
            and accepted.get("conclusion") is None)
    completed=clock()
    require(integer(completed) and issued<=completed<cutoff)
    require(integer(child) and child not in (plan.commission_run,plan.kickoff_run))
    return {"schema":1,"phase":"enrollment","repository_id":REPO_ID,"ref":"refs/heads/main",
            "source":plan.enrollment_commit,"tag":release["Tag"],"scope_sha256":plan.subject_sha256,
            "release_id":release["ReleaseID"],"release_source":release["Commit"],
            "kickoff_id":plan.kickoff_run,"kickoff_attempt":1,"child_id":child,"child_attempt":1,
            "nonce":nonce,"issued":issued,"expires":cutoff}