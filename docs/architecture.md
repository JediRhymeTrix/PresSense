# Architecture

```text
HLK-LD2410C --> ESP32-S3 / ESP32-C3 UART1 --> USB Serial/JTAG --> Windows COM / macOS callout / Linux tty
                                                          |
                                                 bounded radar parser
                                                          |
                                        gate evidence and presence state
                                                          |
                                           power policy / optional SDR transition
```

The bridge forwards validated per-gate energy reports. The agent uses the maximum enabled gate margin across motion and still channels. A margin of zero crosses the threshold. A negative margin measures energy below the nearest enabled threshold. This is an interpretable sensor score. A display state may also reflect a debounce, absence dwell, override, or freshness check.

- Startup and any sensor reset begin unknown and bright. The first valid evidence can enter present immediately. Once present, enabled channels use a lower hold threshold. A sequence of fresh below-threshold reports first marks the desk pending. Only a fresh report after the absence dwell can enter away.
- While away, one continuous run of above-enter-threshold reports confirms return. Stale reports reset the dwell and debounce state. Manual pause, workstation lock and power transitions cancel the fade, clear the overlay and discard buffered input. Resume starts evaluation from new data.
- The Windows thread waits on an overlapped COM read, window messages and the nearest watchdog, fade or calibration deadline. Opacity fades update at up to 20 times per second. CRT geometry uses a 16 ms local timer during its transition. The fleet checks confirmed absence across the selection and verifies complete session coverage. Optional SDR animation runs for one bounded transition before display sleep. Return, pause and failure remove the effect in the event loop and release any display state owned by PresSense. The overlay is a monitor-scoped, topmost, click-through Win32 layered window. It makes no DDC, DPMS, gamma, display-routing or audio calls.
- The current monitor is resolved again before each new shade. Display-change notifications clear the shade and discard buffered input. Mode changes that Windows does not surface as a display change, protected UI, exclusive fullscreen, remote sessions, and some optimizer or HDR configurations require hardware validation. When overlay eligibility is ambiguous at probe time, the agent reports the error and refuses to shade.
- Normal logs are state/command reasons. The status hotkey prints one transient energy margin. Calibration keeps only bounded in-memory histograms for the explicit capture window, uses the 95th percentile of each enabled gate, and suggests a threshold above that background with room for hysteresis. It changes a proposed threshold by at most eight points per run. The user applies any suggestion. No sensor samples, monitor IDs or events are sent to a network or written by the agent.

macOS uses a click-through AppKit window, I/O Registry arrival and removal notifications, GCD serial readiness, and the next engine deadline. Both hosts associate frames with the local connection generation. See [Host handoff](host-handoff.md) for the physical ownership model.

See [ADR 0001](adr/0001-local-bridge-and-display.md) for display control sequencing and the DDC/CI rollout.

See [data and control flow](flows.md), [input readback](adr/0003-input-readback.md) and [delivery boundaries](adr/0004-delivery.md).
