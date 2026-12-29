"""Closed Role4-only parent/worker protocol. No URLs, credentials, binaries or path inputs."""
from dataclasses import asdict, fields
import json
import time

from hosted_owner_original import REPO_ID,canonical,count,pin,require,unique
from stock_role4_link_review import ReviewedLink


MAX_FRAME=4096
MAX_CONFIRM=6
BOOT="presense-native-role4-boot-v1"
RESULT="presense-detached-stock-role4-candidate-v1"
AUTHORIZE="presense-native-role4-original-review-v1"


def _decode(raw):
    require(type(raw) is bytes and 0<len(raw)<=MAX_FRAME,"wrong bounded native Role4 frame")
    p=json.loads(raw,object_pairs_hook=unique)
    require(type(p) is dict and canonical(p)==raw,"noncanonical native Role4 frame")
    return p


def _handle(x):
    return type(x) is int and 0<x<2**63


def boot(raw):
    p=_decode(raw)
    require(set(p)=={"schema","run","kickoff","record_sha256","source","tree","review_sha256",
                     "cutoff_ns","job","cancel","job_twin","cancel_twin"}
            and p["schema"]==BOOT and all(count(p[k]) for k in ("run","kickoff"))
            and p["run"]!=p["kickoff"] and all(pin(p[k],64) for k in ("record_sha256","review_sha256"))
            and all(pin(p[k],40) for k in ("source","tree"))
            and type(p["cutoff_ns"]) is int and 0<p["cutoff_ns"]-time.monotonic_ns()<=3600*10**9
            and all(_handle(p[k]) for k in ("job","cancel","job_twin","cancel_twin"))
            and len({p["job"],p["cancel"],p["job_twin"],p["cancel_twin"]})==4,
            "native Role4 bootstrap differs from its closed original")
    return p


def review_packet(p,original):
    require(type(original) is ReviewedLink and
            (original.run,original.source,original.tree,original.plan_sha256)==
            (p["run"],p["source"],p["tree"],p["review_sha256"]),
            "actual Role4 reviewer does not match native original")
    return canonical(dict(schema=AUTHORIZE,review=asdict(original)))


def decode_review(p,raw):
    data=_decode(raw)
    r=data.get("review")
    require(set(data)=={"schema","review"} and data["schema"]==AUTHORIZE and type(r) is dict
            and set(r)=={f.name for f in fields(ReviewedLink)}
            and all(pin(r[x],40) for x in ("source","tree","commissioner_blob","verifier_source"))
            and all(pin(v,64) for k,v in r.items() if k.endswith("_sha256"))
            and all(count(r[x]) for x in ("run","job","commissioner_workflow","expires"))
            and r["go_version"]=="go1.27.3 windows/amd64"
            and time.time()<r["expires"]<=time.time()+3600,
            "bad exact review from the authenticated Windows parent")
    result=ReviewedLink(**r)
    review_packet(p,result)
    return result


def result_packet(p,original,raw):
    data=_decode(raw)
    require(set(data)=={"schema","repo_id","review_run","source","verifier_source",
                       "review_sha256","bytes","sha256","admission"}
            and data["schema"]==RESULT and data["admission"] is False
            and type(data["repo_id"]) is int and data["repo_id"]==REPO_ID
            and (data["review_run"],data["source"],data["verifier_source"],data["review_sha256"])
                ==(p["run"],p["source"],original.verifier_source,p["review_sha256"])
            and type(data["bytes"]) is int and 0<data["bytes"]<=128*1024*1024 and pin(data["sha256"],64),
            "candidate output is not the exact metadata-only Role4 measurement")
    return raw


def serve_parent(channel,start,prelaunch_review,observe,current):
    """No generic reader: the measured child can only re-observe this exact approved review."""
    p=boot(start)
    require(current() is True,"Role4 parent supervisor no longer owns this original")
    original=prelaunch_review
    answer=review_packet(p,original)
    require(current() is True,"Role4 parent original expired before bootstrap")
    channel.write_frame(start)
    checks=0
    for _ in range(MAX_CONFIRM+1):
        msg=channel.read_frame()
        require(current() is True,"Role4 parent original expired at channel boundary")
        if msg==b"confirm":
            checks+=1
            require(checks<=MAX_CONFIRM and observe()==original and current() is True,
                    "Role4 review changed or was over-requested")
            channel.write_frame(answer)
        else:
            require(checks==MAX_CONFIRM and observe()==original and current() is True,
                    "native candidate completion lacked the current original review")
            return result_packet(p,original,msg)
    raise ValueError("native Role4 protocol did not finish")


def read_from_parent(channel,p):
    """A fixed no-argument review echo, never a request for a path or remote endpoint."""
    channel.write_frame(b"confirm")
    return decode_review(p,channel.read_frame())
