# Primary desktop visual verification

Application source `6607de745b1943cf6c533692dbb7583ccd81acce`, exact maintenance ancestor `dd40208fe522d9aacdb47c03203c6a507dba1a09`. The screenshots are from the normal executable on a private Linux X11 display with a clean portable profile, native replay helper and no connected hardware. The title and footer show the compiled build identity. Tuning uses the same window. Native Windows and macOS visual behavior still needs an attended check.

- [Normal launcher, dark](overview-dark.png)
- [Normal launcher, light](overview-light.png)
- [Integrated tuning with a recorded demo sample](tuning-signal.png)
- [Same tuning window resized to 500 × 700](tuning-compact.png)

The smoke clicked the theme control, navigated from Overview to Tune, ran a guided-demo step and resized the same root window. All six compact navigation destinations were visible and one PresSense window was present. The guide's four-stage sequence is also exercised by the local Rust fixture.

In one idle measurement the unoptimized Linux process on the software-rendered display used 94,508 KiB RSS and 0.01 CPU seconds in 6.01 wall-clock seconds. This is a local smoke measurement. Tray, hardware-assisted rendering, active tuning, physical camera and monitor power resource use remain unmeasured.

Local validation also passed 35 Rust tests, Windows x64 Rust cross-target checking, the native desktop replay/effect entry point, and hardware-free C++ display and exposure tests. The Windows check did not link a native executable, execute Media Foundation, or exercise the Windows shell. The Windows tray restore, close and mouse gestures remain an explicit acceptance gate.
