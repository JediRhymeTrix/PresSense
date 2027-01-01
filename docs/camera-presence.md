# Camera presence checks

**Return checks and privacy.** The Windows agent checks the active console and complete display selection before a wake camera check. A clone, ambiguous route or missing output blocks the check and session-wide wake. A local Custom shade can still clear. Locking cancels pending capture. While locked, clear radar evidence alone can request an authorized wake to Windows sign-in. Borderline radar without a verdict holds. Presence never authenticates a session.

**Lit Windows saver.** A running saver alone cannot initiate a Return camera check. When dismissal is the only purpose, PresSense first checks the current configured provider, unique trusted saver window, session, policy and output scope. A refusal leaves ordinary input available. An eligible candidate still requires fresh native checks at dispatch. If Windows reports the displays Off, a separate authorized display wake may use your opted-in Return check even when the saver cannot be dismissed.

Camera checks are opt-in on **Windows 11 x64**, **macOS**, and **KDE Plasma Wayland x64**. Each check starts an isolated worker. The camera stays closed between checks. The worker discards the startup sample and uses up to three low-resolution frames. Automated checks have a 1.8 second deadline including launch. On Windows, a manual Test camera allows up to 1.2 seconds for worker and detector startup, then up to 2.5 seconds for device setup and the first discarded sample, then 1.5 seconds for remaining samples, shutdown and inference. These are parent wait limits. Stage timestamps start in the worker. A timeout ends the worker without retrying. Windows uses Media Foundation and the OpenCV Zoo MediaPipe Person Detector on CPU. macOS uses AVFoundation and Apple Vision. Plasma uses V4L2 USB capture and the same CPU detector as Windows. PresSense retains no frames after the check and collects no recordings, faces, identities, or audio.

## Setup

1. Open **Settings → Camera presence checks** or choose **Camera settings…** in the menu bar. Select **Find cameras**, then choose the device.
2. While signed in, open **Camera permissions and test tips** for platform guidance. **Test camera** can use the camera once even with automatic checks off. Check camera permissions. On Windows, choose **Open camera privacy settings** and check **Camera access** and **Let desktop apps access your camera**. On macOS, choose **Grant camera access** and respond to the system prompt. Only that macOS button initiates a request. Windows capture honors Media Foundation authorization. On Linux, use an unlocked local Plasma Wayland session and the existing video-device ACL or group. PresSense leaves OS privacy and device permissions in place.
3. Pause presence if it is running, then choose **Test camera**. Test while seated, leaning back and out of frame. Keep your upper body in view and use your normal lighting. The test shows a result and elapsed time for the configured sensitivity, or both sensitivities when they differ.
   On Windows, both sensitivity results use one burst. This is a detection check without a live preview. If it times out, share the phase and elapsed time shown in Settings. A first-frame timeout means capture did not deliver a first sample in time. A detection timeout happens after the device closes. The optional second sensitivity in `pressense camera-test CAMERA_ID SENSITIVITY WAKE_SENSITIVITY` uses the same burst. Progress lines contain only stage names and elapsed milliseconds. The exit code reports the first sensitivity.
4. Enable **Use camera for presence checks**, choose **Check when I step away**, **Check when I return** or both. Changes save automatically. These checks apply to supported display changes that PresSense controls. OS idle leaves control to your system. Higher sensitivity accepts lower-confidence person detections. The camera switch in the menu bar preserves the two individual preferences. The Live tab can show the latest transition result and duration during an active subscription. Changing tabs or minimizing clears that view data.

Windows archives carry the detector, helper, runtime and notices in the `camera` subfolder. Keep it next to the desktop and agent executables. The x64 ONNX Runtime requires the supported Microsoft Visual C++ v14 runtime. If the helper reports unavailable with all files present, try `pressense.exe camera-self-test` and check the Microsoft runtime. PresSense does not install system prerequisites. [Microsoft Visual C++ Redistributable](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist)

Recent CI macOS archives contain `PresSense.app`. Open it from Finder for setup so the app and its bundled helper have a consistent launch path. The package has the `local.pressense.desktop` app identity and a `local.pressense.agent` helper with their own usage descriptions. These unsandboxed, ad-hoc signed experimental binaries use standard macOS camera consent and carry no Camera entitlement, Developer ID signature, or notarization. If installing a new build, moving the app, or replacing the helper changes which requester macOS lists, return to Settings and retest. Permission revocation, exact consent attribution and camera indicators require a physical Mac validation. [Apple camera usage description](https://developer.apple.com/documentation/bundleresources/information-property-list/nscamerausagedescription) · [Apple Vision upper-body requests](https://developer.apple.com/documentation/vision/vndetecthumanrectanglesrequest/upperbodyonly)

For Plasma, **Find cameras** reads udev's USB capture metadata without opening a stream. PresSense saves an opaque identifier. A camera with a unique serial can retain its selection across replug. Without a serial, its identifier expires on disconnect or reboot. Re-select that camera explicitly. Duplicate identifiers are skipped and a missing selection never switches to another camera. A camera listed by udev can still lack the required single-planar YUYV capture format. Run **Test camera** to check the format, lighting, and access under KDE. [Linux V4L2 capture documentation](https://docs.kernel.org/userspace-api/media/v4l/mmap.html)

## Behavior

| Result | Before display sleep | Before display wake |
| --- | --- | --- |
| Person | Veto this sleep. With continuing fresh radar absence, try once more after 15 seconds. A second person result hands timing to OS idle. | Permit the qualified wake request on the fresh radar return. |
| No person | Proceed with configured display sleep. | Veto this wake attempt. A later fresh eligible return may recheck after cooldown; that retry requires a positive person verdict. Ordinary input can wake immediately. |
| Dark, uncertain, denied, busy, missing, timeout, unavailable or rate limited | Leave display timing to the qualified radar policy. | Fall back to confirmed radar return unless a prior veto requires a positive retry verdict. |

OS idle uses your configured display timeout. PresSense does not hold a camera-based idle assertion after a veto. A failed or unusable check applies a 20-second camera backoff. Checks are ordinarily separated by at least three seconds. A changed radar decision, an obsolete session, USB handoff, pause and external display wake cancel pending work. Continued presence or a momentary gap alone never clears a no-person veto; a later fresh eligible return can recheck after cooldown, and needs a positive person result. The display keep-awake request is deferred while PresSense owns a sleeping display, so it cannot bypass verification. Ordinary keyboard and mouse wake continue to work. Auto-lock and sign-in remain independent.

A shutter or poor lighting can yield **Dark**. A plausible low-confidence detection or insufficient usable frames can yield **Uncertain**. A camera can report **Busy** when another app owns it. If the OS reports no frame or specific error, the fallback is **Timeout** or **Unavailable**. Neither timing nor detector accuracy has been verified on a physical bench. Measure repeatedly on your own setup, starting with animations off and a direct host USB path.

## Keyboard shortcuts

In **Settings → Keyboard Shortcuts**, enter optional combinations such as `Ctrl+Alt+F9` for pause/resume or a feature toggle. Valid shortcuts register automatically. Use a letter, number or F1–F12 with Ctrl, Alt or Command. macOS uses the corresponding physical key positions. Leave a field blank to disable it. PresSense rejects duplicates and displays native registration errors. Choose alternatives to any OS shortcut even if registration succeeds. Windows and macOS use registered key events without key polling, administrative or Accessibility permission. The existing macOS auto-lock action has its own separate Accessibility requirement.

The global pause, tray or menu-bar action and desktop buttons cancel ongoing camera checks, stop pending display and lock actions, and release idle assertions. Pause clears PresSense's temporary effects and leaves a display that is already asleep to normal OS input. Resume waits for fresh radar samples. Quick toggles update the menu and desktop status. A brief tray or menu-bar icon change gives feedback without opening the app or issuing a display wake.

## Bench checks

- On Plasma, test a denied or busy USB camera, disconnect it during a check, and reconnect it. Verify explicit reselection for an unserialized device, camera indicator shutdown, and normal keyboard or mouse wake.

- On macOS, verify first consent while signed in, denial, revocation, a shuttered camera, a disconnected or busy camera, and that the green indicator goes out after completion or cancellation.
- Verify initial silence and no camera indicator while idle or during radar churn. Test a seated user beyond radar range, then remove the person through the one allowed retry. Confirm OS display idle on a second positive.
- Return during a check and during a wake veto, wake manually, then try USB/KVM loss and pause. Confirm the indicator goes out, no stale result acts on the previous session, and the configured lock policy remains in effect.
- On Windows 11, test both privacy switches and return from Settings to retry. Test disconnected and busy cameras, reconnect, and verify the normal camera indicator. Check that a sustained radar return with a clear result stays dark and that ordinary input wakes independently.
- For measurements, compare process CPU/RSS and wakeups with camera disabled and enabled while the agent has no transitions. Measure the tested camera's cold start through the result shown by **Test camera**. Report idle comparisons and actual hardware latency separately from the 1.8-second configured deadline.

## Windows detector provenance and build

`stage-windows-camera.ps1` fetches and SHA-256 checks ONNX Runtime 1.32.0 from NuGet and OpenCV Zoo's MediaPipe Person Detector float export from revision `39a1451d`. The Apache 2.0 detector license, MIT runtime license, and upstream runtime notices travel with CI archives. The worker verifies the model again before loading it. The int8 block-quantized upstream export was tried locally and ONNX Runtime rejected its quantization parameters during inference. The supported float export is 11,990,159 bytes and loads only in a one-shot process. The runtime is CPU-only, configured for one thread per operator, and uses local files at runtime. [OpenCV Zoo model](https://github.com/opencv/opencv_zoo/tree/main/models/person_detection_mediapipe) · [ONNX Runtime package](https://www.nuget.org/packages/Microsoft.ML.OnnxRuntime/1.32.0)

```powershell
./.github/scripts/stage-windows-camera.ps1 build/camera-deps
cmake -S . -B build "-DPRESSENSE_CAMERA_DEPS=$PWD/build/camera-deps"
cmake --build build --config Release
./build/Release/pressense.exe camera-self-test
```

The self-test loads the packaged runtime and pinned model, runs real CPU inference on a neutral tensor, and uses no camera. Media Foundation reports denied, preempted or busy, and missing devices when the driver supplies those errors. Other media or driver errors become unavailable or timeout.

## Linux detector package and build

The Linux x64 archive includes the pinned model, its Apache 2.0 license, the ONNX Runtime CPU library under MIT and the upstream notices. The agent waits for the one-shot process through a Linux pidfd. The worker verifies the model, discards the startup sample, reads at most three more bounded frames, closes the camera, classifies the resulting tensors on one CPU thread, then exits. It discards the results if the action is canceled. There is no camera process, inference model, capture handle, or camera timer while idle. The documented wake and sleep fallback continues to apply.

Install the native Wayland build dependencies from the [Plasma guide](linux-plasma.md) and the OpenSSL 3 development headers, then run these commands from the checkout.

```sh
bash .github/scripts/stage-linux-camera.sh build/camera-deps
cmake -S . -B build -DCMAKE_BUILD_TYPE=Release "-DPRESSENSE_CAMERA_DEPS=$PWD/build/camera-deps"
cmake --build build --parallel
./build/pressense camera-status
./build/pressense camera-self-test
```

The synthetic self-test exercises padded YUYV frames through real inference and verifies dark-frame rejection, exact device selection, and distinct errors without opening a camera. The process test checks cancellation, a fresh run after cancellation and absence of a resident child descriptor at idle. The physical camera indicator, busy access, exposure behavior and cold-start latency still require on-device testing.

## Verification availability

An unavailable, inconclusive, denied, busy, timed-out or unusable camera check yields to the existing qualified radar action only when an earlier negative camera verdict has not vetoed that wake. After a veto, a later fresh eligible return needs a positive camera verdict; an unavailable result cannot override it. Display-route, session and output safeguards still apply. A valid person can defer sleep. A valid clear result can veto a radar-triggered wake. A manual camera test only diagnoses. Windows manual diagnostics can report redacted counts in the order reports received, dark reports, usable dim reports and accepted stable reports. Images and device names are excluded. A finding of persistently dark video can indicate a closed shutter or a dark scene.
