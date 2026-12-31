# PresSense compatibility

Use the **ESP32-S3 Super Mini** for a new build. A working ESP32-C3 setup can keep its hardware and profile. Both report the same radar data to the desktop. The board label, connector and USB ID are clues. Use the ROM result to choose the firmware.

[Downloads](https://github.com/JediRhymeTrix/PresSense/releases) · [Verify downloads](releases.md#verify-a-download) · [Identify and install firmware](FIRMWARE-START-HERE.md) · [Bench checks](validation.md)

## Choose your board

| | ESP32-S3 Super Mini · recommended | ESP32-C3 Super Mini · legacy |
| --- | --- | --- |
| Firmware package suffix | `esp32s3-super-mini.zip` | `esp32c3-super-mini.zip` |
| Bridge and memory | S3 ROM, native USB Serial/JTAG, 4 MiB physical SPI flash, 4 MiB DIO image at 40 MHz. PSRAM is optional and unused. | C3 ROM, native USB Serial/JTAG, 4 MiB physical SPI flash. The image retains the earlier 2 MiB logical setting. |
| LD2410C UART1 | GPIO4 receives radar TX. GPIO5 sends to radar RX. | Same signals on GPIO4 and GPIO5. Check the C3 silkscreen positions. |
| Reserved pins | USB GPIO19/20. Boot straps GPIO0/3/45/46. Leave flash/PSRAM pins and UART0 RX/TX alone. | USB GPIO18/19. Boot straps GPIO2/8/9. Leave flash pins and UART0 RX/TX alone. |
| Factory layout | Bootloader at `0x0`, partition table at `0x8000`, app at `0x10000`. Header and capacities must match S3. | Same offsets. The C3 package has separate bootloader, app and header validation. |
| Nominal board | 18 edge positions on the candidate, approximately 23.5 × 18.0 mm in the S3 CAD. | Common reference around 22.5 × 18.0 mm, typically 16 edge positions. |
| Housing | S3 adhesive mount **66 × 27 × 23.8 mm** with slim lid or **66 × 27 × 29.8 mm** with raised lid. CAD USB-C opening **14.70 mm**. | Original C3 mount **64 × 26 × 23.6 mm**. Use the original C3 body. |
| Verification | Hosted firmware build, image checks and ROM fixtures. The QIQIAZI unit and its physical fit still need bench validation. | Hosted firmware build and legacy protocol coverage. The package geometry and individual clones still need bench validation. |

A QIQIAZI board marked **Super Mini ESP32-S3** with the reported 18 edge positions is a plausible S3. The red component marked C3 may be an antenna or other component marking. Confirm the main IC and read the ROM with the radar disconnected. Generic Super Mini outlines, component heights, power routing and USB implementation vary. This release supports native **USB Serial/JTAG**. Alternate USB-OTG CDC, external UART bridges, octal flash, non-4 MiB geometry and protected flash are outside its guarded installer. [Espressif S3 GPIO and straps](https://docs.espressif.com/projects/esp-idf/en/v5.4.4/esp32s3/api-reference/peripherals/gpio.html) · [ESP32-S3 native USB](https://docs.espressif.com/projects/esp-idf/en/v5.4.4/esp32s3/api-guides/usb-serial-jtag-console.html) · [ESP32-C3 native USB](https://docs.espressif.com/projects/esp-idf/en/v5.4.4/esp32c3/api-guides/usb-serial-jtag-console.html)

## Wire and power the radar

| LD2410C pin | Connection on either supported board |
| --- | --- |
| `TX` | ESP GPIO4, UART1 receive |
| `RX` | ESP GPIO5, UART1 transmit |
| `GND` | ESP GND and external 5 V supply ground |
| `VCC` | A stable, regulated 5 V supply rated above 200 mA |
| `OUT` | Leave disconnected for the USB bridge |

Wire with power disconnected. This is **3.3 V UART**, 256000 baud, 8N1. Keep 5 V off the GPIO and 3V3 pins. During first bring-up, feed only the radar from the separate 5 V supply and use USB for the ESP. Join grounds and avoid tying the supply's 5 V into the host USB rail. Before using a board's 5 V pad to power the radar, verify its routing, available current and backfeed protection on that exact revision. Check the pin order at both ends of any supplied cable.

[Hi-Link LD2410C documentation](https://www.hlktech.net/index.php?id=1154) · [User manual, pinout and electrical requirements, pp. 7–8](https://make.net.za/wp-content/datasheets/HLK%20LD2410C%20User%20Manual%20v1.00.pdf#page=7)

## Choose the desktop package

[Per-screen OLED protection](oled.md) requires the local unlocked Windows desktop. Known Advanced color displays in an identified extended layout support opaque Blackout only. Dimming and brightness restoration require verified SDR. Unknown color modes are unavailable. Presence actions have separate requirements.

| System | Install and initial connection | Current scope |
| --- | --- | --- |
| Windows x64 · ordinary ZIP | Extract the ZIP fully and run `pressense-desktop.exe`. Select the COM port, with a direct USB data route first. | Live radar, local camera checks on Windows 11 x64, tray and delayed lock. Display control remains experimental. |
| macOS Apple silicon | Extract the archive, open `PresSense.app` from Finder and approve the USB accessory while unlocked if prompted. | Live radar, local camera checks, menu bar and opt-in lock. Experimental build lacks Developer ID notarization. |
| Linux x64 · KDE Plasma Wayland | Extract, run `./pressense-desktop`, and choose the stable port. Use `./pressense linux-probe` to check udev, session and permissions. | Live radar, PowerDevil, optional V4L2 YUYV USB camera checks. Direct KWin power is separately opt-in. |
| Other desktops and hardware | Use supported packages for demo/replay where applicable. | Full-system suspend wake, cross-desktop Linux display automation, and simultaneous USB ownership by two hosts are outside the preview. |

The ordinary Windows ZIP includes [Developer Events](developer-events.md) and [Dolby Vision playback matching](hdr-format.md#experimental-playback-matching). Both are off by default. Managing the HDR format requires a compatible display with Windows HDR already on. macOS and Linux lack these Windows features. [Local diagnostics](desktop.md#local-diagnostics) are available on all three systems in Overview.

For a managed Windows installation, follow the [release instructions](releases.md). Its launcher and profile are separate. Extracting the ordinary ZIP does not enroll the updater or migrate an existing profile.

For a working bridge, keep the radar connected and choose **Devices → Set up & validate radar → Validate bridge & radar**. For installation or ROM inspection, power down, disconnect the radar, then connect just the board directly by USB. Selecting **Identify and check board** attempts automatic BOOT entry, identifies the actual ROM chip and selects the bundled 4 MiB board profile. Read the confirmation before flashing. After readback, check wiring with power disconnected, then reconnect and validate the bridge and fresh radar reports from the same screen. Keep display control in OS-idle mode during initial validation. [Wizard and platform caveats](FIRMWARE-START-HERE.md) · [KVM routing](host-handoff.md)

## Choose and check an enclosure

Print the **S3 fit coupon** first and check the actual PCB, fitted headers, radar lead and USB-C shell. The S3 files passed four watertight mesh and dimension checks and eight nominal interference checks. Those CAD checks do not establish print tolerance, connector clearance, thermal behavior, or fit against the actual AW3926QW. The original C3 prints remain a separate option. Third-party kit cases and attached plug-on harnesses have no verified fit here.

Leave room for cable bend and strain relief. For a later AW3926QW KVM trial, use a short USB data cable from the rear USB-A #9 where suitable and mechanically support the cable and adhesive mount. Start by proving the bridge on direct host USB. A monitor port can retain power while transferring its USB data to a different upstream host. Use the slicer profile for your printer and material.

Enclosure designs are separate from the firmware and desktop downloads. Find firmware and desktop archives under GitHub Releases.
