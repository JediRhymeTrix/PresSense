"""Project only a verified public commissioning subject into the attestation job."""
import base64
import hashlib
import json
import os
from pathlib import Path
import sys
import time

from alpha_solo_commission import BOT_ID, REF, REPO, REPO_ID, WORKFLOW
from initial_alpha_commission_subject import reviewed_subject, require


def main(env):
    require((env.get("GITHUB_REPOSITORY"),env.get("GITHUB_REPOSITORY_ID"),env.get("GITHUB_REF"),
             env.get("GITHUB_REF_PROTECTED"),env.get("GITHUB_ACTOR_ID"),env.get("GITHUB_RUN_ATTEMPT"),
             env.get("RUNNER_OS"),env.get("RUNNER_ENVIRONMENT"))==
             (REPO,str(REPO_ID),REF,"true",str(BOT_ID),"1","Linux","github-hosted")
            and env.get("GITHUB_WORKFLOW_REF")==f"{REPO}/{WORKFLOW}@{REF}"
            and env.get("GITHUB_SHA")==env.get("GITHUB_WORKFLOW_SHA"))
    encoded=env.get("CHECKED_SUBJECT_B64","")
    digest=env.get("CHECKED_SUBJECT_SHA256","")
    require(type(encoded) is str and 0<len(encoded)<=10924)
    raw=base64.b64decode(encoded,validate=True)
    require(base64.b64encode(raw).decode("ascii")==encoded)
    checked=reviewed_subject(raw,digest,int(time.time()))
    root=Path(env["RUNNER_TEMP"])
    require(root.is_absolute() and root.resolve(strict=True)==root)
    with (root/"initial-alpha-commissioning.json").open("xb") as out:
        require(out.write(raw)==len(raw))
    predicate={"protocol":checked["Protocol"],"repository_id":REPO_ID,
               "purpose":"initial-alpha-commissioning-only","subject_sha256":hashlib.sha256(raw).hexdigest()}
    with (root/"initial-alpha-commissioning-predicate.json").open("xb") as out:
        out.write(json.dumps(predicate,sort_keys=True,separators=(",",":")).encode("ascii"))


if __name__=="__main__":
    try:
        main(os.environ)
    except Exception:
        sys.exit(1)
