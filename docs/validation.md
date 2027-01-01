# Validation

## Windows Beta.1 monitoring measurements

On January 1, 2027, we measured the signed [Beta.1 managed build](https://github.com/JediRhymeTrix/PresSense/releases/tag/v0.2.0-beta.1) during regular monitoring on one Windows x64 PC with 16 logical processors. Across two one-minute intervals, median CPU use was **0.0347% of total machine capacity**. The corresponding medians of the interval means were **149.51 MiB of working set** and **154.79 MiB of private bytes**.

| Measurement | First run | Second run |
| --- | ---: | ---: |
| Elapsed time | 60.543 s | 60.533 s |
| CPU time | 0.25 s | 0.421875 s |
| CPU share | 0.0258% | 0.0436% |
| Mean working set | 149.331 MiB | 149.685 MiB |
| Mean private bytes | 154.708 MiB | 154.877 MiB |

**What this covers.** The launcher ran with `--background`. We could not verify window visibility or focus throughout the test. Each reading includes the launcher, desktop and native helper. All three returned counters at each of 14 snapshots. The check did not measure radar freshness or count missed radar reports. Lightweight operation requires a [separate test with the renderer closed](#measure-background-radar-use-on-windows).

### How we calculated resource use

We used Windows `Get-Process` at the start of each interval and roughly every 10 seconds through the end. For CPU share, we divided the three processes’ combined increase in CPU seconds by elapsed seconds and by 16, then multiplied by 100.

For each of the seven snapshots per interval, we summed `WorkingSet64` and `PrivateMemorySize64` separately. Working set counts resident pages and can count shared pages more than once. Private bytes measure committed private memory, including pages outside physical RAM. Neither counter measures private working set. We averaged each sum over seven readings, converted bytes to MiB and calculated medians from the two unrounded interval results. We kept earlier short samples separate.

**Build provenance.** The installed CLI reported [source `b443fba`](https://github.com/JediRhymeTrix/PresSense/commit/b443fba339d43c00c2f78d349ed4affab3222121). All 23 checked installation files matched the verified managed package from [release run 53193953295](https://github.com/JediRhymeTrix/PresSense/actions/runs/53193953295). The [published checksums](https://github.com/JediRhymeTrix/PresSense/releases/download/v0.2.0-beta.1/SHA256SUMS) list the Windows x64 managed ZIP under SHA-256 `01e4e2926051d8fd8933432979a06296feb72f0f9ef49e6738a64023c28d29ea`.

## User acceptance

The [S.UAT skill](https://github.com/JediRhymeTrix/the-skill-gap) from The Skill Gap suite pairs a new tester using only the packaged app and user guides with the original finder checking each fix on a separate copy. Record the exact package, guide revision and simulated adapters. Keep independently authorized live checks separate. A simulated display transition cannot establish that a physical panel slept or woke.

## Automated checks

CTest covers the bounded engineering report parser, serial fragmentation and resynchronization, gate masking and hysteresis, absence and return timing, the stale watchdog, fail-bright display transitions, bounded calibration, and invalid configuration. The integration check runs the actual CLI against synthetic desk traces and matches display output and transition reasons exactly. Separate traces cover fixed fades, nearest-gate distance debounce and rearm, and manual override during a CRT-style transition.

Run the normal release build and these commands from the repo root.

~~~sh
ctest --test-dir build -C Release --output-on-failure
./build/pressense replay tests/fixtures/room.replay tests/fixtures/fast.conf --trace-fade
~~~

The tests use virtual timestamps. Their return and fade intervals describe policy, not measured performance. CI is configured to build the Windows x64, macOS, and Linux hosts plus normal and commissioning firmware. Windows COM behavior, interactive session events, the overlay and DDC/CI need a physical bench.

The initial hosted build passed both CTest checks in GCC 14.2 release and AddressSanitizer/UndefinedBehaviorSanitizer builds. LeakSanitizer was disabled because the hosted sandbox uses ptrace. LLVM-MinGW 20250114 linked the x64 Windows executable against system DLLs. ESP-IDF v5.4.4 compiled and linked the normal and Bluetooth commissioning images. These builds were performed without flashing any device.

The follow-up tests exercise preview and preset saving through the CLI, monotone masks and flicker, reduced motion, cross-host acquisition, stale-generation rejection, and interruption before the old host closes. The POSIX emulator uses a real pseudo-terminal and checks exclusive open, data readiness, and hangup.

## Windows and eGPU hardware harness

The [Windows and eGPU bench guide](../tools/bench/README.md) and all harness files are checked into `tools/bench`. Start at section 0 from the repository root using the existing files. The harness uses Python 3.11 or newer and requires no Python packages.

Run the offline tests with `py -3 -m unittest discover -s tools/bench -v` on Windows or `python3 -m unittest discover -s tools/bench -v` on Linux. On the Windows bench, then run the guide's `bench.py regression` command against the built native agent and desktop. Windows CI runs the same offline regression with the desktop included. Use a local, unlocked session and start with read-only inventory and direct USB. Sleep, animation, partial-selection and lock captures require `--confirm-active` and completed route evidence. The Windows monitor probe reads capabilities and brightness bounds.

Save captures in the ignored `bench-results/` directory or outside the repository. Manifests and raw logs can include local paths and device identifiers. Keep actual observations and traces local unless redacted for a deliberate share. The example evidence and trial files are blank templates. The optional QPC timing hooks require the reviewed source revision named in the guide and a separate worktree. Host-clock spans and offline regressions cannot establish physical panel wake or eGPU/KVM behavior.

## AW3926QW bench

Use the same GPU, cable, port, monitor firmware and Windows build you intend to run. Record those details without a service tag. Start in dry run with the window visible and let it log transitions during a short controlled session.

| Exercise | Verify |
| --- | --- |
| UART and native USB | Repeated engineering reports, successful startup from both devices cold, and Bluetooth stays off. Unplug the ESP32 bridge, confirm an immediate clear or the stale-data deadline, then verify re-enumeration and automatic reacquisition on the configured port. Confirm that stale fragments never arm display sleep. |
| Seated and still | Typical postures stay present, outside motion does not arm return, and long pauses do not cause false away |
| Overlay in SDR | Only the selected output fades, pointer and keyboard work, and layout and audio remain in place. Exercise each animation and cancel midway. |
| Return and override | Requested sleep reverses on return, manual pause, unplug, data silence or suspend. An optional shade clears before sleep or on cancellation. A locked session remains locked after display wake. |
| KVM and power | With the bridge on direct Windows USB, switch the monitor to the Mac and back. Verify that the bridge stays attached to Windows even if the display change exits the overlay. Then intentionally move the bridge to the linked KVM route, launch both hosts separately, and verify that USB detaches from the old host and acquires on the new host. Exercise switching during an animation and while the old host is paused or asleep. Check suspend and resume separately. |
| Display and session changes | Test dock/hot-plug, mixed DPI, clone, virtual or remote sessions, HDR on startup and HDR changes while shaded, fullscreen and protected UI |
| Hardware brightness | Use the read-only `probe MONITOR_PATH` command to compare capability, reported bounds and OSD values for each intended SDR/HDR link before the first opt-in write |
| Monitor-managed OLED care | Observe the monitor's scheduled behavior in normal use. Record whether a long standby permits the cycle and how it affects wake. |

Measure present-edge to visible wake with an external high-frame-rate recording or photodiode and a known sensor input event. Record median, 95th percentile, maximum and sample count for motion and seated return. Separately capture host scheduling and rendering latency, first-frame latency after USB reconnect, and the display response to future DDC writes. Measure idle CPU, private working set and I/O wakeups after warm-up in OS idle fallback and during display sleep monitoring. Measure input current with an inline USB power meter and radar supply current separately if powered separately. Compare the complete setup with the radar disconnected and during steady monitoring. Keep electrical measurements separate from process counters.

## Measure background radar use on Windows

Use `tools/bench/perf_tree.py` with its sibling `bench.py` from the same revision as the exact extracted or installed build. Record the archive hash, OS build, CPU count, power plan, firmware, displays and active features. Keep ordinary and managed results separate.

1. Start live monitoring and confirm fresh radar reports. For the lightweight case, turn off OLED protection, camera checks, Developer Events and diagnostics. Close the window to the tray. Verify monitoring continues and the rendering session has ended. Record visible, minimized and active OLED-rule runs separately.
2. Include the desktop, radar helper and any other resident product process, including a retained launcher. Confirm process identity before and after each run. After 60 seconds of steady monitoring, sample once per second for two separate 60-second windows. Record elapsed times, expected and actual samples, missed intervals, read errors and interruptions. Keep incomplete runs and repeat them before quoting a figure.
3. Divide the sum of process CPU time deltas by elapsed time and logical processor count for whole-machine CPU utilization. Sum simultaneous memory samples before calculating median, 95th percentile and sampled peak in MiB. Report private working set, total working set, private committed bytes and I/O separately. Total working sets can count shared pages twice. Identify the counter and tool. If comparing Task Manager, capture **Memory (active private working set)** for the same processes in one refresh. Keep that observation separate from the benchmark’s private working set.
4. Report both runs with conditions and coverage. Never infer another OS, package or background mode from this sample.

## Desktop and multi-display acceptance

Use the [combined UI and maintenance acceptance matrix](qa/ui-combined-acceptance.md).

- Exercise paused, active, locked, stale, and returned states in demo, then confirm the actual native pipe with the desktop self-test.
- Validate a three-monitor plan with a group override, an individual override and a protected or unsupported target. Reverse the display order, attach a mirror, and disconnect one output mid-animation. Verify the other outputs continue, and verify independent restoration on return.
- Change the KVM input during shading and a pending absence. Check that the former host restores and that the new host waits for fresh telemetry. Test Apple silicon with and without preapproved accessory data.
- Check an HDR output beside an SDR output. Confirm that rejected operations on one target leave the other working. Verify audio topology and unchanged hardware brightness across lock, resume and shutdown.
- Smoke-test the extracted portable package beside its matching native binary. Test actual Windows and macOS tray and login handling on those hosts. Check live USB power, wake latency, CPU and memory using a real monitor and the radar.

## Display sleep bench sequence

1. Keep the host awake, connect the ESP32 bridge directly, use one display, and leave animation off. Put the display to sleep through the OS and confirm the radar still delivers valid frames. Recover manually if necessary before enabling the PresSense route.
2. Select the exact display and USB port. Sit long enough to establish presence, leave through the dwell, and return without using a keyboard. Repeat at the lock screen with auto-lock enabled. Check that native authentication still applies and that canceling the grace period skips the lock.
3. Repeat with two outputs and only one selected. Confirm the default OS policy still controls both. Then try a complete group with mixed SDR and HDR. Check hotplug and HDR changes during an optional pre-sleep animation.
4. Test full host suspend separately. Test KVM display sleep, USB loss and re-enumeration only after direct USB succeeds. Keep KVM in OS idle fallback unless the monitor power state consistently preserves the bridge’s data path.
