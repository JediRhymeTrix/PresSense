# Presence actions

Presence actions are optional and independent of dimming. In the desktop app use **Settings → Presence actions**, or add these settings to the global profile:

```ini
keep_awake_display=true
keep_awake_system=false
auto_lock_ms=30000
```

Both keep-awake flags default to false. A zero lock delay disables auto-lock. The display request affects the desktop session as a whole. The system request affects the machine's idle sleep. Display groups only govern which SDR overlays PresSense controls.

A native request begins on confirmed presence. It stays held through brief pending absences, and ends on confirmed departure, stale or invalidated ownership, lock, pause, or shutdown. PresSense does not synthesize activity or reset idle timers. If the OS idle timer has already expired, its display may turn off promptly after the request is released. User-invoked sleep and platform power policies still apply. Windows uses `PowerCreateRequest`, `PowerSetRequest` and `PowerClearRequest`. macOS uses IOKit user-idle display and system assertions. [Microsoft power requests](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-powersetrequest) · [Apple IOPM assertions](https://developer.apple.com/documentation/iokit/1557134-iopmassertioncreatewithname)

Windows auto-lock uses the documented interactive desktop `LockWorkStation` API after the configured grace period. Qualifying return evidence cancels the grace period while return is being confirmed. A dropped, stale or held session cancels the deadline and cannot cause a lock. An uninterrupted absence makes one lock request. The OS reports the actual session lock through its session events. This release leaves macOS locking to macOS settings. Linux can replay the policy in dry run. A future Linux host would need compositor idle inhibition for the display or a logind inhibitor for system sleep, depending on its desktop policy. [Windows LockWorkStation](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-lockworkstation) · [systemd-inhibit](https://www.freedesktop.org/software/systemd/man/latest/systemd-inhibit.html)

## Return and sign-in

Return restores any active overlays when the local agent is running and has fresh sensor data. After the workstation has locked, use the OS lock screen and normal input. There is no separate radar wake option in this release. The current bridge does not qualify as an OS-integrated wake sensor. Display off or lock is distinct from system suspend or S3, where the serial user process may not run. Firmware and hardware must be verified before promising wake from sleep.

Microsoft documents wake on approach for registered Human Presence Sensors and can combine it with a configured Windows Hello face sign-in. The OS can require an input or wait during Hello debounce. The Win32 power and serial APIs do not start or complete a lock-screen Hello attempt for this app. Human Presence Sensing is a sensor-class integration with validity and detection data, and wake support must be exposed through the supported sensor driver/platform path. The ESP32-C3 native USB Serial/JTAG function is fixed CDC/JTAG. Firmware on this controller cannot add the sensor HID interface. That path would require a different USB controller or a supported sensor driver/platform integration, plus a separate power and compatibility qualification. [Microsoft wake on approach](https://learn.microsoft.com/en-us/windows-hardware/design/device-experiences/sensors-presence-wake-on-approach) · [Microsoft presence sensor guidelines](https://learn.microsoft.com/en-us/windows-hardware/design/component-guidelines/sensors-presence-sensors) · [Espressif C3 USB controller](https://docs.espressif.com/projects/esp-idf/en/v5.1/esp32c3/api-guides/usb-serial-jtag-console.html)

BLEUnlock documents storing the user's password in Keychain and using Accessibility for macOS unlock. The PresSense radar indicates occupancy and cannot authenticate a person or an enrolled device. Use Touch ID, Apple Watch Auto Unlock or the standard sign-in interaction provided by macOS. [BLEUnlock documentation](https://github.com/ts1/BLEUnlock) · [Apple Watch Auto Unlock](https://support.apple.com/102442)

## Dry run

Use the same synthetic serial fixture with a power-enabled profile. The trace prints simulated requests and never calls native power or lock APIs.

```sh
pressense replay tests/fixtures/room.replay tests/fixtures/actions.conf --trace-actions
```

Before enabling live actions, bench-test idle display and system sleep separately, native manual suspend, cancelled auto-lock, reactivation with the lock screen, and KVM USB loss during grace. Take care to distinguish an OS power-policy decision from the behavior of the radar and overlay.
