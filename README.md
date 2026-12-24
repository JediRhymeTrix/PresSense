# PresSense

![PresSense radar sweep](docs/media/pressense-mark.svg)

**Step away and your displays can sleep. Come back and they wake.** PresSense uses a USB desk radar to run display and idle actions locally on Windows, macOS, and KDE Plasma Wayland. Display sleep requires every active output to be selected and a verified USB wake route.

[**Published package · v0.2.0-alpha.12**](https://github.com/JediRhymeTrix/PresSense/releases/tag/v0.2.0-alpha.12) · [Quick start](#quick-start) · [Board and platform compatibility](docs/compatibility.md) · [Build status](https://github.com/JediRhymeTrix/PresSense/actions/workflows/ci.yml) · [Changelog](CHANGELOG.md)

![PresSense desktop Live Telemetry view with synthetic radar gate values and presence status](docs/media/desktop-replay.png)

*PresSense desktop running its built-in replay with synthetic readings, recorded in alpha.1.*

Start a new sensor build with the **ESP32-S3 Super Mini** and an **LD2410C**. Use the separate ESP32-C3 image for an existing C3 setup. The desktop supports both through native USB Serial/JTAG.

## Quick start

**Check your build.** The release link above points to alpha.12. This guide describes the candidate. Match the version and **Workspace** prefix in the navigation area to the supplied candidate commit and verify the archive checksum separately. A `local` label cannot identify a commit. Published packages may have different controls.

1. Download the portable archive for your platform from [Releases](https://github.com/JediRhymeTrix/PresSense/releases). Repository access is required. Verify it against `SHA256SUMS` using the [download guide](docs/releases.md#verify-a-download).
2. Extract the entire archive so the desktop app and its companion agent stay in the same folder. Start the no-hardware demo from that folder.

   **Windows x64** (PowerShell)

   ```powershell
   .\pressense-desktop.exe --demo
   ```

   **macOS Apple silicon** (Terminal)

   ```sh
   ./PresSense.app/Contents/MacOS/pressense-desktop --demo
   ```

   **Linux x64** (Terminal)

   ```sh
   ./pressense-desktop --demo
   ```

3. In **Presence overview**, try the built-in replay. Open **Tune presence** to [practice a capture and recover from mistakes](docs/desktop-tuning.md#practice-without-hardware). To set up hardware, launch the app normally and select **Devices & updates → Set up & validate radar**. The wizard identifies your board, prepares its own flashing tools, offers matching firmware and checks the bridge and radar separately. [Setup guide](docs/FIRMWARE-START-HERE.md) · [Board wiring](docs/compatibility.md#wire-and-power-the-radar)

Use `--portable ./profile` if you want settings beside the extracted app. Portable mode disables login-launch changes. Packages are unsigned and distributed only inside this private repository.

Optional local camera checks run on Windows 11 x64, macOS, and KDE Plasma Wayland x64. A clear no-person result vetoes radar-triggered display wake until a fresh absence and return. Windows and macOS also support global shortcuts. [Camera and shortcut setup](docs/camera-presence.md)

## Make the desk respond to you

| What you want | What PresSense provides |
| --- | --- |
| A less distracting empty desk | Request display sleep after confirmed absence and request wake on qualifying presence. New profiles start with animations off. |
| Different behavior on each screen | Assign displays to groups and override the optional transitions per display. If an active output is unselected, the OS keeps control of display power. |
| A calmer animation | Preview a short SDR transition and adjust intensity, motion and effect-local black point. The overlay clears before the sleep request. |
| Normal OS behavior when you leave | Optionally keep the display or system awake during presence. Optionally lock Windows or macOS after confirmed absence and a grace period. macOS requires Accessibility permission for the native agent. |
| Switch your monitor between computers | Save labeled targets under **Monitor tools** in this candidate, then use the tray/menu bar or your own shortcuts. [Windows DDC/CI and macOS BetterDisplay setup](docs/monitor-inputs.md) |
| A dashboard you can put away | Keep sensor automation running in the Windows tray or macOS menu bar. Live readings stream into the app only while the Live telemetry view is visible and focused. |

## Platforms and hardware

| Target | Available in the preview | Scope |
| --- | --- | --- |
| Windows x64 | Native desktop, headless agent, tray, portable settings, keep-awake and delayed lock | Experimental display-only sleep and wake, capability-gated DDC/CI input switching |
| macOS Apple silicon | Native desktop, headless agent, menu bar, portable settings, keep-awake and opt-in delayed lock | Experimental display-only sleep and wake, input switching via BetterDisplay Shortcuts |
| Linux x64 | Live radar, PowerDevil idle inhibition, and optional V4L2 USB camera checks on KDE Plasma Wayland. Replay and preset preview elsewhere. | KWin DPMS requires explicit opt-in. Tray, global shortcuts and monitor input switching are unavailable. |
| ESP32-S3 Super Mini or ESP32-C3 Super Mini + Hi-Link LD2410C | Separate USB firmware archives with target manifests and guarded ROM identification. S3 comes first in setup. | 4 MiB physical SPI flash and native USB Serial/JTAG. See the [board and enclosure matrix](docs/compatibility.md#choose-your-board). |

PresSense requires all active displays to be selected for direct display power. Partial selections and unverified USB routes leave display timing to OS idle. The host must stay awake to read radar data. Dell’s OLED care and the OS sign-in screen remain under their own controls. Physical display sleep, USB and KVM behavior still require bench validation. See [display controls](docs/display-controls.md), [presence actions](docs/presence-actions.md) and the [KVM setup](docs/host-handoff.md).

Linux setup, runtime dependencies and camera scope are documented in the [Plasma Wayland guide](docs/linux-plasma.md).

## Privacy and support

Radar processing stays local. Live telemetry is local. Guided captures and verification use bounded local data. Keep optional exports private. **Pause monitoring** suspends automation and can leave a sleeping screen dark. Use ordinary keyboard or mouse input to wake it and sign in if prompted. Each host uses an independent local profile. The [hardware guide](docs/hardware.md) covers radar Bluetooth commissioning and KVM handoff.

- [Desktop workspace and guided tuning](docs/desktop-tuning.md) · [Combined acceptance matrix](docs/qa/ui-combined-acceptance.md)
- [Start here and troubleshoot](docs/START-HERE.md) · [Desktop controls](docs/desktop.md) · [Multiple displays](docs/display-groups.md)
- [Build from source and verify](docs/getting-started.md#build-and-test-the-desktop) · [Architecture](docs/architecture.md) · [Validation and hardware checklist](docs/validation.md)
- [Release process](docs/releases.md) · [Roadmap](docs/roadmap.md) · [Contributing](CONTRIBUTING.md) · [Private security reports](SECURITY.md)
