#!/usr/bin/env python3
"""Read-only performance samples for explicitly selected Windows process trees."""

import argparse
import ctypes as C
import json
import os
import time

from bench import Sampler, win

MEMORY = ("private_working_set_bytes", "private_bytes", "working_set_bytes")


def descendants(parents, roots):
    selected = set(roots) & parents.keys()
    pending = set(parents) - selected
    while True:
        more = {pid for pid in pending if parents[pid] in selected}
        if not more:
            return selected
        selected.update(more)
        pending.difference_update(more)


def identity(row):
    return row["pid"], row["creation_filetime"]


def summarize(frames, cores):
    if cores < 1:
        raise ValueError("At least one logical CPU is required.")
    previous = {}
    prior_time = None
    result = []
    for frame in frames:
        now = frame["at_ns"]
        samples = frame["samples"]
        current = {identity(row): row for row in samples}
        if len(current) != len(samples) or (prior_time is not None and now <= prior_time):
            raise ValueError("Samples must contain unique processes and increasing times.")
        common = set(current) & previous.keys()
        gap = None if prior_time is None else now - prior_time
        cpu = {}
        for key in common:
            elapsed = current[key]["qpc_ns"] - previous[key]["qpc_ns"]
            used = current[key]["cpu_100ns"] - previous[key]["cpu_100ns"]
            if elapsed <= 0 or used < 0:
                raise ValueError("Process sample time or CPU counter regressed.")
            cpu[key] = 10_000 * used / elapsed / cores
        result.append({
            "at_ns": now,
            "sampling_ns": frame["sampling_ns"],
            "interval_ns": gap,
            "cpu_machine_pct_sampled_lower_bound": sum(cpu.values()) if common else None,
            "tree_changed": prior_time is not None and current.keys() != previous.keys(),
            "missing_pids": frame["missing_pids"],
            "sampled_memory_sum": {
                metric: (sum(row[metric] for row in samples)
                         if samples and not frame["missing_pids"] and
                         all(row.get(metric) is not None for row in samples) else None)
                for metric in MEMORY
            },
            "processes": [
                {**row, "cpu_machine_pct": cpu.get(identity(row))}
                for row in samples
            ],
        })
        prior_time, previous = now, current
    return result


def overview(samples):
    cpu = [row for row in samples if row["interval_ns"] is not None
           and row["cpu_machine_pct_sampled_lower_bound"] is not None]
    interval = sum(row["interval_ns"] for row in cpu)
    peaks = {}
    for metric in MEMORY:
        values = [row["sampled_memory_sum"][metric] for row in samples
                  if row["sampled_memory_sum"][metric] is not None]
        peaks[metric] = max(values, default=None)
    return {
        "samples": len(samples),
        "intervals_with_cpu": len(cpu),
        "tree_change_intervals": sum(row["tree_changed"] for row in samples),
        "samples_with_read_errors": sum(bool(row["missing_pids"]) for row in samples),
        "cpu_machine_pct_time_weighted_sampled_lower_bound": (
            sum(row["cpu_machine_pct_sampled_lower_bound"] * row["interval_ns"] for row in cpu)
            / interval if interval else None
        ),
        "sampled_memory_peaks": peaks,
        "sampling_overhead_ns_mean": (
            sum(row["sampling_ns"] for row in samples) / len(samples) if samples else None
        ),
    }


def windows_parents():
    from ctypes import wintypes as W

    class Entry(C.Structure):
        _fields_ = [
            ("size", W.DWORD), ("usage", W.DWORD), ("pid", W.DWORD),
            ("heap", C.c_size_t), ("module", W.DWORD), ("threads", W.DWORD),
            ("parent", W.DWORD), ("priority", W.LONG), ("flags", W.DWORD),
            ("exe", W.WCHAR * 260),
        ]

    kernel = C.WinDLL("kernel32", use_last_error=True)
    kernel.CreateToolhelp32Snapshot.argtypes = [W.DWORD, W.DWORD]
    kernel.CreateToolhelp32Snapshot.restype = W.HANDLE
    kernel.CloseHandle.argtypes = [W.HANDLE]
    kernel.CloseHandle.restype = W.BOOL
    for call in (kernel.Process32FirstW, kernel.Process32NextW):
        call.argtypes = [W.HANDLE, C.POINTER(Entry)]
        call.restype = W.BOOL
    handle = kernel.CreateToolhelp32Snapshot(2, 0)
    if handle == C.c_void_p(-1).value:
        raise C.WinError(C.get_last_error())
    try:
        entry = Entry()
        entry.size = C.sizeof(entry)
        parents = {}
        if not kernel.Process32FirstW(handle, C.byref(entry)):
            raise C.WinError(C.get_last_error())
        while True:
            parents[entry.pid] = entry.parent
            if not kernel.Process32NextW(handle, C.byref(entry)):
                if C.get_last_error() != 18:  # ERROR_NO_MORE_FILES
                    raise C.WinError(C.get_last_error())
                return parents
    finally:
        kernel.CloseHandle(handle)


def collect(roots, seconds, interval):
    win()
    roots = set(roots)
    if not roots or any(pid <= 0 for pid in roots):
        raise ValueError("Specify the PID of each PresSense root process.")
    initial = set(windows_parents())
    if not roots <= initial:
        raise ValueError("One or more requested root processes do not exist.")
    samplers = {}
    root_identity = {}
    started = time.perf_counter_ns()
    next_sample = started
    frames = []
    try:
        while next_sample - started <= seconds * 1e9:
            time.sleep(max(0, (next_sample - time.perf_counter_ns()) / 1e9))
            begin = time.perf_counter_ns()
            parents = windows_parents()
            if not roots <= parents.keys():
                raise ValueError("A root process ended during collection.")
            pids = descendants(parents, roots)
            for pid in samplers.keys() - pids:
                samplers.pop(pid).close()
            samples, missing = [], []
            for pid in sorted(pids):
                try:
                    if pid not in samplers:
                        samplers[pid] = Sampler(pid)
                    row = samplers[pid].read()
                except OSError:
                    if pid in samplers:
                        samplers.pop(pid).close()
                    missing.append(pid)
                    continue
                if pid in roots:
                    expected = root_identity.setdefault(pid, identity(row))
                    if identity(row) != expected:
                        raise ValueError("A root PID changed identity.")
                samples.append(row)
            if roots & set(missing):
                raise ValueError("A root process could not be sampled.")
            end = time.perf_counter_ns()
            frames.append({"at_ns": begin, "samples": samples, "missing_pids": missing,
                           "sampling_ns": end - begin})
            next_sample = max(next_sample + int(interval * 1e9), end)
    finally:
        for sampler in samplers.values():
            sampler.close()
    return frames


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--label", required=True)
    parser.add_argument("--pid", action="append", type=int, required=True)
    parser.add_argument("--seconds", type=float, default=60)
    parser.add_argument("--interval", type=float, default=1)
    args = parser.parse_args()
    if not 1 <= args.seconds <= 3600 or not 0.1 <= args.interval <= 10:
        parser.error("Use 1–3600 seconds and an interval of 0.1–10 seconds.")
    cores = os.cpu_count()
    if not cores:
        parser.error("Logical CPU count unavailable.")
    try:
        frames = collect(args.pid, args.seconds, args.interval)
        result = summarize(frames, cores)
    except (ValueError, OSError) as error:
        parser.exit(2, f"Performance sample failed: {error}\n")
    print(json.dumps({"label": args.label, "logical_cpus": cores,
                      "overview": overview(result), "samples": result}, allow_nan=False))


if __name__ == "__main__":
    main()
