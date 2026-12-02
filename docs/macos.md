# macOS setup

Build with the Apple Command Line Tools or Xcode and CMake 3.25 or newer. The native host targets macOS 12 or newer and should be built for the machine running it. No package manager, driver daemon, monitor-control utility, or administrator account is needed to run PresSense. Some Mac USB security settings require the user to allow a newly connected accessory.

```sh
cmake -S . -B build -DCMAKE_BUILD_TYPE=Release -DCMAKE_OSX_DEPLOYMENT_TARGET=12.0
cmake --build build --parallel
ctest --test-dir build --output-on-failure
cmake --install build --prefix "$HOME/.local"

profile="$HOME/Library/Application Support/PresSense/profile.conf"
mkdir -p "$(dirname "$profile")"
cp -n config.example.conf "$profile"
"$HOME/.local/bin/pressense" live auto "$profile"
```

Start in dry run from your interactive login session. If discovery cannot uniquely identify the bridge, replace `auto` with the exact `/dev/cu.usbmodem…` entry. Close serial monitors first. The PresSense menu bar item provides pause, reload, open profile in the editor, and quit. Use the [preset editor](animation-presets.md) to choose and preview custom effects.

For an experimental overlay, turn off HDR for the target display in System Settings. Run `pressense monitors`, copy the desired active display UUID, and add `--overlay UUID` when starting the agent. The app uses a click-through AppKit window scoped to that display. macOS active EDR headroom checks are conservative and do not establish the HDR toggle state. Keep dry run for HDR, mirrored or unsupported modes. The universal CLI and serial path are testable independently of AppKit. Native compilation, session transitions, accessory permissions, and overlays still require a Mac.
