# Get started with PresSense

For terminal use, see [Command line and local MCP](cli.md).

For an ordinary portable download, extract the entire archive. Open `pressense-desktop.exe` on Windows or `PresSense.app` in Finder on macOS. On Linux, run `./pressense-desktop` from the unpacked folder.

## Protect displays without a sensor

On Windows, open **Settings → OLED protection → Find screens**. Add an eligible screen and choose when and how it should darken. Start with an idle screen and software **Blackout**. Use **App rules** to set different behavior for specific apps, such as leaving your game screen untouched while protecting a second screen. [Set up OLED protection](oled.md), including how to restore your screens.

## Add presence detection

Connect your USB radar and open **Devices → Set up & validate radar**. Keep the complete setup folder beside the extracted desktop. See the [board matrix](compatibility.md) and [setup wizard guide](FIRMWARE-START-HERE.md). In **Settings**, choose an absence delay, select your displays and configure what they do when you leave and return. Live radar on Linux requires KDE Plasma Wayland.

Use **Tune presence** from Overview to set your detection range. Expand **Fine-tune detection** only if you need to adjust how PresSense confirms your return or handles missing reports. **Pause monitoring** suspends actions and keeps the radar port open. Choose **Tune → Stop monitoring** to release the port.

## Try the presence demo

No sensor is needed. Open a terminal in the unpacked folder and run:

| Platform | Try the built-in demo |
| --- | --- |
| Windows x64 (PowerShell) | `.\pressense-desktop.exe --demo` |
| macOS Apple silicon | `./PresSense.app/Contents/MacOS/pressense-desktop --demo` |
| Linux x64 | `./pressense-desktop --demo` |

Both programs accept `--help` and `--version`. Use `pressense doctor [CONFIG]` for offline profile checks.

## Find a feature

- **Overview** shows live reports. A single detected port can be selected automatically. To check an existing bridge, keep the radar connected and follow [the validation guide](FIRMWARE-START-HERE.md). Use the separate installation instructions for a blank board or firmware recovery.
- **Tune** offers [guided capture, comparison and independent verification](desktop-tuning.md). Choose a threshold draft or, on Windows, learned posture bands.
- For optional warnings, open **Settings → Notifications** just below **Camera presence checks**. Select a topic under **Notify me about**, choose **Show as** and set **Warn me** for timed alerts. Use **Advanced** for exceptions. Leave **Match PresSense theme** on to follow your app colors. Try **Preview notification** for a five-second sample. Valid edits save automatically. See [notification timing](presence-actions.md#notifications).
- In **Settings**, use **List displays** to check your selection. For multiple Windows screens, choose **Use all detected displays** and review **Display plan**. See [display groups](display-groups.md) for multiple screens and [display controls](display-controls.md) for sleep and screensavers. In **Effects**, choose **Preview effect** to see a transition.
- If monitoring is active, choose **Pause monitoring** before using **Settings → Camera presence checks**. Pause keeps the port open. Choose **Find cameras**, select one and use **Test camera**. See [camera privacy and controls](camera-presence.md).
- In **Monitors**, use **Refresh monitors**, choose one screen and select **Scan inputs (read only)**. Review [monitor input controls](monitor-inputs.md) before choosing a destination.
- In **Settings**, assign shortcuts. Valid bindings register automatically. Under **Background & login**, enable the tray if you want monitoring to continue when you close the window. Use the tray menu to reopen or quit.

Radar processing stays local. In supported Windows builds, Developer Events are off by default. Local event readers do not use the network. If you enable a webhook, PresSense sends event data to its configured destination without delaying your display action for delivery.

Use `--portable ./profile` for a local settings folder and no OS login-launch changes. Otherwise, the app uses the current user's profile. Login launch and background operation are opt-in. Pressing the app window close button hides it only if you opted into background operation.

For live sensing, open **Devices** first. Confirm the bridge offers a USB data port and produces a fresh heartbeat. An illuminated board only proves power. Disconnect any serial monitor that already owns the port. On Apple silicon, reconnect and approve the accessory from an unlocked session. A KVM can disconnect the data port when you switch inputs. Try a direct host USB connection to isolate a KVM problem. Start on a single-display, awake host with direct USB and animations off. Select the display, then confirm the USB wake route in Settings after checking that radar frames continue during OS display sleep. On Windows, use one presence-to-power policy at a time.

Windows and Linux downloads are unsigned. The macOS app uses ad hoc signing without Developer ID or notarization. Use the [release page](https://github.com/JediRhymeTrix/PresSense/releases) to verify checksums and the [hardware guide](hardware.md) for firmware, wiring, and a first-use checklist.

On macOS, CI archives that include `PresSense.app` support launching from Finder. For the demo, run `./PresSense.app/Contents/MacOS/pressense-desktop --demo`. Camera setup belongs in the signed-in app window. [Camera and shortcut setup](camera-presence.md)

KDE Plasma Wayland users can run `./pressense linux-probe`, then select the stable Espressif bridge port in **Devices**. Direct KWin power is explicitly opt-in. To try the optional USB camera check, use **Settings → Camera presence checks → Find cameras**, select a device and choose **Test camera**. See the [Plasma guide](linux-plasma.md) in the Linux archive.
