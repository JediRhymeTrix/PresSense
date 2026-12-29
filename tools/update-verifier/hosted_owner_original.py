"""Owner-original build-only kickoff. Inert until protected source review.

An earlier immutable reviewed input lot is required. Its fixed SHA is enrolled
in protected source, never supplied through dispatch or repository variables.
"""
from dataclasses import dataclass
from datetime import datetime, timedelta, timezone
import hashlib
import io
import json
import re
import stat
from zipfile import ZipFile

REPO="JediRhymeTrix/PresSense"
REPO_ID=1480203745
REF="refs/heads/main"
OWNER=26216205
BOT=41898282
BOT_LOGIN="github-actions[bot]"
KICKOFF=".github/workflows/presense-windows-hosted-build-only-kickoff.yml"
CHILD=".github/workflows/presense-windows-hosted-build-only.yml"
INPUT_NAME="presense-reviewed-hosted-compiler-inputs"
WITNESS_LEAF="presense-hosted-build-owner-kickoff.json"
PLAN_LEAF="presense-hosted-windows-original-run-plan.json"
ENROLLED_INTENT_SHA256=None
# The independently reviewed intent is absent in every ordinary checkout.


def require(ok,detail):
    if not ok:
        raise ValueError("protected hosted owner kickoff refused: "+detail)


def unique(rows):
    out={}
    for key,value in rows:
        require(key not in out,"duplicate immutable policy key")
        out[key]=value
    return out


def canonical(value):
    return json.dumps(value,sort_keys=True,separators=(",",":"),ensure_ascii=True).encode("ascii")


def sha(value):
    return hashlib.sha256(value).hexdigest()


def pin(x,n):
    return type(x) is str and re.fullmatch(r"[0-9a-f]{%d}"%n,x) and int(x,16)!=0


def count(n):
    return type(n) is int and 0<n<10**19


def utc():
    return datetime.now(timezone.utc)


@dataclass(frozen=True)
class OriginalInputs:
    product_commit: str
    product_tree: str
    build_workflow: int
    kickoff_workflow: int
    build_workflow_blob: str
    kickoff_workflow_blob: str
    input_original_commit: str
    input_original_run_id: int
    input_workflow: int
    input_workflow_path: str
    input_workflow_blob: str
    input_artifact_id: int
    input_archive_sha256: str
    input_archive_bytes: int
    toolchain_digest: str
    build_scope_digest: str
    issued_utc: str
    expires_utc: str

    def check(self,now):
        require(all(count(x) for x in (self.build_workflow,self.kickoff_workflow,
                         self.input_original_run_id,self.input_workflow,self.input_artifact_id))
                and len({self.build_workflow,self.kickoff_workflow,self.input_workflow})==3
                and all(pin(s,40) for s in (self.product_commit,self.product_tree,self.build_workflow_blob,
                         self.kickoff_workflow_blob,self.input_original_commit,self.input_workflow_blob))
                and all(pin(s,64) for s in (self.input_archive_sha256,self.toolchain_digest,self.build_scope_digest))
                and type(self.input_archive_bytes) is int and 0<self.input_archive_bytes<=(1800*1024+64)*1024
                and type(self.input_workflow_path) is str
                and re.fullmatch(r"\.github/workflows/[a-z0-9-]{1,120}\.yml",self.input_workflow_path)
                and self.input_workflow_path not in {KICKOFF,CHILD},"invalid originally reviewed input")
        for text in (self.issued_utc,self.expires_utc):
            require(type(text) is str and re.fullmatch(r"[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z",text),
                    "intent must carry exact UTC clocks")
        issued,expires=(datetime.fromisoformat(x.replace("Z","+00:00")) for x in (self.issued_utc,self.expires_utc))
        require(issued<=now<expires<=issued+timedelta(hours=1),"original input authority expired")



@dataclass(frozen=True)
class StockSameRunInputs:
    product_commit: str
    product_tree: str
    build_workflow: int
    kickoff_workflow: int
    build_workflow_blob: str
    kickoff_workflow_blob: str
    toolchain_digest: str
    build_scope_digest: str
    native_prepare_sha256: str
    issued_utc: str
    expires_utc: str

    def check(self,now):
        require(all(count(v) for v in (self.build_workflow,self.kickoff_workflow))
                and self.build_workflow!=self.kickoff_workflow
                and all(pin(s,40) for s in (self.product_commit,self.product_tree,self.build_workflow_blob,self.kickoff_workflow_blob))
                and all(pin(s,64) for s in (self.toolchain_digest,self.build_scope_digest,self.native_prepare_sha256))
                and len({self.toolchain_digest,self.build_scope_digest,self.native_prepare_sha256})==3,
                "invalid same-run stock input scope")
        for text in (self.issued_utc,self.expires_utc):
            require(type(text) is str and re.fullmatch(r"[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z",text),
                    "stock scope needs exact UTC clocks")
        start,end=(datetime.fromisoformat(x.replace("Z","+00:00")) for x in (self.issued_utc,self.expires_utc))
        require(start<=now<end<=start+timedelta(hours=1),"original same-run stock approval expired")


@dataclass(frozen=True)
class StockSameRunPlan(StockSameRunInputs):
    original_run: int
    owner_kickoff: int
    witness_artifact: int
    witness_archive: str

    def check(self,now):
        super().check(now)
        require(all(count(v) for v in (self.original_run,self.owner_kickoff,self.witness_artifact))
                and self.original_run!=self.owner_kickoff and pin(self.witness_archive,64),
                "wrong same-run stock original proof")


def stock_same_run_scope(raw,expected,schema,scope,now):
    require(type(raw) is bytes and 0<len(raw)<=8192 and pin(expected,64) and sha(raw)==expected,
            "missing exact reviewed same-run stock scope")
    values=json.loads(raw,object_pairs_hook=unique)
    fields=set(StockSameRunInputs.__annotations__)
    if scope is StockSameRunPlan:
        fields|=set(StockSameRunPlan.__annotations__)
    require(type(values) is dict and raw==canonical(values) and values.pop("schema",None)==schema
            and set(values)==fields,"wrong same-run-only stock scope")
    result=scope(**values)
    result.check(now)
    return result

def held_inputs(raw,now=utc):
    # Scope is deliberately independent of future run ID, and avoids
    # embedding a source commit/tree inside their own committed manifest.
    require(pin(ENROLLED_INTENT_SHA256,64) and type(raw) is bytes and 0<len(raw)<=8192
            and sha(raw)==ENROLLED_INTENT_SHA256,"no independently enrolled exact immutable inputs")
    data=json.loads(raw,object_pairs_hook=unique)
    require(type(data) is dict and raw==canonical(data)
            and data.pop("schema",None)=="presense-hosted-build-initial-intent-v1"
            and set(data)==set(OriginalInputs.__annotations__),"wrong immutable original intent shape")
    scope=OriginalInputs(**data)
    scope.check(now())
    return scope


def check_registered(read,ident,path,source,blob):
    flow=read(f"/actions/workflows/{ident}")
    stored=read(f"/contents/{path}?ref={source}")
    require((flow.get("id"),flow.get("path"),flow.get("state"))==(ident,path,"active")
            and (stored.get("path"),stored.get("type"),stored.get("sha"))==(path,"file",blob),
            "registered workflow or protected source blob moved")


def actor_matches(a,actor):
    return type(a) is dict and a.get("id")==actor and a.get("type")==("User" if actor==OWNER else "Bot") \
        and (actor==OWNER or a.get("login")==BOT_LOGIN)


def exact_run(r,ident,workflow,source,actor):
    require(r.get("id")==ident and r.get("workflow_id")==workflow and r.get("run_attempt")==1
            and r.get("event")=="workflow_dispatch" and r.get("head_branch")=="main" and r.get("head_sha")==source
            and (r.get("repository") or {}).get("id")==REPO_ID and (r.get("head_repository") or {}).get("id")==REPO_ID
            and actor_matches(r.get("actor"),actor) and actor_matches(r.get("triggering_actor"),actor),
            "not the exact original approved owner or scoped bot run")


def verify_origins(s,source,tree,kickoff,read):
    require(pin(source,40) and pin(tree,40) and count(kickoff) and kickoff!=s.input_original_run_id,
            "invalid current originally bound kickoff")
    main=read("/branches/main")
    commit=read(f"/git/commits/{source}")
    product=read(f"/git/commits/{s.product_commit}")
    require(main.get("protected") is True and (main.get("commit") or {}).get("sha")==source
            and commit.get("sha")==source and (commit.get("tree") or {}).get("sha")==tree
            and product.get("sha")==s.product_commit and (product.get("tree") or {}).get("sha")==s.product_tree,
            "protected source or reviewed product changed")
    check_registered(read,s.kickoff_workflow,KICKOFF,source,s.kickoff_workflow_blob)
    check_registered(read,s.build_workflow,CHILD,source,s.build_workflow_blob)
    check_registered(read,s.input_workflow,s.input_workflow_path,s.input_original_commit,s.input_workflow_blob)
    current=read(f"/actions/runs/{kickoff}")
    exact_run(current,kickoff,s.kickoff_workflow,source,OWNER)
    require(current.get("status")=="in_progress" and current.get("conclusion") is None,"original kickoff no longer active")
    input_run=read(f"/actions/runs/{s.input_original_run_id}")
    exact_run(input_run,s.input_original_run_id,s.input_workflow,s.input_original_commit,BOT)
    require(input_run.get("status")=="completed" and input_run.get("conclusion")=="success","input pack was not produced")
    artifact=read(f"/actions/artifacts/{s.input_artifact_id}")
    origin=artifact.get("workflow_run") or {}
    require(artifact.get("id")==s.input_artifact_id and artifact.get("name")==INPUT_NAME
            and artifact.get("expired") is False and artifact.get("size_in_bytes")==s.input_archive_bytes
            and artifact.get("digest")=="sha256:"+s.input_archive_sha256
            and origin.get("id")==s.input_original_run_id and origin.get("head_sha")==s.input_original_commit
            and origin.get("head_branch")=="main" and origin.get("head_repository_id")==REPO_ID,
            "original input archive differs")


def run_context(env):
    require((env.get("GITHUB_REPOSITORY"),env.get("GITHUB_REPOSITORY_ID"),env.get("GITHUB_REF"),
              env.get("GITHUB_REF_PROTECTED"),env.get("GITHUB_EVENT_NAME"),env.get("GITHUB_RUN_ATTEMPT"),
              env.get("GITHUB_ACTOR_ID"),env.get("RUNNER_ENVIRONMENT"),env.get("RUNNER_OS"))==
             (REPO,str(REPO_ID),REF,"true","workflow_dispatch","1",str(OWNER),"github-hosted","Linux")
            and env.get("GITHUB_WORKFLOW_REF")==f"{REPO}/{KICKOFF}@{REF}"
            and pin(env.get("GITHUB_SHA"),40) and env.get("GITHUB_SHA")==env.get("GITHUB_WORKFLOW_SHA")
            and re.fullmatch(r"[1-9][0-9]{0,18}",env.get("GITHUB_RUN_ID","")),
            "requires the exact original owner-hosted kickoff")
    return int(env["GITHUB_RUN_ID"]),env["GITHUB_SHA"]


def one_child(raw,env,read,send_once,retain_before_post,now=utc):
    s=held_inputs(raw,now)
    kickoff,source=run_context(env)
    tree=(read(f"/git/commits/{source}").get("tree") or {}).get("sha")
    verify_origins(s,source,tree,kickoff,read)
    require(retain_before_post(kickoff,ENROLLED_INTENT_SHA256) is True,"original dispatch slot unavailable")
    s.check(now())
    status,reply=send_once(f"/actions/workflows/{s.build_workflow}/dispatches",
                            {"ref":"main","inputs":{"kickoff-id":str(kickoff)}})
    require(status==200 and type(reply) is dict and set(reply)=={"workflow_run_id","run_url","html_url"},
            "ambiguous dispatch; leave original consumed")
    child=reply["workflow_run_id"]
    require(count(child) and child not in {kickoff,s.input_original_run_id}
            and reply["run_url"]==f"https://api.github.com/repos/{REPO}/actions/runs/{child}"
            and reply["html_url"]==f"https://github.com/{REPO}/actions/runs/{child}","different original child")
    observed=read(f"/actions/runs/{child}")
    exact_run(observed,child,s.build_workflow,source,BOT)
    s.check(now())
    return child,make_witness(s,kickoff,child,source,tree)


def make_witness(s,kickoff,child,source,tree):
    return canonical({"schema":"presense-hosted-build-owner-kickoff-v1","kickoff_workflow_id":s.kickoff_workflow,
        "kickoff_run_id":kickoff,"build_workflow_id":s.build_workflow,"build_run_id":child,
        "source_commit":source,"source_tree":tree,"product_commit":s.product_commit,"product_tree":s.product_tree,
        "approved_scope_sha256":s.build_scope_digest})


def original_plan(raw,env,child,witness_id,witness_sha,read,now=utc):
    s=held_inputs(raw,now)
    kickoff,source=run_context(env)
    tree=(read(f"/git/commits/{source}").get("tree") or {}).get("sha")
    verify_origins(s,source,tree,kickoff,read)
    require(count(child) and child not in {kickoff,s.input_original_run_id}
            and count(witness_id) and witness_id!=s.input_artifact_id and pin(witness_sha,64),
            "missing exact original child and authenticated kickoff artifact")
    exact_run(read(f"/actions/runs/{child}"),child,s.build_workflow,source,BOT)
    item=f"/actions/artifacts/{witness_id}"
    before=read(item)
    origin=before.get("workflow_run") or {}
    size=before.get("size_in_bytes")
    require(before.get("id")==witness_id and before.get("name")==f"presense-hosted-build-owner-kickoff-{kickoff}"
            and before.get("expired") is False and before.get("digest")=="sha256:"+witness_sha
            and type(size) is int and 0<size<=16384 and origin.get("id")==kickoff
            and origin.get("head_sha")==source and origin.get("head_repository_id")==REPO_ID
            and origin.get("head_branch")=="main","wrong original external witness")
    transport=read(item+"/zip",True)
    require(type(transport) is bytes and len(transport)==size and sha(transport)==witness_sha,"kickoff archive differs")
    with ZipFile(io.BytesIO(transport)) as bundle:
        files=bundle.infolist()
        require(len(files)==1 and files[0].filename==WITNESS_LEAF and 0<files[0].file_size<=4096
                and not files[0].flag_bits&1 and stat.S_IFMT(files[0].external_attr>>16) in {0,stat.S_IFREG},
                "wrong original witness structure")
        require(bundle.read(files[0])==make_witness(s,kickoff,child,source,tree),"returned original witness differs")
    require(read(item)==before,"original witness changed during observation")
    s.check(now())
    return canonical({"schema":"presense-hosted-windows-original-run-plan-v1","build_workflow":s.build_workflow,
              "kickoff_workflow":s.kickoff_workflow,"build_workflow_blob":s.build_workflow_blob,
              "kickoff_workflow_blob":s.kickoff_workflow_blob,"original_run":child,"owner_kickoff":kickoff,
              "witness_artifact":witness_id,"witness_archive":witness_sha,"source_commit":source,"source_tree":tree,
              "product_commit":s.product_commit,"product_tree":s.product_tree,"input_artifact_id":s.input_artifact_id,
              "input_original_run_id":s.input_original_run_id,"input_original_commit":s.input_original_commit,
              "input_archive_sha256":s.input_archive_sha256,"toolchain_digest":s.toolchain_digest,
              "build_scope_digest":s.build_scope_digest,"issued_utc":s.issued_utc,"expires_utc":s.expires_utc})


if __name__=="__main__":
    raise SystemExit(1)  # private source helper has no configured runner
