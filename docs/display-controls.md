# Dimming and monitor controls

A profile chooses a target and an animation independently. The current backend applies an SDR shade. An opacity of 65 means a 65% black layer over the composited desktop. Actual luminance depends on the content, panel, and monitor settings.

| Setting | Choices | Behavior |
| --- | --- | --- |
| Target | fixed, distance | Fixed dims after the absence dwell. Distance also shades while an established occupant moves farther away. Both use the configured away opacity after the dwell. |
| Animation | instant, linear, ease, crt | Instant sets the target in one step. Linear and ease change opacity, with ease starting and ending gently. CRT closes dark bands toward a horizontal slit on a bright-to-away transition. Distance changes and transitions from an existing shade use eased opacity in CRT mode. |
| Return | immediate | Confirmed return, manual pause, and safety resets cancel the effect and clear the shade in the current event-loop iteration. Future DDC restoration will have separate driver and panel latency. |

Distance mode uses the nearest enabled gate clearing its motion or still threshold. It interpolates between the near and far gate up to the configured distance opacity. Consecutive reports in a more distant band must meet the debounce before changing the target. Entering the near band clears the shade immediately and arms distance dimming. After returning from away, the display stays bright throughout the approach until a near observation re-arms distance dimming. During the absence dwell, the last distance shade persists while reports remain fresh. Verify gate resolution and coverage at your desk. Range evidence does not identify individuals.

The [animation preset editor](animation-presets.md) also provides spiral, wave, flicker, dissolve, and custom timing and black-point controls.

## Monitor capabilities and rollout

| Feature | Evidence | PresSense status |
| --- | --- | --- |
| Hardware brightness | Microsoft documents DDC/CI brightness reads and writes with capability and bounds queries. Dell's AW3926QW guide lists brightness as a DDC/CI adjustment and says OSD brightness and contrast are disabled while processing HDR. | Use `pressense probe MONITOR_PATH` to read capability and bounds on demand. Verify response on each intended cable, mode, and firmware before opt-in writes. Save the prior level at the start of each dimming session. |
| Below hardware minimum | A Win32 layered window shades the selected SDR output. | Implemented experimentally. A future profile can add the shade at a verified hardware minimum, with independent restoration on return. |
| Standby and wake | MCCS power control is a candidate where supported. AW3926QW wake, routing, and audio behavior remain bench questions. | Disabled. Consider a separate opt-in long-absence action after checking wake, topology, audio, and OLED maintenance interactions. |
| Pixel Refresh | Dell documents the AW3926QW OSD command and an automatic monitor-managed cycle when the monitor enters standby or is turned off after more than four hours of accumulated use. Its model guide estimates about seven to nine minutes. | Leave onboard scheduling and protections enabled. No documented host command or due-status API was verified for this model. Routine presence changes never start a refresh. |
| Panel Refresh and other protections | Dell documents Panel Refresh for some Alienware models. The AW3926QW guide describes Pixel Refresh in its OLED Panel Maintenance menu. Dell Display and Peripheral Manager uses DDC/CI for supported settings. | Panel Refresh, pixel protection toggles, and OSD automation are unsupported in PresSense. Model-specific support would require vendor documentation and detection of the correct model and firmware. |

Prefer a monitor-managed care cycle. If Dell publishes a due-status interface, presence could help find a convenient window. Any future maintenance action needs explicit enablement, positive capability detection, a long continuous absence, and suppression during lock, suspend, stale data, and resume. Leave a refresh already in progress under monitor control. Undocumented VCP writes, OSD emulation, and repeated or forced refreshes are outside the supported path.

- [Microsoft Win32 brightness API](https://learn.microsoft.com/en-us/windows/win32/api/highlevelmonitorconfigurationapi/nf-highlevelmonitorconfigurationapi-setmonitorbrightness)
- [Dell AW3926QW User's Guide, HDR](https://dl.dell.com/content/manual37488095-alienware-39-5k-oled-gaming-monitor-aw3926qw-user-s-guide.pdf?language=en-us#page=55), [DDC/CI](https://dl.dell.com/content/manual37488095-alienware-39-5k-oled-gaming-monitor-aw3926qw-user-s-guide.pdf?language=en-us#page=63), and [Pixel Refresh](https://dl.dell.com/content/manual37488095-alienware-39-5k-oled-gaming-monitor-aw3926qw-user-s-guide.pdf?language=en-us#page=64)
- [Dell guidance for Pixel Refresh on AW3926QW](https://www.dell.com/support/kbdoc/en-sg/000372929/line-defects-mura-or-abnormal-display-on-alienware-monitors)
- [Dell Display and Peripheral Manager for Windows](https://www.dell.com/support/kbdoc/en-us/000287285/dell-display-and-peripheral-manager-for-windows)
