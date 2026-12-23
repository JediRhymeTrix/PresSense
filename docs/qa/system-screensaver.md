# Windows screen saver and display wake

**Unavailable in the app.** Custom remains independent. The standalone attended trial is excluded from normal builds, CI, packages and presence automation. There is no saved opt-in or automatic activation.

## What Windows can do

- [WM_SYSCOMMAND](https://learn.microsoft.com/windows/win32/menurc/wm-syscommand) documents SC_SCREENSAVE and SC_MONITORPOWER (−1). The trial forwards the secure flag according to the current setting and requests start through Windows on its own hidden window. No .scr path, timeout change, password change or process control. Dispatch guarantees neither launch nor physical panel illumination.
- [Handling Screen Savers](https://learn.microsoft.com/windows/win32/lwef/screen-saver-library) and [DefScreenSaverProc](https://learn.microsoft.com/windows/win32/api/scrnsave/nf-scrnsave-defscreensaverproc) describe how the saver itself handles ordinary input and activation. They provide no session-safe external dismissal handle or ownership token. Do not manipulate focus, close another window, send synthetic input, or interact with a secure desktop.
- [SetThreadExecutionState](https://learn.microsoft.com/windows/win32/api/winbase/nf-winbase-setthreadexecutionstate) can reset the display idle timer. [PowerSetRequest](https://learn.microsoft.com/windows/win32/api/winbase/nf-winbase-powersetrequest) can request that a display stay on. Neither promises saver dismissal. In a separate attended observation with secure resume off, Windows accepted a continuous display request. The saver still reported running after two seconds and the request was released. Illumination was unobserved. That trial did not test SC_MONITORPOWER.
- Run `pressense screensaver-status` for a read-only snapshot. [SystemParametersInfo](https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-systemparametersinfow) reports enabled, running on this window station, and secure resume. Enabled alone does not prove a working configured saver. [WTS session flags](https://learn.microsoft.com/windows/win32/api/wtsapi32/ns-wtsapi32-wtsinfoex_level1_w) report current lock independently on Windows 10/11. Unknown status returns nonzero. Neither query tells us which pixels are visible.

## Attended Windows acceptance, pending

Only with explicit permission on an isolated active local console, host awake, all displays in scope, no competing automation and a real keyboard/mouse available. Use already configured profiles for each case. Never modify the user's policy. From an MSVC developer shell at the repository root, build this standalone source only for the attended trial.

```bat
cl /std:c++20 /EHsc /W4 /DUNICODE /D_UNICODE /D_WIN32_WINNT=0x0A00 /Isrc tests\windows_saver_trial.cpp user32.lib wtsapi32.lib
windows_saver_trial.exe
```

Consent applies once. The bench simulates Away and Return with a 15-second interval after start dispatch returns. It uses no sensor. Record timings, actual saver visible, panel lit before/after, running status at Return and two seconds later, and the result of normal user dismissal separately. A zero exit means dispatch only. If start blocks or fails, use normal input and mark the trial inconclusive. An already lit panel cannot prove wake from dark.

| Case | Expected outcome |
|---|---|
| Cancel, disabled, already running, status unknown, locked before Away, nonlocal | No start or power request. Exercise refusal with doubles when entering commands would dismiss an existing saver. |
| Secure resume off, unlocked | Confirm configured saver actually starts. If it persists after power request, use a real key or mouse. Desktop only if Windows remains unlocked. |
| Secure resume on, including normal policy grace | Windows decides whether sign-in is required. Record observed lock separately. Never dismiss sign-in. |
| Locked between start and Return | Power request only on active local session. If still locked after ordinary dismissal, leave at sign-in. |
| Session lost, request failure or ignored, repeated Return | No retry loop, no attempt to clear the saver. Verify ordinary input remains available. |
| Panel already dark when Return occurs | Observe illumination separately from saver disappearance. If unavailable keep wake unverified. |

The display suite uses fake snapshots and request results. It cannot validate Windows launch, user policy, timing or hardware. Even an attended start/wake pass would qualify only a separately consented wake-only mode. Automatic dismissal remains unsupported.

## macOS feasibility

Apple Watch Auto Unlock is an opt-in macOS feature for a paired, eligible watch. Apple documents user activity such as pressing a key or opening a laptop lid. Preserve the OS settings and authentication flow. `LAContext` evaluates authentication for an app, and its documented result is returned to that app. No supported API was identified that lets a presence agent request a login-session unlock. See [Apple Watch Auto Unlock](https://support.apple.com/guide/mac-help/unlock-your-mac-with-apple-watch-mchl4f800a42/mac) and [LocalAuthentication](https://developer.apple.com/documentation/LocalAuthentication/LAContext).

BLEUnlock documents a password-based proximity unlock feature and a separate wake-only setting compatible with Apple Watch Auto Unlock. The supported authentication path for PresSense is Apple's own Auto Unlock. PresSense can keep wake-to-login and leave Apple Watch or normal authentication to macOS. See [BLEUnlock public documentation](https://github.com/ts1/BLEUnlock) and [its wake-only release notes](https://github.com/ts1/BLEUnlock/releases).
