# Camera presence checks

Camera checks are an opt-in macOS preview for confirming radar transitions. PresSense starts an isolated camera process for a check, collects up to three usable candidate frames at low resolution after skipping startup, and releases the camera and detector when it finishes. The parent allows at most 1.8 seconds including process startup. Apple Vision detects upper bodies on-device. PresSense keeps no pictures, video, face identities, audio, or detection coordinates. The normal OS camera indicator still applies. Windows and Linux use their existing radar behavior. A suitable Windows person detector and live consent integration are pending.

## Setup

1. Open **Settings → Camera presence checks** or choose **Camera settings…** in the menu bar. Select **Find cameras**, then choose the device.
2. While signed in, choose **Grant camera access** and respond to the macOS prompt. If you previously denied access or a policy restricted it, check **System Settings → Privacy & Security → Camera**. Background transitions query existing authorization before opening any device. Only **Grant camera access** initiates a prompt.
3. Pause presence if it is running, then choose **Test camera**. Test while seated, leaning back and out of frame. Keep your upper body in view and use your normal lighting. The test shows a result and elapsed time for the configured sensitivity, or both sensitivities when they differ.
4. Enable **Use camera for presence checks**, choose either check or both and save. Higher sensitivity accepts lower-confidence person detections. The camera switch in the menu bar preserves the two individual preferences. The Live tab can show the latest transition result and duration during an active subscription. Changing tabs or minimizing clears that view data.

Recent CI macOS archives contain `PresSense.app`. Open it from Finder for setup so the app and its bundled helper have a consistent launch path. The package has the `local.pressense.desktop` app identity and a `local.pressense.agent` helper with their own usage descriptions. These unsandboxed, ad-hoc signed experimental binaries use standard macOS camera consent and carry no Camera entitlement, Developer ID signature, or notarization. If installing a new build, moving the app, or replacing the helper changes which requester macOS lists, return to Settings and retest. Permission revocation, exact consent attribution and camera indicators require a physical Mac validation. [Apple camera usage description](https://developer.apple.com/documentation/bundleresources/information-property-list/nscamerausagedescription) · [Apple Vision upper-body requests](https://developer.apple.com/documentation/vision/vndetecthumanrectanglesrequest/upperbodyonly)

## Behavior

| Result | Before display sleep | Before display wake |
| --- | --- | --- |
| Person | Veto this sleep. With continuing fresh radar absence, try once more after 15 seconds. A second person result hands timing to OS idle. | Wake immediately on the confirmed radar return. |
| No person | Proceed with configured display sleep. | Give the radar one extra second to remain confirmed, then wake. |
| Dark, uncertain, denied, busy, missing, timeout, unavailable or rate limited | Leave display timing to OS idle. | Fall back to confirmed radar return. |

OS idle uses your configured display timeout. PresSense does not hold a camera-based idle assertion after a veto. A failed or unusable check applies a 20-second camera backoff. Checks are ordinarily separated by at least three seconds. A changed radar decision, an obsolete session, USB handoff, pause and external display wake cancel pending work. Ordinary keyboard and mouse wake continue to work. Auto-lock and sign-in remain independent.

A shutter or poor lighting can yield **Dark**. A plausible low-confidence detection or insufficient usable frames can yield **Uncertain**. A camera can report **Busy** when another app owns it. If the OS reports no frame or specific error, the fallback is **Timeout** or **Unavailable**. Neither timing nor detector accuracy has been verified on a physical bench. Measure repeatedly on your own setup, starting with animations off and a direct host USB path.

## Keyboard shortcuts

In **Settings → Keyboard Shortcuts**, enter optional combinations such as `Ctrl+Alt+F9` for pause/resume or a feature toggle, then save. Use a letter, number or F1–F12 with Ctrl, Alt or Command. macOS uses the corresponding physical key positions. Leave a field blank to disable it. PresSense rejects duplicates and displays native registration errors. Choose alternatives to any OS shortcut even if registration succeeds. Windows and macOS use registered key events without key polling, administrative or Accessibility permission. The existing macOS auto-lock action has its own separate Accessibility requirement.

The global pause, tray or menu-bar action and desktop buttons cancel ongoing camera checks, stop pending display and lock actions, and release idle assertions. Pause clears PresSense's temporary effects and leaves a display that is already asleep to normal OS input. Resume waits for fresh radar samples. Quick toggles update the menu and desktop status. A brief tray or menu-bar icon change gives feedback without opening the app or issuing a display wake.

## Bench checks

- On macOS, verify first consent while signed in, denial, revocation, a shuttered camera, a disconnected or busy camera, and that the green indicator goes out after completion or cancellation.
- Verify initial silence and no camera indicator while idle or during radar churn. Test a seated user beyond radar range, then remove the person through the one allowed retry. Confirm OS display idle on a second positive.
- Return during a check and during wake defer, wake manually, then try USB/KVM loss and pause. Confirm the indicator goes out, no stale result acts on the previous session, and the configured lock policy remains in effect.
- On Windows 11, shortcuts, pause and radar should remain usable with any Camera privacy setting. Live camera controls are unavailable; exercise the shared fallback with deterministic tests.
- For measurements, compare process CPU/RSS and wakeups with camera disabled and enabled while the agent has no transitions. Measure the tested camera's cold start through the result shown by **Test camera**. Report idle comparisons and actual hardware latency separately from the 1.8-second configured deadline.
