# Native desktop and display groups

Use eframe 0.31.1 with egui, Glow/OpenGL and AccessKit. It builds on Windows, Apple silicon, and Linux X11 and Wayland without a bundled WebView. GPUI was considered for its speed and native interface, Slint for software rendering, and Iced for native GPU and software renderers. The selected stack was the quickest verified path to native controls, on-demand redraw and a separate lightweight headless agent. The project has no measured footprint ranking between these frameworks.

Keep serial ownership and monitor changes in the C++ agent. The desktop control pipe owns the telemetry subscription. Each positive epoch gets a link snapshot, then fresh readings. Unsubscribe clears the two-slot mailbox and GUI sample. The serial loop never waits for render IPC. EOF exits the companion so the OS removes its overlay and closes USB.

Use explicit OS display identities and one group per target. Inherit individual settings over group settings and group settings over global defaults. Each target has an independent display agent. A topology change clears outstanding effects and sensor state before any new effect. Hardware brightness and OLED actions remain outside this overlay path.

References: [eframe](https://docs.rs/eframe/0.31.1/eframe/), [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui), [Slint](https://docs.slint.dev/latest/docs/slint/), [Iced](https://github.com/iced-rs/iced).

## Windows renderer lifetime

The Windows tray owner and settings renderer have separate lifetimes. The owner keeps the live helper, CLI/MCP endpoint, device safety state, and local review state. The owner services Windows messages and explicit deadlines even when no settings window exists. Closing to the tray destroys eframe's renderer and window without stopping the owner. Reopening uses eframe's existing cached winit event loop; creating a second winit event loop on the same process is not supported. Native notification workers do not need the settings renderer. Keep persistent workers tied to the owner repaint context, not the current window context.

The non-Windows window lifecycle has not changed. Minimizing to the taskbar does not close the view; close it to the tray to release its graphics state.

Validate this lifecycle with the debug-only `--resident-lifecycle-self-test` and `--resident-visible-quit-self-test` in a signed-in Windows test session. Both use a temporary profile without a radar, camera, physical switching, or a shared CLI endpoint. Then verify the exact release package: cold background monitoring, repeated open/close, continuous telemetry, same helper PID, notifications, pending local review without implicit approval, hotkeys/tray, OLED per-app rules, and orderly quit. Sample combined private resident memory and CPU in warmed background monitoring with OLED both off and on; do not substitute a just-started or paused process for either condition.
