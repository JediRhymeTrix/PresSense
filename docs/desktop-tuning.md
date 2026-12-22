# Presence tuning preview

PresSense Tuning is an optional GPUI companion included in Windows and Apple silicon macOS CI archives on the private UI branch. The desktop keeps its existing profile and owns setup, effects, tray and settings.

## Open the companion

- **Windows:** extract the whole archive and open `pressense-desktop.exe`. Launch **Tune presence** from the Live dashboard. The companion ships in the `support` folder.
- **macOS:** extract the whole archive, open `PresSense.app` from Finder, and launch **Tune presence** from the Live dashboard. The companion is included in the app bundle.
- You can also run the desktop executable with `--tune`. The launcher passes its active profile directory and native agent path. For source development, build in `desktop/tuning` with the pinned toolchain. The Linux package keeps its existing desktop and manual tuning controls.

## Tune the radar

1. Select the serial device in PresSense **Devices** and save the settings. Quit other monitors that own the radar before previewing. The companion opens without accessing hardware.
2. Open the companion and choose **Start radar preview**. The window shows present, pending absence, away or unavailable, along with fresh gate activity and the next action. Record sitting, leaning back, and return after a fresh matching report. The away stage records itself when fresh radar frames confirm Away. The guide records radar classifications, with posture chosen by the person at the desk.
3. Adjust timing, hysteresis and the motion or still threshold for a selected gate. Changes are draft-only. **Test changed draft** explicitly restarts the preview with the new candidate. The reason card identifies when the live result is still from the previous draft.
4. Stop preview and choose **Apply draft** to validate and save only the changed tuning entries. Reopen the main app to load them. **Reset to defaults** edits the draft, and **Discard draft** restores the saved values.

The preview has its own temporary profile with OS idle, no display targets, no wake route, no lock/keep-awake assertion, and camera disabled. It consumes the normal validated PS2 stream only while explicitly enabled and focused. Losing focus or closing the companion drops its USB session, volatile readings, and one-shot stale timer. There is no timer between previews, no stored radar history, and no animation in this view. The reduced-motion preference still applies to the existing effect renderer after saving.

## Verify

`pressense-tune --native /path/to/pressense --self-test` runs the real native replay with harmless preview settings, requires evidence for the four guide stages, and saves/reopens a temporary profile through the native validator. On Linux it also draws the compact window through GPUI's headless backend. CI runs the companion smoke with the extracted Windows and macOS package helper alongside the standard cross-platform checks.

The [combined acceptance matrix](qa/ui-combined-acceptance.md) covers attended device, rendering and idle measurements alongside the remaining maintenance checks. A package from this branch can run the whole matrix in one bench pass.

## Desktop controls

Live telemetry is visible only in the active Live view. Monitors contains optional manual input targets, including the existing Windows capability check and macOS BetterDisplay Shortcuts. Configure independent sleep/wake, assertions, camera and lock in Settings. Disabled actions keep their saved choices. Devices & updates guides USB discovery, validation and recovery. Use Doctor for local checks and the setup wizard for a redacted report.

An enabled tray/menu-bar icon shows a green ring when monitoring is running and an amber ring when paused or inactive. Red at the center means camera checks are configured. Actual capture uses the operating system's camera indicator. The tray falls back to this status icon while a verified live display-refresh source is unavailable. Windows reports [target-mode vertical timing](https://learn.microsoft.com/en-us/windows/win32/api/wingdi/ns-wingdi-displayconfig_path_target_info). The icon makes no claim about measured live panel refresh.
