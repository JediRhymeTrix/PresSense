# Sensor and replay protocol

The radar UART is 256,000 bit/s, 8N1, with TTL signals. The firmware enters configuration, requests engineering mode, acknowledges the mode and exits configuration. It forwards supported engineering reports verbatim to USB. ESP native USB Serial/JTAG uses CDC, and the Windows host requests 115,200 8N1 as its interface line coding.

PresSense accepts type `01` reports with the four-byte header `f4 f3 f2 f1`, a little-endian payload length of 33 or 35, an engineering payload including nine motion and nine still energy bytes, and the four-byte trailer `f8 f7 f6 f5`. Reports must carry payload markers `aa` near the start and `55 00` at the end. Each energy is 0–100 inclusive. Gates above the reported maxima are zeroed. Header, length, marker, value and trailer validation use fixed storage. The radar format has no end-to-end checksum or source timestamp, so freshness means valid arrival at the host. Basic mode and unknown report shapes do not update freshness. See the [Hi-Link wire specification](https://github.com/ncmreynolds/ld2410/blob/main/docs/HLK-LD2410C_protocol.md).

The target state byte and summary distances do not drive PresSense policy. For example, motion outside enabled gates may leave the radar's target flag asserted even when the desk is empty. Gates are distance bands, and their physical size depends on the module's configured resolution. Verify them against the desk before editing a profile.

## Setup heartbeat

During an explicit local setup check the host can send `PSH? <8 lowercase hex digits>\n` over USB to a running bridge. A supported default firmware replies `PSH1 <same digits> <esp32s3|esp32c3> <version> <ready|waiting>\n`. A ready bridge has configured radar engineering mode. It can still have a broken or silent UART, so setup also requires fresh valid radar reports. The USB receive task blocks between requests and does not emit periodic messages. Existing monitoring continues using the same engineering reports.

## Replay

Each line contains a nondecreasing millisecond timestamp (0 to 86,400,000), a space, and either an unspaced hexadecimal USB chunk or one of `tick`, `pause`, `resume`, `disconnect`, or `connect`. Replay starts with an attached link. Between disconnect and connect, sensor bytes are ignored. Blank lines and lines beginning with `#` are allowed. Chunks can split or concatenate reports. `tick` advances the watchdog and fade in virtual time. EOF resets the display. The supplied fixture is synthetic and contains errors and fragmented data on purpose.

## Desktop companion

The desktop helper uses inherited stdin and stdout. The UI sends `S <positive-epoch>` for a new subscription and `U` to unsubscribe. Commands end in LF. The desktop also sends `P` to pause, `R` to resume, and `C` to apply the saved live action controls. The helper emits `PS2 <epoch> <monotonic-ms> <event>` for `attached`, `hold`, `resumed` or `lost`. A reading is `PS2 <epoch> <monotonic-ms> frame <state> <gate> <display-ok> <9 motion energies> <9 still energies>`. A missing gate is `-1`. Display status aggregates the currently configured targets. The serial loop never writes to the desktop pipe. The mailbox keeps one status, one reading, and one coarse camera outcome per subscription, and drops them on unsubscribe. It caps radar samples at eight per second. A camera outcome is `PS2 <epoch> <monotonic-ms> camera <sleep|wake> <verdict> <elapsed-ms>`. It includes no camera identifiers or image data. EOF exits the helper.
