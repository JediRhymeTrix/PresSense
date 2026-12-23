"""Linux synthetic replay comparison. Use locally built trusted agents only."""
import hashlib
import os
from pathlib import Path
import resource
import statistics
import subprocess
import sys
import tempfile
import time


def run(agent, trace, flags):
    before = resource.getrusage(resource.RUSAGE_CHILDREN)
    start = time.monotonic_ns()
    data = subprocess.check_output([agent, "replay", trace, "tests/fixtures/fast.conf", *flags])
    wall = (time.monotonic_ns() - start) / 1e6
    after = resource.getrusage(resource.RUSAGE_CHILDREN)
    cpu = (after.ru_utime + after.ru_stime - before.ru_utime - before.ru_stime) * 1000
    return data, cpu, wall


def compare(trace, agents, flags):
    results = {agent: [] for agent in agents}
    reference = None
    for trial in range(11):
        for agent in (agents if trial % 2 == 0 else reversed(agents)):
            data, cpu, wall = run(agent, trace, flags)
            if reference is None:
                reference = data
            if data != reference:
                raise SystemExit(f"Output mismatch for {agent}")
            if trial:
                results[agent].append((cpu, wall))
    print(flags, len(reference), "bytes", hashlib.sha256(reference).hexdigest())
    for agent, measurements in results.items():
        cpu, wall = map(statistics.median, zip(*measurements))
        print(agent, f"CPU {cpu:.2f} ms, wall {wall:.2f} ms")


if __name__ == "__main__":
    agents = sys.argv[1:]
    if not agents or len(agents) != len(set(agents)):
        raise SystemExit("Supply distinct executable paths with equivalent output")
    os.sched_setaffinity(0, {min(os.sched_getaffinity(0))})
    rows = Path("tests/fixtures/room.replay").read_text().splitlines()
    sample = {int(r.split()[0]): r.split()[1] for r in rows if r.startswith(("1510 ", "1800 "))}
    with tempfile.TemporaryDirectory() as scratch:
        trace = Path(scratch) / "synthetic.replay"
        trace.write_text("".join(f"{i*200} {sample[1510 if i%30 < 15 else 1800]}\n"
                                 for i in range(50000)))
        for flags in ([], ["--telemetry"]):
            compare(trace, agents, flags)
