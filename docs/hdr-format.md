# HDR format on Windows

Choose Dolby Vision or HDR10 for a supported Windows display, either manually or when a specific app runs. PresSense changes the Windows format preference. It leaves the main HDR switch and the monitor’s own [Dolby Vision menu](monitor-inputs.md#dolby-vision) alone. The preference cannot tell you which format a video is actually using.

Windows and the display driver must expose a readable HDR format preference. If **Check display** reports an unsupported or ambiguous display, PresSense leaves it alone.

1. In **Monitors → HDR format**, select **Check display** and choose a display. Windows HDR must already be on for that display.
2. Turn on **Manage HDR format on this display**. You can select **HDR10** or **Dolby Vision** directly.
3. Expand **App rules**. This section opens independently of OLED app rules. Its count includes all saved rules for this display, even disabled ones. Set **New rule format**, then use **Choose running app** or **Choose app executable...**. Check the full path, especially if two apps have the same name. If a launcher starts a different executable, select the app itself.
4. A manual change does not turn off app rules. The next matching app or playback change applies automatically. **Follow automation** clears the manual change immediately, if you want to hand control back early.

The first enabled matching rule wins. Use **Move up** or **Move down** to set priority. PresSense checks about every five seconds while a managed display and rule are eligible, even with the app in the background or radar monitoring paused. A rule stops matching after the last instance exits.

Changing the Windows preference can briefly blank a display. Turning management off or quitting normally restores the original preference only when the display is still connected, HDR is still active, and the current preference is still the one PresSense set. If Windows cannot confirm that, PresSense leaves it alone.

### Quick Dolby Vision controls

[![Windows could not verify the display. Follow automation, HDR10 and Dolby Vision are disabled.](https://jedirhymetrix.github.io/PresSense/media/hdr-format-848a38de8e042715.png)](https://jedirhymetrix.github.io/PresSense/media/hdr-format-848a38de8e042715.png)\
*Windows · 0.2.0-beta.1 · Settings*\
Windows is waiting for a reliable reading. The format controls stay disabled until it can verify the display.

In **Monitors → HDR format**, select a **Quick control display**. With only one managed display, PresSense can select it automatically. With more than one, choose one explicitly. A disconnected or retired choice never silently switches another display.

The Controls dropdown and Windows tray offer **Toggle Dolby Vision** for that one display while HDR format management is on. To use it from other apps, assign a key in **Settings → Keyboard Shortcuts**. Nothing is assigned by default. Each action flips the current Windows preference, even while an app rule is active. The next rule change still applies, even if it requests the format already in use. When the last override ends, PresSense restores the preference it read before taking control. If you change the preference in Windows, PresSense does not undo that change on release. If PresSense cannot verify the preference before the switch, it does not write. If Windows does not confirm the switch afterward, PresSense does not retry or assume what Windows applied. Use **Check display** to read it again.

PresSense rechecks temporary Windows HDR read failures, retains the saved shortcut, and discards shortcut presses received while the display is unverified.

### Experimental playback matching

**Match playback on this display** is off by default. The ordinary Beta.1 Windows ZIP includes this option. The [managed Windows edition](releases.md#beta1-downloads) supports manual choices and app rules on eligible displays and omits playback matching.

Expand **Best-effort Dolby Vision playback (Experimental)** and enable matching on each checked, managed display you want to use. The count shows saved player paths across displays. A count of zero still allows automatic detection. A manual choice lasts until a relevant app or playback change, or until you choose **Follow automation**. A matching app rule takes priority over playback.

Automatic matching needs a Windows Media Foundation player that emits supported DolbyVisionPlugin renderer events and permission to read those Windows events. **Listening for Dolby Vision events from compatible players** means the event source is open. Starting a player alone or playing HDR10 does not trigger Dolby Vision. If Windows denies access or your player uses a different pipeline, use an app rule or choose the format manually. PresSense leaves Windows permissions unchanged.

The Dolby Vision plugin can report playback before the first video frame. PresSense responds immediately to its specific initialization and completed output setup messages. If no matching input follows within five seconds, an abandoned startup loses its display assignment. Repeated setup messages do not extend this window.

If playback starts before Windows reports a monitor, eligible selected displays can switch together for up to five seconds. A verified monitor report narrows the change. If a compatible player consistently reports its monitor late, use **Choose supported player executable...** to select that exact renderer. This allows a late monitor report followed by a fresh Dolby frame to identify a single display. It cannot make an unsupported player emit events.

Moving a video can transfer the preference to a different selected display. When a single stream ends, PresSense waits five seconds before restoring the prior preference so a new episode can start without another switch. After that delay, new playback must establish its own display assignment. Once a frame arrives, a pause alone does not end the match. When the player closes, its claim ends. If Windows cannot distinguish multiple streams in one process, PresSense may hold the preference until that process exits or you override it. PresSense restores only changes it still owns.

For automation, [the CLI and MCP tools](cli.md) can read cached status without opening displays or sharing app paths, and request an edit for local review. Optional [developer events](developer-events.md) report requested or verified changes without disclosing the display or app identity.

PresSense's independent Rust implementation references [DoviSwitch's DisplayConfig and DolbyVisionPlugin event documentation](https://github.com/sasirven/DoviSwitch/blob/main/docs/how-it-works.md). You can use these controls without installing DoviSwitch. No DoviSwitch code is bundled or linked.
