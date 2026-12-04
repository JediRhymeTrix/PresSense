# Getting started

## Firmware

Install Espressif ESP-IDF [v5.4.4](https://github.com/espressif/esp-idf/releases/tag/v5.4.4), commit `296b6eab9445fd720e71aecab961e2d3fbca9944`. Install the ESP32-S3 toolchain for new builds and the ESP32-C3 toolchain if you maintain legacy units. See the [board matrix](compatibility.md) and [guarded firmware setup](FIRMWARE-START-HERE.md).

Build in independent target directories from the checkout root. These commands compile firmware without opening a USB device.

```sh
idf.py -C firmware -B "$PWD/firmware/build-esp32s3" -DIDF_TARGET=esp32s3 "-DSDKCONFIG=$PWD/firmware/build-esp32s3/sdkconfig" build
idf.py -C firmware -B "$PWD/firmware/build-esp32c3" -DIDF_TARGET=esp32c3 "-DSDKCONFIG=$PWD/firmware/build-esp32c3/sdkconfig" build
python -m unittest discover -s tools/firmware -v
```

The release workflow inspects built image headers and uses the generated flash plans for packaging. The guarded installer verifies the selected chip and current firmware before writing. Legacy C3 keeps its 2 MiB logical firmware size on the 4 MiB board. S3 uses 4 MiB DIO at 40 MHz with PSRAM unused. Both reserve their native USB and boot pins. Phy and partition layouts are checked per target.

For optional Bluetooth commissioning of the LD2410C, use a separate build directory and append `-DSDKCONFIG_DEFAULTS="sdkconfig.defaults;sdkconfig.commissioning"` before `build`, keeping the selected board's target and an independent SDKCONFIG path. This user-initiated variant writes the radar's Bluetooth setting and reports acknowledgments on UART0. Restore normal bridge firmware before live monitoring. [Hi-Link serial protocol](https://github.com/ncmreynolds/ld2410/blob/main/docs/HLK-LD2410C_protocol.md)

The default bridge leaves its radios unused, blocks while waiting for radar UART data and keeps its native USB serial/JTAG channel separate from UART0 logs. Validate on a direct USB cable before testing [KVM handoff](host-handoff.md).

## Windows

Build the host as in the README and use its executable from PowerShell. Start in an unlocked local session. Use Device Manager to find the Espressif USB Serial/JTAG COM port, close any serial monitor, and choose an unused configuration file path.

```powershell
Copy-Item config.example.conf config.local.conf
.\build\Release\pressense.exe live COM7 config.local.conf
.\build\Release\pressense.exe monitors
```

Run `pressense probe MONITOR_PATH` on demand to query DDC/CI brightness bounds using the exact path from `monitors`. The probe makes no writes. Run it in a separate console outside normal operation because the monitor driver can take time to respond.

Use this OS-idle run to check seated presence, departure and return while no display command is enabled. Follow [display sleep setup](display-controls.md#setup-and-migration) when the sensor is stable. On a one-display Windows desktop, copy the exact path from `monitors` and pass it after `--display`. If Windows reassigns the COM port, select and verify the new port.

| Hotkey | Action |
| --- | --- |
| Ctrl+Alt+F8 | Start or cancel empty-desk calibration |
| Ctrl+Alt+F9 | Pause or resume monitoring and release PresSense display actions |
| Ctrl+Alt+F10 | Validate and reload the profile |
| Ctrl+Alt+F11 | Print current state, reason and threshold margin |
| Ctrl+C in the console | Exit |

Use OS idle during first tuning. In dry run, start calibration and leave the desk within five seconds. After twenty seconds of valid reports, use the suggested thresholds as a starting point. Check that still presence is detected in normal seated positions. Raise or disable channels affected by reflections, traffic, or fans. A connected sensor continuously reporting negative margins can eventually mark the desk away. Use longer absence timing while tuning or while reading motionlessly.

| Setting | Range | Default |
| --- | --- | --- |
| `motion`, `still` | Nine integers 0–100, at least one enabled gate | See example |
| `hysteresis` | 0–30 energy points | 7 |
| `return_ms` | 0–2,000 and less than stale timeout | 80 |
| `absence_ms` | 1,000–3,600,000 | 60,000 |
| `stale_ms` | 200–10,000 | 900 |
| `fade_ms` | 0–10,000 | 1,500 |
| `opacity` | 1–95 percent temporary transition shade | 65 |
| `target` | fixed or distance-based transition intensity | fixed |
| `animation` | instant, linear, ease, crt, spiral, wave, flicker or dissolve | instant (off) |
| `distance_near_gate`, `distance_far_gate` | 0–7 and 1–8, with near below far | 1 and 3 |
| `distance_opacity` | 1–95 percent, no higher than away opacity in distance mode | 35 |
| `distance_debounce_ms` | 0–2,000 | 250 |

See [Display controls](display-controls.md) for distance behavior and monitor capabilities. See [Animation presets](animation-presets.md) for all effects and the local editor.

Profiles accept ASCII key/value lines, blank lines and `#` comments. Use one assignment per setting. An invalid reload retains the last valid profile. A valid reload resets presence and clears any active transition and outstanding display sleep request.

## Build and test the desktop

Install a C++20 compiler, CMake and Rust from the pinned toolchain in `desktop/rust-toolchain.toml`. On Linux, install OpenGL and the X11 or Wayland development and runtime libraries needed by your distribution. From the repo root:

```sh
cmake -S . -B build -DCMAKE_BUILD_TYPE=Release
cmake --build build --config Release
ctest --test-dir build -C Release --output-on-failure
cd desktop
cargo test --locked
cargo build --locked --release
```

On macOS and Linux run `./target/release/pressense-desktop --native ../build/pressense --demo` from `desktop`. On Windows run `.\target\release\pressense-desktop.exe --native ..\build\Release\pressense.exe --demo` from that folder. See the [desktop guide](desktop.md) for live operation and replay testing.
