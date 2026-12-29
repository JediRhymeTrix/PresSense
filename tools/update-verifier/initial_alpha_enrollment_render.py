"""Project only a verified public commissioning subject into the attestation job."""
import base64
import hashlib
import json
import os
from pathlib import Path
import sys
import time

from alpha_solo_commission import BOT_ID, REF, REPO, REPO_ID
WORKFLOW = ".github/workflows/initial-alpha-enrollment.yml"
from initial_alpha_commission_subject import canonical, integer, require, unique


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
    checked=json.loads(raw,object_pairs_hook=unique)
    now=int(time.time())
    require(type(checked) is dict and list(checked)==["Build","Issued","Expires"]
            and type(checked["Build"]) is dict and canonical(checked)==raw
            and hashlib.sha256(raw).hexdigest()==digest
            and integer(checked["Issued"]) and integer(checked["Expires"])
            and checked["Issued"]<=now<checked["Expires"]
            and checked["Expires"]-checked["Issued"]<=1800)
    root=Path(env["RUNNER_TEMP"])
    require(root.is_absolute() and root.resolve(strict=True)==root)
    with (root/"initial-alpha-enrollment.json").open("xb") as out:
        require(out.write(raw)==len(raw))

if __name__=="__main__":
    try:
        main(os.environ)
    except Exception:
        sys.exit(1)
