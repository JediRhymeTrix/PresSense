<p align="center"><img width="92" src="docs/media/pressense-mark.svg" alt=""></p>
<h1 align="center">PresSense</h1>
<p align="center"><strong>The all-in-one OLED protection toolkit built around local presence detection.</strong></p>
<p align="center">
<a href="https://github.com/JediRhymeTrix/PresSense/actions/workflows/ci.yml"><img alt="CI on main" src="https://github.com/JediRhymeTrix/PresSense/actions/workflows/ci.yml/badge.svg?branch=main"></a>
<a href="docs/desktop.md"><img alt="Native Rust desktop" src="docs/media/native.svg"></a>
<a href="docs/compatibility.md"><img alt="ESP32 USB bridge" src="docs/media/bridge.svg"></a>
</p>
<p align="center"><a href="docs/START-HERE.md#protect-displays-without-a-sensor">Protect displays</a> · <a href="docs/START-HERE.md#add-presence-detection">Add presence detection</a> · <a href="#try-the-presence-demo">Try the demo</a> · <a href="https://github.com/JediRhymeTrix/PresSense/releases">Downloads</a></p>

Darken an idle display without interrupting the screen you're using. Add a USB radar to keep your displays awake while you're there and let them sleep when you leave. The radar can detect movement and stillness, and PresSense processes its readings locally. A camera is optional.

Built in Rust to stay lightweight and out of the way. Keep monitoring from the Windows tray or macOS menu bar while you work.

## Quick start

Use the guide bundled with your download for version-specific controls.

Download your platform's portable archive from [Releases](https://github.com/JediRhymeTrix/PresSense/releases), [verify the checksum](docs/releases.md#verify-a-download) and extract the entire archive. Keep the desktop app and its companion agent together.

| [Protect displays without a sensor](docs/START-HERE.md#protect-displays-without-a-sensor) | [Add presence detection](docs/START-HERE.md#add-presence-detection) |
| --- | --- |
| On Windows, open **Settings → OLED protection**. Choose which screens to darken and set different rules for the apps you use. | Connect a USB radar to let your displays sleep after you leave and wake on your return, on supported setups. |

![Illustration of the display staying awake during presence, sleeping after confirmed absence and waking on return](docs/media/presence-loop.svg)

### Try the presence demo

There's no sensor or live display action in the replay. From the extracted folder:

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

In **Presence overview**, try the built-in replay. Open **Tune presence** to [practice a capture and recover from mistakes](docs/desktop-tuning.md#practice-without-hardware). To set up hardware, launch the app normally and select **Devices → Set up & validate radar**. The wizard identifies your board, prepares its own flashing tools, offers matching firmware and checks the bridge and radar separately. [Setup guide](docs/FIRMWARE-START-HERE.md) · [Board wiring](docs/compatibility.md#wire-and-power-the-radar)

Use `--portable ./profile` if you want settings beside the extracted app. Portable mode disables login-launch changes. Ordinary Windows and Linux archives are unsigned. Eligible Windows builds use a separate signed in-app update path; see [updating PresSense](docs/releases.md). The macOS app is signed ad hoc, without Apple Developer ID or notarization.

Optional local camera checks run on Windows 11 x64, macOS, and KDE Plasma Wayland x64. A clear no-person result vetoes radar-triggered display wake until a fresh absence and return. Windows and macOS also support global shortcuts. [Camera and shortcut setup](docs/camera-presence.md)

## Make the desk respond to you

- **OLED protection that fits the app.** Set different idle behavior for individual Windows displays and tune exceptions per app instead of applying one rule to games, video, and work.
- **Media follows presence, not your display action.** [Pause supported playback while away](docs/presence-actions.md#pause-media-when-away), and optionally resume only playback PresSense paused. Platform and player support vary.
- **HDR that follows the app.** On supported Windows displays, [prefer HDR10 or Dolby Vision](docs/desktop.md#hdr-format-on-windows) while a selected app runs, without changing the main HDR switch. Optional playback matching is experimental and off by default.
- **Automate from your own tools.** Use the [CLI and local MCP](docs/cli.md), or opt into [developer events and webhooks](docs/developer-events.md).

| What you want | What PresSense provides |
| --- | --- |
| A less distracting empty desk | Request display sleep after confirmed absence and request wake on qualifying presence. New profiles start with animations off. |
| Different behavior on each screen | Assign displays to groups and override the optional transitions per display. If an active output is unselected, the OS keeps control of display power. |
| Keep an idle screen dark while you work on another | Customize [Windows OLED protection](docs/oled.md) by screen and app. For example, leave your game screen alone while an idle second screen goes dark. Choose software Blackout for an eligible screen or dim a verified SDR display. |
| A calmer animation | Preview a short SDR transition and adjust intensity, motion and effect-local black point. The overlay clears before the sleep request. |
| Normal OS behavior when you leave | Optionally keep the display or system awake during presence. Optionally lock Windows or macOS after confirmed absence and a grace period. macOS requires Accessibility permission for the native agent. |
| Switch your monitor between computers | Save labeled targets under **Monitors**, then use the tray/menu bar or your own shortcuts. [Windows DDC/CI and macOS BetterDisplay setup](docs/monitor-inputs.md) |
| A warning before the screen changes | Choose [notifications](#notifications) and preview a countdown without changing display power. |
| Check your setup from a terminal | Run diagnostics with the [PresSense CLI](docs/cli.md) or connect a client to the local MCP server, which defaults to read-only access. |
| A dashboard you can put away | Keep sensor automation running in the Windows tray or macOS menu bar. Live readings stream into the app only while the Overview is visible and focused. |

## Notifications

Choose [what to hear about and how to see it](docs/presence-actions.md#notifications). Set one warning time or customize individual alerts. All alerts start off. Settings save automatically. Try a five-second preview without triggering a display change.

## Platforms and hardware

| Target | Available features | Scope |
| --- | --- | --- |
| Windows x64 | Native desktop, headless agent, tray, portable settings, keep-awake and delayed lock | Experimental display-only sleep and wake, capability-gated DDC/CI input switching |
| macOS Apple silicon | Native desktop, headless agent, menu bar, portable settings, keep-awake and opt-in delayed lock | Experimental display-only sleep and wake, input switching via BetterDisplay Shortcuts |
| Linux x64 | Live radar, PowerDevil idle inhibition, and optional V4L2 USB camera checks on KDE Plasma Wayland. Replay and preset preview elsewhere. | KWin DPMS requires explicit opt-in. Tray, global shortcuts and monitor input switching are unavailable. |
| ESP32-S3 Super Mini or ESP32-C3 Super Mini + Hi-Link LD2410C | Separate USB firmware archives with target manifests and guarded ROM identification. S3 comes first in setup. | 4 MiB physical SPI flash and native USB Serial/JTAG. See the [board and enclosure matrix](docs/compatibility.md#choose-your-board). |

PresSense requires all active displays to be selected for direct display power. Partial selections and unverified USB routes leave display timing to OS idle. The host must stay awake to read radar data. Dell’s OLED care and the OS sign-in screen remain under their own controls. Physical display sleep, USB and KVM behavior still require bench validation. See [display controls](docs/display-controls.md), [presence actions](docs/presence-actions.md) and the [KVM setup](docs/host-handoff.md).

Linux setup, runtime dependencies and camera scope are documented in the [Plasma Wayland guide](docs/linux-plasma.md).

## Privacy and support

Radar processing and live telemetry stay on your computer. Keep optional diagnostic exports private. Where Developer Events are available, they are off by default. Optional webhooks send event data to the destinations you choose; display actions do not wait for delivery.

**Pause monitoring** suspends automation and can leave a sleeping screen dark. Use ordinary keyboard or mouse input to wake it and sign in if prompted. Each host uses an independent local profile. The [hardware guide](docs/hardware.md) covers radar Bluetooth commissioning and KVM handoff.

- [Desktop workspace and guided tuning](docs/desktop-tuning.md) · [Developer handbook](docs/developer.md)
- [Start here and troubleshoot](docs/START-HERE.md) · [Desktop controls](docs/desktop.md) · [Multiple displays](docs/display-groups.md)
- [Build from source and verify](docs/getting-started.md#build-and-test-the-desktop) · [Architecture](docs/architecture.md) · [Validation and hardware checklist](docs/validation.md)
- [S.UAT](https://github.com/JediRhymeTrix/synthetic-uat) · [How PresSense separates simulated checks from live validation](docs/validation.md)
- [Release process](docs/releases.md) · [Roadmap](docs/roadmap.md) · [Contributing](CONTRIBUTING.md) · [Private security reports](SECURITY.md)
