# Display groups

Start in dry run. On Windows or macOS, use `pressense monitors` or **Settings → List displays** to find the exact monitor device path or Core Graphics display UUID. Groups opt in each physical display individually. Use one desktop profile per host, including setups that share a sensor through a USB switch.

## Select all Windows screens

In **Settings → Display**, choose **List displays**. For one screen, use **Single display**. For two to sixteen screens, choose **Use all detected displays**. This replaces the single selection and creates a local group using your current profile. **Clear group** restores the single selector.

For a saver, choose **Check Windows screensaver**, then **System Screensaver**. Review **Display plan**. Valid selections save automatically. The saver runs once for the Windows session across all active screens. An incomplete selection blocks saving a saver or starting it. The policy describes the last display check. PresSense rechecks a selected layout when you return to Settings or Overview and before saving or starting. You can also choose **List displays** after a screen changes.

If a group still includes a disconnected screen, reconnect it or choose **Clear group**. Select the remaining screen under **Single display**, or choose **Use all detected displays** for several screens, then check **Display plan**. A missing screen may appear by ID if PresSense has not seen its name this session. Choose **OS idle** to leave power management to Windows.

## Define a group

For different settings per display, expand **Display identifiers** after listing displays. Copy each exact ID into the file below. Use **Choose displays.groups** to open it and **Validate group plan** to check the result. A valid file can still omit a screen. Check coverage in **Display plan**.

Write a local `displays.groups` file with one assignment per line:

```text
group "Desk" "desk.conf"
display "FIRST-DISPLAY-ID" "Desk" "primary.conf"
display "SECOND-DISPLAY-ID" "Desk" "-"
display "INDEPENDENT-ID" "-" "reference.conf"
```

Copy identifiers inside double quotes, including literal Windows backslashes. The final two fields in a display row select its group and override file. A dash skips that layer. Group names are case-sensitive and must be declared before use. A physical ID may appear once, regardless of case. The parser rejects unknown groups, duplicate IDs and empty target lists. Every path resolves relative to this manifest unless absolute.

Settings apply in this order: global profile, group profile, individual profile, then the OS reduced-motion requirement. Each included profile is a partial file containing ordinary PresSense settings. Keep every layer valid. Leave nonparticipating monitors out of the file. Each target gets its own absence timer and optional SDR transition. Display power and lock settings belong in the global profile.

For example, `desk.conf` can contain `opacity=55` and `fade_ms=1200`. In `primary.conf` use `opacity=35` and `animation=spiral`. The second monitor inherits the desk defaults.

## Apply a group in Settings

Choose **List displays**, then **Choose displays.groups**. Opening a valid group replaces the single selection automatically. Choose **Validate group plan**, then check **Display plan**. You do not need to clear a separate ID field or restart the desktop app.

If a selected screen is missing, display power falls back to OS idle. PresSense blocks a new saver or sleep plan with incomplete coverage. Reconnect the screen or clear the group and select the screens still connected. Valid changes replace the old plan automatically.

## Standalone command line

```sh
pressense display-plan presence.conf displays.groups
pressense live /dev/cu.usbmodem101 presence.conf --display-groups displays.groups
```

Append `--global-only` to check that every display uses the global profile.
That mode rejects group and per-display profile overrides before opening the
referenced profiles. It does not query or change displays.


Use the exact port from your host. Automatic macOS sensor selection is available with OS idle fallback. On Windows supply the selected `COMn` data port. The older `--overlay` flag remains an alias for `--display`. Restart the standalone agent after changing group assignments.

The agent matches live outputs by Windows display target path or macOS display UUID. A missing, cloned, mirrored or ambiguously identified monitor is skipped. PresSense never substitutes a display index or name. A monitor with incomplete EDID can participate only if the OS still exposes a unique persistent target. Recheck IDs when changing a cable, dock or KVM. Treat an unstable identity as unavailable.

PresSense waits for the global profile and every selected display’s policy to confirm absence. If the selection omits an active output or the platform cannot prove the complete set, it uses OS idle and skips animation. With a complete set, an HDR output skips its transition while the other eligible outputs can still animate. All overlays clear before the session-wide sleep request. An output change or return evidence cancels a pending transition. PresSense does not send per-monitor DDC power or brightness commands.
