"""Assemble bounded stock Role4 request/prefix bytes, not trust or an enrollment.

The native owner must independently retain the completed signed originals and
confirmed profile. Role4 still verifies every bundle, and the local issuer
still binds actual process, policy, authenticated signed time and PSI1.
"""
from dataclasses import dataclass
import hashlib
import json

from initial_alpha_commission_subject import exact_asset, hex_id, integer, observe_release, release, require, reviewed_subject, unique

REQUEST_ORDER=("commission","commission_bundle","operation","statement","role_bundle",
               "artifact_bundle","index_bundle","archive_bundle")
PAYLOADS=tuple(k for k in REQUEST_ORDER if k!="operation")
OPERATION="initial-alpha-enrollment-v1"
STATEMENTS=frozenset({"commission","statement"})
MAX_BUNDLE=256*1024
MAX_REQUEST=7*MAX_BUNDLE


@dataclass(frozen=True)
class StockRole4Material:
    request: bytes
    prefix: bytes
    request_sha256: str
    prefix_sha256: str
    issuer_statement_sha256: str
    verified_release_id: int
    index_asset_id: int


def digest(raw):
    return hashlib.sha256(raw).hexdigest()


def _bad_number(_):
    raise ValueError("stock Role4 evidence expects integer JSON")


def _read_json(raw):
    obj=json.loads(raw,object_pairs_hook=unique,parse_float=_bad_number,parse_constant=_bad_number)
    require(type(obj) is dict)
    return obj


def gomarshal(value):
    # Go's compact JSON wire uses HTML escaping even for RawMessages.
    raw=json.dumps(value,ensure_ascii=False,separators=(",",":"),allow_nan=False)
    for text,escape in (("<","\\u003c"),(">","\\u003e"),("&","\\u0026"),
                        ("\u2028","\\u2028"),("\u2029","\\u2029")):
        raw=raw.replace(text,escape)
    return raw.encode("utf-8")


def _plan(raw,pin,now):
    require(type(raw) is bytes and 0<len(raw)<=8192 and hex_id(pin,64) and digest(raw)==pin)
    p=_read_json(raw)
    require(raw==gomarshal(p) and set(p)=={"schema","source","immutable","index_asset_id","core_inventory_sha256",
          "payload_sha256","expires"} and p["schema"]=="presense-stock-role4-material-v1"
          and hex_id(p["source"],40) and integer(p["index_asset_id"]) and hex_id(p["core_inventory_sha256"],64)
          and integer(now) and integer(p["expires"]) and now<p["expires"]
          and type(p["payload_sha256"]) is dict and set(p["payload_sha256"])==set(PAYLOADS)
          and all(hex_id(x,64) for x in p["payload_sha256"].values())
          and len(set(p["payload_sha256"].values()))==len(PAYLOADS))
    immutable=release(p["immutable"])
    require(immutable["Commit"]==p["source"] and p["index_asset_id"] not in {immutable["AssetID"],immutable["Archive"]["AssetID"]})
    return p,immutable


def _enrollment(raw,authority,now,limit):
    o=_read_json(raw)
    require(set(o)=={"Build","Issued","Expires"} and raw==gomarshal(
               {"Build":authority["Held"],"Issued":o["Issued"],"Expires":o["Expires"]})
            and o["Build"]==authority["Held"] and integer(o["Issued"]) and integer(o["Expires"])
            and o["Issued"]<=now<o["Expires"]<=limit and o["Expires"]-o["Issued"]<=72*3600)
    return o


def _prefix(archive,arrival,statement_sha):
    r=arrival["Immutable"]
    build=arrival["Held"]
    core=digest(b"PS-MANAGED-CATALOG-v1\0"+b"".join(bytes.fromhex(s) for s in build["Core"]))
    go_fields=dict(protocol=OPERATION,repository_id=1480203745,release_id=r["ReleaseID"],tag=r["Tag"],
       source_commit=r["Commit"],target=r["Target"],index_sha256=r["IndexSHA256"],
       managed_asset=r["Asset"],managed_asset_id=r["AssetID"],managed_sha256=r["SHA256"],managed_size=r["Size"],
       enrollment_asset=archive["Name"],enrollment_asset_id=archive["AssetID"],enrollment_sha256=archive["SHA256"],
       enrollment_size=archive["Size"],core_manifest_sha256=build["CoreManifest"],core_inventory_sha256=core,
       core_roles=build["Core"],companion_manifest_sha256=build["CompanionManifest"],companion_roles=build["Companions"],
       issuer_workflow_commit=arrival["WorkflowCommit"],issuer_statement_sha256=statement_sha)
    return gomarshal(go_fields)[:-1]+b',"signed_at":',core


def prepare_stock_role4(read,clock,plan,plan_sha,held_bytes):
    """Only prepare bytes from one independently approved live immutable scope.
    The clock supplies current UTC epoch seconds as an integer.

    held_bytes(name, cap) is an exact held, bounded owner-local file accessor;
    neither this callback nor the material's bytes may replace role verification.
    """
    before=clock()
    p,immutable=_plan(plan,plan_sha,before)
    first=observe_release(read,immutable)
    require(exact_asset(first,"update-index.json",immutable["IndexSHA256"],p["index_asset_id"])==p["index_asset_id"])
    captured={}
    for key in PAYLOADS:
        cap=8192 if key in STATEMENTS else MAX_BUNDLE
        raw=held_bytes(key,cap)
        require(type(raw) is bytes and 0<len(raw)<=cap and digest(raw)==p["payload_sha256"][key])
        obj=_read_json(raw)
        # Match the Go verifier cap on the actual transmitted RawMessage.
        require(0<len(gomarshal(obj))<=cap)
        if key not in STATEMENTS:
            require(obj.get("mediaType") in {"application/vnd.dev.sigstore.bundle+json;version=0.3",
                    "application/vnd.dev.sigstore.bundle.v0.3+json"} and type(obj.get("dsseEnvelope")) is dict)
        captured[key]=(raw,obj)
    statement,_=captured["statement"]
    commission,_=captured["commission"]
    c=reviewed_subject(commission,p["payload_sha256"]["commission"],before)
    auth=c["Authority"]
    require(auth["Immutable"]==immutable and auth["WorkflowCommit"]==p["source"])
    enrollment=_enrollment(statement,auth,before,c["Expires"])
    request=gomarshal({k:OPERATION if k=="operation" else captured[k][1] for k in REQUEST_ORDER})
    # Neither actually signed subject may be re-encoded to different bytes.
    require(gomarshal(captured["commission"][1])==commission and gomarshal(captured["statement"][1])==statement)
    prefix,core=_prefix(immutable["Archive"],auth,digest(statement))
    require(0<len(request)<=MAX_REQUEST and 0<len(prefix)<=4096 and core==p["core_inventory_sha256"])
    actual=observe_release(read,immutable)
    after=clock()
    require(actual==first and integer(after) and before<=after<min(p["expires"],c["Expires"],enrollment["Expires"]))
    return StockRole4Material(request,prefix,digest(request),digest(prefix),digest(statement),
                              immutable["ReleaseID"],p["index_asset_id"])


if __name__=="__main__":
    raise SystemExit("Protected original stock Role4 materials are not supplied.")
