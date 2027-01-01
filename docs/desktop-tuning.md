# Guided Setup and calibration evidence

Open **Tune presence** and connect the read-only preview. Stop monitoring, close the firmware wizard and finish any camera test first. Choose the radar in Devices if no bridge is selected. The preview uses the existing serial helper with a temporary OS-idle profile and no camera, display, or lock actions.

Keep Tune visible and focused. Switching windows disconnects preview and stops unfinished capture or verification. Reconnect preview to continue. Completed captures remain available. Capture **Sit normally**, **Lean back**, **Step away** and **Return to your seat** in one uninterrupted preview for learned tuning. If the connection changes, repeat any rows marked **previous session** before fitting. Restart interrupted verification from the seated phase.

During independent verification the recorder takes over from preview. Tune shows the active instructions in a separate view, even when you retry below an earlier review. Keep the window focused and follow the countdown. **Cancel verification** returns to the editor without approving the draft. The chart uses **Absence delay** for the wait before Away and **Return debounce** for the return interval.

Follow the step number and posture in Tune. In **Settings → Presence timing**, expand **Fine-tune detection** for the last three controls. Tune and Settings use **Absence delay** for time away, **Report timeout** for stale data, **Return debounce** for sustained return and **Hold sensitivity** for hysteresis.

Start each capture deliberately. Prepare for four seconds, then maintain the requested Sit, Lean, Away or Return pose for the six-second capture. Retry a stage if timing goes wrong or reports drop out. **Cancel capture** keeps the last completed sample for that row. After reconnecting, rows marked **previous session** still need new captures for a learned fit. Use **Retry** on those rows. **Cancel draft** discards all posture samples and verification results. To adjust sensitivity, edit the draft directly. A retry clears draft verification. Collect all four stages in the same preview session for a learned model. The stage label comes from the operator's task. It is independent of the current classifier and absence timer. Samples are bounded timestamped engineering gate energies from the view-only telemetry stream. Paint coalescing can drop intermediate reports; this is not an exact UART byte dump.

Select **Save local engineering capture** only with consent. The app writes a unique session file under the local profile's `calibration-captures` directory. It contains stage labels, monotonic offsets and motion/still gate energies. Keep it on the capture host. The app records no images and saves no automatic capture.

## Practice without hardware

[![Windows Beta.1 simulation with four synthetic posture samples, an occupied posture overlapping the empty-desk band, and Apply radar draft disabled.](https://jedirhymetrix.github.io/PresSense/media/radar-practice-8bbcbdab241979a9.png)](https://jedirhymetrix.github.io/PresSense/media/radar-practice-8bbcbdab241979a9.png)\
*Windows · 0.2.0-beta.1 · Simulation · Synthetic practice*\
All four practice samples are present, but an occupied posture overlaps the empty-desk range. Retry the sample. Applying a draft requires a separate check with live radar.

Launch [the demo](../README.md#quick-start) with the matching native helper beside the desktop app. In **Tune presence**, select **Connect preview**. The room runs independently of your clicks. Start a capture near the beginning of each matching signal. Sit starts at 0 seconds, Lean at 16, empty desk at 35 and Return at 51. Allow ten seconds per capture. Use **Compare as draft**, change a tolerance and compare Saved with Draft. **Review practice session** uses a separate synthetic trace. Practice never enables Apply.

Try two mistakes. Starting Away while the room still says Lean can capture movement. Review the Away hits and retry when the desk is empty. Starting Return too late can cross the signal gap at 66–68 seconds. Wait for the next matching interval and retry. The clock repeats every 68 seconds.

## Learn posture bands on Windows

1. In **Devices**, validate the connected bridge and choose **Use this bridge**. In **Settings**, select the display or display group. For display sleep, check that reports continue during sleep before confirming **This USB port stays connected while the display sleeps**. Wait for **Saving…** to clear before capturing.
2. In **Tune**, choose **Connect verified preview**. Capture all four postures in one session. After a preview disconnect, reconnect and recapture all four before fitting. Earlier samples remain available for review. Choose **Fit and compare posture bands**. Review each posture and adjust its tolerance if needed.
3. Choose **Verify learned draft with fresh radar**. Stay seated until you select **Mark Lean, then lean back**. Lean back immediately after selecting it. Follow the departure and return prompts with fresh data. During **Return now**, come back and settle into your original Sit posture before the six seconds end. Hold Sit through **Stay seated** and finish when enabled. This separate recording checks how the draft handles movement it has not seen before.
4. Review the results. After a passing run, stop monitoring and disconnect preview if still connected. Choose **Check learned mode support** for the intended display selection. If supported, confirm your review and choose **Apply learned draft**. Reopen Tune to inspect the saved model. **Remove saved learned model** returns to threshold tuning.

**Reading the Away result.** **Confirmed Away** measures time from the Away cue. Scoring starts after the configured **Absence delay** and a short settling margin. For example, confirmation at +57,000 ms means the detector confirmed Away 57 seconds after the cue. A result of 2.2 seconds matching means the detector matched Away for 2.2 seconds during the scored interval.

### If the USB wake route does not match

**Check learned mode support** compares the selected bridge port, the port recorded in the learned model and the USB wake route saved in Settings. All three must match exactly. A passing holdout or a configured display group alone cannot establish this. The check does not observe a sleep cycle.

On hardware, check that radar reports continue when the display sleeps before confirming the connection. If the port drops, correct the USB connection first. Leave the checkbox clear if you cannot confirm continuity.

1. In **Devices**, validate the intended port and choose **Use this bridge**. In **Settings**, select **Sleep & wake**, check the display selection, and confirm **This USB port stays connected while the display sleeps** only if verified. Resolve any settings error before capture.
2. If you only opened Tune earlier, return to Tune. It picks up the saved route automatically. If Tune reports older settings, **Cancel draft** discards the samples and verification results and reloads the saved profile. Use it only when ready to start over. Reconnect verified preview, recapture all four postures and repeat the independent holdout.
3. Run **Check learned mode support** again. If the same port still fails after a fresh run, leave Apply off and record the displayed port and message for support.

## Verify a threshold draft on your radar

1. Launch normally with the matching native helper. Choose a specific port in Devices. Complete the four captures and select **Compare as draft**. If overlap blocks comparison, allow more settling and retry. Inspect Saved and Draft on the same live readings. If the draft stays Present at an empty desk, lower **Hold sensitivity** and compare again. If Away failed, check for fresh reports throughout the absence. Leave during the six-second countdown, remain away through the full **Absence delay** and wait for **Return now** before approaching. Repeat verification after any change.
2. Keep Tune visible with fresh engineering data. Close setup, stop monitoring and finish any camera check. In **Independent verification** select **Freeze draft & start seated**. This hands the port from preview to a new continuous recorder. The captured fit is never the verification session.
3. Stay seated until prompted. Select **Mark Lean, then lean back** before moving. Start the six-second departure countdown and leave. Stay away until the Return cue, then sit within six seconds. Finish verification when enabled. Movement time is unscored. Gaps still invalidate the run.
4. Review the expected and observed states, timing, wrong-state duration and unavailable evidence for both profiles. A gap, missing transition or failed score requires a new run. Cancel to keep the saved settings. Adjustments or a source change require fresh verification.
5. For a passing draft, check **I reviewed the fresh evidence** and select **Apply radar draft** with monitoring and preview stopped. Wait for **Radar settings saved**. Reopen and compare the saved values. Approval itself expires on restart. Repeat setup and verification if swapping boards on the same port.

The desktop runs native replay on the verification session with actions disabled. No terminal or file export is required. Ordinary Settings changes save automatically. Applying a tuning draft still requires review and confirmation.

The native camera decision matrix covers absence and return, clear and borderline radar evidence, and unavailable verdicts. The runtime camera opt-ins use clear or borderline evidence from the active profile. An unavailable camera verdict follows clear radar or holds on borderline evidence. The fitted draft stays outside the active profile until applied. Actual Brio readiness needs attended validation.

## Optional command-line diagnostics

The separate posture comparison and continuous scorer cannot grant desktop approval.

Collect the fitting poses first. Freeze the candidate motion/still gates and timing in a separate local profile before collecting a different session. Keep automation and camera off and use the existing serial owner. For replay, prepare a continuous native `.replay` trace of host-arrival records, including the time between poses and actual tick/connect/disconnect events. The guided posture export cannot serve as this trace. Continuous collection is a separate capture step that the operator starts and stops.

Stop monitoring and close preview/other serial readers. Start seated and redirect stdout to a **new** file in a private local directory. Use the native agent from this build. Choose the exact radar port (Windows `COMn`, macOS `/dev/cu.usbmodem…`, Linux the radar’s `/dev/serial/by-id/…` from `pressense serial-ports`). For example:

```sh
pressense record COMn > continuous.replay
```

The recorder uses the existing exclusive serial transport and engineering-frame parser. It starts at Sit and records each validated report in arrival order on one monotonic millisecond clock. It records disconnects and reconnects, preserves gaps, and never opens camera or display control. Type `lean`, `away`, `blip`, `return`, or `sit` then Enter as you begin each phase. Type `stop` and Enter to finish. EOF also stops capture. The recorder caps a run at 30 minutes or 50,000 records and stops on output failure. Keep the terminal open and check that the command exits successfully. The scorer rejects an embedded-label recording without its completion marker. Redirect to a new filename for every session.

Labels are embedded as comments and timestamped independently of the report stream. To use separate operator labels instead, prepare them on the same clock and freeze them before scoring. Each sidecar line is `<milliseconds> <sit|lean|away|blip|return>`; begin at zero. Use `blip` for a brief radar disturbance while the desk is still unoccupied. Include steady seating, lean, a complete departure/return, and a deliberate missing-report or reconnect interval. Leave enough steady time after each transition to measure the configured delays. Keep both captures and the profile on the host.

```sh
python3 tools/bench/score_holdout.py /path/to/pressense frozen.conf continuous.replay [labels.txt]
```

The native CLI includes recording. The private QA package includes the scorer under `internal/support/`. It requires Python 3.9 or later. The scorer snapshots and fingerprints the inputs, then runs the native offline `replay` command with its mock display. The result counts false radar sleep/wake candidates and reports first in-phase confirmations and observed stale/lost transitions. It accounts for the full half-open labeled intervals as expected, unexpected, pending, or unavailable radar state. A carried state counts across a boundary until the replay changes it. Use the portable guide's observed or coarse label-timing procedure when interpreting these durations. A null confirmation means no matching transition in the phase, possibly because the expected state was already held. Camera behavior is exercised separately with the native fake verifier. Neither tool produces model approval. The posture diagnostic counts gate evidence at the frozen entry threshold, including equality. It does not score display actions or simulate hysteresis across disconnected pose windows.
