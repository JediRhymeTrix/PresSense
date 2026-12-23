# Local holdout collection

Use the native agent shipped in this private QA package and an installed Python **3.9 or later**. The scorer uses only the standard library. Run commands from the extracted portable folder. The agent is `pressense.exe` on Windows, `./pressense` on Linux, or `./PresSense.app/Contents/MacOS/pressense` on macOS.

1. Collect and save a fitting session in **Tune presence** with automation off. Freeze the proposed thresholds and timing in a separate local `frozen.conf`. Keep this profile and the captures in a private local folder. The posture export is fitting data.
2. Stop monitoring and close the tuning preview and any other serial readers. Start a new holdout seated. Open the exact radar port with the packaged native agent, for example in Windows Command Prompt:

   ```bat
   pressense.exe record COM7 > continuous.replay
   ```

   Use a new output filename for each session. On Linux, choose the radar's explicit `/dev/serial/by-id/…` path from `serial-ports`. On macOS, use its `/dev/cu.usbmodem…` path.
3. Type `lean`, `away`, `blip`, and `return` followed by Enter at the observed phase transitions. Use `blip` for brief motion during absence and `sit` for any new seated interval. Allow the frozen away and return delays to elapse. Type `stop` and confirm successful exit before scoring. The recorder saves validated serial frames and label timestamps and takes no display or camera actions.
4. Score the continuous capture. Replace the agent path on Linux or macOS as described above:

   ```bat
   python internal/support/score_holdout.py pressense.exe frozen.conf continuous.replay
   ```

The scorer reports candidate transitions, timing, and observed gaps. Keep the output local. Its `approved` field is always false and running it cannot unlock Apply.

## Synthetic smoke only

```bat
python internal/support/score_holdout.py pressense.exe internal/support/synthetic.conf internal/support/synthetic.replay
```

This bundled fixture checks the replay path without a radar, camera, or display. Its results are synthetic. `internal/support/manifest.json` lists the package commit and hashes for the support files.
