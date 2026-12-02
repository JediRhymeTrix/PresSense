# Native desktop and display groups

Use eframe 0.31.1 with egui, Glow/OpenGL and AccessKit. It builds on Windows, Apple silicon, and Linux X11 and Wayland without a bundled WebView. GPUI was considered for its speed and native interface, Slint for software rendering, and Iced for native GPU and software renderers. The selected stack was the quickest verified path to native controls, on-demand redraw and a separate lightweight headless agent. The project has no measured footprint ranking between these frameworks.

Keep serial ownership and monitor changes in the C++ agent. The desktop control pipe owns the telemetry subscription. Each positive epoch gets a link snapshot, then fresh readings. Unsubscribe clears the two-slot mailbox and GUI sample. The serial loop never waits for render IPC. EOF exits the companion so the OS removes its overlay and closes USB.

Use explicit OS display identities and one group per target. Inherit individual settings over group settings and group settings over global defaults. Each target has an independent display agent. A topology change clears outstanding effects and sensor state before any new effect. Hardware brightness and OLED actions remain outside this overlay path.

References: [eframe](https://docs.rs/eframe/0.31.1/eframe/), [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui), [Slint](https://docs.slint.dev/latest/docs/slint/), [Iced](https://github.com/iced-rs/iced).
