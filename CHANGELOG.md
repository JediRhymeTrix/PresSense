# Changelog

## v0.2.0-alpha.1

First private experimental preview of radar-driven display dimming and presence automation.

- Portable native desktop and headless agent for Windows x64, macOS Apple silicon, and Linux x64. Linux currently supports replay, preview and validation.
- Windows and macOS get experimental SDR display shading, selected-display groups and overrides, configurable animation and distance response, and optional keep-awake. Windows also supports delayed lock.
- Live telemetry streams only while its dashboard view is active. Try the built-in replay without a sensor.
- The default ESP32-C3 Super Mini USB bridge package includes the generated flash plan. The separate Bluetooth commissioning variant is built in CI.
- Assets include SHA-256 checksums and a source and build record. Builds are unsigned. Physical display, firmware flashing and KVM behavior remain pending on actual hardware.

See the [platform and hardware scope](https://github.com/JediRhymeTrix/PresSense#platforms-and-hardware), [setup guide](https://github.com/JediRhymeTrix/PresSense/blob/main/docs/hardware.md) and [security reporting instructions](https://github.com/JediRhymeTrix/PresSense/blob/main/SECURITY.md).
