"""Job-owning Windows parent of the private Role4 candidate, never a signer."""
from contextlib import ExitStack
from dataclasses import dataclass
from enum import Enum
import hashlib
import json
import os
import sys
from pathlib import Path
import time

import build_detached_stock_role4 as linker
from hosted_owner_original import REPO_ID,pin
from managed_alpha_solo_observer import api_path
import package_reviewed_windows_pair as custody
import package_windows as core
from reviewed_product_build_inputs import current_runner_sid
from stock_hosted_role4_protocol import BOOT,serve_parent
from stock_native_role4_candidate import BASE,RECORD,SCHEMA
from stock_role4_hosted_origin import observe_hosted_candidate_material
from stock_role4_worker_inventory import WORKER_FILES
from stock_role4_win_child import ROLE_WORKER_CUTOFF_NS


WORKER=Path("tools/update-verifier/stock_hosted_role4_worker.py")
ASSETS="approved-role4-worker-assets.json"
WORKER_INVENTORY="worker-inventory.json"
PYTHON_INVENTORY="python-inventory.json"
MAX_ACTUAL_WINDOW=ROLE_WORKER_CUTOFF_NS//10**9

class CandidatePhase(Enum):
    SETUP="runner-setup"
    ORIGINAL="original-readback"
    MATERIAL="held-inputs"
    TRANSPORT="native-transport"
    RECORD="sealed-original-record"
    PRELAUNCH="prelaunch-original-readback"
    START="private-worker-start"
    PROTOCOL="private-worker-protocol"
    RETIRE="private-worker-retirement"
    FINAL_ORIGINAL="final-original-readback"
    METADATA="metadata-retention"


def _git_blob(body):
    return hashlib.sha1(f"blob {len(body)}\0".encode()+body).hexdigest()


def assets(raw,digest,review):
    fields={"schema","source","tree","review_run","worker_inventory_sha256","python_inventory_sha256","python_sha256"}
    core.require(0<len(raw)<=8192 and pin(digest,64) and core.digest(raw)==digest,
                 "native Role4 worker source and interpreter are not separately approved")
    value=json.loads(raw,object_pairs_hook=core.unique)
    core.require(type(value) is dict and set(value)==fields and raw==custody.canonical(value)
                 and value["schema"]=="presense-hosted-role4-worker-assets-v1"
                 and (value["source"],value["tree"],value["review_run"])==(review.source,review.tree,review.run)
                 and all(pin(value[k],64) for k in fields if k.endswith("_sha256")),
                 "native worker assets differ from exact source/review")
    return value


def _hold_worker_git(stack,mount,files,p,review,read):
    worker=mount/"worker"
    data=custody.plain_read(files,WORKER_INVENTORY,linker.MANIFEST_MAX)
    linker._hold_tree(stack,worker,data,p["worker_inventory_sha256"],"role4-worker")
    rows=json.loads(data,object_pairs_hook=core.unique)["files"]
    official=read.json(api_path(f"/git/trees/{review.tree}?recursive=1"))
    core.require(official.get("sha")==review.tree and official.get("truncated") is False
                 and type(official.get("tree")) is list,"exact tracked worker source inventory unavailable")
    entries={item.get("path"):item for item in official["tree"]}
    core.require(len(entries)==len(official["tree"]) and set(rows)==WORKER_FILES,"unexpected executable content in the worker source projection")
    for name,(size,_) in rows.items():
        entry=entries.get(name,{})
        with (worker/name).open("rb") as opened:
            body=opened.read(size+1)
        core.require(entry.get("type")=="blob" and entry.get("mode") in {"100644","100755"}
                     and len(body)==size and entry.get("sha")==_git_blob(body),
                     "physical worker source leaf is not at the protected original commit")
    return worker/WORKER


def _hold_python(stack,mount,files,p):
    python=mount/"python"
    raw=custody.plain_read(files,PYTHON_INVENTORY,linker.MANIFEST_MAX)
    linker._hold_tree(stack,python,raw,p["python_inventory_sha256"],"role4-python")
    _,held=stack.enter_context(core.windows_stage(python,directory_check=custody.admin_owned_handle,
                                                 file_check=custody.admin_owned_handle))
    image=held("python.exe")
    core.validate_pe(image)
    core.require(core.sample(image,128*1024**2)[1]==p["python_sha256"],"wrong native worker interpreter")
    # Exact isolated portable configuration, no site import or unmeasured outside module path.
    entries=json.loads(raw,object_pairs_hook=core.unique)["files"]
    maps=[name for name in entries if name.endswith("._pth")]
    core.require(len(maps)==1 and "/" not in maps[0],"exact portable Python import path required")
    config=custody.plain_read(held,maps[0],1024).decode("ascii").splitlines()
    allowed={".","Lib","DLLs","python312.zip"}
    core.require(bool(config) and len(config)==len(set(config)) and set(config)<=allowed
                 and ({"Lib","python312.zip"}&set(config)),"portable Python import path escapes its own held root")
    return python/"python.exe"


def write_original_record(mount,review,windows_identity,*,expires,kickoff,deadline_ns,seal_entry,current):
    """Create just the native binding from independently checked approval and actual supervisor birth."""
    pid,session,birth=(windows_identity.pid,windows_identity.session,windows_identity.creation_filetime)
    core.require(pid==os.getpid() and type(session) is int and session>=0 and type(birth) is int and birth>0,
                 "native Role4 parent did not measure its own process")
    location=mount/"candidate-approval"
    core.require(not location.exists() and callable(seal_entry) and current() is True,
                 "native Role4 candidate mount already used or original elapsed")
    location.mkdir()
    record=location/RECORD
    # Child independently checks exact canonical bytes and the sealed namespace.
    raw=custody.canonical(dict(schema=SCHEMA,repo_id=REPO_ID,source=review.source,tree=review.tree,kickoff=kickoff,
              review_run=review.run,review_job=review.job,review_sha256=review.plan_sha256,
              runner_sid=current_runner_sid(),expires=expires,monotonic_cutoff_ns=deadline_ns,
              supervisor_pid=pid,supervisor_birth=birth))
    core.require(current() is True,"native Role4 original closed before record creation")
    with record.open("xb") as opened:
        opened.write(raw)
        opened.flush()
        os.fsync(opened.fileno())
    core.require(current() is True,"native Role4 original closed before sealing")
    seal_entry(record,location,directory=False)
    seal_entry(location,location,directory=True)
    core.require(current() is True,"native Role4 original closed during sealing")
    return core.digest(raw)


def child_window(outer_expires, outer_deadline_ns, wall_ns, monotonic_ns):
    """Narrow the retained original once; the worker cannot renew either clock."""
    core.require(all(type(x) is int for x in (outer_expires, outer_deadline_ns, wall_ns, monotonic_ns))
                 and 0 < wall_ns < outer_expires * 10**9 and 0 <= monotonic_ns < outer_deadline_ns,
                 "native Role4 original expired before child deadline selection")
    remaining_ns = min(outer_expires * 10**9 - wall_ns, outer_deadline_ns - monotonic_ns,
                       ROLE_WORKER_CUTOFF_NS)
    child_expires = (wall_ns + remaining_ns) // 10**9
    child_deadline_ns = monotonic_ns + child_expires * 10**9 - wall_ns
    core.require(monotonic_ns < child_deadline_ns <= outer_deadline_ns and child_expires <= outer_expires,
                 "native Role4 worker has no whole-second approved finish time")
    return child_expires, child_deadline_ns


def run_hosted_role4_candidate(read,env,*,seal_entry,capture_result,progress=None):
    """Existing read-only GitHub caller runs one Windows candidate: only its metadata ever leaves."""
    from stock_candidate_pipe_transport import open_candidate_pipe_pair
    from stock_role4_win_child import own_role4_cancel,start_role_worker

    def phase(value):
        if progress is not None:
            progress[0]=value

    core.require(os.name=="nt" and callable(capture_result),"candidate parent requires the original Windows guest and metadata output")
    phase(CandidatePhase.ORIGINAL)
    original=observe_hosted_candidate_material(read,env,time.time)
    kickoff,review,asset_digest=original.review_kickoff,original.review,original.assets_sha256
    begun_wall,begun_mono=time.time_ns(),time.monotonic_ns()
    expires=min(review.expires,original.expires,(begun_wall//10**9)+MAX_ACTUAL_WINDOW)
    deadline_ns=begun_mono+expires*10**9-begun_wall
    mount=BASE/str(review.run)

    def current():
        now,mono=time.time_ns(),time.monotonic_ns()
        custody.require_window(begun_wall,begun_mono,begun_wall,begun_mono,expires,now,mono)
        core.require(mono<deadline_ns,"native Role4 candidate window ended")
        return True

    def observe():
        current()
        check=observe_hosted_candidate_material(read,env,time.time)
        core.require(check==original and current() is True,"hosted Windows candidate original changed")
        return check.review

    phase(CandidatePhase.MATERIAL)
    core.require(os.name=="nt" and mount.resolve(strict=True)==mount,"independent Windows candidate material is not mounted")
    with ExitStack() as stack:
        stack.enter_context(core.windows_stage(mount,directory_check=custody.admin_owned_handle))
        _,files=stack.enter_context(core.windows_stage(mount/"host-approval",directory_check=custody.admin_owned_handle,
                                                       file_check=custody.admin_owned_handle))
        policy=assets(custody.plain_read(files,ASSETS,8192),asset_digest,review)
        script=_hold_worker_git(stack,mount,files,policy,review,read)
        executable=_hold_python(stack,mount,files,policy)
        core.require(Path(sys.executable).resolve(strict=True)==executable,
                     "the hosted parent did not run the exact independently held interpreter")
        current()
        phase(CandidatePhase.TRANSPORT)
        child_expires, child_deadline_ns = child_window(expires, deadline_ns, time.time_ns(), time.monotonic_ns())

        def child_current():
            current()
            core.require(time.time_ns() < child_expires * 10**9 and time.monotonic_ns() < child_deadline_ns,
                         "native Role4 worker deadline ended")
            return True

        def observe_child():
            child_current()
            value = observe()
            child_current()
            return value

        cancel,query_cancel=stack.enter_context(own_role4_cancel())
        pair=stack.enter_context(open_candidate_pipe_pair(cutoff=child_deadline_ns,cancel=query_cancel))
        stdin,stdout,supervisor,_=pair.child_handles
        phase(CandidatePhase.RECORD)
        digest=write_original_record(mount,review,pair.supervisor_identity,expires=child_expires,kickoff=kickoff,
                                     deadline_ns=child_deadline_ns,seal_entry=seal_entry,current=child_current)
        phase(CandidatePhase.PRELAUNCH)
        prelaunch_review=observe_child()
        phase(CandidatePhase.START)
        worker=stack.enter_context(start_role_worker(executable,script,cwd=mount,
                    stdin_read=stdin,stdout_write=stdout,supervisor=supervisor,deadline_ns=child_deadline_ns,cancel=cancel))
        pair.retire_child_aliases()
        frame=custody.canonical(dict(schema=BOOT,run=review.run,kickoff=kickoff,record_sha256=digest,
              source=review.source,tree=review.tree,review_sha256=review.plan_sha256,cutoff_ns=child_deadline_ns,
              job=worker.job_aliases[0],job_twin=worker.job_aliases[1],
              cancel=worker.cancel_aliases[0],cancel_twin=worker.cancel_aliases[1]))
        phase(CandidatePhase.PROTOCOL)
        measurement=serve_parent(pair.frames,frame,prelaunch_review,observe_child,child_current)
        phase(CandidatePhase.RETIRE)
        core.require(worker.finish()==0,"actual native candidate worker did not retire normally")
        phase(CandidatePhase.FINAL_ORIGINAL)
        observe()
        core.require(current(),"candidate original elapsed before metadata")
        phase(CandidatePhase.METADATA)
        capture_result(original,measurement)
        core.require(current(),"candidate original elapsed during metadata")
        return measurement
