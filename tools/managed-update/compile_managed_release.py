"""The managed release compiler runs in an isolated read-only job without signing access."""
from pathlib import Path
import hashlib
import os
import shutil
import subprocess
import sys

import package_windows as core
import package_windows_first_enrollment as enrollment
from release_subjects import MANAGED_TAGS, stage_release
from managed_full_archive import TAGS as FULL_TAGS, stage_resources

ROOT = Path(__file__).resolve().parents[2]
HERE = ROOT / ".github/scripts"
POLICY = ROOT / "tools/managed-update/managed-release-policy.json"
TARGET = "x86_64-pc-windows-msvc"
GO = "go1.27.3"
RUST = "1.88.0"


def policy_sha():
    # Git blob bytes avoid machine-specific core.autocrlf changes on Windows.
    raw = POLICY.read_bytes().replace(b"\r\n", b"\n")
    return core.digest(raw)


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def compile_subjects(source, tag, package, camera, scratch, target_dir, *, setup=None):
    """Offline compilation. Producer and reader observe the same public end products."""
    core.require(os.name == "nt" and tag in MANAGED_TAGS and camera.resolve(strict=True) == camera
                 and not scratch.exists() and not package.exists() and (tag in FULL_TAGS) == (setup is not None),
                 "unexpected compile scope")
    env = {k:v for k,v in os.environ.items()
           if not k.upper().startswith(("GH_", "GITHUB_", "ACTIONS_", "RUNNER_", "PRESSENSE_", "PS_"))}
    env.update(CARGO_NET_OFFLINE="true", CARGO_BUILD_JOBS="4", CARGO_TARGET_DIR=str(target_dir),
               GOENV="off", GOWORK="off", GOPROXY="off", GOSUMDB="off", GOTOOLCHAIN="local",
               GOTELEMETRY="off", CGO_ENABLED="0", GOOS="windows", GOARCH="amd64", GOAMD64="v1",
               RUSTUP_TOOLCHAIN=RUST, GIT_NO_REPLACE_OBJECTS="1", GIT_OPTIONAL_LOCKS="0")
    def run(*cmd, cwd=ROOT, capture=False, log=None):
        result = subprocess.run([str(x) for x in cmd], env=env, cwd=cwd, timeout=1500,
                                stdout=subprocess.PIPE if capture else log, check=True)
        if capture:
            return result.stdout.decode().strip()

    def check_source():
        core.require(run("git", "rev-parse", "HEAD", capture=True) == source
                     and not run("git", "status", "--porcelain", "--untracked-files=normal", capture=True),
                     "managed source differs from the approved clean commit")

    check_source()
    desktop = ROOT / "desktop"
    core.require(run("rustc", "-V", cwd=desktop, capture=True).startswith("rustc " + RUST + " ")
                 and run("go", "version", capture=True) == "go version " + GO + " windows/amd64",
                 "wrong compiler selection")
    scratch.mkdir()
    tools, native, stage = scratch/"companions", scratch/"native", scratch/"stage"
    tools.mkdir()
    pins = {}
    for name, role in enrollment.TOOLS.items():
        module = ROOT / "tools" / ("update-" + role)
        run("go", "mod", "verify", cwd=module)
        run("go", "build", "-mod=readonly", "-trimpath", "-buildvcs=false",
            "-ldflags", "-s -w", "-o", tools / name, ".", cwd=module)
        pins[name] = digest(tools/name)
        env["PRESSENSE_UPDATE_" + role.upper() + "_SHA256"] = pins[name]
    run("cmake", "-S", ROOT, "-B", native, "-G", "Visual Studio 17 2022", "-A", "x64",
        "-DPRESSENSE_CAMERA_DEPS=" + camera.as_posix())
    run("cmake", "--build", native, "--config", "Release", "--target", "pressense",
        "--parallel", "4")
    binaries = native / "Release"
    stage.mkdir()
    setup_pin = None
    if setup is not None:
        setup_pin = stage_resources(binaries / "camera", setup, stage, tag)
        env["PRESSENSE_SETUP_INDEX"] = setup_pin
    run("go", "build", "-tags=presense_user_launcher,presense_user_entry",
        "-mod=readonly", "-trimpath", "-buildvcs=false", "-ldflags", "-s -w -H windowsgui",
        "-o", binaries/"pressense-launcher.exe", ".", cwd=ROOT/"tools/update-verifier")
    env.update(PRESSENSE_HELPER_SHA256=digest(binaries/"pressense.exe"), PRESSENSE_BUILD_ID=source)
    check = HERE / "check_managed_cargo_features.py"
    features = run(sys.executable, "-B", check, "--profile", capture=True)
    report = scratch / "managed-build.jsonl"
    with report.open("xb") as log:
        run("cargo", "build", "--offline", "--locked", "--release", "--bins", "--features", features,
            "--target", TARGET, "--message-format=json-render-diagnostics", cwd=desktop, log=log)
    managed = target_dir / TARGET / "release"
    run(sys.executable, "-B", check, report, desktop / "Cargo.toml", managed)
    for name in core.FILES:
        directory = binaries if name in {"pressense.exe", "pressense-launcher.exe"} else managed
        shutil.copyfile(directory/name, stage/name)
    check_source()
    return stage_release(tag, source, stage, tools, package, pins, setup_expect=setup_pin)
