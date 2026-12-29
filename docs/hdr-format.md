# HDR format on Windows

PresSense can manage the Windows HDR format preference for supported displays. Choose Dolby Vision or HDR10 manually, or make the choice automatic for individual apps. This does not turn Windows HDR on or off and does not report the format a video is actually using.

1. In **Monitors → HDR format**, select **Check display** and choose a display. Windows HDR must already be on for that display.
2. Turn on **Manage HDR format on this display**. You can select **HDR10** or **Dolby Vision** directly.
3. Under **App rules**, choose the app's executable and its preferred format. The first enabled matching rule wins while the app is running, including in the background. It stops matching when its last instance exits.
4. Choose **Follow automation** to clear a manual override. If another app or Windows Settings changes a preference PresSense was using, PresSense stops managing that display until you resume.

Changing the Windows preference can briefly blank a display. Turning management off or quitting normally restores the original preference only when the display is still connected, HDR is still active, and the current preference is still the one PresSense set. If Windows cannot confirm that, PresSense leaves it alone.

### Quick Dolby Vision controls

In **Monitors → HDR format**, select a **Quick control display**. With only one managed display, PresSense can select it automatically. With more than one, choose one explicitly. A disconnected or retired choice never silently switches another display.

The Controls dropdown and Windows tray offer **Toggle Dolby Vision** for that one display while HDR format management is on. To use it from other apps, assign a key in **Settings → Keyboard Shortcuts**. Nothing is assigned by default. This action reads the Windows preference before switching it and holds the choice as a manual override. Choose **Follow automation** to return control to app rules and playback. If PresSense cannot verify the preference before the switch, it does not write. If Windows does not confirm the switch afterward, PresSense does not retry or assume what Windows applied; use **Check display** to read it again.

### Experimental playback matching

Where **Best-effort Dolby Vision playback (Experimental)** is available, choose supported player executables in Monitors and enable playback matching on each eligible display you want it to manage. It is off by default. If a positive playback event arrives before Windows identifies the playback display, selected displays may briefly switch. If Windows cannot tell which stream ended, Dolby Vision may stay on until you close the player or override it.

Manual choices and per-app rules take precedence. If detection is unavailable or Windows denies access, PresSense does not guess a playback format. Manual choices and app rules are still available on supported Windows displays.

For automation, [the CLI and MCP tools](cli.md) can read cached status without opening displays or sharing app paths, and request an edit for local review. Optional [developer events](developer-events.md) report requested or verified changes without disclosing the display or app identity.

PresSense's independent Rust implementation references [DoviSwitch's DisplayConfig protocol notes](https://github.com/sasirven/DoviSwitch/blob/main/docs/how-it-works.md). No DoviSwitch code is bundled or linked.
