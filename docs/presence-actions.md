# Presence actions

Use **Settings → Presence actions** or set the global profile. Both keep-awake options default to false. A zero lock delay disables auto-lock.

```ini
keep_awake_display=true
keep_awake_system=false
auto_lock_ms=30000
```

The optional display request protects the desktop session from idle display sleep while presence is confirmed. The system request affects machine-wide idle sleep. These requests release on confirmed departure, unknown or stale data, loss of the session, pause and shutdown. The OS may turn the display off promptly after release if its idle timer is already expired. Keep-awake uses scoped native assertions and is independent of explicit [display sleep and wake](display-controls.md). [Microsoft power requests](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-powersetrequest) · [Apple IOPM assertions](https://developer.apple.com/documentation/iokit/1557134-iopmassertioncreatewithname)

## Pause media when away

Turn on **Pause media when away** in **Settings → Display**. It is off by default. While monitoring, a fresh radar report confirming Away can ask active players to pause once per continuous absence. This is independent of the display action and works with **OS idle**. Uncertain or stale radar readings, locking by itself, and independent OLED Protection do not trigger playback control.

On Windows, **Resume media on return** is off by default and appears only with explicit Pause enabled. PresSense requests Pause once per eligible playing session on confirmed Away. After a confirmed return to the unlocked desktop, it requests Play at most once for each session where Windows accepted that Pause. The same session must still be paused on unchanged media and offer Play. A change of media, session list or conflicting playback state cancels Resume. PresSense does not read the playback timeline. Seeking within the same paused track alone will not cancel Resume. Toggle mode, KDE and macOS do not offer this option. If you need to roll back to a build from before this option, turn it off in the newer app first or restore a saved copy of your pre-upgrade profile alongside the matching older desktop and helper.

Leave **Toggle playback instead** off for pause only. Turn it on only if you want Play/Pause for one player. **This can start paused media.** Turning off the parent keeps your toggle choice for next time. The Windows tray and the assignable **Toggle automatic media pause** shortcut change the parent setting. Neither controls playback immediately. Wait for the tray checkmark to update before toggling again. Finish pending Settings edits first.

- Windows uses system media sessions. Toggle targets the current session. With **Show debugging tools on Overview** enabled, choose **Capture diagnostics** under **Local diagnostics** before reproducing a problem. The panel shows media outcomes received during the capture. Windows accepting a request does not confirm that the player stopped. When a return triggers a camera check, PresSense waits for that check and processes the eligible screensaver close before resuming. This also covers a player paused before the screensaver started. PresSense waits for the ordinary desktop only during a verified nonsecure saver transition. The original return deadline still applies. A locked session or an input desktop that cannot be verified blocks Play. Resume checks the actual paused state again on return. Diagnostics distinguish an accepted Pause, an interrupted return, a changed session and a missing Play control. No player name or title is collected. A [one-shot local report](desktop.md#local-diagnostics) can include up to eight recent media outcome categories from the capture.
- On Linux, use Settings in a local KDE Plasma Wayland session. PresSense uses MPRIS on the session bus; it does not require a KWin display action. It skips playback control if it cannot verify the session is active and unlocked. Toggle requires a single eligible player. Resume on return is not available: MPRIS cannot confirm that PresSense caused a pause, or bind Play to the unchanged paused track. A profile copied from Windows still uses Pause without automatic resume.
- On systems without a supported media adapter, the saved choices are preserved. A player may decline a request or expose no controls.

## Notifications

Open **Settings → Notifications**. Alerts start off. Existing choices stay as you saved them.

1. Under **Notify me about**, choose **Display changes**, **Presence changes**, **Camera checks** or **Screen lock**. Your first selection turns on **On screen**. New topics share the delivery options common to your selections. If none overlap, the new topic uses **On screen**.
2. Under **Show as**, select one or more ways to see alerts. Turning off the last delivery option turns off the alert.
3. **Warn me** appears for timed alerts only. Set one lead time or open **Mixed times** and confirm **Use for all timed alerts**. Each topic keeps its own time until you change it. Presence alerts appear immediately.
4. Valid changes save automatically. Choose **Preview notification**. **In app** and **On screen** show a five-second countdown. **System alert** sends one static test banner. **Cancel preview** stops it early. Preview uses each selected channel once, even if several topics share it. With alerts off, it shows only an on-screen countdown and leaves your settings unchanged.

**Match PresSense theme** is on by default. Your in-app and on-screen messages use the selected PresSense colors and show the countdown in larger type. Turn it off for a neutral dark banner. Changes apply immediately, including during preview. System alerts keep their native appearance.

Preview works without starting monitoring. It never opens a camera, locks your session or changes display power. A real warning takes priority. System banners are one-shot and may remain after cancellation. Preview is unavailable in simulation. To receive real alerts, start live monitoring. Demo, tuning and replay do not send presence alerts.

Open **Advanced** to change one alert. **Some** means a topic or delivery option is partly selected. Select it to include the rest. Windows offers separate sleep, screensaver and shade overrides. macOS and KDE support display sleep. KDE manages its own lock timer.

- **In app** shows a short message inside the visible app.
- **On screen** shows a brief event or a countdown until the deadline. On Windows this is a passive, click-through window that also works with the app in the tray. macOS and Plasma use a separate app window. Placement, focus and visibility while minimized depend on the window manager.
- **System alert** requests one banner. Windows uses a notification-area icon, macOS uses the system scripting service and Plasma requires the notify-send utility. Check system notification permissions and quiet hours. The OS may suppress, retain or display a message after plans change, including on a lock screen. Disable this channel for private sessions. A rejected request is reported in Settings. No channel substitutes for another.

Presence alerts tell you when PresSense detects someone, thinks you may have stepped away, confirms you’re away or loses the signal. Initial live detection can also trigger an alert. A missing report never counts as Away. No images, camera verdicts, device names or radar readings are sent.

Set **s before** (1–3600 seconds) to change only the warning lead. For example, first enable **Lock after confirmed absence** with a nonzero grace period. Under **Advanced → Screen lock**, choose 10 seconds and enable **On screen**. Plasma manages its own lock timer, so this row is unavailable on KDE. If only three seconds of grace remain, the countdown starts at three. A return cancels the warning without delaying or rescheduling the lock.

**15 seconds · Your display may change** counts down to a camera check. Your screen stays active if the check finds you. To see **Camera check in 15 seconds** instead, turn on **Camera checks** for that channel. If both warnings cover the same check, you get one alert at the earlier time. Custom shade disables auto-lock.

Warnings follow the next conditional decision. A warning can disappear if the local session or display route becomes unavailable. PresSense checks the route again before acting. Fresh reports and the normal safety checks still control the action. A camera check, lock or active transition can leave little or no lead time for a later action. For animated sleep, the countdown uses the actual effect end. Camera warnings apply to timed departure checks and timed return checks during app-owned sleep or shade. Immediate actions, OS idle timers and checks without a known deadline have no advance warning. The app clears warnings on cancellation, a changed deadline, timeout or stop. OS banners are one-shot messages.

## Auto-lock and return

With a lock delay configured, qualifying return evidence, a stale or dropped link, or a held session cancels the deadline. An uninterrupted absence makes one lock request. When locking and display sleep are both eligible, the active lock grace period finishes first.

- **Windows** uses `LockWorkStation` and handles native session lock events. Radar can request display wake while the workstation is still locked. Windows owns Windows Hello and sign-in. [Microsoft LockWorkStation](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-lockworkstation)
- **macOS** uses the documented Control–Command–Q Lock Screen shortcut through the Core Graphics event API. Enable it explicitly and grant the native `pressense` agent Accessibility access. The agent checks permission before posting the shortcut and skips the action without it. Native Touch ID, Apple Watch Auto Unlock and password sign-in remain under macOS control. Check the shortcut and permission on your macOS release before relying on auto-lock. [Apple keyboard shortcuts](https://support.apple.com/en-us/102650) · [Core Graphics event posting](https://developer.apple.com/documentation/coregraphics/cgevent/post(tap:)) · [Apple Watch Auto Unlock](https://support.apple.com/102442)
- **Linux** can replay the policy without native actuation.

BLEUnlock documents a BLE proximity workflow that stores a login password in Keychain and requires Accessibility for its unlock path. PresSense uses radar as a presence signal and leaves authentication to the OS. [BLEUnlock documentation](https://github.com/ts1/BLEUnlock)

The ESP32-S3 or ESP32-C3 bridge runs through native USB CDC/JTAG. The app has no supported integration that starts Windows Hello or lets a radar event wake a host in S3 or full suspend. Compatible Windows Human Presence Sensors use a separate OS and driver integration. [Microsoft wake on approach](https://learn.microsoft.com/en-us/windows-hardware/design/device-experiences/sensors-presence-wake-on-approach) · [Espressif native USB](https://docs.espressif.com/projects/esp-idf/en/v5.4.4/esp32c3/api-guides/usb-serial-jtag-console.html)

## Dry run

```sh
pressense replay tests/fixtures/room.replay tests/fixtures/power.conf --trace-power
pressense replay tests/fixtures/room.replay tests/fixtures/actions.conf --trace-actions
```

These traces use simulated display, keep-awake and lock callbacks. Test the native behavior with the [bench sequence](validation.md#display-sleep-bench-sequence) before relying on it.
