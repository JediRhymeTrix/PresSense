"""Actual original Windows-only materialization, from approved source, never an Actions input pack."""
from pathlib import Path
import os
import re
import sys
import time

HERE=Path(__file__).resolve().parents[2]
sys.path.insert(0,str(HERE/"tools/update-verifier"))
from hosted_owner_original import REPO, REPO_ID, BOT, REF, pin, require
from stock_same_run_native_provider import PROVIDER, checked_checkout, module_from_bytes


def prepare(env):
    source=env.get("GITHUB_SHA")
    run=env.get("GITHUB_RUN_ID","")
    tree=env.get("PS_HOSTED_PRODUCT_TREE")
    toolchain=env.get("PS_HOSTED_TOOLCHAIN_SHA256")
    plan=env.get("PS_HOSTED_BUILD_ONLY_PLAN_SHA256")
    native=env.get("PS_STOCK_NATIVE_PREPARE_SHA256")
    until=env.get("PS_HOSTED_ORIGINAL_CUTOFF","")
    require(os.name=="nt" and (env.get("GITHUB_REPOSITORY"),env.get("GITHUB_REPOSITORY_ID"),env.get("GITHUB_ACTOR_ID"),
          env.get("GITHUB_REF"),env.get("GITHUB_REF_PROTECTED"),env.get("GITHUB_EVENT_NAME"),env.get("GITHUB_RUN_ATTEMPT"),
          env.get("GITHUB_JOB"),env.get("RUNNER_ENVIRONMENT"),env.get("RUNNER_OS"),env.get("RUNNER_ARCH"))==
         (REPO,str(REPO_ID),str(BOT),REF,"true","workflow_dispatch","1","frozen-windows","github-hosted","Windows","X64")
         and env.get("GITHUB_WORKFLOW_REF")==f"{REPO}/.github/workflows/managed-windows-build.yml@{REF}"
         and pin(source,40) and env.get("PS_HOSTED_PRODUCT_COMMIT")==env.get("GITHUB_WORKFLOW_SHA")==source
         and pin(tree,40) and all(pin(x,64) for x in (toolchain,plan,native))
         and re.fullmatch(r"[1-9][0-9]{0,15}",run) and re.fullmatch(r"[1-9][0-9]{9}",until)
         and time.time()<int(until) and not env.get("GH_TOKEN") and not env.get("GITHUB_TOKEN"),"not original token-free stock Windows materialization")
    require(not any(k.startswith("PS_HOSTED_INPUT_") for k in env),"raw stock role transport retired")
    run_root=Path("C:/PresSense-Hosted-Build-Only")/run
    require(not run_root.exists(),"fresh original stock Windows root required")
    provider=module_from_bytes(checked_checkout(HERE,native),native,HERE/PROVIDER)
    entry=getattr(provider,"prepare_original_stock_source_and_toolchain",None)
    require(callable(entry),"same-run native provider lacks a reviewed source/toolchain materializer")
    entry(checkout=HERE,run_root=run_root,run=int(run),source=source,tree=tree,
          toolchain_sha256=toolchain,build_scope_sha256=plan,cutoff=int(until))
    incoming=run_root/"inputs"
    scratch=run_root/"scratch"
    require(time.time()<int(until) and incoming.is_dir() and scratch.is_dir() and not any(scratch.iterdir())
          and not (incoming/"role-kit").exists() and not (incoming/"companions").exists(),
          "stock same-run preparation must not supply prebuilt roles")


if __name__=="__main__":
    try:
        prepare(os.environ)
    except Exception:
        raise SystemExit(1)
