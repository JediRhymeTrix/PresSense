# PresSense

**Step away and your selected displays dim. Come back and they clear.** PresSense uses a small desk radar over USB to detect presence and run display and idle actions locally on Windows and macOS.

[**Download the private preview**](https://github.com/JediRhymeTrix/PresSense/releases) · [Quick start](#quick-start) · [Compatible hardware](docs/hardware.md) · [Build status](https://github.com/JediRhymeTrix/PresSense/actions/workflows/ci.yml) · [Changelog](CHANGELOG.md)

![PresSense desktop Live Telemetry view with synthetic radar gate values and presence status](docs/media/desktop-replay.png)

*PresSense desktop running its built-in replay. The sensor readings in this screenshot are synthetic.*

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

3. In **Live telemetry**, watch the replay switch between presence and absence. Open **Effects** to preview presets. To use your own hardware, follow [the wiring and firmware setup](docs/hardware.md), select the bridge in **Devices & updates**, and verify its live heartbeat before enabling a display effect. **Restore & pause** immediately clears PresSense effects and stops monitoring.

Use `--portable ./profile` if you want settings beside the extracted app. Portable mode disables login-launch changes. Packages are unsigned and distributed only inside this private repository.

## Make the desk respond to you

| What you want | What PresSense provides |
| --- | --- |
| A less distracting empty desk | Fade selected SDR displays to a configurable shade. Choose fixed or distance-based shading, a preset or your own declarative effect. |
| Different behavior on each screen | Assign displays to groups and override effects per display. PresSense restores each targeted display independently. |
| A calmer animation | Preview effects and adjust intensity, motion and the effect-local black point without changing monitor calibration. |
| Normal OS behavior when you leave | Optionally keep the display or system awake during presence. On Windows, optionally lock after confirmed absence and a grace period. |
| A dashboard you can put away | Keep sensor automation running in the Windows tray or macOS menu bar. Live readings stream into the app only while the Live telemetry view is visible and focused. |

## Platforms and hardware

| Target | Available in the preview | Scope |
| --- | --- | --- |
| Windows x64 | Native desktop, headless agent, tray, portable settings, keep-awake and delayed lock | Experimental monitor-scoped SDR shading |
| macOS Apple silicon | Native desktop, headless agent, menu bar, portable settings and keep-awake | Experimental monitor-scoped SDR shading |
| Linux x64 | Native desktop, replay, effect preview, headless validation | Linux compositor control remains future work |
| ESP32-C3 Super Mini + Hi-Link LD2410C | Default USB bridge image and separate source-only commissioning variant | Check your board and wiring before flashing. The Alienware AW3926QW is the reference setup. |

The preview preserves display and audio topology. It uses a removable shade, and Dell’s built-in OLED care remains under monitor control. Automatic monitor standby, DDC brightness writes, unattended unlock, physical monitor validation and a production update feed are outside this preview. See [display controls](docs/display-controls.md), [presence actions](docs/presence-actions.md) and the [KVM setup](docs/host-handoff.md).

## Privacy and support

Radar processing stays local. Live telemetry uses one volatile sample, with no reading history or external transmission. A USB interruption, stale data, loss of display ownership, or pause cancels display effects. Windows and macOS use independent local profiles. The [hardware guide](docs/hardware.md) covers radar Bluetooth commissioning and KVM handoff.

- [Start here and troubleshoot](docs/START-HERE.md) · [Desktop controls](docs/desktop.md) · [Multiple displays](docs/display-groups.md)
- [Build from source and verify](docs/getting-started.md#build-and-test-the-desktop) · [Architecture](docs/architecture.md) · [Validation and hardware checklist](docs/validation.md)
- [Release process](docs/releases.md) · [Roadmap](docs/roadmap.md) · [Contributing](CONTRIBUTING.md) · [Private security reports](SECURITY.md)
