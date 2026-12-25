# Independent review packet for combined telemetry QA

Base 9341acbb, integration 9e3dbb7d (native da7466b3 and desktop 14beb307). Use the commit containing this packet as the candidate. See [acceptance matrix](next-candidate-acceptance.md) for attended steps. No release approval.

## Validation policy

Phase windows are half-open. Score native replay transitions with the frozen profile's hysteresis and delays. Count all wrong, pending and unavailable durations. Lean has no grace. Sit permits startup within stale_ms. Away and Return allow the configured delay plus up to min(stale_ms, 500) for sample alignment. After grace require uninterrupted correct state for the rest of the phase, with at least 1000 ms remaining. An early blip cannot supply the final confirmation time. Missing evidence after Sit disqualifies the phase even in grace. Disconnect/reconnect invalidates the acquisition. A fresh operator-controlled recorder handle, explicit acceptance and exact draft equality are required. The Python diagnostic scorer always reports approved=false and is not the GUI approval gate.

Synthetic case originally showed 1000 ms instead of the final 1300 ms after an early Away blip. Check onset exactly at grace and one ms later, exact Return boundary, missing label, EOF, stale evidence, interrupted sessions, copied gate samples with altered timestamps and synthetic approval refusal. The local fit checker rejects a duplicated complete stage. GUI verification acquires its own live recording and has no approval import path. This cannot authenticate a device or prove human posture.

## Reproduce without devices

1. Build native Release and run CTest as in CI. Use pinned camera dependencies for synthetic inference. Run both Python unittest discovery suites under tools/firmware and tools/bench. Use check_overview_replay.py with the native executable and tests/fixtures. Run check_recording_pty.py with the POSIX test driver, agent and fast.conf.
2. From desktop run cargo test --locked. Separately set PRESSENSE_TEST_AGENT to the absolute native executable path and run `cargo test --locked frozen_profile_apply -- --ignored`. This test injects a reviewer result only in a unit test. It uses production validation, save and reload in a disposable profile. Check changed draft, practice refusal, failed destination precondition and unrelated settings. Disk-full and interrupted rename remain separate failure tests.
3. Use [native benchmark](../native-telemetry-performance.md) and [reader benchmark](../performance-buffered-repaint.md) in throwaway copies. Use the frozen agent as native comparator. Run packaged tests/portable_smoke.py, desktop --self-test --pipe-fixture and holdout support. Keep --demo and --demo --replay startup canaries separate from interactive testing.
4. Check Windows target with cargo check --locked --tests --target x86_64-pc-windows-gnu. Native Windows and macOS compilation, packaged setup with real signed resources, interactive UAT and resource targets remain independent.

## Boundaries

- Normal diagnostics expire in 60 seconds or on lease release. Unix process death may leave a private snapshot.json inside a PresSense-report-* directory under local app data. Windows requests delete-on-close. Neither restart cleanup nor crash behavior has been certified. Do not recursively clean matching names. Review the exact share path before deleting an expired snapshot. Future cleanup needs recorded ownership, lease expiry, no-follow file identity checks and race tests. Explicit .gates exports stay local until deliberately deleted and must never be swept.
- Verify signed feed admission separately from staging and replacement. Desktop stages app packages only. Installer handoff, interrupted replacement and rollback are not delivered by staging. Firmware requires separate explicit consent, exact chip/layout and readback.
- System Screensaver automation and verified live VRR remain unavailable. Preserve OS authentication. Native secure resume, Custom emergency escape and crash cleanup, real sensor continuity, independent post-mount holdout, camera readiness/teardown and KVM handoff require separately authorized native evidence. No GUI or hardware success inferred from fixtures.
