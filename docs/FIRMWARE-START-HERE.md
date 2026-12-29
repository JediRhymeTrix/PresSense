# Set up a radar bridge in PresSense

Use the complete portable desktop archive for your platform. It includes both factory firmware packages and a verified setup launcher. Use a native-USB **ESP32-S3 Super Mini** on new builds, or the **ESP32-C3 Super Mini** for an existing C3 setup. Both require 4 MiB of physical SPI flash. Check [board wiring and fit](compatibility.md) and [release checksums](releases.md#verify-a-download).

## Check an installed bridge

The bundled firmware matches the desktop release. Replacing the desktop does not flash an existing bridge. Keep a working bridge connected and validate it before deciding whether to update. Firmware writes always need separate confirmation. If you change the firmware on a bridge with a learned profile, verify the profile against the new firmware before using it again.

Keep the radar connected. Open **Devices → Set up & validate radar**, select the matching USB data port and choose **Validate bridge & radar**. Setup stops monitoring and releases the port. If the check passes, choose **Use this bridge**, then open **Overview → Start monitoring**. This saves the port. Validation applies to this session only. If the check fails, see Troubleshoot below before deciding whether to install firmware.

## Install on a blank board, update or recover firmware

1. Disconnect radar wiring with power off. Connect just the board directly to the host with a USB **data** cable. Open PresSense normally and choose **Devices → Set up & validate radar**. Setup stops PresSense monitoring and releases its serial port.
2. Setup downloads pinned tools on its first use, including a user-private Python runtime and Espressif esptool. It needs access to GitHub's upstream Python downloads and PyPI. It never installs a global Python, ESP-IDF, driver or system service. A prepared runtime can be used offline with the bundled firmware. If the download stops, retry after restoring network access. **Reset setup tools** clears the local environment for this build so it can be prepared again.
3. Select the correct port. Opening setup alone does not enter BOOT. For installation or ROM inspection, choose **Identify and check board**. USB enumeration alone does not tell S3 from C3. Setup tries automatic BOOT entry and reads the chip, flash geometry and factory firmware. If it needs manual entry, hold BOOT, tap RESET, release BOOT, refresh the port list and choose **Retry in BOOT mode**. This step does not write flash.
4. Review the detected board and the offered version. Read and check the confirmation, then select **Write bundled** followed by the version number. For an existing PresSense bridge the update writes only the factory app. For a blank board or an identified different factory app on the verified stock partition map, explicit initial install writes the bootloader, partition table and factory app. Existing maps and bundled images must match the stock S3/C3 layout and integrity metadata. Replacing a different app discards it. Unknown layouts or protection states are refused. Setup repeats the successful automatic or manual ROM entry and rechecks the **same selected USB interface and physical chip**, observed factory image, partition map, image hashes, and version before writing. If another tool changes the factory image after Identify, even to the same version, identify it and confirm again. Leave USB connected through readback.
5. After verified readback, disconnect power before wiring the radar. Check the crossed 3.3 V UART, common ground and stable 5 V radar supply. Support loose headers so they cannot short. Avoid feeding USB VBUS backwards from an external supply. Reconnect one data host and select **Validate bridge & radar**. If the board remains in ROM, tap RESET. A passing check requires the running firmware to answer a fresh challenge and at least two fresh engineering reports. **Use this bridge** selects the port without starting presence automation or exercising display settings.
6. Choose **Overview → Start monitoring** after setup to check arrival and departure. Use **Copy redacted report** or **Save redacted report** in the wizard for support. It includes timings, the last attempted stage, a safe failure reason, whether a write may have started, the board target, and versions. It omits raw readings, identifiers, local paths and usernames.

## Troubleshoot

| What Setup found | What to check |
| --- | --- |
| No USB data port | Try a short direct data cable, approve the accessory if prompted, and check that the KVM routes data to this host. Power LEDs do not indicate a data connection. |
| Port busy or access denied | Close other serial tools. On macOS unlock the Mac before accessory approval. On Windows confirm normal USB device enumeration. On Linux use a session whose account already has access to the serial device. The wizard does not change udev rules, group membership or OS privacy settings. |
| ROM cannot be reached | Refresh ports after the BOOT/RESET sequence. Choose the board again if the port changes. |
| Flash or readback interrupted | Keep the chip connected. Save the redacted report so the failed stage and whether a write may have started are visible. Inspect again in ROM before retrying. Setup never reconnects and retries a possibly started write. It refuses a mismatched chip, unknown factory layout, protected flash, wrong size, or same/older firmware. |
| Firmware verified, no bridge heartbeat | Select the correct USB data port and tap RESET if needed. Older bridge firmware may forward radar reports without the wizard heartbeat. |
| Bridge responds, radar reports missing | Check radar power and common ground. Power down before reseating leads, then inspect GPIO4 RX, GPIO5 TX and the crossed UART. Recheck the engineering-mode status. |

The firmware archives are checksummed and unsigned. For a separately supplied signed firmware update, use [the trusted local feed](desktop.md#signed-local-updates), verify it first, then use **Apply verified signed update** in the same wizard. The standalone helper's caller-supplied SHA-256 checks image integrity against that supplied value; it does not by itself verify the publisher. The desktop's trusted signed-feed checks are separate. Live monitor control on Linux remains scoped to KDE Plasma Wayland. Physical flash, KVM, USB consent and wiring still need bench verification.

## Same-version recovery

Identify reads the chip in ROM/BOOT mode. That step does not verify a live heartbeat. If the board is in BOOT, tap RESET without holding BOOT before **Validate bridge & radar**.

When Identify finds a supported PresSense factory layout and exactly the bundled build's firmware version, **Advanced firmware recovery → Reflash current firmware** offers a separate confirmed write. Disconnect the radar as instructed and keep the USB data connection secure. Recovery writes only the factory app and checks the complete app image on readback. The same version label can be used by different preview builds; recovery writes the exact verified image from this bundle, not necessarily the original preview bytes. It does not change the partition table or bootloader. After reset, reconnect the radar safely and validate the bridge and radar again. A live heartbeat with zero fresh radar reports still requires checking radar power, shared ground, crossed UART wiring, and engineering mode.
