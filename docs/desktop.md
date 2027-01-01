# Native desktop

In **Settings**, type a topic in **Find a setting** or open **Sections**. Use the up and down arrows to select a result, Enter to jump and Tab to move to the controls. Escape clears the search. A jump leaves your settings unchanged.

In **Settings → Display**, choose an away display action. On Windows or local KDE Plasma Wayland, you can independently [pause media on confirmed Away](presence-actions.md#pause-media-when-away). On Windows, [OLED protection](oled.md) has its own per-screen settings and app rules.

Choose **Preview notification** for a five-second test with no display, lock or camera action. Use [Settings → Notifications](presence-actions.md#notifications) to choose topics, delivery and warning time. Expand **Advanced** for individual exceptions.

In **Settings → Presence timing**, start with **Absence delay**. Open **Fine-tune detection** for return timing, report timeout and sensitivity. Under **Radar thresholds**, find the gate (0 through 8) and adjust its **Motion** or **Still** threshold. A threshold of zero disables that reading for the gate. Valid changes save automatically after a short pause or when you leave the page. If you see **Changes not saved**, fix the highlighted issue or choose **Retry** after resolving a file error. Your last saved settings remain in use if validation fails. If a change fails to save when you close the app, correct the issue or choose **Quit without failed changes**. Active monitoring restarts for display route or radar profile changes, including Effects. Notification edits update without restarting monitoring. In **Devices**, stop monitoring in Tune before changing ports. When the tray says **Monitoring stopped · check Devices**, open PresSense and finish setup or choose your bridge.

PresSense desktop is a Rust app using egui with its OpenGL backend and AccessKit. It starts the existing C++ agent for actual monitoring. Preview and replay use short-lived native subprocesses. The standalone headless agent remains available.

## Build and start

```sh
cmake -S . -B build -DCMAKE_BUILD_TYPE=Release
cmake --build build --config Release
(cd desktop && cargo build --locked --release)
cmake -E copy build/pressense desktop/target/release/
desktop/target/release/pressense-desktop --demo
```

Use the `.exe` suffix on Windows. The Visual Studio generator places the agent under `build/Release`. The desktop app finds the native executable without `--native` when both live in one directory. Rust 1.88.0 is pinned in the desktop directory. Use the same profile and correctly selected display for live tests. To try Developer Events or experimental Dolby Vision playback matching, use the ordinary Windows package. The plain Cargo build above omits both features.

## Operate

[![The Settings search field contains OLED. The highlighted result is OLED protection, with Blackout and Playback listed beside it.](https://jedirhymetrix.github.io/PresSense/media/settings-search-9e761c58634b622b.png)](https://jedirhymetrix.github.io/PresSense/media/settings-search-9e761c58634b622b.png)\
*Windows · 0.2.0-beta.1 · Settings*\
Type OLED in Find a setting. Select OLED protection or press Enter to jump to the matching controls.

- [Camera presence checks and keyboard shortcuts](camera-presence.md) cover optional confirmation, consent, and live pause. [Presence adapter contracts](presence-adapters.md) document source integration.
- [**Tune presence**](desktop-tuning.md) walks through practice, fitting, independent verification and applying a reviewed draft.
- **Overview** shows presence, USB ownership, gate energies and the display status. Only its focused, visible view subscribes. Changing tabs, unfocusing, minimizing, hiding, or closing ends the detailed radar stream. Enabled notification summaries continue independently while live monitoring runs. A new subscription receives a current link snapshot and waits for a fresh valid sample. The pipe carries no serial IDs or persistent samples.
- **Presence overview** has a **Controls** dropdown in the Presence state card, next to its caption. It contains camera checks, OLED protection, media-away policy, monitor inputs and Quit where supported. Use the separate **Start monitoring**, **Pause monitoring**, or **Resume monitoring** action in the card. If no checked bridge is ready to start, the card points to **Devices** instead. The arrows open the related settings. Registered shortcuts appear beside their actions in **Controls** and in the tooltips of the standalone monitoring buttons. Enabling camera checks does not mean the camera is in use. Select the monitoring status link below the navigation tabs to return to Overview. Last-seen status is not a live reading. Where the card has room, the radar mark follows the qualified gate toward or away on a fixed ray. It shows a gate change without measuring direction or exact distance. Near gates stay near the center. A brief glow highlights the in-between steps as the mark settles onto a new measured gate. It clears without a fresh radar gate.
- In **Settings → Developer Settings**, turn on **Show debugging tools on Overview** to reveal **Local diagnostics**. It is off by default. Showing the tools does not start a radar trace, share a report, or enable Developer Events. Use Overview to [capture or share diagnostics](#local-diagnostics). The visual choice is saved separately from the desktop and native profiles. Ordinary presence controls, status, and radar readings do not depend on this setting.
- **Effects** edits the local preset. Opacity, motion reduction, curves, and black point affect the optional pre-sleep SDR transition. New profiles use no transition. The overlay clears before sleep. Preview uses an artificial ramp and preserves display calibration. Distance mode adds near and far gate controls.
- **Devices** discovers supported USB data ports, guides initial setup, and offers redacted local troubleshooting. The USB ID cannot establish the board variant or prove a firmware version. Match the COM number on Windows. With no saved choice, a single detected port is suggested for monitoring, setup and tuning. Choose it in **Devices** or use the validated bridge to remember it. USB wake confirmation requires a specific selection. If the detected port changes, select the bridge again before restarting. **Set up & validate radar** stops monitoring and releases the port. If you’ve scrolled past it, **Back to radar setup** returns to the setup button. For connection checks, use **Doctor · troubleshoot devices**. Expand **Local update feed** only for signed local updates. For running firmware choose **Validate bridge & radar** first. A heartbeat with zero fresh reports means the bridge replied but radar data is missing. Check radar power, common ground, crossed UART and engineering mode. ROM identification is a separate step. First installation follows the [firmware guide](FIRMWARE-START-HERE.md). Establish a fresh radar heartbeat before enabling display sleep.
- **Settings** manages [presence actions](presence-actions.md), sensor thresholds, one monitor, all detected Windows displays or a [display group manifest](display-groups.md), and optional native tray or menu-bar monitoring. **Pause monitoring** suspends actions while keeping the agent available to resume. It can leave a dark screen asleep. To release the port use **Stop monitoring** in Tune. Neither action guarantees illumination or saver dismissal. Use ordinary input and follow OS sign-in prompts. See [display sleep and migration](display-controls.md#setup-and-migration). Login launch is a per-user desktop launch, controlled separately from tray behavior. On Windows it uses HKCU Run. On macOS it uses an Aqua LaunchAgent. Portable mode `--portable DIR` uses that folder and disables OS login changes.
- With Apple silicon accessory approval, an ESP32 LED can light while the serial data port remains unavailable. Approve an accessory after unlocking. PresSense waits for a current report after lock, KVM switch, or re-enumeration. [Apple accessory guidance](https://support.apple.com/102282)

Host sensing continues while its dashboard is hidden. The bridge still uses radar engineering reports because the automation itself needs separate energies per gate. Basic reports lack these values. Outside an explicit trace, the dashboard keeps one volatile sample and runs no background chart timers or network checks. See [Hi-Link data modes](https://github.com/ncmreynolds/ld2410/blob/main/docs/HLK-LD2410C_protocol.md) and [the telemetry wire](protocol.md).

In **Monitors**, Windows and macOS can save labeled input targets with optional shortcuts. The tray/menu-bar submenu acts on the same saved targets. See [monitor input setup and AW3926QW controls](monitor-inputs.md). To change the Windows preference for Dolby Vision or HDR10, use [HDR format](hdr-format.md).

## Local diagnostics

On Windows, macOS and Linux, open **Settings → Developer Settings** and turn on **Show debugging tools on Overview**. Open **Local diagnostics** in Overview. Showing the controls leaves capture off.

1. To investigate a live issue, start monitoring and choose **Capture diagnostics** just before reproducing it. Keep Overview focused. Capture ends after 15 seconds or 128 radar events, whichever comes first. **Trace radar for 15 seconds** records only the radar trace. Neither action opens the camera, requests a wake or starts playback.
2. Choose **Share redacted diagnostics** to create one local JSON snapshot of up to 8,192 bytes. This works without a capture. It reads available state without starting a device scan, camera test, update check or webhook request. Later events leave the file unchanged.
3. The local file expires after 60 seconds. To end sharing early, choose **Stop sharing** or hide or close the app. PresSense never uploads the file. A local reader can keep a copy. After a crash, a private file on macOS or Linux may remain until startup cleanup.
4. **Stop and clear trace** discards the in-memory trace. Leaving or unfocusing Overview clears it too. Closing **Local diagnostics** clears the combined capture. Turning off debugging ends both types of trace and stops sharing. Clearing a trace leaves an already shared snapshot unchanged.

The [report](protocol.md#shared-diagnostics-schema-2) includes platform, version, app and monitoring health, link freshness, camera check status and available update state. A capture can add radar event types, counts and relative times, plus the latest broad camera result and duration. Windows can also include manual camera timings and exposure counts, wake decisions, media outcomes, HDR and playback matching counts, and Developer Events availability, losses and delivery counts. A missing value can mean the source is unsupported, busy or has no observation. Current state can predate the capture. Treat the first wake reading as context unless you also see a new transition. An update check failure does not establish a rollback.

The file excludes images, audio, person or clear camera verdicts, radar energies, device identifiers, external app names, media titles, paths, addresses, credentials, webhook contents and free-form error text. Diagnostics cannot reconstruct a trace from before capture began. Counts, timing and action categories can still reveal activity. Review the report before passing a copy to anyone.

## HDR format on Windows

On supported Windows displays, [HDR format](hdr-format.md) lets you prefer HDR10 or Dolby Vision without changing the main Windows HDR switch. Ordered per-app rules apply while a process is running, even if its window is not focused. On a configured display, you can also switch manually from Controls, the tray, or the assigned shortcut.

Experimental playback matching is off by default. Enable it on each managed display you want to use. PresSense detects compatible Windows Media Foundation players that emit Dolby Vision events. A player path is optional for late monitor reports. Manual choices and matching app rules take precedence. Selected displays can switch briefly before Windows identifies the playback display. If the end of playback is unclear, Dolby Vision can stay selected until you close the player or override it.

## Check for an app release

Open **Settings → About**. **Current version** is visible immediately. Expand **Updates & more** to see the update controls and contributors. It starts collapsed. PresSense remembers your choice for this profile. Jumping to **About** from search reveals the details for that visit.

Choose **Stable**, **Beta** (includes release candidates) or **Alpha (Experimental)** and select **Check now**. The check looks for newer releases on GitHub. Changing channels never downgrades the app. The ordinary Windows ZIP offers release information and manual downloads.

For an enrolled Windows installation, use the full window to check for a verified update on the eligible channel. The managed launcher accepts only a specific next release. When **Verified update** appears, review the version and package details before choosing **Install and restart**. If the replacement fails before confirming startup, the launcher can restore and reopen the previous version with its profile. If you see only a release listing, follow the [release instructions](releases.md) for your installation.

The **Contributors** row in About credits the people who built PresSense. The repo owner is highlighted, and you can select a name or avatar to open their GitHub profile. The row works offline and never fetches avatars while the app is running.

**Check for updates on launch** is off by default. If you turn it on, PresSense checks once at startup. There is no periodic polling. Open **GitHub Releases** or **Release notes and manual downloads** to review the official release. The separate signed local feed below uses its own channels.

On macOS and Linux, expand **Install a downloaded release manually**. When the release lists a matching archive and `SHA256SUMS`, you can open the download in your browser. Otherwise use the official release page. [Compare the checksum](releases.md#verify-a-download) before opening the archive. On macOS, your build may also offer **Compare files in Downloads**. A matching checksum alone cannot authenticate the publisher or authorize installation. PresSense leaves Mac extraction and installation to you. Copy the installation steps before quitting.

On Linux x64, a portable build with the download helper can offer **Download and extract into Downloads** when a matching archive and checksum are listed. If the option is absent or the helper rejects a newer archive, download from [GitHub Releases](https://github.com/JediRhymeTrix/PresSense/releases) in your browser, [check the checksum](releases.md#verify-a-download) and extract the entire archive into a new folder. Leave the original archive intact. PresSense compares the archive with the SHA-256 published for that release before extracting into a new private folder in Downloads. Use **Open extracted folder** to open that exact folder. This does not install, overwrite or run anything. The official release page remains available for a browser download. If a package manager installed PresSense, update through that manager instead.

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

On Windows, closing the window with **Keep monitoring in the tray when I close the window** enabled and the tray available keeps monitoring and configured actions running. Reopen from the tray to see your settings, or use **Quit** in the tray to stop PresSense.

### Developer Events and webhooks

On supported Windows builds, Developer Settings lets you choose [Developer Events, local readers and webhook destinations](developer-events.md). Developer Events is off by default. Showing debugging tools on Overview leaves it off.
