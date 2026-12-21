# Alpha.10 smoke record

Use a scratch profile for GUI testing. Keep monitoring off and leave display power, camera and login launch disabled. Run from the repository root.

| Surface | Evidence on Windows | Remaining boundary |
| --- | --- | --- |
| Native and desktop CLI | Run `python -B tests/portable_smoke.py PATH_TO_EXTRACTED_FOLDER`. Covers version parity, help, rejected flags and conflicting modes, doctor, validation, preview, presets, overwrite refusal and replay. | Use a matching pair of binaries. |
| Settings | 16 Rust tests passed with `cargo test --locked --manifest-path desktop/Cargo.toml`, including fake registration, invalid groups and persistence failure. Scratch GUI Save settings showed confirmation. | No OS shortcut takeover or login launch changes. |
| Desktop | Development build, dark UI. Opened telemetry, played and stopped demo, previewed an effect, navigated Settings and Devices, ran local checks, closed the window and observed process exit. | Tray restore, alternate DPI and physical suspend/resume still need interactive coverage. |
| Bridge | Development wizard opened without BOOT. Selected Validate bridge & radar twice. Each returned S3 alpha.8 with two fresh reports. Found stale diagnostics after success and misleading demo disconnect text. Fixed both. | Sequential reconnect only. No cable pull, ROM reset or firmware write in this run. |
| Firmware | Eight tests in `tools/firmware/test_flash.py` and six in `tools/bench` passed. Pinned esptool contract passed on S3 and C3 fixtures with alpha.9 images. | Physical C3, writes and actual restart after flashing untested. |
| Power and telemetry | Offline replay checks for absence, telemetry, simulated lock, idle release, sleep/wake, display groups and effects. | No physical power, input change, host lock, camera stream or real idle energy measurement. |
| Release | Require green release workflow, verify tag, BUILDINFO, ZIP and SHA256SUMS. Repeat process suite, then desktop --setup-self-test twice on the same empty-at-start profile. Compare installed files and existing config hashes after swapping. | Runner checks are separate from physical macOS and Linux tests. Retain the previous installation for rollback. |

For a live retest, use Devices & updates, Run local checks, Set up & validate radar, then Validate bridge & radar. Confirm the last setup result agrees with the wizard. Do not choose Identify and check board for a routine health check. It interrupts normal reports by entering BOOT.
