# Get started with PresSense

For a first look, [try the replay](#try-the-presence-demo). To customize an idle Windows display, start without hardware. For presence-based actions, [connect a USB radar](#add-presence-detection).

For [Beta.1 downloads](releases.md#beta1-downloads), choose the ordinary archive for your platform unless you already use the managed Windows installation process. If you use managed Alpha.19.1, follow the [first managed Beta installation](releases.md#first-managed-beta-installation) before opening the new build.

For an ordinary download, [verify the archive](releases.md#verify-a-download) and extract the entire folder. Keep the agent beside the desktop. Open `pressense-desktop.exe` on Windows or `PresSense.app` in Finder on macOS. On Linux run `./pressense-desktop` from the unpacked folder. A managed Windows installation uses its own launcher and [update procedure](releases.md).

In **Settings**, use **Find a setting** or **Sections** to jump to a topic. Search changes no settings. To check your version, look under **About** at the top of Settings. Expand **Updates & more** to see update details. See [desktop controls](desktop.md) or [command line and local MCP](cli.md).

## Protect displays without a sensor

1. On Windows, leave protection off while you find displays. Open **Settings → OLED protection → Find screens**. Choose **Add** beside the display you want to protect.
2. Start with one extended screen and software **Blackout**. Use **Pointer is here** as the only activity condition for this test. Check the delay, select **Follow app rules** and check **Protect by default**. Move to the other display and wait for the timer. Return the pointer to the dark screen before clicking. Clicks can reach the app underneath.
3. Expand **App rules** to set an exception. For example, keep the game screen visible and adjust just the second screen’s delay. See [activity conditions, rules and recovery](oled.md). For Windows HDR preferences, see [Dolby Vision and HDR10](hdr-format.md).

## Add presence detection

Connect your USB radar and open **Devices → Set up & validate radar**. Keep the complete setup folder beside the extracted desktop. See the [board matrix](compatibility.md) and [setup wizard guide](FIRMWARE-START-HERE.md). In **Settings**, choose an absence delay, select your displays and configure what they do when you leave and return. Live radar on Linux requires KDE Plasma Wayland.

In **Overview**, start monitoring and check that reports are fresh. Use **Tune presence** to set your detection range. Expand **Fine-tune detection** only if you need to adjust how PresSense confirms your return or handles missing reports. **Pause monitoring** suspends presence actions and keeps the radar port open. It can leave the screen dark. Use ordinary input and follow any sign-in prompt. Choose **Tune → Stop monitoring** to release the port.

[![The light Overview shows Away, a fresh live radar update and the Tune presence button.](https://jedirhymetrix.github.io/PresSense/media/overview-light-7bb8c299050a6bc5.png)](https://jedirhymetrix.github.io/PresSense/media/overview-light-7bb8c299050a6bc5.png)\
*Windows · 0.2.0-beta.1 · Live radar*\
In this live view the local bridge reported 89 ms ago. Choose Tune presence to set the range.

## Try the presence demo

Open a terminal in the unpacked folder. The built-in replay needs no sensor. It cannot demonstrate physical sleep or wake.

| Platform | Try the built-in demo |
| --- | --- |
| Windows x64 (PowerShell) | `.\pressense-desktop.exe --demo` |
| macOS Apple silicon | `./PresSense.app/Contents/MacOS/pressense-desktop --demo` |
| Linux x64 | `./pressense-desktop --demo` |

In **Presence overview**, watch the simulated readings and try [a practice capture](desktop-tuning.md#practice-without-hardware). Quit and start normally before connecting live hardware.

Both programs accept `--help` and `--version`. Use `pressense doctor [CONFIG]` for offline profile checks.

## Find a feature

For resource use, see the [Windows Beta.1 monitoring measurements](validation.md#windows-beta1-monitoring-measurements). It covers the regular managed build on one machine.

These paths describe the full desktop. Some features depend on the platform and build.

- [Pause supported playback](presence-actions.md#pause-media-when-away) independently of your display policy. Windows also offers optional Resume for eligible sessions. Both start off.
- [Local diagnostics](desktop.md#local-diagnostics) and [Developer Events](developer-events.md) use separate controls. Showing debugging tools starts neither a capture nor a share.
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

Ordinary Windows and Linux archives are unsigned. The macOS app uses ad hoc signing without Developer ID or notarization. Use the [release page](https://github.com/JediRhymeTrix/PresSense/releases) to verify checksums and the [hardware guide](hardware.md) for firmware, wiring, and a first-use checklist.

On macOS, CI archives that include `PresSense.app` support launching from Finder. For the demo, run `./PresSense.app/Contents/MacOS/pressense-desktop --demo`. Camera setup belongs in the signed-in app window. [Camera and shortcut setup](camera-presence.md)

KDE Plasma Wayland users can run `./pressense linux-probe`, then select the stable Espressif bridge port in **Devices**. Direct KWin power is explicitly opt-in. To try the optional USB camera check, use **Settings → Camera presence checks → Find cameras**, select a device and choose **Test camera**. See the [Plasma guide](linux-plasma.md) in the Linux archive.
