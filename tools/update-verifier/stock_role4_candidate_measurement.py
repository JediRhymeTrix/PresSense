"""Read Role4 measurement metadata only. This is never native admission."""
from dataclasses import dataclass
from hashlib import sha256
import json
import os
import stat

from hosted_owner_original import BOT, REPO_ID, canonical, check_registered, count, exact_run, pin, require, sha, unique
from initial_alpha_original_transport import read_original_artifact
from managed_alpha_solo_observer import api_path, utc
from stock_hosted_role4_protocol import result_packet
from stock_role4_hosted_origin import FLOW, JOB, observe_completed_candidate_origin


MEASUREMENT = "presense-role4-native-candidate-measurement-v1"
UPLOAD_STEP = "Retain exact Role4 candidate measurement (metadata only)"


@dataclass(frozen=True)
class ExpectedRole4Image:
    source: str
    tree: str
    measurement_run: int
    bytes: int
    sha256: str
    candidate_raw: bytes

    def verify_held(self, stream):
        """Read one caller-held binary descriptor, leave its position unchanged."""
        fd = stream.fileno()
        before = os.fstat(fd)
        require(stat.S_ISREG(before.st_mode) and before.st_size == self.bytes,
                "held Role4 image size differs")
        position = stream.tell()
        try:
            stream.seek(0)
            hasher = sha256()
            left = self.bytes
            while left:
                block = stream.read(min(left, 1 << 20))
                require(type(block) is bytes and 0 < len(block) <= left, "held Role4 image was shortened")
                left -= len(block)
                hasher.update(block)
            require(stream.read(1) == b"" and hasher.hexdigest() == self.sha256,
                    "held Role4 image digest differs")
            after = os.fstat(fd)
            require((before.st_dev, before.st_ino, before.st_size, before.st_mtime_ns, before.st_ctime_ns) ==
                    (after.st_dev, after.st_ino, after.st_size, after.st_mtime_ns, after.st_ctime_ns),
                    "held Role4 image changed during readback")
        finally:
            stream.seek(position)
        return self


def read_candidate_measurement(read, *, source, tree, run, workflow, workflow_blob, native_kickoff,
                               review_kickoff, review_run, artifact, outer_sha256, report_sha256, clock):
    """Resolve independently selected metadata into expected held-image facts only."""
    require(all(count(n) for n in (run, native_kickoff, review_kickoff, review_run, workflow, artifact))
            and len({run, native_kickoff, review_kickoff, review_run}) == 4
            and all(pin(g, 40) for g in (source, tree, workflow_blob))
            and all(pin(p, 64) for p in (outer_sha256, report_sha256)), "wrong Role4 measurement selection")

    def api(path):
        return read.json(api_path(path))

    def fetch(path, cap):
        raw = read.bytes(path)
        require(type(raw) is bytes and len(raw) <= cap, "oversize Role4 measurement artifact")
        return raw

    def protected_head():
        main = api("/branches/main")
        commit = api(f"/git/commits/{source}")
        require(main.get("name") == "main" and main.get("protected") is True
                and (main.get("commit") or {}).get("sha") == source and commit.get("sha") == source
                and (commit.get("tree") or {}).get("sha") == tree, "protected measurement scope moved")

    protected_head()
    check_registered(api, workflow, FLOW, source, workflow_blob)
    official = observe_completed_candidate_origin(read, run=run, source=source,
                                                  native_kickoff=native_kickoff, clock=clock)
    review = official.review
    require((official.run, official.native_kickoff, official.review_kickoff, review.run, review.tree) ==
            (run, native_kickoff, review_kickoff, review_run, tree)
            and clock() < official.expires <= review.expires, "wrong prior Role4 approval chain or expired selection")

    action = api(f"/actions/runs/{run}/attempts/1")
    exact_run(action, run, workflow, source, BOT)
    require(action.get("path") in {FLOW, FLOW + "@main"}
            and (action.get("status"), action.get("conclusion")) == ("completed", "success"),
            "not the original completed native measurement run")
    jobs_path = f"/actions/runs/{run}/attempts/1/jobs?per_page=100"
    listing = api(jobs_path)
    rows = listing.get("jobs")
    require(type(rows) is list and len(rows) == listing.get("total_count") == 1 and type(rows[0]) is dict,
            "unexpected original measurement job inventory")
    j = rows[0]
    steps = j.get("steps")
    require(type(steps) is list and all(type(x) is dict for x in steps), "missing measurement upload step records")
    hits = [x for x in steps if x.get("name") == UPLOAD_STEP]
    require(j.get("name") == JOB and count(j.get("id")) and count(j.get("runner_id"))
            and j.get("run_id") == run and j.get("run_attempt") == 1 and j.get("head_sha") == source
            and j.get("labels") == ["windows-2022"] and j.get("runner_group_name") == "GitHub Actions"
            and (j.get("runner_name") or "").startswith("GitHub Actions ")
            and (j.get("status"), j.get("conclusion")) == ("completed", "success")
            and len(hits) == 1 and (hits[0].get("status"), hits[0].get("conclusion")) == ("completed", "success"),
            "wrong original Windows measurement upload")

    artifact_meta, raw = read_original_artifact(read, fetch, run, source, artifact, outer_sha256,
                                                f"{MEASUREMENT}-{run}", MEASUREMENT + ".json")
    t = utc(artifact_meta["created_at"])
    h = hits[0]
    require(utc(action["run_started_at"]) <= utc(j["started_at"]) <= utc(h["started_at"]) <= t
            <= utc(h["completed_at"]) <= utc(j["completed_at"]) <= clock() < official.expires,
            "measurement lies outside the original completed upload step/expiry")
    o = json.loads(raw, object_pairs_hook=unique)
    require(type(o) is dict and set(o) == {"schema", "repo_id", "source", "tree", "run", "attempt", "workflow",
                                           "job", "native_kickoff", "review_kickoff", "review_run", "candidate"}
            and raw == canonical(o) and sha(raw) == report_sha256 and o["schema"] == MEASUREMENT
            and all(count(o[k]) for k in ("repo_id", "run", "attempt", "workflow", "job", "native_kickoff",
                                          "review_kickoff", "review_run"))
            and (o["repo_id"], o["source"], o["tree"], o["run"], o["attempt"], o["workflow"], o["job"],
                 o["native_kickoff"], o["review_kickoff"], o["review_run"]) ==
                (REPO_ID, source, tree, run, 1, workflow, j["id"], native_kickoff, review_kickoff, review_run),
            "measurement report differs from exact independently reviewed bytes/scope")
    candidate_raw=canonical(o["candidate"])
    result_packet({"run": review_run, "source": source, "review_sha256": review.plan_sha256},
                  review, candidate_raw)
    require(api(jobs_path) == listing and api(f"/actions/runs/{run}/attempts/1") == action,
            "completed native measurement history changed")
    protected_head()
    require(clock() < official.expires, "original native measurement authorization expired during readback")
    return ExpectedRole4Image(source, tree, run, o["candidate"]["bytes"], o["candidate"]["sha256"], candidate_raw)
