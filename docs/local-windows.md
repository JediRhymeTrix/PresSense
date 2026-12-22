# Local Windows development

From a PowerShell 7 prompt in this checkout, use `pwsh -NoProfile -File tools/dev.ps1 check`. Requires Visual Studio C++ build tools, Python 3 and a populated Cargo cache for the locked desktop dependencies. Build products, replay self-test logs and the reusable demo profile live under `%LOCALAPPDATA%\PresSenseDev`. No installation, GitHub operation or network listener is involved.

| Mode | Scope |
| --- | --- |
| status | Read only the isolated binary presence, dev desktop count, last self-test log timestamp, exact pass marker and stderr size as JSON. No build or app launch. A marker describes a previous run and can be stale. |
| check | Build the native agent and desktop, run desktop self-test, then offline portable checks. |
| doctor | Same build and self-test, then diagnose the fast fixture. |
| trace | Same build and self-test, test bounded trace decoding and reconnect handling, then print PS2 records from the synthetic room replay. |
| demo | Same build and self-test, then open a visible demo window on a separate profile. Close that demo before rebuilding. |

The JSON summary reports compiled native units and build plus self-test time. The count excludes Rust compilation. Source changes rebuild the affected C++ units. Header or version changes invalidate the native set. Cargo handles Rust changes. Use a fresh build directory if you change toolchains or native flags. Relaunch to pick up changes. No live patching. This loop builds the Windows agent and desktop only. The separate ONNX worker, setup resources and firmware still need their dedicated build and release checks.

## One-shot inspection

Run `pwsh -NoProfile -File tools/dev.ps1 inspect` for the isolated build and self-test summary followed by one JSON transport snapshot. The built debug desktop accepts `--inspect-replay` alone. It runs the fixture through the desktop inbox and exits without loading a profile. Test status describes synthetic traffic. The final disconnect is intentional. Rerun for fresh data. No listener, background polling, hot reload or production attachment.

In focused Live telemetry, select **Trace radar for 15 seconds** then **Inspect transport** for an in-memory snapshot. Link state is current at inspection. Counts and loss history cover only the bounded trace. Stale state takes precedence over prior loss. Clearing the trace clears the snapshot. No identifiers, profiles or frame payloads appear in JSON. Direct serial reads are excluded. They would require separate authorization, an unused port and verified control-line safety.

## Observing an existing session

From alpha.13, packaged desktops also have an optional **Trace radar for 15 seconds** button in focused Live telemetry when that session already owns a running agent. It observes the existing subscription only. It does not attach to another process, open a port, send a heartbeat query, change controls or initiate monitoring. Do not run a second reader. Only an authorized operator should start a live session, separately from this offline loop.

The in-memory view shows relative arrival times, parsed motion and still gates, presence and attachment, hold, resume or loss events. It stops after 15 seconds or 128 records. **Stop and clear trace**, losing focus, hiding the window or changing pages discards the buffer. No serial bytes, device IDs, camera events, frames from cameras, or file output. Only decoded PS2 events are available. A lost link does not identify the driver error. The native USB bridge forwards radar data and responds to explicit PSH queries. ESP-IDF logs use the default UART with secondary console disabled. No firmware console mirror or startup-log history is exposed here.

For local changes, use the offline mode first. Run GUI checks only on an authorized screen. Publish a private package after the candidate passes locally, then verify release metadata and repeat packaged tests before replacing the portable folder.

## Share a one-shot report in alpha.13

On Live, select **Share redacted diagnostics** after a manual check. This exports one local snapshot for up to 60 seconds at the displayed random path. **Stop sharing** closes it early. The file includes only the latest Windows manual check timing, a broad status and optional bounded link events and counts from this instance. No image, radar energy, identity, profile, captured text or threshold result is exported. The desktop does not send reports over a network. A reader can retain its own copy. A process crash on Unix can leave the private file behind.

For a radar sample first select **Trace radar for 15 seconds** while the original agent is running and stay on Live. For camera timing, only the user starts **Test camera** in Settings. The timer for a manual test starts in the desktop. Individual stage markers start at worker initialization. A sampling marker proves one discarded warm-up sample arrived. It gives no evidence of how many later samples were usable.

The desktop self-test exercises file creation, reading and early removal with synthetic data. The Windows CTest manual-camera-timing uses a separate mock worker and never invokes Media Foundation. Build the matching worker with the native agent before manual camera testing. The incremental development script alone does not rebuild that worker.
