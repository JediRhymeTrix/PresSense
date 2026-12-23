# Offline-first performance and live refresh validation

Use the same machine, session, build configuration, power state, display route, window dimensions and workload for installed `a46a5891` and the candidate. `a99a844` is historical. `c8ff4ad` and `cfb3be98` are QA revisions. The attended same-version recovery passed readback and produced a heartbeat and two fresh radar reports. The cause of the earlier intermittent failure remains open. Profile the uninstrumented binaries. Execute one build at a time. Keep raw output local.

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

Dell describes the Game Enhance Mode Frame Rate overlay in FPS. Treat agreement with it as supporting context only. NVIDIA adaptive-sync data describes application flips, timestamps, tokens and repetition counts and can be unavailable. Virtual refresh describes a virtual rate. None of these alone establishes panel scanout. [Dell guide, p. 46](https://dl.dell.com/content/manual37488095-alienware-39-5k-oled-gaming-monitor-aw3926qw-user-s-guide.pdf?language=en-us#page=46) · [NVIDIA NVAPI](https://github.com/NVIDIA/nvapi/blob/main/nvapi.h#L8426-L8467).

1. Record the exact display, firmware, RTX/eGPU DisplayPort route, driver, mode, and VRR range. Require an independently validated reference for physical panel cadence, including repeated frames. Establish its uncertainty, timestamp alignment and acceptance tolerance before comparing a candidate. Without that reference mark the test blocked.
2. Run a fixed-refresh negative control. Hold panel cadence constant, cap application FPS substantially below it and change that cap twice. Reject a signal that follows the cap while panel cadence stays fixed.
3. With VRR active, compare multiple stable in-range plateaus and transitions. Then cross the lower limit and return, checking frame repetition and low-frame-rate compensation against the independent reference. Log application FPS, virtual/configured rates, candidate values and reference cadence separately.
4. Check missing samples, stale data, route changes and hotplug. Leave live Hz unavailable and retain the branded icon until the specific path passes all controls. Any future sampler runs only while explicitly enabled and stops on stale data or route loss.
