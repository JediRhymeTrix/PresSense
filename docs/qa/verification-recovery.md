# Verification and recovery follow-up

Base [4858ae01](https://github.com/JediRhymeTrix/PresSense/commit/4858ae01f0f1691410fbe9ab436c1919149dee1b) remains the separate independent review snapshot. This document updates the [review packet](combined-telemetry-review.md) for this branch.

## Solo verification

Keep Tune visible throughout. Mark Lean when ready, then start the six-second departure countdown. Leave the detection area during the countdown. Remain clear through the Away hold. When Return appears, come back within six seconds. Stay seated until Finish becomes available. Cancel at any point and restart for a new acquisition if the cue was missed. The app never needs a desk click while you are away. Confirm cue visibility at the intended distance in attended QA.

The recorder timestamps sit, lean, depart, away, approach and return independently. Depart and approach are movement markers for the GUI verification stream. The CLI diagnostic scorer still uses its own sit/lean/away/blip/return protocol. No movements are inferred from detection. Scoring excludes movement from posture duration. Unavailable evidence during movement still invalidates that phase. A transition during movement counts only if the expected state holds into scoring. Otherwise the last stable onset is required. The original grace limits and minimum steady interval remain unchanged. Both replays must parse completely. A final reset at the recording end and bounded mock shade information are recognized separately from strictly increasing detector state times. Unexpected records invalidate review.

## Storage and updates

- On Unix, new reports live under PresSense-transient-v1 in local app data. Ordinary desktop startup checks this directory only. Demo and self-tests do not sweep. Cleanup requires a user-owned private directory, an expired regular single-link private file, an available exclusive lock, matching device, inode and content digest, and a final relative identity check. No recursive deletion. Changed, partial, legacy and unrecognized files are retained for manual review. A report younger than 60 seconds at restart waits until a later launch. This protects against incidental mix-ups, not a malicious process with the same user privileges. Windows relies on delete-on-close and may leave an empty directory. Explicit .gates exports stay under user control.
- Cooperating desktop profile writers use a nonblocking per-profile lock. Tuning holds it across the stale-draft check and atomic replace. Settings holds it across both writes and ordinary error rollback. External editors need not honor it. A forced exit before replacement may leave an unreferenced private temp file. Atomic replacement is per file. There is no crash-atomic transaction across the profile and desktop preferences or guarantee against power loss.
- Signed app staging checks the on-disk bytes against the verified candidate through the same open handle used for the injected receiver. A failed test receiver leaves the working app and verified package available. Production only stages. No installer, updater process, restart or automatic retry runs. Firmware remains separate.

## Recheck

Run the review packet suites and both additional validation tests with PRESSENSE_TEST_AGENT set to the absolute native executable, then run `cargo test --locked validation::tests -- --ignored` from desktop. The normal suite includes abrupt process exit, interrupted writes, invalid replay rows, movement gaps, update admission and a simulated failed handoff. Keep Windows and macOS native evidence, real solo validation, secure resume, Custom escape/crash handling, VRR and installer delivery separate.
