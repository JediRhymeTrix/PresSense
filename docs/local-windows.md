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

## Observing an existing debug session

Debug desktops have an optional **Trace radar for 15 seconds** button in focused Live telemetry when that session already owns a running agent. It observes the existing subscription only. It does not attach to an already running release, open a port, send a heartbeat query, change controls or initiate monitoring. Do not run a second reader. Only an authorized operator should start a live session, separately from this offline loop.

The in-memory view shows relative arrival times, parsed motion and still gates, presence and attachment, hold, resume or loss events. It stops after 15 seconds or 128 records. **Stop and clear trace**, losing focus, hiding the window or changing pages discards the buffer. No serial bytes, device IDs, camera events, frames from cameras, or file output. Only decoded PS2 events are available. A lost link does not identify the driver error. The native USB bridge forwards radar data and responds to explicit PSH queries. ESP-IDF logs use the default UART with secondary console disabled. No firmware console mirror or startup-log history is exposed here.

For local changes, use the offline mode first. Run GUI checks only on an authorized screen. Publish a private package after the candidate passes locally, then verify release metadata and repeat packaged tests before replacing the portable folder.
