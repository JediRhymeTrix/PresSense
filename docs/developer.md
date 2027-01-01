# Developer handbook

[Shared diagnostics schema 2](protocol.md#shared-diagnostics-schema-2) · [Control flow](flows.md) · [Decisions](adr/0003-input-readback.md) · [Research](research.md) · [Release procedure](releases.md) · [Roadmap](roadmap.md)

The [schema 2 field reference](protocol.md#shared-diagnostics-schema-2) covers all three platforms. A redacted snapshot includes build capabilities, available operational state and any retained events. A capability does not prove permission or success. Preserve the distinction between null, zero and an empty trace. Showing debugging tools must leave collection idle. Test the separate bounded capture and local share, including expiry and clearing.

Keep report fields and tests in sync. From `desktop`, run `cargo test --locked --bin pressense-desktop -- diagnostics` on the exact integrated source before acceptance. Include the Windows feature build, the native `display-groups` tests and the existing Unix lease and crash-recovery tests on their own hosts. Rebuild and verify the guides and check the links in the generated site. A collector-only idle measurement cannot establish whole-app startup or hardware costs.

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

For the ordinary Windows release, use the CI helper and setup pins and run `pwsh .github/scripts/build-desktop.ps1 -TestWindowsRelease` followed by `pwsh .github/scripts/build-desktop.ps1` from the repository root. Both use the same Windows feature list. A plain Cargo build omits the Developer Events editor and Dolby playback matching. Check the extracted desktop and helper together with `python -B tests/portable_smoke.py EXTRACTED_DIRECTORY --windows-release`.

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

### Synthetic UAT (S.UAT, pronounced “swat”)

Use the [S.UAT skill](https://github.com/JediRhymeTrix/the-skill-gap) (`suat`) from The Skill Gap suite for the iterative acceptance workflow. Keep the blind, docs-only S.UAT run and original-finder regression on separate clean profiles of the same frozen candidate. Follow the skill’s narrow minor-change exception and label any skipped run. Audit the evidence for each round. Keep developer checks, S.UAT and separately authorized live smoke results distinct. Follow the [release guide](releases.md#productization-and-beta-promotion) for re-freeze ownership and evaluator handoff; neither synthetic UAT nor evaluator acceptance replaces formal promotion review.

### Autosave and notification previews

The desktop collects ordinary changes in `Desktop::draw_edits`. A 350 ms quiet period coalesces edits. Navigation and normal close flush pending work. Keep validation, profile writer locking, atomic file replacement and rollback checks intact. Do not route a preview through a display, camera, monitor command or calibration adapter. The preview and live alerts share the renderer and delivery channels. The optional adjacent file `notification-theme` stores `match` or `neutral`. Missing means match. This keeps the strictly parsed preferences compatible with earlier builds. A live warning takes priority. Notification changes alone never restart the sensor.

Run `cargo test --locked -- autosave_ alerts:: rejected_settings interrupted_profile guided_route` in `desktop`. Set `PRESSENSE_TEST_AGENT` to the matching native helper and run `cargo test --locked workspace_save_reloads_exact_policy -- --ignored` for isolated policy checks. Test real OS delivery only with approval.

### Notification compatibility

Run `cargo test --locked alerts::` from `desktop`. Keep `Preferences.notifications` optional. The nine entries in `alerts::Settings` store `toast`, `screen`, `native` and `lead` in seconds. Preserve the order of present, pending absence, away, signal loss, lock, sleep, camera, screensaver and shade. The grouped controls edit this array directly. Opening Settings must preserve mixed choices. Test a legacy profile without the field and a mixed array before changing the UI.

For a rollback, quit PresSense, keep a separate copy of the current profile and restore the matching desktop and helper together. Both notification previews read the same format. For versions that predate notifications, keep the newer profile separate and use the matching backup to avoid losing rules on save.

## PresSense UX standard

- Put the common task first. Give it one visible action and a short outcome. Use the existing cards, typography, status colors and keyboard controls.
- Keep permission, privacy, loss of data and hardware consequences visible before a choice. Explain disabled actions and give one useful recovery step. Separate a proposed action from a completed one.
- Keep diagnostics and individual overrides available under a named disclosure. Preserve stored values, mixed selections, focus behavior and existing safety checks. Opening a page must never enable a feature.
- Check keyboard access, narrow and wide layouts, first use, old profiles and cancellation. Run `cargo test --locked first_run_page_matrix` in `desktop` and the tests for the changed controls. Headless tests cannot establish live hardware behavior or OS delivery.
- Update the same controls in the canonical guides, packaged docs and Pages. Preserve internal settings identifiers even when user-facing wording changes.

## Local control contract

The console and desktop compile the same typed registry in desktop/src/control.rs. Review the [CLI and MCP contract](cli.md) alongside it. Treat an unimplemented command as unsupported. Keep the stdio allowlist read-only. Device work stays with the existing desktop owner. A command must never start a second reader or interpret helper prose.

On Windows build the native helper first. Set PRESSENSE_HELPER_SHA256 to its lowercase SHA-256 and PRESSENSE_SETUP_INDEX to the staged setup index digest before building Rust. Use the same PRESSENSE_BUILD_ID for both binaries and the test fixture. Run Python tests/control_smoke.py with the extracted console path. A second argument pointing to the matching Rust desktop unit-test executable enables the isolated pipe test. It copies that test binary and the paired client into a temporary folder. It substitutes session and power adapters at compile time and uses a byte sink for monitoring. Never supply a production desktop as the fixture. The process must run as a regular local user. Check correct and mismatched binaries, unavailable and paused owners, request expiry, redaction and denied MCP calls before adding a capability.

The pipe ACL is local to the current user. The transport checks the peer path, session, non-elevated identity and build. The owner bounds pending work and waits for delivery acknowledgement on a new timed request. Desktop proposals expire after 30 seconds. Review the device or setting in the visible desktop before the owner rechecks saved preferences, profile, input epoch, session, helper digest and command-specific requirements. Keep the console out of the grant path. The default MCP policy exposes no proposal commands. The explicit request-review policy adds the two timing proposals, display listing and OLED requests documented in [local control](cli.md). The desktop owns the decision. The console records a single reversible absence-delay revision in the desktop session. The shared background queue checks the helper, profile, groups and display coverage before returning to the desktop for revalidation and commit. A timeout, focus change or stale selection can block the request. Guided handoffs are separately classified and never stand in for calibration or firmware consent. The local bundle reader and saved profile fields are shared across entry points. Run the full paired test in a standard user context, including the stale profile transaction with PRESSENSE_TEST_AGENT pointing to the exact helper.

## Documentation and delivery

Keep platform and evidence boundaries visible in the README, site, help, and release notes. For updates, distinguish public release discovery, signed Windows installation on an eligible build, Linux checksum-verified download and extraction on supported portable builds, and manual browser downloads. An integration test of the signed rollback and retry pair qualifies that pair, not every release or platform. Publish resource figures only from the actual quiet background-monitoring measurement for the candidate; record the build, platform, enabled features, sampling interval, and metric definitions with the result.

```sh
python -m pip install --require-hashes -r site/requirements.txt
python tests/delivery.py
python tools/guides.py site build/site
python -m http.server 8000 --bind 127.0.0.1 --directory build/site
```

Open the loopback preview. Test keyboard traversal, narrow and wide screens, anchors and images. Edit the canonical Markdown in docs and add new user guides to GUIDES in tools/guides.py. The portable stage rewrites repository-only links. The site renders those same pages and rewrites local links to HTML. Run `python tools/guides.py verify EXTRACTED_DIRECTORY` on each desktop archive. Keep the preview private unless publication access has been approved.

CI runs documentation, both board builds and three desktop jobs. Check the actual job names and SHA using `gh pr checks NUMBER --watch`. Require passing jobs on the reviewed commit. A new runner or renamed check needs a successful run before making it required. Preserve an administrator recovery path. Record synthetic and physical results separately.

For a prerelease follow [the release guide](releases.md#cut-an-experimental-release). From reviewed main, rehearse with `gh workflow run release.yml --ref main -f tag=v0.2.0-alpha.17 -f publish=false`, substituting the matching unused version. Review the run with `gh run view RUN_ID`. Only with release approval repeat with `-f publish=true`. Never reuse a published tag. A rehearsal builds no downloadable release.

## Roll back safely

Quit the application from the tray or menu bar. Keep a copy of the profile and the entire known-good extraction together outside the working folder. Verify the old archive with its original SHA256SUMS. Extract it into a separate empty directory. Launch it using the [demo command](START-HERE.md) first, then use `--portable PATH_TO_COPY` with the corresponding backup profile if live testing is authorized. Do not feed a newer profile to an older app without compatibility evidence. To back out a merged source change, create a branch from main and run `git revert COMMIT` for a single-parent commit or `git revert -m 1 MERGE_COMMIT` after checking the first parent. Review and test the resulting PR. A desktop rollback does not restore device firmware.

## Windows idle protection

[OLED protection](oled.md) uses the desktop owner. The legacy pause flag maps to Off or Only for. New rules store only per-display differences. Resolve forced mode before app matching, then Off before On. Resolve a single matching override per screen against its current defaults. Keep discovery tokens opaque. Never restore a cover from a raw global input tick unless that screen selected system input.

Automatic display reads use the bounded owner queue. Keep focus changes, navigation and manual refresh nonblocking. Discard stale replies and require manual retry after a failed read. Reproduce delays with the slow display fixture, never by stalling a live driver.

The Rust policy in `desktop/src/oled.rs` consumes monotonic samples. Its Windows adapter owns a worker during protection or pending brightness restoration and shares route resolution in `src/windows_outputs.hpp` with the native helper. The UI, shortcut, tray and approved screen or app edits share the same validated sidecar transaction. Shortcut assignment uses the existing preferences transaction and conflict checks. The typed `oled_change.rs` requests resolve temporary targets in `oled_control.rs` and recheck the proposed action at approval. Keep process inventory, executable names and screen paths out of returned data. Clients can explicitly supply an app name. At capacity, reject every named rule proposal before checking membership. The adapter requires verified SDR for brightness reads, writes, recovery and translucent shading. Its only Advanced color operation is a black layered window at [full opacity](https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-setlayeredwindowattributes) on an identified extended output. Keep [layered mouse pass-through](https://learn.microsoft.com/windows/win32/winmsg/window-features#layered-windows) and no activation at every allowed opacity. Verify first-click behavior separately on an ordinary desktop with a harmless target. Test mode changes with pending restores and assert zero brightness calls on Advanced color. From `desktop`, run `cargo test --locked oled` for policy, persistence, shortcut and layout cases. Use simulated routes for write failures, manual brightness changes and disconnection. A synthetic restore does not establish physical monitor behavior.

### Developer Events

See [Developer Events](developer-events.md) for the Windows event schema, the paired read-only CLI and MCP cursor contract, and destination and delivery limits. These events do not replace the local telemetry or device APIs.

## Windows HDR format qualification

See [HDR format qualification](hdr-format-qualification.md) and the [user guide](hdr-format.md). Experimental playback matching requires local opt-in and a qualified Windows source. Process-level trace events cannot independently identify concurrent renderer lifecycles, so unknown or ambiguous endings never trigger guessed HDR10. No trace opens by default. Console and MCP proposals cannot bypass existing local owner review.
