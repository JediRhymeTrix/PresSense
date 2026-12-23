"""Exercise the production radar parser and classifier with synthetic reports only."""

from pathlib import Path
import subprocess
import sys
import tempfile


def check(agent, fixtures):
    lines = (fixtures / "room.replay").read_text().splitlines()
    occupied = next(line.split()[1] for line in lines if line.startswith("1510 "))
    empty = next(line.split()[1] for line in lines if line.startswith("1800 "))
    with tempfile.TemporaryDirectory() as work:
        root = Path(work)
        profile = root / "overview.conf"
        profile.write_text("absence_ms=60000\nreturn_ms=80\nstale_ms=900\n", encoding="ascii")

        def replay(records):
            trace = root / "overview.replay"
            trace.write_text("\n".join(records) + "\n", encoding="ascii")
            return subprocess.check_output([agent, "replay", trace, profile, "--telemetry"], text=True)

        present = replay([f"0 {occupied}", *(f"{stamp} {empty}" for stamp in range(100, 60101, 300)),
                          f"60400 {occupied}", f"60500 {occupied}", "61400 tick"])
        assert "100 state=pending reason=no-evidence" in present
        assert "detail no-evidence away 59700 none" in present
        assert "60100 state=away reason=absence" in present
        assert "PS2 1 60400 detail absence return 80 none" in present
        assert "60500 state=present reason=motion" in present
        assert "61400 state=unknown reason=stale" in present
        stale = replay([f"0 {occupied}", f"100 {empty}", "62000 tick"])
        assert "1000 state=unknown reason=stale" in stale
        assert "state=away" not in stale
        paused = replay([f"0 {occupied}", "10 pause", f"300 {empty}", "62000 tick"])
        assert "PS2 1 10 hold" in paused and "PS2 1 300 frame" not in paused
        assert "state=away" not in paused
        print("Native synthetic overview replay passed: 60-second away, return debounce, stale and paused")


if __name__ == "__main__":
    check(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())
