"""Read the independent Windows candidate-only approval in the real hosted parent."""
from dataclasses import dataclass
import json
import re

from hosted_owner_original import BOT,OWNER,REPO,REPO_ID,REF,canonical,check_registered,count,exact_run,pin,require,unique
from initial_alpha_original_transport import read_original_artifact
from managed_alpha_solo_observer import api_path,protected_environment,utc
from stock_role4_link_review import ENV,ENV_ID,observe_link
from stock_role4_public_data_origin import FLOW as MATERIAL_FLOW,PACK_NAME as MATERIAL,verify_public_pack


FLOW=".github/workflows/managed-windows-role4-native-candidate.yml"
JOB="native-role4-candidate"
KICKOFF=".github/workflows/managed-windows-role4-native-candidate-kickoff.yml"
WITNESS="presense-stock-role4-native-candidate-witness-v1"
IDENT=re.compile(r"[1-9][0-9]{0,15}")
COMMENT=re.compile(r"presense-role4-native-candidate-v1 kickoff=([1-9][0-9]{0,15}) review=([1-9][0-9]{0,15}) "
                   r"plan=([a-f0-9]{64}) assets=([a-f0-9]{64}) original=([1-9][0-9]{0,15}) "
                   r"witness=([1-9][0-9]{0,15}) outer=([a-f0-9]{64})")
MATERIAL_FIELDS={"material_run","material_artifact","material_source","material_outer_sha256",
                 "material_workflow","material_workflow_path","material_workflow_blob"}


@dataclass(frozen=True)
class CandidateMaterial:
    artifact:int
    run:int
    source:str
    outer_sha256:str
    workflow:int
    path:str
    blob:str


@dataclass(frozen=True)
class HostedCandidate:
    run:int
    workflow:int
    job:int
    review_kickoff:int
    review:object
    assets_sha256:str
    native_kickoff:int
    expires:int
    material:CandidateMaterial


def _material(api,chosen,*,native_kickoff,review_kickoff,review_run,windows_run,excluded_workflows,excluded_paths):
    require(all(count(chosen[x]) for x in ("material_run","material_artifact","material_workflow"))
            and pin(chosen["material_source"],40) and pin(chosen["material_outer_sha256"],64)
            and pin(chosen["material_workflow_blob"],40)
            and chosen["material_workflow_path"]==MATERIAL_FLOW and chosen["material_source"]==chosen["source"]
            and chosen["material_workflow_path"] not in excluded_paths
            and chosen["material_workflow"] not in excluded_workflows
            and chosen["material_run"] not in {native_kickoff,review_kickoff,review_run,windows_run},
            "wrong independent public compiler-input producer")
    m=CandidateMaterial(chosen["material_artifact"],chosen["material_run"],chosen["material_source"],
                        chosen["material_outer_sha256"],chosen["material_workflow"],chosen["material_workflow_path"],
                        chosen["material_workflow_blob"])
    verify_public_pack(api,run=m.run,workflow=m.workflow,source=m.source,workflow_blob=m.blob,
                       artifact=m.artifact,outer_sha=m.outer_sha256)
    return m


def observe_hosted_candidate_material(read,env,clock):
    source=env.get("GITHUB_SHA")
    run=env.get("GITHUB_RUN_ID","")
    require((env.get("GITHUB_REPOSITORY"),env.get("GITHUB_REPOSITORY_ID"),env.get("GITHUB_ACTOR_ID"),
             env.get("GITHUB_REF"),env.get("GITHUB_REF_PROTECTED"),env.get("GITHUB_EVENT_NAME"),env.get("GITHUB_RUN_ATTEMPT"),
             env.get("GITHUB_JOB"),env.get("RUNNER_ENVIRONMENT"),env.get("RUNNER_OS"),env.get("RUNNER_ARCH"))==
            (REPO,str(REPO_ID),str(BOT),REF,"true","workflow_dispatch","1",JOB,"github-hosted","Windows","X64")
            and env.get("GITHUB_WORKFLOW_REF")==f"{REPO}/{FLOW}@{REF}"
            and pin(source,40) and env.get("GITHUB_WORKFLOW_SHA")==env.get("PS_STOCK_ROLE4_REVIEW_SOURCE")==source
            and IDENT.fullmatch(run) and IDENT.fullmatch(env.get("ROLE4_NATIVE_KICKOFF","")),
            "not the original protected Windows Role4 candidate job")
    return _observe_original_history(read, int(run), source, int(env["ROLE4_NATIVE_KICKOFF"]), clock,
                                     completed=False)


def observe_completed_candidate_origin(read, *, run, source, native_kickoff, clock):
    """Read completed candidate provenance, never the live authorizing entry."""
    require(count(run) and count(native_kickoff) and pin(source,40), "wrong completed native origin scope")
    return _observe_original_history(read, run, source, native_kickoff, clock, completed=True)


def _observe_original_history(read, run, source, native_kickoff, clock, *, completed):
    status=("completed","success") if completed else ("in_progress",None)
    def api(path):
        return read.json(api_path(path))
    main=api("/branches/main")
    require(main.get("protected") is True and (main.get("commit") or {}).get("sha")==source,
            "candidate source is not current protected Main")
    workflow=api(f"/actions/workflows/{FLOW.rsplit('/',1)[-1]}")
    blob=api(f"/contents/{FLOW}?ref={source}")
    require(count(workflow.get("id")) and pin(blob.get("sha"),40),"candidate workflow is not actually registered")
    check_registered(api,workflow["id"],FLOW,source,blob["sha"])
    action=api(f"/actions/runs/{run}/attempts/1")
    exact_run(action,run,workflow["id"],source,BOT)
    require(action.get("path") in {FLOW,FLOW+"@main"} and (action.get("status"),action.get("conclusion"))==status,
            "candidate does not have the required exact Windows original status")
    jobs=api(f"/actions/runs/{run}/attempts/1/jobs?per_page=100")
    rows=jobs.get("jobs")
    require(type(rows) is list and len(rows)==jobs.get("total_count")==1 and type(rows[0]) is dict,
            "expected exactly one native candidate job")
    j=rows[0]
    require(j.get("name")==JOB and count(j.get("id")) and count(j.get("runner_id"))
            and j.get("run_id")==run and j.get("run_attempt")==1 and j.get("head_sha")==source
            and j.get("labels")==["windows-2022"] and j.get("runner_group_name")=="GitHub Actions"
            and (j.get("runner_name") or "").startswith("GitHub Actions ")
            and (j.get("status"),j.get("conclusion"))==status,
            "candidate worker not on the exact hosted Windows runner")
    protected_environment(read,ENV,ENV_ID)
    approvals=api(f"/actions/runs/{run}/approvals")
    require(type(approvals) is list and all(type(a) is dict and type(a.get("environments")) is list for a in approvals),
            "missing native original approval")
    hit=[a for a in approvals if any(type(e) is dict and (e.get("name")==ENV or e.get("id")==ENV_ID) for e in a["environments"])]
    require(len(hit)==1 and len(hit[0]["environments"])==1 and hit[0]["environments"][0].get("name")==ENV
            and hit[0]["environments"][0].get("id")==ENV_ID and hit[0].get("state")=="approved"
            and ((hit[0].get("user") or {}).get("id"),(hit[0].get("user") or {}).get("type"))==(OWNER,"User"),
            "no distinct owner approval for this Windows candidate")
    note=hit[0].get("comment")
    selection=COMMENT.fullmatch(note) if type(note) is str else None
    require(selection is not None and all(pin(selection[x],64) for x in (3,4,7)),
            "candidate approval did not select exact review, held material and owner original")
    parent,review,plan,assets=int(selection[1]),int(selection[2]),selection[3],selection[4]
    kickoff_id,witness_id,witness_outer=int(selection[5]),int(selection[6]),selection[7]
    require(len({parent,review,run,kickoff_id})==4 and kickoff_id==native_kickoff,
            "candidate native run cannot originate or approve itself")
    def fetch(path,cap):
        raw=read.bytes(path)
        require(len(raw)<=cap,"oversize exact candidate kickoff witness")
        return raw
    info,raw=read_original_artifact(read,fetch,kickoff_id,source,witness_id,witness_outer,
                                    f"{WITNESS}-{run}",WITNESS+".json")
    witness=json.loads(raw,object_pairs_hook=unique)
    require(type(witness) is dict and raw==canonical(witness)
            and set(witness)=={"schema","repository_id","attempt","source","tree","owner_kickoff","child_run",
                   "review_kickoff","review_run","plan_sha256","host_assets_sha256","kickoff_workflow","kickoff_blob",
                   "candidate_workflow","candidate_blob","issued","expires",*MATERIAL_FIELDS}
            and witness["schema"]==WITNESS and witness["repository_id"]==REPO_ID and type(witness["attempt"]) is int
            and witness["attempt"]==1 and (witness["owner_kickoff"],witness["child_run"])==(kickoff_id,run)
            and (witness["review_kickoff"],witness["review_run"])==(parent,review)
            and (witness["source"],witness["plan_sha256"],witness["host_assets_sha256"])==(source,plan,assets)
            and pin(witness["tree"],40)
            and (witness["candidate_workflow"],witness["candidate_blob"])==(workflow["id"],blob["sha"])
            and count(witness["kickoff_workflow"]) and witness["kickoff_workflow"]!=workflow["id"]
            and pin(witness["kickoff_blob"],40) and count(witness["issued"]) and count(witness["expires"])
            and witness["issued"]<=clock()<witness["expires"]<=witness["issued"]+1800,
            "native Windows candidate witness does not match this approved original")
    check_registered(api,witness["kickoff_workflow"],KICKOFF,source,witness["kickoff_blob"])
    kickoff=api(f"/actions/runs/{kickoff_id}/attempts/1")
    exact_run(kickoff,kickoff_id,witness["kickoff_workflow"],source,OWNER)
    require(kickoff.get("path") in {KICKOFF,KICKOFF+"@main"} and
            (kickoff.get("status"),kickoff.get("conclusion"))==("completed","success"),
            "candidate kickoff did not complete under the exact protected owner")
    original_jobs=api(f"/actions/runs/{kickoff_id}/attempts/1/jobs?per_page=100")
    prior=original_jobs.get("jobs")
    require(type(prior) is list and len(prior)==original_jobs.get("total_count")==1 and type(prior[0]) is dict,
            "wrong owner kickoff job inventory")
    g=prior[0]
    require(g.get("name")=="kickoff" and count(g.get("id")) and count(g.get("runner_id"))
            and g.get("run_id")==kickoff_id and g.get("run_attempt")==1 and g.get("head_sha")==source
            and g.get("labels")==["ubuntu-24.04"] and g.get("runner_group_name")=="GitHub Actions"
            and (g.get("runner_name") or "").startswith("GitHub Actions ")
            and (g.get("status"),g.get("conclusion"))==("completed","success")
            and int(utc(kickoff["run_started_at"]))==witness["issued"]
            and witness["issued"]<=utc(g["started_at"])<=utc(info["created_at"])<=utc(g["completed_at"])
            <=utc(j["started_at"])<=clock(),
            "native plan/witness not created by the completed exact owner kickoff")
    approved=observe_link(read,run=review,kickoff=parent,source=source,clock=clock)
    require((approved.plan_sha256,approved.tree)==(plan,witness["tree"]) and witness["expires"]<=approved.expires,
            "native approval extends or differs from the original detached review")
    from stock_role4_link_review import COMMISSION,REVIEW,KICKOFF as REVIEW_KICKOFF
    material=_material(api,witness,native_kickoff=kickoff_id,review_kickoff=parent,review_run=review,
                       windows_run=run,excluded_workflows={workflow["id"],witness["kickoff_workflow"],approved.commissioner_workflow},
                       excluded_paths={FLOW,KICKOFF,COMMISSION,REVIEW,REVIEW_KICKOFF})
    require(api(f"/actions/runs/{run}/approvals")==approvals and clock()<witness["expires"],
            "native original approval changed or expired")
    return HostedCandidate(run,workflow["id"],j["id"],parent,approved,assets,kickoff_id,witness["expires"],material)


def observe_hosted_candidate(read,env,clock):
    p=observe_hosted_candidate_material(read,env,clock)
    return p.run,p.review_kickoff,p.review,p.assets_sha256
