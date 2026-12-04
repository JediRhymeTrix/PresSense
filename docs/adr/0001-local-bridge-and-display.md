# ADR 0001 · Local bridge and display control

**Accepted for the first prototype.**

Use the ESP32-C3 native USB controller and an independent UART1 connection to the LD2410C. Keep gate decisions on the Windows host for quick tuning without reflashing or persistent radar writes. The host learns about arrivals from I/O, workstation and power notifications. All absence timing uses monotonic arrival time. This keeps replay and live logic identical.

Start with the safe dry run and a reversible SDR overlay. An overlay changes composited pixels while preserving the output and audio topology. It is removed if the process exits. Physical brightness stays at the monitor's previous setting throughout the first slice. Standby remains outside the first slice.

For a hardware-brightness backend, first positively identify one physical output, verify MCCS brightness support and read a plausible minimum, current and maximum for that port and mode. Keep the captured brightness for the active dimming session. Test DDC behavior with the eventual connection and monitor firmware because capability flags alone cannot establish that writes work. [Microsoft's physical monitor API](https://learn.microsoft.com/en-us/windows/win32/api/highlevelmonitorconfigurationapi/nf-highlevelmonitorconfigurationapi-setmonitorbrightness) documents that brightness calls can block and monitor implementations vary.

Keep the CRT animation on the native overlay. Microsoft estimates about 50 ms per VCP write, which is too slow for the visual animation cadence. [SetVCPFeature documentation](https://learn.microsoft.com/en-us/windows/win32/api/lowlevelmonitorconfigurationapi/nf-lowlevelmonitorconfigurationapi-setvcpfeature)

Place synchronous DDC calls outside the UI/serial thread. Allow only one in-flight write per output, coalesce fade requests, and prioritize restoration over any pending dim. Tag work by output/session generation so obsolete dim requests cannot follow a return or topology change. Use a time budget for completion, stop further dimming on repeated failure, and verify rollback while the original output is still addressable. A timeout on the caller's wait does not cancel an in-flight driver call. Exercise the late-completion case before enabling physical writes and report restoration failures visibly. The overlay can be removed immediately even when a monitor driver stalls. Hardware writes remain gated until that fail-bright behavior is validated.

The alpha.5 onboarding recommends ESP32-S3 and retains the original C3 backend. The native USB transport and radar wire contract are shared. [Board-specific setup](../compatibility.md)
