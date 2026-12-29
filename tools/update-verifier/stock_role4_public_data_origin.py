"""GitHub-only source gate for public compiler data; it never produces a role."""
from dataclasses import dataclass
import re

from hosted_owner_original import OWNER,REF,REPO,REPO_ID,check_registered,count,exact_run,pin,require
from managed_alpha_solo_observer import api_path,utc
from stock_role4_link_review import observe_link

FLOW=".github/workflows/managed-windows-role4-native-material.yml"
JOB="prepare-role4-public-inputs"
ID=re.compile(r"[1-9][0-9]{0,15}")


@dataclass(frozen=True)
class PublicDataScope:
    run:int
    job:int
    workflow:int
    review_kickoff:int
    review:object
    expires:int


def observe_public_data(read,env,clock):
    fields=("GITHUB_REPOSITORY","GITHUB_REPOSITORY_ID","GITHUB_ACTOR_ID","GITHUB_REF",
            "GITHUB_REF_PROTECTED","GITHUB_EVENT_NAME","GITHUB_RUN_ATTEMPT","GITHUB_JOB",
            "RUNNER_ENVIRONMENT","RUNNER_OS","RUNNER_ARCH")
    require(tuple(env.get(x) for x in fields)==(REPO,str(REPO_ID),str(OWNER),REF,"true","workflow_dispatch",
            "1",JOB,"github-hosted","Windows","X64") and env.get("GITHUB_WORKFLOW_REF")==f"{REPO}/{FLOW}@{REF}",
            "not the original owner-started public data job")
    source=env.get("GITHUB_SHA")
    require(pin(source,40) and env.get("GITHUB_WORKFLOW_SHA")==env.get("PS_STOCK_ROLE4_REVIEW_SOURCE")==source
            and pin(env.get("ROLE4_PUBLIC_PRIOR_PLAN_SHA256"),64),
            "public data workflow is not the approved exact Main source")
    identifiers=[env.get(x,"") for x in ("GITHUB_RUN_ID","ROLE4_PUBLIC_REVIEW_KICKOFF","ROLE4_PUBLIC_REVIEW_RUN")]
    require(all(ID.fullmatch(x) for x in identifiers) and len(set(identifiers))==3,"wrong original data/review runs")
    run,kickoff,review=map(int,identifiers)

    def api(route):
        return read.json(api_path(route))
    state=api("/branches/main")
    require(state.get("name")=="main" and state.get("protected") is True and (state.get("commit") or {}).get("sha")==source,
            "exact protected Main moved")
    flow_info=api(f"/actions/workflows/{FLOW.rsplit('/',1)[-1]}")
    oid=api(f"/contents/{FLOW}?ref={source}").get("sha")
    flow=flow_info.get("id")
    require(count(flow) and pin(oid,40),"public data workflow is not registered")
    check_registered(api,flow,FLOW,source,oid)
    outer=api(f"/actions/runs/{run}/attempts/1")
    exact_run(outer,run,flow,source,OWNER)
    require(outer.get("path") in {FLOW,FLOW+"@main"} and (outer.get("status"),outer.get("conclusion"))==("in_progress",None),
            "public data preparation is not the actual owner original")
    jobs=api(f"/actions/runs/{run}/attempts/1/jobs?per_page=100")
    rows=jobs.get("jobs")
    require(type(rows) is list and len(rows)==jobs.get("total_count")==1 and type(rows[0]) is dict,
            "wrong public data job inventory")
    j=rows[0]
    require(j.get("name")==JOB and count(j.get("id")) and count(j.get("runner_id"))
            and j.get("run_id")==run and j.get("run_attempt")==1 and j.get("head_sha")==source
            and j.get("labels")==["windows-2022"] and j.get("runner_group_name")=="GitHub Actions"
            and (j.get("runner_name") or "").startswith("GitHub Actions ")
            and (j.get("status"),j.get("conclusion"))==("in_progress",None),
            "public toolchain preparation is not on its assigned hosted Windows job")
    prior=observe_link(read,run=review,kickoff=kickoff,source=source,clock=clock)
    require(prior.plan_sha256==env["ROLE4_PUBLIC_PRIOR_PLAN_SHA256"] and prior.verifier_source==source
            and prior.commissioner_workflow!=flow,"public preparation cannot change the original verifier intent")
    began=int(utc(outer["run_started_at"]))
    expires=min(prior.expires,began+1800)
    require(began<=utc(j["started_at"])<=clock()<expires,"wrong original public material window")
    return PublicDataScope(run,j["id"],flow,kickoff,prior,expires)


PACK_NAME="presense-role4-native-candidate-public-inputs"
PACK_STEP="Retain reviewed public tools, never PresSense role binaries"


def verify_public_pack(api,*,run,workflow,source,workflow_blob,artifact,outer_sha):
    """This source-only public inputs producer is never interchangeable with a signer."""
    require(all(count(x) for x in (run,workflow,artifact)) and pin(source,40)
            and pin(workflow_blob,40) and pin(outer_sha,64),"invalid exact public input origin")
    check_registered(api,workflow,FLOW,source,workflow_blob)
    r=api(f"/actions/runs/{run}/attempts/1")
    exact_run(r,run,workflow,source,OWNER)
    require(r.get("path") in {FLOW,FLOW+"@main"} and (r.get("status"),r.get("conclusion"))==("completed","success"),
            "public compiler data not from the exact successfully completed GitHub owner run")
    a=api(f"/actions/artifacts/{artifact}")
    w=a.get("workflow_run") or {}
    require(a.get("id")==artifact and a.get("name")==PACK_NAME and a.get("expired") is False
            and a.get("digest")=="sha256:"+outer_sha and type(a.get("size_in_bytes")) is int
            and 0<a["size_in_bytes"]<=2*1024**3
            and (w.get("id"),w.get("head_branch"),w.get("head_sha"),w.get("repository_id"),
                 w.get("head_repository_id"))==(run,"main",source,REPO_ID,REPO_ID),
            "the approved immutable compiler-input archive differs")
    jobs=api(f"/actions/runs/{run}/attempts/1/jobs?per_page=100")
    rows=jobs.get("jobs")
    require(type(rows) is list and len(rows)==jobs.get("total_count")==1 and type(rows[0]) is dict,
            "wrong completed public data job inventory")
    j=rows[0]
    steps=j.get("steps")
    require(j.get("name")==JOB and count(j.get("id")) and count(j.get("runner_id"))
            and j.get("run_id")==run and j.get("run_attempt")==1 and j.get("head_sha")==source
            and j.get("labels")==["windows-2022"] and j.get("runner_group_name")=="GitHub Actions"
            and (j.get("runner_name") or "").startswith("GitHub Actions ")
            and (j.get("status"),j.get("conclusion"))==("completed","success")
            and type(steps) is list and all(type(x) is dict for x in steps),
            "public input artifact was not made on the exact Windows prepare job")
    pack=[x for x in steps if x.get("name")==PACK_STEP]
    require(len(pack)==1 and (pack[0].get("status"),pack[0].get("conclusion"))==("completed","success")
            and utc(j["started_at"])<=utc(pack[0]["started_at"])<=utc(a["created_at"])<=utc(pack[0]["completed_at"])
            <=utc(j["completed_at"]),
            "reviewed public pack artifact not produced in the official retained upload step")
    return a
