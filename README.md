# PresSense

PresSense dims selected displays when you leave your desk and restores them on return. An ESP32-C3 bridges the HLK-LD2410C radar over native USB. Each host keeps its own profiles and controls its own displays. Radar data stays local.

## Quick start

1. Open the desktop app beside its matching native `pressense` executable. Use **Play demo** to explore presence and animation without a radar. Start with `pressense-desktop --demo --portable ./profile` to keep settings beside a portable build.
2. Follow the [hardware and firmware guide](docs/getting-started.md), connect a USB data cable, and select the bridge under **Devices & updates**. Start monitoring with the display fields blank to confirm presence in dry run.
3. Choose one SDR monitor or an explicit [display group](docs/display-groups.md). Tune each target in the local profiles and confirm immediate restore before using automatic dimming.

To build from source:

```sh
cmake -S . -B build -DCMAKE_BUILD_TYPE=Release
cmake --build build --config Release
ctest --test-dir build -C Release --output-on-failure
(cd desktop && cargo build --locked --release)
desktop/target/release/pressense-desktop --native "$PWD/build/pressense" --demo
```

Use CMake 3.25+, a C++20 compiler, and pinned Rust 1.88.0. Visual Studio builds place `pressense.exe` under `build/Release`. The standalone command supports synthetic replay, profile validation, preset preview, display group validation, and native monitoring where supported.

## Platform and hardware status

| Platform or device | Status |
| --- | --- |
| Windows x64 | Native dry run and experimental click-through SDR overlays. Display groups, tray and per-user login launch. |
| macOS Apple silicon | Native dry run and experimental SDR overlays. Separate local install, menu-bar and per-user login launch. KVM and accessory approval need a bench check. |
| Linux X11 and Wayland | Build, replay, profile editing, preset preview and group validation. Live display control is a feasibility track. |
| ESP32-C3 Super Mini + HLK-LD2410C | UART radar bridge with local calibration and USB Serial/JTAG. Flash using the verified board variant and documented ESP-IDF process. |
| Dell Alienware AW3926QW | First planned physical target. Test KVM input routing and SDR mode. Leave OLED care under monitor control. |

The [validation checklist](docs/validation.md) separates automated coverage from monitor, USB power, resume, HDR and audio checks. [Private release documentation](docs/releases.md) describes build verification and artifact scope.

## Documentation

| Guide | Covers |
| --- | --- |
| [Desktop](docs/desktop.md) | Live telemetry, portable mode, diagnostics, signed local update staging |
| [Display groups](docs/display-groups.md) | Identity, group defaults and individual settings |
| [Presence actions](docs/presence-actions.md) | Optional native idle assertions and Windows auto-lock |
| [Animation presets](docs/animation-presets.md) | Opacity, distance, black point and custom effects |
| [Hardware setup](docs/getting-started.md), [macOS](docs/macos.md), [handoff](docs/host-handoff.md) | Wiring, accessory approval, firmware and KVM |
| [Linux feasibility](docs/linux.md) | X11, Wayland, replay and future display backends |
| [Architecture](docs/architecture.md), [decisions](docs/adr), [protocol](docs/protocol.md) | Runtime ownership, lifecycles and data formats |
| [Display controls](docs/display-controls.md), [roadmap](docs/roadmap.md) | SDR and HDR limits, OLED care and upcoming work |
| [Prior work](docs/prior-work.md), [contributing](CONTRIBUTING.md), [security](SECURITY.md) | Provenance, project practices and private reporting |

PresSense is private pending a licensing decision.
