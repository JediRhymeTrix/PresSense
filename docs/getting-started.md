# Getting started

## Firmware

Install Espressif ESP-IDF [v5.4.4](https://github.com/espressif/esp-idf/releases/tag/v5.4.4), commit `296b6eab9445fd720e71aecab961e2d3fbca9944`, and use its ESP32-C3 toolchain. Its build tools require Python during development. The device and Windows agent run independently of Python.

Check the labels and regulator layout on your particular Super Mini board. With power disconnected, wire LD2410C TX to GPIO4 and RX to GPIO5 by default. Share ground and use a stable 5 V supply rated above 200 mA for the radar. Power only the radar from that separate supply during first bring-up. The radar serial signal is 3.3 V. GPIO18/19 carry native USB. Avoid reusing the UART0 console pins, flash pins, or boot strapping pins when assigning alternatives in menuconfig.

The LD2410C can ship with Bluetooth on. Commission the module once over UART using firmware built with `CONFIG_PRESSENSE_DISABLE_RADAR_BLUETOOTH=y` under **PresSense bridge** in menuconfig. The build sends the documented disable and restart commands, reports acknowledgements on the ESP32-C3 UART0 console, and forwards no radar reports. Verify that the radar remains undiscoverable after power cycling. Disable the commissioning option, build and flash the normal firmware before running the agent. It enables the volatile radar engineering mode on boot. Consult the [Hi-Link serial protocol](https://github.com/ncmreynolds/ld2410/blob/main/docs/HLK-LD2410C_protocol.md) for wiring and commissioning commands.

For a single-host baseline, connect the ESP32-C3 directly to Windows or to a hub that remains attached to Windows. For an intentional Windows–Mac handoff, pair the upstream USB host with each video input and use the [linked KVM setup](host-handoff.md). The monitor routes those ports to the upstream host assigned to the active video input. A KVM switch to macOS can drop the Windows COM port even if the controller still has power. [Dell AW3926QW User's Guide, USB and KVM configuration](https://dl.dell.com/content/manual37488095-alienware-39-5k-oled-gaming-monitor-aw3926qw-user-s-guide.pdf?language=en-us#page=58)

The connected firmware blocks while waiting for UART input and keeps native USB active. ESP32-C3 USB Serial/JTAG is unavailable in manual light or deep sleep. Treat a USB-preserving low-power profile as a separate measurement target. [Espressif USB Serial/JTAG sleep behavior](https://docs.espressif.com/projects/esp-idf/en/v5.2/esp32c3/api-guides/usb-serial-jtag-console.html)

From the ESP-IDF shell and the repo root, with the USB data cable connected to Windows, substitute the appropriate port.

```sh
idf.py -C firmware set-target esp32c3
idf.py -C firmware menuconfig
idf.py -C firmware build
idf.py -C firmware -p COM7 flash
```

Normal firmware keeps ESP32-C3 Wi-Fi and Bluetooth unused and leaves its UART0 logs separate from the USB data stream. The host requires the USB Serial (CDC) interface visible as a COM port. See [Espressif’s USB Serial/JTAG guide](https://docs.espressif.com/projects/esp-idf/en/v5.4.4/esp32c3/api-guides/usb-serial-jtag-console.html).

## Windows

Build the host as in the README and use its executable from PowerShell. Start in an unlocked local session. Use Device Manager to find the ESP32-C3 COM port, close any serial monitor, and choose an unused configuration file path.

```powershell
Copy-Item config.example.conf config.local.conf
.\build\Release\pressense.exe live COM7 config.local.conf
.\build\Release\pressense.exe monitors
```

Run `pressense probe MONITOR_PATH` on demand to query DDC/CI brightness bounds using the exact path from `monitors`. The probe makes no writes. Run it in a separate console outside normal operation because the monitor driver can take time to respond.

In live dry run, compare the transition reasons while seated, still, walking away, and returning. When ready to try the experimental shade, copy the exact path for the intended SDR output from `monitors` and pass it as a single PowerShell argument after `--overlay`. The overlay requires a distinct, non-cloned output and known SDR mode. A topology change or unplug clears the shade. The host waits for the selected COM port to return. If Windows assigns a different COM number, restart with that number.

| Hotkey | Action |
| --- | --- |
| Ctrl+Alt+F8 | Start or cancel empty-desk calibration |
| Ctrl+Alt+F9 | Pause or resume automatic dimming and immediately clear the shade on pause |
| Ctrl+Alt+F10 | Validate and reload the profile |
| Ctrl+Alt+F11 | Print current state, reason and threshold margin |
| Ctrl+C in the console | Exit |

Keep the shade off during first tuning. In dry run, start calibration and leave the desk within five seconds. After twenty seconds of valid reports, use the suggested thresholds as a starting point. Check that still presence is detected in normal seated positions. Raise or disable channels affected by reflections, traffic, or fans. A connected sensor continuously reporting negative margins can eventually mark the desk away. Use longer absence timing while tuning or while reading motionlessly.

| Setting | Range | Default |
| --- | --- | --- |
| `motion`, `still` | Nine integers 0–100, at least one enabled gate | See example |
| `hysteresis` | 0–30 energy points | 7 |
| `return_ms` | 0–2,000 and less than stale timeout | 80 |
| `absence_ms` | 1,000–3,600,000 | 60,000 |
| `stale_ms` | 200–10,000 | 900 |
| `fade_ms` | 0–10,000 | 1,500 |
| `opacity` | 1–95 percent away shade | 65 |
| `target` | fixed or distance | fixed |
| `animation` | instant, linear, ease, crt, spiral, wave, flicker or dissolve | linear |
| `distance_near_gate`, `distance_far_gate` | 0–7 and 1–8, with near below far | 1 and 3 |
| `distance_opacity` | 1–95 percent, no higher than away opacity in distance mode | 35 |
| `distance_debounce_ms` | 0–2,000 | 250 |

See [Display controls](display-controls.md) for distance behavior and monitor capabilities. See [Animation presets](animation-presets.md) for all effects and the local editor.

Profiles accept ASCII key/value lines, blank lines and `#` comments. Use one assignment per setting. An invalid reload retains the last valid profile. A valid reload resets presence and clears any active shade.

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
