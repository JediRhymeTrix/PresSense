# Reproducing input and presence observations

## Windows input selectors

A read-only observation on an AW3926QW using DisplayPort reported MCCS 2.1, input 0x0F0F and advertised values 0F, 11, 12 and 1B. This is one route. [Dell's specifications](https://www.dell.com/en-au/shop/monitors/apd/alienware-39-5k-oled-gaming-monitor-aw3926qw/aw3926qw/9fypy) describe the connectors. They do not prove a selector mapping. [Microsoft's API](https://learn.microsoft.com/en-us/windows/win32/api/lowlevelmonitorconfigurationapi/nf-lowlevelmonitorconfigurationapi-getvcpfeatureandvcpfeaturereply) returns a full current value. The [ddcutil maintainer](https://github.com/rockowitz/ddcutil/issues/268) describes using the low byte for ordinary input reads. The [readback decision](adr/0003-input-readback.md) limits the exception to corroborated values.

1. On an awake, available monitor, identify the current input on its own menu. Avoid maintenance cycles.
2. In **Monitors**, refresh and select exactly one non-cloned output. Choose **Scan inputs (read only)**. Record the raw code, advertised set and whether the scan confirms a repeated byte. Repeat without changing topology.
3. Compare a stable duplicate, a changed second sample and a missing selector in the monitor-input CTest. The last two cases must make zero writes.
4. Record any other connector as unknown until separately observed. Never probe a list of guessed destinations. A simulated handoff cannot qualify a physical switch.

## Freshness and guided tuning

A hidden dashboard has no current telemetry to present. Replay the focus regression with `cargo test --locked r5c2_overview_focus` inside desktop. Check that cold start, an unfocused view and resumed replay have distinct labels. On the simulator, disconnect and reconnect between two guided captures. Verify that previously completed samples remain visible but cannot be combined across preview sessions for a learned fit.

Compare the Away confirmation offset with the duration of matching samples in the steady scoring window. The former starts at the Away cue. The latter excludes the configured wait and settling allowance. Never derive an end-to-end wake benchmark from a score.

Share only the platform family, build identifier, connection type, steps and sanitized outcomes. Keep identifiers, saved profiles and occupancy traces local.
