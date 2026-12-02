# Changelog

## v0.2.0-alpha.2

- New profiles choose display-only sleep and wake with transitions off. Native commands require every active display to be selected and an explicitly verified sensor port.
- Existing profiles without a power policy fall back to OS idle and retain their settings. The optional SDR transition clears before display sleep.
- Added an opt-in macOS lock delay with Accessibility approval. Wake returns control to the OS sign-in screen.
- Bench-test the AW3926QW, KVM and signed-in desktop sessions before relying on the new power behavior.

## v0.2.0-alpha.1

First private experimental preview of radar-driven display dimming and presence automation.

- Portable native desktop and headless agent for Windows x64, macOS Apple silicon, and Linux x64. Linux currently supports replay, preview and validation.
- Windows and macOS get experimental SDR display shading, selected-display groups and overrides, configurable animation and distance response, and optional keep-awake. Windows also supports delayed lock.
- Live telemetry streams only while its dashboard view is active. Try the built-in replay without a sensor.
- The default ESP32-C3 Super Mini USB bridge package includes the generated flash plan. The separate Bluetooth commissioning variant is built in CI.
- Assets include SHA-256 checksums and a source and build record. Builds are unsigned. Physical display, firmware flashing and KVM behavior remain pending on actual hardware.

See the [platform and hardware scope](https://github.com/JediRhymeTrix/PresSense#platforms-and-hardware), [setup guide](https://github.com/JediRhymeTrix/PresSense/blob/main/docs/hardware.md) and [security reporting instructions](https://github.com/JediRhymeTrix/PresSense/blob/main/SECURITY.md).
