# Roadmap

1. Bench both ESP32 bridge variants and LD2410C with native USB. Verify the radar's Bluetooth setting, engineering report variants, startup latency, power draw and COM behavior on reconnect.
2. Validate display-only sleep and wake on the AW3926QW, starting with direct USB and animations off. Check mixed DPI, multiple monitors, input click-through, audio, mode changes and accidental display selection. Run the same matrix with HDR enabled to confirm the guard.
3. Run the read-only DDC probe. Record physical brightness and mode behavior on the chosen cable path, with no automatic writes.
4. Evaluate a separately scoped per-monitor power backend only when documented capabilities, restoration, KVM routing, audio and topology can be validated.
5. Measure false-away and return performance in real desk positions. Validate event-driven USB reattachment on Windows and macOS across KVM changes and COM reassignment. Scope a Linux live backend after the shared transport and renderer are validated. Revisit an on-demand native UI and additional adaptive features with the first calibration results.
