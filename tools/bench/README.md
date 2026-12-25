# Windows / eGPU bench — PresSense

Baseline reviewed: `cfdf9b8175aaab317430f83aa3c8905801018aaf` (2026-12-02). This package is a local overlay, not a committed repo change. No physical test has been run. The Python scripts need Windows x64 and Python 3.11+ (standard library only), a local unlocked interactive session and the native build. The offline unit tests also run on Linux. The optional diagnostic build uses the actual Windows backend but is **not** a production or performance build. Never run two agents on the same COM port. No DDC writes, HID synthesis, OS power-plan edits, USB driver changes, firmware flashes, authentication bypass or automatic KVM switching. Close serial monitors and the desktop UI first, keep ordinary keyboard/mouse accessible, leave OLED care enabled, and do not use an essential remote session. If screen stays dark, move mouse/use keyboard; Ctrl+Alt+F9 pauses the native agent; Ctrl+C in the bench console closes the agent's stdin (EOF invokes its existing clean shutdown). If it does not exit, manually recover before closing the process. No forced termination is attempted by the harness. OS idle or normal monitor OSD remain the fallback. Do not declare wake verified merely by setting a config flag.

## 0. Setup (PowerShell, repo root)

Extract the package, copy its `tools/bench` directory into the repo. Do not overwrite existing files if the repo already contains that directory. The commands below assume an x64 Visual Studio multi-config generator, `py -3` resolves Python >=3.11, and the checked-out repo is accessible through your GitHub credentials. Check that the current version is the intended sleep-first build; the preview alpha.1 predates it. Use a new worktree for the diagnostic hooks. Run each command in an unlocked **local** Windows session. Run the regression gate before hardware tests; abort on a nonzero status.

```powershell
git rev-parse HEAD
cmake -S . -B build -A x64 -DBUILD_TESTING=ON
cmake --build build --config Release
Push-Location desktop
cargo build --locked --release
Pop-Location
$B = '.\tools\bench\bench.py'
$Exe = (Resolve-Path '.\build\Release\pressense.exe').Path
$Gui = (Resolve-Path '.\desktop\target\release\pressense-desktop.exe').Path
$Out = Join-Path (Get-Location) ('bench-results\' + (Get-Date -Format yyyyMMdd-HHmmss))
New-Item -ItemType Directory -Path $Out | Out-Null
py -3 -m unittest discover -s tools/bench -v
py -3 $B regression --build build --exe $Exe --desktop $Gui --out "$Out\00-regression"
if ($LASTEXITCODE -ne 0) { throw 'Regression failed' }
py -3 $B inventory --exe $Exe --out "$Out\01-inventory"
Get-Content "$Out\01-inventory\monitors.stdout.txt"
Get-Content "$Out\01-inventory\inventory.stdout.txt"
$Port = 'COM7' # replace with actual, exact COM port
$Config = (Resolve-Path '.\config.example.conf').Path # substitute your calibrated local profile
$Display = Read-Host 'Paste exact monitor path (last field from pressense monitors)'
```

Use a freshly calibrated profile rather than assuming example gate thresholds are right for your desk. Every generated bench profile overrides only safety/action settings and optional absence time; it preserves the source threshold tuning. `validate` rejects malformed profiles. Files are copied locally, never alter your live profile. Each run needs a fresh output directory. `manifest.json` records the executable hash, actual profile and source checkout commit (if available); the checkout commit alone does not prove binary provenance. Group manifests are hashed, not copied, and may reference other profiles: archive their dependency files locally as well.

Record monitor firmware from OSD, cable/port, eGPU enclosure and Thunderbolt route, AC/battery status, refresh/HDR/VRR, topology, Windows native presence sensing, bridge firmware and radar supply. Do not include serial/service tags. `monitors` may expose hardware instance identifiers and `powercfg`/ETL may contain private paths, so redact before sharing. `inventory` saves command status and raw output; check for access errors (some powercfg queries require elevation). CIM GPU data can be incomplete; record actual Advanced Display and GPU routing manually. Keep system awake using your existing approved OS configuration throughout display tests; do not change settings mid-pair. Disable competing Windows presence automation manually only if you choose, then document and restore the setting.

## 1. Steady-state resource baseline (unmodified executable)

Use the same power plan, AC state, GPU link, refresh, HDR, background workload and interval for each. Close unrelated monitoring tools. Prefer three repeats per state, 60 s warm-up + 300 s sample, then 30–60 minute soak at 2–5 s interval. Do not combine diagnostics or powercfg snapshots with resource runs. First baseline: no agent, bridge disconnected. The baseline measures collector only, not whole-system CPU; use WPR for system impact. Then use agent with bridge disconnected and finally direct USB connected, steady seated present. During dark run use verified sleep route and stay absent until capture completes. Do not touch keyboard or mouse during measured dark interval. If warm-up is shorter than absence+fade or you do not observe panel darkness during entire measured window, mark run mixed rather than dark. Observe physically, record evidence. Do not compare mixed states as steady state.

```powershell
py -3 $B run --mode baseline --label no-agent-disconnected --out "$Out\02-baseline"
py -3 $B run --mode idle --exe $Exe --port $Port --config $Config --label agent-disconnected --out "$Out\03-disconnected"
# Connect bridge directly to Windows; verify steady reports in separate diagnostic run below.
py -3 $B run --mode idle --exe $Exe --port $Port --config $Config --label idle-present --out "$Out\04-idle-present"
py -3 $B run --mode idle --exe $Exe --port $Port --config $Config --label idle-present-soak --seconds 1800 --interval 5 --out "$Out\05-soak"
py -3 $B run --mode idle --exe $Exe --port $Port --config $Config --telemetry --label subscribed-present --out "$Out\06-subscribed"
```

`run` starts the real companion via `live ... --telemetry` with stdin kept open, unsubscribed unless `--telemetry` is supplied. It samples the agent and collector separately. This models the desktop helper, not the exact standalone console agent. For UI cost, exit harness-launched agents, run the desktop using the actual same local profile or a separate portable profile configured through the UI, obtain PIDs with `Get-Process pressense,pressense-desktop`, and attach a baseline-mode sampler (does not start a helper; ensure only one of each process). Do this separately for telemetry visible, Settings visible, minimized/tray, demo, and no app. Example (change IDs to actual):

```powershell
Get-Process pressense,pressense-desktop | Select Id,ProcessName
py -3 $B run --mode baseline --label desktop-tray --watch agent=1234 --watch desktop=5678 --out "$Out\07-ui-tray"
```

Report per-process normalized CPU (all logical CPUs) and one-core equivalent, time-weighted CPU, interval distribution, private commit, total and private working set (EX2 on supported Windows; missing is null), I/O operations/bytes per second, growth and lifetime peaks. Do not subtract collector cost or sum working sets as unique physical memory. Private working set is not the same as private commit. Lifetime peaks include warm-up. Sampling quantiles are nearest-rank P95, not guarantees; CPU sampling can quantize at short intervals. Incomplete runs and large gaps must not be used for performance claims. File logging and sampling impose observer overhead; same interval for comparisons.

## 2. Read-only monitor probe

Do this separately, display awake, no running agent. Repeat per link (eGPU DP/HDMI as applicable, internal GPU if applicable), SDR/HDR. Compare returned bounds/current to OSD; capability does not grant permission to write. No attempt to use DDC power VCP or brightness setting. If driver rejects read, mark unavailable, not zero. Command has a timeout; a blocked driver may take longer to recover.

```powershell
py -3 $B probe --exe $Exe --display $Display --out "$Out\08-probe-sdr"
# Enable HDR manually if desired, record settings, then re-run monitors and copy current path.
py -3 $B inventory --exe $Exe --out "$Out\09-inventory-hdr"
py -3 $B probe --exe $Exe --display $Display --out "$Out\10-probe-hdr"
```

## 3. Direct USB recovery and OS idle sleep prerequisite

Run telemetry diagnostic in OS idle, no display selection. Use external camera aimed at display and a physical motion marker; recording through sleep cannot be done by screenshots. First capture cold attach (start while disconnected then plug), then 10 repeated unplug/replug events; wait for confirmed presence between attempts. Disconnect while present, pending, away, paused (F9) and with sensor silence if safely possible (remove radar signal with power OFF; do not hot-wire UART). Observe old generation never causes new sleep. Replug same port first; if Windows assigns different COM, record as failure of automatic reacquisition for configured port and restart selecting actual new port. No serial reader competing with agent. Use diagnostic script in section 7 for uncapped valid-frame timing. PS2 is an 8 Hz coalesced mailbox; it does not guarantee first valid frame or all attach/lost transitions, and `display_ok` is a policy/aggregate status, not panel acknowledgement. Stale timeout is policy, not a promised physical deadline. Log no raw radar energies.

```powershell
py -3 $B run --mode idle --exe $Exe --port $Port --config $Config --telemetry --label direct-recovery --warmup 0 --seconds 600 --out "$Out\11-usb"
```

With direct USB, one display and no keep-awake request, let **existing OS display idle timer** turn display off while host remains awake. If system suspend happens first or OS display timer is disabled, this test is blocked until you manually arrange a suitable OS idle setting (record original and restore). No fake input or undocumented monitor writes. Use camera and a separate timed run long enough for timer, checking afterwards that valid PS2 frames occurred while physically dark, including sustained dark interval; check no process gap/lost. Return using normal input to validate manual recovery. If you need stronger evidence use an externally synchronized camera and the uncapped diagnostic trace. If you cannot verify valid frames during darkness, keep OS idle. Evidence must be from same cable, port, firmware, display mode, USB route and Windows build. Do not reuse after topology/config changes; the JSON is operator attestation, not machine proof.

```powershell
py -3 $B run --mode idle --exe $Exe --port $Port --config $Config --telemetry --label os-idle-dark-route --warmup 0 --seconds 900 --out "$Out\12-route-check"
Copy-Item tools/bench/route-evidence.example.json "$Out\direct-route.json"
notepad "$Out\direct-route.json"
```

Only set the booleans true after verifying them. Set actual COM port, firmware, link, build, timestamp and evidence reference (e.g. relative run path and video clip). Separate KVM route requires its own completed evidence file with `direct_sleep_validated` and `kvm_sleep_usb_verified` true.

## 4. Explicit native power requests (separate acceptance run)

`powercfg /requests` (read-only) should show PresSense detected presence under selected DISPLAY/SYSTEM categories when present, and clear on confirmed absence, stale, pause, lock/session change, and exit. Save pre/during/post snapshots; system requests may coexist with unrelated driver/app requests. Verify no lingering PresSense entry, not that the entire category is empty. No `/requestsoverride` writes. In an elevated observation console (agent stays in ordinary local console), set timed snapshots before walking away to avoid keyboard input during state transition. Each snapshot directory must be unique. Use both/display/system separately and preserve actual OS output. If snapshots lack privileges, mark blocked. Use camera or telemetry state evidence to associate them with state; no pass from text matching alone.

```powershell
py -3 $B snapshot --label before --out "$Out\13-before"
py -3 $B run --mode requests --request both --exe $Exe --port $Port --config $Config --telemetry --absence-ms 10000 --warmup 0 --seconds 180 --out "$Out\14-requests"
# In other console while seated, then while away, then after shutdown (each command):
py -3 $B snapshot --label present --out "$Out\15-present"
py -3 $B snapshot --label away --delay 20 --out "$Out\16-away"
py -3 $B snapshot --label after --out "$Out\17-after"
```

Repeat for stale/unplug, pause, lock and return, with snapshot immediately after state settles. Test lock explicitly only once direct sleep succeeds, and use OS authentication. The delay/absence settings here are controlled acceptance values, not a recommendation for production.

## 5. Active sleep/wake (first direct USB, single display, animation off)

Check exact display path again after every hotplug. Start with all other active displays disabled/disconnected **manually**, including laptop panel, if you want single-output sleep. Native sleep is session-wide: a single selected monitor in a multi-output session should fall back, not put that monitor to sleep. Start seated, wait for `present`, then leave through configured dwell. Return without touching keyboard/mouse. Capture visible wake and sensor/host evidence separately. Failure recovery: normal input, F9 pause, Ctrl+C; keep host awake. Record any wake due to OS policy/other inputs as confounded. No auto-lock until sleep/wake succeeds. For active dark resource run, leave during warm-up; maintain absence; verify complete sampled interval was dark, not just black pixels. Do not run tests unattended.

```powershell
py -3 $B run --mode sleep --confirm-active --route-evidence "$Out\direct-route.json" --exe $Exe --port $Port --config $Config --display $Display --telemetry --absence-ms 10000 --warmup 0 --seconds 180 --out "$Out\18-first-sleep"
# Once first sleep/wake works; no subscribed telemetry for resource run:
py -3 $B run --mode sleep --confirm-active --route-evidence "$Out\direct-route.json" --exe $Exe --port $Port --config $Config --display $Display --absence-ms 10000 --warmup 90 --seconds 300 --label dark-monitoring --out "$Out\19-dark-resource"
# Repeat same setup with diagnostic telemetry to validate darkness + link, but keep results separate.
py -3 $B run --mode sleep --confirm-active --route-evidence "$Out\direct-route.json" --exe $Exe --port $Port --config $Config --display $Display --telemetry --absence-ms 10000 --warmup 0 --seconds 900 --out "$Out\20-wake-trials"
```

Repeat at least 20 motion returns and 20 seated/still returns per route and mode; 30+ preferred for useful P95. A camera at 120/240 fps or photodiode plus observable, reproducible stimulus (motion marker or known injected sensor event from independent fixture) gives timing. Define event A (visible entrance to calibrated radar zone) and event B (first visible lit test pattern or sign-in screen). For video use `(B_frame - A_frame) * 1000 / actual_fps`, record FPS, frame IDs, clip, and uncertainty (conservatively up to 2 frame intervals plus stimulus alignment); physical motion entry is not raw radar detection. Do not inject data into a live COM stream. To measure sensor-edge to visible wake exactly, use synchronized external UART logic capture (passive, correct 3.3 V signal and shared reference) and photodiode or synchronized camera, decode first qualifying sensor report using the same thresholds, document clock synchronization and uncertainty. Report stimulus-to-visible, sensor-to-visible and host-frame-to-API separately. Failure/timeout remains a failure in trials.csv; do not omit failures or substitute timeout as latency. Report successful latency distribution alongside failure counts and all test timeouts. For OLED, use low/normal brightness test pattern, avoid prolonged static bright content.

## 6. Matrix: topology, KVM, safety, optional lock and animation

| Case | Setup / pass criterion |
|---|---|
| Direct USB KVM switch | Bridge stays on Windows host while switching monitor input to Mac and back; no old overlay on return, Windows sensor link stays valid unless another topology event resets state; note whether Windows sees disconnect. |
| Linked KVM handoff (OS idle only initially) | Move bridge to monitor downstream port; map upstreams to video inputs in OSD. Independent Windows/Mac agents configured OS idle, no shared profile. Verify old host loses exclusive COM ownership, resets, and new host acquires fresh report; reverse direction. Record separate Mac timestamps/evidence; Windows harness cannot see Mac internals. |
| Linked KVM sleep | Repeat OS idle dark-route prerequisite on monitor USB and both hosts, verify fresh data while dark, direct sleep pass, then active route evidence. If USB power/ownership lost on standby, no supported sensor wake path: keep OS idle. |
| KVM mid-transition / paused / host asleep | Test during optional animation, pending absence, paused state, and separately host suspend; verify old host clears and new requires fresh evidence; record manual recovery. Full host wake is not supported, so manual resume is expected. |
| Multi-display partial | Select only AW3926QW while laptop panel or second screen is active. Keep both visible after confirmed absence until normal OS timeout; must not issue native sleep or shade. Recheck route evidence for topology. |
| Complete group / mixed SDR-HDR | Use repo's `docs/display-groups.md` grammar, validate `display-plan`. Every active unique output selected; test HDR/SDR, clone, mixed DPI, virtual/remote (no active test over remote), reorder, monitor hotplug and dock. HDR shade rejected while SDR may animate if all outputs selected. Monitor audio/refresh/layout and desktop remain usable. |
| eGPU detach/reattach | First graceful disconnect with supported vendor/Windows eject, no open GPU workload; never force-unplug a busy eGPU. If not supported mark blocked. Compare inventory before/after, same port/path may change; reconfirm route before enabling sleep. Test changed HDR while shaded and resume, verify stale effects gone. |
| Unplug, pause, stale | Trigger after sleep and during transition; must release PresSense-owned sleep or shade. Manual input remains possible; no new actuation without fresh presence then departure. |
| Lock grace | Cancel by return before lock deadline, then uninterrupted away triggers one lock. Return wakes display, workstation remains locked until normal OS authentication. |
| OLED care | Observe natural monitor maintenance, timing and subsequent wake; do not force or interrupt maintenance. |
| USB power | Inline meter on ESP32 USB data-preserving path, separate radar supply meter. Record voltage/current, meter resolution, sample period and mean/peak for disconnected, monitoring, dark, KVM handoff. No estimates. |

After repeating route check for the exact topology, examples:

```powershell
# KVM passive handoff:
py -3 $B run --mode idle --route kvm --exe $Exe --port $Port --config $Config --telemetry --warmup 0 --seconds 600 --out "$Out\21-kvm-idle"
# Only after direct success AND separate KVM route evidence (prepare as in section 3):
py -3 $B run --mode sleep --route kvm --confirm-active --route-evidence "$Out\kvm-route.json" --exe $Exe --port $Port --config $Config --display $Display --telemetry --absence-ms 10000 --warmup 0 --seconds 180 --out "$Out\22-kvm-sleep"
# On direct route with 2+ displays: verify partial-selection fallback, with OS timeout longer than test interval.
py -3 $B run --mode partial --confirm-active --route-evidence "$Out\direct-multi-route.json" --exe $Exe --port $Port --config $Config --display $Display --telemetry --absence-ms 10000 --warmup 0 --seconds 90 --out "$Out\23-partial"
# Restore single display, recheck route, then opt-in animation and lock:
py -3 $B run --mode animation --animation linear --confirm-active --route-evidence "$Out\direct-route.json" --exe $Exe --port $Port --config $Config --display $Display --telemetry --absence-ms 10000 --warmup 0 --seconds 180 --out "$Out\24-animation"
py -3 $B run --mode lock --lock-ms 30000 --confirm-active --route-evidence "$Out\direct-route.json" --exe $Exe --port $Port --config $Config --display $Display --telemetry --absence-ms 10000 --warmup 0 --seconds 180 --out "$Out\25-lock"
```

`partial` does not override the application's native eligibility guard: if you accidentally select ALL active displays, it can sleep. Verify count manually beforehand. `--groups FILE` can replace `--display` in active modes; read and verify every referenced override (may change animation). No automatic validation of physical topology, panel state, or group membership by harness beyond native validation. Active mode is never implied by `--route kvm` alone. `--confirm-active` is a CLI opt-in, not a safety sensor.

## 7. Fine host timing and scheduler analysis

The unmodified CLI doesn't expose per-frame, API-dispatch, DWM or actual USB interrupt timestamps; desktop PS2 rate limits and coalesces. Optional source instrumentation captures QPC spans without altering policy, including USB acquire/release, valid frame, observation, native hold/release attempts, lock/sleep/wake API and overlay call. This is synchronous stderr logging and perturbs timing; it must not be used for resource budgets. Run against reviewed commit only in a disposable worktree. The script fails closed on dirty windows.cpp or missing/duplicated source anchors. No writes to monitors. It logs duration/attempt only, not API result; use powercfg, PS2, physical evidence and debugger/ETW as appropriate. Hook build is not yet compiled on Windows; inspect diff and abort on any build/test failure.

```powershell
$Repo = (Get-Location).Path
$Diag = Join-Path (Split-Path $Repo) 'PresSense-bench-diag'
git worktree add --detach $Diag cfdf9b8175aaab317430f83aa3c8905801018aaf
py -3 tools/bench/instrument.py --repo $Diag
git -C $Diag diff -- src/windows.cpp
cmake -S $Diag -B "$Diag\build" -A x64 -DBUILD_TESTING=ON
cmake --build "$Diag\build" --config Release
ctest --test-dir "$Diag\build" -C Release --output-on-failure
if ($LASTEXITCODE -ne 0) { throw 'Diagnostic regression failed' }
$Dexe = "$Diag\build\Release\pressense.exe"
py -3 $B run --mode idle --exe $Dexe --port $Port --config $Config --telemetry --warmup 0 --seconds 300 --out "$Out\26-native-usb"
py -3 tools/bench/analyze_native.py "$Out\26-native-usb\native.jsonl" "$Out\26-native-usb\native-summary.json"
py -3 $B run --mode sleep --confirm-active --route-evidence "$Out\direct-route.json" --exe $Dexe --port $Port --config $Config --display $Display --telemetry --absence-ms 10000 --warmup 0 --seconds 300 --out "$Out\27-native-wake"
py -3 tools/bench/analyze_native.py "$Out\27-native-wake\native.jsonl" "$Out\27-native-wake\native-summary.json"
```

`attach_to_first_valid_host_frame_ms` starts at host connection generation setup, not physical insertion; `valid_frame_to_nested_wake_dispatch_ms` measures only synchronous nested wake callbacks in a decoded frame (not initial physical motion, debounce or tick wake). `read_dispatch` is scope cost after wait returned, not scheduler wake latency. For actual thread scheduling, use Windows Performance Recorder/Analyzer (Windows ADK optional), separate short runs with unmodified release agent and with no agent. Run from elevated console only; do not stop someone else's active trace. Check `wpr -profiles` and `wpr -status`; if CPU profile exists and no active trace, start CPU, run comparable 60–120 s phase, then stop. Avoid overlapping WPR runs, verify no event loss, record sampling vs precise CPU. Use WPA CPU Usage (Precise) filtered by exact PID and thread: Count (Waits), readying stacks, ready-to-running delays, context switch counts per duration, CPU Usage (Sampled) for hot stacks; distinguish ready events/thread scheduling from hardware package wakeups. For hardware idle-state transitions use supported Power/CPU idle profile and WPA graph if available; if missing, report unsupported, not I/O proxy. GPU Activity/graphics profiles if available to inspect DWM present/compose timing separately; API span cannot prove pixels. ETL can contain private process paths. Do not run undocumented ETW providers or make registry changes.

```powershell
wpr -profiles
wpr -status
wpr -start CPU -filemode
# Run a short matching baseline or idle/dark capture in another ordinary console.
wpr -stop "$Out\28-cpu.etl"
```

## 8. Results, evidence and acceptance

Use `observations.example.json` as run-set metadata and `trials.csv` as append-only manual ledger. Each `cases` entry should include `id`, `status` (`pass`, `fail`, `blocked`, `not_run`), `expected`, `observed`, `evidence` (relative paths, timestamps or clip/frame references), `configuration`, `notes`. Power measurement entries: `scenario`, `rail`, `voltage_v`, `mean_current_ma`, `peak_current_ma`, `sample_count`, `duration_s`, `meter`, `resolution`, `evidence`. Leave unknown values null. Manual trial methods should distinguish `camera_stimulus_to_visible`, `uart_to_photodiode`, `host_qpc`, `os_observed`, etc.; do not mix methods. Add actual rows, not synthetic values. Failed wake remains `fail` with evidence and blank latency. Record timeout and manual recovery in notes. The CSV summarizer groups by scenario/route/method, gives status counts and median/P95/max/n plus mean for measured successful latency; empty groups are absent, not successes.

```powershell
Copy-Item tools/bench/observations.example.json "$Out\observations.json"
Copy-Item tools/bench/trials.csv "$Out\trials.csv"
# Fill observations and trials with real evidence only.
py -3 $B summarize-trials --csv "$Out\trials.csv" --out "$Out\trial-summary.json"
```

| File | Meaning |
|---|---|
| manifest.json | identity, exact mode, hashes, clocks, PIDs, completeness and errors |
| profile.conf | actual generated config, not original profile |
| samples.jsonl | absolute counters at QPC timestamps, per process |
| summary.json | stats, normalized CPU, private working set availability, PS2 observed recovery |
| telemetry.jsonl | bounded received PS2 event/state metadata, no energies |
| native.jsonl | stderr diagnostics; with instrumented binary, timing spans |
| native-summary.json | QPC scope statistics, not panel acknowledgement |
| regression.json | existing command return codes; CTest output is authoritative |
| *.stdout.txt / *.stderr.txt / *.json | raw command outputs, timestamps and exit codes |
| observations.json / trials.csv / trial-summary.json | operator acceptance and physical latency evidence |
| *.etl, external video, meter data | separate original evidence; redact identifying material before sharing |

**Pass gates (proposed, not measured):** all applicable software regressions pass; no unintended sleep while present/partial/unknown; no lingering hold after pause, stale, exit; no lost USB during verified display-only sleep; all successful test cases manually corroborated; no stuck shade or lock bypass. For stale release, compare observed timing to configured `stale_ms` plus measured host scheduling tolerance, not an invented constant; for replug measure both physical insertion-to-first-frame and attached-to-first-frame; for latency publish distribution and failure rate. Do not set absolute CPU/memory or wake budgets until direct measurements exist. Keep all hardware features experimental until repeated direct-USB passes; certify KVM separately. A passed synthetic replay is not a passed hardware case. Missing evidence = blocked or not_run, never pass.

References: [PresSense validation](https://github.com/JediRhymeTrix/PresSense/blob/cfdf9b8175aaab317430f83aa3c8905801018aaf/docs/validation.md), [Windows backend](https://github.com/JediRhymeTrix/PresSense/blob/cfdf9b8175aaab317430f83aa3c8905801018aaf/src/windows.cpp), [Desktop protocol](https://github.com/JediRhymeTrix/PresSense/blob/cfdf9b8175aaab317430f83aa3c8905801018aaf/docs/protocol.md), [Microsoft powercfg](https://learn.microsoft.com/windows-hardware/design/device-experiences/powercfg-command-line-options), [memory EX2](https://learn.microsoft.com/windows/win32/api/psapi/ns-psapi-process_memory_counters_ex2), [WPR](https://learn.microsoft.com/windows-hardware/test/wpt/wpr-command-line-options).

For a matched baseline/candidate resource comparison across the desktop and its child processes, use the [performance and live refresh runbook](../../docs/qa/performance-and-vrr.md).
