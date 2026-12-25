# PresSense portable preview

## Virtual workstation for Windows

Open **Controls → Virtual workstation.exe** and **PresSense → pressense-desktop.exe** from the extracted folder. Launch normally to use the virtual devices. The separate built-in demo has fewer controls. This copy keeps settings in Station and simulates devices, desktop actions, shortcuts and login launch. Windows startup settings stay unchanged. The file chooser opens **Station → Files**. For two virtual screens you can use **Dual.groups** or select all detected displays directly.

To change the room while Tune stays focused, enter a hold time in milliseconds before adding each state with **+**. Choose **Run**, then return to Tune during the first step. Allow time for connection and preparation. Under **Desktop**, type the actual shortcut before choosing **Press**. The example is a hint.

Extract the entire archive. Open `pressense-desktop.exe` on Windows or `PresSense.app` in Finder on macOS. To try the built-in demo, open a terminal in the unpacked folder.

| Platform | Try the built-in demo |
| --- | --- |
| Windows x64 (PowerShell) | `.\pressense-desktop.exe --demo` |
| macOS Apple silicon | `./PresSense.app/Contents/MacOS/pressense-desktop --demo` |
| Linux x64 | `./pressense-desktop --demo` |

Both programs accept `--help` and `--version`. Use `pressense doctor [CONFIG]` for offline profile checks.

No sensor is needed for the demo. For live setup, launch the desktop without the demo flag and choose **Devices → Set up & validate radar**. Keep the complete setup folder beside the extracted desktop. See the [board matrix](compatibility.md) and [setup wizard guide](FIRMWARE-START-HERE.md). Try **Effects** for animation previews. In the private UI preview, **Tune presence** opens an integrated workspace from Overview and **Monitors** configures manual input targets. The UI preview archive includes `desktop-tuning.md` and `qa/ui-combined-acceptance.md` for this workflow. In **Settings**, select your display and configure presence actions. **Pause monitoring** suspends actions and keeps the radar port open. Choose **Tune → Stop monitoring** to release the port. Linux also offers live radar on KDE Plasma Wayland.

## Find a feature

- **Overview** shows live reports. A single detected port can be selected automatically. To check an existing bridge, keep the radar connected and follow [the validation guide](FIRMWARE-START-HERE.md). Use the separate installation instructions for a blank board or firmware recovery.
- **Tune** offers [guided capture, comparison and independent verification](desktop-tuning.md). Choose a threshold draft or, on Windows, learned posture bands.
- In **Settings**, use **List displays** to check your selection. For multiple Windows screens, choose **Use all detected displays** and review **Before save**. See [display groups](display-groups.md) for multiple screens and [display controls](display-controls.md) for sleep and screensavers. In **Effects**, choose **Preview effect** to see a transition.
- If monitoring is active, choose **Pause monitoring** before using **Settings → Camera presence checks**. Pause keeps the port open. Choose **Find cameras**, select one and use **Test camera**. See [camera privacy and controls](camera-presence.md).
- In **Monitors**, use **Refresh monitors**, choose one screen and select **Scan inputs (read only)**. Review [monitor input controls](monitor-inputs.md) before saving a destination.
- In **Settings**, assign shortcuts and choose **Save settings**. Under **Background & login**, enable the tray if you want monitoring to continue when you close the window. Use the tray menu to reopen or quit.

Use `--portable ./profile` for a local settings folder and no OS login-launch changes. Otherwise, the app uses the current user's profile. Login launch and background operation are opt-in. Pressing the app window close button hides it only if you opted into background operation.

For live sensing, open **Devices** first. Confirm the bridge offers a USB data port and produces a fresh heartbeat. An illuminated board only proves power. Disconnect any serial monitor that already owns the port. On Apple silicon, reconnect and approve the accessory from an unlocked session. A KVM can disconnect the data port when you switch inputs. Try a direct host USB connection to isolate a KVM problem. Start on a single-display, awake host with direct USB and animations off. Select the display, then confirm the USB wake route in Settings after checking that radar frames continue during OS display sleep. On Windows, use one presence-to-power policy at a time.

These are unsigned, experimental builds. Use the [release page](https://github.com/JediRhymeTrix/PresSense/releases) to verify checksums and the [hardware guide](https://github.com/JediRhymeTrix/PresSense/blob/main/docs/hardware.md) for firmware, wiring, and a first-use checklist.

On macOS, CI archives that include `PresSense.app` support launching from Finder. For the demo, run `./PresSense.app/Contents/MacOS/pressense-desktop --demo`. Camera setup belongs in the signed-in app window. [Camera and shortcut setup](camera-presence.md)

KDE Plasma Wayland users can run `./pressense linux-probe`, then select the stable Espressif bridge port in **Devices**. Direct KWin power is explicitly opt-in. To try the optional USB camera check, use **Settings → Camera presence checks → Find cameras**, select a device and choose **Test camera**. See the [Plasma guide](linux-plasma.md) in the Linux archive.
