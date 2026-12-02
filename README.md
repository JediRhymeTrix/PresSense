# PresSense

PresSense dims one Windows or macOS monitor when its desk is empty. The target setup pairs an ESP32-C3 Super Mini and HLK-LD2410C radar over UART, then sends gate energy reports to a native agent over USB Serial/JTAG. The runtime uses local files and I/O and has no application dependencies beyond the operating system.

The first slice includes the ESP32 bridge, Windows and macOS serial dry runs, a deterministic replay, and an opt-in experimental SDR shade with separate fixed or distance-based targets and instant, linear, eased, CRT-style, spiral, wave, flicker, or dissolve animation. Hardware brightness control and standby are pending validation on the Dell Alienware AW3926QW.

## Try the replay

Use CMake 3.25+ and a C++20 compiler. Validation uses CMake 3.31.6, GCC 14.2, and an x64 Windows cross-compiler. For native Windows builds, use Visual Studio 2022 with Desktop development with C++.

```sh
cmake -S . -B build -DCMAKE_BUILD_TYPE=Release
cmake --build build --config Release
ctest --test-dir build -C Release --output-on-failure
./build/pressense replay tests/fixtures/room.replay tests/fixtures/fast.conf --trace-fade
```

With the Visual Studio generator, run `build\Release\pressense.exe` in the last command. The synthetic replay covers a seated still person, noise outside the desk gates, temporary movement, departure, a fading shade, fast return, stale data, pause and USB disconnect.

## Connect and tune

Start with the [hardware and Windows guide](docs/getting-started.md). Live mode starts in dry run. See the [macOS setup](docs/macos.md) and [two-host handoff guide](docs/host-handoff.md) for independent installations. A validated local profile controls per-gate motion and still thresholds, hysteresis, return confirmation, an absence dwell, and the fade. Use the calibration hotkey to get bounded threshold suggestions from an explicitly empty desk. Applying those changes requires editing and reloading the local profile.

| Document | What it covers |
| --- | --- |
| [Animation presets](docs/animation-presets.md) | Local editor, static preview, black point, intensity, and custom timing |
| [Host handoff](docs/host-handoff.md) | KVM routing and exclusive USB ownership |
| [Linux feasibility](docs/linux.md) | Portable tools and compositor paths |
| [Architecture](docs/architecture.md) | Timing, privacy and failure behavior |
| [Protocol](docs/protocol.md) | Radar and USB framing, replay format |
| [Display controls](docs/display-controls.md) | Dimming settings, DDC/CI rollout, and AW3926QW OLED care |
| [Validation](docs/validation.md) | Automated checks and AW3926QW bench procedure |
| [Prior work and notices](docs/prior-work.md) | Sources, licenses and independent implementation |
| [Roadmap](docs/roadmap.md) | Hardware milestones and display control decisions |

PresSense is private pending a licensing decision. See [Contributing](CONTRIBUTING.md) and [Security](SECURITY.md).
