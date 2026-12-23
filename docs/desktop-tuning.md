# Guided Setup and calibration evidence

Open **Tune presence** and connect the read-only preview. Stop monitoring, close the firmware wizard and finish any camera test first. Choose the radar in Devices if no bridge is selected. The preview uses the existing serial helper with a temporary OS-idle profile and no camera, display, or lock actions.

Start each capture deliberately. Prepare for four seconds, then maintain the requested Sit, Lean, Away or Return pose for the six-second capture. Retry a stage if timing goes wrong or reports drop out. The stage label comes from the operator's task. It is independent of the current classifier and absence timer. Samples are bounded timestamped engineering gate energies from the view-only telemetry stream. Paint coalescing can drop intermediate reports; this is not an exact UART byte dump.

Select **Save local engineering capture** only with consent. The app writes a unique session file under the local profile's `calibration-captures` directory. It contains stage labels, monotonic offsets and motion/still gate energies. Keep it on the capture host. The app records no images and saves no automatic capture.

For a later attended bench, first collect one fitting session and then repeat all four poses in a new session without changing the draft. Vary the sitting position and include realistic brief motions. Keep display automation off during both. Run the desktop's `--calibration-check FIT.gates HOLDOUT.gates` locally to validate the file structure and compare the proposed thresholds against held-out data. Examine all four counts, especially Lean and Away. If evidence overlaps, retain the existing settings. Repeat independent sessions after meaningful placement or lighting changes. No display or camera is required to replay these files.

Fitted candidates stay locked from Apply. Existing hand-edited settings retain their established Apply workflow. Synthetic tests verify timing, capture bounds, overlap and parsing. They supply no empirical calibration evidence. No genuine replayable recordings were available at implementation time.

The native camera decision matrix covers absence and return, clear and borderline radar evidence, and unavailable verdicts. The runtime camera opt-ins use clear or borderline evidence from the active profile. An unavailable camera verdict follows clear radar or holds on borderline evidence. The fitted draft stays outside the active profile. Actual Brio readiness needs attended validation.

## Continuous holdout

Collect the fitting poses first. Freeze the candidate motion/still gates and timing in a separate local profile before collecting a different session. Keep automation and camera off and use the existing serial owner. For replay, prepare a continuous native `.replay` trace of host-arrival records, including the time between poses and actual tick/connect/disconnect events. The guided posture export cannot serve as this trace. Continuous collection is a separate capture step and must be started by the operator. There is no automatic collection in the scorer.

Use one clock relative to session start. Record operator-observed stage boundaries in a separate text file before inspecting the results. Each line is `<milliseconds> <sit|lean|away|blip|return>`; begin at zero. Use `blip` for a brief radar disturbance while the desk is still unoccupied. Include steady seating, lean, a complete departure/return, and a deliberate missing-report or reconnect interval. Leave enough steady time after each transition to measure the configured delays. Keep both captures and the profile on the host.

```sh
python3 tools/bench/score_holdout.py /path/to/pressense frozen.conf continuous.replay labels.txt
```

The scorer snapshots and fingerprints the inputs, then runs the native offline `replay` command with its mock display. The result counts false radar sleep/wake candidates and reports first in-phase confirmations and observed stale/lost transitions. A null confirmation means no matching transition in the phase, possibly because the expected state was already held. Camera behavior is exercised separately with the native fake verifier. Neither tool produces model approval. The posture diagnostic counts gate evidence at the frozen entry threshold, including equality. It does not score display actions or simulate hysteresis across disconnected pose windows.
