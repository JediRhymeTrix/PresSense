# Display groups

Start in dry run. On Windows or macOS, use `pressense monitors` or **Settings → List displays** to find the exact monitor device path or Core Graphics display UUID. Groups opt in each physical display individually. Use one desktop profile per host, including setups that share a sensor through a USB switch.

## Define a group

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

## Validate and use the plan

```sh
pressense display-plan presence.conf displays.groups
pressense live /dev/cu.usbmodem101 presence.conf --display-groups displays.groups
```

Use the exact port from your host. Automatic macOS sensor selection is available with OS idle fallback. On Windows supply the selected `COMn` data port. In the desktop app, use the group manifest field and **Validate group plan**. Clear the single display ID when selecting groups. If both fields are empty, the app still reports presence and leaves display power to the OS. The older `--overlay` flag remains an alias for `--display`. Restart after changing group assignments.

The agent matches live outputs by Windows display target path or macOS display UUID. A missing, cloned, mirrored or ambiguously identified monitor is skipped. PresSense never substitutes a display index or name. A monitor with incomplete EDID can participate only if the OS still exposes a unique persistent target. Recheck IDs when changing a cable, dock or KVM. Treat an unstable identity as unavailable.

PresSense waits for the global profile and every selected display’s policy to confirm absence. If the selection omits an active output or the platform cannot prove the complete set, it uses OS idle and skips animation. With a complete set, an HDR output skips its transition while the other eligible outputs can still animate. All overlays clear before the session-wide sleep request. An output change or return evidence cancels a pending transition. PresSense does not send per-monitor DDC power or brightness commands.
