# Monitor inputs and AW3926QW Dolby Vision

PresSense can save up to six named input targets on each host. Each target is one monitor and one destination. These actions run only when you select a saved target or press its assigned shortcut. Display groups and radar events do not invoke them.

| Platform | Input backend | What the result means |
| --- | --- | --- |
| Windows x64 | Native DDC/CI on one exact active monitor, with advertised MCCS VCP `0x60` values | Current input read back, new input read back, or request sent without confirmation |
| macOS Apple silicon | A user-configured BetterDisplay **Input Source** action in macOS Shortcuts | The action completed. Check the selected input on the monitor. |
| KDE Plasma Wayland | Input switching unavailable in this build | KWin DPMS controls display power. It does not select physical video connectors. |

## Configure PresSense

Open **Monitors** to set up manual switching. For refresh rate details, expand **Display timing** below the input controls. On Windows, **Read configured refresh** reports the configured mode. It cannot measure the panel’s live refresh rate.

With no saved targets, choose **Switch monitor input > Set up monitor inputs...** in the tray or menu bar. Only saved, labeled targets provide switch actions. No shortcut is required.

Windows reports the full [VCP input value](https://learn.microsoft.com/en-us/windows/win32/api/lowlevelmonitorconfigurationapi/nf-lowlevelmonitorconfigurationapi-getvcpfeatureandvcpfeaturereply). For input selection only, PresSense also recognizes doubled bytes for 0F, 11, 12 and 1B when two reads agree exactly and the monitor advertises that code. For example, a stable 0x0F0F appears as 0F with the raw reading alongside it. Select only a two-digit destination. The reading does not prove which physical socket a code selects.

Missing, zero, unadvertised, conflicting or unsupported wide readings block switching. Check the active input on the monitor and scan again. Use the joystick if the problem persists. A switch sends at most one ordinary two-digit code. If the result is unconfirmed, check the monitor before trying again.

1. In **Monitors**, choose a target slot. On Windows select **Refresh monitors**, choose your monitor, then **Scan inputs (read only)**. On macOS select **Refresh Shortcuts**.
2. Choose a destination. Verify the suggested label against the physical connection and edit it if needed. Existing custom labels are preserved.
3. Optionally select **Record shortcut**, press a combination and check the draft. Esc cancels. Shift+Tab and modified punctuation such as Ctrl+Backtick are available where the platform can register them. A saved Shift+Tab acts globally. Windows resolves punctuation using the active layout when registering. Restart PresSense after changing layouts to resolve the bindings again. macOS punctuation uses ANSI key positions. PresSense checks for unsupported, reserved or occupied bindings before saving automatically.
4. Wait for **Saving…** to clear and resolve any error. Try **Switch to saved input** first. With the tray or menu bar enabled, you can then select the same label under **Switch monitor input**. Clearing the label disables the target and its binding automatically. If an edit fails, correct it, choose **Retry input changes** or use **Restore saved inputs** to revert pending edits.

### Cycle inputs on Windows

Under **Settings > Keyboard Shortcuts**, select **Configure monitor input shortcuts** to reach **Monitor inputs**. Give at least two labeled targets the same detected monitor and distinct verified input codes. Use target numbers to set the order. Record **Cycle inputs (global shortcut)** on one of them, then review the order shown. Valid changes save automatically. This shortcut is shared across all labeled targets on that monitor. Clear the cycle shortcut before removing either of the last two targets. If validation fails, the previous global shortcut stays active. Recheck the shortcut after removing or moving a target.

Each press advances one step, wrapping from the last target to the first. PresSense checks every code against the current capabilities and requires two matching current readings within the saved order. If the host loses the display after a switch, it cannot cycle back through an unavailable route. Use the monitor controls in that case. Presses during an active request or within 700 ms of the previous request are ignored. Physical handoff time depends on the monitor and source. macOS supports direct actions only because the Shortcuts backend cannot confirm the current input.

The configuration lives in `monitor-inputs.json` beside each host's desktop profile, including portable mode. A tray or hotkey action always uses the saved target. PresSense does not watch inputs in the background and does not automatically retry a switch.

### Windows via DDC/CI

On the AW3926QW, check **OSD → Others → DDC/CI**. Select **Refresh monitors**, choose the display by model and Windows display number, then select **Scan inputs (read only)** to read the current value and the advertised two-digit hex values. PresSense requires an active, unambiguous, non-cloned route to one physical monitor. If the GPU, dock, cable, firmware or display fails this check, use the joystick. A standard VCP number does not guarantee an AW3926QW port mapping.

Labels are suggestions from advertised codes. USB-C (1B) is a vendor convention. A list can still be available while switching is blocked. No monitor or destination is chosen automatically.

Determine the mapping by selecting each already connected input manually on the monitor, then reading that input from the host currently driving it. Verify the value is advertised from the source route PresSense will use too. Record the monitor firmware, active input, host/adapter and value. Avoid trying a series of guessed codes.

The packaged native agent exposes these same guarded commands. The first command is read-only. The other commands can change inputs. Use them only with verified codes when you intend to switch.

```powershell
.\pressense.exe monitor-inputs 'MONITOR_PATH'
.\pressense.exe monitor-input 'MONITOR_PATH' 'VERIFIED_HEX'
.\pressense.exe monitor-cycle 'MONITOR_PATH' 'FIRST_HEX,SECOND_HEX'
```

The agent reads the current input before sending one write. If the active connection disappears or readback disagrees, the app says the request was sent without confirmation. Keep the joystick available. [Microsoft monitor configuration APIs](https://learn.microsoft.com/en-us/windows/win32/api/lowlevelmonitorconfigurationapi/)

### macOS via BetterDisplay

In macOS **Shortcuts**, create one shortcut containing only a BetterDisplay **Input Source** action. Select the exact connected monitor, controller and previously verified input. Use a unique name such as **AW3926QW to DP**. Test the action manually in Shortcuts while you can reach the monitor joystick, then select its name in PresSense. BetterDisplay must be running and the route must support its selected controller. Follow any standard BetterDisplay or Shortcuts consent prompts during this setup.

PresSense uses Apple's local `shortcuts list` and `shortcuts run` commands. It checks for one exact name before invoking it. The read-only check verifies the name. The monitor and input are established by the action in Shortcuts. Review both if you edit or recreate that action. PresSense does not install BetterDisplay or require a local HTTP server. [BetterDisplay Input Source actions](https://betterdisplay.pro/guide/integration/shortcuts/) · [BetterDisplay switching between Mac and PC](https://betterdisplay.pro/guide/tutorials/switch-mac-and-pc-inputs/) · [Apple Shortcuts CLI](https://support.apple.com/guide/shortcuts-mac/run-shortcuts-from-the-command-line-apd455c82f02/mac)

## AW3926QW KVM bench checklist

1. Confirm you can recover with **joystick → Input Source**. Connect the awake Mac to **USB-C 90W** and the awake Windows PC/eGPU to **DP**. Add HDMI only if a live source is attached. Leave PIP/PBP disabled for this check and verify the KVM upstream assignment for each input.
2. Start with presence monitoring paused and validate the DDC/CI or BetterDisplay route read-only from each host. Confirm the target directly on the monitor while using the app's button, then the tray/menu-bar item, then the global shortcut.
3. Test both directions from the currently active host. The previous host can immediately lose video control and KVM USB data. If PresSense cannot confirm an input after handoff, check the monitor before issuing another request. Switch from the new host or use the joystick if necessary.
4. Resume monitoring and repeat with the real USB route. Verify that the original host releases local presence/display ownership when it loses the device or display and the new host waits for fresh radar data. Repeat with another display connected, check that it remains on its original input, and check manual recovery with the radar unplugged. See [host handoff](host-handoff.md). Physical AW3926QW, eGPU, and dock behavior require bench validation.

## Dolby Vision

For the monitor itself, use **joystick → Display → Dolby Vision**. Dell documents this option as enabled by default. On Windows, Dell also documents **Alienware Command Center → Dolby → Launch** to open Dolby Settings. On a certified Windows display the OS separately offers **Settings → System → Display → HDR → Use Dolby Vision mode**, when available. Use the joystick if you want to change the monitor directly.

Dell documents those user-facing controls. We did not find a public programmable toggle for the AW3926QW or a supported OS API for that specific setting. PresSense can toggle the supported **Windows HDR format preference** through Monitors, optional shortcut, Controls, or the Windows tray. It does not change the monitor's own Dolby Vision setting, Windows **Use HDR**, BetterDisplay **Toggle HDR Mode**, AlienVision, or Smart HDR presets.

[AW3926QW user guide, p. 55](https://assets.tlecdn.net/SAFETY_WARNING_NOTES/5/1950895/1950895_manual.pdf#page=55) · [Dell Dolby Settings instructions, p. 79](https://assets.tlecdn.net/SAFETY_WARNING_NOTES/5/1950895/1950895_manual.pdf#page=79) · [Microsoft Dolby Vision settings](https://support.microsoft.com/en-us/windows/hardware/display-graphics/hdr-settings-in-windows)

To change the Windows HDR format preference rather than the input source, see [HDR format](hdr-format.md).
