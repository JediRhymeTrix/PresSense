# PresSense

**Step away and your displays can sleep. Come back and they wake.** PresSense uses a USB desk radar to run display and idle actions locally on Windows and macOS. Display sleep requires every active output to be selected and a verified USB wake route.

[**Download the private preview**](https://github.com/JediRhymeTrix/PresSense/releases) · [Quick start](#quick-start) · [Compatible hardware](docs/hardware.md) · [Build status](https://github.com/JediRhymeTrix/PresSense/actions/workflows/ci.yml) · [Changelog](CHANGELOG.md)

![PresSense desktop Live Telemetry view with synthetic radar gate values and presence status](docs/media/desktop-replay.png)

*PresSense desktop running its built-in replay with synthetic readings, recorded in alpha.1.*

The instructions below describe the sleep-first build on `main`. The tagged alpha.1 predates it.

## Quick start

1. Download the portable archive for your platform from [Releases](https://github.com/JediRhymeTrix/PresSense/releases). Repository access is required. Verify it against `SHA256SUMS` using the [download guide](docs/releases.md#verify-a-download).
2. Extract the entire archive so the desktop app and its companion agent stay in the same folder. Start the no-hardware demo from that folder.

   **Windows x64** (PowerShell)

   ```powershell
   .\pressense-desktop.exe --demo
   ```

   **macOS Apple silicon or Linux x64** (Terminal)

   ```sh
   ./pressense-desktop --demo
   ```

3. In **Live telemetry**, watch the replay switch between presence and absence. Open **Effects** to preview presets. To use your own hardware, follow [the wiring and firmware setup](docs/hardware.md), select the bridge in **Devices & updates**, and verify its live heartbeat, and follow the [display sleep setup](docs/display-controls.md#setup-and-migration). **Restore & pause** immediately clears PresSense effects and stops monitoring.

Use `--portable ./profile` if you want settings beside the extracted app. Portable mode disables login-launch changes. Packages are unsigned and distributed only inside this private repository.

Opt-in camera presence checks and global shortcuts are available on Windows 11 x64 and macOS in development builds. A clear no-person result vetoes radar-triggered display wake until a fresh absence and return. [Camera and shortcut setup](docs/camera-presence.md)

## Make the desk respond to you

| What you want | What PresSense provides |
| --- | --- |
| A less distracting empty desk | Request display sleep after confirmed absence and wake on the first qualifying return signal. New profiles start with animations off. |
| Different behavior on each screen | Assign displays to groups and override the optional transitions per display. If an active output is unselected, the OS keeps control of display power. |
| A calmer animation | Preview a short SDR transition and adjust intensity, motion and effect-local black point. The overlay clears before the sleep request. |
| Normal OS behavior when you leave | Optionally keep the display or system awake during presence. Optionally lock Windows or macOS after confirmed absence and a grace period. macOS requires Accessibility permission for the native agent. |
| A dashboard you can put away | Keep sensor automation running in the Windows tray or macOS menu bar. Live readings stream into the app only while the Live telemetry view is visible and focused. |

## Platforms and hardware

| Target | Available in the preview | Scope |
| --- | --- | --- |
| Windows x64 | Native desktop, headless agent, tray, portable settings, keep-awake and delayed lock | Experimental display-only sleep and wake |
| macOS Apple silicon | Native desktop, headless agent, menu bar, portable settings, keep-awake and opt-in delayed lock | Experimental display-only sleep and wake |
| Linux x64 | Live radar and PowerDevil idle inhibition on KDE Plasma Wayland. Replay, preset preview and validation elsewhere. | KWin DPMS behind explicit opt-in. Camera, tray and global shortcuts are outside this alpha. |
| ESP32-C3 Super Mini + Hi-Link LD2410C | Default USB bridge image and separate source-only commissioning variant | Check your board and wiring before flashing. The Alienware AW3926QW is the reference setup. |

PresSense uses session-wide display commands, with OS idle as the fallback for partial selections or an unverified route. The host must stay awake to read radar data. Dell’s OLED care and the OS sign-in screen remain under their own controls. Physical display sleep, USB and KVM behavior still require bench validation. See [display controls](docs/display-controls.md), [presence actions](docs/presence-actions.md) and the [KVM setup](docs/host-handoff.md).

Linux setup, runtime dependencies and camera scope are documented in the [Plasma Wayland guide](docs/linux-plasma.md).

## Privacy and support

Radar processing stays local. Live telemetry uses one volatile sample, with no reading history or external transmission. A USB interruption, stale data, loss of ownership, or pause clears a transition and requests wake if PresSense put the displays to sleep. Windows and macOS use independent local profiles. The [hardware guide](docs/hardware.md) covers radar Bluetooth commissioning and KVM handoff.

- [Start here and troubleshoot](docs/START-HERE.md) · [Desktop controls](docs/desktop.md) · [Multiple displays](docs/display-groups.md)
- [Build from source and verify](docs/getting-started.md#build-and-test-the-desktop) · [Architecture](docs/architecture.md) · [Validation and hardware checklist](docs/validation.md)
- [Release process](docs/releases.md) · [Roadmap](docs/roadmap.md) · [Contributing](CONTRIBUTING.md) · [Private security reports](SECURITY.md)
