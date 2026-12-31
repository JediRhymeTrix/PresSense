# HDR format on Windows

PresSense can manage the Windows HDR format preference for supported displays. Choose Dolby Vision or HDR10 manually, or make the choice automatic for individual apps. This does not turn Windows HDR on or off and does not report the format a video is actually using.

1. In **Monitors → HDR format**, select **Check display** and choose a display. Windows HDR must already be on for that display.
2. Turn on **Manage HDR format on this display**. You can select **HDR10** or **Dolby Vision** directly.
3. Under **App rules**, select the format and **Choose running app**. Check the full path if two apps have the same name. You can also browse to the actual executable. A launcher or shortcut can start a different executable. The first enabled matching rule wins. PresSense checks about every five seconds while a managed display and rule are eligible, including when the app is in the background or radar monitoring is paused. A rule stops matching after the last instance exits.
4. A manual change does not turn off app rules. The next matching app or playback change applies automatically. **Follow automation** clears the manual change immediately, if you want to hand control back early.

Changing the Windows preference can briefly blank a display. Turning management off or quitting normally restores the original preference only when the display is still connected, HDR is still active, and the current preference is still the one PresSense set. If Windows cannot confirm that, PresSense leaves it alone.

### Quick Dolby Vision controls

In **Monitors → HDR format**, select a **Quick control display**. With only one managed display, PresSense can select it automatically. With more than one, choose one explicitly. A disconnected or retired choice never silently switches another display.

The Controls dropdown and Windows tray offer **Toggle Dolby Vision** for that one display while HDR format management is on. To use it from other apps, assign a key in **Settings → Keyboard Shortcuts**. Nothing is assigned by default. Each action flips the current Windows preference, even while an app rule is active. The next rule change still applies, even if it requests the format already in use. When the last override ends, PresSense restores the preference it read before taking control. If you change the preference in Windows, PresSense does not undo that change on release. If PresSense cannot verify the preference before the switch, it does not write. If Windows does not confirm the switch afterward, PresSense does not retry or assume what Windows applied; use **Check display** to read it again.

### Experimental playback matching

**Match playback on this display** is off by default. Under **Best-effort Dolby Vision playback (Experimental)**, enable it on each checked, managed display you want PresSense to control. A manual choice lasts until a relevant app or playback change, or until you choose **Follow automation**. A matching app rule takes priority over playback.

Windows Media Foundation players that emit supported Dolby Vision renderer events are detected automatically. You do not need to add a player. **Listening** means the Windows event source is open. Missing events, HDR10, and a running process alone do not trigger Dolby Vision. If Windows denies access or your player uses a different pipeline, use an app rule or choose the format manually. PresSense does not change Windows permissions.

The Dolby Vision plugin can report playback before the first video frame. PresSense responds immediately to its specific initialization and completed output setup messages. If no matching input follows within five seconds, an abandoned startup loses its display assignment. Repeated setup messages do not extend this window.

If playback starts before Windows reports a monitor, eligible selected displays can switch together for up to five seconds. A verified monitor report narrows the change. If a compatible player consistently reports its monitor late, use **Choose supported player executable** to select that exact renderer. This allows a late monitor report followed by a fresh Dolby frame to identify a single display. It cannot make an unsupported player emit events.

Moving a video can transfer the preference to a different selected display. When a single stream ends, PresSense waits five seconds before restoring the prior preference so a new episode can start without another switch. After that delay, new playback must establish its own display assignment. Once a frame arrives, a pause alone does not end the match. When the player closes, its claim ends. If Windows cannot distinguish multiple streams in one process, PresSense may hold the preference until that process exits or you override it. PresSense restores only changes it still owns.

For automation, [the CLI and MCP tools](cli.md) can read cached status without opening displays or sharing app paths, and request an edit for local review. Optional [developer events](developer-events.md) report requested or verified changes without disclosing the display or app identity.

PresSense's independent Rust implementation references [DoviSwitch's DisplayConfig and DolbyVisionPlugin event documentation](https://github.com/sasirven/DoviSwitch/blob/main/docs/how-it-works.md). No DoviSwitch code is bundled or linked.
