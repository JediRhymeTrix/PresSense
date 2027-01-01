<p align="center"><img width="92" src="docs/media/pressense-mark.svg" alt=""></p>
<h1 align="center">PresSense</h1>
<p align="center"><strong>Give each Windows display its own idle rules. Add local radar to wake your screens when you return.</strong></p>
<p align="center">
<a href="https://github.com/JediRhymeTrix/PresSense/actions/workflows/ci.yml"><img alt="CI on main" src="https://github.com/JediRhymeTrix/PresSense/actions/workflows/ci.yml/badge.svg?branch=main"></a>
<a href="docs/desktop.md"><img alt="Native Rust desktop" src="docs/media/native.svg"></a>
<a href="docs/compatibility.md"><img alt="ESP32 USB bridge" src="docs/media/bridge.svg"></a>
</p>

<p align="center"><a href="https://m8ven.ai/mcp/jedirhymetrix-pressense-9a8g4a?s=readme"><img alt="M8ven Score" src="https://m8ven.ai/badge/mcp/jedirhymetrix-pressense-9a8g4a?v=395a96e884e05a6ec61b3c356600788f"></a></p>

<p align="center"><a href="docs/START-HERE.md#protect-displays-without-a-sensor">Protect displays</a> · <a href="docs/START-HERE.md#add-presence-detection">Add presence detection</a> · <a href="#try-the-presence-demo">Try the demo</a> · <a href="https://github.com/JediRhymeTrix/PresSense/releases/tag/v0.2.0-beta.1">Public Beta 1</a> · <a href="https://jedirhymetrix.github.io/PresSense/">Guides</a></p>

## The companion your OLED deserves

Keep your game in view while your second screen goes dark. On Windows, give each display its own idle timer, then change just one rule when an app comes into focus. Start without a sensor or add a USB radar to detect motion and stillness at your desk. A camera is optional.

Enable the Windows tray or macOS menu bar to keep monitoring when you close the window. The agent processes radar reports locally. [See how much CPU and memory the managed Windows Beta.1 build used in two one-minute checks](docs/validation.md#windows-beta1-monitoring-measurements).

<p align="center"><a href="https://jedirhymetrix.github.io/PresSense/media/overview-dark-60f9f0fe4ab1f427.png"><img src="https://jedirhymetrix.github.io/PresSense/media/overview-framed-9098d07cdb04ffef.png" width="920" alt="PresSense shows Away, monitoring running and a fresh radar update from the local bridge."></a></p>

## Quick start

**Download Beta.1** · [Windows x64](https://github.com/JediRhymeTrix/PresSense/releases/download/v0.2.0-beta.1/PresSense-v0.2.0-beta.1-windows-x64.zip) · [macOS Apple silicon](https://github.com/JediRhymeTrix/PresSense/releases/download/v0.2.0-beta.1/PresSense-v0.2.0-beta.1-macos-arm64.tar.gz) · [Linux x64](https://github.com/JediRhymeTrix/PresSense/releases/download/v0.2.0-beta.1/PresSense-v0.2.0-beta.1-linux-x64.tar.gz) · [Release notes](https://github.com/JediRhymeTrix/PresSense/releases/tag/v0.2.0-beta.1)

[Verify the checksum](docs/releases.md#verify-a-download), extract the entire ordinary archive to a new folder and keep the desktop and agent together. Open **START-HERE.md** for instructions that match the download. Back up your profile before switching builds.

**Moving from managed Alpha.19.1?** Use the [one-time managed Beta installation](docs/releases.md#first-managed-beta-installation). Settings cannot perform this first upgrade. Keep your existing installation intact for rollback.

- **[Protect a screen without radar](docs/START-HERE.md#protect-displays-without-a-sensor)** on Windows. Try software Blackout on one extended display first. Move the pointer back to restore it before clicking.
- **[Set up presence detection](docs/START-HERE.md#add-presence-detection)** with a USB radar. Practice with replay first, then check the live bridge, tune your range and verify the USB route before requesting direct display power.

![Illustration of the display staying awake during presence, sleeping after confirmed absence and waking on return](docs/media/presence-loop.svg)

### Try the presence demo

The replay needs no sensor and has no live display actions. Run the command for your platform from the extracted folder.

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

Choose `--portable ./profile` to store settings beside the extracted app and disable login-launch changes. Ordinary Windows and Linux archives are unsigned. The macOS app uses ad hoc signing without Developer ID or notarization. The [managed Windows update route](docs/releases.md) requires a separate verified installation.

## Make the desk respond to you

| At your desk | What to try |
| --- | --- |
| **Work on one screen, play on another** | In [Windows OLED protection](docs/oled.md), match an app **In front** or while **Running**. Override its delay, activity conditions or method per screen. Choose Blackout or dim a verified SDR display. Protection starts off. |
| **Switch between films and games** | [Choose Dolby Vision or HDR10](docs/hdr-format.md) manually or per app with Windows HDR already on. The ordinary Windows ZIP also includes experimental playback matching. It starts off and needs a compatible Media Foundation player. The managed build supports manual and per-app choices only. The Windows preference alone cannot tell you the actual video format. |
| **Step away during a video** | [Pause supported players on confirmed absence](docs/presence-actions.md#pause-media-when-away) on Windows or Plasma Wayland, even with OS idle. Windows can also resume eligible sessions PresSense paused when you return to an unlocked desktop. Both actions are opt-in. |
| **Keep reading without moving the mouse** | [Keep the display awake](docs/presence-actions.md) during presence. On Windows and macOS, separately choose delayed lock after absence. macOS needs Accessibility permission for the agent. Signing back in stays with the OS. |
| **Choose which displays respond** | Configure [groups](docs/display-groups.md) and preview optional [transitions](docs/animation-presets.md) per screen. New profiles start with animations off. A partial selection leaves display power with the OS. |
| **Share a monitor between computers** | [Name your inputs](docs/monitor-inputs.md) and switch from the tray, menu bar or a shortcut using Windows DDC/CI or macOS BetterDisplay Shortcuts. |
| **Check a detection** | Add [local camera checks](docs/camera-presence.md) on Windows 11 x64, macOS or Plasma Wayland x64. A clear no-person result vetoes that wake attempt. A later fresh eligible return can retry after camera cooldown, but needs a positive person verdict. |
| **Connect your own tools** | Use the [CLI or local MCP](docs/cli.md) with read-only MCP access by default. In supported Windows builds, choose [Developer Events](docs/developer-events.md) readers and outbound webhooks separately. |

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

Developer Events start off. Webhooks send selected events to destinations you configure. Display actions do not wait for delivery. [Share redacted diagnostics](docs/desktop.md#local-diagnostics) creates a local file for up to 60 seconds. Review it before passing on a copy. A reader can retain its copy after sharing ends.

**Pause monitoring** suspends automation and can leave a sleeping screen dark. Use ordinary keyboard or mouse input to wake it and sign in if prompted. Each host uses an independent local profile. The [hardware guide](docs/hardware.md) covers radar Bluetooth commissioning and KVM handoff.

- [Desktop workspace and guided tuning](docs/desktop-tuning.md) · [Developer handbook](docs/developer.md)
- [Start here and troubleshoot](docs/START-HERE.md) · [Desktop controls](docs/desktop.md) · [Multiple displays](docs/display-groups.md)
- [Build from source and verify](docs/getting-started.md#build-and-test-the-desktop) · [Architecture](docs/architecture.md) · [Validation and hardware checklist](docs/validation.md)
- [S.UAT skill from The Skill Gap suite](https://github.com/JediRhymeTrix/the-skill-gap) · [How PresSense separates simulated checks from live validation](docs/validation.md)
- [Release process](docs/releases.md) · [Roadmap](docs/roadmap.md) · [Contributing](CONTRIBUTING.md) · [Private security reports](SECURITY.md)
