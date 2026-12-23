# Display sleep, wake and monitor controls

New profiles select **Sleep & wake** with animations off. After fresh presence followed by confirmed absence, PresSense can ask Windows or macOS to put the session’s displays to sleep. The first qualifying radar evidence on return requests display wake while the local agent is running. This operates on the display session. System suspend and authentication follow the operating system’s policies.

| Setup | Behavior |
| --- | --- |
| Every active display explicitly selected, local session and verified bridge port | Experimental native display sleep and sensor-driven display wake |
| Missing, duplicated, cloned, unselected or otherwise ambiguous output | OS idle fallback. No overlay. |
| Unverified or changed bridge port, auto-selected Mac port, or unavailable power API | OS idle fallback. Optionally use the existing keep-display-awake assertion while present. |
| HDR, unknown SDR status, or reduced motion | Skip that output’s transition. Display sleep remains subject to complete session coverage. |
| Linux | Replay and preview available. Live display power remains with the OS. |

## Setup and migration

1. Start with the host awake, one display, direct sensor USB and no animation. Use the OS display-sleep control, allow the display to remain dark, and confirm the bridge still supplies fresh radar frames. Recover with ordinary input if needed.
2. In **Settings → Display**, select the exact output, or a group containing every active output. Select **Sleep & wake** and confirm that the selected USB data port stays connected during display sleep. Move the device back to OS idle if you change the wiring and cannot verify the wake path.
3. Sit until presence is confirmed, then leave through the configured dwell. Return with the host still awake and look for normal wake or the OS lock screen.

An existing profile with no `away_action` is interpreted as **OS idle**. Gate settings, animations, group assignments and other saved options retain their values. Old shades do not run indefinitely, and nothing is rewritten on load. To migrate, explicitly select **Sleep & wake** and confirm your port. An optional legacy animation can then run once before sleep. In a native profile set `away_action=sleep`, `wake_route_port` to the exact live port, and `animation=instant` for no transition. Select a single output with `--display ID`, or a [group](display-groups.md) with `--display-groups FILE`. macOS `auto` continues to support monitoring in OS idle fallback.

Windows uses [`SC_MONITORPOWER`](https://learn.microsoft.com/en-us/windows/win32/menurc/wm-syscommand) and a one-shot [`ES_DISPLAY_REQUIRED`](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-setthreadexecutionstate) on wake. If the [Windows 11 Presence Sensing policy](https://support.microsoft.com/en-us/windows/privacy/managing-presence-sensing-settings-in-windows-11) already manages departure or approach, use **OS idle** in PresSense to avoid overlapping actions. PresSense takes its signal from the USB bridge. macOS uses Apple’s [`pmset displaysleepnow`](https://github.com/apple-oss-distributions/PowerManagement/blob/main/pmset/pmset.1) and [`IOPMAssertionDeclareUserActivity`](https://developer.apple.com/documentation/iokit/1557127-iopmassertiondeclareuseractivity) for display wake. Keep-awake assertions for both platforms are independent [presence actions](presence-actions.md).

## Optional transition and hardware scope

Select an [animation](animation-presets.md) to briefly shade eligible SDR outputs. A fixed or last stable distance target can set the effect intensity. The overlay clears before sleep, and cancels on return, pause, topology change, stale data or handoff. Its opacity and black point apply to the effect. Permanent display calibration remains independent.

The current power requests cover the desktop session. DDC/CI is read-only on Windows via `pressense probe MONITOR_PATH`. A future per-monitor sleep backend needs documented control, an independently validated wake path and proof that another output stays lit. Keep OLED maintenance under the monitor’s built-in schedule. KVM and AW3926QW behavior are [bench checks](validation.md#display-sleep-bench-sequence).

## Software dim or blank on Windows

Choose **Settings → Display → Software dim / blank**, select one display or a group, and save. The overlay covers ordinary desktop apps on verified SDR outputs while Windows retains its idle and lock policies. The software shade never issues a display power or DDC command. It cannot cover the Windows secure desktop or guarantee coverage of protected or exclusive surfaces.

Choose whether any keyboard or mouse activity dismisses the shade. The emergency **Ctrl+Alt+Shift+F12** shortcut is always required to enable shading. If Windows cannot reserve it, PresSense leaves displays clear. Manual dismissal, stale data, disconnect, pause, session lock, output change and the five-minute watchdog clear the shade. After dismissal PresSense waits for a fresh present-to-away cycle. **Simulate software shade** exercises dismissal inside the settings window.

The new mode is opt-in. Other modes preserve their saved sleep, lock and presence policies.
