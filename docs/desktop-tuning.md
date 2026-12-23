# Guided Setup and calibration evidence

Open **Tune presence** and connect the read-only preview. Stop monitoring, close the firmware wizard and finish any camera test first. Choose the radar in Devices if no bridge is selected. The preview uses the existing serial helper with a temporary OS-idle profile and no camera, display, or lock actions.

Start each capture deliberately. Prepare for four seconds, then maintain the requested Sit, Lean, Away or Return pose for the six-second capture. Retry a stage if timing goes wrong or reports drop out. The stage label comes from the operator's task. It is independent of the current classifier and absence timer. Samples are bounded timestamped engineering gate energies from the view-only telemetry stream. Paint coalescing can drop intermediate reports; this is not an exact UART byte dump.

Select **Save local engineering capture** only with consent. The app writes a unique session file under the local profile's `calibration-captures` directory. It contains stage labels, monotonic offsets and motion/still gate energies. Keep it on the capture host. The app records no images and saves no automatic capture.

For a later attended bench, first collect one fitting session and then repeat all four poses in a new session without changing the draft. Vary the sitting position and include realistic brief motions. Keep display automation off during both. Run the desktop's `--calibration-check FIT.gates HOLDOUT.gates` locally to validate the file structure and compare the proposed thresholds against held-out data. Examine all four counts, especially Lean and Away. If evidence overlaps, retain the existing settings. Repeat independent sessions after meaningful placement or lighting changes. No display or camera is required to replay these files.

Fitted candidates stay locked from Apply. Existing hand-edited settings retain their established Apply workflow. Synthetic tests verify timing, capture bounds, overlap and parsing. They supply no empirical calibration evidence. No genuine replayable recordings were available at implementation time.

The native camera decision matrix covers absence and return, clear and borderline radar evidence, and unavailable verdicts. The runtime camera opt-ins use clear or borderline evidence from the active profile. An unavailable camera verdict follows clear radar or holds on borderline evidence. The fitted draft stays outside the active profile. Actual Brio readiness needs attended validation.

## Continuous holdout

Collect the fitting poses first. Freeze the candidate motion/still gates and timing in a separate local profile before collecting a different session. Keep automation and camera off and use the existing serial owner. For replay, prepare a continuous native `.replay` trace of host-arrival records, including the time between poses and actual tick/connect/disconnect events. The guided posture export cannot serve as this trace. Continuous collection is a separate capture step that the operator starts and stops.

Stop monitoring and close preview/other serial readers. Start seated and redirect stdout to a **new** file in a private local directory. Use the native agent from this build. Choose the exact radar port (Windows `COMn`, macOS `/dev/cu.usbmodem…`, Linux the radar’s `/dev/serial/by-id/…` from `pressense serial-ports`). For example:

```sh
pressense record COM7 > continuous.replay
```

The recorder uses the existing exclusive serial transport and engineering-frame parser. It starts at Sit and records each validated report in arrival order on one monotonic millisecond clock. It records disconnects and reconnects, preserves gaps, and never opens camera or display control. Type `lean`, `away`, `blip`, `return`, or `sit` then Enter as you begin each phase. Type `stop` and Enter to finish. EOF also stops capture. The recorder caps a run at 30 minutes or 50,000 records and stops on output failure. Keep the terminal open and check that the command exits successfully. The scorer rejects an embedded-label recording without its completion marker. Redirect to a new filename for every session.

Labels are embedded as comments and timestamped independently of the report stream. To use separate operator labels instead, prepare them on the same clock and freeze them before scoring. Each sidecar line is `<milliseconds> <sit|lean|away|blip|return>`; begin at zero. Use `blip` for a brief radar disturbance while the desk is still unoccupied. Include steady seating, lean, a complete departure/return, and a deliberate missing-report or reconnect interval. Leave enough steady time after each transition to measure the configured delays. Keep both captures and the profile on the host.

```sh
python3 tools/bench/score_holdout.py /path/to/pressense frozen.conf continuous.replay [labels.txt]
```

The native CLI includes recording. The private QA package includes the scorer under `internal/support/`. It requires Python 3.9 or later. The scorer snapshots and fingerprints the inputs, then runs the native offline `replay` command with its mock display. The result counts false radar sleep/wake candidates and reports first in-phase confirmations and observed stale/lost transitions. It accounts for the full half-open labeled intervals as expected, unexpected, pending, or unavailable radar state. A carried state counts across a boundary until the replay changes it. Use the portable guide's observed or coarse label-timing procedure when interpreting these durations. A null confirmation means no matching transition in the phase, possibly because the expected state was already held. Camera behavior is exercised separately with the native fake verifier. Neither tool produces model approval. The posture diagnostic counts gate evidence at the frozen entry threshold, including equality. It does not score display actions or simulate hysteresis across disconnected pose windows.
