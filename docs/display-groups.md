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

Settings apply in this order: global profile, group profile, individual profile, then the OS reduced-motion requirement. Each included profile is a partial file containing ordinary PresSense settings. Keep every layer valid. Leave nonparticipating monitors out of the file. Each target gets its own away opacity, absence timer, animation, and capability decision.

For example, `desk.conf` can contain `opacity=55` and `fade_ms=1200`. In `primary.conf` use `opacity=35` and `animation=spiral`. The second monitor inherits the desk defaults.

## Validate and use the plan

```sh
pressense display-plan presence.conf displays.groups
pressense live auto presence.conf --display-groups displays.groups
```

The live example uses macOS automatic sensor selection. On Windows supply the selected `COMn` data port. In the desktop app, use the group manifest field and **Validate group plan**. Clear the single display ID when selecting groups. If both fields are empty, the app only reports presence. Existing profiles and the single `--overlay` option continue to work. Restart after changing group assignments.

The agent matches live outputs by Windows display target path or macOS display UUID. A missing, cloned, mirrored or ambiguously identified monitor is skipped. PresSense never substitutes a display index or name. A monitor with incomplete EDID can participate only if the OS still exposes a unique persistent target. Recheck IDs when changing a cable, dock or KVM. Treat an unstable identity as unavailable.

Each selected output owns its own click-through SDR overlay and transition. An unsuitable display fails bright while the other targets continue. On a topology change, lock, sensor loss, or host handoff, the agent removes overlays and discards stale samples. Return removes shading immediately once configured return evidence qualifies. The groups path makes no DDC/CI brightness writes, so no slow hardware brightness request blocks another display. Removing the overlay exposes the unchanged monitor brightness and preserves display and audio topology.
