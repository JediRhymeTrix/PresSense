"""Fixed original hosted Windows parent; never outputs a PE or approval."""
import json
import os
from pathlib import Path
import runpy
import sys


ROOT=Path(__file__).resolve().parents[2]
sys.path[:0]=[str(ROOT/"tools/update-verifier"),str(ROOT/"tools/managed-update")]

from hosted_owner_original import REPO_ID,canonical,count,require,unique
from initial_alpha_commission_intake import ScopeRead
from stock_native_role4_candidate import BASE,RECORD
from stock_role4_hosted_origin import FLOW,JOB,REPO,REF,HostedCandidate
from stock_hosted_role4_protocol import result_packet
from stock_hosted_role4_parent import CandidatePhase,run_hosted_role4_candidate


MEASUREMENT="presense-role4-native-candidate-measurement-v1"
MEASUREMENT_LEAF=MEASUREMENT+".json"


def result_record(scope,candidate):
    require(type(scope) is HostedCandidate and all(count(x) for x in (scope.run,scope.workflow,scope.job,
                scope.native_kickoff,scope.review_kickoff,scope.review.run)) and
            len({scope.run,scope.native_kickoff,scope.review_kickoff,scope.review.run})==4,
            "not the exact original native candidate metadata scope")
    r=scope.review
    packet={"run":r.run,"source":r.source,"review_sha256":r.plan_sha256}
    result_packet(packet,r,candidate)
    return canonical(dict(schema=MEASUREMENT,repo_id=REPO_ID,source=r.source,tree=r.tree,run=scope.run,
           attempt=1,workflow=scope.workflow,job=scope.job,native_kickoff=scope.native_kickoff,
           review_kickoff=scope.review_kickoff,review_run=r.run,
           candidate=json.loads(candidate,object_pairs_hook=unique)))


def retain_exact_metadata(root,scope,candidate):
    require(root.is_absolute() and root.resolve(strict=True)==root and root.is_dir(),
            "candidate measurement requires original runner scratch")
    raw=result_record(scope,candidate)
    require(0<len(raw)<=4096,"candidate measurement exceeded metadata bound")
    with (root/MEASUREMENT_LEAF).open("xb") as out:
        require(out.write(raw)==len(raw),"candidate metadata write was incomplete")
        out.flush()
        os.fsync(out.fileno())


def _refusal(value):
    safe=value if type(value) is CandidatePhase else CandidatePhase.SETUP
    return f"Protected native Role4 candidate refused (stage={safe.value}); no result authorized."


def main(progress):
    env=os.environ
    if (os.name!="nt" or len(sys.argv)!=1 or env.get("GITHUB_JOB")!=JOB
            or env.get("GITHUB_WORKFLOW_REF")!=f"{REPO}/{FLOW}@{REF}"):
        return 1
    sealer=runpy.run_path(str(Path(__file__).with_name("materialize-reviewed-hosted-windows-inputs.py")))["protected_entry"]

    def seal_candidate(path,location,*,directory):
        if (location.parent.parent!=BASE or location.name!="candidate-approval"
                or path!=(location if directory else location/RECORD)):
            raise ValueError("unexpected native Role4 receipt output")
        sealer(path,location,directory=directory)

    output=Path(env["RUNNER_TEMP"])
    if not output.is_absolute() or output.resolve(strict=True)!=output or (output/MEASUREMENT_LEAF).exists():
        return 1
    run_hosted_role4_candidate(ScopeRead(env),env,seal_entry=seal_candidate,
                               capture_result=lambda scope,raw:retain_exact_metadata(output,scope,raw),progress=progress)
    return 0


if __name__=="__main__":
    progress=[CandidatePhase.SETUP]
    try:
        status=main(progress)
    except Exception:
        status=1
    if status:
        sys.stderr.write(_refusal(progress[0])+"\n")
    raise SystemExit(status)
