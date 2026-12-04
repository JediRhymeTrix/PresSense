# Windows and macOS handoff

Install and configure each host separately. Keep each profile in its own user directory, such as `%LOCALAPPDATA%\PresSense` on Windows and `~/Library/Application Support/PresSense` on macOS. Profiles, radar gate settings, selected display, and the reduced-motion preference stay local. The agents do not communicate with one another, exchange occupancy data, or require a cloud service, shared drive, or always-on bridge.

## Choose the USB route

| Setup | Behavior |
| --- | --- |
| Single host | Connect the ESP32 bridge directly to that host or its dedicated USB hub. This is the simplest baseline for dry-run and hardware debugging. It cannot move the sensor between two computers. |
| AW3926QW linked KVM | For a shared single-input display, put the ESP32 bridge on a monitor downstream USB port and configure the USB upstream paired with each video input. Switch video and USB together. The Dell manual describes these assignments. Host-side re-enumeration and USB power continuity are bench checks. |
| External KVM | A KVM that switches both the selected display input and USB to exactly one host can use the same architecture. Confirm that it switches the data path and preserves the intended monitor mode. A USB-only switch is suitable for the prototype only when the selected monitor input and USB ownership stay aligned. |
| PIP/PBP or a split USB path | The prototype requires one visible host. These modes need separate validation and explicit ownership before use. A native ESP32 USB Serial/JTAG endpoint does not serve two hosts concurrently. |

[Alienware AW3926QW USB and KVM assignment](https://dl.dell.com/content/manual37488095-alienware-39-5k-oled-gaming-monitor-aw3926qw-user-s-guide.pdf?language=en-us#page=58) · [Espressif native USB Serial/JTAG behavior](https://docs.espressif.com/projects/esp-idf/en/v5.4.4/esp32c3/api-guides/usb-serial-jtag-console.html)

Standby is a display power state. A normal KVM switch detaches the old host's USB data path and enumerates it on the new host, even when peripheral power remains steady. A powered USB LED does not indicate ownership. If the KVM drops bus power, sensor restart time is part of handoff latency.

## Ownership and restoring brightness

Each process can consume radar reports only after an exclusive local serial open. It flushes queued serial input on acquisition and resets its frame parser, presence timers, and active animation. Frames are associated with that local connection generation. The new host accepts fresh reports as soon as its own port becomes usable. It does not wait for the other computer or inherit its old away timer.

A port-removal notification or read failure clears the old host’s transition and requests wake if PresSense put its own session to sleep, before releasing the local handle. Loss of fresh bytes is the fallback if a driver misses a removal notification. A KVM that switches the visible input along with USB prevents an old host's temporary compositor state from affecting the newly visible host. PresSense makes no shared hardware brightness or monitor power writes. Use OS idle for a KVM route until you have separately confirmed that display sleep keeps USB telemetry available. Revoking simultaneous display access across two independently visible inputs would require a separate ownership mechanism.

Windows waits on COM arrival notifications and retries the named COM port. If Windows assigns another COM number, select it explicitly. macOS watches the I/O Registry and can rediscover one Espressif native USB Serial/JTAG endpoint with `auto`. If several match, specify its exact callout path. Both hosts require fresh presence followed by confirmed departure before requesting new display sleep. Auto-selected macOS ports stay in OS idle fallback. No physical hot-plug, HDR mode switch, monitor audio, or KVM latency has been verified in this workspace.
