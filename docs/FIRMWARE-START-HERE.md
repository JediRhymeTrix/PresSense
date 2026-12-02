# PresSense ESP32-C3 USB bridge

This experimental archive contains the default ESP32-C3 Super Mini USB bridge, bootloader, partition table and Espressif's generated flash plan. It writes boot and application sectors. Flash only a confirmed 4 MB ESP32-C3 Super Mini intended for PresSense, and back up any firmware or data you need. Verify the archive with `SHA256SUMS` from the same [private release](https://github.com/JediRhymeTrix/PresSense/releases).

1. Disconnect the radar while flashing and close PresSense and any serial terminal. Confirm the board labels, chip and 4 MB flash with the Espressif tool from the [pinned ESP-IDF setup](https://github.com/JediRhymeTrix/PresSense/blob/main/docs/getting-started.md#firmware). Set `PORT` below to the board's actual port, for example `COM7` or `/dev/cu.usbmodem…`.

   ```sh
   esptool.py --chip esp32c3 --port PORT flash_id
   ```

2. From this unpacked archive, explicitly flash the board you identified.

   ```sh
   esptool.py --chip esp32c3 --port PORT write_flash "@flash_project_args"
   ```

3. Reconnect the board and follow the wiring guide. Check for a fresh heartbeat in **Devices & updates** before enabling a display effect. If the port is missing, use a known USB data cable, check platform accessory approval, and follow the board-specific BOOT/RESET sequence.

The default package excludes the Bluetooth commissioning firmware. The app currently guides firmware setup. Apply the default image explicitly with esptool. The hosted build inspects image headers and verifies archive integrity. Physical flashing and AW3926QW setup still need hardware validation.
