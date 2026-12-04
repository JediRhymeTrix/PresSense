# PresSense hardware

| Component | Prototype reference |
| --- | --- |
| USB bridge | ESP32-S3 Super Mini recommended. ESP32-C3 Super Mini supported. Both require native USB Serial/JTAG and 4 MiB of physical flash. |
| Radar | Hi-Link HLK-LD2410C on 3.3 V UART signals, with stable 5 V radar power and shared ground |
| Reference display | Dell Alienware AW3926QW, with pre-sleep effects limited to supported SDR outputs |
| Enclosure | Separate S3 and C3 bodies. Start with the S3 fit coupon and check connectors, cable clearance and adhesive contact on the actual AW3926QW. |

- [Versioned board, pinout, wiring and enclosure matrix](compatibility.md)
- [Firmware images and checksums](https://github.com/JediRhymeTrix/PresSense/releases)
- [Wiring, Bluetooth commissioning and build instructions](getting-started.md#firmware)
- [Safely flash the default bridge](FIRMWARE-START-HERE.md)
- [AW3926QW enclosure print package in your ChatGPT Library](https://chatgpt.com/api/library/files/libfile_fde3_f-726abfb484548191bf27ab9d5e7f476c_6b004ffc25308191be1e740c87ecd7d8/download)
- [AW3926QW enclosure installation guide in your ChatGPT Library](https://chatgpt.com/api/library/files/libfile_fde3_f-3bc43dd1c20481919d2159dd6df0368b_6b004ffc25308191be1e740c87ecd7d8/download)
- [Host ownership and KVM setup](host-handoff.md) · [Physical bring-up checklist](validation.md)

The housing links require access to the owner's Library. Release packages live in the private GitHub repo. The default bridge leaves both ESP32 variants’ radios unused. Commission the radar’s own Bluetooth separately if it was shipped enabled.

For initial testing, connect the bridge to a data-capable USB port on the active computer. The Dell monitor can route its downstream USB data to the host assigned to the current video input. A powered bridge LED can remain on after its data moves to the other host. Validate direct USB, then KVM re-enumeration and wake behavior before relying on cross-host automation.
