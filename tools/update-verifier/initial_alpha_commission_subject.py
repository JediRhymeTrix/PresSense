"""Stock FIRST statement producer; no signing, dispatch, or runtime admission."""
import hashlib
from io import BytesIO
import json
import re
from zipfile import ZipFile

from alpha_solo_commission import ENVIRONMENT, REPO_ID, WITNESS, WORKFLOW, permit_solo_commission
from managed_alpha_solo_observer import api_path, unique, utc

SUBJECT = "initial-alpha-commissioning.json"
PROTOCOL = "initial-alpha-commissioning-v1"
PREDICATE = "https://github.com/JediRhymeTrix/PresSense/attestations/initial-alpha-commissioning/v1"
ENROLLMENT_PATH = ".github/workflows/initial-alpha-enrollment.yml"
MANAGED_TARGET = "windows-x64-managed-v1"
TAG = re.compile(r"v(?:0|[1-9][0-9]{0,8})\.(?:0|[1-9][0-9]{0,8})\.(?:0|[1-9][0-9]{0,8})-alpha\.[1-9][0-9]{0,8}")
ARCHIVE = ("Name","SHA256","AssetID","Size")
RELEASE = ("Archive","Tag","Commit","Asset","SHA256","IndexSHA256","Target","ReleaseID","AssetID","Size")
BUILD = ("Release","CoreManifest","CompanionManifest","Core","Companions")
AUTHORITY = ("WorkflowCommit","Immutable","Held")


def require(ok):
    if not ok:
        raise ValueError("stock commissioning evidence refused")


def hex_id(value, width):
    return type(value) is str and re.fullmatch(f"[0-9a-f]{{{width}}}",value) and int(value,16)!=0


def integer(value, limit=(1<<63)-1):
    return type(value) is int and 0<value<=limit


def ordered(values, names):
    require(type(values) is dict and set(values)==set(names))
    return {name:values[name] for name in names}


def canonical(value):
    # Every string allowed by this schema is safe ASCII and cannot differ
    # from Go encoding/json's string-escaping or key order.
    return json.dumps(value,ensure_ascii=True,separators=(",",":")).encode("ascii")


def release(values):
    value=ordered(values,RELEASE)
    a=value["Archive"]=ordered(value["Archive"],ARCHIVE)
    tag=value["Tag"]
    require(type(tag) is str and TAG.fullmatch(tag) and hex_id(value["Commit"],40)
        and value["Target"]==MANAGED_TARGET and integer(value["ReleaseID"])
        and integer(value["AssetID"]) and integer(a["AssetID"]) and value["AssetID"]!=a["AssetID"]
        and integer(value["Size"],128*1024*1024) and integer(a["Size"],256*1024*1024)
        and value["Asset"]==f"PresSense-{tag}-windows-x64-managed.zip"
        and a["Name"]==f"PresSense-{tag}-windows-x64-first-enrollment.zip")
    return value


def reviewed_subject(independent, expected_sha, now):
    require(type(independent) is bytes and 0<len(independent)<=8192 and hex_id(expected_sha,64)
        and hashlib.sha256(independent).hexdigest()==expected_sha and integer(now))
    d=ordered(json.loads(independent,object_pairs_hook=unique),("Protocol","RepositoryID","Authority","Issued","Expires"))
    a=d["Authority"]=ordered(d["Authority"],AUTHORITY)
    immutable=a["Immutable"]=release(a["Immutable"])
    held=a["Held"]=ordered(a["Held"],BUILD)
    held["Release"]=release(held["Release"])
    require(d["Protocol"]==PROTOCOL and d["RepositoryID"]==str(REPO_ID) and hex_id(a["WorkflowCommit"],40)
        and integer(d["Issued"]) and integer(d["Expires"]) and d["Issued"]<=now<d["Expires"]
        and d["Expires"]-d["Issued"]<=72*3600 and held["Release"]==immutable
        and type(held["Core"]) is list and len(held["Core"])==4
        and type(held["Companions"]) is list and len(held["Companions"])==3)
    digests=[held["CoreManifest"],held["CompanionManifest"],immutable["SHA256"],
        immutable["IndexSHA256"],immutable["Archive"]["SHA256"],*held["Core"],*held["Companions"]]
    require(all(hex_id(pin,64) for pin in digests) and len(set(digests))==len(digests)
        and independent==canonical(d))
    return d


def exact_asset(body, name, digest, asset_id=None, size=None):
    assets=body.get("assets")
    require(type(assets) is list)
    selected=[asset for asset in assets if asset.get("name")==name]
    require(len(selected)==1)
    a=selected[0]
    require(integer(a.get("id")) and (asset_id is None or a["id"]==asset_id)
        and (size is None or a.get("size")==size) and a.get("state")=="uploaded"
        and a.get("digest")=="sha256:"+digest
        and a.get("url")==f"https://api.github.com/{api_path('/releases/assets/'+str(a['id']))}")
    return a["id"]


def observe_release(read, immutable):
    rid=immutable["ReleaseID"]
    body=read.json(api_path(f"/releases/{rid}"))
    require(body.get("id")==rid and body.get("tag_name")==immutable["Tag"]
        and body.get("immutable") is True and body.get("draft") is False and body.get("prerelease") is True)
    tagref=read.json(api_path(f"/git/ref/tags/{immutable['Tag']}"))
    require(tagref.get("ref")=="refs/tags/"+immutable["Tag"]
        and (tagref.get("object") or {}).get("type")=="commit"
        and tagref["object"].get("sha")==immutable["Commit"])
    a=immutable["Archive"]
    ids=(exact_asset(body,immutable["Asset"],immutable["SHA256"],immutable["AssetID"],immutable["Size"]),
        exact_asset(body,"update-index.json",immutable["IndexSHA256"]),
        exact_asset(body,a["Name"],a["SHA256"],a["AssetID"],a["Size"]))
    require(len(set(ids))==3)
    return body


def observe_original(read, *, policy, current_id, kickoff_id, witness_id, witness_sha,
                     enrollment_workflow_id, enrollment_workflow_blob, enrollment_commit, clock):
    require(policy is not None and hex_id(policy.source,40)
        and all(integer(v) for v in (current_id,kickoff_id,witness_id,enrollment_workflow_id))
        and current_id!=kickoff_id and enrollment_workflow_id not in
        (policy.commissioner_workflow_id,policy.witness_workflow_id)
        and hex_id(witness_sha,64) and hex_id(enrollment_workflow_blob,40)
        and hex_id(enrollment_commit,40))
    def api(path):
        return read.json(api_path(path))
    def workflow(i,path):
        value=api(f"/actions/workflows/{i}")
        require(value.get("id")==i and value.get("path")==path and value.get("state")=="active")
        return value
    workflow(enrollment_workflow_id,ENROLLMENT_PATH)
    enrollment=api(f"/contents/{ENROLLMENT_PATH}?ref={enrollment_commit}")
    require(enrollment.get("path")==ENROLLMENT_PATH and enrollment.get("type")=="file"
        and enrollment.get("sha")==enrollment_workflow_blob)
    original=api(f"/actions/runs/{kickoff_id}")
    current=api(f"/actions/runs/{current_id}")
    witness=api(f"/actions/artifacts/{witness_id}")
    anchor=witness.get("workflow_run") or {}
    require(witness.get("id")==witness_id and witness.get("name")=="initial-alpha-commissioning-kickoff"
        and witness.get("expired") is False and witness.get("digest")=="sha256:"+witness_sha
        and anchor.get("id")==kickoff_id and anchor.get("head_sha")==policy.source
        and anchor.get("head_repository_id")==REPO_ID
        and utc(original.get("run_started_at"))<=utc(witness.get("created_at"))<=utc(original.get("updated_at"))<=clock()
        and utc(original.get("run_started_at"))<=utc(current.get("run_started_at"))<=clock())
    outer=read.bytes(api_path(f"/actions/artifacts/{witness_id}/zip"))
    require(0<len(outer)<=16384 and hashlib.sha256(outer).hexdigest()==witness_sha)
    with ZipFile(BytesIO(outer)) as archive:
        entries=archive.infolist()
        require(len(entries)==1 and entries[0].filename=="initial-alpha-commissioning-kickoff.json"
            and 0<entries[0].file_size<=4096)
        record=json.loads(archive.read(entries[0]),object_pairs_hook=unique)
    reviews=api(f"/actions/runs/{current_id}/approvals")
    require(type(reviews) is list)
    return {
        "repo":read.json(api_path("/").rstrip("/")),"branch":api("/branches/main"),
        "environment":api(f"/environments/{ENVIRONMENT}"),
        "custom_main_deployment":api(f"/environments/{ENVIRONMENT}/deployment-branch-policies"),
        "run":current,"workflow":workflow(policy.commissioner_workflow_id,WORKFLOW),
        "kickoff_run":original,"kickoff_workflow":workflow(policy.witness_workflow_id,WITNESS),
        "witness":record,"approvals":{"run_id":current_id,"attempt":1,"reviews":reviews},
        "current_run_id":current_id,
    }


def produce_exact(read, reviewed_raw, expected_sha, *, clock, policy, current_id, kickoff_id,
                  witness_id, witness_sha, enrollment_workflow_id, enrollment_workflow_blob):
    """Return exact previously reviewed subject bytes only after official checks.

    No CLI or hosted default policy. Effective policy, run IDs and the
    original witnesses must be independently provisioned by a future
    protected entry. A rendering of this module cannot attest or enroll.
    """
    started=clock()
    d=reviewed_subject(reviewed_raw,expected_sha,started)
    a=d["Authority"]
    immutable=a["Immutable"]
    original=observe_release(read,immutable)
    observations=observe_original(read,policy=policy,current_id=current_id,kickoff_id=kickoff_id,
        witness_id=witness_id,witness_sha=witness_sha,enrollment_workflow_id=enrollment_workflow_id,
        enrollment_workflow_blob=enrollment_workflow_blob,enrollment_commit=a["WorkflowCommit"],clock=clock)
    require(permit_solo_commission(immutable_release=original,expected_release=immutable["ReleaseID"],
        profile_sha256=expected_sha,policy=policy,**observations))
    ended=clock()
    require(integer(ended) and ended>=started and reviewed_subject(reviewed_raw,expected_sha,ended)==d)
    return reviewed_raw
