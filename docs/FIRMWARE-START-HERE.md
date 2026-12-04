# Install the PresSense USB bridge

Start with the **ESP32-S3 Super Mini** image for an identified S3. Use the separate **ESP32-C3 Super Mini** image for an identified C3. Both supported profiles require **4 MiB of physical SPI flash** and native USB Serial/JTAG. Clone labels, USB charging and the shared USB VID/PID do not establish chip identity. Verify the extracted archive against the [same private release's checksums](https://github.com/JediRhymeTrix/PresSense/releases/tag/v0.2.0-alpha.5). See the [board and wiring matrix](compatibility.md).

## Identify the board without writing flash

1. Install and activate [Espressif ESP-IDF v5.4.4](https://docs.espressif.com/projects/esp-idf/en/v5.4.4/esp32s3/get-started/index.html). Its Python environment provides esptool 4.x and pySerial. PresSense monitoring runs without Python.
2. Disconnect the radar while the board is unpowered. Connect only one Espressif Serial/JTAG board using direct host USB. Stop monitoring and close other serial readers. Hold BOOT, tap RESET, then release BOOT. Refresh and select the enumerated port. Windows uses a port such as `COM7`, macOS uses `/dev/cu.usbmodem…`, and Linux can use the stable `/dev/serial/by-id/…` path.
3. From the extracted firmware folder, run the read-only probe with the actual port.

   ```sh
   python -I pressense_flash.py probe --port PORT
   ```

   Expect `esp32s3` or `esp32c3` and `flash_mib` 4. If you need Espressif's independent diagnostic, use `esptool.py --chip auto --port PORT --before no_reset --after no_reset --no-stub flash_id`. A port conflict, USB-OTG interface, wrong geometry or active flash protection needs investigation before any write. On Apple silicon, unlock and approve the accessory. On Linux, check the existing serial ACL or group. The desktop offers the same read-only check under **Devices & updates → Board and firmware**. If it needs the Python path, run `python -c "import sys; print(sys.executable)"` from the activated ESP-IDF shell.

## Choose an explicit install or update

Back up any firmware or data you need. This command is for a first install on a confirmed **S3**. Use `esp32c3` only with the separately extracted C3 package and a confirmed C3 ROM.

```sh
python -I pressense_flash.py install --port PORT --target esp32s3 --package . --initial-install --confirm-write
```

The installer checks the manifest's target, sizes, addresses and image hashes. It re-identifies the same open device in ROM and checks flash geometry and the current app before writing. `--initial-install` permits replacing a blank or identifiable non-PresSense factory app. A recognized PresSense app must be older. A corrupt, incompatible or unknown PresSense version is refused. The tool emits only a redacted result and leaves the board in download mode after app readback.

For an existing PresSense installation, use **Local update feed → Radar firmware** in the desktop when you have a signed app-only feed and trusted public key. Select the same board and a verified ROM port, check the feed and explicitly confirm the update. The updater checks the installed factory layout and requires a newer embedded version before writing only the app. The private prerelease archives use SHA-256 and are unsigned. A signed local feed is a separate distribution mechanism. [Signed feed format](https://github.com/JediRhymeTrix/PresSense/blob/v0.2.0-alpha.5/docs/desktop.md#signed-local-updates)

## Return to monitoring

Tap RESET with BOOT released. Power down before wiring the LD2410C, apply stable radar power, and reconnect. Select the normal USB serial port in PresSense and confirm a fresh heartbeat and plausible gate readings. Keep OS idle selected during the first seated/away/return check. A successful flash readback verifies the written application descriptor. Live telemetry after reset verifies that the bridge boots and talks to the radar.

If a write is interrupted, return to BOOT mode, check the exact target and port, and inspect the installed state before retrying. If the guarded installer cannot establish the current version, keep the board in BOOT mode and use the chip-specific Espressif recovery documentation for diagnosis. The release omits the separate source-built radar Bluetooth commissioning variant. Physical flashing, radar operation and enclosure fit remain bench checks.
