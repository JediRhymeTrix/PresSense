# PresSense combined UI and maintenance acceptance

Use the exact release candidate and its bundled guides. Record commit, tree, build options, workflow and attempt, archive SHA-256, extracted file inventory, OS and profile mode. Compare ordinary archives with their own build record and checksum list. Verify the managed Windows archive and index independently using [the release procedure](../releases.md). Keep previous packages and profiles recoverable. Use separate scratch profiles and never let two processes own a device.

Run [S.UAT](../validation.md#user-acceptance) with a fresh docs-only tester and the original finder on separate copies. Record simulated adapters, limitations and evidence for each. Follow with an independently authorized live pass on the unmodified package. A debug probe or preview build can diagnose a failure but cannot qualify a release. In each independent review, check [UI consistency](../developer.md) against actual user-visible changes, or record why it does not apply.

## Automated evidence

| Check | Verification |
| --- | --- |
| Legacy profiles and manual input targets | Rust fixtures load existing fields and target slots, exercise discard and discovery, and check saved bindings independently of the presence profile. |
| Compact and wide desktop | The desktop draws each page at 480, 740 and 1100 logical pixels with no helper work, registered shortcuts or writes. |
| Tray status | Pixel tests cover green/amber, the camera-enabled red center, transparency and the shortcut feedback transition. |
| View-only telemetry | Desktop pipe fixture exercises subscribe, hide/blur/close, fresh resume and disconnect. The tuning companion uses its own explicit, visible preview. |
| Replay and tuning | Extracted native helper exercises presence/ownership and terminal disconnect. Extracted tuning companion replays sit/lean/away/return and validates a temporary candidate profile. |
| Existing helpers and setup | Extracted desktop self-test covers effects, diagnostics and input validation. Setup self-test exercises first preparation and reuse with no system Python or ESP-IDF on PATH. |
| Package compatibility | Windows x64 and macOS arm64 each archive the desktop and native helper. Tuning runs in the desktop. The Mac script verifies ad-hoc signatures. Linux desktop and both firmware targets use their established CI checks. |

## Requirements and evidence

| Requirement | Gate |
| --- | --- |
| Canonical launcher and integrated Tuning | Capture the real launcher on the overview and after opening Tuning at wide and compact sizes. Confirm no secondary process is needed. Check dark and light, keyboard reachability, build identity and guided demo. |
| Tray dispatch | On Windows use a real notification-area icon. From titlebar X, repeat right-click Open, Camera settings, and Manage input targets. Verify the root window and destination after each action. Test minimize, close and reopen again. |
| Native gestures | Single left click is inert. Double left click restores the same root. Right click opens the menu only. Check repeated opens preserve one window. |
| Hidden Quit | Use Quit after X. Confirm graceful process exit, worker cleanup and icon removal. Verify an active firmware task blocks Quit. The Local diagnostics tray log records receipt, queueing, native request and dispatch, without device data. |
| Tray glyph | Check green and amber with a transparent center, both with and without the separate red dot. Toggle while hidden and check shortcut feedback never fills the center. Actual Windows 16 px, scaled rendering and macOS rendering require a bench. |
| Refresh rate | Windows can request a configured mode snapshot. The live refresh glyph remains gated on a verified panel measurement. |
| Logitech Brio | Try an initial dark burst followed by usable dim light, a closed shutter, and a genuinely empty well-lit scene. Check the new messages and redacted exposure counts. Confirm automatic unavailability leaves the existing radar action eligible. |
| Software shade | Verify local simulation, then test an attended SDR target. Confirm no standby or global lock is issued by the shade mode. Escape by input and the reserved shortcut, then verify stale absence cannot immediately blank it again. Check unplug, pause, output removal and watchdog. |
| Footprint | Record desktop memory and CPU at idle and while viewing. Verify no extra tuner process and no preview capture when hidden. Report exact sampling conditions. |
| Branding | Review native window icon, real tray glyph and documentation mark. Verify installer and macOS bundle artwork before calling presentation complete. |

## Attended bench

Each row below starts as **pending**. Use the built-in demo and read-only checks before opting into actions. Record failures with the observed state and keep raw telemetry, camera frames and machine-specific identifiers out of shared reports.

| Area | Case and passing result |
| --- | --- |
| Launch and accessibility | Launch the complete Windows archive. Resize through the compact layout, increase scaling, navigate all pages with keyboard and check labels in the screen reader. From Overview, open Tune presence. At the Mac gate, repeat from the Finder app and check menu-bar visibility. |
| Setup and diagnostics | On a selected bridge, verify the setup wizard and Doctor distinguish USB data, fresh firmware/radar reports and unavailable hardware. Check refresh with nothing plugged in and with the selected board connected. Open and close setup without flashing. |
| Presence and new tuning | With direct USB and OS idle, confirm fresh sit, lean back, away and return. Verify changed draft, test, reset, discard and apply preserve unrelated settings. Blur, minimize and close during preview, then confirm the normal agent can take ownership. |
| Live loss and recovery | Unplug USB, wait for stale state, reconnect and switch KVM between independently configured hosts. Check safe release or restoration and require fresh frames before automation resumes. Verify a replay ending on disconnect reports loss once, and two separate disconnects each report loss. |
| Dormant controls | Switch away from Live and hide to the tray. Observe no dashboard sampling or redraw while hidden, then verify fresh visible data on return. With disabled camera and monitor controls, verify they do not open devices or issue output operations. Record idle CPU, memory and wakeups separately from the active dashboard. |
| Tray and shortcut parity | Green while monitoring, amber when stopped/paused and red center only while camera checks are enabled in the saved profile. Record, cancel, clear and register a spare binding. Compare pause/resume and camera state after an actual shortcut, tray action and UI action. A camera-enabled indicator must never be mistaken for capture. |
| Monitor draft and controls | Refresh and read the result. Check Scan inputs is unavailable until selection, and try Discard on new and existing drafts. Confirm saved labels survive reopen. Only permit a manual switch after verified capabilities on that exact route. Check that two identical 0x0F0F reads show advertised 0F and the raw word. Reject mixed bytes, changes and missing codes. On Mac verify an explicit BetterDisplay Shortcut if available. |
| Effects and maintenance | Toggle reduced motion, preview synthetically, save and reopen. With an empty signed feed, check the message names the required fields. With diagnostics sharing enabled, verify explicit stop and lease expiry. Test renewal separately before characterizing a gap. |
| Camera consent and behavior | Confirm enumeration and selection without capture. With separate opt-in, use visible Test camera for permission, no-person and denied cases. Confirm the master toggle preserves independent sleep and wake settings. |
| Display and power | Only with a person at the bench and an independent input recovery route, test keep-awake release, optional lock and normal OS authentication. Verify display-only sleep/wake first on direct USB, with a single selected output. Then check mixed selection and KVM fallback. Verify manual input wake. |
| Settings and recovery | Check Find a setting, Sections, Escape and the About disclosure. Search must leave stored values alone. Reopen after saving. Check validation, failure and retry. Use the regular window offered by the shipped launcher. Record any experimental renderer separately. |
| OLED and formats | Check Windows per-screen defaults, app overrides, counts and restore. Check manual HDR preference, app priority and optional playback matching independently. Report denied and unavailable states. Only switch a verified display with consent and recovery. |
| Media | Check supported Pause independently of display policy. On Windows verify a single eligible Resume after return. Test a changed session and a locked return. |
| Local diagnostics | Compare debugging off with enabled and idle. Check separate capture, clear, share expiry, redaction and permission withdrawal. Delayed records must not enter a later capture. |
| Developer Events | Check the packaged feature, independent readers, consent and removal. Use synthetic destinations in the isolated fixture. Actual deliveries need separate approval and a controlled destination. |
| Natural display wake | On Windows, allow two complete natural OS display-off cycles with fresh radar, an awake host and no input on return. Witness physical panel response separately from the app request. Record each cycle and any manual recovery. Never treat display-off as host suspend. |

Check Windows first. For macOS check Finder launch, profile, BetterDisplay, accessory consent and return behavior on that host. For Linux check the extracted app and agent on Plasma Wayland, OS idle fallback, optional V4L2 and opt-in KWin power. Verify unsupported controls elsewhere. Record [resource measurements](../validation.md#measure-background-radar-use-on-windows) separately by mode and package. Keep the AW3926QW mode runbook and [managed update and rollback proof](../releases.md#signed-windows-updater-qualification) separate.

## Windows in-process tray probe

Run `pressense-desktop.exe --tray-event-loop-self-test` from a debug build in a signed-in Windows session. Exit 0 requires the native close-to-tray lifecycle, production queue and wake dispatch for hidden pause and camera toggles, Open, Camera Settings and Monitor Tools, a guarded hidden Quit, and an orderly hidden Quit. The scratch probe supplies synthetic monitoring state and a maintenance guard, uses an empty temporary profile, and exits nonzero when dispatch stalls. It never opens the radar or camera, registers no global shortcuts, and runs no input-switch actions. It covers app-owned event delivery. Real single-click, double-click, context-menu routing and artwork still require the Windows Shell. The Mac menu bar, bundle and physical device checks remain separate gates.

The Windows Monitor Tools snapshot shows target active resolution, configured refresh and the OS advanced-color flag where the target exposes those fields. Advanced color alone does not establish HDR or Dolby Vision. The tray tooltip can show the last single-output snapshot. Without measured live panel timing the tray retains the branded status glyph.

Capture stderr from the debug probe. On timeout it reports the current stage, root availability/visibility/minimization and the last 24 fixed dispatch and egui milestones. The snapshot includes no handle, title, device identifier or profile path. A timeout during hidden actions alone does not establish that repaint was the failing stage.

Windows non-window tray commands and global shortcuts wake the desktop queue with a message sent to the existing root window. Egui repaint is the fallback if posting fails. In the debug probe, look for native tray wake posted and consumed before hidden camera and pause complete. The message carries no action payload. The signed-in Shell check is still separate.

Tray Quit uses the root-window queue wake before evaluating the firmware maintenance guard. The guarded run keeps the scratch window hidden. Allowed Quit asks eframe to close normally. If hidden, it requests a nonactivating show so eframe can consume its close command, which can briefly expose the window. The probe separately posts a normal titlebar close to drive each hide. It still visits Monitor Tools after the guarded Quit and before the final allowed Quit.

The appearance picker offers System, Light, Dark and true-black OLED. Check keyboard access and visible selection at both wide and compact sizes. Compact navigation pairs vector glyphs with short visible labels and full accessible names. Verify OLED after a clean relaunch without changing the desktop profile. Existing Light and Dark appearance files remain readable.

If the probe exits before its watchdog, capture stderr from launch. It emits fixed markers before scratch tray creation and as each frame/native dispatch stage begins. Stage invariants fail the scratch probe in process. Rust panics in the app callback boundaries are caught; Windows structured exceptions can still terminate a process. Reentrant delivery defers an empty wake until the desktop state is available again.
