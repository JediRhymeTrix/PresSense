# Native desktop

In **Settings → Display**, choose an away action and optionally [pause media when away](presence-actions.md#pause-media-when-away) on Windows or local KDE Plasma Wayland. Windows OLED Protection has its own per-screen settings and app rules.

Choose **Preview notification** for a five-second test with no display, lock or camera action. Use [Settings → Notifications](presence-actions.md#notifications) to choose topics, delivery and warning time. Expand **Advanced** for individual exceptions.

In **Settings → Presence timing**, start with **Absence delay**. Open **Fine-tune detection** for return timing, report timeout and sensitivity. **Radar thresholds** controls individual distances. Valid changes save automatically after a short pause or when you leave the page. If you see **Changes not saved**, fix the highlighted issue or choose **Retry** after resolving a file error. Your last saved settings remain in use if validation fails. If a change fails to save when you close the app, correct the issue or choose **Quit without failed changes**. Active monitoring restarts for display route or radar profile changes, including Effects. Notification edits update without restarting monitoring. In **Devices**, stop monitoring in Tune before changing ports. When the tray says **Monitoring stopped · check Devices**, open PresSense and finish setup or choose your bridge.

PresSense desktop is a Rust app using egui with its OpenGL backend and AccessKit. It starts the existing C++ agent for actual monitoring. Preview and replay use short-lived native subprocesses. The standalone headless agent remains available.

## Build and start

```sh
cmake -S . -B build -DCMAKE_BUILD_TYPE=Release
cmake --build build --config Release
(cd desktop && cargo build --locked --release)
cmake -E copy build/pressense desktop/target/release/
desktop/target/release/pressense-desktop --demo
```

Use the `.exe` suffix on Windows. The Visual Studio generator places the agent under `build/Release`. The desktop app finds the native executable without `--native` when both live in one directory. Rust 1.88.0 is pinned in the desktop directory. Use the same profile and correctly selected display for live tests.

## Operate

- [Camera presence checks and keyboard shortcuts](camera-presence.md) cover optional confirmation, consent, and live pause. [Presence adapter contracts](presence-adapters.md) document source integration.
- [**Tune presence**](desktop-tuning.md) walks through practice, fitting, independent verification and applying a reviewed draft.
- **Overview** shows presence, USB ownership, gate energies and the display status. Only its focused, visible view subscribes. Changing tabs, unfocusing, minimizing, hiding, or closing ends the detailed radar stream. Enabled notification summaries continue independently while live monitoring runs. A new subscription receives a current link snapshot and waits for a fresh valid sample. The pipe carries no serial IDs or persistent samples.
- **Effects** edits the local preset. Opacity, motion reduction, curves, and black point affect the optional pre-sleep SDR transition. New profiles use no transition. The overlay clears before sleep. Preview uses an artificial ramp and preserves display calibration. Distance mode adds near and far gate controls.
- **Devices** discovers supported USB data ports, guides initial setup, and offers redacted local troubleshooting. The USB ID cannot establish the board variant or prove a firmware version. Match the COM number on Windows. With no saved choice, a single detected port is suggested for monitoring, setup and tuning. Choose it in **Devices** or use the validated bridge to remember it. USB wake confirmation requires a specific selection. If the detected port changes, select the bridge again before restarting. **Set up & validate radar** stops monitoring and releases the port. If you’ve scrolled past it, **Back to radar setup** returns to the setup button. For connection checks, use **Doctor · troubleshoot devices**. Expand **Local update feed** only for signed local updates. For running firmware choose **Validate bridge & radar** first. A heartbeat with zero fresh reports means the bridge replied but radar data is missing. Check radar power, common ground, crossed UART and engineering mode. ROM identification is a separate step. First installation follows the [firmware guide](FIRMWARE-START-HERE.md). Establish a fresh radar heartbeat before enabling display sleep.
- **Settings** manages [presence actions](presence-actions.md), sensor thresholds, one monitor, all detected Windows displays or a [display group manifest](display-groups.md), and optional native tray or menu-bar monitoring. **Pause monitoring** suspends actions while keeping the agent available to resume. It can leave a dark screen asleep. To release the port use **Stop monitoring** in Tune. Neither action guarantees illumination or saver dismissal. Use ordinary input and follow OS sign-in prompts. See [display sleep and migration](display-controls.md#setup-and-migration). Login launch is a per-user desktop launch, controlled separately from tray behavior. On Windows it uses HKCU Run. On macOS it uses an Aqua LaunchAgent. Portable mode `--portable DIR` uses that folder and disables OS login changes.
- With Apple silicon accessory approval, an ESP32 LED can light while the serial data port remains unavailable. Approve an accessory after unlocking. PresSense waits for a current report after lock, KVM switch, or re-enumeration. [Apple accessory guidance](https://support.apple.com/102282)

Host sensing continues while its dashboard is hidden. The bridge still uses radar engineering reports because the automation itself needs separate energies per gate. Basic reports lack these values. The dashboard stores one volatile sample, with no history, background chart timers or awaited network checks. See [Hi-Link data modes](https://github.com/ncmreynolds/ld2410/blob/main/docs/HLK-LD2410C_protocol.md) and [the telemetry wire](protocol.md).

In **Monitors**, Windows and macOS can save labeled input targets with optional shortcuts. The tray/menu-bar submenu acts on the same saved targets. See [monitor input setup and AW3926QW Dolby Vision controls](monitor-inputs.md).

## Signed local updates

Supply a trusted Ed25519 public key separately from the feed. Each channel folder contains the exact `manifest.json` bytes, `manifest.sig` with their hex Ed25519 signature, and the artifact. A schema 1 manifest declares channel `app` or `firmware`, semantic version, target, basename, byte size, and SHA-256. Desktop targets use OS-architecture strings such as `macos-aarch64`. Firmware accepts `esp32s3` and `esp32c3` with `"board": "supermini-4m"`. The signed firmware asset is app-only and its ESP image chip, project name and embedded version must agree with the manifest.

App packages can be staged after verification. For a signed firmware candidate, verify the feed in **Devices**, then use **Radar setup** to identify the board and explicitly select **Apply verified signed update**. Setup checks the same physical chip, an older installed version and the existing PresSense factory layout before writing only the app. GitHub prerelease downloads are checksummed separately from signed local feeds. [In-app setup and recovery](FIRMWARE-START-HERE.md)

## Verify

Run CTest, the Rust tests, and the companion self-test:

```sh
ctest --test-dir build --output-on-failure
(cd desktop && cargo test --locked)
desktop/target/release/pressense-desktop --native "$PWD/build/pressense" \
  --portable "$PWD/build/unused-profile" --self-test \
  --pipe-fixture "$PWD/build/pressense_desktop_pipe_fixture"
```

The fixture exercises the actual pipe, silence with no subscriber, a current snapshot after resubscribe, and helper exit on client loss. Measure real idle CPU, RSS, wakeups, USB power and wake latency on the physical hosts before specifying runtime budgets. Report replay checks, cross-builds and hardware validation separately.

On Windows, closing the window with **Keep monitoring in the tray when I close the window** enabled and the tray available frees the settings window’s graphics resources. Monitoring and configured actions keep running. Reopen from the tray to see your settings, or use **Quit** in the tray to stop PresSense.
