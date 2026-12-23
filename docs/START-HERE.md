# PresSense portable preview

Extract the entire archive. Open `pressense-desktop.exe` on Windows or `PresSense.app` in Finder on macOS. To try the built-in demo, open a terminal in the unpacked folder.

| Platform | Try the built-in demo |
| --- | --- |
| Windows x64 (PowerShell) | `.\pressense-desktop.exe --demo` |
| macOS Apple silicon | `./PresSense.app/Contents/MacOS/pressense-desktop --demo` |
| Linux x64 | `./pressense-desktop --demo` |

Both programs accept `--help` and `--version`. Use `pressense doctor [CONFIG]` for offline profile checks.

No sensor is needed for the demo. For live setup, launch the desktop without the demo flag and choose **Devices & updates → Set up & validate radar**. Keep the complete setup folder beside the extracted desktop. See the [board matrix](compatibility.md) and [setup wizard guide](FIRMWARE-START-HERE.md). Try **Effects** for animation previews. In the private UI preview, **Tune presence** opens an integrated workspace from Overview and **Monitors** configures manual input targets. The UI preview archive includes `desktop-tuning.md` and `qa/ui-combined-acceptance.md` for this workflow. In **Settings**, select your display and configure presence actions. **Restore & pause** stops monitoring and releases PresSense display actions. Linux also offers live radar on KDE Plasma Wayland.

Use `--portable ./profile` for a local settings folder and no OS login-launch changes. Otherwise, the app uses the current user's profile. Login launch and background operation are opt-in. Pressing the app window close button hides it only if you opted into background operation.

For live sensing, open **Devices & updates** first. Confirm the bridge offers a USB data port and produces a fresh heartbeat. An illuminated board only proves power. Disconnect any serial monitor that already owns the port. On Apple silicon, reconnect and approve the accessory from an unlocked session. A KVM can disconnect the data port when you switch inputs. Try a direct host USB connection to isolate a KVM problem. Start on a single-display, awake host with direct USB and animations off. Select the display, then confirm the USB wake route in Settings after checking that radar frames continue during OS display sleep. On Windows, use one presence-to-power policy at a time.

These are unsigned, experimental builds. Use the [release page](https://github.com/JediRhymeTrix/PresSense/releases) to verify checksums and the [hardware guide](https://github.com/JediRhymeTrix/PresSense/blob/main/docs/hardware.md) for firmware, wiring, and a first-use checklist.

On macOS, CI archives that include `PresSense.app` support launching from Finder. For the demo, run `./PresSense.app/Contents/MacOS/pressense-desktop --demo`. Camera setup belongs in the signed-in app window. [Camera and shortcut setup](camera-presence.md)

KDE Plasma Wayland users can run `./pressense linux-probe`, then select the stable Espressif bridge port in **Devices & updates**. Direct KWin power is explicitly opt-in. To try the optional USB camera check, use **Settings → Camera presence checks → Find cameras**, select a device and choose **Test camera**. See the [Plasma guide](linux-plasma.md) in the Linux archive.
