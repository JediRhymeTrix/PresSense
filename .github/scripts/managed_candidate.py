"""Owner-reviewed final managed Windows release subjects."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import sys
import tempfile
import tomllib

sys.path.insert(0, str(Path(__file__).resolve().parent))
from managed_review import (BOT_ID, RELEASE, ROOT, artifact_sha, check_context, corroborate,
                            api_path, encode, hex_id, number, owner_review, require, retained, review_text, root_dir, release_phase)
from candidate_payload import FULL_TAGS, LOWER, MANAGED_TAGS
from release_subjects import subjects as subject_names, keys, check_release
from compile_managed_release import compile_subjects, policy_sha
from managed_alpha_solo_observer import unique
from initial_alpha_commission_subject import canonical

ARCHIVE = "managed-candidate-subjects"
PROOFS = "managed-candidate-provenance"



def candidate_state(env, job):
    source, run = check_context(env, RELEASE, job, BOT_ID)
    tag = env["RELEASE_TAG"]
    require(tag in MANAGED_TAGS and env["CANDIDATE_OPT_IN"] == "true"
            and env["BUILD_POLICY_SHA256"] == policy_sha()
            and env["ORDINARY_STOCK"] == "false" and env["CANDIDATE_PUBLISH"] in {"true", "false"})
    version = tomllib.loads((ROOT / "desktop/Cargo.toml").read_text(encoding="utf8"))["package"]["version"]
    lock = tomllib.loads((ROOT / "desktop/Cargo.lock").read_text(encoding="utf8"))
    require("v" + version == tag and [row["version"] for row in lock["package"]
            if row["name"] == "pressense-desktop"] == [version] and
            (ROOT / "CHANGELOG.md").read_text(encoding="utf8").splitlines().count("## " + tag) == 1)
    return source, run, release_phase(tag, env["CANDIDATE_PUBLISH"])


def compile_candidate(env):
    source, _, _ = candidate_state(env, "compile-managed-candidate")
    require(os.name == "nt" and not any(env.get(n) for n in
            ("GH_TOKEN","GITHUB_TOKEN","ACTIONS_ID_TOKEN_REQUEST_TOKEN","ACTIONS_ID_TOKEN_REQUEST_URL")))
    root = root_dir(env)
    pins = compile_subjects(source, env["RELEASE_TAG"], root/ARCHIVE, root/"managed-camera",
                            root/"managed-work", root/"managed-cargo",
                            setup=(root/"managed-setup") if env["RELEASE_TAG"] in FULL_TAGS else None)
    with open(env["GITHUB_OUTPUT"], "a", encoding="ascii") as stream:
        for key, value in pins.items():
            print(f"{key}={value}", file=stream)


def subject_pins(env):
    pins = {k: env["PIN_" + k.upper()] for k in keys(env["RELEASE_TAG"])}
    require(all(hex_id(v, 64) for v in pins.values()) and hex_id(env["BUILD_POLICY_SHA256"], 64))
    return pins


def review_scope(env, job):
    source, run, phase = candidate_state(env, job)
    read, _, _ = corroborate(env, phase, job)
    retained(read, run, source, env["SUBJECT_ID"], env["SUBJECT_DIGEST"], ARCHIVE)
    pins = subject_pins(env)
    check_release(root_dir(env) / ARCHIVE, env["RELEASE_TAG"], source, pins)
    binding = dict(pins, tag=env["RELEASE_TAG"], build=env["BUILD_POLICY_SHA256"],
                   artifact=number(env["SUBJECT_ID"]), digest=artifact_sha(env["SUBJECT_DIGEST"]))
    return read, source, run, phase, binding


def describe(env):
    _, source, run, phase, binding = review_scope(env, "inspect-managed-candidate")
    with open(env["GITHUB_STEP_SUMMARY"], "a", encoding="ascii") as text:
        print("### Verified candidate measurements", file=text)
        print("    " + encode(binding).decode("ascii"), file=text)
        if phase in ("first", "candidate"):
            print("Only after independent review of these exact bytes, the approval comment is", file=text)
            print("    " + review_text(phase, run, source, binding), file=text)


def approved(env, job):
    read, source, run, phase, binding = review_scope(env, job)
    require(phase in ("first", "candidate"))
    owner_review(env, phase, job, binding)
    return read, source, run


def readback(exe, digest, tag, commit, run, subjects):
    """Run the reviewed SDK verifier without a GitHub token or a caller-selected trust root."""
    require(tag in MANAGED_TAGS and hex_id(digest, 64) and exe.resolve(strict=True) == exe)
    with exe.open("rb") as f:
        st = os.fstat(f.fileno())
        require(stat.S_ISREG(st.st_mode) and st.st_nlink == 1 and 0 < st.st_size <= 96 * 1024 * 1024
                and hashlib.file_digest(f, "sha256").hexdigest() == digest)
        prefix = "stock-first" if tag == LOWER else "managed-candidate"
        # The verifier checks Go struct order, unlike the sorted owner-review JSON.
        request = canonical(dict(tag=tag, commit=commit, run=run, subjects=subjects))
        require(sys.platform.startswith("linux") and st.st_mode & stat.S_IXUSR and not st.st_mode & 0o022)
        proc = subprocess.run([f"/proc/{os.getpid()}/fd/{f.fileno()}", "--" + prefix + "-build-readback-v1"],
                              input=request, capture_output=True, timeout=35, check=False,
                              env={"PATH": "/usr/bin:/bin", "HOME": str(exe.parent)})
        require(proc.returncode == 0 and not proc.stderr and
                proc.stdout == (prefix + "-build-verified-v1\n").encode("ascii"))


def admit_publication(env):
    job = "publish-managed-candidate"
    read, source, run = approved(env, job)
    root = root_dir(env)
    proof = root / PROOFS
    tag = env["RELEASE_TAG"]
    expected = subject_names(tag)
    retained(read, run, source, env["PROOF_ID"], env["PROOF_DIGEST"], PROOFS)
    require(proof.resolve(strict=True) == proof and
            {p.name for p in proof.iterdir()} == {key + ".sigstore.json" for key in expected})
    pins = subject_pins(env)
    subjects = []
    for key, leaf in expected.items():
        path = proof / (key + ".sigstore.json")
        require(path.resolve(strict=True) == path and path.is_file() and path.stat().st_nlink == 1
                and 0 < path.stat().st_size <= 256 * 1024)
        subjects.append(dict(name=leaf, sha256=pins[key], bundle=json.loads(path.read_bytes(), object_pairs_hook=unique)))
    readback(root / "release-readback", env["VERIFIER_SHA256"], tag, source, run, subjects)
    # Re-observe the original after the independent verifier, immediately before copying.
    require(approved(env, job)[1:] == (source, run))
    out = ROOT / "release-output"
    require(Path.cwd() == ROOT and out.resolve(strict=True) == out)
    for key, name in expected.items():
        with (root / ARCHIVE / name).open("rb") as src, (out / name).open("xb") as dst:
            shutil.copyfileobj(src, dst)
        with (out / name).open("rb") as dst:
            require(hashlib.file_digest(dst, "sha256").hexdigest() == pins[key])
        # Publish the exact public bundle verified above, never a signing credential.
        with (out / (key + ".sigstore.json")).open("xb") as dst:
            dst.write(canonical(subjects[list(expected).index(key)]["bundle"]))


def read_released_bytes(env, release, published):
    """Compare the original signed subjects with GitHub's asset streams by numeric ID."""
    read, source, _ = approved(env, "publish-managed-candidate")
    tag = env["RELEASE_TAG"]
    ident = number(env["EXPECTED_RELEASE_ID"])
    require(release["id"] == ident and release["target_commitish"] == source
            and release["draft"] is (not published) and release["prerelease"] is True
            and release["name"] == env["EXPECTED_RELEASE_TITLE"])
    if published:
        require(release["immutable"] is True and release["tag_name"] == tag)
    items = release["assets"]
    by_name = {a["name"]: a for a in items}
    require(len(items) == len(by_name) == len({a["id"] for a in items})
            and all(type(a["id"]) is int and a["id"] > 0 for a in items))
    pins = subject_pins(env)
    for key, name in subject_names(tag).items():
        asset = by_name[name]
        local = ROOT / "release-output" / name
        require(asset["state"] == "uploaded" and asset["digest"] == "sha256:" + pins[key]
                and asset["size"] == local.stat().st_size and 0 < asset["size"] <= 128 * 1024 * 1024)
        with tempfile.TemporaryFile(dir=root_dir(env)) as copy:
            subprocess.run(["gh", "api", "--hostname", "github.com", "--method", "GET",
                "-H", "Accept: application/octet-stream", api_path(f"/releases/assets/{asset['id']}")],
                env=dict(env), stdout=copy, stderr=subprocess.DEVNULL, timeout=90, check=True)
            require(copy.tell() == asset["size"])
            copy.seek(0)
            require(hashlib.file_digest(copy, "sha256").hexdigest() == pins[key])
    # Compare immutable identities, ignoring download counters and other mutable counters.
    def identity(obj):
        return (obj["id"], obj["target_commitish"], obj["name"], obj["prerelease"],
                sorted((a["id"], a["name"], a["state"], a["size"], a["digest"]) for a in obj["assets"]))
    current = read.json(api_path(f"/releases/{ident}"))
    require(identity(current) == identity(release) and current["draft"] is (not published)
            and current["tag_name"] == release["tag_name"] and current["body"] == release["body"]
            and (not published or current["immutable"] is True))
    print(hashlib.sha256(encode(identity(current))).hexdigest())


if __name__ == "__main__":
    actions = {"compile": compile_candidate, "inspect": describe,
               "review": lambda env: approved(env, "review-managed-candidate"),
               "publish-input": admit_publication,
               "read-draft": lambda env: read_released_bytes(env, json.load(sys.stdin, object_pairs_hook=unique), False),
               "read-published": lambda env: read_released_bytes(env, json.load(sys.stdin, object_pairs_hook=unique), True)}
    try:
        require(len(sys.argv) == 2)
        actions[sys.argv[1]](os.environ)
    except Exception:
        raise SystemExit("Candidate refused. Verify exact protected source, compiler policy, review and provenance.") from None
