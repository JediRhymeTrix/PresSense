# Presence actions

Use **Settings → Presence actions** or set the global profile. Both keep-awake options default to false. A zero lock delay disables auto-lock.

```ini
keep_awake_display=true
keep_awake_system=false
auto_lock_ms=30000
```

The optional display request protects the desktop session from idle display sleep while presence is confirmed. The system request affects machine-wide idle sleep. These requests release on confirmed departure, unknown or stale data, loss of the session, pause and shutdown. The OS may turn the display off promptly after release if its idle timer is already expired. Keep-awake uses scoped native assertions and is independent of explicit [display sleep and wake](display-controls.md). [Microsoft power requests](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-powersetrequest) · [Apple IOPM assertions](https://developer.apple.com/documentation/iokit/1557134-iopmassertioncreatewithname)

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
