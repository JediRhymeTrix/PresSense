"""Run from the repo with Python 3 and the extracted portable folder. No hardware I/O."""
from pathlib import Path
import os
import subprocess
import sys
import tempfile

fixtures = Path(__file__).resolve().parent / "fixtures"


def smoke(folder):
    ext = ".exe" if os.name == "nt" else ""
    agent = folder / ("pressense" + ext)
    desktop = folder / ("pressense-desktop" + ext)
    if sys.platform == "darwin":
        desktop = folder / "PresSense.app/Contents/MacOS/pressense-desktop"
        agent = desktop.with_name("pressense")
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
        run(desktop, "--portable", Path(work) / "profile", "--self-test", contains="passed")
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
    smoke(Path(sys.argv[1]).resolve())
