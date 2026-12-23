# PresSense combined candidate acceptance

Use the canonical Windows portable launcher in an isolated profile first. Keep the current installation and profile available for rollback. Record commit from BUILD-INFO and SHA-256 of the exact archive before testing. Do not merge evidence across builds. Use equivalent native macOS checks where available. Keep raw radar recordings local and export only redacted screenshots, structured outcomes, and aggregate timings.

[Overview and Tuning](#overview-and-tuning) · [Devices and maintenance](#devices-and-maintenance) · [Settings and effects](#settings-and-effects) · [Tray and monitor tools](#tray-and-monitor-tools) · [Support and performance](#support-and-performance)

Use `pass`, `fail`, `not-run`, `blocked`, or `unsupported` for each case. Attach observed result, expected result, exact build, scenario, and evidence reference. Repeat failed rows and interacting rows after corrections. This matrix starts with attended cases unverified.

## Overview and Tuning

| Requirement | Screen, control and state to drive | Evidence | Status |
|---|---|---|---|
| Real presence | Canonical Overview with active monitoring and saved profile. Keep a fresh signal as you go Sit → lean → stay clear beyond the full 60 s → return. Compare held/pending/confirmed states, real timer, camera phase if enabled, cancel an away and a return, then repeat with thresholds on each side of signal. Use independent posture labels. | Redacted live screenshots and aligned timestamps of radar evidence, native transition and actual display response. Use `check_overview_replay.py` first for synthetic production timing. | Attended not run |
| Ownership and stale | Stop, pause, resume, lose signal, reconnect, stale telemetry, empty and invalid ports. Compare a real fresh sample to no sample. Switch tabs, focus, hide and reopen. | State evidence plus timestamps. No stale or paused state may be shown as active monitoring. | Attended not run |
| Fit and tune | Tune with preview, perform all four timed captures, retry/cancel, save local capture, compare as draft. Scroll and edit fit sensitivities and advanced controls at compact and wide sizes. Verify pinned Saved/Draft evidence stays visible and can diverge on the same readings. | Screenshots before/after scroll, frame reason, edited values and no display actions. Repeat stale and disconnected. | Attended not run |
| Verify, apply, restart | Freeze draft, begin independent seated session, mark Lean/Away/Return and finish. Review both production replays with expected state, timing, wrong and unavailable evidence. Check acceptance gates with no frames, insufficient samples, wrong-state time and edits after verification. Accept a passing exact draft, Apply, restart and verify the saved state and behavior. | Real labels and redacted report, profile contents limited to relevant settings and restart screenshot. | Attended not run |
| Safe escape | Cancel or leave Tune during fitting/verification, close while recording and reconnect again. Preserve saved config. Restore previous profile deliberately if needed. | No write on cancel, no surviving recorder or retained port, monitoring can restart. | Attended not run |

## Devices and maintenance

| Requirement | Screen, control and state to drive | Evidence | Status |
|---|---|---|---|
| Device onboarding | Devices refresh empty, one/multiple interfaces, dropdown unavailable, select/discard/save, Doctor with no bridge and with fresh/stale bridge. Exercise wrong cable and permission paths without bypass. | Actionable diagnostics and redacted report. | Attended not run |
| Setup wizard | Verify resource prep first-use/reuse, Identify, BOOT fallback/RESET, Validate heartbeat and fresh radar independently, Use this bridge, close/reopen, redacted report, and blocked Quit during maintenance. | Mock refusal matrix and native packaged wizard screenshots. | Attended not run on combined build |
| Recovery | Explicit consent, exact identified board and same build only, factory-app-only write and full readback. Reject downgrade, mismatch, no consent, bad layout, unplug and uncertain write. No physical flash without separate authorization. | Existing focused recovery evidence recorded separately. This build still needs exact package checks. | Attended not run on combined build |
| Failure/reconnect | Preserve the fault and compare Validate, ESP reset, USB reconnect and radar power separately. Note ready latch and whether native USB is enumerated but silent. | Redacted timing and verified route, no claimed root cause without isolation. | Attended not run |
| Updates | Empty/invalid signed-feed fields, trust mismatch, valid local signed app and firmware staging, cancel and retry. Keep channel and installed version checks. | No actual replacement in desk QA. Record staged state. | Not run |

## Settings and effects

| Requirement | Screen, control and state to drive | Evidence | Status |
|---|---|---|---|
| Settings | Observe default profile, thresholds, delays, independent keep-awake and lock controls, no-synthetic-input policy, display targets/groups, pause, login launch, portable mode, and shortcut sections. Edit, cancel, save, re-open and restart. | Compare saved values and defaults, effects of disabling, and failures on protected/read-only paths. | Attended not run |
| Camera | Discovery and selection, no device/permission denied/busy, explicit Test and cancel. Brio cold darkness, dim usable person and clear empty view. Separate sleep and wake settings, timeout/no verdict, stale evidence and return race, bounded cleanup. | Redacted phase/result/timing only. Validate camera denial and unavailable fallbacks through native decisions. | Attended not run |
| Effects | Each preset/dropdown, preview, knobs, reduced motion, save/reload and invalid input. Custom blanking simulation and attended SDR selection, escape shortcut, input dismissal, stale/rearm, unplug and Pause. | No standby, DDC, or auth side effect for Custom. Screenshot and event evidence. | Attended not run |
| Screensaver and authentication | Read-only Windows saver status with secure/unsecure settings. Windows dismissal stays gated. macOS wake-to-login and OS-owned Apple Watch behavior only. | No unlock, synthetic interaction, or credential collection. | Automated saver dismissal / third-party unlock unsupported |

## Tray and monitor tools

| Requirement | Screen, control and state to drive | Evidence | Status |
|---|---|---|---|
| Tray gestures/lifecycle | Primary window at normal launch, then Close to tray, minimize and reopen repeatedly. Windows single-left inert, double-left restore, right-click menu. Open, Camera settings, Manage inputs and guarded Quit must route correctly while hidden. | Native shell evidence with one canonical window and orderly exit. | Attended not run |
| Branded state and status | Green/amber hollow ring, separate true-red camera dot, transparent center when camera disabled. Match Pause/Resume/Start status, feedback expiry and real tray scale. | Screenshot at actual Windows scaling and tray parity with app. | Attended not run |
| Hotkeys | Each displayed binding including Shift+Tab and modified punctuation, cancel Escape, clear, rebind/persist/restart, occupied/reserved/unsupported and no surprise input capture outside recording. | Native registration/activation and menu parity. | Attended not run |
| Monitor routes | Refresh/empty, select/scan, disappearing/ambiguous target, invalid raw 0x0F0F, save/discard, direct target and two-input quick switch, DDC send versus readback and KVM reconnect. | Attended actions only after read-only gating. Preserve raw values. | Attended not run |
| Hz and OSD | Configured monitor info, verified live glyph only after independent monitor comparison in variable and fixed ranges. | Live panel Hz, Dolby/OSD replication and unsupported preset toggles remain gated. | Live panel Hz unverified |

## Support and performance

| Requirement | Screen, control and state to drive | Evidence | Status |
|---|---|---|---|
| Visual/accessibility | Walk all reachable Overview, Tune, Devices, Monitors, Effects and Settings actions and every open dialog at narrow/wide and Windows DPI scales. Check system/light/dark/OLED, keyboard/focus, accessible names, labels, clipping/scroll and reduced motion. Include empty/loading/error/disabled states. | Redacted before/after screenshots and keyboard/screen reader notes. Headless layout is supplementary. | Attended not run |
| Local packaging | Extract complete package and launch one obvious app. Check firmware resources, scorer guide, artifact identity and offline smoke. Use separate Mac acceptance where available. | Exact archive hash, native smoke and dependency diagnostics. | Not run on combined package |
| Resources | Compare baseline/candidate matched idle, paused tray, visible screens, live monitoring, setup/tuning, display action and camera cold/repeat/recovery. | Whole-process CPU, private working set and private commit, normalized cores, sampling overhead and transient coverage. See [runbook](performance-and-vrr.md). | Not measured on Windows |

## Independent UAT and evidence

The coordinator records the exact archive SHA-256, platform, Windows display scaling and clean-profile identity in the [versioned evidence manifest](next-candidate-evidence.example.json). Create an isolated disposable profile and use the canonical package launcher. Preserve the operator's profile. Give the blind tester only product-facing docs and the [task card](blind-uat-tasks.md). Keep this acceptance matrix, fixture wiring and implementation details with the coordinator.

Prove isolation before handing over an automated variant. It must identify simulation visibly and fence every physical serial, camera, flash, monitor, locking and power action. The existing visual tuning fixture covers only synthetic tuning; validate the isolation of remaining paths before using them in blind simulation. Keep each consented recording local. If no genuine local trace is available, use a labeled synthetic fixture and leave hardware evidence pending. Review observed results and redacted visual evidence independently. Rerun a fixed row against the exact new archive, reusing results only when code, package and environment dependencies are unchanged.

## Defensive review

| Boundary | Evidence to collect before delivery |
|---|---|
| Configuration and replay | Confirm generated profiles use an isolated per-user path, preserved settings and validated ranges. Verify bounded parsing, monotonic times, separately frozen settings, and rejection of incomplete or synthetic evidence for approval. A local account able to replace package executables is outside this validation boundary. |
| Update and firmware trust | Verify signed feed and digest checks, exact target/version on the same device, explicit consent, readback, and same-version recovery limited to the factory app. Adjacent helper discovery alone establishes no binary authenticity. |
| Local data and lifecycle | Verify capture output and replay inputs live in private temporary directories and cancel/exit releases workers. Share only redacted evidence. Camera frames, serial identifiers and raw radar traces stay local. |
| Input, display and lock integrity | Confirm dry-run isolation, preserved OS authentication, documented power controls only, owned-effect restoration, fail-closed input switching and app restart after interruption. |
| Dependencies and privilege | Inspect package manifests and dependency provenance. Verify normal launch, replay and diagnostics with user privileges and record any permissions requested by the OS. |

These are review gates. Record the observed result and reviewer for each boundary before sign-off.

Check interrupted firmware write and failed or interrupted readback separately from success. Test updater installer handoff and trust-key changes separately from feed admission. On Unix the redacted diagnostic report uses mode 0600 and timed cleanup during normal operation; abnormal exit may leave a file. Delete any leftover report through the local file manager. Explicit .gates exports remain on disk until their owner deletes them. Keep them local and do not upload without permission.
