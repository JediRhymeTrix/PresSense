"""Run from the repo with Python 3 and the extracted portable folder. No hardware I/O."""
import argparse
import hashlib
import json
from pathlib import Path
import os
import subprocess
import sys
import tempfile

fixtures = Path(__file__).resolve().parent / "fixtures"


def package_binaries(folder):
    ext = ".exe" if os.name == "nt" else ""
    root = folder / "PresSense.app/Contents/MacOS" if sys.platform == "darwin" else folder
    return root / ("pressense" + ext), root / ("pressense-desktop" + ext)


def smoke_holdout(folder):
    support = folder / "internal" / "support"
    manifest = json.loads((support / "manifest.json").read_text(encoding="ascii"))
    identity = (folder / "BUILD-INFO.txt").read_text(encoding="ascii").splitlines()
    assert manifest["kind"] == "private-portable-qa-holdout"
    assert manifest["fixture_evidence"] == "synthetic"
    assert manifest["python_minimum"] == "3.9"
    assert f"commit={manifest['commit']}" in identity
    assert set(manifest["files"]) == {"score_holdout.py", "HOLDOUT.md", "synthetic.conf", "synthetic.replay"}
    for name, expected in manifest["files"].items():
        assert hashlib.sha256((support / name).read_bytes()).hexdigest() == expected, name
    assert b"# SYNTHETIC QA fixture" in (support / "synthetic.replay").read_bytes()

    agent, _ = package_binaries(folder)
    with tempfile.TemporaryDirectory(prefix="pressense synthetic smoke ") as cwd:
        args = [sys.executable, "-B", support / "score_holdout.py", agent, support / "synthetic.conf"]
        result = subprocess.run([*args, support / "synthetic.replay"], cwd=cwd,
                                capture_output=True, text=True, timeout=40, check=True)
        score = json.loads(result.stdout)
        assert score["approved"] is False
        assert score["input_provenance"] == "synthetic_fixture"
        assert score["sha256"]["trace"] == manifest["files"]["synthetic.replay"]
        assert score["false_sleep_candidates"] == score["false_wake_candidates"] == 0
        assert [p["confirmation_ms"] for p in score["phases"][:5]] == [0, None, 1000, None, 100]
        totals = score["duration_ms"]
        assert totals["total_ms"] == 3721
        assert sum(value for key, value in totals.items() if key != "total_ms") == 3721
        assert totals == {"total_ms": 3721, "expected_ms": 1220, "unexpected_ms": 100,
                          "pending_ms": 2000, "unavailable_ms": 401}
        for phase in score["phases"]:
            assert sum(phase["state_ms"].values()) == phase["end_ms"] - phase["start_ms"]
        incomplete = Path(cwd) / "interrupted-synthetic.replay"
        lines = (support / "synthetic.replay").read_bytes().splitlines()
        incomplete.write_bytes(b"\n".join(lines[:-1]) + b"\n")
        rejected = subprocess.run([*args, incomplete], cwd=cwd, capture_output=True,
                                  text=True, timeout=40)
        assert rejected.returncode == 2 and not rejected.stdout
        assert "Incomplete recorder output" in rejected.stderr
    print("Synthetic QA only: packaged holdout scorer and native replay passed. Approval stayed false.")


def smoke_linux_loader(folder, work):
    # This test uses only the freshly built package after CI inventory checks.
    env = {key: value for key, value in os.environ.items() if not key.startswith("LD_")}
    camera = folder / "camera"
    executables = (folder / "pressense", folder / "pressensectl", folder / "pressense-desktop",
                   camera / "pressense-camera", folder / "setup/uv")
    libraries = (camera / "libonnxruntime.so", camera / "libonnxruntime_providers_shared.so")
    for image in (*executables, *libraries):
        with image.open("rb") as source:
            elf = source.read(20)
        assert elf[:6] == b"\x7fELF\x02\x01" and elf[18:20] == b"\x3e\x00", image
        if image in executables:
            assert os.access(image, os.X_OK), image

    result = subprocess.run(["/usr/bin/ldd", camera / "pressense-camera"], cwd=work,
                            env=env, capture_output=True, text=True, timeout=10, check=True)
    assert "not found" not in result.stdout + result.stderr, result.stdout + result.stderr
    # The camera worker loads its adjacent ONNX library by absolute path.
    subprocess.run([sys.executable, "-I", "-B", "-c",
                    "import ctypes, os, sys; "
                    "assert ctypes.CDLL(sys.argv[1], mode=os.RTLD_NOW).OrtGetApiBase; "
                    "ctypes.CDLL(sys.argv[2], mode=os.RTLD_NOW)", *libraries],
                   cwd=work, env=env, timeout=10, check=True)


def windows_release_adapters(agent, desktop, output):
    # Check the two extracted release images and the running desktop's own
    # self-test. A feature-enabled sibling test owner cannot satisfy this.
    native, owner = agent.read_bytes(), desktop.read_bytes()
    assert hashlib.sha256(native).hexdigest().encode("ascii") in owner, "wrong or unpinned native helper"
    for label in (b"Developer Events and webhooks", b"Configure Developer Events",
                  b"Best-effort Dolby Vision playback", b"Match playback on this display",
                  b"EnableTraceEx2", b"--developer-events-v1"):
        assert label in owner, f"missing Windows release adapter {label}"
    for marker in (b"PSER1 ", b"--developer-events-v1", b"PSM2 ", b"PSW2 "):
        assert marker in native, f"missing native bridge {marker}"
    assert "Windows developer ready decoder and Dolby playback decoder passed with opt-ins off." in output
    assert "Automatic Dolby discovery, display routing and end delay passed offline." in output


def smoke(folder, *, verified_linux_release=False, windows_release=False):
    agent, desktop = package_binaries(folder)
    count = 0

    def run(binary, *args, code=0, contains="", stdin=""):
        nonlocal count
        result = subprocess.run([binary, *args], input=stdin, text=True, capture_output=True,
                                timeout=30, cwd=work)
        if result.returncode != code or contains not in result.stdout + result.stderr:
            raise AssertionError((binary.name, args, result.returncode, result.stdout, result.stderr))
        count += 1
        return result.stdout

    with tempfile.TemporaryDirectory(prefix="pressense smoke ") as work:
        if verified_linux_release:
            smoke_linux_loader(folder.resolve(), work)
        fast = fixtures / "fast.conf"
        room = fixtures / "room.replay"
        for binary in (agent, desktop):
            run(binary, "--help", contains="--help")
            run(binary, "--unknown", code=2, contains="--help")
        version = run(agent, "--version", contains="PresSense ").strip()
        assert version == run(desktop, "--version").strip()
        for args in [("--self-test", "--setup-self-test"), ("--demo", "--background"),
                     ("--portable", "--demo"), ("--pipe-fixture", "sample")]:
            run(desktop, *args, code=2)
        output = run(desktop, "--portable", Path(work) / "profile", "--self-test", contains="passed")
        if windows_release:
            windows_release_adapters(agent, desktop, output)
        assert not (Path(work) / "profile").exists()
        if os.name == "nt":
            run(agent, "monitor-cycle", "", "0F,0f", code=1, contains="distinct")
            run(agent, "monitor-cycle", "", "0F0F,11", code=1, contains="distinct")
            # Invalid levels must fail before launching a worker.
            run(agent, "camera-test", "0" * 64, "65", "101", code=2)
            run(agent, "camera-test", "0" * 64, "0", "65", code=2)
        run(agent, "doctor", fast, contains="OS idle")
        run(agent, "doctor", fixtures / "power.conf", contains="display sleep requested")
        run(agent, "validate", fast)
        run(agent, "validate", fixtures / "invalid.conf", code=1, contains="config line 3")
        run(agent, "doctor", "missing.conf", code=1)
        run(agent, "replay", room, "--bad", code=2)
        run(agent, "replay", room, "--trace-fade", "--trace-actions", code=2)
        for case in ("room", "distance", "crt"):
            config = fast if case == "room" else fixtures / (case + ".conf")
            output = run(agent, "replay", fixtures / (case + ".replay"), config, "--trace-fade")
            assert output == (fixtures / (case + ".expected")).read_text(), case
        run(agent, "replay", room, fast, "--telemetry", contains="present")
        actions = run(agent, "replay", room, fixtures / "actions.conf", "--trace-actions")
        assert actions.count("simulated-lock") == 1 and "1300 idle-system release" in actions
        power = run(agent, "replay", room, fixtures / "power.conf", "--trace-power")
        assert power.count("simulated-display-sleep") == power.count("simulated-display-wake") == 2
        assert "simulated-display" not in run(agent, "replay", room, fast, "--trace-power")
        plan = run(agent, "display-plan", fast, fixtures / "displays.groups")
        assert "First-ID" in plan and "HDR-ID" in plan
        run(agent, "display-plan", fast, fixtures / "duplicate.groups", code=1)
        menu = "6\n101\n99\n1200\n0\n0,120,500,880,1000\ny\n"
        run(agent, "presets", fast, "new.conf", stdin=menu, contains="Profile saved")
        run(agent, "presets", fast, "new.conf", stdin=menu, code=1, contains="already exist")
        run(agent, "preview", "new.conf", contains="50% through transition")
        run(agent, "preview-strip", fast)
        print(f"{version}: {count} offline process checks passed")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run with Python assertions enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("--holdout-only", action="store_true")
    parser.add_argument("--windows-release", action="store_true")
    parser.add_argument("--verified-linux-release", action="store_true",
                        help="audit loader only for the exact Linux release package already verified by CI")
    arguments = parser.parse_args()
    if arguments.windows_release and (os.name != "nt" or arguments.holdout_only):
        parser.error("--windows-release requires the extracted Windows release")
    if arguments.verified_linux_release and (sys.platform != "linux" or arguments.holdout_only):
        parser.error("--verified-linux-release requires Linux release smoke")
    folder = arguments.folder.resolve()
    if arguments.holdout_only:
        smoke_holdout(folder)
    else:
        smoke(folder, verified_linux_release=arguments.verified_linux_release, windows_release=arguments.windows_release)
        if (folder / "internal" / "support").exists():
            smoke_holdout(folder)
