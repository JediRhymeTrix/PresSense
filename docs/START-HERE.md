# PresSense portable preview

Keep the two executables together. With the archive unpacked, open a terminal in this folder.

| Platform | Try the built-in demo |
| --- | --- |
| Windows x64 (PowerShell) | `.\pressense-desktop.exe --demo` |
| macOS Apple silicon | `./pressense-desktop --demo` |
| Linux x64 | `./pressense-desktop --demo` |

No sensor is needed for the demo. Try **Effects** for animation previews. In **Settings**, select your display and configure presence actions. **Restore & pause** stops monitoring and clears the current effect. Linux is for replay, effect previews and headless validation.

Use `--portable ./profile` for a local settings folder and no OS login-launch changes. Otherwise, the app uses the current user's profile. Login launch and background operation are opt-in. Pressing the app window close button hides it only if you opted into background operation.

For live sensing, open **Devices & updates** first. Confirm the bridge offers a USB data port and produces a fresh heartbeat. An illuminated board only proves power. Disconnect any serial monitor that already owns the port. On Apple silicon, reconnect and approve the accessory from an unlocked session. A KVM can disconnect the data port when you switch inputs. Try a direct host USB connection to isolate a KVM problem. Keep the system unlocked and use a selected SDR display during first effect setup.

These are unsigned, experimental builds. Use the [release page](https://github.com/JediRhymeTrix/PresSense/releases) to verify checksums and the [hardware guide](https://github.com/JediRhymeTrix/PresSense/blob/main/docs/hardware.md) for firmware, wiring, and a first-use checklist.
