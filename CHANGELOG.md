# Changelog

## v0.2.0-beta.1

[First public beta · features, installation and downloads](https://github.com/JediRhymeTrix/PresSense/releases/tag/v0.2.0-beta.1)

Use per-screen timers and app rules on Windows without a sensor, or connect a USB radar for local presence detection on Windows, macOS and KDE Plasma Wayland. [Practice with replay](docs/START-HERE.md#try-the-presence-demo) before enabling live actions. The [Windows package guide](docs/releases.md#beta1-downloads) explains the differences between ordinary and managed installations.

### Changes since Alpha.19.1

- Keep Windows HDR app rules active after a manual Dolby Vision or HDR10 change. A later matching rule or opted-in playback change can take control again. **Following Windows** is the status for the original preference, while **Follow automation** clears a manual choice. PresSense restores that original preference only while it can verify ownership.
- Recheck temporary Windows HDR read failures while keeping the saved shortcut; discard shortcut presses received while the display was unverified.
- Requalify a rejected Windows display wake request on fresh eligible radar evidence. After an accepted request, require renewed independent Off evidence before retrying if the display remains dark. Retain the existing lock, camera, freshness and request safeguards.
- Clarify independent OLED and HDR app-rule disclosures, show meaningful radar gate names, and count applicable saved HDR rules, including a zero state. Keep settings search and the compact About section.
- Select strictly newer, signed managed Beta updates by their explicit channel and semantic version. The first move from signed Alpha.19.1 to Beta uses the separately verified one-time installation procedure.
- Refresh bundled setup, compatibility, HDR, diagnostics and release guidance for the supported Windows, macOS and KDE Plasma Wayland surfaces. Features and hardware requirements vary by platform.

## v0.2.0-alpha.19.1

- Allow one scoped Windows display wake on a fresh Return after confirmed Away, including OS idle when Windows still reports On or Dim. A late Off after restoring an owned display or shade cannot repeat the request.
- Capture live diagnostics explicitly in Classic Overview. Share a redacted, temporary local snapshot on Windows, macOS or Linux without enabling background collection.
- Let a fresh Windows Off report and new radar readings qualify for wake if an earlier request while closing the screensaver failed.
- On Windows, resume only the same paused media session after an accepted Pause and confirmed return. Repeated timeline notifications no longer cancel Resume.
- Limit automatic Windows wake requests after external display power-off to one per continuous presence, even if Windows repeats power or topology notifications.
- Keep Windows monitoring alive across repeated media requests. When a camera check delays screensaver dismissal, wait for that check and the unlocked desktop before resuming the same paused media within the original return deadline.
- Keep reading radar reports while Windows retires a screensaver at idle. Unrelated Windows settings broadcasts no longer reset a monitoring session.
- Rearm wake when a calibrated radar confirms a new departure while an OS saver is already running. Overview diagnostics now distinguish power evidence, wake requests and desktop checks.
- Clear expired Dolby Vision display assignments before processing queued events. Release an abandoned startup after five seconds without input.
- Detect compatible Dolby Vision playback automatically on opted-in Windows displays. An optional player path can help with late display reports.
- Include Developer Events and experimental Dolby Vision playback matching in the ordinary Windows package. Both start off. Choose a running app by path for HDR rules and see when a manual override takes priority.
- Find a setting by topic and keep the About section compact. PresSense remembers your disclosure choice.
- For this hotfix, use the official release page. Earlier versions cannot discover this dotted tag. A verified managed installation can check for Alpha.20 on the Alpha channel once it is published.

## v0.2.0-alpha.19

- Choose HDR10 or Dolby Vision on supported Windows displays, or set per-app rules that follow running apps in the background. The optional global shortcut, Controls and tray entry switch just the chosen quick-control display.

## v0.2.0-alpha.18

- Allow a separately approved Windows pilot to check the managed Alpha.18 package on an enrolled installation. Downloading the package alone grants no installation authority.

- On Windows, close Settings without stopping monitoring when you keep PresSense in the tray. Reopen Settings from the tray.
- Keep restart and display checks moving while the settings window is closed. A quit request that cannot finish restoring displays tells you what is still running instead of abandoning the restoration.
- Keep console and MCP proposals tied to the open review window. Closing during a check cancels it, so reopening does not carry over an approval.

- Optionally pause supported media on confirmed Away, independent of the display action, on Windows or a verified local KDE Plasma Wayland session. Pause is off by default, and the optional Play/Pause mode can start paused media.

- Check for updates from Settings. On macOS, use your browser to download and compare the release checksum before extracting in Finder. On Linux x64, supported portable builds can download, check the SHA-256 and extract a matching archive into Downloads. Extraction does not replace your current installation.

## v0.2.0-alpha.17

- Keep monitoring from the tray without the hidden window continuously requesting CPU time.
- Set OLED protection on or off by default, customize individual screens by app, or force protection on or off across apps. Desktop, CLI and MCP use the same saved rules and display safeguards.
- Restore each screen only for its selected activity. If you need a way back from every cover, assign the global toggle before testing.
- Check Windows displays in the background on navigation and refresh. A stalled check times out and waits for a manual retry.

## v0.2.0-alpha.16

- Protect individual Windows screens with per-screen timers, optional brightness control, app rules, a tray toggle and reviewed CLI and MCP edits. Protection is off by default.
- Software Blackout also works on identified Advanced Color screens in an extended Windows desktop with at least two active displays. Dimming and brightness controls require verified SDR. Move the pointer before clicking because clicks can pass through the cover.

## v0.2.0-alpha.15

- Query PresSense from the packaged console or a local read-only MCP client. Review optional configuration proposals in the Windows desktop.
- Pause or resume an existing Windows monitor and request a short display idle hold with automatic expiry.
- Review changes to saved timings and devices, restore the last console delay change within the same session and continue guided steps in the desktop. See the [command guide](docs/cli.md) for platform differences and confirmation requirements.

## v0.2.0-alpha.14

- Show larger countdowns and match the selected theme in PresSense banners. Turn off **Match PresSense theme** for neutral colors.

- Save ordinary settings automatically and preview alerts on your chosen channels. Tuning, hardware commands and login registration still require explicit actions.

- Turn off the last notification channel to stop live warnings. Use the desktop and helper from the same package.
- Keep input save errors visible when switching targets and retry a failed Windows banner while its warning is active.
- Choose notification topics, delivery and warning time together. Existing alert rules stay in place. Camera checks can trigger a conditional display warning.
- Find radar setup in Devices, input switching first in Monitors and advanced detection controls under Fine-tune detection.

## v0.2.0-alpha.13

- Capture four postures, review the fit and verify it on a separate recording. Windows learned mode also checks the saved USB wake route.
- Distinguish signal loss from startup, preserve completed samples on retry and show which recordings need repeating after reconnect.
- Review coverage before saving multiple displays. The overview hides live values when unfocused.
- Recognize stable, advertised repeated-byte input reports on Windows while keeping writes limited to one canonical code. Check the physical input mapping before switching.
- Keep the full setup folder with the app. Back up the local profile before changing versions. Hardware behavior depends on the connected display and USB route.

## v0.2.0-alpha.12

- Open monitor input setup directly from an empty tray submenu. Report invalid DDC/CI readbacks alongside advertised codes and keep switching blocked.
- Explain when Test camera is disabled. On Windows, use one burst for both sensitivities and separate cold detector startup from the bounded camera check. Report the timeout phase without saving images or device identifiers.
- Automatic camera deadlines and firmware behavior are unchanged.

## v0.2.0-alpha.11

- Use supported separators in camera privacy instructions and the monitor input label example. The bundled proportional font lacks the right arrow glyph. No firmware update is needed.

## v0.2.0-alpha.10

- Validate running bridges without automatically entering BOOT. Report the last health result in diagnostics.
- Keep Save settings visible, explain simulated disconnects, and preserve shortcuts on rejected settings.
- Add offline doctor and consistent help, version and invalid argument handling to the portable tools.
- Retain the verified-write restart fix from alpha.9. No reflash is needed for desktop improvements.

## v0.2.0-alpha.9

- Fixed the ESP32-S3 restart after successful firmware readback. The ESP32-C3 retains its USB reset sequence.
- If automatic restart fails after verification, Setup keeps the verified result and prompts for a manual RESET. It never retries the write automatically.
- Added memory-only restart and interruption checks for both boards. A healthy alpha.8 bridge can keep running without a firmware update.

## v0.2.0-alpha.8

- Fixed the wizard's Windows serial-open line settings. The confirmed write now uses the successful inspection's automatic or manual ROM entry mode and rechecks the exact USB interface, physical chip, flash geometry and factory state.
- Let the pinned Espressif tool start its RAM loader once on the checked serial handle. Preserve the vendor's flash verification, disable automatic reconnect-and-rewrite, and verify the installed app before rebooting.
- Added redacted stage diagnostics that distinguish ROM entry, loader startup, transfer, and readback. The wizard directs a failed or unverified write back to inspection before radar validation.
- Packaged setup tests run the pinned Espressif write command against synthetic S3 and C3 transports, including a simulated interruption and confirmation that only one write is attempted. Physical USB and flash testing is still pending.

## v0.2.0-alpha.7

- Added a guided desktop setup flow for ESP32-S3 and ESP32-C3. It detects native USB serial, verifies the actual ROM and installed factory app, and makes the matching initial install or app-only update available after explicit confirmation.
- The first setup prepares hash-pinned tooling in the local profile from upstream sources. Verified firmware images are bundled. Windows x64, macOS arm64 and Linux x64 packages exercise the isolated runtime without a user-installed Python or ESP-IDF.
- A new on-demand USB heartbeat distinguishes a working bridge from missing or stale radar reports. Validation does not write to display controls. The wizard can export a detailed redacted setup report.
- The private packages are unsigned. Physical flash, data routing, accessory approvals and radar power/wiring still need bench validation.

## v0.2.0-alpha.6

- Added up to six labeled monitor-input targets. Switch from Settings, the Windows taskbar tray, the macOS menu bar, or an optional global shortcut. Targets run independently of presence automation.
- Windows uses standard DDC/CI only for advertised inputs on the selected monitor. It distinguishes a confirmed input from a request sent before the control link drops.
- macOS uses an Input Source action you configure with BetterDisplay in Shortcuts. KDE Plasma, Dolby Vision and Smart HDR preset control are outside input-switching support in this release.
- The private experimental build includes unsigned desktop packages for Windows x64, macOS arm64 and Linux x64, plus separate S3 and C3 firmware bundles with checksums. AW3926QW input mapping, physical eGPU and KVM behavior, and live BetterDisplay handoff still require bench validation. See the [monitor input guide](https://github.com/JediRhymeTrix/PresSense/blob/v0.2.0-alpha.6/docs/monitor-inputs.md).

## v0.2.0-alpha.5

- Made ESP32-S3 Super Mini the recommended board for new builds. Retained ESP32-C3 compatibility, default GPIO4/5 wiring and the same radar reporting protocol.
- Added separate native USB firmware packages and target manifests for both 4 MiB boards. The installer checks the ROM, geometry, image hashes and installed version before any flash write.
- Added a board chooser, redacted read-only ROM diagnosis and explicitly confirmed updates from a signed local feed.
- Added board-specific wiring, boot recovery and enclosure dimensions to the compatibility matrix. S3 CAD and fit-coupon checks are complete. Physical flashing, radar operation, USB routing and enclosure fit remain experimental.

## v0.2.0-alpha.4

- Added opt-in V4L2 USB camera verification on signed-in KDE Plasma Wayland x64. Choose a camera in Settings and run Test camera before enabling the independent sleep and wake checks.
- Uses the same pinned CPU person detector as Windows in a bounded one-shot worker. The camera closes before inference, and the worker exits after the decision. No capture or model stays active while idle.
- A confirmed no-person result vetoes radar wake. Camera failure follows the documented fallback and ordinary input can wake the display. Experimental KWin display power still requires its separate opt-in and verified USB wake route.
- Private unsigned alpha. The package checks real inference on synthetic frames. Physical webcam consent, exposure, latency, monitor power and KVM behavior remain bench items.

## v0.2.0-alpha.3

- Added live ESP32-C3 radar monitoring on KDE Plasma Wayland for Linux x64 with stable udev device selection and hotplug.
- Added experimental KWin display-only sleep and wake. Direct Linux power is off by default and requires an active local session, all active outputs selected, and a verified USB standby route. Unavailable controls leave displays to OS idle.
- Added Plasma PowerDevil keep-awake while present and released inhibitors on absence. Linux camera inference, direct lock, tray and global shortcuts are outside this alpha.
- Includes the Windows x64 camera backend, cross-platform no-person wake veto, and built-in presence-source and verifier contracts.
- Private unsigned alpha. Physical radar, idle inhibition, webcam consent, display power and KVM behavior remain bench-validation items.

## v0.2.0-alpha.2

- New profiles choose display-only sleep and wake with transitions off. Native commands require every active display to be selected and an explicitly verified sensor port.
- Existing profiles without a power policy fall back to OS idle and retain their settings. The optional SDR transition clears before display sleep.
- Added an opt-in macOS lock delay with Accessibility approval. Wake returns control to the OS sign-in screen.
- Bench-test the AW3926QW, KVM and signed-in desktop sessions before relying on the new power behavior.

## v0.2.0-alpha.1

First private experimental preview of radar-driven display dimming and presence automation.

- Portable native desktop and headless agent for Windows x64, macOS Apple silicon, and Linux x64. Linux currently supports replay, preview and validation.
- Windows and macOS get experimental SDR display shading, selected-display groups and overrides, configurable animation and distance response, and optional keep-awake. Windows also supports delayed lock.
- Live telemetry streams only while its dashboard view is active. Try the built-in replay without a sensor.
- The default ESP32-C3 Super Mini USB bridge package includes the generated flash plan. The separate Bluetooth commissioning variant is built in CI.
- Assets include SHA-256 checksums and a source and build record. Builds are unsigned. Physical display, firmware flashing and KVM behavior remain pending on actual hardware.

See the [platform and hardware scope](README.md#platforms-and-hardware), [setup guide](docs/hardware.md) and [security reporting instructions](SECURITY.md).

## v0.1.999-alpha.1

- Isolated Windows managed-update test baseline. Not a public release.
