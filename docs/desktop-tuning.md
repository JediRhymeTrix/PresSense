# Tune presence in the desktop

Open PresSense normally and choose **Tune presence** from Overview or navigation. The command-line `--tune` route opens the same main window at Tune. Both display the workspace build ID.

- **Start guided demo** rehearses Sit, Lean, Away and Return with synthetic gate readings. **Render preview** renders the active transition preset in a window-sized display illustration.
- To tune a real radar, select it in **Device setup**, stop normal monitoring and choose **Start live preview**. Record Sit, Lean and Return on fresh matching samples. Away records itself. The preview releases the serial port when focus is lost, the window is hidden or the page is left.
- Tune the absence delay, return debounce, report timeout, hysteresis and gate thresholds. Test an edited draft explicitly. Stop preview before applying. Reset changes the draft. Cancel reloads saved settings. Apply retains other profile settings and checks that the saved profile did not change during validation.
- **Camera and presence actions** and **Monitor animation preview** lead to the independent settings for those modules. Preview rendering makes no display changes.

The guided preview uses a temporary allowlisted profile. Camera, lock, keep-awake, DDC, shading and display power are disabled. The demo uses synthetic data. The real preview opens only the selected radar.

See the [combined acceptance matrix](qa/ui-combined-acceptance.md) for native window, tray, camera and software-shade validation.
