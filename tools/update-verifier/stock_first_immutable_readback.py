"""Read-only immutable stock FIRST seal; not upload, publication, or commissioning."""
import json
import subprocess

from initial_alpha_commission_subject import (
    MANAGED_TARGET, TAG, api_path, canonical, exact_asset, hex_id, integer,
    observe_release, release, require, unique,
)

WORKFLOW_ID = 438364100
WORKFLOW_PATH = ".github/workflows/release.yml"
REPO_ID = 1480203745
REPO = "JediRhymeTrix/PresSense"
BUNDLE_FIELDS = ("managed", "index", "archive")

def observe_release_run(read, run_id, commit):
    require(integer(run_id) and hex_id(commit, 40))
    run = read.json(api_path(f"/actions/runs/{run_id}"))
    workflow = read.json(api_path(f"/actions/workflows/{WORKFLOW_ID}"))
    repo = run.get("repository") or {}
    head_repo = run.get("head_repository") or {}
    require(type(run) is dict and run.get("id") == run_id and run.get("path") == WORKFLOW_PATH
            and run.get("workflow_id") == WORKFLOW_ID and run.get("event") == "workflow_dispatch"
            and run.get("run_attempt") == 1 and run.get("head_branch") == "main"
            and run.get("head_sha") == commit and run.get("status") == "completed"
            and run.get("conclusion") == "success" and workflow.get("id") == WORKFLOW_ID
            and workflow.get("path") == WORKFLOW_PATH
            and all(r.get("id") == REPO_ID and r.get("full_name") == REPO for r in (repo, head_repo)))

def verified_release(read, stage_raw, *, expected_stage_sha, release_id, workflow_run, bundles, verifier, expected_core_manifest):
    """Call only with separately approved scope and independently held verifier."""
    return _verify_release_after_run_gate(read,stage_raw,expected_stage_sha=expected_stage_sha,
            release_id=release_id,workflow_run=workflow_run,bundles=bundles,verifier=verifier,
            expected_core_manifest=expected_core_manifest,observe=observe_release_run)

def _verify_release_after_run_gate(read, stage_raw, *, expected_stage_sha, release_id, workflow_run,
                                   bundles, verifier, expected_core_manifest, observe, verifier_env=None):
    import hashlib
    require(type(stage_raw) is bytes and 0 < len(stage_raw) <= 4096 and hex_id(expected_stage_sha, 64)
            and hashlib.sha256(stage_raw).hexdigest() == expected_stage_sha
            and integer(release_id) and integer(workflow_run))
    stage = json.loads(stage_raw, object_pairs_hook=unique)
    require(type(stage) is dict and set(stage) ==
            {"commit", "tag", "managed", "archive_sha256", "archive_size", "index_sha256"}
            and type(stage["tag"]) is str and TAG.fullmatch(stage["tag"]) and hex_id(stage["commit"], 40))
    tag, commit = stage["tag"], stage["commit"]
    managed = stage["managed"]
    require(type(managed) is dict and set(managed) == {"format", "target", "flavor", "tag", "commit", "asset", "size", "sha256", "input_manifest_sha256"}
            and managed["commit"] == commit and managed["tag"] == tag and managed["target"] == MANAGED_TARGET
            and hex_id(expected_core_manifest, 64) and managed["input_manifest_sha256"] == expected_core_manifest
            and managed["asset"] == f"PresSense-{tag}-windows-x64-managed.zip"
            and integer(managed["size"], 128*1024*1024) and integer(stage["archive_size"], 256*1024*1024))
    digests = (managed["sha256"], stage["index_sha256"], stage["archive_sha256"])
    require(all(hex_id(s, 64) for s in digests) and len(set(digests)) == 3
            and type(bundles) is dict and set(bundles) == set(BUNDLE_FIELDS))
    observe(read, workflow_run, commit)
    body = read.json(api_path(f"/releases/{release_id}"))
    names = (managed["asset"], "update-index.json", f"PresSense-{tag}-windows-x64-first-enrollment.zip")
    managed_id, index_id, archive_id = (
        exact_asset(body, name, digest, size=size)
        for name, digest, size in zip(names, digests, (managed["size"], None, stage["archive_size"]))
    )
    require(len({managed_id, index_id, archive_id}) == 3)
    immutable = release({
        "Archive": dict(Name=names[2], SHA256=digests[2], AssetID=archive_id, Size=stage["archive_size"]),
        "Tag": tag, "Commit": commit, "Asset": names[0], "SHA256": digests[0], "IndexSHA256": digests[1],
        "Target": MANAGED_TARGET, "ReleaseID": release_id, "AssetID": managed_id, "Size": managed["size"],
    })
    checked = observe_release(read, immutable)
    require(exact_asset(checked, "update-index.json", digests[1], index_id) == index_id)
    subjects = []
    for key, name, digest in zip(BUNDLE_FIELDS, names, digests):
        bundle = bundles[key]
        require(type(bundle) is bytes and 0 < len(bundle) <= 256*1024)
        subjects.append(dict(name=name, sha256=digest, bundle=json.loads(bundle, object_pairs_hook=unique)))
    request = canonical(dict(tag=tag, commit=commit, run=workflow_run, subjects=subjects))
    # verifier is an independently held exact executable chosen by the calling protected host,
    # never from an Actions input or this release's assets.
    child = subprocess.run((verifier, "--stock-first-build-readback-v1"), input=request,
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=35, check=False,env=verifier_env)
    require(child.returncode == 0 and child.stdout == b"stock-first-build-verified-v1\n" and not child.stderr)
    return dict(protocol="stock-first-immutable-readback-v1", build_run=workflow_run,
                index_asset_id=index_id, immutable=immutable)
