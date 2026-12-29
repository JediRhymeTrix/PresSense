"""Verify only the original protected GitHub-hosted build-only workflow.

This module has no dispatch, signer, runner registration, slot activation, or
machine-local authority. A live source caller owns the independent policy.
"""
from dataclasses import dataclass
from datetime import datetime, timezone, timedelta
import hashlib
import io
import json
import re
import subprocess
from zipfile import ZipFile

REPO = "JediRhymeTrix/PresSense"
REPO_ID = 1480203745
OWNER = 26216205
BOT = 41898282
ENV = "managed-windows-offline-build"
ENV_ID = 32358568125
BRANCH = "main"
BUILD = ".github/workflows/presense-windows-hosted-build-only.yml"
KICKOFF = ".github/workflows/presense-windows-hosted-build-only-kickoff.yml"
KICKOFF_LEAF = "presense-hosted-build-owner-kickoff.json"
KICKOFF_SCHEMA = "presense-hosted-build-owner-kickoff-v1"
PLAN_LEAF = "presense-hosted-windows-original-run-plan.json"
PLAN_REVIEW = "presense-hosted-build-only-v1"
PREDICATE = "https://github.com/JediRhymeTrix/PresSense/attestations/windows-hosted-build-only/v1"
MAX_WITNESS = 16384

def require(ok, detail):
    if not ok:
        raise ValueError("protected hosted build-only scope refused: " + detail)

def unique(rows):
    result = {}
    for name, value in rows:
        require(name not in result, "duplicate JSON key")
        result[name] = value
    return result

def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=True).encode("ascii")

def sha(raw):
    return hashlib.sha256(raw).hexdigest()

def pin(s, width):
    return type(s) is str and bool(re.fullmatch(r"[0-9a-f]{%d}" % width, s)) and any(c != "0" for c in s)

def count(n):
    return type(n) is int and 0 < n < 10**19

def bounded_gh(path, binary=False):
    # Fixed GitHub routes use only validated numeric/hex fields. Do not buffer
    # an unbounded API response before rejecting its authenticated scope.
    from threading import Event, Timer
    limit = MAX_WITNESS if binary else 4 * 1024 * 1024
    expired = Event()
    with subprocess.Popen(["gh","api",f"/repos/{REPO}{path}"],stdout=subprocess.PIPE,
                          stderr=subprocess.DEVNULL) as proc:
        def abort():
            expired.set()
            if proc.poll() is None:
                proc.kill()
        timer = Timer(30,abort)
        timer.daemon = True
        timer.start()
        try:
            raw = proc.stdout.read(limit+1)
            require(len(raw)<=limit and proc.wait(timeout=3)==0 and not expired.is_set(),
                    "GitHub readback unavailable")
        finally:
            timer.cancel()
            if proc.poll() is None:
                proc.kill()
    return raw if binary else json.loads(raw,object_pairs_hook=unique)


@dataclass(frozen=True)
class ApprovedHostedBuild:
    build_workflow: int
    kickoff_workflow: int
    build_workflow_blob: str
    kickoff_workflow_blob: str
    original_run: int
    owner_kickoff: int
    witness_artifact: int
    witness_archive: str
    source_commit: str
    source_tree: str
    product_commit: str
    product_tree: str
    input_artifact_id: int
    input_original_run_id: int
    input_original_commit: str
    input_archive_sha256: str
    toolchain_digest: str
    build_scope_digest: str
    issued_utc: datetime
    expires_utc: datetime

    def check(self, now):
        require(type(now) is datetime and now.tzinfo is not None
                and type(self.issued_utc) is datetime and self.issued_utc.tzinfo is not None
                and type(self.expires_utc) is datetime and self.expires_utc.tzinfo is not None
                and self.issued_utc <= now < self.expires_utc
                and self.expires_utc - self.issued_utc <= timedelta(hours=1), "original approval expired")
        require(all(count(x) for x in (self.build_workflow,self.kickoff_workflow,self.original_run,
                    self.owner_kickoff,self.witness_artifact,self.input_artifact_id,self.input_original_run_id))
                and self.build_workflow != self.kickoff_workflow
                and len({self.original_run,self.owner_kickoff,self.input_original_run_id})==3
                and self.input_artifact_id!=self.witness_artifact
                and all(pin(s,40) for s in (self.build_workflow_blob,self.kickoff_workflow_blob,self.source_commit,self.source_tree,self.product_commit,self.product_tree,self.input_original_commit))
                and all(pin(s,64) for s in (self.witness_archive,self.toolchain_digest,self.build_scope_digest,self.input_archive_sha256)),
                "incomplete independently approved shape")

def original_run(record, *, run, workflow, commit, owner):
    actor_id, actor_type = (OWNER, "User") if owner else (BOT, "Bot")
    for key in ("actor", "triggering_actor"):
        actor = record.get(key) or {}
        require(actor.get("id") == actor_id and actor.get("type") == actor_type
                and (owner or actor.get("login") == "github-actions[bot]"), "wrong initiating actor")
    require(record.get("id") == run and record.get("run_attempt") == 1 and record.get("workflow_id") == workflow
            and record.get("event") == "workflow_dispatch" and record.get("head_sha") == commit
            and record.get("head_branch") == BRANCH
            and (record.get("head_repository") or {}).get("id") == REPO_ID
            and (record.get("repository") or {}).get("id") == REPO_ID, "wrong original workflow/run/source")

def registered(read, workflow_id, path, source_commit, blob):
    workflow = read(f"/actions/workflows/{workflow_id}")
    metadata = read(f"/contents/{path}?ref={source_commit}")
    require(workflow.get("id") == workflow_id and workflow.get("state") == "active" and workflow.get("path") == path
            and metadata.get("path") == path and metadata.get("type") == "file" and metadata.get("sha") == blob,
            "workflow registration and protected reviewed blob differ")

def environment(read, run):
    live = read(f"/environments/{ENV}")
    require(live.get("name") == ENV and live.get("id") == ENV_ID and live.get("can_admins_bypass") is False
            and live.get("deployment_branch_policy") == {"protected_branches":False,"custom_branch_policies":True},
            "protected environment or bypass policy changed")
    rules = live.get("protection_rules")
    require(type(rules) is list and {x.get("type") for x in rules} == {"required_reviewers", "branch_policy"}
            and len(rules) == 2, "expected exact owner review and branch rules")
    rule = [x for x in rules if x.get("type") == "required_reviewers"][0]
    reviewers = rule.get("reviewers")
    require(rule.get("prevent_self_review") is True and type(reviewers) is list and len(reviewers) == 1
            and reviewers[0].get("type") == "User"
            and (reviewers[0].get("reviewer") or {}).get("id") == OWNER, "approved distinct sole owner mismatch")
    branch = read(f"/environments/{ENV}/deployment-branch-policies")
    policies = branch.get("branch_policies")
    require(branch.get("total_count") == 1 and type(policies) is list and len(policies) == 1
            and policies[0].get("name") == BRANCH and policies[0].get("type") == "branch", "environment must be main only")
    return original_owner_review(read, run)


def original_owner_review(read, run):
    require(count(run),"invalid original child")
    rows = read(f"/actions/runs/{run}/approvals")
    require(type(rows) is list and all(type(row) is dict and type(row.get("environments")) is list
            and all(type(env) is dict for env in row["environments"]) for row in rows),
            "native environment approvals unavailable")
    exact = [row for row in rows if any(env.get("id") == ENV_ID or env.get("name") == ENV
                                       for env in row["environments"])]
    require(len(exact) == 1,"ambiguous original protected approval")
    review = exact[0]
    envs = review["environments"]
    actor = review.get("user")
    require(len(envs) == 1 and envs[0].get("id") == ENV_ID and envs[0].get("name") == ENV
            and review.get("state") == "approved" and type(actor) is dict
            and actor.get("id") == OWNER and actor.get("type") == "User",
            "the exact original hosted job lacks owner's actual approval")
    return review


def jobs(rows, scope, *, finished_build):
    listed = rows.get("jobs")
    require(type(listed) is list and rows.get("total_count") == len(listed)
            and len(listed) in ({2} if finished_build else {1,2})
            and len({x.get("id") for x in listed}) == len(listed)
            and len({x.get("name") for x in listed}) == len(listed)
            and all(count(x.get("id")) and x.get("run_id") == scope.original_run and x.get("run_attempt") == 1
                    and x.get("head_sha") == scope.source_commit for x in listed), "ambiguous original hosted jobs")
    by_name={x.get("name"):x for x in listed}
    require("build-hosted-windows" in by_name and
            set(by_name)<= {"build-hosted-windows","attest-hosted-windows"}, "unexpected workflow job identity")
    build=by_name["build-hosted-windows"]
    attest=by_name.get("attest-hosted-windows")
    require(build.get("labels") == ["windows-2022"] and build.get("runner_group_name") == "GitHub Actions"
            and count(build.get("runner_id")), "not GitHub-hosted Windows build-only runner")
    if finished_build:
        require(attest and build.get("status") == "completed" and build.get("conclusion") == "success"
                and attest.get("status") == "in_progress" and attest.get("conclusion") is None
                and attest.get("labels") == ["ubuntu-24.04"] and attest.get("runner_group_name") == "GitHub Actions"
                and count(attest.get("runner_id"))
                and any(s.get("name")=="Build only from independently held original inputs"
                        and s.get("status")=="completed" and s.get("conclusion")=="success"
                        for s in build.get("steps", [])), "no successful original protected compile")
    else:
        # GitHub may not allocate a needs-dependent attester job yet. Pinned
        # workflow ID/blob still fixes that stage; never allow an unexpected job.
        require(build.get("status") == "in_progress" and build.get("conclusion") is None
                and (attest is None or (attest.get("status") in {"queued","pending","waiting"}
                     and attest.get("conclusion") is None)), "no original active hosted build")
    return build["id"], attest["id"] if attest is not None else None


def validate_witness(read, scope):
    endpoint = f"/actions/artifacts/{scope.witness_artifact}"
    before = read(endpoint)
    wf = before.get("workflow_run") or {}
    require(before.get("id") == scope.witness_artifact
            and before.get("name") == f"presense-hosted-build-owner-kickoff-{scope.owner_kickoff}"
            and before.get("expired") is False and before.get("digest") == "sha256:" + scope.witness_archive
            and type(before.get("size_in_bytes")) is int and 0 < before["size_in_bytes"] <= MAX_WITNESS
            and wf.get("id") == scope.owner_kickoff and wf.get("head_sha") == scope.source_commit
            and wf.get("head_branch") == BRANCH and wf.get("head_repository_id") == REPO_ID, "wrong original owner kickoff artifact")
    raw = read(endpoint + "/zip", True)
    require(len(raw) == before["size_in_bytes"] and sha(raw) == scope.witness_archive, "changed approval transport")
    with ZipFile(io.BytesIO(raw)) as archive:
        fields = archive.infolist()
        require(len(fields) == 1 and fields[0].filename == KICKOFF_LEAF and 0 < fields[0].file_size <= 4096,
                "unexpected owner kickoff transport")
        payload = archive.read(fields[0])
    expected = {
        "schema": KICKOFF_SCHEMA,
        "kickoff_workflow_id":scope.kickoff_workflow, "kickoff_run_id":scope.owner_kickoff,
        "build_workflow_id":scope.build_workflow, "build_run_id":scope.original_run,
        "source_commit":scope.source_commit,"source_tree":scope.source_tree,"product_commit":scope.product_commit,"product_tree":scope.product_tree,
        "approved_scope_sha256":scope.build_scope_digest,
    }
    require(payload == canonical(expected) and read(endpoint) == before, "owner kickoff child or contents changed")

def verify_independently_approved_original(scope, read=bounded_gh, now=lambda: datetime.now(timezone.utc),
                                          *, finished_build=False, exact_review=None):
    # The caller supplies a typed independently approved policy; workflow
    # dispatch input alone is not a source of review or of the target SHA.
    scope.check(now())
    head = read(f"/branches/{BRANCH}")
    require(head.get("protected") is True and (head.get("commit") or {}).get("sha") == scope.source_commit,
            "source is not the currently reviewed protected main")
    src = read(f"/git/commits/{scope.source_commit}")
    require(src.get("sha") == scope.source_commit and (src.get("tree") or {}).get("sha") == scope.source_tree,
            "protected source tree differs")
    registered(read, scope.build_workflow, BUILD, scope.source_commit, scope.build_workflow_blob)
    registered(read, scope.kickoff_workflow, KICKOFF, scope.source_commit, scope.kickoff_workflow_blob)
    parent = read(f"/actions/runs/{scope.owner_kickoff}")
    child = read(f"/actions/runs/{scope.original_run}")
    original_run(parent,run=scope.owner_kickoff,workflow=scope.kickoff_workflow,commit=scope.source_commit,owner=True)
    original_run(child,run=scope.original_run,workflow=scope.build_workflow,commit=scope.source_commit,owner=False)
    require(parent.get("status") == "completed" and parent.get("conclusion") == "success"
            and child.get("status") == "in_progress" and child.get("conclusion") is None, "wrong current original phase")
    validate_witness(read,scope)
    review = environment(read,scope.original_run)
    require(exact_review is None or review.get("comment") == exact_review,
            "original approval changed during observation")
    expected = jobs(read(f"/actions/runs/{scope.original_run}/attempts/1/jobs"),scope,finished_build=finished_build)
    scope.check(now())
    return expected

# CLI and detached build-only output checks; this statement is deliberately
# not accepted by FIRST, enrollment, disposable qualification, or update signing.
import argparse
from pathlib import Path
from contextlib import closing
import os
import stat
import tempfile

MANIFEST = "windows-hosted-build-only.json"
ARTIFACT = "presense-windows-hosted-build-only.zip"
OUTPUTS = {"pressense-launcher.exe","pressense-desktop.exe","pressensectl.exe","pressense.exe"}
MAX_PE = 256 * 1024 * 1024
MAX_OUTER = 512 * 1024 * 1024

def parse_reviewed_policy(raw, expected_digest, now, *, expected_schema="presense-hosted-windows-original-run-plan-v1"):
    require(pin(expected_digest,64) and type(raw) is bytes and 0 < len(raw) <= 8192
            and sha(raw) == expected_digest,"wrong independently approved original plan")
    data = json.loads(raw,object_pairs_hook=unique)
    fields = set(ApprovedHostedBuild.__annotations__)
    require(type(data) is dict and raw == canonical(data) and set(data)==fields|{"schema"}
            and data.pop("schema")==expected_schema,"wrong canonical build-only plan")
    for k in ("issued_utc","expires_utc"):
        value=data[k]
        require(type(value) is str and re.fullmatch(r"[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z",value),
                "invalid original plan clock")
        data[k]=datetime.strptime(value,"%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=timezone.utc)
    scope=ApprovedHostedBuild(**data)
    scope.check(now)
    return scope


def approved_plan_reference(comment):
    pattern = rf"{PLAN_REVIEW} artifact=([1-9][0-9]{{0,18}}) outer=([a-f0-9]{{64}}) plan=([a-f0-9]{{64}})"
    match = re.fullmatch(pattern,comment) if type(comment) is str and len(comment) <= 256 else None
    require(match is not None and count(int(match[1])),"the owner did not approve one exact immutable plan")
    return int(match[1]),match[2],match[3]


def acquire_exact_original_plan(run, kickoff, commit, read=bounded_gh,
                                now=lambda: datetime.now(timezone.utc)):
    # Lookup values select an untrusted candidate only. The real protected
    # deployment approval, not dispatch input/job output, pins id and bytes.
    require(count(run) and count(kickoff) and run != kickoff and pin(commit,40),
            "invalid original lookup scope")
    review = original_owner_review(read,run)
    comment = review.get("comment")
    ident, outer_digest, plan_digest = approved_plan_reference(comment)
    endpoint = f"/actions/artifacts/{ident}"
    before = read(endpoint)
    origin = before.get("workflow_run") or {}
    require(before.get("id")==ident and before.get("name")==f"presense-hosted-build-original-plan-{run}"
            and before.get("expired") is False and before.get("digest")=="sha256:"+outer_digest
            and type(before.get("size_in_bytes")) is int and 0 < before["size_in_bytes"] <= MAX_WITNESS
            and origin.get("id")==kickoff and origin.get("head_sha")==commit and origin.get("head_branch")==BRANCH
            and origin.get("head_repository_id")==REPO_ID,"wrong immutable original plan artifact")
    raw = read(endpoint+"/zip",True)
    require(len(raw)==before["size_in_bytes"] and sha(raw)==outer_digest,"original approved plan archive differs")
    with ZipFile(io.BytesIO(raw)) as archive:
        leaves = archive.infolist()
        require(len(leaves)==1 and leaves[0].filename==PLAN_LEAF and plain_leaf(leaves[0])
                and 0 < leaves[0].file_size <= 8192 and not(leaves[0].flag_bits & 1),
                "unexpected original plan archive")
        body = archive.read(leaves[0])
    scope = parse_reviewed_policy(body,plan_digest,now())
    require((scope.original_run,scope.owner_kickoff,scope.source_commit)==(run,kickoff,commit)
            and ident not in {scope.witness_artifact,scope.input_artifact_id}
            and read(endpoint)==before and original_owner_review(read,run).get("comment")==comment,
            "original plan scope or approval changed")
    return scope, comment


def plain_leaf(info):
    kind=stat.S_IFMT(info.external_attr >> 16)
    return not info.is_dir() and kind in {0, stat.S_IFREG} and not info.flag_bits & 1

def output_manifest(local, scope):
    with ZipFile(local) as archive:
        rows=archive.infolist()
        require(len(rows)==5 and {r.filename for r in rows}==OUTPUTS|{MANIFEST} and all(plain_leaf(r) for r in rows),
                "build-only archive contains extra/missing/untrusted members")
        raw=archive.open(MANIFEST).read(8193)
        require(0 < len(raw) <= 8192,"invalid build-only subject size")
        value=json.loads(raw,object_pairs_hook=unique)
        expected={
            "schema":"presense-windows-hosted-build-only-v1",
            "run":scope.original_run,"attempt":1,
            "workflow_source":scope.source_commit,
            "product_commit":scope.product_commit,"product_tree":scope.product_tree,
            "input_policy_sha256":scope.build_scope_digest,
            "toolchain_sha256":scope.toolchain_digest,
        }
        require(type(value) is dict and len(value)==len(expected)+1 and raw==canonical(value)
                and all(value.get(k)==v and type(value.get(k))==type(v) for k,v in expected.items()),
                "compiler receipt differs from exact approved original source/toolchain policy")
        outputs=value.get("outputs")
        require(type(outputs) is dict and set(outputs)==OUTPUTS, "wrong four held compiler outputs")
        for leaf in sorted(OUTPUTS):
            wanted=outputs[leaf]
            require(type(wanted) is list and len(wanted)==2 and type(wanted[0]) is int
                    and 0<wanted[0]<=MAX_PE and pin(wanted[1],64)
                    and archive.getinfo(leaf).file_size==wanted[0],"build-only PE receipt shape")
            digest=hashlib.sha256()
            have=0
            with archive.open(leaf) as reader:
                while True:
                    chunk=reader.read(128*1024)
                    if not chunk:break
                    have+=len(chunk)
                    require(have<=wanted[0],"build-only PE exceeds approved size")
                    digest.update(chunk)
            require(have==wanted[0] and digest.hexdigest()==wanted[1],"build-only PE digest differs")
        return value

def copy_exact(reader, writer, permitted, expected_digest=None):
    have=0
    digest=hashlib.sha256()
    while True:
        part=reader.read(128*1024)
        if not part:break
        have+=len(part)
        require(have<=permitted,"transport exceeds bounded expected size")
        writer.write(part)
        digest.update(part)
    result=digest.hexdigest()
    require(have==permitted and (expected_digest is None or result==expected_digest),"transport length or SHA differs")
    return result

def gh_large_artifact(ident, writer, permitted, digest):
    from threading import Timer
    require(count(ident),"invalid hosted compiler artifact identity")
    timed_out=[]
    with subprocess.Popen(["gh","api",f"/repos/{REPO}/actions/artifacts/{ident}/zip"],stdout=subprocess.PIPE,
                          stderr=subprocess.DEVNULL) as proc:
        def cancel():
            timed_out.append(True)
            proc.kill()
        timer=Timer(120,cancel)
        timer.start()
        try:
            value=copy_exact(proc.stdout,writer,permitted,digest)
            require(proc.wait(timeout=3)==0 and not timed_out, "GitHub build-only archive unavailable")
            return value
        finally:
            timer.cancel()
            if proc.poll() is None:proc.kill()

def verify_and_stage_detached_output(scope,artifact,archive_sha,destination,*,exact_review):
    require(count(artifact) and pin(archive_sha,64),"independent outer artifact ID/digest required")
    build_job,_attest_job=verify_independently_approved_original(scope,finished_build=True,exact_review=exact_review)
    record=f"/actions/artifacts/{artifact}"
    metadata=bounded_gh(record)
    origin=metadata.get("workflow_run") or {}
    size=metadata.get("size_in_bytes")
    require(metadata.get("id")==artifact and metadata.get("name")==f"presense-windows-hosted-build-only-{scope.original_run}"
            and metadata.get("digest")=="sha256:"+archive_sha and metadata.get("expired") is False
            and type(size) is int and 0<size<=MAX_OUTER
            and origin.get("id")==scope.original_run and origin.get("head_sha")==scope.source_commit
            and origin.get("head_branch")==BRANCH and origin.get("head_repository_id")==REPO_ID,"wrong original hosted asset")
    with tempfile.TemporaryFile("w+b") as outer,tempfile.TemporaryFile("w+b") as inner:
        gh_large_artifact(artifact,outer,size,archive_sha)
        outer.seek(0)
        with ZipFile(outer) as container:
            files=container.infolist()
            require(len(files)==1 and plain_leaf(files[0]) and files[0].filename==ARTIFACT
                    and 0<files[0].file_size<=MAX_OUTER,"unexpected outer hosted transport")
            with container.open(files[0]) as member:
                inner_sha=copy_exact(member,inner,files[0].file_size)
            inner_size=files[0].file_size
        value=output_manifest(inner,scope)
        require(bounded_gh(record)==metadata,"original hosted asset changed during readback")
        require(verify_independently_approved_original(scope,finished_build=True,exact_review=exact_review)[0]==build_job,
                "original protected compile changed before attestation")
        destination=Path(destination)
        base=Path(os.environ["RUNNER_TEMP"])
        require(base.is_absolute() and base.resolve(strict=True)==base and destination.parent==base
                and destination.name==f"presense-hosted-build-only-attest-{scope.original_run}"
                and not destination.exists(),"requires fresh exact attest scratch")
        destination.mkdir(mode=0o700)
        inner.seek(0)
        with (destination/ARTIFACT).open("xb") as emitted:
            require(copy_exact(inner,emitted,inner_size,inner_sha)==inner_sha,"inner transfer differed")
        predicate={
            "schema":"presense-windows-hosted-build-only-v1","evidence":"build-only",
            "original_run":scope.original_run,"attempt":1,"build_job":build_job,"build_workflow_id":scope.build_workflow,
            "owner_kickoff":scope.owner_kickoff,"repository_id":REPO_ID,
            "original_artifact":artifact,"original_artifact_sha256":archive_sha,"subject_sha256":inner_sha,
            "workflow_source":scope.source_commit,"workflow_tree":scope.source_tree,
            "product_commit":scope.product_commit,"product_tree":scope.product_tree,
            "toolchain_sha256":scope.toolchain_digest,"input_policy_sha256":scope.build_scope_digest,
            "input_artifact_id":scope.input_artifact_id,"input_original_run_id":scope.input_original_run_id,
            "input_original_commit":scope.input_original_commit,"input_archive_sha256":scope.input_archive_sha256,
            "outputs":value["outputs"],
        }
        scope.check(datetime.now(timezone.utc))
        with (destination/"windows-hosted-build-only-predicate.json").open("xb") as emitted:
            emitted.write(canonical(predicate))

def approved_input_environment(scope):
    return {
        "PS_HOSTED_BUILD_ONLY_PLAN_SHA256":scope.build_scope_digest,
        "PS_HOSTED_TOOLCHAIN_SHA256":scope.toolchain_digest,
        "PS_HOSTED_ORIGINAL_CUTOFF":str(int(scope.expires_utc.timestamp())),
        "PS_HOSTED_PRODUCT_COMMIT":scope.product_commit,
        "PS_HOSTED_PRODUCT_TREE":scope.product_tree,
        "PS_HOSTED_INPUT_ARTIFACT_ID":str(scope.input_artifact_id),
        "PS_HOSTED_INPUT_ORIGINAL_RUN_ID":str(scope.input_original_run_id),
        "PS_HOSTED_INPUT_ORIGINAL_COMMIT":scope.input_original_commit,
        "PS_HOSTED_INPUT_ARCHIVE_SHA256":scope.input_archive_sha256,
    }


def stage_approved_input_environment(scope, env):
    # GitHub generates a new job-local GITHUB_ENV file for this exact step.
    # No payload can write an arbitrary key or insert a second line.
    path=Path(env["GITHUB_ENV"])
    runner_temp=Path(env["RUNNER_TEMP"])
    require(path.is_absolute() and runner_temp.is_absolute()
            and path.parent==runner_temp/"_runner_file_commands"
            and re.fullmatch(r"set_env_[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}",path.name)
            and path.is_file() and not path.is_symlink()
            and path.resolve(strict=True)==path and runner_temp.resolve(strict=True)==runner_temp
            and path.stat().st_size==0,"unexpected native runner command file")
    values=approved_input_environment(scope)
    require(all(re.fullmatch(r"[a-f0-9]{1,64}",v) for v in values.values()),
            "invalid approved compiler environment")
    with path.open("ab") as stream:
        stream.write("".join(f"{k}={v}\n" for k,v in values.items()).encode("ascii"))


def main(argv=None):
    p=argparse.ArgumentParser(description="Original protected hosted Windows build-only proof")
    p.add_argument("phase",choices=("active","attest"))
    p.add_argument("output",nargs="*")
    args=p.parse_args(argv)
    try:
        run=os.environ.get("GITHUB_RUN_ID","")
        kickoff=os.environ.get("APPROVED_HOSTED_KICKOFF_ID","")
        commit=os.environ.get("GITHUB_SHA","")
        require(os.environ.get("GITHUB_REPOSITORY")==REPO and os.environ.get("GITHUB_REPOSITORY_ID")==str(REPO_ID)
                and os.environ.get("GITHUB_REF")=="refs/heads/main" and os.environ.get("GITHUB_REF_PROTECTED")=="true"
                and os.environ.get("GITHUB_EVENT_NAME")=="workflow_dispatch" and os.environ.get("GITHUB_RUN_ATTEMPT")=="1"
                and re.fullmatch(r"[1-9][0-9]{0,18}",run) and re.fullmatch(r"[1-9][0-9]{0,18}",kickoff)
                and pin(commit,40) and os.environ.get("RUNNER_ENVIRONMENT")=="github-hosted",
                "requires actual reviewed original hosted job")
        scope,review=acquire_exact_original_plan(int(run),int(kickoff),commit)
        if args.phase=="active":
            require(not args.output and os.environ.get("RUNNER_OS")=="Windows","wrong compile phase host")
            verify_independently_approved_original(scope,exact_review=review)
            stage_approved_input_environment(scope,os.environ)
        else:
            require(len(args.output)==3 and os.environ.get("RUNNER_OS")=="Linux"
                    and re.fullmatch(r"[1-9][0-9]{0,18}",args.output[0]),"wrong attestation phase host or scope")
            verify_and_stage_detached_output(scope,int(args.output[0]),args.output[1],args.output[2],exact_review=review)
        return 0
    except Exception:
        # No credential, raw approval scope, endpoint, path, or policy value is printed.
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
