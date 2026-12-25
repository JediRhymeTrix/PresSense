#!/usr/bin/env python3
"""Score a local continuous holdout using PresSense's offline native radar replay."""

import argparse
from bisect import bisect_right
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tempfile

PHASES = {"sit", "lean", "away", "return", "blip"}
OCCUPIED = {"sit", "lean", "return"}
TRANSITION = re.compile(r"(\d+) state=(unknown|present|pending|away) reason=([a-z-]+)")
MAX_TRACE_BYTES = 8_000_000
MAX_SESSION_MS = 86_400_000


def read_bounded(path, ceiling):
    with path.open("rb") as stream:
        data = stream.read(ceiling + 1)
    if len(data) > ceiling:
        raise ValueError(f"Input exceeds {ceiling} bytes.")
    return data


def load_labels(data, embedded=False):
    labels = []
    for line in data.decode("ascii").splitlines():
        if embedded:
            if not line.startswith("# label "):
                continue
            line = line.removeprefix("# label ")
        if not line or line.startswith("#"):
            continue
        when, phase = line.split()
        time = int(when)
        if phase not in PHASES or not 0 <= time <= MAX_SESSION_MS:
            raise ValueError("Invalid holdout label.")
        if labels and time <= labels[-1][0]:
            raise ValueError("Holdout labels must strictly increase.")
        labels.append((time, phase))
    if not labels or labels[0][0] != 0:
        raise ValueError("Label the start at timestamp zero.")
    if {phase for _, phase in labels} != PHASES:
        raise ValueError("Label sit, lean, away, blip and return in the continuous trace.")
    return labels


def score(labels, transitions, end):
    if labels[-1][0] >= end:
        raise ValueError("The last label must precede the final replay record.")
    starts = [time for time, _ in labels]
    states = ("unknown", "pending", "present", "away")
    phases = [
        {"start_ms": time, "end_ms": stop, "phase": phase, "confirmation_ms": None,
         "state_ms": dict.fromkeys(states, 0)}
        for (time, phase), stop in zip(labels, [*starts[1:], end])
    ]
    result = {"approved": False, "scope": "replayed radar states only; no display actions observed",
              "false_sleep_candidates": 0, "false_wake_candidates": 0,
              "unknown_transitions": [], "phases": phases}
    prior = "unknown"
    cursor = 0
    last_event = 0

    def accrue(until):
        nonlocal cursor
        while cursor < until:
            index = bisect_right(starts, cursor) - 1
            phase = phases[index]
            stop = min(until, phase["end_ms"])
            phase["state_ms"][prior] += stop - cursor
            cursor = stop

    for time, state, reason in transitions:
        if not last_event <= time <= end:
            raise ValueError("Replay transitions must be ordered and inside the recorded interval.")
        last_event = time
        if reason == "finished" or time == end:
            continue
        accrue(time)
        index = bisect_right(starts, time) - 1
        phase = phases[index]
        occupied = phase["phase"] in OCCUPIED
        if state == "away" and occupied:
            result["false_sleep_candidates"] += 1
        if prior == "away" and state == "present" and not occupied:
            result["false_wake_candidates"] += 1
        expected = "present" if occupied else "away"
        if state == expected and phase["confirmation_ms"] is None:
            phase["confirmation_ms"] = time - phase["start_ms"]
        if state == "unknown":
            result["unknown_transitions"].append({"ms": time, "reason": reason})
        prior = state

    accrue(end)
    totals = dict.fromkeys(("expected_ms", "unexpected_ms", "pending_ms", "unavailable_ms"), 0)
    for phase in phases:
        state_ms = phase["state_ms"]
        occupied = phase["phase"] in OCCUPIED
        phase["expected_ms"] = state_ms["present" if occupied else "away"]
        phase["unexpected_ms"] = state_ms["away" if occupied else "present"]
        phase["pending_ms"] = state_ms["pending"]
        phase["unavailable_ms"] = state_ms["unknown"]
        phase["resolved"] = phase["expected_ms"] > 0
        for key in totals:
            totals[key] += phase[key]
    result["duration_ms"] = {"total_ms": end, **totals}
    return result


def replay(executable, profile, trace, label_file):
    frozen = {
        "profile": read_bounded(profile, 8192),
        "trace": read_bounded(trace, MAX_TRACE_BYTES),
        "labels": read_bounded(label_file, 65536) if label_file else None,
    }
    embedded = frozen["labels"] is None
    if embedded:
        frozen["labels"] = b"\n".join(line for line in frozen["trace"].splitlines() if line.startswith(b"# label "))
    labels = load_labels(frozen["labels"], embedded=embedded)
    records = [line for line in frozen["trace"].splitlines() if line and not line.startswith(b"#")]
    if not records:
        raise ValueError("Holdout has no replay records.")
    end = int(records[-1].split(b" ", 1)[0])
    recorded = embedded or frozen["trace"].startswith(b"# PresSense continuous holdout 1")
    if recorded and (records[-1] != f"{end} tick".encode("ascii") or
                     frozen["trace"].splitlines()[-1] != f"# end {end}".encode("ascii")):
        raise ValueError("Incomplete recorder output. End the recording with stop.")
    with tempfile.TemporaryDirectory(prefix="pressense-holdout-") as directory:
        root = Path(directory)
        (root / "frozen.conf").write_bytes(frozen["profile"])
        (root / "holdout.replay").write_bytes(frozen["trace"])
        process = subprocess.run(
            [str(executable.resolve()), "replay", str(root / "holdout.replay"), str(root / "frozen.conf")],
            check=True, capture_output=True, text=True, timeout=30,
        )
    transitions = []
    for line in process.stdout.splitlines():
        match = TRANSITION.fullmatch(line)
        if match:
            time, state, reason = match.groups()
            transitions.append((int(time), state, reason))
    result = score(labels, transitions, end)
    result["input_provenance"] = ("synthetic_fixture" if frozen["trace"].startswith(b"# PresSense continuous holdout 1\n# SYNTHETIC QA fixture") else "unverified")
    result["sha256"] = {name: hashlib.sha256(content).hexdigest()
                        for name, content in frozen.items()}
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("executable", "profile", "trace"):
        parser.add_argument(arg, type=Path)
    parser.add_argument("labels", type=Path, nargs="?", help="optional sidecar, otherwise use recorder labels")
    args = parser.parse_args()
    try:
        result = replay(args.executable, args.profile, args.trace, args.labels)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(2, f"Holdout could not be scored: {error}\n")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
