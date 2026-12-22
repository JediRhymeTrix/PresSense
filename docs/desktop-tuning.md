# Presence tuning preview

This first GPUI slice is an optional Windows and macOS companion on the private UI branch. It uses its own pinned toolchain, leaving the main desktop and portable profiles compatible with the maintenance build. The main app continues to own setup, effects, tray, and settings.

## Open the companion

- **Windows:** place `pressense-tune.exe` beside the maintenance-compatible `pressense-desktop.exe` and `pressense.exe`. Open **Tune presence** in the dashboard, or use `pressense-desktop --tune`. The launcher passes the same native helper and portable profile.
- **macOS:** run the companion beside the extracted package and use `--native` to point it at the package's `PresSense.app/Contents/MacOS/pressense`. Pass the same `--portable DIR` when using a portable profile. Native bundle integration is a later packaging task.
- From source, run `cargo build --locked` in `desktop/tuning`. Linux can run the headless layout and replay test in this slice. The existing KDE desktop continues to use its existing window backend.

## Tune the radar

1. Select the serial device in PresSense **Devices** and save the settings. Quit other monitors that own the radar before previewing. The companion opens without accessing hardware.
2. Open the companion and choose **Start radar preview**. The window shows present, pending absence, away or unavailable, along with fresh gate activity and the next action. Record sitting, leaning back, and return after a fresh matching report. The away stage records itself when fresh radar frames confirm Away. The guide records radar classifications, with posture chosen by the person at the desk.
3. Adjust timing, hysteresis and the motion or still threshold for a selected gate. Changes are draft-only. **Test changed draft** explicitly restarts the preview with the new candidate. The reason card identifies when the live result is still from the previous draft.
4. Stop preview and choose **Apply draft** to validate and save only the changed tuning entries. Reopen the main app to load them. **Reset to defaults** edits the draft, and **Discard draft** restores the saved values.

The preview has its own temporary profile with OS idle, no display targets, no wake route, no lock/keep-awake assertion, and camera disabled. It consumes the normal validated PS2 stream only while explicitly enabled and focused. Losing focus or closing the companion drops its USB session, volatile readings, and one-shot stale timer. There is no timer between previews, no stored radar history, and no animation in this view. The reduced-motion preference still applies to the existing effect renderer after saving.

## Verify

`pressense-tune --native /path/to/pressense --self-test` runs the real native replay with harmless preview settings, requires evidence for the four guide stages, and saves/reopens a temporary profile through the native validator. On Linux it also draws the compact window through GPUI's headless backend. CI runs the companion smoke with the extracted Windows and macOS package helper alongside the standard cross-platform checks.

Physical Windows and macOS still need an attended session for device ownership, focus/minimize behavior and rendering, with the installed maintenance build kept separate. Measure redraws, private memory, CPU and wakeups while idle and while previewing before setting numeric performance budgets.

## Follow-up slices

1. Add component-level previews for presence actions and monitor controls independently. Keep effect previews synthetic and display commands explicit.
2. Build the onboarding hardware discovery flow with detected choices and clear permissions and recovery states. Keep firmware confirmation and board checks.
3. Add the green/amber tray state and camera-enabled red center. Offer a refresh-rate label only when the active route's live timing can be read back. Use the status icon when timing is unknown.
4. Refine the portable launcher and macOS bundle. Update the private README, setup guide and wiki after the Windows and macOS regression checks. 
