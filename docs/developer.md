# Developer handbook

[Control flow](flows.md) · [Decisions](adr/0003-input-readback.md) · [Research](research.md) · [Release procedure](releases.md) · [Roadmap](roadmap.md)

## Prepare a checkout

Use Git, CMake, a C++20 compiler, Python 3.11 or later for host tools, and rustup. Run Cargo inside `desktop` to select Rust 1.88.0 from the repository toolchain file. Keep Cargo.lock. Use an isolated Python environment for documentation dependencies. Firmware builds use their own ESP-IDF Python environment.

| Host | Setup before the common build |
|---|---|
| Windows x64 | Visual Studio 2022 Desktop development with C++, Windows SDK and PowerShell 7. Run `./.github/scripts/stage-windows-camera.ps1 build/camera-deps` and `cmake -S . -B build -A x64 "-DPRESSENSE_CAMERA_DEPS=$PWD/build/camera-deps"` in PowerShell. |
| Apple silicon | Install Xcode command line tools and CMake. Configure with `cmake -S . -B build -DCMAKE_BUILD_TYPE=Release -DCMAKE_OSX_DEPLOYMENT_TARGET=12.0`. The macOS package script bundles the two executables and applies an ad hoc signature. |
| Ubuntu 24.04 x64 | Install build-essential, cmake, pkg-config, libwayland-dev, libwayland-bin, libsystemd-dev, libudev-dev, libssl-dev and plasma-wayland-protocols. Run `bash .github/scripts/stage-linux-camera.sh build/camera-deps` and `cmake -S . -B build -DCMAKE_BUILD_TYPE=Release "-DPRESSENSE_CAMERA_DEPS=$PWD/build/camera-deps"`. See [Plasma](linux-plasma.md) for the runtime session. |

Run from the repository root after configuration.

```sh
cmake --build build --config Release
ctest --test-dir build -C Release --output-on-failure
cd desktop
rustup show active-toolchain
cargo test --locked
cargo build --locked --release
cd ..
python -m unittest discover -s tools/bench
```

For Windows, copy `build/Release/pressense.exe` beside `desktop/target/release/pressense-desktop.exe` and run the desktop with `--demo`. For Unix use [the desktop commands](desktop.md#build-and-start). The demo owns an ephemeral profile. A source build without a pinned setup index cannot install firmware. Never work around that guard.

## Choose checks by risk

| Changed behavior | First check | Further evidence |
|---|---|---|
| UART recovery or freshness | `ctest --test-dir build -C Release -R 'bridge-recovery|engine|replay'` | Add byte sequences around timeout boundaries. Check same-session recovery, interrupted reports and no false departure. |
| Display or monitor actions | `ctest --test-dir build -C Release -R 'display-groups|monitor-input|presence-actions'` | Use fake reads and count writes. Test stale routes, clone rejection, already-selected destinations and unconfirmed handoff. |
| Desktop states | In desktop run `cargo test --locked inputs::` or `cargo test --locked validation::` | Exercise focus, cancellation, retry, reconnect and profile migration. Use the [pipe fixture](desktop.md#verify) for subscription and EOF. |
| Model or calibration | `ctest --test-dir build -C Release -R calibrated` and `cargo test --locked posture_holdout::` in desktop | Keep fit and verification recordings separate. Add negative cases for changed timing, route, model, generation and missing evidence. |
| Camera | Stage the licensed dependencies before compiling. Run camera timing and exposure CTests. | Packaged `pressense camera-self-test` uses a fixture. Device permissions and real images need an attended run. |
| Firmware or loader | Activate ESP-IDF v5.4.4 and follow [target-specific build instructions](getting-started.md#firmware). Run `python -m unittest discover -s tools/firmware`. | Use esptool 4.9.0 with `python tools/firmware/test_esptool_contract.py S3_PACKAGE C3_PACKAGE` against extracted target folders. This exercises a memory-only ROM. Keep physical flashing separate. |

Add a CTest target in CMakeLists.txt for native cases, a Rust test next to the relevant module, or a Python test under the appropriate tools directory. Keep fixture data small and synthetic. Assert visible output or adapter calls. When changing a wire field, update both ends, malformed-input tests and [the protocol guide](protocol.md).

## Documentation and delivery

```sh
python -m pip install --require-hashes -r site/requirements.txt
python tests/delivery.py
python tools/guides.py site build/site
python -m http.server 8000 --bind 127.0.0.1 --directory build/site
```

Open the loopback preview. Test keyboard traversal, narrow and wide screens, anchors and images. Edit the canonical Markdown in docs and add new user guides to GUIDES in tools/guides.py. The portable stage rewrites repository-only links. The site renders those same pages and rewrites local links to HTML. Run `python tools/guides.py verify EXTRACTED_DIRECTORY` on each desktop archive. Keep the preview private unless publication access has been approved.

CI runs documentation, both board builds and three desktop jobs. Check the actual job names and SHA using `gh pr checks NUMBER --watch`. Require passing jobs on the reviewed commit. A new runner or renamed check needs a successful run before making it required. Preserve an administrator recovery path. Record synthetic and physical results separately.

For a private prerelease follow [the release guide](releases.md#cut-an-experimental-release). From reviewed main, rehearse with `gh workflow run release.yml --ref main -f tag=v0.2.0-alpha.13 -f publish=false`, substituting the matching unused version. Review the run with `gh run view RUN_ID`. Only with release approval repeat with `-f publish=true`. Never reuse a published tag. A rehearsal builds no downloadable release.

## Roll back safely

Quit the application from the tray or menu bar. Keep a copy of the profile and the entire known-good extraction together outside the working folder. Verify the old archive with its original SHA256SUMS. Extract it into a separate empty directory. Launch it using the [demo command](START-HERE.md) first, then use `--portable PATH_TO_COPY` with the corresponding backup profile if live testing is authorized. Do not feed a newer profile to an older app without compatibility evidence. To back out a merged source change, create a branch from main and run `git revert COMMIT` for a single-parent commit or `git revert -m 1 MERGE_COMMIT` after checking the first parent. Review and test the resulting PR. A desktop rollback does not restore device firmware.
