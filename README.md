<p align="center"><img width="92" src="docs/media/pressense-mark.svg" alt=""></p>
<h1 align="center">PresSense</h1>
<p align="center"><strong>Let your displays sleep when you leave and wake when you return.</strong></p>
<p align="center">
<a href="https://github.com/JediRhymeTrix/PresSense/actions/workflows/ci.yml"><img alt="CI on main" src="https://github.com/JediRhymeTrix/PresSense/actions/workflows/ci.yml/badge.svg?branch=main"></a>
<a href="docs/desktop.md"><img alt="Native Rust desktop" src="docs/media/native.svg"></a>
<a href="docs/compatibility.md"><img alt="ESP32 USB bridge" src="docs/media/bridge.svg"></a>
</p>
<p align="center"><a href="#quick-start">Try the demo</a> · <a href="docs/START-HERE.md">Set up your desk</a> · <a href="https://github.com/JediRhymeTrix/PresSense/releases">Downloads</a></p>

A USB radar senses movement and stillness at your desk. PresSense processes the readings locally. Choose how long to wait before the displays sleep, preview a transition, or leave power management to your operating system.

Built in Rust to stay lightweight and out of the way, PresSense can keep monitoring from the tray while you work. A local helper handles the radar and display actions. A camera is optional.

You can also [protect an idle OLED screen on Windows](docs/oled.md) without radar or [switch between saved monitor inputs](docs/monitor-inputs.md) on Windows and macOS.

![Illustration of the display staying awake during presence, sleeping after confirmed absence and waking on return](docs/media/presence-loop.svg)

## Quick start

Use the guide bundled with your download for version-specific controls.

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

3. In **Presence overview**, try the built-in replay. Open **Tune presence** to [practice a capture and recover from mistakes](docs/desktop-tuning.md#practice-without-hardware). To set up hardware, launch the app normally and select **Devices → Set up & validate radar**. The wizard identifies your board, prepares its own flashing tools, offers matching firmware and checks the bridge and radar separately. [Setup guide](docs/FIRMWARE-START-HERE.md) · [Board wiring](docs/compatibility.md#wire-and-power-the-radar)

Use `--portable ./profile` if you want settings beside the extracted app. Portable mode disables login-launch changes. Windows and Linux packages are unsigned. The macOS app is signed ad hoc, without Apple Developer ID or notarization.

Optional local camera checks run on Windows 11 x64, macOS, and KDE Plasma Wayland x64. A clear no-person result vetoes radar-triggered display wake until a fresh absence and return. Windows and macOS also support global shortcuts. [Camera and shortcut setup](docs/camera-presence.md)

## Make the desk respond to you

| What you want | What PresSense provides |
| --- | --- |
| A less distracting empty desk | Request display sleep after confirmed absence and request wake on qualifying presence. New profiles start with animations off. |
| Different behavior on each screen | Assign displays to groups and override the optional transitions per display. If an active output is unselected, the OS keeps control of display power. |
| Keep an idle screen dark while you work on another | Set a timer for each screen and pause [Windows OLED protection](docs/oled.md) for specific apps. Choose software Blackout for an eligible screen or dim a verified SDR display. |
| A calmer animation | Preview a short SDR transition and adjust intensity, motion and effect-local black point. The overlay clears before the sleep request. |
| Normal OS behavior when you leave | Optionally keep the display or system awake during presence. Optionally lock Windows or macOS after confirmed absence and a grace period. macOS requires Accessibility permission for the native agent. |
| Switch your monitor between computers | Save labeled targets under **Monitors**, then use the tray/menu bar or your own shortcuts. [Windows DDC/CI and macOS BetterDisplay setup](docs/monitor-inputs.md) |
| A warning before the screen changes | Choose [notifications](#notifications) and preview a countdown without changing display power. |
| Check your setup from a terminal | Run diagnostics with the [PresSense CLI](docs/cli.md) or connect a client to the local MCP server, which defaults to read-only access. |
| A dashboard you can put away | Keep sensor automation running in the Windows tray or macOS menu bar. Live readings stream into the app only while the Overview is visible and focused. |

## Notifications

Choose [what to hear about and how to see it](docs/presence-actions.md#notifications). Set one warning time or customize individual alerts. All alerts start off. Settings save automatically. Try a five-second preview without triggering a display change.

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

- [Desktop workspace and guided tuning](docs/desktop-tuning.md) · [Developer handbook](docs/developer.md)
- [Start here and troubleshoot](docs/START-HERE.md) · [Desktop controls](docs/desktop.md) · [Multiple displays](docs/display-groups.md)
- [Build from source and verify](docs/getting-started.md#build-and-test-the-desktop) · [Architecture](docs/architecture.md) · [Validation and hardware checklist](docs/validation.md)
- [S.UAT](https://github.com/JediRhymeTrix/synthetic-uat) · [How PresSense separates simulated checks from live validation](docs/validation.md)
- [Release process](docs/releases.md) · [Roadmap](docs/roadmap.md) · [Contributing](CONTRIBUTING.md) · [Private security reports](SECURITY.md)
