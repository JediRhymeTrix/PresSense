#!/usr/bin/env python3
"""Exercise the recorder and native scorer using only Linux virtual terminals."""

import os
from pathlib import Path
import pty
import select
import subprocess
import sys
import tempfile
import time

from score_holdout import load_labels, replay


OCCUPIED = bytes.fromhex(
    "f4f3f2f1230001aa038c003f98002d9600080802043f0a071404070100012d0e050707080603015500f8f7f6f5"
)


def run(driver, agent, profile):
    with tempfile.TemporaryDirectory() as temporary:
        root = Path(temporary)
        port = root / "virtual-radar"
        trace = root / "synthetic.replay"
        empty = bytearray(OCCUPIED)
        empty[19:37] = bytes(18)
        batch = subprocess.check_output([driver, "--batch-fixture"], input=empty + OCCUPIED, timeout=3)
        assert [line for line in batch.splitlines() if line.startswith(b"200 ")] == [
            b"200 " + empty.hex().encode(), b"200 " + OCCUPIED.hex().encode()]
        trace.write_bytes(batch)
        transitions = subprocess.check_output([agent, "replay", trace, profile], timeout=3)
        assert [r for r in transitions.splitlines() if r.startswith(b"200 state=")] == [
            b"200 state=pending reason=no-evidence", b"200 state=present reason=motion"]
        master, slave = pty.openpty()
        port.symlink_to(os.ttyname(slave))
        held = {master, slave}

        def close(fd):
            os.close(fd)
            held.remove(fd)

        try:
            with trace.open("wb") as output, subprocess.Popen(
                [driver, str(port)], stdin=subprocess.PIPE, stdout=output, stderr=subprocess.PIPE,
            ) as recorder:
                try:
                    ready, _, _ = select.select([recorder.stderr], [], [], 3)
                    assert ready and recorder.stderr.readline().startswith(b"Recording.")
                    second_owner = subprocess.run([driver, str(port)], stdin=subprocess.DEVNULL,
                                                  capture_output=True, timeout=3)
                    assert second_owner.returncode == 1 and second_owner.stdout == b""
                    assert b"Cannot open the selected radar" in second_owner.stderr
                    os.write(master, OCCUPIED + OCCUPIED)

                    def label(phase):
                        recorder.stdin.write(phase + b"\n")
                        recorder.stdin.flush()
                        time.sleep(0.03)

                    time.sleep(0.03)
                    label(b"lean")
                    label(b"away")
                    time.sleep(0.6)
                    # A partial report cannot leak past unplug into a later connection.
                    os.write(master, OCCUPIED[:12])
                    time.sleep(0.03)
                    close(master)
                    close(slave)
                    master, slave = pty.openpty()
                    held.update({master, slave})
                    port.unlink()
                    port.symlink_to(os.ttyname(slave))
                    label(b"blip")
                    time.sleep(0.65)
                    os.write(master, OCCUPIED[12:] + OCCUPIED)
                    label(b"return")
                    label(b"stop")
                    assert recorder.wait(timeout=3) == 0, recorder.stderr.read()
                finally:
                    if recorder.poll() is None:
                        recorder.kill()
        finally:
            for fd in held:
                os.close(fd)

        data = trace.read_bytes()
        rows = [line.split() for line in data.splitlines() if line and not line.startswith(b"#")]
        assert sorted(int(row[0]) for row in rows) == [int(row[0]) for row in rows]
        assert [row[1] for row in rows] == [
            b"disconnect", b"connect", OCCUPIED.hex().encode(), OCCUPIED.hex().encode(),
            b"disconnect", b"connect", OCCUPIED.hex().encode(), b"tick",
        ], rows
        assert len(load_labels(data, embedded=True)) == 5
        result = replay(Path(agent), Path(profile), trace, None)
        assert result["approved"] is False
        assert any(item["reason"] == "stale" for item in result["unknown_transitions"]), result
        assert result["sha256"]["labels"]
        incomplete = root / "incomplete.replay"
        incomplete.write_bytes(b"\n".join(data.splitlines()[:-1]) + b"\n")
        try:
            replay(Path(agent), Path(profile), incomplete, None)
        except ValueError as error:
            assert "Incomplete recorder output" in str(error)
        else:
            raise AssertionError("An interrupted recording was accepted.")
        print("PTY recorder passed: exclusive ownership, ordered burst reports, stale gap, reconnect, labels, stop and no approval")


if __name__ == "__main__":
    run(*sys.argv[1:])
