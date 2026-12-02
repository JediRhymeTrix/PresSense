# Roadmap

1. Bench the ESP32-C3 bridge and LD2410C with native USB. Verify the radar's Bluetooth setting, engineering report variants, startup latency, power draw and COM behavior on reconnect.
2. Validate the AW3926QW shade in Windows SDR. Check mixed DPI, multiple monitors, input click-through, audio, mode changes and accidental display selection. Run the same matrix with HDR enabled to confirm the guard.
3. Run the read-only DDC probe. Record physical brightness and mode behavior on the chosen cable path, with no automatic writes.
4. Add opt-in hardware dimming once serialized writes and rollback pass the bench matrix. Use the shade below a validated hardware minimum. Consider optional standby only after confirming audio and topology behavior, with standby disabled by default.
5. Measure false-away and return performance in real desk positions. Validate event-driven USB reattachment on Windows and macOS across KVM changes and COM reassignment. Scope a Linux live backend after the shared transport and renderer are validated. Revisit an on-demand native UI and additional adaptive features with the first calibration results.
