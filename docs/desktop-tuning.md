# Guided Setup and calibration evidence

Open **Tune presence** and connect the read-only preview. Stop monitoring, close the firmware wizard and finish any camera test first. Choose the radar in Devices if no bridge is selected. The preview uses the existing serial helper with a temporary OS-idle profile and no camera, display, or lock actions.

Start each capture deliberately. Prepare for four seconds, then maintain the requested Sit, Lean, Away or Return pose for the six-second capture. Retry a stage if timing goes wrong or reports drop out. The stage label comes from the operator's task. It is independent of the current classifier and absence timer. Samples are bounded timestamped engineering gate energies from the view-only telemetry stream. Paint coalescing can drop intermediate reports; this is not an exact UART byte dump.

Select **Save local engineering capture** only with consent. The app writes a unique session file under the local profile's `calibration-captures` directory. It contains stage labels, monotonic offsets and motion/still gate energies. Keep it on the capture host. The app records no images and saves no automatic capture.

For a later attended bench, first collect one fitting session and then repeat all four poses in a new session without changing the draft. Vary the sitting position and include realistic brief motions. Keep display automation off during both. Run the desktop's `--calibration-check FIT.gates HOLDOUT.gates` locally to validate the file structure and compare the proposed thresholds against held-out data. Examine all four counts, especially Lean and Away. If evidence overlaps, retain the existing settings. Repeat independent sessions after meaningful placement or lighting changes. No display or camera is required to replay these files.

Fitted candidates stay locked from Apply. Existing hand-edited settings retain their established Apply workflow. Synthetic tests verify timing, capture bounds, overlap and parsing. They supply no empirical calibration evidence. No genuine replayable recordings were available at implementation time.

The native camera decision matrix covers absence and return, clear and borderline radar evidence, and unavailable verdicts. Existing runtime camera opt-ins continue to use qualified radar decisions. The unapproved fitted model does not supply borderline candidates to the display policy. That integration and bounded live-camera readiness on the actual Brio remain validation work.
