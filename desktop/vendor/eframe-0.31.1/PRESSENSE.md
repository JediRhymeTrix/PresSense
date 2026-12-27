# eframe 0.31.1 redraw backport

Source: [egui 1669e52](https://github.com/emilk/egui/tree/1669e52a7ccfc3489c1b0999b9ed48894a0b3887/crates/eframe), crates.io archive SHA-256 `d0dfe0859f3fb1bc6424c57d41e10e9093fe938f426b691e42272c2f336d915c`. Distributed under the upstream MIT license (included). The original package also offers Apache-2.0.

The only code change is in `src/native/run.rs`. Backport [egui #8398](https://github.com/emilk/egui/pull/8398) by 42Pupusas. Request due redraws, sleep until the next deadline, and wait for events when the queue is empty. A hidden Windows window may never receive a paint, leaving the old event loop polling one core.

The Windows synchronous repaint path also propagates an accepted close from the inner paint to the outer event loop. Otherwise a root can hide after a valid close while run-on-demand waits indefinitely. This does not bypass application close guards. The resident scratch probe requires four completed window lifetimes, including closes after reopening.

When upgrading eframe to a release containing both fixes, remove this directory and the Cargo patch together. Recheck a delayed repaint just before hiding, background monitoring, tray restore, active alerts, and exit. Run `python tools/bench/tray_idle.py PID PATH_TO_DESKTOP_EXE` on Windows with psutil installed while the paired app is hidden and monitoring active. Verify fresh reports before and after, check active tray status, and keep the same executable and profile for comparisons. The test detects a spinning UI thread. It does not measure total app resource use.
