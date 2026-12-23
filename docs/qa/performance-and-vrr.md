# Offline-first performance and live refresh validation

Use the same machine, session, build configuration, power state, display route, window dimensions and workload for installed `a99a844` and the candidate. Profile the uninstrumented binaries. Execute one build at a time. Keep raw output local.

```sh
python tools/bench/perf_tree.py --label paused-tray --pid 1234 --seconds 300 --interval 1 > paused-tray.json
```

The collector reads explicit root PIDs and their descendants. It starts no PresSense process and makes no device or settings changes. Select each PresSense root manually. Run a short collector-overhead-only observation and reuse the interval and warm-up for baseline and candidate. Repeat steady cases, then use a longer soak. Capture timestamps, sample cost, missed process reads, and tree changes. Measure camera transients in a separate opt-in shorter interval and record whether sampling cost moves the results. Brief helpers can entirely escape a snapshot. Treat sampled CPU sums and peaks as lower bounds and use a separately authorized ETW process-lifetime trace to quantify short-lived processes. Sampling cannot measure UI latency or wakeups by itself.

| Scenario | Evidence needed |
| --- | --- |
| Paused hidden tray and foreground idle | Scratch no-device app first. Measure desktop, then compare hide/reopen with subscribers turned off and on. |
| Foreground active, Guided Setup and telemetry | Use labeled synthetic replay for the offline comparison. Record launch-to-ready and event-to-paint separately from human response and radar freshness. |
| Running radar and live tuning | Attended direct USB. Use fixed sensor and monitor settings, matched timing and no camera. |
| Custom, display sleep/wake and screensaver | Dry-run policy regression first. Attended display tests separately. System Screensaver automation is unavailable. |
| Cold and repeated camera | Opt-in attended camera. Record first usable frame, decision, child exit and time to recover to pre-camera private working set and commit. Include permission failures and a no-test idle control. |

Report per-process and summed machine-normalized CPU across all logical CPUs. Compare stable intervals, transients and recovery separately. Report private working set and private commit independently. The sum of conventional working sets can double-count shared resident pages. Snapshot maxima omit peaks between samples. Report missing data and process restarts. For UI latency, separate app-side action timing from native compositor presentation. The [Windows bench guide](../../tools/bench/README.md) covers optional ETW/WPA and sampling effects.

Vedant's goals are near-zero paused CPU and preferably single-digit MB or 10–20 MB, roughly 10 MB monitoring, around 20 MB active with 0.1–0.5% CPU, and a brief 1–2%/50–80 MB camera window followed by recovery. These are targets. Native GUI runtime, graphics driver memory and on-demand camera runtimes have different lifetimes. Decide what to optimize after comparing allocations, event wakeups, rendering and helper cleanup on matched runs. PresSense does not trim the working set as a measurement technique.

## Live VRR feasibility

Configured output timing comes from Windows display configuration. DXGI frame statistics describe OS presentation and refresh counters with swap-chain or fullscreen constraints. Neither is verified panel-side live refresh for the AW3926QW. The tray continues to show the branded fallback. [Windows display path configuration](https://learn.microsoft.com/windows/win32/api/wingdi/ns-wingdi-displayconfig_path_info) · [DXGI frame statistics](https://learn.microsoft.com/en-us/windows/win32/api/dxgi/ns-dxgi-dxgi_frame_statistics) · [DXGI output limitations](https://learn.microsoft.com/en-us/windows/win32/api/dxgi/nf-dxgi-idxgioutput-getframestatistics).

If a read-only source becomes available, compare it with the monitor's own visible reading on the same RTX/eGPU DisplayPort route. Check multiple controlled VRR rates, fixed refresh, transitions, and low-frame-rate compensation. Record connector, input, units, range, timestamp alignment and disagreement. Manual observation of the monitor is sufficient for the comparison. Keep UI and tray unavailable until that route's readout is verified. A supported sampler should run only while explicitly enabled and stop on a stale or changed route.
