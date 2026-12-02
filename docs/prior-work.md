# Prior work and notices

Reviewed upstream descriptions and license files before implementation. These projects informed the evaluation of approaches. PresSense contains original code based on the published radar wire format, ESP-IDF APIs and the Win32 API. No source, asset or fixture from these projects is included.

| Reference | Published terms and relevance | Decision |
| --- | --- | --- |
| [davidz-yt/lg-oled-auto-sleep](https://github.com/davidz-yt/lg-oled-auto-sleep) | Public project with an ESP32 reading the LD2410C OUT pin and Home Assistant controlling an LG OLED TV. No root license was visible during review. | Design reference for the presence/display problem. The LG-specific TV path is outside this target. |
| [TnzGit/lumicontrol](https://github.com/TnzGit/lumicontrol/blob/main/LICENSE) | PolyForm Noncommercial 1.0.0. Windows DDC with ESP32-C3 and a BH1750 light sensor, plus a Tauri UI. | Different sensing and UI model. Keep the private project independent of the noncommercial terms. |
| [Ud3g/darkbright-helper](https://github.com/Ud3g/darkbright-helper) | MIT or Apache-2.0. Native Windows hotkeys, DDC and per-monitor shade. Its documentation describes fullscreen limitations. | Strong display reference. Implement directly from Win32 documentation and retain no upstream files. |
| [legion-works/dormant](https://github.com/legion-works/dormant) | MIT or Apache-2.0. USB radar, presence policies and several display backends. Its Windows hardware status is unverified in the upstream README. | Relevant fail-bright and DDC precedent. PresSense uses a single-purpose Windows event loop and local USB bridge. |
| [ncmreynolds/ld2410](https://github.com/ncmreynolds/ld2410) | LGPL-2.1 as shown by GitHub. Arduino library, serving a different firmware framework. Its documentation mirrors the manufacturer protocol. | Read the Hi-Link protocol for wire facts. No Arduino code or manufacturer document is distributed. |

The host uses the toolchain's C++ runtime and Windows system libraries. The firmware uses Espressif's external ESP-IDF distribution under its [upstream licensing and notices](https://github.com/espressif/esp-idf/blob/v5.4.4/LICENSE). Preserve applicable SDK/component notices if distributing firmware binaries. The repository includes neither SDK source nor third-party binaries. Revisit license compatibility and notices before introducing third-party code or distributing builds.
