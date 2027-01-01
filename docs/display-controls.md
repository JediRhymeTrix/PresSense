# Display sleep, wake and monitor controls

New profiles select **Sleep & wake** with animations off. After fresh presence followed by confirmed absence, PresSense can ask Windows or macOS to put the session’s displays to sleep. The running agent requests display wake on qualifying evidence. When Windows reports Off, a normal return requires fresh confirmation. This operates on the display session. System suspend and authentication follow the operating system’s policies.

| Setup | Behavior |
| --- | --- |
| Every active display explicitly selected, local session and verified bridge port | Experimental native display sleep and sensor-driven display wake |
| Missing, duplicated, cloned, unselected or otherwise ambiguous output | OS idle fallback. No overlay. |
| Unverified or changed bridge port, auto-selected Mac port, or unavailable power API | OS idle fallback. Optionally use the existing keep-display-awake assertion while present. |
| HDR, unknown SDR status, or reduced motion | Skip that output’s transition. Display sleep remains subject to complete session coverage. |
| Linux | Experimental [KDE Plasma Wayland](linux-plasma.md) display power requires explicit KWin opt-in and a verified fixed USB route. Elsewhere use replay and preview. |

## Setup and migration

1. Start with the host awake, one display, direct sensor USB and no animation. Use the OS display-sleep control, allow the display to remain dark, and confirm the bridge still supplies fresh radar frames. Recover with ordinary input if needed.
2. In **Settings → Display**, select the exact output, or a group containing every active output. Select **Sleep & wake** and confirm that the selected USB data port stays connected during display sleep. Move the device back to OS idle if you change the wiring and cannot verify the wake path.
3. Sit until presence is confirmed, then leave through the configured dwell. Return with the host still awake and look for normal wake or the OS lock screen.

An existing profile with no `away_action` is interpreted as **OS idle**. Gate settings, animations, group assignments and other saved options retain their values. Old shades do not run indefinitely, and nothing is rewritten on load. To migrate, explicitly select **Sleep & wake** and confirm your port. An optional legacy animation can then run once before sleep. In a native profile set `away_action=sleep`, `wake_route_port` to the exact live port, and `animation=instant` for no transition. Select a single output with `--display ID`, or a [group](display-groups.md) with `--display-groups FILE`. macOS `auto` continues to support monitoring in OS idle fallback.

Windows uses [`SC_MONITORPOWER`](https://learn.microsoft.com/en-us/windows/win32/menurc/wm-syscommand) and a one-shot [`ES_DISPLAY_REQUIRED`](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-setthreadexecutionstate) on wake. If the [Windows 11 Presence Sensing policy](https://support.microsoft.com/en-us/windows/privacy/managing-presence-sensing-settings-in-windows-11) already manages departure or approach, pause PresSense to avoid overlapping wake requests. PresSense takes its signal from the USB bridge. macOS uses Apple’s [`pmset displaysleepnow`](https://github.com/apple-oss-distributions/PowerManagement/blob/main/pmset/pmset.1) and [`IOPMAssertionDeclareUserActivity`](https://developer.apple.com/documentation/iokit/1557127-iopmassertiondeclareuseractivity) for display wake. Keep-awake assertions for both platforms are independent [presence actions](presence-actions.md).

## Optional transition and hardware scope

Select an [animation](animation-presets.md) to briefly shade eligible SDR outputs. A fixed or last stable distance target can set the effect intensity. The overlay clears before sleep, and cancels on return, pause, topology change, stale data or handoff. Its opacity and black point apply to the effect. Permanent display calibration remains independent.

The current power requests cover the desktop session. The Windows command `pressense probe MONITOR_PATH` only reads DDC/CI. [OLED protection](oled.md) can optionally change brightness independently of presence actions. A future per-monitor sleep backend needs documented control, an independently validated wake path and proof that another output stays lit. Keep OLED maintenance under the monitor’s built-in schedule. KVM and AW3926QW behavior are [bench checks](validation.md#display-sleep-bench-sequence).

## Software dim or blank on Windows

Choose **Settings → Display → Custom**, then select one display or a group. Valid changes save automatically. The overlay covers ordinary desktop apps on verified SDR outputs while Windows retains its idle and lock policies. Custom never commands standby, DDC or lock. Windows can independently turn the displays off. It cannot cover the Windows secure desktop or guarantee coverage of protected or exclusive surfaces.

Choose whether any keyboard or mouse activity dismisses the shade. The emergency **Ctrl+Alt+Shift+F12** shortcut is always required to enable shading. If Windows cannot reserve it, PresSense leaves displays clear. Manual dismissal, stale data, disconnect, pause, session lock, output change and the five-minute watchdog clear the shade. After dismissal PresSense waits for a fresh present-to-away cycle. **Simulate software shade** exercises dismissal inside the settings window.

On confirmed Return or manual escape the shade clears first. With every active display selected, a fresh Return can also request display wake when Windows still reports On or Dim. Manual escape only requests wake for Off or unknown power. A changed or ambiguous selection and cleanup alone do not authorize wake. Windows [session display notifications](https://learn.microsoft.com/windows/win32/power/power-setting-guids) do not identify who turned a screen off. Pause before intentionally turning off a screen during shading. A request cannot guarantee illumination, dismiss a Windows saver or unlock the session. Use ordinary input if needed.

Optional camera checks apply before shading and on confirmed Return. A person can veto shading. A clear no-person result blocks automatic restoration until fresh absence and return, manual escape or safety cleanup. Missing evidence follows clear radar or holds the current state on borderline readings. Manual escape never waits for the camera.

**Try in simulation.** With simulated devices, explore Custom blanking and get back to the normal preview using the keyboard. Check whether the preview explains what happens if Windows turns off the screen on its own. Record anything confusing. The miniature preview cannot test Windows power, global shortcuts or lock behavior.

The new mode is opt-in. Other modes preserve their saved sleep, lock and presence policies.

## Windows wake scope

While monitoring, Windows **Off** can start a wake check in any away mode, including OS idle. Windows, the user or PresSense may have darkened the screen. Pause monitoring before intentionally keeping the screen dark. Even if the detector still says Present, new positive reports must span the return debounce after independent Off. Cached readings and timers alone cannot start this check. An enabled Return camera check can veto it. A rejected or failed request can retry only on later fresh eligible radar evidence, within the bounded wake rate; a camera veto also requires cooldown and a positive new verdict. After an accepted request, another attempt during continuous presence requires independently renewed Off and fresh eligible evidence. Confirmed On suppresses repeats. Unlocking, a topology change or a radar reconnect cannot grant another attempt by itself. To rearm after an ended episode during monitoring, PresSense must confirm a new Away while the local session is unlocked, display power is known and all active outputs still match the selection. Restoring that selection later cannot replay the departure. Only a final On releases native sleep ownership as a reported wake. A topology change discards preceding power observations. Dim, missing notifications and unknown power alone do not start independent wake. Custom escape and recovery of an app-requested sleep remain separate paths.

A trusted nonsecure saver may close before Windows reports Off. PresSense can request wake once while closing it.

Some panels can go dark while Windows still reports On or Dim. In any away mode, including **OS idle**, a confirmed Away followed by a fresh, held Return can request display wake. No saver has to run. PresSense checks the bound radar, unchanged input, the unlocked local desktop, the full display selection and the configured Return camera policy. If PresSense started a saver that has since exited, the same nonsecure saver configuration must still be verifiable. Staying Present alone issues no requests on this path.

After a rejected or failed request, a later fresh eligible radar return can retry within the bounded wake rate without a full new Away. After an accepted request, a fresh eligible return needs an independently renewed Windows Off before another attempt; confirmed On suppresses repeats. A camera veto still requires cooldown and a positive new verdict. These checks do not guarantee that a panel lit when Windows accepted a request.

Immediately before requesting session wake, PresSense checks the active local console and re-enumerates the original selection. A matching locked session may wake to Windows sign-in. A clone, replacement, split, newly added output, failed enumeration or console handoff cancels that recovery. Use ordinary input after a blocked wake. Windows has no atomic check-and-wake operation, so a simultaneous hotplug remains an attended test.

While monitoring with **Show debugging tools on Overview** on, open **Local diagnostics** and choose **Capture diagnostics** before reproducing the issue. The two Wake lines show the latest Windows power notification, the state used for the decision, the latest confirmed radar transition, whether an earlier attempt was rearmed, and the latest check and request outcome. A learned Away can rearm a used attempt even while a trusted saver is already running. The radar source, session and selected displays still have to qualify. A later Windows On does not establish which action lit a panel. “OS accepted” means the one-shot Windows display request returned success. “Inferred” means a verified Return or a trusted saver close qualified a request without an observed Off. A [one-shot local report](desktop.md#local-diagnostics) can include up to four recent wake decisions. The report omits the raw radar transition and display identifiers.

An unavailable display power subscription and a subscription awaiting a usable event both mean **unknown**. Ctrl+Alt+F11 in the standalone Windows agent reports the last request's basis. A single scoped fallback can light a screen that was already dark before observation began. Only an actual Off notification counts as observed Off. Dispatch and request acceptance do not verify illumination or dismiss a saver.

## Windows System Screensaver preview

In Settings, check the Windows screensaver status before selecting System
Screensaver. This opt-in mode requires all active outputs to be selected.
On confirmed Away it can request the signed Windows-configured saver. PresSense
refuses automatic start if a Windows policy specifies a saver executable.
On confirmed Return, PresSense can request closure of the verified Wallpaper Engine
saver on its dedicated fullscreen desktop. This requires an unlocked local
console, non-password resume policy and all active displays selected. Locked sessions, secure resume, ambiguous targets and other
savers require ordinary Windows input. A close request cannot guarantee dismissal. Confirmed Return can request
display wake independently when Windows reports the displays off. The configured
auto-lock delay still applies, and Windows handles sign-in.

The native running flag reports whether a saver started. Panel illumination
requires a physical observation.
