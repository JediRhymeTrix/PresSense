# Presence adapters

PresSense has two independent contracts. A **presence source** delivers locally owned observations to the presence timers. An **on-demand verifier** checks for a human only when display policy asks. The policy combines the verdicts and owns all display, assertion and lock decisions.

## Presence sources

The statically selected LD2410 adapter implements the existing USB serial decoder and gate thresholds. Profiles, replay files, the PS2 wire format and subscription behavior retain their current shape. The OS transport owns connection, permission and opening the selected port. It passes the selected identity to the session for local use and relinquishes ownership on disconnect or handoff.

A built-in adapter exposes `SourceCapabilities` with a stable adapter name and flags for gates, distance and confidence. It connects through `SensorSession`, passes the returned generation with each observation and disconnects when its transport goes away. The session rejects obsolete generations and out-of-order timestamps for event sources. Timestamp deliveries with the receiver's monotonic clock. Discard data the transport knows is old. Policy ages a source out according to the existing `stale_ms` profile.

Send a `PresenceReading` with the gate fields for a gate-based radar, or an occupied, absent or unknown verdict for a presence-only sensor. Unknown clears freshness immediately. Optional distance and confidence are annotated metadata for future source-specific UX and are not treated as gate energy or confidence of a human identity. A new event source can call `SensorSession::accept` directly. A serial source may expose a bounded byte parser with `push` and `reset`. The fake binary source in the display tests exercises the same debounce, camera veto and stale-session behavior without a serial device.

UWB ranging can provide tag proximity or distance. A tag does not verify that a human is in view. Any future UWB adapter must declare that distinction before its readings can drive a presence policy.

## On-demand human verifiers

`CameraProbe` advertises its backend, permission route, per-device selection and readiness. The host selects a built-in implementation, lists devices through the native setup path, and passes the selected opaque token to `start`. The host receives a completion signal and calls `take_result`, or calls `cancel` on timeout, disconnect, stale state, manual wake or policy change. No verifier starts a capture during capability or device discovery. No API in the contract grants login or authorization.

On Windows, the isolated worker owns Media Foundation enumeration and capture, hands bounded in-memory pixels to the MediaPipe detector, and returns only a verdict. On macOS, the isolated worker owns AVFoundation capture and hands bounded frames to Vision. The app sends a coarse verdict and elapsed time through an active view subscription. Images, inference scores and device identifiers stay out of that stream.

New adapters are explicitly wired at build time. PresSense does not discover or load third-party sensor binaries. Keep transport ownership and device permissions outside the display policy. Exercise any new adapter through the same session and fake display tests before supporting a new physical device.
